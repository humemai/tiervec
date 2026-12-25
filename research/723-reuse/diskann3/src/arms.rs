//! The three arms behind one interface. A write operation is one transaction on one connection (WAL, synchronous NORMAL, 256 MiB
//! page cache, no mmap: the settings of bench/vec1). For the tiervec arm the call a host makes after a commit, `maintain`, is part of
//! the write (as in bench/vec1/src/churn.rs).
use crate::Res;
use crate::data::{Bin, K};
use crate::gate::Gate;
use diskann_vector::distance::Metric as DMetric;
use diskann3_sqlite_proto::{Dk, Settings};
use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use tiervec::{Config, Metric, Scratch, SearchParams, SqliteIndex};

unsafe extern "C" {
    fn h2h_vec1_init(
        db: *mut rusqlite::ffi::sqlite3,
        err: *mut *mut std::ffi::c_char,
        api: *const std::ffi::c_void,
    ) -> std::ffi::c_int;
}

/// The distance of the run: cosine (default) or squared L2, set once from `--metric`.
pub static L2: AtomicBool = AtomicBool::new(false);
pub fn is_l2() -> bool {
    L2.load(Ordering::Relaxed)
}

/// The page cache and the memory map of SQLite, one rule for every option and every connection of a run (the kit sets both for every claim):
/// `DK_CACHE_MIB` (default 256) and `DK_MMAP_MIB` (default 0).
fn env_mib(k: &str, d: u64) -> u64 {
    std::env::var(k)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(d)
}
pub fn cache_mib() -> u64 {
    env_mib("DK_CACHE_MIB", 256)
}
pub fn mmap_mib() -> u64 {
    env_mib("DK_MMAP_MIB", 0)
}
/// Time the main thread waited, summed since the start, for the stream to read per operation: for the write gate, and for SQLite's write lock
/// (the time of `BEGIN IMMEDIATE`, which a busy handler stretches when another connection holds the lock).
pub static WAIT_GATE_US: AtomicU64 = AtomicU64::new(0);
pub static WAIT_LOCK_US: AtomicU64 = AtomicU64::new(0);
/// The busy handler of the main connection of every option: poll the lock every 250 microseconds for up to 60 s, instead of SQLite's default
/// back-off (sleeps of up to 100 ms), so that a thread that waits for a short write lock is not starved by a thread that takes it again at once.
fn fast_busy(n: i32) -> bool {
    std::thread::sleep(std::time::Duration::from_micros(250));
    n < 240_000
}
pub fn open_db(p: &Path) -> Res<Connection> {
    let c = Connection::open(p)?;
    c.execute_batch(&format!(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-{}; PRAGMA mmap_size={};",
        cache_mib() * 1024,
        mmap_mib() << 20
    ))?;
    Ok(c)
}
/// The level of the SIMD kernels of each library on this CPU, for the result line. A library below `avx2` on a CPU that has AVX2 and FMA is a
/// fault of the build, and the stream refuses to start (`require_simd`).
pub fn has_avx2_fma() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}
/// diskann-wide's runtime pick (the same tests as its `arch_number`): `V4` (AVX-512), `V3` (AVX2 and FMA), or `scalar`.
pub fn diskann_level() -> &'static str {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::is_x86_feature_detected as f;
        if f!("avx2")
            && f!("avx")
            && f!("bmi1")
            && f!("bmi2")
            && f!("f16c")
            && f!("fma")
            && f!("lzcnt")
            && f!("movbe")
            && f!("xsave")
        {
            if f!("avx512f")
                && f!("avx512bw")
                && f!("avx512cd")
                && f!("avx512dq")
                && f!("avx512vl")
                && f!("avx512vnni")
                && f!("avx512bitalg")
                && f!("avx512vpopcntdq")
                && f!("avx512vbmi")
            {
                return "V4";
            }
            return "V3";
        }
        "scalar"
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        "other"
    }
}
pub static VEC1_AVX2: AtomicBool = AtomicBool::new(false);
/// The kernel name per option, for the result line: the level class `avx2+` means AVX2 with FMA or above.
pub fn kernel_of(kind: &str) -> (String, bool) {
    let (name, ok) = match kind {
        "dk" | "dk2" | "dkn" | "scan" => {
            let l = diskann_level();
            (format!("diskann-wide {l}"), l == "V3" || l == "V4")
        }
        "tv" | "tvt" | "tvd" => {
            let n = tiervec::build_kernel_name(
                tiervec::BuildPrecision::Fp32,
                tiervec::SumOrder::jvm_default(),
            );
            let ok = n.starts_with("avx2") || n.starts_with("neon");
            (format!("tiervec {n}"), ok)
        }
        _ => {
            let a = VEC1_AVX2.load(Ordering::Relaxed);
            (
                format!("vec1 {}", if a { "avx2" } else { "scalar" }),
                a || !has_avx2_fma(),
            )
        }
    };
    (name, ok || !has_avx2_fma())
}
#[cfg(vec1_avx2)]
unsafe extern "C" {
    fn sqlite3Vec1InitAVX2(
        db: *mut rusqlite::ffi::sqlite3,
        err: *mut *mut std::ffi::c_char,
        api: *const std::ffi::c_void,
    ) -> std::ffi::c_int;
}
pub fn register_vec1(c: &Connection) -> Res<()> {
    let mut err: *mut std::ffi::c_char = std::ptr::null_mut();
    #[cfg(vec1_avx2)]
    let init = if has_avx2_fma() {
        VEC1_AVX2.store(true, Ordering::Relaxed);
        sqlite3Vec1InitAVX2
    } else {
        h2h_vec1_init
    };
    #[cfg(not(vec1_avx2))]
    let init = h2h_vec1_init;
    if has_avx2_fma() && !cfg!(vec1_avx2) {
        return Err("this CPU has AVX2 and FMA but vec1 was built without its AVX2 object".into());
    }
    // SAFETY: the handle is open and owned by `c`; with VEC1_STATIC the API table is not read
    let rc = unsafe { init(c.handle(), &mut err, std::ptr::null()) };
    if rc != rusqlite::ffi::SQLITE_OK {
        return Err(format!("vec1 init failed: {rc}").into());
    }
    Ok(())
}
pub fn bytes_of(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// The page cache misses of a connection since it was opened (`SQLITE_DBSTATUS_CACHE_MISS`: a page that was read from the file or the WAL).
#[cfg(feature = "profile")]
fn cache_misses(c: &Connection) -> u64 {
    let (mut cur, mut hi) = (0i32, 0i32);
    // SAFETY: the handle is open and owned by `c`; the two out-values are local integers
    unsafe {
        rusqlite::ffi::sqlite3_db_status(
            c.handle(),
            rusqlite::ffi::SQLITE_DBSTATUS_CACHE_MISS,
            &mut cur,
            &mut hi,
            0,
        );
    }
    cur.max(0) as u64
}

/// The bytes of SQLite's page cache that a connection holds now (`SQLITE_DBSTATUS_CACHE_USED`).
pub fn cache_used(c: &Connection) -> u64 {
    let (mut cur, mut hi) = (0i32, 0i32);
    // SAFETY: the handle is open and owned by `c`; the two out-values are local integers
    unsafe {
        rusqlite::ffi::sqlite3_db_status(
            c.handle(),
            rusqlite::ffi::SQLITE_DBSTATUS_CACHE_USED,
            &mut cur,
            &mut hi,
            0,
        );
    }
    cur.max(0) as u64
}
/// Members of the memory record: the page cache of the main connection and of the background connection (`null` when there is none), and for
/// the tiervec arms the bytes tiervec reports as held (`tiervec::heap_total`, which the library already exposes).
fn mem_members(main: &Connection, bg: Option<&AtomicU64>, tv: bool) -> String {
    format!(
        "\"cache_used_main_bytes\":{},\"cache_used_background_bytes\":{},\"tiervec_heap_bytes\":{}",
        cache_used(main),
        bg.map_or("null".to_string(), |b| b
            .load(Ordering::Relaxed)
            .to_string()),
        if tv {
            tiervec::heap_total().to_string()
        } else {
            "null".to_string()
        }
    )
}

pub trait Arm {
    fn load(&mut self, bin: &Bin, rows: &[(u32, usize)]) -> Res<()>;
    /// attach to a database that `load` made earlier (a copy of its file)
    fn reopen(&mut self) -> Res<()>;
    fn settings(&self) -> Vec<f64>;
    fn set(&mut self, s: f64);
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>>;
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()>;
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()>;
    fn delete(&mut self, id: u32) -> Res<()>;
    /// the host connection, for the `ANALYZE`-free checkpointing and file sizes
    fn conn(&self) -> &Connection;
    /// what the background thread did, as JSON members for the result line (`null` when the option has none)
    fn bg_json(&self) -> String {
        "null".into()
    }
    /// members of the memory record, read by the stream outside the timed operations
    fn mem_json(&self) -> String {
        mem_members(self.conn(), None, false)
    }
    /// the time of the parts of a search (feature `profile`), as JSON for the result line, and the call that clears it
    fn profile_json(&self) -> String {
        "null".into()
    }
    fn profile_reset(&self) {}
    /// moves the record of the search that just returned to the log (the stream calls it after a timed search only)
    fn profile_commit(&self) {}
    /// the distances that this arm's searches have computed so far, on codes and in fp32 (0 when the arm does not count them)
    fn work(&self) -> u64 {
        0
    }
    /// the segments of the index and their hidden rows, as a JSON value (`null` when the arm has none)
    fn shape(&self) -> String {
        "null".into()
    }
    /// start the work that runs beside the operations on its own thread and connection (the stream calls it once, before the first operation)
    fn start_background(&mut self) -> Res<()> {
        Ok(())
    }
}

pub fn make(kind: &str, db: &Path, n: usize) -> Res<Box<dyn Arm>> {
    let mut c = open_db(db)?;
    c.busy_handler(Some(fast_busy))?;
    Ok(match kind {
        "dk" | "dk2" | "dkn" => Box::new(DkArm {
            own: kind == "dk2",
            // `DK_SWEEP=0` turns the sweep off; read here, so that no part of the record says that there was one
            sweep: kind != "dkn" && std::env::var("DK_SWEEP").as_deref() != Ok("0"),
            c,
            dk: None,
            l: 100,
            db: db.to_path_buf(),
            stop: Arc::new(AtomicBool::new(false)),
            worker: None,
            gate: Gate::new(),
            changed: Arc::new(AtomicU64::new(0)),
            sw: Arc::new(Sweep::default()),
        }),
        "tv" | "tvt" | "tvd" => Box::new(TvArm {
            gate: Gate::new(),
            bg_cache: Arc::new(AtomicU64::new(0)),
            c,
            ix: None,
            ef: 80,
            sc: Scratch::new(),
            thread: kind != "tv",
            lib_default: kind == "tvd",
            named: false,
            db: db.to_path_buf(),
            stop: Arc::new(AtomicBool::new(false)),
            workers: Vec::new(),
        }),
        "vec1" => {
            register_vec1(&c)?;
            Box::new(Vec1Arm { c, nprobe: 8.0, n })
        }
        "vec1x" => {
            register_vec1(&c)?;
            Box::new(Vec1Arm {
                c,
                nprobe: 0.0,
                n: 0,
            })
        }
        "scan" => Box::new(ScanArm { c, dim: 768 }),
        _ => return Err("arm is dk, dk2, dkn, tv, tvt, tvd, vec1, vec1x or scan".into()),
    })
}

fn tx<T>(c: &Connection, f: impl FnOnce() -> Res<T>) -> Res<T> {
    let t = std::time::Instant::now();
    c.execute_batch("BEGIN IMMEDIATE")?;
    WAIT_LOCK_US.fetch_add(t.elapsed().as_micros() as u64, Ordering::Relaxed);
    match f() {
        Ok(v) => {
            c.execute_batch("COMMIT")?;
            Ok(v)
        }
        Err(e) => {
            let _ = c.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}
fn ann<T>(r: Result<T, diskann::ANNError>) -> Res<T> {
    r.map_err(|e| format!("{e:?}").into())
}

// ---- DiskANN3 over SQLite ----
pub struct DkArm {
    pub own: bool,
    /// `dkn`: no sweep at all (the upper bound of DiskANN3: dangling edges are never dropped)
    sweep: bool,
    pub c: Connection,
    pub dk: Option<Dk>,
    pub l: usize,
    db: PathBuf,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    gate: Arc<Gate>,
    /// rows deleted or updated by the main thread: the sweep starts a pass for each 1% of the rows
    changed: Arc<AtomicU64>,
    sw: Arc<Sweep>,
}
/// What the sweep thread did.
#[derive(Default)]
pub struct Sweep {
    pub passes: AtomicU64,
    pub slices: AtomicU64,
    pub lists: AtomicU64,
    /// the page cache held by the sweep thread's connection, written by that thread (bytes)
    pub cache: AtomicU64,
    pub err: Mutex<Option<String>>,
}
/// The sweep of dangling edges (`sweep_range`, in slices, each slice one write transaction on this thread's own connection) under the write gate:
/// a slice starts only when the main thread neither waits nor holds the gate, and its size is adapted so that a slice takes about `TARGET_US`
/// (lists are swept in chunks of 8 until the hold has used the target). A pass over all the
/// lists starts when the main thread has deleted or updated 1% of the rows since the last pass started (`flat_out`: always, for the test).
pub fn run_sweeper(
    dk: Dk,
    conn: Connection,
    gate: Arc<Gate>,
    stop: Arc<AtomicBool>,
    changed: Arc<AtomicU64>,
    flat_out: bool,
    sw: Arc<Sweep>,
) {
    const TARGET_US: u128 = 2000;
    const CHUNK: u32 = 8;
    let fail = |e: String, conn: &Connection| {
        eprintln!("sweep thread: {e}");
        let _ = conn.execute_batch("ROLLBACK");
        *sw.err.lock().unwrap() = Some(e);
    };
    let (mut last, mut rows, mut rows_at) = (
        changed.load(Ordering::Relaxed),
        0u64,
        None::<std::time::Instant>,
    );
    while !stop.load(Ordering::Acquire) {
        sw.cache.store(cache_used(&conn), Ordering::Relaxed);
        let now = changed.load(Ordering::Relaxed);
        if !flat_out {
            if now == last {
                std::thread::sleep(std::time::Duration::from_millis(20));
                continue;
            }
            if rows_at.is_none_or(|t| t.elapsed().as_secs() >= 5) {
                rows = conn
                    .query_row("SELECT COUNT(*) FROM base", [], |r| {
                        r.get::<_, i64>(0).map(|v| v as u64)
                    })
                    .unwrap_or(0);
                rows_at = Some(std::time::Instant::now());
            }
            if now - last < (rows / 100).max(1) {
                std::thread::sleep(std::time::Duration::from_millis(20));
                continue;
            }
        }
        let max: u32 = conn
            .query_row("SELECT COALESCE(MAX(id), 0) FROM base", [], |r| r.get(0))
            .unwrap_or(0);
        let mut lo = 0u32;
        while lo <= max && !stop.load(Ordering::Acquire) {
            let Some(g) = gate.try_bg() else {
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            };
            let mut hi = lo;
            let t = std::time::Instant::now();
            let r = conn
                .execute_batch("BEGIN IMMEDIATE")
                .map_err(|e| e.to_string())
                .and_then(|_| {
                    // the slice is measured, not counted: lists go in small chunks until the hold has used the target (the cost of a list varies
                    // a lot, so a count would be wrong for the next region), then the slice commits and gives the gate back
                    loop {
                        let next = hi.saturating_add(CHUNK);
                        dk.sweep_range(&conn, hi, next)
                            .map_err(|e| format!("{e:?}"))?;
                        hi = next;
                        if hi > max || t.elapsed().as_micros() >= TARGET_US {
                            break;
                        }
                    }
                    conn.execute_batch("COMMIT").map_err(|e| e.to_string())
                });
            drop(g);
            if let Err(e) = r {
                fail(e, &conn);
                return;
            }
            sw.slices.fetch_add(1, Ordering::Relaxed);
            sw.lists
                .fetch_add(hi.saturating_sub(lo) as u64, Ordering::Relaxed);
            lo = hi;
            if !flat_out {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        // a pass that the stop cut short is not a finished pass
        if lo > max {
            last = now;
            sw.passes.fetch_add(1, Ordering::Relaxed);
        }
    }
}
impl DkArm {
    fn start_sweep(&mut self) -> Res<()> {
        if !self.sweep {
            return Ok(());
        }
        let dk = self.dk.clone().ok_or("no index")?;
        let conn = open_db(&self.db)?;
        conn.execute_batch("PRAGMA busy_timeout=60000")?;
        let (gate, stop, changed, sw) = (
            self.gate.clone(),
            self.stop.clone(),
            self.changed.clone(),
            self.sw.clone(),
        );
        self.worker = Some(std::thread::spawn(move || {
            run_sweeper(dk, conn, gate, stop, changed, false, sw)
        }));
        Ok(())
    }
}
impl Drop for DkArm {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}
impl Arm for DkArm {
    fn load(&mut self, bin: &Bin, rows: &[(u32, usize)]) -> Res<()> {
        self.c
            .execute_batch("CREATE TABLE base (id INTEGER PRIMARY KEY, v BLOB NOT NULL)")?;
        let sample = rows.len().min(1000);
        let mut start = vec![0f32; bin.d];
        for (_, pi) in &rows[..sample] {
            for (s, x) in start.iter_mut().zip(bin.row(*pi)) {
                *s += x / sample as f32;
            }
        }
        let st = Settings {
            dim: bin.d,
            metric: if is_l2() {
                DMetric::L2
            } else {
                DMetric::Cosine
            },
            degree: 64,
            l_build: 100,
            own: self.own,
            alpha_milli: std::env::var("DK_ALPHA")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(2000),
        };
        let dk = ann(Dk::create(&self.c, &st, &start))?;
        for ch in rows.chunks(500) {
            self.c.execute_batch("BEGIN")?;
            for (id, pi) in ch {
                ann(dk.insert(&self.c, *id, &bin.row(*pi)))?;
            }
            self.c.execute_batch("COMMIT")?;
        }
        self.dk = Some(dk);
        Ok(())
    }
    fn reopen(&mut self) -> Res<()> {
        self.dk = Some(ann(Dk::open(&self.c))?);
        Ok(())
    }
    fn start_background(&mut self) -> Res<()> {
        self.start_sweep()
    }
    fn settings(&self) -> Vec<f64> {
        vec![20.0, 30.0, 40.0, 60.0, 80.0, 120.0, 200.0]
    }
    fn set(&mut self, s: f64) {
        self.l = s as usize;
        self.dk.as_mut().unwrap().l_search = self.l;
    }
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>> {
        Ok(ann(self.dk.as_ref().unwrap().search(&self.c, q, K))?
            .iter()
            .map(|x| x.0)
            .collect())
    }
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()> {
        let dk = self.dk.as_ref().unwrap();
        let g = self.gate.main();
        WAIT_GATE_US.fetch_add(g.waited_us, Ordering::Relaxed);
        tx(&self.c, || ann(dk.insert(&self.c, id, v)))
    }
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()> {
        let dk = self.dk.as_ref().unwrap();
        let g = self.gate.main();
        WAIT_GATE_US.fetch_add(g.waited_us, Ordering::Relaxed);
        self.changed.fetch_add(1, Ordering::Relaxed);
        tx(&self.c, || ann(dk.update(&self.c, id, v)))
    }
    fn delete(&mut self, id: u32) -> Res<()> {
        let dk = self.dk.as_ref().unwrap();
        let g = self.gate.main();
        WAIT_GATE_US.fetch_add(g.waited_us, Ordering::Relaxed);
        self.changed.fetch_add(1, Ordering::Relaxed);
        tx(&self.c, || ann(dk.delete(&self.c, id)))
    }
    fn mem_json(&self) -> String {
        mem_members(&self.c, self.sweep.then_some(&self.sw.cache), false)
    }
    fn bg_json(&self) -> String {
        format!(
            "{{\"kind\":\"{}\",{},\"passes\":{},\"slices\":{},\"lists\":{},\"error\":{}}}",
            if self.sweep { "sweep" } else { "none" },
            self.gate.json(),
            self.sw.passes.load(Ordering::Relaxed),
            self.sw.slices.load(Ordering::Relaxed),
            self.sw.lists.load(Ordering::Relaxed),
            self.sw
                .err
                .lock()
                .unwrap()
                .as_ref()
                .map_or("null".to_string(), |e| format!("{e:?}"))
        )
    }
    fn conn(&self) -> &Connection {
        &self.c
    }
}

// ---- tiervec's SQLite adapter, store-once, defaults ----
pub struct TvArm {
    /// `tvt` only: the publishes of the maintenance thread go through the gate (see `start_worker`)
    gate: Arc<Gate>,
    /// the page cache held by the connections of the two maintenance threads, each adding its own part (bytes)
    bg_cache: Arc<AtomicU64>,
    c: Connection,
    ix: Option<Arc<SqliteIndex>>,
    ef: usize,
    sc: Scratch,
    /// `tvt`: seals and merges run on their own thread and connection (as bench/vec1 `--maintain thread`); `tv`: after each commit, inline
    thread: bool,
    /// `tvd`: the search takes the settings that the library carries (`graph.efSearch` and `compactEfSearch`) and no effort is picked
    lib_default: bool,
    /// `tvd` with a compact beam named by `--fix`
    named: bool,
    db: PathBuf,
    stop: Arc<AtomicBool>,
    /// `tvt`: the seal thread and the merge thread
    workers: Vec<JoinHandle<()>>,
}
impl TvArm {
    fn start_worker(&mut self) -> Res<()> {
        if !self.thread {
            return Ok(());
        }
        let stop = self.stop.clone();
        let gate = self.gate.clone();
        let bg_cache = self.bg_cache.clone();
        if let Some(dir) = self.db.parent() {
            self.gate.probe_disk(dir, self.stop.clone());
        }
        // Two threads, each with its own connection, as a host runs them (issue #742): one seals (and settles the marks of deleted rows), one
        // merges. `SqliteIndex::maintain` is the same steps on one thread, so a seal waits for a large merge to build; here a seal publishes while the
        // merge builds. `seal` and `merge` are `prepare_*` (no write lock: it builds from a snapshot) and `publish*` (the write lock, for the publish
        // only), with each publish under the gate, which lets one background publish run at a time, and nothing inside tiervec changed. The
        // merge thread plans again after each merge, so the small segments that arrived during a large merge are merged afterwards.
        for role in ["seal", "merge"] {
            let ix = self.ix.clone().ok_or("no index")?;
            let conn = open_db(&self.db)?;
            conn.execute_batch("PRAGMA busy_timeout=60000")?;
            let (stop, gate, bg_cache) = (stop.clone(), gate.clone(), bg_cache.clone());
            let tail_limit = Config::defaults().tail_limit as usize;
            self.workers.push(std::thread::spawn(move || {
                let under_gate = |f: &mut dyn FnMut() -> Res<bool>| -> Res<Option<bool>> {
                    loop {
                        if stop.load(Ordering::Acquire) {
                            return Ok(None);
                        }
                        if let Some(g) = gate.try_bg() {
                            let r = f();
                            drop(g);
                            return r.map(Some);
                        }
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                };
                // the publish is timed as one call (it owns its transaction, `BEGIN IMMEDIATE` to `COMMIT`, and holds no checkpoint: the image was
                // staged before, and the WAL is checkpointed after the gate is given back); the second number of a hold is 0
                let timed = |f: &mut dyn FnMut() -> Res<bool>| -> Res<bool> {
                    let t = std::time::Instant::now();
                    let ok = f()?;
                    gate.note(t.elapsed().as_micros() as u64, 0);
                    Ok(ok)
                };
                let step = |conn: &Connection| -> Res<()> {
                    if role == "seal" {
                        if ix.tail_rows(conn)? >= tail_limit
                            && let Some(mut plan) = ix.prepare_seal(conn)?
                        {
                            ix.stage_seal(conn, &mut plan)?;
                            under_gate(&mut || timed(&mut || Ok(ix.publish(conn, &plan)?)))?;
                            ix.checkpoint_wal(conn)?;
                        }
                        if ix.settle_due(conn)? {
                            under_gate(&mut || timed(&mut || Ok(ix.settle(conn)?)))?;
                        }
                        return Ok(());
                    }
                    for _ in 0..=ix.segment_count(conn)? {
                        let Some(mut plan) = ix.prepare_merge(conn, false)? else {
                            break;
                        };
                        ix.stage_merge(conn, &mut plan)?;
                        let swapped =
                            under_gate(&mut || timed(&mut || Ok(ix.publish_merge(conn, &plan)?)))?;
                        ix.checkpoint_wal(conn)?;
                        if swapped != Some(true) {
                            break;
                        }
                    }
                    Ok(())
                };
                // `bg_cache` is the sum over both connections: each thread adds the change of its own part (the sum wraps back, so a smaller
                // part subtracts) and takes its part out when its connection closes
                let mut mine = 0u64;
                while !stop.load(Ordering::Acquire) {
                    let now = cache_used(&conn);
                    bg_cache.fetch_add(now.wrapping_sub(mine), Ordering::Relaxed);
                    mine = now;
                    if let Err(e) = step(&conn) {
                        eprintln!("maintenance thread ({role}): {e}");
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                bg_cache.fetch_sub(mine, Ordering::Relaxed);
            }));
        }
        Ok(())
    }
    /// the main thread's turn at the gate (a no-op for `tv`, whose maintenance runs inline on this thread)
    fn gate_main(&self) -> Option<crate::gate::MainGuard<'_>> {
        if !self.thread {
            return None;
        }
        let g = self.gate.main();
        WAIT_GATE_US.fetch_add(g.waited_us, Ordering::Relaxed);
        Some(g)
    }
    fn after_write(&self) -> Res<()> {
        if !self.thread {
            self.ix.as_ref().unwrap().maintain(&self.c)?;
        }
        Ok(())
    }
}
impl Drop for TvArm {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        for h in self.workers.drain(..) {
            let _ = h.join();
        }
    }
}
impl Arm for TvArm {
    fn load(&mut self, bin: &Bin, rows: &[(u32, usize)]) -> Res<()> {
        self.c
            .execute_batch("CREATE TABLE base (id INTEGER PRIMARY KEY, v BLOB NOT NULL)")?;
        for ch in rows.chunks(5000) {
            let t = self.c.unchecked_transaction()?;
            for (id, pi) in ch {
                t.prepare_cached("INSERT INTO base(id, v) VALUES (?1, ?2)")?
                    .execute(params![id, bin.bytes(*pi)])?;
            }
            t.commit()?;
        }
        let mut cfg = Config::defaults();
        cfg.graph.sq8 = true;
        cfg.build_threads = 2;
        let ix = SqliteIndex::create_over(
            &self.c,
            "ix",
            "base",
            "v",
            bin.d,
            if is_l2() { Metric::L2 } else { Metric::Cosine },
            cfg,
        )?;
        while ix.tail_rows(&self.c)? > 0 {
            if !ix.seal(&self.c)? {
                break;
            }
        }
        ix.maintain(&self.c)?;
        self.ix = Some(Arc::new(ix));
        Ok(())
    }
    fn reopen(&mut self) -> Res<()> {
        let mut cfg = Config::defaults();
        cfg.graph.sq8 = true;
        cfg.build_threads = 2;
        self.ix = Some(Arc::new(SqliteIndex::open(&self.c, "ix", cfg)?));
        Ok(())
    }
    fn start_background(&mut self) -> Res<()> {
        self.start_worker()
    }
    fn settings(&self) -> Vec<f64> {
        if self.lib_default {
            return vec![0.0];
        }
        vec![20.0, 40.0, 80.0, 160.0, 320.0]
    }
    fn set(&mut self, s: f64) {
        self.ef = s as usize;
        // `tvd` with `--fix N`: the library's parameters with compactEfSearch N (the beam of the walk on codes and the rows rescored), to test a default
        self.named = self.lib_default && s > 0.0;
    }
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>> {
        let ix = self.ix.as_ref().unwrap();
        let params = if self.lib_default && self.named {
            // the library's own parameters (graph.efSearch 200) with compactEfSearch named by --fix: 70 is the old default, 80 the new one
            ix.default_params(K).compact_ef(self.ef)
        } else if self.lib_default {
            ix.default_params(K)
        } else {
            SearchParams::new(K, self.ef).compact_ef(self.ef)
        };
        #[cfg(feature = "profile")]
        let misses = cache_misses(&self.c);
        let h = ix.search(&self.c, q, &params, &mut self.sc)?;
        #[cfg(feature = "profile")]
        {
            tiervec::profile::add_misses(cache_misses(&self.c) - misses);
        }
        Ok(h.iter().map(|h| h.id as u32).collect())
    }
    fn work(&self) -> u64 {
        self.sc.distance_work()
    }
    fn shape(&self) -> String {
        // the segments (rows) and the rows of each that a delete or an update hid, and the rows of the tail
        // one read transaction, so that the segments, the marks and the tail are of one snapshot
        let rows = || -> Res<String> {
            self.c.execute_batch("BEGIN")?;
            let r = (|| -> Res<String> {
                let mut st = self.c.prepare("SELECT id, n FROM ix_tv_seg ORDER BY id")?;
                let segs: Vec<(i64, i64)> = st
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<_, _>>()?;
                let mut hide = self
                    .c
                    .prepare("SELECT COUNT(*) FROM ix_tv_del WHERE seg = ?1")?;
                let mut out = String::new();
                for (id, n) in segs {
                    let hidden: i64 = hide.query_row([id], |r| r.get(0))?;
                    out.push_str(&format!(
                        "{}[{id},{n},{hidden}]",
                        if out.is_empty() { "" } else { "," }
                    ));
                }
                let marks: i64 = hide.query_row([0], |r| r.get(0))?;
                let tail = self.ix.as_ref().unwrap().tail_rows(&self.c)?;
                Ok(format!(
                    "{{\"segments\":[{out}],\"marks_all\":{marks},\"tail\":{tail}}}"
                ))
            })();
            let _ = self.c.execute_batch("COMMIT");
            r
        };
        rows().unwrap_or_else(|_| "null".into())
    }
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()> {
        let g = self.gate_main();
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("INSERT INTO base(id, v) VALUES (?1, ?2)")?
                .execute(params![id, bytes_of(v)])
                .map(|_| ())?)
        })?;
        drop(g);
        self.after_write()
    }
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()> {
        let g = self.gate_main();
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("UPDATE base SET v = ?2 WHERE id = ?1")?
                .execute(params![id, bytes_of(v)])
                .map(|_| ())?)
        })?;
        drop(g);
        self.after_write()
    }
    fn delete(&mut self, id: u32) -> Res<()> {
        let g = self.gate_main();
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("DELETE FROM base WHERE id = ?1")?
                .execute(params![id])
                .map(|_| ())?)
        })?;
        drop(g);
        self.after_write()
    }
    fn mem_json(&self) -> String {
        mem_members(&self.c, self.thread.then_some(&*self.bg_cache), true)
    }
    fn profile_json(&self) -> String {
        #[cfg(feature = "profile")]
        return tiervec::profile::report();
        #[cfg(not(feature = "profile"))]
        "null".into()
    }
    fn profile_reset(&self) {
        #[cfg(feature = "profile")]
        tiervec::profile::reset();
    }
    fn profile_commit(&self) {
        #[cfg(feature = "profile")]
        tiervec::profile::commit();
    }
    fn bg_json(&self) -> String {
        if self.thread {
            format!("{{\"kind\":\"maintain\",{}}}", self.gate.json())
        } else {
            "null".into()
        }
    }
    fn conn(&self) -> &Connection {
        &self.c
    }
}

