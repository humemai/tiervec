//! Prototype for humemai/tiervec#723: DiskANN3's graph with 8-bit codes in RAM as a cache over a SQLite table.
//!
//! * The user's table `base(id INTEGER PRIMARY KEY, v BLOB)` holds the exact vectors, once.
//! * Triggers on `base` add one row to `dk_log(seq, id, tag)` for every changed id, in the user's own transaction. Writes are plain SQL:
//!   this adapter has no write call, so commit, rollback and savepoints are SQLite's.
//! * `dk_log` has no `op` column: the current state of an id is read from `base` (present: put, absent: delete). It has a random `tag`
//!   because SQLite hands out the `seq` of a rolled-back row again, and a restored backup can reach the same `seq` with other rows.
//! * A search answers for the view of the user's connection. The graph may lack rows of that view (the log rows after `applied`) or be
//!   newer than it (rows that the applying side read in a later view, kept in `History::changes`). Both sets of ids are hidden in the
//!   graph and compared exactly with the vectors of this view; the graph's other candidates are reranked with the vectors of `base`.
//!   When the view and the graph cannot be related (a view older than the history kept here, a log that another process trimmed past
//!   the graph, a restored backup), the search compares every row of `base`.
//! * The committed rows go into the graph on the caller's thread after the commit, or on a background thread (`Apply`). Either way,
//!   with a connection of its own that only reads `base` and `dk_log` while it applies committed changes to the graph. It
//!   writes to the database only to trim the log after a snapshot.
//!
//! Not production code: the quantizer is trained once, no filters. Several `Index`es (and processes) may open one database: one of
//! them holds the lock of `<database>.dkindex.lock` and is the only one that saves the graph and trims the log.
pub mod graph;
pub mod snapshot;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{
    AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed, Ordering::SeqCst,
};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use diskann::utils::VectorRepr;
use diskann_quantization::num::Positive;
use diskann_quantization::scalar::train::ScalarQuantizationParameters;
use diskann_utils::views::rowmajor;
use diskann_vector::DistanceFunction;
use diskann_vector::distance::Metric;
use rusqlite::{Connection, OptionalExtension, params};

pub use graph::{Build, Walk};
use graph::{Graph, Slots};
use snapshot::Anchor;

pub type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// The bound of `Options::sigmas` ends a search only while the rows that it has read keep to their deviations: the root mean square of
/// (expected - exact) / deviation, counted only where the exact distance lies below the expected one, is at most this. The rule and the
/// two figures are those of tiervec's SQLite adapter, which counts both directions; here the quantizer's clamping puts many estimates of
/// cosine far below the exact distance, which hides no row and would end no search early.
const MOST_RMS: f32 = 1.5;
/// the rows that are read before that mean is trusted
const LEAST_READS: usize = 8;

#[derive(Clone)]
pub struct Options {
    pub dim: usize,
    /// squared L2; otherwise cosine (vectors are made unit length, distances are 1 - cos)
    pub l2: bool,
    pub build: Build,
    /// size of the search list
    pub l_search: usize,
    /// the most graph candidates that a search considers for reading their exact vectors from `base`
    pub rerank: usize,
    /// a candidate is left unread when its estimated distance less this many standard deviations of the error of its code is above the
    /// `k`-th exact distance read so far; 0 reads every candidate up to `rerank`
    pub sigmas: f32,
    /// a snapshot is written when the rows changed since the last one exceed this share of the live rows
    pub snapshot_share: f64,
    /// a close writes a snapshot when more than a tenth of `snapshot_share` changed, so that the next open has next to nothing to
    /// replay; after a crash the open replays up to `snapshot_share` of the rows
    pub save_on_close: bool,
    /// a pass that removes edges to deleted slots starts when they exceed this share of the live rows
    pub consolidate_share: f64,
    /// threads of a build and of the replay at open
    pub threads: usize,
    /// below this many rows there is no graph, and a search compares every row of `base`
    pub min_rows: usize,
    pub apply: Apply,
    /// how `search_filtered` walks the graph
    pub walk: Walk,
    /// `search_filtered` compares the allowed rows exactly, without the graph, when they are at most this many, or at most 2% of the
    /// rows of the graph (below that share the walk's recall falls, and an exact comparison is about 2 us a row). 0 always walks.
    pub filter_exact: usize,
    /// called at named points, so that a test can kill the process there
    pub hook: fn(&str),
}
impl Options {
    pub fn new(dim: usize, l2: bool) -> Options {
        Options {
            dim,
            l2,
            build: Build {
                degree: 32,
                l_build: 200,
                alpha: 1.2,
                saturate: true,
            },
            l_search: 80,
            rerank: usize::MAX,
            sigmas: 4.0,
            snapshot_share: 0.1,
            save_on_close: true,
            consolidate_share: 0.05,
            threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
            min_rows: 1000,
            apply: Apply::Background,
            walk: Walk::Multihop,
            filter_exact: 2000,
            hook: |_| {},
        }
    }
}

#[derive(Default, Clone, Debug)]
pub struct Stats {
    /// "snapshot", or why the index was built from `base`
    pub opened_from: String,
    pub open_ms: f64,
    /// log rows applied at open
    pub replayed: u64,
    pub snapshots: u64,
    pub snapshot_ms_total: f64,
    pub snapshot_ms_max: f64,
    pub snapshot_bytes_last: u64,
    pub snapshot_bytes_total: u64,
    pub trim_busy: u64,
    pub passes: u64,
    /// loads or builds after the log no longer continued what the graph holds
    pub reloads: u64,
    /// searches that compared every row of `base` because the graph could not be related to their view
    pub full_scans: u64,
    /// filtered searches that compared the allowed rows exactly because there were few
    pub filter_exact: u64,
    /// filtered searches that did the same after the graph walk met too few of them
    pub filter_fallbacks: u64,
    pub errors: u64,
    pub last_error: String,
}

