//! The common way, the same code for every library behind the bake-off's C interface (include/bakeoff.h):
//! the index is in memory; the rows changed since the last save are named in the table `ix_log`, written by triggers in the row's own
//! transaction; a save goes to a temporary directory, is synced, and is renamed to a name that carries the last log entry it holds; open
//! loads the newest save and replays the log after it; no usable save, or a library without one, means a build from the table.
use crate::db::{self, Change};
use crate::engine::{Config, Engine, Filter, Opened};
use crate::ffi::{Adapter, Index};
use crate::memstat;
use bakeoff_stream::Res;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use std::fs;
use std::io::Read;
use std::io::{BufWriter, Write as _};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, TryLockError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// log entries replayed per step while a new index catches up beside the writes
const CATCH_UP: u64 = 256;
/// rows of one block of a build that reads its rows a part at a time (`bk_build_from`)
const BUILD_BLOCK: u64 = 10_000;

/// One index of the library with what belongs to it.
pub(crate) struct Live {
    pub(crate) idx: Arc<Index>,
    /// vectors an adapter keeps pointers to ("borrows_vectors"): they must live as long as the index
    held: Vec<Vec<f32>>,
    /// the mapped vectors of the build, for a library that keeps pointers into them
    base: Option<memmap2::Mmap>,
    /// the index knows the owner of each row (a loaded one does not: the interface does not save tags)
    pub(crate) tags: bool,
    /// how its rows reached it: "blocks" (bk_build_from), "mapped" (one mapping of all rows, for an adapter without that), or "load"
    pub(crate) built_by: &'static str,
}
impl Live {
    /// An index that the library opened by itself.
    pub(crate) fn loaded(idx: Index) -> Live {
        Live {
            idx: Arc::new(idx),
            held: Vec::new(),
            base: None,
            tags: false,
            built_by: "load",
        }
    }
}

/// What `block_rows` reads from: the build's file and the block of it that the adapter holds.
struct BlockRows {
    file: fs::File,
    dim: usize,
    buf: Vec<f32>,
}

/// The `bk_rows_fn` of a build: rows `first .. first + count` of the file, read into the one block.
///
/// # Safety
/// `ctx` is the `BlockRows` of the running build, used by one call at a time.
unsafe extern "C" fn block_rows(ctx: *mut std::ffi::c_void, first: u64, count: u64) -> *const f32 {
    // SAFETY: the caller's promise
    let r = unsafe { &mut *ctx.cast::<BlockRows>() };
    r.buf.resize(count as usize * r.dim, 0.0);
    // SAFETY: the bytes of the f32 values just sized; every bit pattern is a value
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(r.buf.as_mut_ptr().cast::<u8>(), r.buf.len() * 4) };
    match r.file.read_exact_at(bytes, first * r.dim as u64 * 4) {
        Ok(()) => r.buf.as_ptr(),
        Err(e) => {
            eprintln!("build rows {first}+{count}: {e}");
            std::ptr::null()
        }
    }
}

/// How long the maintenance thread waits, between two steps, for the write path to come back for the gate it asked for: longer than the gap
/// between two writes of a stream, short beside a phase without writes.
const WANTED_FOR: Duration = Duration::from_secs(1);

pub(crate) struct Maint {
    stop: Arc<AtomicBool>,
    /// held while a save runs, so that no `bk_maintain` runs beside it
    gate: Arc<Mutex<()>>,
    /// the request that `try_hold` leaves up; it lapses after `WANTED_FOR`
    wanted: Arc<AtomicBool>,
    /// raised while the writer blocks in `hold`, and does not lapse: std's lock is not fair, and the thread would take it again and again
    waiting: Arc<AtomicBool>,
    h: Option<JoinHandle<Result<(), String>>>,
}
impl Maint {
    /// The gate, ahead of the thread's next step.
    pub(crate) fn hold(&self) -> std::sync::MutexGuard<'_, ()> {
        self.waiting.store(true, Relaxed);
        let guard = self.gate.lock().unwrap();
        self.waiting.store(false, Relaxed);
        self.wanted.store(false, Relaxed);
        guard
    }
    /// The gate if the thread is between two steps, else `None` without a wait: the writer must not wait for a step, which may be long (an
    /// adapter need not keep the time budget). The request stays up, so the thread starts no further step for a while (`WANTED_FOR`) and a
    /// write that comes in that time gets the gate.
    fn try_hold(&self) -> Option<std::sync::MutexGuard<'_, ()>> {
        self.wanted.store(true, Relaxed);
        let guard = match self.gate.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        self.wanted.store(false, Relaxed);
        Some(guard)
    }
    /// Takes back a request that `try_hold` left up.
    fn resume(&self) {
        self.wanted.store(false, Relaxed);
    }
    pub(crate) fn start(idx: Arc<Index>) -> Maint {
        let (stop, gate) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(())));
        let wanted = Arc::new(AtomicBool::new(false));
        let waiting = Arc::new(AtomicBool::new(false));
        let (s, g, w, b) = (stop.clone(), gate.clone(), wanted.clone(), waiting.clone());
        let h = std::thread::spawn(move || {
            let mut since = None;
            while !s.load(Relaxed) {
                if b.load(Relaxed) {
                    std::thread::sleep(Duration::from_micros(100));
                    continue;
                }
                if w.load(Relaxed) {
                    // a request nobody comes back for is dropped: without writes, maintenance must go on
                    if since.get_or_insert_with(Instant::now).elapsed() < WANTED_FOR {
                        std::thread::sleep(Duration::from_micros(100));
                        continue;
                    }
                    w.store(false, Relaxed);
                }
                since = None;
                let did = {
                    let _g = g.lock().unwrap();
                    idx.maintain(20_000).map_err(|e| {
                        crate::engine::maint_failed(&e.to_string());
                        e.to_string()
                    })?
                };
                if !did {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            Ok(())
        });
        Maint {
            stop,
            gate,
            wanted,
            waiting,
            h: Some(h),
        }
    }
}
impl Maint {
    /// Ends the thread and returns its failure, for a caller that must not go on after one (a drop only prints it).
    pub(crate) fn stop(mut self) -> Res<()> {
        self.stop.store(true, Relaxed);
        if let Some(h) = self.h.take() {
            h.join().map_err(|_| "bk_maintain panicked")??;
        }
        Ok(())
    }
    /// The thread ends before it is told to only when `bk_maintain` failed: that fails the run.
    pub(crate) fn check(&mut self) -> Res<()> {
        if self.h.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(h) = self.h.take()
        {
            h.join().map_err(|_| "bk_maintain panicked")??;
        }
        Ok(())
    }
}
impl Drop for Maint {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        // a failure of bk_maintain is noted by the thread itself; a panic only shows here
        if let Some(h) = self.h.take()
            && h.join().is_err()
        {
            crate::engine::maint_failed("bk_maintain panicked");
        }
    }
}

