//! tiervec's own way: its SQLite adapter over the `items` table (the vectors stay in the host column; segments, marks and the change log are
//! tables of the same file; its triggers record updates and deletes). Maintenance runs on a second thread with its own connection.
use crate::db::{self, Change};
use crate::engine::{Config, Engine, Filter, Opened};
use bakeoff_stream::Res;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tiervec::{Config as TvConfig, IdFilter, Metric, Scratch, SearchParams, SqliteIndex};

/// the parameters of the bake-off's tiervec (8-bit codes only, insert merge)
const DEFAULT_PARAMS: &str = r#"{"graph.sq8": true, "graph.sq8Only": true, "mergeMode": "INSERT"}"#;

struct Maint {
    stop: Arc<AtomicBool>,
    /// passes in a row that found nothing to do
    idle: Arc<AtomicU64>,
    error: Arc<Mutex<Option<String>>>,
    h: Option<JoinHandle<()>>,
}
impl Maint {
    fn start(cfg: &Config, ix: Arc<SqliteIndex>) -> Res<Maint> {
        let c = db::open(&db::file(&cfg.dir), cfg.sync, true)?;
        let (stop, idle) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicU64::new(0)),
        );
        let error = Arc::new(Mutex::new(None));
        let (s, i, e) = (stop.clone(), idle.clone(), error.clone());
        let h = std::thread::spawn(move || {
            while !s.load(Relaxed) {
                match ix.maintain(&c) {
                    Ok(m) if m.sealed + m.merged + m.settled > 0 => i.store(0, Relaxed),
                    Ok(_) => {
                        i.fetch_add(1, Relaxed);
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    // another writer held the lock too long: try again
                    Err(x)
                        if x.to_string().contains("locked") || x.to_string().contains("busy") =>
                    {
                        i.store(0, Relaxed);
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(x) => {
                        crate::engine::maint_failed(&x.to_string());
                        *e.lock().unwrap() = Some(x.to_string());
                        return;
                    }
                }
            }
        });
        Ok(Maint {
            stop,
            idle,
            error,
            h: Some(h),
        })
    }
    fn check(&self) -> Res<()> {
        // a panic fills no error: a thread that is gone would otherwise be waited for forever
        if self.h.as_ref().is_some_and(JoinHandle::is_finished)
            && self.error.lock().unwrap().is_none()
        {
            return Err("the maintenance thread is gone".into());
        }
        match &*self.error.lock().unwrap() {
            Some(e) => Err(format!("maintain failed: {e}").into()),
            None => Ok(()),
        }
    }
}
impl Drop for Maint {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(h) = self.h.take()
            && h.join().is_err()
        {
            crate::engine::maint_failed("the maintenance thread panicked");
        }
    }
}

struct One {
    name: String,
    ix: Arc<SqliteIndex>,
    maint: Maint,
}

pub struct Tiervec {
    cfg: Config,
    tv: TvConfig,
    w: Connection,
    r: Connection,
    cur: Option<One>,
    next: Option<One>,
    scratch: Scratch,
    /// the owner of each live id and the rows of each owner: what the tag filter walks with, the same that the adapters of the common way keep
    owners: HashMap<i64, u32>,
    counts: HashMap<u32, u64>,
}

struct Tag<'a> {
    owners: &'a HashMap<i64, u32>,
    tag: u32,
    n: u64,
}
impl IdFilter for Tag<'_> {
    fn allows(&self, id: i64) -> bool {
        self.owners.get(&id) == Some(&self.tag)
    }
    fn allowed_count(&self) -> Option<u64> {
        Some(self.n)
    }
}
struct Set(std::collections::HashSet<u64>);
impl IdFilter for Set {
    fn allows(&self, id: i64) -> bool {
        self.0.contains(&(id as u64))
    }
    fn allowed_count(&self) -> Option<u64> {
        Some(self.0.len() as u64)
    }
}

/// Runs `f` again while the other writer (the maintenance thread) holds the database longer than the busy timeout.
fn locked<T, E: std::fmt::Display>(mut f: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    loop {
        match f() {
            Err(e) if e.to_string().contains("database is locked") => {
                std::thread::sleep(Duration::from_millis(10))
            }
            done => return done,
        }
    }
}

fn tv_config(params: &str, threads: u32) -> Res<TvConfig> {
    let text = if params.trim() == "{}" {
        DEFAULT_PARAMS
    } else {
        params
    };
    let v: Value = serde_json::from_str(text)?;
    let mut map: BTreeMap<String, String> = TvConfig::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, val) in v.as_object().ok_or("--params is a JSON object")? {
        if !map.contains_key(k) {
            return Err(format!("--params: tiervec has no setting `{k}`").into());
        }
        map.insert(
            k.clone(),
            val.as_str().map_or_else(|| val.to_string(), str::to_string),
        );
    }
    map.insert("buildThreads".into(), threads.to_string());
    Ok(TvConfig::from_map(map)?)
}