/// When a committed row goes from the exact list into the graph. A crash in between is repaired by the replay of `dk_log`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Apply {
    /// in `committed`, on the caller's thread; there is no other thread, and the list holds only the rows of open transactions
    Commit,
    /// on a thread of its own
    Background,
    /// in `committed` while at most this many log rows wait, otherwise on a thread of its own
    Upto(usize),
    /// only in `step` (tests)
    Manual,
}

/// The log rows that one round of the running index applies.
const BATCH: usize = 256;

/// The most changes that `History` keeps (16 bytes each). A connection whose view is older than all of them is answered by a full scan.
const MOST_CHANGES: usize = 1 << 20;

/// What the graph holds, in terms of the log.
#[derive(Default)]
struct History {
    /// every committed log row up to this one is in the graph
    at: Anchor,
    /// the newest log row of the newest view that the graph has read a row from: the graph may hold rows as of this point
    seen: Anchor,
    /// (the newest seq of the view it was read in, id) of every row that went into the graph, oldest first
    changes: VecDeque<(i64, i64)>,
    /// a view whose newest seq is below this may differ from the graph in rows that `changes` no longer names
    floor: i64,
}
impl History {
    fn of(at: Anchor, seen: Anchor) -> History {
        History {
            at,
            seen,
            changes: VecDeque::new(),
            floor: seen.seq,
        }
    }
    fn push(&mut self, view: i64, id: i64) {
        if self.changes.len() == MOST_CHANGES
            && let Some((dropped, _)) = self.changes.pop_front()
        {
            self.floor = dropped;
        }
        self.changes.push_back((view, id));
    }
}

/// What only the applying side touches.
struct Worker {
    c: Connection,
    changed: usize,
    slots: Slots,
    /// slots retired before the running pass, and the next slot it looks at
    pass: Option<(Vec<u32>, u32)>,
    /// the lock file, held while this `Index` is the one that saves and trims
    owner: Option<File>,
    /// the log position of the last file that this `Index` loaded or wrote: the trim keeps the rows from there on, so that another
    /// `Index` that is less than one saved file behind can still follow the log
    saved: i64,
}

#[derive(Default)]
struct Cache {
    /// tag of a log row -> (its seq, the vector it left in `base`)
    rows: HashMap<i64, (i64, Arc<[f32]>)>,
    purged: i64,
}

struct Shared {
    o: Options,
    path: PathBuf,
    graph: RwLock<Option<Graph>>,
    history: Mutex<History>,
    worker: Mutex<Worker>,
    cache: Mutex<Cache>,
    stats: Mutex<Stats>,
    snapshotting: AtomicBool,
    pending_max: AtomicU64,
    pending_last: AtomicU64,
    l_search: AtomicUsize,
    rerank: AtomicUsize,
    /// the bits of `Options::sigmas`
    sigmas: AtomicU32,
    /// rows of `base` that searches asked for
    rows_read: AtomicU64,
    stop: AtomicBool,
}