pub(crate) struct Built {
    pub(crate) live: Live,
    /// the last log entry the rows it was built from include
    pub(crate) upto: i64,
}

pub struct Common {
    cfg: Config,
    adapter: Arc<Adapter>,
    w: Connection,
    r: Connection,
    // before `live`: fields drop in order, and the maintenance thread may be reading vectors that `live` holds
    maint: Option<Maint>,
    live: Option<Live>,
    building: Option<JoinHandle<Result<Built, String>>>,
    /// a built index that replays the log until it is current
    catching: Option<Built>,
    since_save: u64,
    /// the last log entry when the build in flight started
    build_from: i64,
    saves: Vec<(f64, u64)>,
    /// writes after which a save was due and was put off because maintenance was in the middle of a step
    deferred: u64,
    /// the save that is being published, at most one
    publishing: Option<Publishing>,
    /// the longest a save kept the writer
    writer_max_s: f64,
}

fn metric(m: &str) -> Res<i32> {
    match m {
        "cos" => Ok(1),
        "l2" => Ok(0),
        _ => Err("--metric is cos or l2".into()),
    }
}

/// The params of an adapter for an index of `rows` rows, the same for a new one and a loaded one.
fn adapter_params(a: &Adapter, cfg: &Config, rows: usize) -> Res<Value> {
    let mut p: Value = serde_json::from_str(&cfg.params)?;
    // room for the stream's growth and the rows added during a rebuild; the library test gives 1.05 of the most live rows
    p["capacity_hint"] = json!(rows + (rows * cfg.headroom / 100).max(10_000));
    // Qdrant's segment keeps its live files in a directory of its own, /tmp unless told: inside the database's directory they are on the
    // same disk and counted in the disk figure
    if a.caps.name.contains("qdrant") {
        p["dir"] = json!(cfg.dir.join("engine"));
    }
    Ok(p)
}

fn new_index(a: &Arc<Adapter>, cfg: &Config, rows: usize) -> Res<Index> {
    let p = adapter_params(a, cfg, rows)?;
    Ok(a.open(
        cfg.dim as u32,
        metric(&cfg.metric)?,
        &p.to_string(),
        cfg.threads,
    )?)
}

/// Reads the whole table in one snapshot, then builds. The vectors go through a file that the library reads a block at a time. The snapshot is closed before the build, so the WAL can be checkpointed while it runs.
fn build(adapter: Arc<Adapter>, cfg: Config) -> Res<Built> {
    let (a, c) = (adapter.clone(), cfg.clone());
    build_in(adapter, cfg, &move |rows| new_index(&a, &c, rows))
}