const CURRENT: &str = "SELECT v FROM meta WHERE k = 'index'";

impl Tiervec {
    pub fn open(cfg: &Config, fresh: bool) -> Res<(Tiervec, Opened)> {
        let w = db::open(&db::file(&cfg.dir), cfg.sync, true)?;
        let r = db::open(&db::file(&cfg.dir), cfg.sync, false)?;
        let mut e = Tiervec {
            cfg: cfg.clone(),
            tv: tv_config(&cfg.params, cfg.threads)?,
            w,
            r,
            cur: None,
            next: None,
            scratch: Scratch::new(),
            owners: HashMap::new(),
            counts: HashMap::new(),
        };
        if fresh {
            return Ok((e, Opened::default()));
        }
        let name: String = e.w.query_row(CURRENT, [], |r| r.get(0))?;
        // a kill during a rebuild leaves the unfinished index behind
        let other = if name == "ix" { "ix2" } else { "ix" };
        if e.exists(other)? {
            locked(|| SqliteIndex::drop_index(&e.w, other))?;
        }
        let ix = Arc::new(SqliteIndex::open(&e.w, &name, e.tv.clone())?);
        let maint = Maint::start(cfg, ix.clone())?;
        e.cur = Some(One { name, ix, maint });
        Ok((
            e,
            Opened {
                source: "native".into(),
                replayed: 0,
            },
        ))
    }

    fn exists(&self, name: &str) -> Res<bool> {
        Ok(self.w.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [format!("{name}_tv_manifest")],
            |r| r.get(0),
        )?)
    }

    /// The tag filter's map is read from the table at the first use: an open does not pay for it unless a tag search asks.
    fn load_owners(&mut self) -> Res<()> {
        if !self.owners.is_empty() {
            return Ok(());
        }
        let mut s = self.r.prepare("SELECT id, owner FROM items")?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            let (id, o): (i64, u32) = (r.get(0)?, r.get(1)?);
            self.owners.insert(id, o);
            *self.counts.entry(o).or_default() += 1;
        }
        Ok(())
    }

    fn search_with(
        &mut self,
        q: &[f32],
        k: usize,
        effort: f64,
        filter: Option<&dyn IdFilter>,
    ) -> Res<Vec<u64>> {
        let cur = self.cur.as_ref().ok_or("no index")?;
        let ef = effort as usize;
        let mut p = SearchParams::new(k, ef).compact_ef(ef);
        if let Some(f) = filter {
            p = p.filter(f);
        }
        let hits = cur.ix.search(&self.r, q, &p, &mut self.scratch)?;
        Ok(hits.iter().map(|h| h.id as u64).collect())
    }
}

