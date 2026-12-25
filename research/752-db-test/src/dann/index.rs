//! One index, stored in tables and cached in memory, shared by every handle of this process.
//!
//! Tables (prefix `P`): `P_code(slot, id, code)` with `id` NULL for a row that is gone and whose links are not yet repaired; `P_link(slot,
//! links)`; `P_new(seq, id)`, the rows that are not yet in the graph; `P_log(seq, kind, data)`; `P_meta(k, v)`, the quantizer and the start
//! point's code. Triggers on `items` keep them in the row's own transaction, so commit, rollback, and `kill -9` need nothing else: a user's
//! write does no graph work. The memory graph is a cache of `P_code` and `P_link` that follows `P_log`.
//!
//! A maintenance step moves new rows into the graph, or repairs deleted ones with the library's in-place delete. It does the graph work
//! outside the write transaction, then takes the write lock, checks which of the moved rows are still the same, and writes the changed slots.
use super::graph::{Coder, Graph, code_bytes, freeze_start};
use super::store::{DEAD, FROZEN, LIVE, START, Store, WRITING};
use crate::db;
use bakeoff_stream::Res;
use diskann::graph::search::Knn;
use diskann_quantization::num::Positive;
use diskann_quantization::scalar::ScalarQuantizer;
use diskann_quantization::scalar::train::ScalarQuantizationParameters;
use diskann_utils::sampling::medoid::ComputeMedoid;
use diskann_utils::views::rowmajor;
use diskann_vector::distance::Metric;
use parking_lot::{Mutex, RwLock};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// log kinds
const ROW: i64 = 0;
const STEP: i64 = 1;
/// entries of the log that are kept for a handle that is behind; one that is further behind loads the index again
const LOG_KEPT: i64 = 20_000;
/// slots written in one transaction at the end of a build
const PERSIST: u32 = 512;

#[derive(Clone, Debug)]
pub struct Settings {
    pub dim: usize,
    pub cosine: bool,
    pub threads: u32,
    degree: usize,
    max_degree: usize,
    l_build: usize,
    alpha: f32,
    scalar_std: f64,
    train_rows: usize,
    /// a writer that finds more new rows than this moves a batch itself
    pub tail_limit: usize,
    /// new rows, or deleted ones, that one maintenance step takes
    pub batch: usize,
}

impl Settings {
    /// `params`: the names of the DiskANN3 adapters of the bake-off, and `tail_limit` and `batch`. The defaults are the library test's pick.
    pub fn parse(dim: usize, metric: &str, threads: u32, params: &str) -> Res<Settings> {
        let v: Value = serde_json::from_str(params)?;
        let o = v.as_object().ok_or("--params is a JSON object")?;
        let mut s = Settings {
            dim,
            cosine: metric != "l2",
            threads: threads.max(1),
            degree: 28,
            max_degree: 32,
            l_build: 40,
            alpha: 1.2,
            scalar_std: 3.0,
            train_rows: 25_000,
            tail_limit: 500,
            batch: 32,
        };
        for (k, v) in o {
            let num = || {
                v.as_f64()
                    .filter(|x| *x > 0.0)
                    .ok_or_else(|| format!("--params: `{k}` is a positive number"))
            };
            match k.as_str() {
                "R" => s.degree = num()? as usize,
                "max_degree" => s.max_degree = num()? as usize,
                "L_build" => s.l_build = num()? as usize,
                "alpha" => s.alpha = num()? as f32,
                "scalar_std" => s.scalar_std = num()?,
                "train_rows" => s.train_rows = num()? as usize,
                "tail_limit" => s.tail_limit = num()? as usize,
                "batch" => s.batch = (num()? as usize).max(1),
                "repr" if v == "scalar" => {}
                "rerank" if v == "none" => {}
                "bits" if v.as_f64() == Some(8.0) => {}
                _ => return Err(format!("--params: no setting `{k}` = {v}").into()),
            }
        }
        // a build waits for the tail to come down to two limits, and less than a batch waits in the tail
        if s.batch > 2 * s.tail_limit {
            return Err("--params: batch is at most twice tail_limit".into());
        }
        Ok(s)
    }

    fn graph_config(&self) -> Res<diskann::graph::Config> {
        use diskann::graph::config::{Builder, MaxDegree};
        let metric = if self.cosine {
            Metric::CosineNormalized
        } else {
            Metric::L2
        };
        let mut b = Builder::new(
            self.degree,
            MaxDegree::new(self.max_degree),
            self.l_build,
            metric.into(),
        );
        b.alpha(self.alpha);
        Ok(b.build()?)
    }

    /// Unit length for cosine.
    fn prepared(&self, mut v: Vec<f32>) -> Vec<f32> {
        if self.cosine {
            let n = v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
            if n > 0.0 {
                v.iter_mut().for_each(|x| *x = (f64::from(*x) / n) as f32);
            }
        }
        v
    }
}

/// What a handle has read of the log, and the rows that are searched exactly.
struct View {
    applied: i64,
    /// the rows of `P_new`, each with its code once it has been read
    tail: HashMap<u64, Option<Box<[u8]>>>,
    /// rows that the latest step is putting into the graph
    moving: HashSet<u64>,
    /// those of them that were written or deleted since that step read them: what the graph holds of them may be of the old version
    stale: HashSet<u64>,
    /// steps of another process that have been applied
    foreign: u64,
}

/// What an open transaction has changed and the log says: used by its searches, never kept.
#[derive(Default)]
struct Overlay {
    gone: HashSet<u64>,
    added: Vec<(u64, Box<[u8]>)>,
}

#[derive(Default)]
struct Counters {
    steps: AtomicU64,
    moved: AtomicU64,
    repaired: AtomicU64,
    discarded: AtomicU64,
    writer_steps: AtomicU64,
    longest_lock_us: AtomicU64,
}