// ---- SQLite vec1, IVF over full vectors ----
pub struct Vec1Arm {
    c: Connection,
    nprobe: f64,
    n: usize,
}
impl Arm for Vec1Arm {
    fn load(&mut self, bin: &Bin, rows: &[(u32, usize)]) -> Res<()> {
        self.c
            .query_row("SELECT vec1_config('nthread', 2)", [], |_| Ok(()))?;
        self.c
            .execute_batch("CREATE VIRTUAL TABLE v USING vec1(vector)")?;
        for ch in rows.chunks(5000) {
            let t = self.c.unchecked_transaction()?;
            for (id, pi) in ch {
                t.prepare_cached("INSERT INTO v(rowid, vector) VALUES (?1, ?2)")?
                    .execute(params![id, bin.bytes(*pi)])?;
            }
            t.commit()?;
        }
        if self.n == 0 {
            return Ok(()); // vec1x: the table is never trained, a search is an exact scan that SQLite sorts
        }
        let nb = ((self.n as f64).sqrt().round() as usize).max(2);
        let json = format!(
            "{{nbucket:{nb}, codesize:0, quantizer:\"none\", distance:\"{}\", nthread:2}}",
            if is_l2() { "l2" } else { "cos" }
        );
        let stride = (self.n / (100 * nb)).max(1) as i64;
        // vec1's k-means starts from random centroids drawn from SQLite's PRNG: fix its seed so the same rows train the same lists
        // (SQLITE_TESTCTRL_PRNG_SEED = 28, then a reset of the generator); `VEC1_SEED=0` leaves it random
        let seed: i32 = env_mib("VEC1_SEED", 1) as i32;
        if seed != 0 {
            // SAFETY: documented SQLite test control with an int seed and a null db handle; sqlite3_randomness(0, NULL) resets the generator
            unsafe {
                rusqlite::ffi::sqlite3_test_control(
                    28,
                    seed,
                    std::ptr::null_mut::<rusqlite::ffi::sqlite3>(),
                );
                rusqlite::ffi::sqlite3_randomness(0, std::ptr::null_mut());
            }
        }
        let model: Vec<u8> = self.c.query_row(
            "SELECT vec1_train(vector, ?1) FROM v WHERE rowid % ?2 = 0",
            params![json, stride],
            |r| r.get(0),
        )?;
        self.c.execute(
            "INSERT INTO v(cmd, arg) VALUES ('rebuild', ?1)",
            params![model],
        )?;
        Ok(())
    }
    fn reopen(&mut self) -> Res<()> {
        self.c
            .query_row("SELECT vec1_config('nthread', 2)", [], |_| Ok(()))?;
        Ok(())
    }
    fn settings(&self) -> Vec<f64> {
        if self.n == 0 {
            vec![0.0]
        } else {
            // up to every list (nprobe = nbucket is an exact search through the lists), so the target recall is always reachable
            let nb = ((self.n as f64).sqrt().round() as usize).max(2) as f64;
            let mut v: Vec<f64> = [2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0, 256.0, 512.0]
                .into_iter()
                .filter(|x| *x < nb)
                .collect();
            v.push(nb);
            v
        }
    }
    fn set(&mut self, s: f64) {
        self.nprobe = s;
    }
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>> {
        if self.n == 0 {
            let mut st = self.c.prepare_cached(if is_l2() {
                "SELECT rowid FROM v ORDER BY vec1_l2_distance(?1, vector) LIMIT 10"
            } else {
                "SELECT rowid FROM v ORDER BY vec1_cos_distance(?1, vector) LIMIT 10"
            })?;
            let r = st.query_map(params![bytes_of(q)], |r| r.get::<_, u32>(0))?;
            return Ok(r.collect::<Result<_, _>>()?);
        }
        let mut st = self.c.prepare_cached("SELECT rowid FROM v(?1, ?2)")?;
        let arg = format!("{{K:{K}, nprobe:{}}}", self.nprobe);
        let r = st.query_map(params![bytes_of(q), arg], |r| r.get::<_, u32>(0))?;
        Ok(r.collect::<Result<Vec<_>, _>>()?)
    }
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("INSERT INTO v(rowid, vector) VALUES (?1, ?2)")?
                .execute(params![id, bytes_of(v)])
                .map(|_| ())?)
        })
    }
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("UPDATE v SET vector = ?2 WHERE rowid = ?1")?
                .execute(params![id, bytes_of(v)])
                .map(|_| ())?)
        })
    }
    fn delete(&mut self, id: u32) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("DELETE FROM v WHERE rowid = ?1")?
                .execute(params![id])
                .map(|_| ())?)
        })
    }
    fn conn(&self) -> &Connection {
        &self.c
    }
}