impl Engine for Tiervec {
    fn update_in_place(&self) -> &'static str {
        // the adapter's update trigger marks the row as changed: its old place in the index is dead, the new vector waits to be sealed or added
        "delete and add"
    }

    fn search_beside_writer(&mut self, changes: &[Change], q: &[f32]) -> Res<&'static str> {
        let ix = self.cur.as_ref().ok_or("no index")?.ix.clone();
        let (w, r, scratch) = (&self.w, &self.r, &mut self.scratch);
        let mut found = false;
        db::rolled_back(w, changes, || {
            found = ix
                .search(r, q, &SearchParams::new(10, 80).compact_ef(80), scratch)
                .inspect_err(|e| eprintln!("search beside a writer: {e}"))
                .is_ok();
            Ok(())
        })?;
        Ok(if found { "works" } else { "fails" })
    }

    fn write_rolled_back(&mut self, changes: &[Change]) -> Res<()> {
        let ix = self.cur.as_ref().ok_or("no index")?.ix.clone();
        let v = changes.iter().find_map(|c| match c {
            Change::Add { v, .. } | Change::Update { v, .. } => Some(v.clone()),
            _ => None,
        });
        let (w, scratch) = (&self.w, &mut self.scratch);
        // a search inside the open transaction, so that the handle has seen what is then rolled back
        db::rolled_back(w, changes, || {
            if let Some(v) = &v {
                ix.search(w, v, &SearchParams::new(10, 80).compact_ef(80), scratch)?;
            }
            Ok(())
        })
    }

    fn write(&mut self, changes: &[Change]) -> Res<()> {
        db::transaction(&self.w, changes)?;
        if !self.owners.is_empty() {
            for ch in changes {
                match ch {
                    Change::Add { id, owner, .. } => {
                        self.owners.insert(*id as i64, *owner);
                        *self.counts.entry(*owner).or_default() += 1;
                    }
                    Change::Delete { id } => {
                        if let Some(o) = self.owners.remove(&(*id as i64)) {
                            *self.counts.entry(o).or_default() -= 1;
                        }
                    }
                    Change::Update { .. } | Change::Doc { .. } => {}
                }
            }
        }
        for one in [&self.cur, &self.next].into_iter().flatten() {
            one.maint.check()?;
        }
        Ok(())
    }

    fn search(&mut self, q: &[f32], k: usize, effort: f64) -> Res<Vec<u64>> {
        self.search_with(q, k, effort, None)
    }

    fn search_filtered(
        &mut self,
        q: &[f32],
        k: usize,
        effort: f64,
        owner: u32,
        share: f64,
        how: Filter,
    ) -> Res<Vec<u64>> {
        match how {
            Filter::Post => {
                let wide = ((2.0 * k as f64 / share).ceil() as usize).max(k);
                let ids = self.search_with(q, wide, effort.max(wide as f64), None)?;
                db::keep_allowed(&self.r, &ids, owner, k)
            }
            Filter::Set => {
                let set = Set(db::allowed(&self.r, owner)?);
                self.search_with(q, k, effort, Some(&set))
            }
            Filter::Tag => {
                self.load_owners()?;
                let owners = std::mem::take(&mut self.owners);
                let n = self.counts.get(&owner).copied().unwrap_or(0);
                let got = self.search_with(
                    q,
                    k,
                    effort,
                    Some(&Tag {
                        owners: &owners,
                        tag: owner,
                        n,
                    }),
                );
                self.owners = owners;
                got
            }
        }
    }

    fn filters(&self) -> Vec<Filter> {
        vec![Filter::Post, Filter::Tag, Filter::Set]
    }

    fn start_build(&mut self) -> Res<()> {
        let name = match &self.cur {
            Some(c) if c.name == "ix" => "ix2",
            _ => "ix",
        };
        let metric = if self.cfg.metric == "l2" {
            Metric::L2
        } else {
            Metric::Cosine
        };
        let ix = Arc::new(locked(|| {
            SqliteIndex::create_over(
                &self.w,
                name,
                "items",
                "v",
                self.cfg.dim,
                metric,
                self.tv.clone(),
            )
        })?);
        let maint = Maint::start(&self.cfg, ix.clone())?;
        self.next = Some(One {
            name: name.into(),
            ix,
            maint,
        });
        Ok(())
    }

    fn build_step(&mut self) -> Res<bool> {
        let Some(next) = &self.next else {
            return Ok(true);
        };
        next.maint.check()?;
        // before the first segment every row of the table is the tail: `tail_rows` would read the whole table, here on the thread that
        // serves the writes and searches
        if next.ix.segment_count(&self.r)? == 0 {
            return Ok(false);
        }
        // current once maintenance has sealed the rows down to an ordinary tail
        if next.ix.tail_rows(&self.r)? > 2 * self.tv.tail_limit as usize {
            return Ok(false);
        }
        let next = self.next.take().ok_or("no build")?;
        db::retry(|| {
            self.w.execute(
                "INSERT INTO meta(k, v) VALUES('index', ?1) ON CONFLICT(k) DO UPDATE SET v = ?1",
                [&next.name],
            )
        })?;
        if let Some(old) = self.cur.replace(next) {
            drop(old.maint);
            locked(|| SqliteIndex::drop_index(&self.w, &old.name))?;
        }
        Ok(true)
    }

    fn pending(&mut self) -> Res<u64> {
        // not reported for this way (`run.rs`): before the first segment the answer is the whole table, and to count it reads every page
        Ok(0)
    }

    fn settle(&mut self) -> Res<()> {
        while !self.build_step()? {
            std::thread::sleep(Duration::from_millis(20));
        }
        if let Some(c) = &self.cur {
            // two passes in a row with nothing to seal, merge, or settle, the second one begun after this: counted, not sampled, so that no
            // length of a pass keeps it from being seen
            c.maint.idle.store(0, Relaxed);
            while c.maint.idle.load(Relaxed) < 2 {
                std::thread::sleep(Duration::from_millis(5));
                c.maint.check()?;
            }
        }
        Ok(())
    }

    fn close(&mut self) -> Res<Value> {
        self.settle()?;
        Ok(json!({}))
    }

    fn stats(&mut self) -> Res<Value> {
        let Some(c) = &self.cur else {
            return Ok(Value::Null);
        };
        Ok(
            json!({"adapter": "tiervec SqliteIndex", "segments": c.ix.segment_count(&self.r)?, "tail_rows": c.ix.tail_rows(&self.r)?}),
        )
    }

    fn files_bytes(&self) -> u64 {
        0
    }
}