pub struct Index {
    s: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

/// The `k` nearest of `hits`, nearest first.
fn nearest(mut hits: Vec<(i64, f32)>, k: usize) -> Vec<(i64, f32)> {
    hits.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    hits.truncate(k);
    hits
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The vector of a blob, unit length for cosine.
pub fn vector(o: &Options, b: &[u8]) -> Res<Vec<f32>> {
    if b.len() != o.dim * 4 {
        return Err(format!("a vector of {} bytes, not {}", b.len(), o.dim * 4).into());
    }
    let mut v: Vec<f32> = b
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    normalize(o, &mut v);
    Ok(v)
}
fn normalize(o: &Options, v: &mut [f32]) {
    if !o.l2 {
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if n > 0.0 {
            v.iter_mut().for_each(|x| *x /= n);
        }
    }
}
fn row_vector(o: &Options, c: &Connection, id: i64) -> Res<Option<Vec<f32>>> {
    let b: Option<Vec<u8>> = c
        .prepare_cached("SELECT v FROM base WHERE id = ?1")?
        .query_row([id], |r| r.get(0))
        .optional()?;
    b.map(|b| vector(o, &b)).transpose()
}

/// The newest log row that this connection sees.
fn newest(c: &Connection) -> Res<Anchor> {
    Ok(
        c.prepare_cached("SELECT seq, tag FROM dk_log ORDER BY seq DESC LIMIT 1")?
            .query_row([], |r| {
                Ok(Anchor {
                    seq: r.get(0)?,
                    tag: r.get(1)?,
                })
            })
            .optional()?
            .unwrap_or_default(),
    )
}

/// Whether this connection sees this very log row.
fn holds(c: &Connection, at: Anchor) -> Res<bool> {
    let tag: Option<i64> = c
        .prepare_cached("SELECT tag FROM dk_log WHERE seq = ?1")?
        .query_row([at.seq], |r| r.get(0))
        .optional()?;
    Ok(tag == Some(at.tag))
}

/// The saved graph, if it belongs to the history that this connection sees: the log has its position, and also the newest row that it
/// may hold rows from. A backup from between the two has the first and not the second.
fn load_saved(
    path: &Path,
    o: &Options,
    c: &Connection,
) -> Res<Result<(Graph, Slots, Anchor, Anchor), String>> {
    let got = snapshot::load(path, o.dim, o.l2, o.build);
    if let Ok((_, _, at, seen)) = &got
        && !(holds(c, *at)? && holds(c, *seen)?)
    {
        return Ok(Err("the snapshot is not of this database's history".into()));
    }
    Ok(got)
}

/// `wal_autocheckpoint` of every connection of every arm. With SQLite's default of 1,000 pages about one commit in a hundred copies the log
/// into the database and waits for the disk, so the p99 of a write shows the checkpoint and not the index.
pub const WAL_PAGES: u32 = 4000;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS dk_log(seq INTEGER PRIMARY KEY, id INTEGER, tag INTEGER NOT NULL);
CREATE TRIGGER IF NOT EXISTS dk_log_insert AFTER INSERT ON base BEGIN
  INSERT INTO dk_log(id, tag) VALUES (new.id, random()); END;
CREATE TRIGGER IF NOT EXISTS dk_log_update AFTER UPDATE ON base BEGIN
  INSERT INTO dk_log(id, tag) VALUES (new.id, random());
  INSERT INTO dk_log(id, tag) SELECT old.id, random() WHERE old.id IS NOT new.id; END;
CREATE TRIGGER IF NOT EXISTS dk_log_delete AFTER DELETE ON base BEGIN
  INSERT INTO dk_log(id, tag) VALUES (old.id, random()); END;";

impl Index {
    /// Loads the snapshot and applies the log rows after it, or builds from `base`. Creates `dk_log` and its triggers.
    pub fn open(db: &Path, o: Options) -> Res<Index> {
        let t = Instant::now();
        let c = Connection::open(db)?;
        c.busy_timeout(Duration::from_secs(60))?;
        c.execute_batch(&format!(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA wal_autocheckpoint={};",
            WAL_PAGES
        ))?;
        c.execute_batch("BEGIN IMMEDIATE")?;
        // a missing trigger means that writes may have gone unlogged: the snapshot cannot be trusted
        let triggers: i64 = c.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'base' AND name LIKE 'dk\\_log\\_%' ESCAPE '\\'",
            [],
            |r| r.get(0),
        )?;
        let path = PathBuf::from(format!("{}.dkindex", db.display()));
        // remove the file before the triggers are back: a later open would see three triggers and trust it
        if triggers != 3 {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        c.execute_batch(SCHEMA)?;
        // one log row always stays: it anchors a snapshot, and new rows get larger numbers
        c.execute_batch(
            "INSERT INTO dk_log(id, tag) SELECT NULL, random() WHERE NOT EXISTS (SELECT 1 FROM dk_log); COMMIT",
        )?;
        let snap = match triggers {
            3 => load_saved(&path, &o, &c)?,
            0 => Err("no triggers: the first open, or they were dropped".into()),
            _ => Err("a trigger was missing".into()),
        };
        let (graph, slots, history, from) = match snap {
            Ok((g, slots, at, seen)) => (
                Some(g),
                slots,
                History::of(at, seen),
                "snapshot".to_string(),
            ),
            Err(why) => (None, Slots::default(), History::default(), why),
        };
        let owner = File::create(format!("{}.lock", path.display()))?;
        let owner = owner.try_lock().is_ok().then_some(owner);
        let saved = history.at.seq;
        c.busy_timeout(Duration::from_millis(100))?;
        let (l_search, rerank) = (o.l_search.into(), o.rerank.into());
        let sigmas = AtomicU32::new(o.sigmas.to_bits());
        let s = Arc::new(Shared {
            o,
            path,
            graph: RwLock::new(graph),
            history: Mutex::new(history),
            worker: Mutex::new(Worker {
                c,
                changed: 0,
                slots,
                pass: None,
                owner,
                saved,
            }),
            cache: Mutex::default(),
            stats: Mutex::new(Stats {
                opened_from: from,
                ..Stats::default()
            }),
            snapshotting: AtomicBool::new(false),
            pending_max: AtomicU64::new(0),
            pending_last: AtomicU64::new(0),
            l_search,
            rerank,
            sigmas,
            rows_read: AtomicU64::new(0),
            stop: AtomicBool::new(false),
        });
        if s.graph
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
        {
            let mut w = lock(&s.worker);
            loop {
                // no search runs yet: large batches keep the threads busy
                let n = s.apply_batch(&mut w, s.o.threads, 4096)?;
                if n == 0 {
                    break;
                }
                lock(&s.stats).replayed += n as u64;
                (s.o.hook)("replay-mid");
            }
        } else {
            s.build(&mut lock(&s.worker))?;
        }
        lock(&s.stats).open_ms = t.elapsed().as_secs_f64() * 1e3;
        let thread = matches!(s.o.apply, Apply::Background | Apply::Upto(_)).then(|| {
            let s = s.clone();
            std::thread::spawn(move || {
                while !s.stop.load(SeqCst) {
                    match s.step() {
                        Ok(true) => {}
                        Ok(false) => std::thread::sleep(Duration::from_millis(5)),
                        Err(e) => {
                            s.count(&*e);
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
            })
        });
        Ok(Index { s, thread })
    }

    /// The nearest `k` rows as this connection sees them, its own uncommitted writes included: (id, distance), nearest first.
    pub fn search(&self, c: &Connection, q: &[f32], k: usize) -> Res<Vec<(i64, f32)>> {
        self.s.search(c, q, k, None)
    }
    /// `search` over the rows of `allowed` only (row ids, ascending, each once). It answers for the view of `c` as `search` does, and
    /// returns `k` rows whenever that many of `allowed` are in `base`. Ids that `base` does not hold are ignored.
    pub fn search_filtered(
        &self,
        c: &Connection,
        q: &[f32],
        k: usize,
        allowed: &[i64],
    ) -> Res<Vec<(i64, f32)>> {
        if !allowed.is_sorted_by(|a, b| a < b) {
            return Err("the allowed ids are not ascending".into());
        }
        self.s.search(c, q, k, Some(allowed))
    }
    pub fn set_effort(&self, l_search: usize, rerank: usize) {
        self.s.l_search.store(l_search, Relaxed);
        self.s.rerank.store(rerank, Relaxed);
    }
    /// See `Options::sigmas`.
    pub fn set_sigmas(&self, sigmas: f32) {
        self.s.sigmas.store(sigmas.to_bits(), Relaxed);
    }
    /// Rows of `base` that all searches of this index asked for so far.
    pub fn rows_read(&self) -> u64 {
        self.s.rows_read.load(Relaxed)
    }
    /// Call after a commit of writes to `base`. With `Apply::Commit` the committed rows are in the graph when it returns. It never fails
    /// the caller: the commit stands, a row that is not applied stays in the list, and the error is counted in `stats`.
    pub fn committed(&self) {
        if matches!(self.s.o.apply, Apply::Commit | Apply::Upto(_)) {
            (self.s.o.hook)("committed");
            if let Err(e) = self.s.apply_now() {
                self.s.count(&*e);
            }
        }
    }
    /// The number of ids that a search on this connection takes from the log, not from the graph.
    pub fn waiting(&self, c: &Connection) -> Res<usize> {
        Ok(self.s.tail(c, self.s.applied())?.len())
    }
    /// The number of ids in the list of the last search.
    pub fn pending_last(&self) -> u64 {
        self.s.pending_last.load(Relaxed)
    }
    /// One round of the background work (apply, clean, snapshot). `false` when there was nothing to do.
    pub fn step(&self) -> Res<bool> {
        self.s.step()
    }
    /// Writes a snapshot of what is applied now.
    pub fn snapshot(&self) -> Res<()> {
        self.s.snapshot(&mut lock(&self.s.worker))
    }
    pub fn stats(&self) -> Stats {
        lock(&self.s.stats).clone()
    }
    pub fn snapshotting(&self) -> bool {
        self.s.snapshotting.load(Relaxed)
    }
    /// The most log rows that one search found waiting.
    pub fn pending_max(&self) -> u64 {
        self.s.pending_max.load(Relaxed)
    }
    /// (live rows in the graph, slots handed out, slots free, slots retired, mean degree)
    pub fn shape(&self) -> (usize, usize, usize, usize, f64) {
        self.shape_of(&lock(&self.s.worker))
    }
    fn shape_of(&self, w: &Worker) -> (usize, usize, usize, usize, f64) {
        let g = self.s.graph.read().unwrap_or_else(PoisonError::into_inner);
        g.as_ref().map_or((0, 0, 0, 0, 0.0), |g| {
            (
                g.len(),
                g.mem().used.load(Relaxed) as usize,
                w.slots.free.len(),
                w.slots.retired.len(),
                g.mean_degree(),
            )
        })
    }
    /// For tests and measurements: for every graph candidate of `q` at the current effort, how far the expected distance from its code lies
    /// above the exact squared L2 distance, in standard deviations of the error that `Options::sigmas` multiplies.
    pub fn bound_errors(&self, c: &Connection, q: &[f32]) -> Res<Vec<f32>> {
        let o = &self.s.o;
        let mut q = q.to_vec();
        normalize(o, &mut q);
        let g = self.s.graph.read().unwrap_or_else(PoisonError::into_inner);
        let Some(g) = g.as_ref() else {
            return Ok(Vec::new());
        };
        let dist = <f32 as VectorRepr>::distance(Metric::L2, Some(o.dim));
        let mut out = Vec::new();
        // a changed row still has the code of its old vector here; a search hides it and compares it exactly
        let tail = self.s.tail(c, self.s.applied())?;
        for (id, est) in g.search(&q, self.s.l_search.load(Relaxed), true, None)? {
            if !tail.contains_key(&id)
                && let Some(v) = row_vector(o, c, id)?
            {
                let exact: f32 = dist.evaluate_similarity(q.as_slice(), v.as_slice());
                let (step, dim) = (g.step_size(), o.dim as f32);
                let center = est - dim * step * step / 12.0;
                let variance = step * step * (center.max(0.0) / 3.0 + dim * step * step / 180.0);
                out.push((center - exact) / variance.sqrt());
            }
        }
        Ok(out)
    }
    /// For tests: the ids the index can return as this connection sees them, and whether every graph code of an unchanged row is the
    /// code of the vector that `base` holds now.
    pub fn audit(&self, c: &Connection) -> Res<(Vec<i64>, bool)> {
        let g = self.s.graph.read().unwrap_or_else(PoisonError::into_inner);
        let tail = self.s.tail(c, self.s.applied())?;
        let mut ids = Vec::new();
        let mut codes_ok = true;
        if let Some(g) = g.as_ref() {
            for (&id, &slot) in lock(&g.map).iter() {
                if tail.contains_key(&id) {
                    continue;
                }
                ids.push(id);
                let code = g
                    .mem()
                    .slot(slot)
                    .code
                    .read()
                    .unwrap_or_else(PoisonError::into_inner);
                codes_ok &= match row_vector(&self.s.o, c, id)? {
                    Some(v) => g.encode(&v)? == *code,
                    None => false,
                };
            }
            for &id in tail.keys() {
                if row_vector(&self.s.o, c, id)?.is_some() {
                    ids.push(id);
                }
            }
        } else {
            let mut st = c.prepare("SELECT id FROM base")?;
            ids = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        }
        ids.sort_unstable();
        Ok((ids, codes_ok))
    }
}
impl Drop for Index {
    fn drop(&mut self) {
        self.s.stop.store(true, SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        if self.s.o.save_on_close {
            let mut w = lock(&self.s.worker);
            let live = self.shape_of(&w).0;
            if w.changed as f64 > 0.1 * self.s.o.snapshot_share * live as f64
                && let Err(e) = self.s.snapshot(&mut w)
            {
                self.s.count(&*e);
            }
        }
    }
}

impl Shared {
    fn applied(&self) -> i64 {
        lock(&self.history).at.seq
    }

    /// The last log row of every id changed after `after`: id -> (seq, tag).
    fn tail(&self, c: &Connection, after: i64) -> Res<HashMap<i64, (i64, i64)>> {
        let mut st =
            c.prepare_cached("SELECT seq, id, tag FROM dk_log WHERE seq > ?1 ORDER BY seq")?;
        let mut rows = st.query([after])?;
        let mut out = HashMap::new();
        while let Some(r) = rows.next()? {
            if let Some(id) = r.get::<_, Option<i64>>(1)? {
                out.insert(id, (r.get(0)?, r.get(2)?));
            }
        }
        Ok(out)
    }

    /// Every row of `ids` that this view holds, compared exactly.
    fn compare(
        &self,
        c: &Connection,
        ids: impl Iterator<Item = i64>,
        hits: &mut Vec<(i64, f32)>,
        d: &dyn Fn(&[f32]) -> f32,
    ) -> Res<()> {
        for id in ids {
            if let Some(v) = row_vector(&self.o, c, id)? {
                hits.push((id, d(&v)));
            }
        }
        Ok(())
    }

    fn search(
        &self,
        c: &Connection,
        q: &[f32],
        k: usize,
        allowed: Option<&[i64]>,
    ) -> Res<Vec<(i64, f32)>> {
        if q.len() != self.o.dim {
            return Err("the query has another dimension".into());
        }
        let mut q = q.to_vec();
        normalize(&self.o, &mut q);
        let dist = <f32 as VectorRepr>::distance(Metric::L2, Some(self.o.dim));
        let half = if self.o.l2 { 1.0 } else { 0.5 };
        let d = |v: &[f32]| dist.evaluate_similarity(q.as_slice(), v) * half;
        let mut hits: Vec<(i64, f32)> = Vec::new();
        // the log rows and their vectors have to come from one view: outside a transaction of the caller, open one
        let _view = if c.is_autocommit() {
            Some(c.unchecked_transaction()?)
        } else {
            None
        };
        let g = self.graph.read().unwrap_or_else(PoisonError::into_inner);
        let may = |id: i64| allowed.is_none_or(|a| a.binary_search(&id).is_ok());
        // few allowed rows: reading them all is cheaper or better than the graph, and exact
        if let Some(a) = allowed {
            let few = match self.o.filter_exact {
                0 => k,
                n => n.max(g.as_ref().map_or(0, Graph::len) / 50).max(k),
            };
            if a.len() <= few {
                lock(&self.stats).filter_exact += 1;
                self.compare(c, a.iter().copied(), &mut hits, &d)?;
                return Ok(nearest(hits, k));
            }
        }
        // The newest row of the view first, then `applied`: the log rows that a trim had removed before this view was taken are then
        // all at or below `applied`.
        let view = newest(c)?;
        let (at, floor) = {
            let h = lock(&self.history);
            (h.at, h.floor)
        };
        // the graph and the view can be related: the view is not older than what is kept, and if it reaches `applied`, the log
        // still continues there (another process has not trimmed past it, and the database is not another history)
        let graph = match g.as_ref() {
            Some(g) if view.seq >= floor && (view.seq < at.seq || holds(c, at)?) => Some(g),
            Some(_) => {
                lock(&self.stats).full_scans += 1;
                None
            }
            None => None,
        };
        match graph {
            None => {
                let mut st = c.prepare_cached("SELECT id, v FROM base")?;
                let mut rows = st.query([])?;
                while let Some(r) = rows.next()? {
                    let id = r.get(0)?;
                    if may(id) {
                        let v = vector(&self.o, r.get_ref(1)?.as_blob()?)?;
                        hits.push((id, d(&v)));
                    }
                }
            }
            Some(g) => {
                // what `applied` does not cover is in the tail
                let after = at.seq;
                let tail = self.tail(c, after)?;
                self.pending_max.fetch_max(tail.len() as u64, Relaxed);
                self.pending_last.store(tail.len() as u64, Relaxed);
                let mut cache = lock(&self.cache);
                if cache.purged != after {
                    cache.rows.retain(|_, (seq, _)| *seq > after);
                    cache.purged = after;
                }
                // rolled-back rows leave entries behind: drop all when they outgrow the list
                if cache.rows.len() > 4 * tail.len() + 1024 {
                    cache.rows.clear();
                }
                for (&id, &(seq, tag)) in tail.iter().filter(|(id, _)| may(**id)) {
                    let v = match cache.rows.get(&tag) {
                        Some((_, v)) => v.clone(),
                        // absent from `base`: deleted
                        None => match row_vector(&self.o, c, id)? {
                            Some(v) => {
                                let v: Arc<[f32]> = v.into();
                                cache.rows.insert(tag, (seq, v.clone()));
                                v
                            }
                            None => continue,
                        },
                    };
                    hits.push((id, d(&v)));
                }
                drop(cache);
                self.recheck(c, g, &q, k, view.seq, &tail, allowed, &mut hits, &d)?;
            }
        }
        // fewer than `k` of more than `filter_exact` allowed rows: the walk, or the hidden rows, left some out
        if let Some(a) = allowed
            && graph.is_some()
            && hits.len() < k
        {
            lock(&self.stats).filter_fallbacks += 1;
            hits.clear();
            self.compare(c, a.iter().copied(), &mut hits, &d)?;
        }
        Ok(nearest(hits, k))
    }

    /// Adds to `hits` (which holds the changed rows, already compared exactly) the graph's candidates that can be among the `k` nearest.
    /// With `sigmas` 0 that is every candidate up to `rerank`. Otherwise they are read in the order of the least distance that each can
    /// have, and reading stops when that is above the `k`-th distance found so far (the rule of tiervec's SQLite adapter,
    /// humemai/tiervec#723).
    ///
    /// The estimate of a candidate is the squared L2 distance `D` from the query (not quantized here) to its decoded code. The graph's codes
    /// have one step `delta`, so each coordinate of a decoded row is off by at most half of it, taken as evenly spread. `D` is then larger
    /// than the exact distance by `dim * delta^2 / 12` on average, and off around that by a variance of
    /// `delta^2 * ((D - dim * delta^2 / 12) / 3 + dim * delta^2 / 180)`. Cosine is half the squared L2 of unit vectors, for the expected
    /// distance and its deviation. The bound is statistical.
    ///
    /// Values that the quantizer clamped are not in it. Rows outside the trained range (data that drifted after the build) can get an
    /// estimate far above their exact distance, and then the bound would hide near rows. So a search stops only while the rows read so far
    /// have kept to their deviations (`MOST_RMS`, over `LEAST_READS` rows at least); otherwise it reads on, to the whole list.
    #[allow(clippy::too_many_arguments)]
    fn recheck(
        &self,
        c: &Connection,
        g: &Graph,
        q: &[f32],
        k: usize,
        view: i64,
        tail: &HashMap<i64, (i64, i64)>,
        allowed: Option<&[i64]>,
        hits: &mut Vec<(i64, f32)>,
        d: &dyn Fn(&[f32]) -> f32,
    ) -> Res<()> {
        let sigmas = f32::from_bits(self.sigmas.load(Relaxed));
        let bounded = sigmas > 0.0;
        let mut l = self.l_search.load(Relaxed).max(k);
        // The rows that the graph holds newer than this view: hidden in the graph, and compared as this view has them. They are read
        // from the history after the graph search, which names a row before it changes the graph.
        let mut newer = HashSet::new();
        let only = allowed.map(|a| (a, self.o.walk));
        let found = loop {
            let found = g.search(q, l, bounded, only)?;
            // A walk that filled less than half of its list with allowed rows met too few of them to trust: the allowed rows lie
            // away from where the query led it. Compare them all.
            if let Some(a) = allowed
                && found.len() * 2 < l.min(a.len())
            {
                lock(&self.stats).filter_fallbacks += 1;
                hits.clear();
                return self.compare(c, a.iter().copied(), hits, d);
            }
            {
                let h = lock(&self.history);
                let from = h.changes.partition_point(|&(v, _)| v <= view);
                newer.extend(h.changes.range(from..).map(|&(_, id)| id).filter(|id| {
                    !tail.contains_key(id) && allowed.is_none_or(|a| a.binary_search(id).is_ok())
                }));
            }
            // hidden rows take places in the list: when a quarter of it is lost, search with a longer one
            let hidden = found
                .iter()
                .filter(|(id, _)| tail.contains_key(id) || newer.contains(id))
                .count();
            if hidden * 4 < l || found.len() * 2 < l.min(g.len()) || l >= g.len() {
                break found;
            }
            l *= 2;
        };
        self.compare(c, newer.iter().copied(), hits, d)?;
        let mut seen = HashSet::new();
        let candidates = found
            .into_iter()
            .filter(|(id, _)| !tail.contains_key(id) && !newer.contains(id) && seen.insert(*id))
            .take(self.rerank.load(Relaxed).max(k));
        let half = if self.o.l2 { 1.0 } else { 0.5 };
        let step = g.step_size();
        let dim = self.o.dim as f32;
        // what the code errors add to a squared L2 distance on average
        let added = dim * step * step / 12.0;
        // (the least distance the row can have, its id, the expected exact distance, one deviation of it)
        let mut unread: Vec<(f32, i64, f32, f32)> = candidates
            .map(|(id, est)| {
                if bounded {
                    let center = est - added;
                    let variance =
                        step * step * (center.max(0.0) / 3.0 + dim * step * step / 180.0);
                    let (center, deviation) = (half * center, half * variance.sqrt());
                    (center - sigmas * deviation, id, center, deviation)
                } else {
                    (0.0, id, 0.0, 0.0)
                }
            })
            .collect();
        // the `k` least distances found so far, ascending
        let mut nearest: Vec<f32> = Vec::new();
        if bounded {
            unread.sort_by(|a, b| a.0.total_cmp(&b.0));
            nearest = hits.iter().map(|h| h.1).collect();
            nearest.sort_by(f32::total_cmp);
            nearest.truncate(k);
        }
        let (mut reads, mut scored, mut squares) = (0u64, 0usize, 0f32);
        for (lower, id, center, deviation) in unread {
            if bounded
                && nearest.len() == k
                && nearest.last().is_some_and(|&far| lower > far)
                && scored >= LEAST_READS
                && squares <= MOST_RMS * MOST_RMS * scored as f32
            {
                break;
            }
            reads += 1;
            let Some(v) = row_vector(&self.o, c, id)? else {
                continue;
            };
            let exact = d(&v);
            hits.push((id, exact));
            if bounded {
                squares += ((center - exact).max(0.0) / deviation).powi(2);
                scored += 1;
                nearest.insert(nearest.partition_point(|&x| x <= exact), exact);
                nearest.truncate(k);
            }
        }
        self.rows_read.fetch_add(reads, Relaxed);
        Ok(())
    }

    /// Applies the next committed log rows (at most `most`). Returns how many it took. When the log no longer continues what the graph
    /// holds (another process trimmed past it, or the database is another history), the graph is loaded or built again.
    fn apply_batch(&self, w: &mut Worker, threads: usize, most: usize) -> Res<usize> {
        let g = self.graph.read().unwrap_or_else(PoisonError::into_inner);
        let Some(g) = g.as_ref() else { return Ok(0) };
        let (at, seen) = {
            let h = lock(&self.history);
            (h.at, h.seen)
        };
        // one read transaction for the rows and their vectors, closed before the graph work
        let tx = w.c.unchecked_transaction()?;
        let view = newest(&tx)?;
        if !holds(&tx, at)? || view.seq < seen.seq {
            tx.commit()?;
            return Ok(0);
        }
        let rows: Vec<(i64, Option<i64>, i64)> = tx
            .prepare_cached("SELECT seq, id, tag FROM dk_log WHERE seq > ?1 ORDER BY seq LIMIT ?2")?
            .query_map(params![at.seq, most as i64], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<_, _>>()?;
        let Some(&(seq, _, tag)) = rows.last() else {
            return Ok(0);
        };
        let mut ids: Vec<i64> = rows.iter().filter_map(|r| r.1).collect();
        ids.sort_unstable();
        ids.dedup();
        let mut batch = Vec::with_capacity(ids.len());
        for id in ids {
            batch.push((id, self.code_of(g, &tx, id)?));
        }
        tx.commit()?;
        w.changed += batch.len();
        {
            // before the graph changes: a search that sees the change then also sees its name
            let mut h = lock(&self.history);
            h.seen = view;
            batch.iter().for_each(|(id, _)| h.push(view.seq, *id));
        }
        g.apply(&mut w.slots, batch, threads)?;
        lock(&self.history).at = Anchor { seq, tag };
        Ok(rows.len())
    }

    /// Whether the log no longer continues what the graph holds.
    fn lost(&self, w: &Worker) -> Res<bool> {
        if self
            .graph
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none()
        {
            return Ok(false);
        }
        let (at, seen) = {
            let h = lock(&self.history);
            (h.at, h.seen)
        };
        let tx = w.c.unchecked_transaction()?;
        Ok(!holds(&tx, at)? || newest(&tx)?.seq < seen.seq)
    }

    /// Loads the saved graph again, or builds it from `base`, after `lost`.
    fn reload(&self, w: &mut Worker) -> Res<()> {
        lock(&self.stats).reloads += 1;
        let tx = w.c.unchecked_transaction()?;
        let got = load_saved(&self.path, &self.o, &tx)?;
        tx.commit()?;
        w.changed = 0;
        w.pass = None;
        let mut graph = self.graph.write().unwrap_or_else(PoisonError::into_inner);
        match got {
            Ok((g, slots, at, seen)) => {
                *lock(&self.history) = History::of(at, seen);
                w.slots = slots;
                w.saved = at.seq;
                *graph = Some(g);
            }
            Err(_) => {
                *graph = None;
                drop(graph);
                self.build(w)?;
            }
        }
        Ok(())
    }

    fn code_of(&self, g: &Graph, c: &Connection, id: i64) -> Res<Option<Box<[u8]>>> {
        match row_vector(&self.o, c, id) {
            Ok(v) => Ok(v.map(|v| g.encode(&v)).transpose()?),
            // a blob of the wrong size is left out of the index and counted
            Err(e) => {
                let mut st = lock(&self.stats);
                st.errors += 1;
                st.last_error = e.to_string();
                Ok(None)
            }
        }
    }

    /// Builds the graph from `base` and writes the first snapshot. Nothing happens below `min_rows`.
    fn build(&self, w: &mut Worker) -> Res<bool> {
        let tx = w.c.unchecked_transaction()?;
        let n: usize =
            tx.query_row("SELECT count(*) FROM base", [], |r| r.get::<_, i64>(0))? as usize;
        if n < self.o.min_rows.max(1) {
            return Ok(false);
        }
        let anchor = newest(&tx)?;
        // the quantizer and the start point come from a sample of at most 50,000 rows
        let step = n.div_ceil(50_000);
        let mut sample: Vec<f32> = Vec::new();
        {
            let mut st = tx.prepare("SELECT v FROM base")?;
            let mut rows = st.query([])?;
            let mut i = 0usize;
            while let Some(r) = rows.next()? {
                if i.is_multiple_of(step) {
                    sample.extend(vector(&self.o, r.get_ref(0)?.as_blob()?)?);
                }
                i += 1;
            }
        }
        let m = sample.len() / self.o.dim;
        let mut mean = vec![0f32; self.o.dim];
        for v in sample.chunks_exact(self.o.dim) {
            mean.iter_mut().zip(v).for_each(|(a, x)| *a += x / m as f32);
        }
        let quant = ScalarQuantizationParameters::new(Positive::new(2.0)?).train(
            rowmajor::Ref::try_from_data(sample.as_slice(), m, self.o.dim)
                .map_err(|e| format!("sample: {e}"))?,
        );
        drop(sample);
        let g = Graph::new(self.o.dim, self.o.build, quant)?;
        g.set_start(&mean)?;
        let mut slots = Slots::default();
        {
            let mut st = tx.prepare("SELECT id, v FROM base")?;
            let mut rows = st.query([])?;
            let mut batch = Vec::new();
            while let Some(r) = rows.next()? {
                let v = vector(&self.o, r.get_ref(1)?.as_blob()?)?;
                batch.push((r.get(0)?, Some(g.encode(&v)?)));
                if batch.len() == 8192 {
                    g.apply(&mut slots, std::mem::take(&mut batch), self.o.threads)?;
                }
            }
            g.apply(&mut slots, batch, self.o.threads)?;
        }
        tx.commit()?;
        w.slots = slots;
        w.changed = 0;
        w.pass = None;
        {
            let mut graph = self.graph.write().unwrap_or_else(PoisonError::into_inner);
            *lock(&self.history) = History::of(anchor, anchor);
            *graph = Some(g);
        }
        self.snapshot(w)?;
        Ok(true)
    }

    /// One slice of the pass that removes the edges to deleted slots, after which those slots are free again.
    fn clean(&self, w: &mut Worker) -> Res<bool> {
        let g = self.graph.read().unwrap_or_else(PoisonError::into_inner);
        let Some(g) = g.as_ref() else {
            return Ok(false);
        };
        if w.pass.is_none() {
            let limit = (self.o.consolidate_share * g.len() as f64).max(64.0);
            if (w.slots.retired.len() as f64) <= limit {
                return Ok(false);
            }
            w.pass = Some((std::mem::take(&mut w.slots.retired), 0));
        }
        let used = g.mem().used.load(Relaxed);
        if let Some((_, next)) = w.pass.as_mut() {
            let end = used.min(*next + 512);
            for slot in *next..end {
                g.consolidate(slot)?;
            }
            *next = end;
            if end < used {
                return Ok(true);
            }
        }
        if let Some((done, _)) = w.pass.take() {
            for &s in &done {
                g.mem()
                    .slot(s)
                    .nb
                    .write()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clear();
            }
            w.slots.free.extend(done);
            lock(&self.stats).passes += 1;
        }
        Ok(true)
    }

    fn count(&self, e: &dyn std::error::Error) {
        let mut st = lock(&self.stats);
        st.errors += 1;
        st.last_error = e.to_string();
    }

    /// The work of `committed`, on the caller's thread: every committed row, one slice of cleaning, and a snapshot when one is due.
    fn apply_now(&self) -> Res<()> {
        let mut w = match self.o.apply {
            Apply::Upto(max) => {
                // never waits for the other thread: what is left is its work
                let Ok(w) = self.worker.try_lock() else {
                    return Ok(());
                };
                let waiting: i64 = w.c.query_row(
                    "SELECT count(*) FROM (SELECT 1 FROM dk_log WHERE seq > ?1 LIMIT ?2)",
                    params![self.applied(), max as i64 + 1],
                    |r| r.get(0),
                )?;
                if waiting as usize > max {
                    return Ok(());
                }
                w
            }
            _ => lock(&self.worker),
        };
        if self
            .graph
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none()
        {
            self.build(&mut w)?;
            return Ok(());
        }
        if self.lost(&w)? {
            return self.reload(&mut w);
        }
        while self.apply_batch(&mut w, 1, BATCH)? > 0 {}
        self.tidy(&mut w)?;
        Ok(())
    }

    fn step(&self) -> Res<bool> {
        let mut w = lock(&self.worker);
        if self
            .graph
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none()
        {
            return self.build(&mut w);
        }
        if self.lost(&w)? {
            self.reload(&mut w)?;
            return Ok(true);
        }
        let n = self.apply_batch(&mut w, 1, BATCH)?;
        let cleaned = self.tidy(&mut w)?;
        Ok(n > 0 || cleaned)
    }

    /// One slice of cleaning, and a snapshot when one is due.
    fn tidy(&self, w: &mut Worker) -> Res<bool> {
        let cleaned = self.clean(w)?;
        let live = self
            .graph
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or(0, Graph::len);
        if w.changed > 0 && w.changed as f64 > self.o.snapshot_share * live as f64 {
            self.snapshot(w)?;
        }
        Ok(cleaned)
    }

    fn snapshot(&self, w: &mut Worker) -> Res<()> {
        let g = self.graph.read().unwrap_or_else(PoisonError::into_inner);
        let Some(g) = g.as_ref() else { return Ok(()) };
        if w.owner.is_none() {
            // only one `Index` of a database saves and trims; its lock is free again when it is gone
            let f = File::create(format!("{}.lock", self.path.display()))?;
            if f.try_lock().is_err() {
                w.changed = 0;
                return Ok(());
            }
            w.owner = Some(f);
        }
        let t = Instant::now();
        self.snapshotting.store(true, Relaxed);
        let (at, seen) = {
            let h = lock(&self.history);
            (h.at, h.seen)
        };
        let in_pass = w.pass.as_ref().map_or(&[][..], |p| &p.0);
        let saved = snapshot::save(
            &self.path,
            g,
            (&w.slots, in_pass),
            self.o.l2,
            self.o.build,
            at,
            seen,
            self.o.hook,
        );
        self.snapshotting.store(false, Relaxed);
        let bytes = saved?;
        let ms = t.elapsed().as_secs_f64() * 1e3;
        {
            let mut st = lock(&self.stats);
            st.snapshots += 1;
            st.snapshot_ms_total += ms;
            st.snapshot_ms_max = st.snapshot_ms_max.max(ms);
            st.snapshot_bytes_last = bytes;
            st.snapshot_bytes_total += bytes;
        }
        w.changed = 0;
        (self.o.hook)("snapshot-before-trim");
        // the row of the snapshot stays; short transactions, and a busy database waits for the next snapshot
        loop {
            match w.c.execute(
                "DELETE FROM dk_log WHERE seq IN (SELECT seq FROM dk_log WHERE seq < ?1 ORDER BY seq LIMIT 2000)",
                params![w.saved],
            ) {
                Ok(0) => break,
                Ok(_) => {}
                Err(rusqlite::Error::SqliteFailure(e, _))
                    if e.code == rusqlite::ErrorCode::DatabaseBusy =>
                {
                    lock(&self.stats).trim_busy += 1;
                    break;
                }
                Err(e) => return Err(e.into()),
            }
        }
        w.saved = at.seq;
        Ok(())
    }
}