// ---- plain exact scan over the stored vectors (no index at all) ----
pub struct ScanArm {
    c: Connection,
    dim: usize,
}
impl Arm for ScanArm {
    fn load(&mut self, bin: &Bin, rows: &[(u32, usize)]) -> Res<()> {
        self.dim = bin.d;
        self.c
            .execute_batch("CREATE TABLE base (id INTEGER PRIMARY KEY, v BLOB NOT NULL)")?;
        for ch in rows.chunks(5000) {
            let t = self.c.unchecked_transaction()?;
            for (id, pi) in ch {
                t.prepare_cached("INSERT INTO base(id, v) VALUES (?1, ?2)")?
                    .execute(params![id, bin.bytes(*pi)])?;
            }
            t.commit()?;
        }
        Ok(())
    }
    fn reopen(&mut self) -> Res<()> {
        Ok(())
    }
    fn settings(&self) -> Vec<f64> {
        vec![0.0]
    }
    fn set(&mut self, _s: f64) {}
    /// one pass over `base` with diskann-vector's runtime-dispatched kernel (the one DiskANN3 uses; AVX2 or AVX-512 where the CPU has it): the
    /// blob is copied into an aligned `f32` buffer (a blob has no alignment), then one distance per row; the 10 smallest are kept
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>> {
        use diskann_vector::DistanceFunction;
        use diskann_vector::distance::DistanceProvider;
        let dist = <f32 as DistanceProvider<f32>>::distance_comparer(
            if is_l2() {
                DMetric::L2
            } else {
                DMetric::Cosine
            },
            Some(q.len()),
        );
        let mut buf = vec![0f32; q.len()];
        let mut top: Vec<(f32, u32)> = Vec::with_capacity(K + 1);
        let mut st = self.c.prepare_cached("SELECT id, v FROM base")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let b = r.get_ref(1)?.as_blob()?;
            if b.len() != q.len() * 4 {
                return Err("a stored vector has the wrong length".into());
            }
            for (o, c) in buf.iter_mut().zip(b.as_chunks::<4>().0) {
                *o = f32::from_le_bytes(*c);
            }
            let d = dist.evaluate_similarity(q, buf.as_slice());
            if top.len() < K || d < top[K - 1].0 {
                top.push((d, r.get::<_, u32>(0)?));
                top.sort_by(|a, b| a.0.total_cmp(&b.0));
                top.truncate(K);
            }
        }
        let _ = self.dim;
        Ok(top.iter().map(|t| t.1).collect())
    }
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("INSERT INTO base(id, v) VALUES (?1, ?2)")?
                .execute(params![id, bytes_of(v)])
                .map(|_| ())?)
        })
    }
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("UPDATE base SET v = ?2 WHERE id = ?1")?
                .execute(params![id, bytes_of(v)])
                .map(|_| ())?)
        })
    }
    fn delete(&mut self, id: u32) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("DELETE FROM base WHERE id = ?1")?
                .execute(params![id])
                .map(|_| ())?)
        })
    }
    fn conn(&self) -> &Connection {
        &self.c
    }
}