/// `build` into the index that `make` returns for a number of rows.
pub(crate) fn build_in(
    adapter: Arc<Adapter>,
    cfg: Config,
    make: &dyn Fn(usize) -> Res<Index>,
) -> Res<Built> {
    let c = db::open(&db::file(&cfg.dir), cfg.sync, false)?;
    c.execute_batch("BEGIN")?;
    let upto: i64 = c.query_row("SELECT coalesce(max(seq), 0) FROM ix_log", [], |r| r.get(0))?;
    let n: i64 = c.query_row("SELECT count(*) FROM items", [], |r| r.get(0))?;
    let (mut ids, mut tags) = (
        Vec::with_capacity(n as usize),
        Vec::with_capacity(n as usize),
    );
    // the vectors go to a file, not to a copy in memory: at 10M the copy alone is 30 GB. The file is removed at once and lives as long as it
    // is open
    let path = cfg.dir.join("build.f32");
    let mut out = BufWriter::new(fs::File::create(&path)?);
    {
        let mut s = c.prepare("SELECT id, owner, v FROM items ORDER BY id")?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            ids.push(r.get::<_, i64>(0)? as u64);
            tags.push(r.get::<_, u32>(1)?);
            let b = r.get_ref(2)?.as_blob()?;
            if b.len() != cfg.dim * 4 {
                return Err("a vector of another length".into());
            }
            out.write_all(b)?;
        }
    }
    out.flush()?;
    drop(out);
    let file = fs::File::open(&path)?;
    fs::remove_file(&path)?;
    if ids.is_empty() {
        return Err("no rows to build from".into());
    }
    c.execute_batch("COMMIT")?;
    drop(c);
    let idx = make(ids.len())?;
    let tagged = adapter.tagged.is_some();
    let borrows = adapter.caps.borrows_vectors;
    // a library that keeps pointers into the rows needs all of them at one address
    let mut by_blocks = !borrows
        && if tagged {
            adapter.build_tagged_from.is_some()
        } else {
            adapter.build_from.is_some()
        };
    let mut base = None;
    let mut rows = BlockRows {
        file,
        dim: cfg.dim,
        buf: Vec::new(),
    };
    if by_blocks {
        let ctx = (&raw mut rows).cast();
        // SAFETY: block_rows gives `count` rows that stay until its next call, or null; `rows` outlives the call
        let built = unsafe {
            if tagged {
                idx.build_tagged_from(&ids, &tags, block_rows, ctx, BUILD_BLOCK)
            } else {
                idx.build_from(&ids, block_rows, ctx, BUILD_BLOCK)
            }
        };
        match built {
            Ok(()) => {}
            Err(e) if e.code == crate::ffi::E_UNSUPPORTED => by_blocks = false,
            Err(e) => return Err(e.into()),
        }
    }
    if !by_blocks {
        // SAFETY: the file has no name any more and nothing writes to it
        let map = unsafe { memmap2::Mmap::map(&rows.file)? };
        // SAFETY: a mapping is page aligned, holds whole little-endian f32 values (checked row by row), and the target is little-endian
        let flat: &[f32] =
            unsafe { std::slice::from_raw_parts(map.as_ptr().cast(), map.len() / 4) };
        if tagged {
            idx.build_tagged(&ids, flat, &tags)?;
        } else {
            idx.build(&ids, flat)?;
        }
        base = borrows.then_some(map);
    }
    Ok(Built {
        live: Live {
            idx: Arc::new(idx),
            held: Vec::new(),
            base,
            tags: tagged,
            built_by: if by_blocks { "blocks" } else { "mapped" },
        },
        upto,
    })
}

fn keep(live: &mut Live, v: Vec<f32>, borrows: bool) -> &[f32] {
    if !borrows {
        live.held.clear();
    }
    live.held.push(v);
    live.held.last().unwrap()
}