pub struct Index {
    pub name: String,
    pub s: Settings,
    graph: Graph,
    view: Mutex<View>,
    /// searches and steps read the graph; another process's changes and a load write it
    walk: RwLock<()>,
    /// one step at a time
    step: Mutex<()>,
    built: AtomicBool,
    token: u64,
    counters: Counters,
    /// a test's hand between a step's commit, which readers see at once, and the end of the step
    #[cfg(test)]
    after_commit: Mutex<Option<Hook>>,
}

#[cfg(test)]
type Hook = Box<dyn Fn(&Index) + Send>;

fn exists(c: &Connection, table: &str) -> Res<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |r| r.get(0),
    )?)
}

/// A write transaction, tried until the lock is had.
fn begin(c: &Connection) -> Res<()> {
    let mut s = c.prepare_cached("BEGIN IMMEDIATE")?;
    db::retry(|| s.execute([]))?;
    Ok(())
}

/// Runs `f` in one read snapshot, unless a transaction is open already.
fn snapshot<T>(c: &Connection, f: impl FnOnce() -> Res<T>) -> Res<T> {
    if !c.is_autocommit() {
        return f();
    }
    c.prepare_cached("BEGIN")?.execute([])?;
    let done = f();
    match done {
        Ok(x) => {
            commit(c)?;
            Ok(x)
        }
        Err(e) => {
            // the error of `f` is the one to report
            let _ = c.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

/// COMMIT; one that fails is rolled back, so that the connection can begin again.
fn commit(c: &Connection) -> Res<()> {
    if let Err(e) = c.prepare_cached("COMMIT").and_then(|mut s| s.execute([])) {
        // SQLite may have rolled back already
        let _ = c.execute_batch("ROLLBACK");
        return Err(e.into());
    }
    Ok(())
}

/// Runs `f` in one write transaction.
fn write<T>(c: &Connection, f: impl FnOnce() -> Res<T>) -> Res<T> {
    begin(c)?;
    match f() {
        Ok(x) => {
            commit(c)?;
            Ok(x)
        }
        Err(e) => {
            let _ = c.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

pub fn drop_tables(c: &Connection, p: &str) -> Res<()> {
    db::retry(|| {
        c.execute_batch(&format!(
            "BEGIN IMMEDIATE;
             DROP TRIGGER IF EXISTS {p}_ai; DROP TRIGGER IF EXISTS {p}_au; DROP TRIGGER IF EXISTS {p}_ad;
             DROP TABLE IF EXISTS {p}_code; DROP TABLE IF EXISTS {p}_link; DROP TABLE IF EXISTS {p}_new;
             DROP TABLE IF EXISTS {p}_log; DROP TABLE IF EXISTS {p}_meta;
             COMMIT;"
        ))
        .inspect_err(|_| {
            let _ = c.execute_batch("ROLLBACK");
        })
    })?;
    Ok(())
}

fn tables(p: &str) -> String {
    format!(
        "CREATE TABLE {p}_code(slot INTEGER PRIMARY KEY, id INTEGER, code BLOB NOT NULL);
         CREATE INDEX {p}_code_id ON {p}_code(id);
         CREATE TABLE {p}_link(slot INTEGER PRIMARY KEY, links BLOB NOT NULL);
         CREATE TABLE {p}_new(seq INTEGER PRIMARY KEY, id INTEGER NOT NULL UNIQUE);
         CREATE TABLE {p}_log(seq INTEGER PRIMARY KEY, kind INTEGER NOT NULL, data BLOB NOT NULL);
         CREATE TABLE {p}_meta(k TEXT PRIMARY KEY, v BLOB NOT NULL);
         CREATE TRIGGER {p}_ai AFTER INSERT ON items BEGIN
           UPDATE {p}_code SET id = NULL WHERE id = NEW.id;
           INSERT OR REPLACE INTO {p}_new(id) VALUES(NEW.id);
           INSERT INTO {p}_log(kind, data) VALUES({ROW}, NEW.id);
         END;
         CREATE TRIGGER {p}_au AFTER UPDATE OF id, v ON items BEGIN
           UPDATE {p}_code SET id = NULL WHERE id IN (OLD.id, NEW.id);
           DELETE FROM {p}_new WHERE id = OLD.id;
           INSERT OR REPLACE INTO {p}_new(id) VALUES(NEW.id);
           INSERT INTO {p}_log(kind, data) VALUES({ROW}, OLD.id), ({ROW}, NEW.id);
         END;
         CREATE TRIGGER {p}_ad AFTER DELETE ON items BEGIN
           UPDATE {p}_code SET id = NULL WHERE id = OLD.id;
           DELETE FROM {p}_new WHERE id = OLD.id;
           INSERT INTO {p}_log(kind, data) VALUES({ROW}, OLD.id);
         END;"
    )
}

fn words(b: &[u8]) -> Vec<u32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect()
}
fn bytes(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// `train_rows` rows spread evenly over the table (the sample of the bake-off's DiskANN3 adapters), prepared, to train the quantizer and to
/// pick the start point.
fn sample(c: &Connection, s: &Settings) -> Res<Vec<f32>> {
    let ids = c
        .prepare("SELECT id FROM items ORDER BY id")?
        .query_map([], |r| r.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let m = ids.len().min(s.train_rows);
    if m == 0 {
        return Err("an index is created over a table that has rows".into());
    }
    let mut out = Vec::with_capacity(m * s.dim);
    let mut q = c.prepare("SELECT v FROM items WHERE id = ?1")?;
    for k in 0..m {
        let id = ids[(k as u128 * ids.len() as u128 / m as u128) as usize];
        let v = q.query_row([id], |r| Ok(db::floats(r.get_ref(0)?.as_blob()?)))?;
        if v.len() != s.dim {
            return Err("a vector of another dimension".into());
        }
        out.extend(s.prepared(v));
    }
    Ok(out)
}

/// Hands the build's freed memory back, as the bake-off's DiskANN3 adapters do, so that they are measured the same way.
fn trim_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: takes no pointer
        unsafe { malloc_trim(0) };
    }
}

/// The tables and triggers of a new index, with its quantizer and start point. The graph is built by the first `bulk`.
pub fn create(c: &Connection, p: &str, s: &Settings) -> Res<()> {
    drop_tables(c, p)?;
    let data = sample(c, s)?;
    let view = rowmajor::Ref::try_from_data(&data, data.len() / s.dim, s.dim)
        .map_err(|e| format!("sample: {e}"))?;
    let std = Positive::<f64>::new(s.scalar_std).map_err(|e| format!("scalar_std: {e}"))?;
    let q = ScalarQuantizationParameters::new(std).train(view);
    let start = <f32 as ComputeMedoid>::compute_medoid(view);
    let coder = Coder::new(q, s.cosine);
    let mut code = vec![0u8; code_bytes(s.dim)];
    coder.encode(&mut code, &start)?;
    let q = &coder.quantizer;
    let mut blob = q.scale().to_le_bytes().to_vec();
    blob.push(u8::from(q.mean_norm().is_some()));
    blob.extend(q.mean_norm().unwrap_or(0.0).to_le_bytes());
    blob.extend(q.shift().iter().flat_map(|x| x.to_le_bytes()));
    write(c, || {
        c.execute_batch(&tables(p))?;
        let put = format!("INSERT INTO {p}_meta(k, v) VALUES(?1, ?2)");
        c.execute(&put, params!["quantizer", blob])?;
        c.execute(&put, params!["start", code])?;
        Ok(())
    })
}

/// Inserts into the graph on `threads` threads; returns the slots, in the order of the rows.
fn insert_all(graph: &Graph, rows: &[(u64, Vec<f32>)], threads: u32) -> Res<Vec<u32>> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<u32>>> = rows.iter().map(|_| Mutex::new(None)).collect();
    let failed = Mutex::new(None);
    let work = || loop {
        let i = next.fetch_add(1, Relaxed);
        if i >= rows.len() || failed.lock().is_some() {
            return;
        }
        match graph.insert(rows[i].0, &rows[i].1) {
            Ok(slot) => *slots[i].lock() = Some(slot),
            Err(e) => {
                failed.lock().get_or_insert(e.to_string());
            }
        }
    };
    std::thread::scope(|sc| {
        for _ in 1..(threads as usize).min(rows.len()) {
            sc.spawn(work);
        }
        work();
    });
    if let Some(e) = failed.into_inner() {
        return Err(format!("insert: {e}").into());
    }
    slots
        .into_iter()
        .map(|s| {
            s.into_inner()
                .ok_or_else(|| "a row was not inserted".into())
        })
        .collect()
}

impl Index {
    /// The memory copy of the index that the database holds. `built`: false for one that `create` has just made.
    pub fn load(c: &Connection, p: &str, s: &Settings, built: bool) -> Res<Index> {
        let meta = |k: &str| -> Res<Vec<u8>> {
            Ok(
                c.query_row(&format!("SELECT v FROM {p}_meta WHERE k = ?1"), [k], |r| {
                    r.get(0)
                })?,
            )
        };
        let (q, start) = (meta("quantizer")?, meta("start")?);
        if q.len() != 9 + 4 * s.dim || start.len() != code_bytes(s.dim) {
            return Err("the index is of another dimension".into());
        }
        let f = |at: usize| f32::from_le_bytes([q[at], q[at + 1], q[at + 2], q[at + 3]]);
        let shift = (0..s.dim).map(|i| f(9 + 4 * i)).collect();
        let quantizer = ScalarQuantizer::new(f(0), shift, (q[4] == 1).then(|| f(5)));
        let graph = Graph {
            store: Store::new(code_bytes(s.dim), s.max_degree),
            coder: Coder::new(quantizer, s.cosine),
            config: s.graph_config()?,
            ids: Default::default(),
            dirty: Default::default(),
        };
        freeze_start(&graph, &start);
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let ix = Index {
            name: p.into(),
            s: s.clone(),
            graph,
            view: Mutex::new(View {
                applied: 0,
                tail: HashMap::new(),
                moving: HashSet::new(),
                stale: HashSet::new(),
                foreign: 0,
            }),
            walk: RwLock::new(()),
            step: Mutex::new(()),
            built: AtomicBool::new(built),
            token: u64::from(std::process::id()) << 32 | NEXT.fetch_add(1, Relaxed),
            counters: Counters::default(),
            #[cfg(test)]
            after_commit: Mutex::new(None),
        };
        snapshot(c, || ix.load_all(c, &mut ix.view.lock()))?;
        Ok(ix)
    }

    /// Everything from the tables, in one snapshot.
    fn load_all(&self, c: &Connection, view: &mut View) -> Res<()> {
        let _w = self.walk.write();
        let p = &self.name;
        let store = &self.graph.store;
        let mut ids = self.graph.ids.lock();
        ids.clear();
        let mut seen = HashSet::new();
        let mut q = c.prepare(&format!("SELECT slot, id, code FROM {p}_code"))?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let (slot, id): (u32, Option<i64>) = (r.get(0)?, r.get(1)?);
            self.put(slot, id, r.get_ref(2)?.as_blob()?, &mut ids)?;
            seen.insert(slot);
        }
        for slot in 1..store.minted() as u32 {
            if !seen.contains(&slot) {
                store.emptied(slot);
            }
        }
        let mut q = c.prepare(&format!("SELECT slot, links FROM {p}_link"))?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            store.write_links(r.get(0)?, &words(r.get_ref(1)?.as_blob()?), true);
        }
        view.tail.clear();
        let mut q = c.prepare(&format!("SELECT id FROM {p}_new"))?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            view.tail.insert(r.get::<_, i64>(0)? as u64, None);
        }
        view.applied = c.query_row(
            &format!("SELECT coalesce(max(seq), 0) FROM {p}_log"),
            [],
            |r| r.get(0),
        )?;
        Ok(())
    }

    /// One slot's row into memory. The caller holds `walk` for writing, or the graph is not shared yet.
    fn put(&self, slot: u32, id: Option<i64>, code: &[u8], ids: &mut HashMap<u64, u32>) -> Res<()> {
        let store = &self.graph.store;
        if code.len() != store.code_bytes || slot == START {
            return Err("a damaged row in the code table".into());
        }
        store.taken(slot);
        store.set_state(slot, WRITING);
        // SAFETY: no reader: `walk` is held for writing
        unsafe { store.code_mut(slot) }.copy_from_slice(code);
        match id {
            Some(id) => {
                store.set_id(slot, id as u64);
                ids.insert(id as u64, slot);
                store.set_state(slot, LIVE);
            }
            None => store.set_state(slot, DEAD),
        }
        Ok(())
    }

    /// The slots that another process wrote.
    fn reload(&self, c: &Connection, slots: &[u32]) -> Res<()> {
        let _w = self.walk.write();
        let p = &self.name;
        let store = &self.graph.store;
        let mut ids = self.graph.ids.lock();
        let mut code =
            c.prepare_cached(&format!("SELECT id, code FROM {p}_code WHERE slot = ?1"))?;
        let mut link = c.prepare_cached(&format!("SELECT links FROM {p}_link WHERE slot = ?1"))?;
        for &slot in slots {
            if store.exists(slot) {
                let old = store.id(slot);
                if ids.get(&old) == Some(&slot) {
                    ids.remove(&old);
                }
            }
            if slot != START {
                let row = code
                    .query_row([slot], |r| {
                        Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Vec<u8>>(1)?))
                    })
                    .optional()?;
                match row {
                    Some((id, b)) => self.put(slot, id, &b, &mut ids)?,
                    None => store.emptied(slot),
                }
            }
            let links: Option<Vec<u8>> = link.query_row([slot], |r| r.get(0)).optional()?;
            store.write_links(slot, &words(&links.unwrap_or_default()), true);
        }
        Ok(())
    }

    /// A row of the user was written: what the graph holds of it is gone, and it is in the tail if it is in `P_new`.
    fn apply_row(&self, c: &Connection, view: &mut View, id: u64) -> Res<()> {
        if let Some(slot) = self.graph.ids.lock().remove(&id)
            && self.graph.store.state(slot) == LIVE
        {
            self.graph.store.set_state(slot, DEAD);
        }
        if view.moving.contains(&id) {
            view.stale.insert(id);
        }
        if self.is_new(c, id)? {
            view.tail.insert(id, None);
        } else {
            view.tail.remove(&id);
        }
        Ok(())
    }

    fn is_new(&self, c: &Connection, id: u64) -> Res<bool> {
        Ok(c.prepare_cached(&format!(
            "SELECT EXISTS(SELECT 1 FROM {}_new WHERE id = ?1)",
            self.name
        ))?
        .query_row([id as i64], |r| r.get(0))?)
    }

    fn log_after(&self, c: &Connection, seq: i64) -> Res<Vec<(i64, i64, rusqlite::types::Value)>> {
        let mut q = c.prepare_cached(&format!(
            "SELECT seq, kind, data FROM {}_log WHERE seq > ?1 ORDER BY seq",
            self.name
        ))?;
        let rows = q.query_map([seq], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Brings memory up to what `c` sees, which holds only committed entries: the caller's snapshot has written nothing.
    fn catch_up(&self, c: &Connection, view: &mut View) -> Res<()> {
        let log = self.log_after(c, view.applied)?;
        if let Some(first) = log.first()
            && first.0 > view.applied + 1
        {
            // entries are gone: this handle was too far behind
            view.foreign += 1;
            return self.load_all(c, view);
        }
        for (seq, kind, data) in log {
            match (kind, data) {
                (ROW, rusqlite::types::Value::Integer(id)) => self.apply_row(c, view, id as u64)?,
                (STEP, rusqlite::types::Value::Blob(b)) => {
                    let bad = "a damaged log entry";
                    let token = u64::from_le_bytes(b.get(..8).ok_or(bad)?.try_into()?);
                    let n = u32::from_le_bytes(b.get(8..12).ok_or(bad)?.try_into()?) as usize;
                    let moved = b.get(12..12 + 8 * n).ok_or(bad)?;
                    if token != self.token {
                        view.foreign += 1;
                        self.reload(c, &words(&b[12 + 8 * n..]))?;
                    }
                    for id in moved.as_chunks::<8>().0 {
                        let id = u64::from_le_bytes(*id);
                        if !self.is_new(c, id)? {
                            view.tail.remove(&id);
                        }
                    }
                }
                _ => return Err("a damaged log entry".into()),
            }
            view.applied = seq;
        }
        Ok(())
    }

    fn encode_row(&self, c: &Connection, id: u64) -> Res<Option<Box<[u8]>>> {
        let v: Option<Vec<f32>> = c
            .prepare_cached("SELECT v FROM items WHERE id = ?1")?
            .query_row([id as i64], |r| Ok(db::floats(r.get_ref(0)?.as_blob()?)))
            .optional()?;
        let Some(v) = v else { return Ok(None) };
        let mut code = vec![0u8; self.graph.store.code_bytes];
        self.graph.coder.encode(&mut code, &self.s.prepared(v))?;
        Ok(Some(code.into()))
    }

    /// Reads the log. A connection with an open transaction gets its changes as an overlay, and nothing is kept of them.
    fn sync(&self, c: &Connection) -> Res<Overlay> {
        let mut view = self.view.lock();
        if c.is_autocommit() {
            snapshot(c, || self.catch_up(c, &mut view))?;
            return Ok(Overlay::default());
        }
        let mut over = Overlay::default();
        for (_, kind, data) in self.log_after(c, view.applied)? {
            if let (ROW, rusqlite::types::Value::Integer(id)) = (kind, data) {
                over.gone.insert(id as u64);
            }
        }
        for &id in &over.gone {
            if self.is_new(c, id)?
                && let Some(code) = self.encode_row(c, id)?
            {
                over.added.push((id, code));
            }
        }
        Ok(over)
    }

    pub fn tail_rows(&self, c: &Connection) -> Res<usize> {
        self.sync(c)?;
        Ok(self.view.lock().tail.len())
    }

    /// The `k` nearest: the new rows by an exact scan of their codes, the graph by the library's search.
    pub fn search(
        &self,
        c: &Connection,
        q: &[f32],
        k: usize,
        effort: usize,
        allows: Option<&(dyn Fn(u64) -> bool + Sync)>,
    ) -> Res<Vec<u64>> {
        let over = self.sync(c)?;
        let q = self.s.prepared(q.to_vec());
        let query = self.graph.coder.query(&q)?;
        let far = |code: &[u8]| self.graph.coder.distance(&query, code).unwrap_or(f32::MAX);
        // inside a transaction the handle may see an older or an uncommitted row: its code is not kept for the others
        let keep = c.is_autocommit();
        let mut found: Vec<(f32, u64)> = Vec::new();
        // the new rows that this search sees: each scored by its code
        let scan = |view: &mut View, found: &mut Vec<(f32, u64)>| -> Res<()> {
            for (&id, code) in view.tail.iter_mut() {
                if over.gone.contains(&id) || allows.is_some_and(|a| !a(id)) {
                    continue;
                }
                let read;
                let code = match code {
                    Some(code) => Some(&*code),
                    None if keep => {
                        *code = self.encode_row(c, id)?;
                        code.as_ref()
                    }
                    None => {
                        read = self.encode_row(c, id)?;
                        read.as_ref()
                    }
                };
                if let Some(code) = code {
                    found.push((far(code), id));
                }
            }
            Ok(())
        };
        let seen = {
            let mut view = self.view.lock();
            scan(&mut view, &mut found)?;
            view.applied
        };
        found.extend(
            over.added
                .iter()
                .filter(|(id, _)| allows.is_none_or(|a| a(*id)))
                .map(|(id, code)| (far(code), *id)),
        );
        {
            let walk = self.walk.read();
            // rows that this handle's open transaction changed are dropped from the walk's result: ask for that many more
            let wide = k + {
                let map = self.graph.ids.lock();
                over.gone.iter().filter(|id| map.contains_key(id)).count()
            };
            let mut ids = vec![0u64; wide];
            let mut d = vec![0.0f32; wide];
            let mut l = effort.max(wide);
            let n = loop {
                let knn = Knn::new(l, Some(1))?;
                if let Some(a) = allows {
                    break self.graph.search_allowed(&q, knn, a, &mut ids, &mut d)?;
                }
                let n = self.graph.search(&q, knn, &mut ids, &mut d)?;
                // deleted rows that wait for their repair take places in the search list: widen it when they leave too few
                if n >= wide.min(self.graph.ids.lock().len()) || l >= self.graph.store.minted() {
                    break n;
                }
                l *= 4;
            };
            // never `view` under `walk`: `catch_up` takes them in the other order
            drop(walk);
            // A row that changed while a step was inserting it is not taken from the graph: the step has not yet seen that. Every other row that a
            // step is putting in is taken: its commit is visible to readers (the WAL checkpoint runs inside COMMIT) before the step is over,
            // and by then the row has left the tail.
            let mut view = self.view.lock();
            // another thread applied commits during the walk: a row rewritten since the scan is rejected below as a graph node, so the new
            // rows are scored again. A row that has left the tail since keeps its score.
            if view.applied != seen {
                // what this handle's open transaction added is not in `view`: it stays
                found.retain(|(_, id)| over.gone.contains(id) || !view.tail.contains_key(id));
                scan(&mut view, &mut found)?;
            }
            let map = self.graph.ids.lock();
            found.extend(
                ids.into_iter()
                    .zip(d)
                    .take(n)
                    .filter(|(id, _)| {
                        !over.gone.contains(id)
                            && !view.stale.contains(id)
                            && map
                                .get(id)
                                .is_some_and(|&s| self.graph.store.state(s) == LIVE)
                    })
                    .map(|(id, d)| (d, id)),
            );
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut out = Vec::with_capacity(k);
        for (_, id) in found {
            if out.len() == k {
                break;
            }
            if !out.contains(&id) {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// One step: repairs deleted rows and moves new ones into the graph, `batch` of each at most. A kind with less than a batch waits,
    /// unless `all`. True when it did something.
    pub fn step(&self, c: &Connection, all: bool) -> Res<bool> {
        let _one = self.step.lock();
        let p = &self.name;
        let batch = self.s.batch;
        // ---- what there is to do, in one snapshot with the log applied up to it
        let (dead, moves, foreign) = {
            let mut view = self.view.lock();
            let (dead, moves) = snapshot(c, || {
                self.catch_up(c, &mut view)?;
                let mut q = c.prepare_cached(&format!(
                    "SELECT slot FROM {p}_code WHERE id IS NULL LIMIT ?1"
                ))?;
                let mut dead = q
                    .query_map([batch as i64], |r| r.get::<_, u32>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                if !all && dead.len() < batch {
                    dead.clear();
                }
                let mut q = c.prepare_cached(&format!(
                    "SELECT n.id, i.v FROM {p}_new n JOIN items i ON i.id = n.id ORDER BY n.seq LIMIT ?1"
                ))?;
                let mut moves = q
                    .query_map([batch as i64], |r| {
                        Ok((
                            r.get::<_, i64>(0)? as u64,
                            db::floats(r.get_ref(1)?.as_blob()?),
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                if !all && moves.len() < batch {
                    moves.clear();
                }
                Ok((dead, moves))
            })?;
            view.moving = moves.iter().map(|m| m.0).collect();
            view.stale.clear();
            // a row in P_new has no place in the graph
            let mut ids = self.graph.ids.lock();
            for (id, _) in &moves {
                if let Some(slot) = ids.remove(id)
                    && self.graph.store.state(slot) == LIVE
                {
                    self.graph.store.set_state(slot, DEAD);
                }
            }
            (dead, moves, view.foreign)
        };
        if dead.is_empty() && moves.is_empty() {
            // writes that never add up to a batch must not let the log grow
            let long: bool = c
                .prepare_cached(&format!(
                    // two subqueries: SQLite answers one `min` or `max` from the key, two in one query by a scan
                    "SELECT ifnull((SELECT max(seq) FROM {p}_log) - (SELECT min(seq) FROM {p}_log), 0) >= 2 * {LOG_KEPT}"
                ))?
                .query_row([], |r| r.get(0))?;
            if long {
                write(c, || self.trim_log(c))?;
            }
            return Ok(false);
        }
        // ---- the graph work, with no lock of the database
        let store = &self.graph.store;
        let prepared: Vec<(u64, Vec<f32>)> = moves
            .iter()
            .map(|(id, v)| (*id, self.s.prepared(v.clone())))
            .collect();
        let slots = {
            let _r = self.walk.read();
            for &slot in &dead {
                if store.state(slot) == DEAD {
                    self.graph.delete(slot)?;
                }
            }
            insert_all(&self.graph, &prepared, self.s.threads)?
        };
        // ---- the rows, under the write lock
        begin(c)?;
        let locked = Instant::now();
        let done = self.commit_step(c, &dead, &moves, &slots, foreign);
        match done {
            Ok(true) => commit(c)?,
            Ok(false) => c.execute_batch("ROLLBACK")?,
            Err(e) => {
                // SQLite may have rolled back already: the step's own error is the one to report
                let _ = c.execute_batch("ROLLBACK");
                return Err(e);
            }
        }
        #[cfg(test)]
        if let Some(f) = self.after_commit.lock().take() {
            f(self);
        }
        self.counters
            .longest_lock_us
            .fetch_max(locked.elapsed().as_micros() as u64, Relaxed);
        self.view.lock().moving.clear();
        store.advance();
        self.counters.steps.fetch_add(1, Relaxed);
        Ok(true)
    }

    /// False: another process has stepped since this one read; the memory copy is loaded again and nothing is written.
    fn commit_step(
        &self,
        c: &Connection,
        dead: &[u32],
        moves: &[(u64, Vec<f32>)],
        slots: &[u32],
        foreign: u64,
    ) -> Res<bool> {
        let p = &self.name;
        let store = &self.graph.store;
        {
            // not held while the rows are written: every search takes it. Under the write lock no other commit can add to the log.
            let mut view = self.view.lock();
            // nothing is written yet and the lock is held, so every entry of the log is committed
            self.catch_up(c, &mut view)?;
            if view.foreign != foreign {
                self.load_all(c, &mut view)?;
                self.graph.dirty.lock().clear();
                self.counters.discarded.fetch_add(1, Relaxed);
                return Ok(false);
            }
        }
        let mut same = c.prepare_cached(&format!(
            "SELECT i.v = ?2 FROM {p}_new n JOIN items i ON i.id = n.id WHERE n.id = ?1"
        ))?;
        let mut code = c.prepare_cached(&format!(
            "INSERT OR REPLACE INTO {p}_code(slot, id, code) VALUES(?1, ?2, ?3)"
        ))?;
        let mut taken = c.prepare_cached(&format!("DELETE FROM {p}_new WHERE id = ?1"))?;
        let mut moved = Vec::new();
        {
            let _r = self.walk.read();
            let _g = store.epochs.enter();
            // the id map is locked for each change, not over the SQL: a search waits for it while it holds `view`
            for ((id, v), &slot) in moves.iter().zip(slots) {
                let still = same
                    .query_row(params![*id as i64, db::blob(v)], |r| r.get::<_, bool>(0))
                    .optional()?
                    == Some(true);
                let bytes = store.code(slot).ok_or("a new slot without a code")?;
                if still {
                    code.execute(params![slot, *id as i64, bytes])?;
                    taken.execute([*id as i64])?;
                    self.graph.ids.lock().insert(*id, slot);
                    store.set_state(slot, LIVE);
                    moved.push(*id);
                } else {
                    // written or deleted while it was inserted: a node with no row, repaired later; the newer version stays in P_new
                    code.execute(params![slot, None::<i64>, bytes])?;
                    {
                        let mut ids = self.graph.ids.lock();
                        if ids.get(id) == Some(&slot) {
                            ids.remove(id);
                        }
                    }
                    store.set_state(slot, DEAD);
                    self.counters.discarded.fetch_add(1, Relaxed);
                }
            }
        }
        {
            // after `walk` is given back: a search takes `view` first
            let mut view = self.view.lock();
            for id in &moved {
                view.stale.remove(id);
            }
        }
        let mut touched: HashSet<u32> = std::mem::take(&mut *self.graph.dirty.lock());
        touched.extend(dead.iter().chain(slots));
        self.write_slots(c, &touched)?;
        let touched: Vec<u32> = touched.into_iter().collect();
        let mut entry = self.token.to_le_bytes().to_vec();
        entry.extend((moved.len() as u32).to_le_bytes());
        entry.extend(moved.iter().flat_map(|i| i.to_le_bytes()));
        entry.extend(bytes(&touched));
        c.prepare_cached(&format!(
            "INSERT INTO {p}_log(kind, data) VALUES({STEP}, ?1)"
        ))?
        .execute([entry])?;
        self.trim_log(c)?;
        self.counters.moved.fetch_add(moved.len() as u64, Relaxed);
        self.counters.repaired.fetch_add(dead.len() as u64, Relaxed);
        Ok(true)
    }

    /// Drops the log entries that only a handle far behind would still want.
    fn trim_log(&self, c: &Connection) -> Res<()> {
        let p = &self.name;
        c.prepare_cached(&format!(
            "DELETE FROM {p}_log WHERE seq <= (SELECT max(seq) FROM {p}_log) - {LOG_KEPT}"
        ))?
        .execute([])?;
        Ok(())
    }

    /// The link rows of `slots` as memory has them; a slot that was freed loses its rows.
    fn write_slots<'a>(&self, c: &Connection, slots: impl IntoIterator<Item = &'a u32>) -> Res<()> {
        let p = &self.name;
        let store = &self.graph.store;
        let mut put = c.prepare_cached(&format!(
            "INSERT INTO {p}_link(slot, links) VALUES(?1, ?2) ON CONFLICT(slot) DO UPDATE SET links = ?2"
        ))?;
        let mut drop_link = c.prepare_cached(&format!("DELETE FROM {p}_link WHERE slot = ?1"))?;
        let mut drop_code = c.prepare_cached(&format!("DELETE FROM {p}_code WHERE slot = ?1"))?;
        let mut list = Vec::new();
        for &slot in slots {
            if matches!(store.state(slot), LIVE | DEAD | FROZEN) {
                store.links(slot, &mut list);
                put.execute(params![slot, bytes(&list)])?;
            } else {
                drop_link.execute([slot])?;
                drop_code.execute([slot])?;
            }
        }
        Ok(())
    }

    /// The first build: the rows of the table into the memory graph, with no lock of the database, then the graph into its tables in short
    /// transactions. Rows that are written meanwhile are in `P_new` and are moved by the steps that follow.
    pub fn bulk(&self, c: &Connection, stop: &AtomicBool) -> Res<()> {
        if self.built.load(Relaxed) {
            return Ok(());
        }
        let _one = self.step.lock();
        let p = &self.name;
        let mut last = i64::MIN;
        loop {
            let chunk = c
                // a row in P_new was written since the index was created: a step moves it
                .prepare_cached(&format!(
                    "SELECT id, v FROM items WHERE id > ?1 AND id NOT IN (SELECT id FROM {p}_new) ORDER BY id LIMIT 4096"
                ))?
                .query_map([last], |r| {
                    Ok((
                        r.get::<_, i64>(0)? as u64,
                        db::floats(r.get_ref(1)?.as_blob()?),
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let Some(end) = chunk.last() else { break };
            last = end.0 as i64;
            let rows: Vec<(u64, Vec<f32>)> = chunk
                .into_iter()
                .map(|(id, v)| (id, self.s.prepared(v)))
                .collect();
            for part in rows.chunks(256) {
                if stop.load(Relaxed) {
                    return Ok(());
                }
                let _r = self.walk.read();
                insert_all(&self.graph, part, self.s.threads)?;
            }
        }
        let minted = self.graph.store.minted() as u32;
        let store = &self.graph.store;
        for from in (0..minted).step_by(PERSIST as usize) {
            let slots: Vec<u32> = (from..minted.min(from + PERSIST)).collect();
            write(c, || {
                // a row that was written or deleted since it was read has no place in the graph
                let mut stale = c.prepare_cached(&format!(
                    "SELECT EXISTS(SELECT 1 FROM {p}_new WHERE id = ?1) OR NOT EXISTS(SELECT 1 FROM items WHERE id = ?1)"
                ))?;
                let mut put = c.prepare_cached(&format!(
                    "INSERT INTO {p}_code(slot, id, code) VALUES(?1, ?2, ?3)"
                ))?;
                let _r = self.walk.read();
                let _g = store.epochs.enter();
                let mut ids = self.graph.ids.lock();
                for &slot in slots.iter().filter(|s| **s != START) {
                    let Some(bytes) = store.code(slot) else {
                        continue;
                    };
                    let id = store.id(slot);
                    let gone = store.state(slot) == DEAD
                        || stale.query_row([id as i64], |r| r.get::<_, bool>(0))?;
                    if gone {
                        if ids.get(&id) == Some(&slot) {
                            ids.remove(&id);
                        }
                        store.set_state(slot, DEAD);
                    }
                    put.execute(params![slot, (!gone).then_some(id as i64), bytes])?;
                }
                drop(ids);
                self.write_slots(c, &slots)
            })?;
        }
        self.graph.dirty.lock().clear();
        self.built.store(true, Relaxed);
        trim_heap();
        Ok(())
    }

    pub fn built(&self) -> bool {
        self.built.load(Relaxed)
    }

    pub fn writer_stepped(&self) {
        self.counters.writer_steps.fetch_add(1, Relaxed);
    }

    pub fn stats(&self, c: &Connection) -> Res<Value> {
        let tail = self.tail_rows(c)?;
        let n = &self.counters;
        let get = |a: &AtomicU64| a.load(Relaxed);
        Ok(json!({
            "adapter": "DiskANN3 in SQLite tables", "tail_rows": tail, "slots": self.graph.store.minted() - 1,
            "steps": get(&n.steps), "moved": get(&n.moved), "repaired": get(&n.repaired), "discarded": get(&n.discarded),
            "writer_steps": get(&n.writer_steps), "longest_lock_us": get(&n.longest_lock_us),
        }))
    }
}

/// The index of a database, by file and name: one memory copy and one maintenance thread for every handle of the process.
pub struct Shared {
    pub ix: Arc<Index>,
    stop: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Shared {
    pub fn start(ix: Index, conn: Connection) -> Shared {
        let ix = Arc::new(ix);
        let stop = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let (i, s, e) = (ix.clone(), stop.clone(), error.clone());
        let thread = std::thread::spawn(move || {
            while !s.load(Relaxed) {
                // a build that was told to stop leaves no half-built graph to step on
                let done = i.bulk(&conn, &s).and_then(|()| {
                    if i.built() {
                        i.step(&conn, false)
                    } else {
                        Ok(false)
                    }
                });
                match done {
                    Ok(true) => {}
                    Ok(false) => std::thread::sleep(Duration::from_millis(20)),
                    Err(x) => {
                        crate::engine::maint_failed(&x.to_string());
                        *e.lock() = Some(x.to_string());
                        return;
                    }
                }
            }
        });
        Shared {
            ix,
            stop,
            error,
            thread: Some(thread),
        }
    }

    pub fn check(&self) -> Res<()> {
        if let Some(e) = &*self.error.lock() {
            return Err(format!("maintenance failed: {e}").into());
        }
        // a panic fills no error: a thread that is gone would otherwise be waited for forever
        if self.thread.as_ref().is_some_and(|t| t.is_finished()) {
            return Err("the maintenance thread is gone".into());
        }
        Ok(())
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take()
            && t.join().is_err()
        {
            crate::engine::maint_failed("the maintenance thread panicked");
        }
    }
}

pub fn has_index(c: &Connection, p: &str) -> Res<bool> {
    exists(c, &format!("{p}_meta"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{Change, Durability};

    const DIM: usize = 32;

    fn row(i: u64) -> Vec<f32> {
        // a fixed pseudo-random vector per number (splitmix64)
        let mut x = i.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        (0..DIM)
            .map(|_| {
                x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut z = x;
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                ((z ^ (z >> 31)) >> 40) as f32 / 16_777_216.0 - 0.5
            })
            .collect()
    }

    fn add(ids: std::ops::Range<u64>) -> Vec<Change> {
        ids.map(|id| Change::Add {
            id,
            owner: 0,
            v: row(id),
        })
        .collect()
    }

    /// Deleted rows stay in the graph until a step repairs them: a search whose list they fill must still return `k` rows.
    #[test]
    fn deleted_rows_that_wait_for_repair_do_not_shorten_a_search() {
        let dir = std::env::temp_dir().join(format!("dbtest-dann-dead-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let c = db::open(&db::file(&dir), Durability::Normal, true).unwrap();
        db::create_schema(&c).unwrap();
        db::transaction(&c, &add(1..501)).unwrap();
        let s = Settings::parse(DIM, "cos", 2, "{}").unwrap();
        create(&c, "dann", &s).unwrap();
        let ix = Index::load(&c, "dann", &s, false).unwrap();
        ix.bulk(&c, &AtomicBool::new(false)).unwrap();
        let near = ix.search(&c, &row(7), 10, 768, None).unwrap();
        let gone: Vec<Change> = near.iter().map(|&id| Change::Delete { id }).collect();
        db::transaction(&c, &gone).unwrap();
        let got = ix.search(&c, &row(7), 10, 10, None).unwrap();
        assert_eq!(got.len(), 10, "{got:?}");
        assert!(got.iter().all(|id| !near.contains(id)), "{got:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A search between a step's commit (visible to readers at once: the WAL checkpoint runs inside COMMIT) and the end of the step must find
    /// the rows that the step moved, which have left the tail.
    #[test]
    fn rows_are_found_between_a_steps_commit_and_its_end() {
        let dir = std::env::temp_dir().join(format!("dbtest-dann-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = db::file(&dir);
        let open = || db::open(&path, Durability::Normal, true).unwrap();
        let c = open();
        db::create_schema(&c).unwrap();
        db::transaction(&c, &add(1..501)).unwrap();
        let s = Settings::parse(DIM, "cos", 2, "{}").unwrap();
        create(&c, "dann", &s).unwrap();
        let ix = Index::load(&c, "dann", &s, false).unwrap();
        ix.bulk(&c, &AtomicBool::new(false)).unwrap();
        // fewer than a batch, so one step takes all of them
        db::transaction(&c, &add(1001..1021)).unwrap();
        assert_eq!(ix.tail_rows(&c).unwrap(), 20);

        let ran = Arc::new(AtomicBool::new(false));
        let (done, file) = (ran.clone(), path.clone());
        *ix.after_commit.lock() = Some(Box::new(move |ix| {
            std::thread::scope(|sc| {
                for t in 0..4u64 {
                    let file = &file;
                    sc.spawn(move || {
                        let r = db::open(file, Durability::Normal, false).unwrap();
                        for id in (1001 + t..1021).step_by(4) {
                            let got = ix.search(&r, &row(id), 10, 768, None).unwrap();
                            assert!(got.contains(&id), "row {id} is lost: {got:?}");
                        }
                        assert_eq!(ix.tail_rows(&r).unwrap(), 0, "the rows left the tail");
                    });
                }
            });
            done.store(true, Relaxed);
        }));
        assert!(ix.step(&c, true).unwrap());
        assert!(ran.load(Relaxed));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