/// The result of `gate_test`.
pub struct GateOut {
    pub waits: Vec<u64>,
    pub max: u64,
    pub p99: u64,
    pub slices: u64,
    pub lists: u64,
    pub passes: u64,
    pub hold_p99: u64,
    pub hold_max: u64,
}
/// The sweep of kit b, kept only so that the gate test can show that it fails on it: slices of 512 lists, a 20 ms sleep, no gate, always on.
fn legacy_sweeper(dk: Dk, conn: Connection, stop: Arc<AtomicBool>, sw: Arc<Sweep>) {
    let mut lo = 0u32;
    while !stop.load(Ordering::Acquire) {
        let hi = lo.saturating_add(512);
        let r = conn
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(|e| e.to_string())
            .and_then(|_| {
                dk.sweep_range(&conn, lo, hi)
                    .map_err(|e| format!("{e:?}"))?;
                conn.execute_batch("COMMIT").map_err(|e| e.to_string())
            });
        if let Err(e) = r {
            let _ = conn.execute_batch("ROLLBACK");
            *sw.err.lock().unwrap() = Some(e);
            return;
        }
        sw.slices.fetch_add(1, Ordering::Relaxed);
        sw.lists.fetch_add(512, Ordering::Relaxed);
        let max: u32 = conn
            .query_row("SELECT COALESCE(MAX(id), 0) FROM base", [], |r| r.get(0))
            .unwrap_or(0);
        lo = if hi > max { 0 } else { hi };
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}
/// On the sweep of kit b the main thread has SQLite's own back-off with a limit of 5 s: a write that gives up there waited too long too.
fn write_failed(e: Box<dyn std::error::Error>, legacy: bool) -> Box<dyn std::error::Error> {
    if legacy && e.to_string().contains("database is locked") {
        Box::new(crate::tests::WaitedTooLong)
    } else {
        e
    }
}
/// A sweep thread that panicked or stopped on an error did not sweep while the writes were timed, so the waits tell nothing.
fn sweep_ended(joined: std::thread::Result<()>, sw: &Sweep) -> Res<()> {
    joined.map_err(|_| "the sweep thread panicked")?;
    match sw.err.lock().unwrap().take() {
        Some(e) => Err(format!("the sweep thread failed: {e}").into()),
        None => Ok(()),
    }
}
/// A DiskANN3 arm over the database `db` (built by the test), a sweep thread that runs flat out, and `ops` single-row writes of the main thread, one
/// every 5 ms. Returns how long each write waited for the gate and the lock, apart from its work.
pub fn gate_test(db: &Path, bin: &Bin, legacy: bool, ops: usize, n: u32) -> Res<GateOut> {
    let mut c = open_db(db)?;
    if legacy {
        c.busy_timeout(std::time::Duration::from_secs(5))?; // rusqlite's default: SQLite's back-off
    } else {
        c.busy_handler(Some(fast_busy))?;
    }
    let mut arm = DkArm {
        own: false,
        sweep: false,
        c,
        dk: None,
        l: 40,
        db: db.to_path_buf(),
        stop: Arc::new(AtomicBool::new(false)),
        worker: None,
        gate: Gate::new(),
        changed: Arc::new(AtomicU64::new(0)),
        sw: Arc::new(Sweep::default()),
    };
    arm.reopen()?;
    let dk = arm.dk.clone().ok_or("no index")?;
    let conn = open_db(db)?;
    conn.execute_batch("PRAGMA busy_timeout=60000")?;
    let (gate, stop, changed, sw) = (
        arm.gate.clone(),
        arm.stop.clone(),
        arm.changed.clone(),
        arm.sw.clone(),
    );
    let bg = std::thread::spawn(move || {
        if legacy {
            legacy_sweeper(dk, conn, stop, sw)
        } else {
            run_sweeper(dk, conn, gate, stop, changed, true, sw)
        }
    });
    let mut waits = Vec::new();
    let third = (ops / 3).max(1) as u32;
    for i in 0..ops {
        let k = (i / 3) as u32 % third;
        let (g0, l0) = (
            WAIT_GATE_US.load(Ordering::Relaxed),
            WAIT_LOCK_US.load(Ordering::Relaxed),
        );
        let wrote = match i % 3 {
            0 => {
                let id = n + 1 + k;
                arm.add(id, &bin.row(crate::tests::pool_of(id)))
            }
            1 => {
                let id = 2 + k * 10;
                arm.update(id, &bin.row(crate::tests::pool_of(id) + 1))
            }
            _ => arm.delete(n / 2 + 1 + k * 10 % (n / 2)),
        };
        wrote.map_err(|e| write_failed(e, legacy))?;
        waits.push(
            WAIT_GATE_US.load(Ordering::Relaxed) - g0 + WAIT_LOCK_US.load(Ordering::Relaxed) - l0,
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    arm.stop.store(true, Ordering::Release);
    sweep_ended(bg.join(), &arm.sw)?;
    let mut sorted = waits.clone();
    sorted.sort_unstable();
    let g = arm.gate.json();
    let field = |k: &str| -> u64 {
        g.split(&format!("\"{k}\":"))
            .nth(1)
            .and_then(|r| r.split(',').next())
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    };
    Ok(GateOut {
        max: sorted.last().copied().unwrap_or(0),
        p99: sorted[((sorted.len().max(1) - 1) as f64 * 0.99).round() as usize],
        waits,
        slices: arm.sw.slices.load(Ordering::Relaxed),
        lists: arm.sw.lists.load(Ordering::Relaxed),
        passes: arm.sw.passes.load(Ordering::Relaxed),
        hold_p99: field("hold_p99_us"),
        hold_max: field("hold_max_us"),
    })
}

#[cfg(test)]
mod unit {
    use super::*;

    /// A database with a small index of 40 rows, and the index, for the sweep.
    fn small(name: &str) -> (PathBuf, Connection, Dk) {
        let p = std::env::temp_dir().join(format!("dk-{name}-{}.db", std::process::id()));
        for x in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{x}", p.display()));
        }
        let c = open_db(&p).unwrap();
        c.execute_batch("CREATE TABLE base (id INTEGER PRIMARY KEY, v BLOB NOT NULL)")
            .unwrap();
        let dk = Dk::create(
            &c,
            &Settings {
                dim: 8,
                metric: DMetric::L2,
                degree: 8,
                l_build: 16,
                own: false,
                alpha_milli: 1200,
            },
            &[0.5; 8],
        )
        .unwrap();
        for id in 1..=40u32 {
            let v: Vec<f32> = (0..8).map(|i| ((id * 31 + i * 7) % 17) as f32).collect();
            dk.insert(&c, id, &v).unwrap();
        }
        (p, c, dk)
    }

    fn sweeper(
        dk: Dk,
        p: &Path,
        gate: &Arc<Gate>,
        stop: &Arc<AtomicBool>,
        sw: &Arc<Sweep>,
    ) -> std::thread::JoinHandle<()> {
        let conn = open_db(p).unwrap();
        let (gate, stop, sw) = (gate.clone(), stop.clone(), sw.clone());
        std::thread::spawn(move || {
            run_sweeper(dk, conn, gate, stop, Arc::new(AtomicU64::new(0)), true, sw)
        })
    }

    #[test]
    fn a_write_that_gives_up_on_the_lock_waited_too_long_on_kit_b_only() {
        let long = |m: &str, legacy| {
            write_failed(m.to_string().into(), legacy).is::<crate::tests::WaitedTooLong>()
        };
        assert!(long("database is locked", true));
        assert!(!long("database is locked", false));
        assert!(!long("disk I/O error", true));
    }

    #[test]
    fn a_pass_cut_short_is_not_counted() {
        let (p, _c, dk) = small("cut");
        let (gate, stop, sw) = (
            Gate::new(),
            Arc::new(AtomicBool::new(false)),
            Arc::default(),
        );
        // the main thread holds the gate, so the pass starts and cannot sweep a list before the stop
        let held = gate.main();
        let bg = sweeper(dk, &p, &gate, &stop, &sw);
        while !bg.is_finished() && gate.json().contains("\"refused_tries\":0,") {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        stop.store(true, Ordering::Release);
        sweep_ended(bg.join(), &sw).unwrap();
        drop(held);
        assert_eq!(sw.passes.load(Ordering::Relaxed), 0);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn a_failed_sweep_thread_fails_the_test() {
        let (p, c, dk) = small("fail");
        c.execute_batch("DROP TABLE dk_nbr").unwrap();
        let (gate, stop, sw) = (
            Gate::new(),
            Arc::new(AtomicBool::new(false)),
            Arc::default(),
        );
        // it returns on the error by itself, without a stop
        let bg = sweeper(dk, &p, &gate, &stop, &sw);
        let err = sweep_ended(bg.join(), &sw).unwrap_err().to_string();
        assert!(err.starts_with("the sweep thread failed: "), "{err}");
        let _ = std::fs::remove_file(p);
    }
}