/// An id the index does not have is not an error here: a replay goes over changes the index may already hold.
fn remove_if_there(idx: &Index, id: u64) -> Res<bool> {
    match idx.remove(id) {
        Ok(()) => Ok(true),
        Err(e) if e.code == crate::ffi::E_NOT_FOUND => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Puts the index in the state of the row `id` as the table has it now.
fn sync_row(live: &mut Live, a: &Adapter, c: &Connection, id: u64) -> Res<()> {
    let borrows = a.caps.borrows_vectors;
    let Some((owner, v)) = db::row(c, id)? else {
        remove_if_there(&live.idx, id)?;
        return Ok(());
    };
    let (idx, tags) = (live.idx.clone(), live.tags);
    let v = keep(live, v, borrows);
    if a.caps.native_update {
        match idx.update(id, v) {
            Ok(()) => return Ok(()),
            Err(e) if e.code == crate::ffi::E_NOT_FOUND => {}
            Err(e) => return Err(e.into()),
        }
    } else {
        remove_if_there(&idx, id)?;
    }
    if tags {
        idx.add_tagged(id, v, owner)?;
    } else {
        idx.add(id, v)?;
    }
    Ok(())
}

/// Replays at most `limit` log entries after `from`: returns how many there were and the new position.
fn replay(live: &mut Live, a: &Adapter, c: &Connection, from: i64, limit: u64) -> Res<(u64, i64)> {
    let entries: Vec<(i64, i64)> = c
        .prepare_cached("SELECT seq, id FROM ix_log WHERE seq > ?1 ORDER BY seq LIMIT ?2")?
        .query_map((from, limit.min(i64::MAX as u64) as i64), |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<Result<_, _>>()?;
    let mut seen = std::collections::HashSet::new();
    for (_, id) in &entries {
        if seen.insert(*id) {
            sync_row(live, a, c, *id as u64)?;
        }
    }
    Ok((entries.len() as u64, entries.last().map_or(from, |e| e.0)))
}

/// The replay of an open, when nothing else runs: the same changes as `replay` of the whole log, but the rows to add go to the library in
/// batches (`bk_add_batch`, which may use the build's threads). Returns how many log entries there were.
pub(crate) fn replay_open(live: &mut Live, a: &Adapter, c: &Connection, from: i64) -> Res<u64> {
    let entries: Vec<i64> = c
        .prepare("SELECT id FROM ix_log WHERE seq > ?1 ORDER BY seq")?
        .query_map([from], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut seen = std::collections::HashSet::new();
    let ids = entries.iter().filter(|id| seen.insert(**id));
    if a.caps.borrows_vectors {
        for id in ids {
            sync_row(live, a, c, *id as u64)?;
        }
        return Ok(entries.len() as u64);
    }
    let (idx, tagged) = (live.idx.clone(), live.tags);
    let (mut add, mut vectors, mut tags) = (Vec::new(), Vec::new(), Vec::new());
    let flush = |add: &mut Vec<u64>, vectors: &mut Vec<f32>, tags: &mut Vec<u32>| -> Res<()> {
        if add.is_empty() {
            return Ok(());
        }
        match idx.add_batch(add, vectors, tagged.then_some(tags.as_slice())) {
            Ok(()) => {}
            // no batch in this library: one at a time, as `sync_row` adds
            Err(e) if e.code == crate::ffi::E_UNSUPPORTED => {
                for (i, (id, v)) in add.iter().zip(vectors.chunks_exact(idx.dim)).enumerate() {
                    if tagged {
                        idx.add_tagged(*id, v, tags[i])?;
                    } else {
                        idx.add(*id, v)?;
                    }
                }
            }
            Err(e) => return Err(e.into()),
        }
        add.clear();
        vectors.clear();
        tags.clear();
        Ok(())
    };
    for id in ids {
        let id = *id as u64;
        let Some((owner, v)) = db::row(c, id)? else {
            remove_if_there(&live.idx, id)?;
            continue;
        };
        if a.caps.native_update {
            match live.idx.update(id, &v) {
                Ok(()) => continue,
                Err(e) if e.code == crate::ffi::E_NOT_FOUND => {}
                Err(e) => return Err(e.into()),
            }
        } else {
            remove_if_there(&live.idx, id)?;
        }
        add.push(id);
        vectors.extend_from_slice(&v);
        tags.push(owner);
        if add.len() as u64 == BUILD_BLOCK {
            flush(&mut add, &mut vectors, &mut tags)?;
        }
    }
    flush(&mut add, &mut vectors, &mut tags)?;
    Ok(entries.len() as u64)
}

/// Every file under `p`, in a fixed order, as (path relative to `p`, path).
fn files(p: &Path) -> Res<Vec<(PathBuf, PathBuf)>> {
    fn walk(root: &Path, p: &Path, out: &mut Vec<(PathBuf, PathBuf)>) -> Res<()> {
        if p.is_dir() {
            for e in fs::read_dir(p)? {
                walk(root, &e?.path(), out)?;
            }
        } else {
            out.push((p.strip_prefix(root)?.to_path_buf(), p.to_path_buf()));
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(p, p, &mut out)?;
    out.sort();
    Ok(out)
}

/// Length and a 64-bit mix of every byte: it finds a torn or damaged file, it is no protection against forgery.
fn checksum(p: &Path) -> Res<(u64, u64)> {
    let mut f = fs::File::open(p)?;
    let mut buf = vec![0u8; 1 << 20];
    let (mut len, mut h) = (0u64, 0xCBF2_9CE4_8422_2325u64);
    loop {
        let mut n = 0;
        while n < buf.len() {
            let got = f.read(&mut buf[n..])?;
            if got == 0 {
                break;
            }
            n += got;
        }
        if n == 0 {
            return Ok((len, h));
        }
        len += n as u64;
        for w in buf[..n].chunks(8) {
            let mut x = [0u8; 8];
            x[..w.len()].copy_from_slice(w);
            h = (h ^ u64::from_le_bytes(x))
                .wrapping_mul(0x0000_0100_0000_01B3)
                .rotate_left(29);
        }
    }
}

fn saves_dir(cfg: &Config) -> PathBuf {
    cfg.dir.join("index")
}

/// The newest save and its log position.
pub fn newest_save(dir: &Path) -> Option<(i64, PathBuf)> {
    fs::read_dir(dir.join("index"))
        .ok()?
        .flatten()
        .filter_map(|e| {
            Some((
                e.file_name()
                    .to_str()?
                    .strip_prefix("save-")?
                    .parse()
                    .ok()?,
                e.path(),
            ))
        })
        .max()
}

/// Checks a save and returns a private copy of it to load from: a library may keep writing into the files it was loaded from.
fn checked_copy(cfg: &Config, save: &Path) -> Res<PathBuf> {
    let sums = fs::read_to_string(save.join("sum"))?;
    let work = saves_dir(cfg).join("work");
    let _ = fs::remove_dir_all(&work);
    let data = save.join("data");
    fn dirs(from: &Path, to: &Path) -> Res<()> {
        fs::create_dir_all(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            if e.file_type()?.is_dir() {
                dirs(&e.path(), &to.join(e.file_name()))?;
            }
        }
        Ok(())
    }
    if data.is_dir() {
        dirs(&data, &work)?;
    }
    for line in sums.lines() {
        let mut it = line.splitn(3, ' ');
        let (Some(len), Some(h), Some(name)) = (it.next(), it.next(), it.next()) else {
            return Err("the checksum file is damaged".into());
        };
        let from = if name.is_empty() {
            data.clone()
        } else {
            data.join(name)
        };
        let got = checksum(&from)?;
        if got != (len.parse()?, h.parse()?) {
            return Err(format!("{} does not match its checksum", from.display()).into());
        }
        let to = if name.is_empty() {
            work.clone()
        } else {
            work.join(name)
        };
        fs::create_dir_all(to.parent().ok_or("no parent")?)?;
        fs::copy(&from, &to)?;
    }
    Ok(work)
}

fn sync_path(p: &Path) -> Res<()> {
    fs::File::open(p)?.sync_all()?;
    Ok(())
}

impl Common {
    pub fn open(cfg: &Config, fresh: bool) -> Res<(Common, Opened)> {
        let adapter = Adapter::load(
            cfg.adapter
                .as_deref()
                .ok_or("--adapter is required for --mode common")?,
        )?;
        // working copies of a process that was killed: nothing else removes them
        let _ = fs::remove_dir_all(cfg.dir.join("engine"));
        let _ = fs::remove_dir_all(saves_dir(cfg).join("tmp"));
        let w = db::open(&db::file(&cfg.dir), cfg.sync, true)?;
        w.execute_batch(
            "CREATE TABLE IF NOT EXISTS ix_log(seq INTEGER PRIMARY KEY, id INTEGER NOT NULL);
             CREATE TRIGGER IF NOT EXISTS ix_ai AFTER INSERT ON items BEGIN INSERT INTO ix_log(id) VALUES (new.id); END;
             CREATE TRIGGER IF NOT EXISTS ix_au AFTER UPDATE OF v, owner ON items BEGIN INSERT INTO ix_log(id) VALUES (new.id); END;
             CREATE TRIGGER IF NOT EXISTS ix_ad AFTER DELETE ON items BEGIN INSERT INTO ix_log(id) VALUES (old.id); END;",
        )?;
        fs::create_dir_all(saves_dir(cfg))?;
        let r = db::open(&db::file(&cfg.dir), cfg.sync, false)?;
        let mut e = Common {
            cfg: cfg.clone(),
            adapter,
            w,
            r,
            live: None,
            maint: None,
            building: None,
            catching: None,
            since_save: 0,
            build_from: 0,
            saves: Vec::new(),
            deferred: 0,
            publishing: None,
            writer_max_s: 0.0,
        };
        if fresh {
            return Ok((e, Opened::default()));
        }
        let why = match newest_save(&cfg.dir) {
            _ if !e.adapter.caps.persist => "the library has no save".to_string(),
            None => "no save".to_string(),
            // a save must never be ahead of the table: `save` makes the table durable first, and this refuses one anyway
            Some((upto, _)) if upto > e.max_seq()? => {
                "the save is newer than the table".to_string()
            }
            Some((upto, save)) => match e.load(&save) {
                Ok(mut live) => {
                    let n = replay_open(&mut live, &e.adapter, &e.r, upto)?;
                    e.install(live);
                    e.since_save = n;
                    return Ok((
                        e,
                        Opened {
                            source: "save+replay".into(),
                            replayed: n,
                        },
                    ));
                }
                Err(x) => format!("no usable save: {x}"),
            },
        };
        let mut b = build(e.adapter.clone(), e.cfg.clone())?;
        let n = replay_open(&mut b.live, &e.adapter, &e.r, b.upto)?;
        e.install(b.live);
        Ok((
            e,
            Opened {
                source: format!("rebuild ({why})"),
                replayed: n,
            },
        ))
    }

    fn load(&self, save: &Path) -> Res<Live> {
        let work = checked_copy(&self.cfg, save)?;
        let p = work.to_str().ok_or("path")?;
        let n: i64 = self
            .r
            .query_row("SELECT count(*) FROM items", [], |r| r.get(0))?;
        let pj = adapter_params(&self.adapter, &self.cfg, n as usize)?;
        let idx = self.adapter.load_index(
            p,
            self.cfg.dim as u32,
            metric(&self.cfg.metric)?,
            &pj.to_string(),
            self.cfg.threads,
        )?;
        Ok(Live {
            idx: Arc::new(idx),
            held: Vec::new(),
            base: None,
            tags: false,
            built_by: "load",
        })
    }

    fn install(&mut self, live: Live) {
        self.maint = None;
        if self.adapter.caps.maintain && self.adapter.caps.maintain_concurrent {
            self.maint = Some(Maint::start(live.idx.clone()));
        }
        self.live = Some(live);
    }

    fn max_seq(&self) -> Res<i64> {
        Ok(self
            .w
            .query_row("SELECT coalesce(max(seq), 0) FROM ix_log", [], |r| r.get(0))?)
    }

    /// Drops the log entries before `upto`; the last one stays, so that `seq` never starts again.
    fn trim(&self, upto: i64) -> Res<()> {
        self.w
            .prepare_cached("DELETE FROM ix_log WHERE seq < ?1")?
            .execute([upto])?;
        Ok(())
    }

    /// `wait`: wait for the maintenance step in flight (a clean close). Without it (the writer's path) a save that meets one is put off to a
    /// later write.
    fn save(&mut self, wait: bool) -> Res<()> {
        let t = Instant::now();
        let upto = self.max_seq()?;
        let Some(live) = &self.live else {
            self.since_save = 0;
            return Ok(());
        };
        if !self.adapter.caps.persist {
            self.since_save = 0;
            return self.trim(upto);
        }
        // the interface allows nothing beside bk_save, bk_maintain included
        let gate = match &self.maint {
            Some(m) if wait => Some(m.hold()),
            Some(m) => match m.try_hold() {
                Some(g) => Some(g),
                None => {
                    self.deferred += 1;
                    return Ok(());
                }
            },
            None => None,
        };
        self.since_save = 0;
        let dir = saves_dir(&self.cfg);
        let tmp = dir.join("tmp");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp)?;
        // nothing but bk_save itself is exclusive: an adapter writes nothing into a save once the call has returned
        live.idx.save(tmp.join("data").to_str().ok_or("path")?)?;
        drop(gate);
        let db = db::file(&self.cfg.dir);
        let h = std::thread::spawn(move || {
            let bytes = publish(&dir, &db, upto).map_err(|e| e.to_string())?;
            Ok((t.elapsed().as_secs_f64(), bytes))
        });
        self.publishing = Some(Publishing { upto, h: Some(h) });
        self.writer_max_s = self.writer_max_s.max(t.elapsed().as_secs_f64());
        Ok(())
    }

    /// Takes in a save that the second thread has published (`wait`: the one in flight, however long it needs), and only then cuts the log:
    /// until the new save is in place the old one and the log after it are what an open uses.
    fn publish_done(&mut self, wait: bool) -> Res<()> {
        if !self
            .publishing
            .as_ref()
            .is_some_and(|p| wait || p.h.as_ref().is_some_and(JoinHandle::is_finished))
        {
            return Ok(());
        }
        let Some(mut p) = self.publishing.take() else {
            return Ok(());
        };
        let h = p.h.take().ok_or("no publish")?;
        let saved = h.join().map_err(|_| "publishing a save panicked")??;
        let t = Instant::now();
        self.trim(p.upto)?;
        self.writer_max_s = self.writer_max_s.max(t.elapsed().as_secs_f64());
        self.saves.push(saved);
        Ok(())
    }
}

/// A save that `bk_save` has written and that the second thread is making durable and visible.
struct Publishing {
    /// the last log entry the save holds
    upto: i64,
    h: Option<JoinHandle<Result<(f64, u64), String>>>,
}
impl Drop for Publishing {
    fn drop(&mut self) {
        if let Some(h) = self.h.take() {
            match h.join() {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => crate::engine::maint_failed(&format!("publishing a save: {e}")),
                Err(_) => crate::engine::maint_failed("publishing a save panicked"),
            }
        }
    }
}

/// The stage at which a crash writer kills itself inside `publish`, for the kill tests.
static DIE_IN_SAVE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
pub fn die_in_save(stage: String) {
    let _ = DIE_IN_SAVE.set(stage);
}
pub(crate) fn die_stage() -> Option<&'static str> {
    DIE_IN_SAVE.get().map(String::as_str)
}
pub(crate) fn kill_self() {
    unsafe extern "C" {
        fn raise(sig: i32) -> i32;
    }
    // SAFETY: SIGKILL to this process; no pointers
    unsafe { raise(9) };
}
pub(crate) fn die_at(stage: &str) {
    if DIE_IN_SAVE.get().is_some_and(|s| s == stage) {
        unsafe extern "C" {
            fn raise(sig: i32) -> i32;
        }
        // SAFETY: SIGKILL to this process; no pointers
        unsafe { raise(9) };
    }
}

/// Swaps the names of two folders atomically (Linux `renameat2` with `RENAME_EXCHANGE`).
fn exchange(a: &Path, b: &Path) -> Res<()> {
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn renameat2(
            from_dir: i32,
            from: *const std::ffi::c_char,
            to_dir: i32,
            to: *const std::ffi::c_char,
            flags: u32,
        ) -> i32;
    }
    const AT_FDCWD: i32 = -100;
    const RENAME_EXCHANGE: u32 = 2;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes());
    let (a, b) = (c(a)?, c(b)?);
    // SAFETY: two NUL-terminated paths that live through the call
    if unsafe { renameat2(AT_FDCWD, a.as_ptr(), AT_FDCWD, b.as_ptr(), RENAME_EXCHANGE) } != 0 {
        return Err(format!("renameat2: {}", std::io::Error::last_os_error()).into());
    }
    Ok(())
}

/// The save in `dir/tmp` becomes `dir/save-<upto>`: its files and their checksums durable, then the changes it holds, then the name. Returns
/// its size on disk. Runs beside the writes and searches.
fn publish(dir: &Path, db: &Path, upto: i64) -> Res<u64> {
    die_at("saved");
    let tmp = dir.join("tmp");
    let data = tmp.join("data");
    let mut sums = String::new();
    for (rel, p) in files(&data)? {
        sync_path(&p)?;
        // every folder between the file and the save's own
        for folder in p.ancestors().skip(1).take_while(|f| f.starts_with(&data)) {
            sync_path(folder)?;
        }
        let (len, h) = checksum(&p)?;
        sums += &format!("{len} {h} {}\n", rel.to_str().ok_or("path")?);
    }
    fs::write(tmp.join("sum"), sums)?;
    sync_path(&tmp.join("sum"))?;
    sync_path(&tmp)?;
    die_at("summed");
    // written again even when a save of this position exists: that one may be the damaged one this open rebuilt around
    let done = dir.join(format!("save-{upto}"));
    // every change the save holds was committed before bk_save: syncing the write-ahead log makes them survive a power cut before the save
    // appears (what a checkpoint has moved to the database file since, SQLite synced then). No SQLite lock is taken, so no writer waits; and
    // SQLite keeps no lock on this file that closing it here could drop
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    match fs::File::open(&wal) {
        Ok(f) => f.sync_all()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    sync_path(db.parent().ok_or("no parent")?)?;
    // a save of this position may exist (a close with no write since the last save); it is the only one, so it is swapped for the new one in
    // one step and removed after: at every moment a whole save has the name
    if done.exists() {
        die_at("replacing");
        exchange(&tmp, &done)?;
        sync_path(dir)?;
        die_at("replaced");
        fs::remove_dir_all(&tmp)?;
    } else {
        fs::rename(&tmp, &done)?;
        sync_path(dir)?;
    }
    die_at("renamed");
    for e in fs::read_dir(dir)?.flatten() {
        if e.path() != done
            && e.file_name()
                .to_str()
                .is_some_and(|n| n.starts_with("save-"))
        {
            fs::remove_dir_all(e.path())?;
        }
    }
    die_at("removed");
    Ok(memstat::size_under(&done).allocated)
}

impl Engine for Common {
    fn update_in_place(&self) -> &'static str {
        // the branch that `sync_update` takes
        if self.adapter.caps.native_update {
            "yes"
        } else {
            "delete and add"
        }
    }

    fn search_beside_writer(&mut self, _: &[Change], _: &[f32]) -> Res<&'static str> {
        // the index is in this process's memory: a search beside a change to it is allowed only when the library says so, else the caller
        // holds a lock and the search waits (bakeoff.h). This harness itself runs one call at a time
        Ok(
            if self.adapter.caps.raw["search_beside_write"].as_bool() == Some(true) {
                "works"
            } else {
                "waits"
            },
        )
    }

    fn write_rolled_back(&mut self, changes: &[Change]) -> Res<()> {
        // the index in memory is only touched after a commit: there is nothing to undo
        db::rolled_back(&self.w, changes, || Ok(()))
    }

    fn write(&mut self, changes: &[Change]) -> Res<()> {
        db::transaction(&self.w, changes)?;
        if let Some(m) = &mut self.maint {
            m.check()?;
        }
        self.publish_done(false)?;
        if let Some(live) = &mut self.live {
            apply(live, &self.adapter, &self.r, changes)?;
        }
        self.since_save += changes
            .iter()
            .filter(|c| !matches!(c, Change::Doc { .. }))
            .count() as u64;
        // a build in flight needs the log: no save until it is current (the cut of an earlier save's log ends before the build's rows)
        if self.since_save >= self.cfg.save_every
            && self.publishing.is_none()
            && self.building.is_none()
            && self.catching.is_none()
        {
            self.save(false)?;
        }
        Ok(())
    }

    fn search(&mut self, q: &[f32], k: usize, effort: f64) -> Res<Vec<u64>> {
        let live = self.live.as_ref().ok_or("no index")?;
        Ok(live.idx.search(q, k, effort)?.0)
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
        let live = self.live.as_ref().ok_or("no index")?;
        filtered(live, &self.r, q, k, effort, owner, share, how)
    }

    fn filters(&self) -> Vec<Filter> {
        match &self.live {
            Some(l) if l.tags => vec![Filter::Post, Filter::Tag],
            _ => vec![Filter::Post],
        }
    }

    fn start_build(&mut self) -> Res<()> {
        let (a, cfg) = (self.adapter.clone(), self.cfg.clone());
        self.build_from = self.max_seq()?;
        // no save while a build is in flight: a save that was put off must not hold the old index's maintenance back until then
        if let Some(m) = &self.maint {
            m.resume();
        }
        self.building = Some(std::thread::spawn(move || {
            build(a, cfg).map_err(|e| e.to_string())
        }));
        Ok(())
    }

    fn build_step(&mut self) -> Res<bool> {
        if self.building.as_ref().is_some_and(|h| h.is_finished()) {
            let h = self.building.take().ok_or("no build")?;
            self.catching = Some(h.join().map_err(|_| "the build thread panicked")??);
        }
        let Some(b) = &mut self.catching else {
            return Ok(self.building.is_none());
        };
        let (n, upto) = replay(&mut b.live, &self.adapter, &self.r, b.upto, CATCH_UP)?;
        b.upto = upto;
        if n == CATCH_UP {
            return Ok(false);
        }
        let b = self.catching.take().ok_or("no build")?;
        self.install(b.live);
        Ok(true)
    }

    fn pending(&mut self) -> Res<u64> {
        let from = match &self.catching {
            Some(b) => b.upto,
            None if self.building.is_some() => self.build_from,
            None => return Ok(0),
        };
        Ok(self
            .r
            .query_row("SELECT count(*) FROM ix_log WHERE seq > ?1", [from], |r| {
                r.get::<_, i64>(0)
            })? as u64)
    }

    fn settle(&mut self) -> Res<()> {
        if let Some(m) = &mut self.maint {
            m.check()?;
        }
        while !self.build_step()? {
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Some(live) = &self.live
            && self.adapter.caps.maintain
        {
            let _g = self.maint.as_ref().map(Maint::hold);
            while live.idx.maintain(20_000)? {}
        }
        Ok(())
    }

    fn close(&mut self) -> Res<Value> {
        self.settle()?;
        self.publish_done(true)?;
        self.save(true)?;
        self.publish_done(true)?;
        // the maintenance thread goes on: the engine stays usable, and `Drop` stops it
        Ok(
            json!({"saves": self.saves.iter().map(|s| json!({"s": s.0, "bytes": s.1})).collect::<Vec<_>>()}),
        )
    }

    fn stats(&mut self) -> Res<Value> {
        let logged: Option<i64> = self
            .r
            .query_row("SELECT count(*) FROM ix_log", [], |r| r.get(0))
            .optional()?;
        let adapter = match &self.live {
            Some(l) => serde_json::from_str(&l.idx.stats()?).unwrap_or(Value::Null),
            None => Value::Null,
        };
        let max = self.saves.iter().map(|s| s.0).fold(0.0, f64::max);
        Ok(
            json!({"held_vector_bytes": self.live.as_ref().map_or(0, |l| if self.adapter.caps.borrows_vectors { l.base.as_ref().map_or(0, |m| m.len() as u64) + l.held.iter().map(|v| v.capacity() as u64 * 4).sum::<u64>() } else { 0 }), "adapter": self.adapter.caps.raw, "adapter_stats": adapter, "log_rows": logged, "saves": self.saves.len(), "saves_deferred": self.deferred,
                  "build_path": self.live.as_ref().map(|l| l.built_by),
                  "save_max_s": max, "save_writer_max_s": self.writer_max_s, "save_total_s": self.saves.iter().map(|s| s.0).sum::<f64>()}),
        )
    }

    fn files_bytes(&self) -> u64 {
        newest_save(&self.cfg.dir).map_or(0, |(_, p)| memstat::size_under(&p).allocated)
    }
}

/// The write path's update: the library's own when it has one, else remove and add.
fn sync_update(live: &mut Live, a: &Adapter, c: &Connection, id: u64, v: &[f32]) -> Res<()> {
    let (idx, tags, borrows) = (live.idx.clone(), live.tags, a.caps.borrows_vectors);
    let v = keep(live, v.to_vec(), borrows);
    if a.caps.native_update {
        return Ok(idx.update(id, v)?);
    }
    idx.remove(id)?;
    if tags {
        let (owner, _) = db::row(c, id)?.ok_or("an updated row is gone")?;
        idx.add_tagged(id, v, owner)?;
    } else {
        idx.add(id, v)?;
    }
    Ok(())
}

/// What a committed transaction does to the index in memory, when the index shows it: only after its commit, so a rolled back one never
/// reaches it.
pub(crate) fn apply(live: &mut Live, a: &Adapter, r: &Connection, changes: &[Change]) -> Res<()> {
    let borrows = a.caps.borrows_vectors;
    for ch in changes {
        match ch {
            Change::Add { id, owner, v } => {
                let (idx, tags) = (live.idx.clone(), live.tags);
                let v = keep(live, v.clone(), borrows);
                if tags {
                    idx.add_tagged(*id, v, *owner)?;
                } else {
                    idx.add(*id, v)?;
                }
            }
            Change::Update { id, v } => sync_update(live, a, r, *id, v)?,
            Change::Delete { id } => live.idx.remove(*id)?,
            Change::Doc { .. } => {}
        }
    }
    if a.caps.maintain && !a.caps.maintain_concurrent {
        while live.idx.maintain(20_000)? {}
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn filtered(
    live: &Live,
    r: &Connection,
    q: &[f32],
    k: usize,
    effort: f64,
    owner: u32,
    share: f64,
    how: Filter,
) -> Res<Vec<u64>> {
    match how {
        Filter::Tag if live.tags => Ok(live.idx.search_filtered(q, k, effort, owner)?),
        Filter::Post => {
            // twice as many rows as hold k of the owner's on average (the rule of the bake-off's post filter)
            let wide = ((2.0 * k as f64 / share).ceil() as usize).max(k);
            let ids = live.idx.search(q, wide, effort.max(wide as f64))?.0;
            db::keep_allowed(r, &ids, owner, k)
        }
        _ => Err(format!("the {} filter does not work on this handle", how.name()).into()),
    }
}

/// The log of changed rows and the triggers that write it.
pub(crate) fn log_schema(w: &Connection) -> Res<()> {
    w.execute_batch(
        "CREATE TABLE IF NOT EXISTS ix_log(seq INTEGER PRIMARY KEY, id INTEGER NOT NULL);
         CREATE TRIGGER IF NOT EXISTS ix_ai AFTER INSERT ON items BEGIN INSERT INTO ix_log(id) VALUES (new.id); END;
         CREATE TRIGGER IF NOT EXISTS ix_au AFTER UPDATE OF v, owner ON items BEGIN INSERT INTO ix_log(id) VALUES (new.id); END;
         CREATE TRIGGER IF NOT EXISTS ix_ad AFTER DELETE ON items BEGIN INSERT INTO ix_log(id) VALUES (old.id); END;",
    )?;
    Ok(())
}

pub(crate) fn max_seq(c: &Connection) -> Res<i64> {
    Ok(c.query_row("SELECT coalesce(max(seq), 0) FROM ix_log", [], |r| r.get(0))?)
}

/// Drops the log entries before `upto`; the last one stays, so that `seq` never starts again.
pub(crate) fn trim(w: &Connection, upto: i64) -> Res<()> {
    w.prepare_cached("DELETE FROM ix_log WHERE seq < ?1")?
        .execute([upto])?;
    Ok(())
}

pub(crate) fn log_after(c: &Connection, from: i64) -> Res<u64> {
    Ok(
        c.query_row("SELECT count(*) FROM ix_log WHERE seq > ?1", [from], |r| {
            r.get::<_, i64>(0)
        })? as u64,
    )
}

/// Makes every committed transaction durable. No SQLite lock is taken, so no writer waits; and SQLite keeps no lock on this file that
/// closing it here could drop.
pub(crate) fn sync_wal(db: &Path) -> Res<()> {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    match fs::File::open(&wal) {
        Ok(f) => f.sync_all()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    sync_path(db.parent().ok_or("no parent")?)
}

/// The index of the folder `dir` (`bk_open_dir`).
pub(crate) fn open_folder(a: &Arc<Adapter>, cfg: &Config, dir: &Path, rows: usize) -> Res<Index> {
    let p = adapter_params(a, cfg, rows)?;
    Ok(a.open_dir(
        dir.to_str().ok_or("path")?,
        cfg.dim as u32,
        metric(&cfg.metric)?,
        &p.to_string(),
        cfg.threads,
    )?)
}

/// One bounded step of a new index toward the log's end: true when it has reached it.
pub(crate) fn catch_up(b: &mut Built, a: &Adapter, r: &Connection) -> Res<bool> {
    let (n, upto) = replay(&mut b.live, a, r, b.upto, CATCH_UP)?;
    b.upto = upto;
    Ok(n != CATCH_UP)
}
