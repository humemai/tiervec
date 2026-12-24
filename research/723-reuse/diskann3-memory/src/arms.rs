//! The arm `dkm` behind the interface that the harness of `../diskann3` calls. Same database settings as its arms (WAL, synchronous
//! NORMAL, 256 MiB page cache or `DK_CACHE_MIB`, one transaction per write, a busy handler that polls every 250 us).
//! Settings from the environment: `DKM_SIGMAS` (4; see `Options::sigmas`), `DKM_RERANK` (the whole list; set alone, it turns the bound off
//! and reads the first N candidates, 40 before the bound), `DKM_THREADS` (of a build; the CPUs seen), `DKM_SNAPSHOT_SHARE` (0.1), `DKM_SAVE_ON_CLOSE` (1), `DKM_ALPHA` (1.2), `DKM_SATURATE` (1), `DKM_DEGREE` (32), `DKM_L_BUILD` (200),
//! `DKM_APPLY` (`background`, `commit`, or a number of rows up to which a commit applies them itself).
use crate::data::{Bin, K};
use crate::{Args, Res};
use diskann3_memory_proto::{Apply, Index, Options};
use rusqlite::{Connection, params};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

/// The distance of the run: cosine (default) or squared L2, set once from `--metric`.
pub static L2: AtomicBool = AtomicBool::new(false);
pub fn is_l2() -> bool {
    L2.load(Ordering::Relaxed)
}
fn env<T: std::str::FromStr>(k: &str, d: T) -> T {
    std::env::var(k)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(d)
}
pub fn cache_mib() -> u64 {
    env("DK_CACHE_MIB", 256)
}
pub fn mmap_mib() -> u64 {
    env("DK_MMAP_MIB", 0)
}
/// Time the main thread waited for SQLite's write lock (there is no write gate in this arm).
pub static WAIT_GATE_US: AtomicU64 = AtomicU64::new(0);
pub static WAIT_LOCK_US: AtomicU64 = AtomicU64::new(0);

pub fn apply_of(s: &str) -> Apply {
    match s {
        "commit" => Apply::Commit,
        "background" => Apply::Background,
        n => Apply::Upto(
            n.parse()
                .unwrap_or_else(|_| crate::die("apply is commit, background, or a number")),
        ),
    }
}

/// The efforts that the harness tries, for every arm (`l_search` of `dkm`, `efSearch` of the `tv-` arms): the grid of the fair round of
/// research/752-core-bakeoff up to 1,000, with steps between where it is coarse. The harness takes the least that reaches `--target`.
pub const EFFORTS: [f64; 28] = [
    10.0, 16.0, 20.0, 24.0, 28.0, 32.0, 36.0, 40.0, 48.0, 56.0, 64.0, 72.0, 80.0, 88.0, 96.0,
    108.0, 120.0, 140.0, 160.0, 192.0, 240.0, 320.0, 384.0, 480.0, 640.0, 800.0, 900.0, 1000.0,
];

pub fn options(dim: usize) -> Options {
    let mut o = Options::new(dim, is_l2());
    o.apply = apply_of(&env("DKM_APPLY", "background".to_string()));
    // DKM_RERANK=N alone is the behaviour before the bound: the first N candidates are all read (N was 40)
    if let Ok(n) = std::env::var("DKM_RERANK") {
        o.rerank = n
            .parse()
            .unwrap_or_else(|_| crate::die("DKM_RERANK: not a number"));
        o.sigmas = 0.0;
    }
    o.sigmas = env("DKM_SIGMAS", o.sigmas);
    o.threads = env("DKM_THREADS", o.threads);
    o.snapshot_share = env("DKM_SNAPSHOT_SHARE", o.snapshot_share);
    o.save_on_close = env("DKM_SAVE_ON_CLOSE", 1u8) != 0;
    o.build.alpha = env("DKM_ALPHA", o.build.alpha);
    o.build.degree = env("DKM_DEGREE", o.build.degree);
    o.build.l_build = env("DKM_L_BUILD", o.build.l_build);
    o.build.saturate = env("DKM_SATURATE", 1u8) != 0;
    o
}

fn fast_busy(n: i32) -> bool {
    std::thread::sleep(std::time::Duration::from_micros(250));
    n < 240_000
}
pub fn open_db(p: &Path) -> Res<Connection> {
    let mut c = Connection::open(p)?;
    c.execute_batch(&format!(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA wal_autocheckpoint={}; PRAGMA cache_size=-{}; PRAGMA mmap_size={};",
        diskann3_memory_proto::WAL_PAGES,
        cache_mib() * 1024,
        mmap_mib() << 20
    ))?;
    c.busy_handler(Some(fast_busy))?;
    Ok(c)
}
pub fn bytes_of(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// diskann-wide's runtime pick (the same tests as its `arch_number`, as in the old harness).
pub fn kernel_of(kind: &str) -> (String, bool) {
    if crate::tv::KINDS.contains(&kind) {
        return crate::tv::kernel();
    }
    if crate::vec1::KINDS.contains(&kind) {
        return crate::vec1::kernel();
    }
    #[cfg(target_arch = "x86_64")]
    let (level, ok) = {
        use std::arch::is_x86_feature_detected as f;
        if f!("avx512f") && f!("avx512bw") && f!("avx512vnni") && f!("avx512vbmi") {
            ("V4", true)
        } else if f!("avx2") && f!("fma") {
            ("V3", true)
        } else {
            ("scalar", true)
        }
    };
    #[cfg(not(target_arch = "x86_64"))]
    let (level, ok) = ("other", true);
    (format!("diskann-wide {level}"), ok)
}

pub trait Arm {
    fn load(&mut self, bin: &Bin, rows: &[(u32, usize)]) -> Res<()>;
    fn reopen(&mut self) -> Res<()>;
    fn settings(&self) -> Vec<f64>;
    fn set(&mut self, s: f64);
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>>;
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()>;
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()>;
    fn delete(&mut self, id: u32) -> Res<()>;
    fn conn(&self) -> &Connection;
    fn bg_json(&self) -> String;
    fn mem_json(&self) -> String;
    fn profile_json(&self) -> String {
        "null".into()
    }
    fn profile_reset(&self) {}
    fn profile_commit(&self) {}
    fn work(&self) -> u64 {
        0
    }
    fn shape(&self) -> String;
    fn start_background(&mut self) -> Res<()> {
        Ok(())
    }
}

struct DkmArm {
    c: Connection,
    db: PathBuf,
    ix: Option<Index>,
    /// searches that ran while a snapshot was being written, and the slowest of them
    during_snapshot: Cell<(u64, u64)>,
    /// the length of the exact list at every search, in the order of the searches
    list: Vec<u32>,
    /// searches of the stream, and `Index::rows_read` when it started
    searches: u64,
    rows_before: u64,
}
/// Mean and largest list length in each tenth of the searches.
fn by_tenth(v: &[u32]) -> String {
    let parts: Vec<String> = v
        .chunks(v.len().div_ceil(10).max(1))
        .map(|p| {
            let mean = p.iter().map(|x| *x as f64).sum::<f64>() / p.len() as f64;
            format!("[{mean:.1},{}]", p.iter().max().copied().unwrap_or(0))
        })
        .collect();
    format!("[{}]", parts.join(","))
}

pub fn tx<T>(c: &Connection, f: impl FnOnce() -> Res<T>) -> Res<T> {
    let t = Instant::now();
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

impl DkmArm {
    fn ix(&self) -> Res<&Index> {
        self.ix
            .as_ref()
            .ok_or_else(|| "the index is not open".into())
    }
    fn open(&mut self, dim: usize) -> Res<()> {
        self.ix = Some(Index::open(&self.db, options(dim)).map_err(|e| e.to_string())?);
        Ok(())
    }
}

impl Arm for DkmArm {
    fn load(&mut self, bin: &Bin, rows: &[(u32, usize)]) -> Res<()> {
        self.c
            .execute_batch("CREATE TABLE base(id INTEGER PRIMARY KEY, v BLOB NOT NULL)")?;
        tx(&self.c, || {
            let mut st = self.c.prepare("INSERT INTO base(id, v) VALUES (?1, ?2)")?;
            for &(id, pi) in rows {
                st.execute(params![id, bin.bytes(pi)])?;
            }
            Ok(())
        })?;
        self.open(bin.d)
    }
    fn reopen(&mut self) -> Res<()> {
        let n: usize = self
            .c
            .query_row("SELECT length(v) FROM base LIMIT 1", [], |r| {
                r.get::<_, i64>(0)
            })? as usize;
        self.ix = None;
        self.open(n / 4)
    }
    fn settings(&self) -> Vec<f64> {
        EFFORTS.to_vec()
    }
    fn start_background(&mut self) -> Res<()> {
        // the stream starts here: the effort is chosen
        self.searches = 0;
        self.rows_before = self.ix()?.rows_read();
        Ok(())
    }
    fn set(&mut self, s: f64) {
        if let Some(ix) = &self.ix {
            ix.set_effort(s as usize, options(1).rerank.min(s as usize));
        }
    }
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>> {
        let ix = self.ix()?;
        let snap = ix.snapshotting();
        let t = Instant::now();
        let r = ix.search(&self.c, q, K).map_err(|e| e.to_string())?;
        if snap || ix.snapshotting() {
            let (n, max) = self.during_snapshot.get();
            self.during_snapshot
                .set((n + 1, max.max(t.elapsed().as_micros() as u64)));
        }
        let len = ix.pending_last() as u32;
        self.list.push(len);
        self.searches += 1;
        Ok(r.into_iter().map(|x| x.0 as u32).collect())
    }
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()> {
        tx(&self.c, || {
            self.c
                .prepare_cached("INSERT INTO base(id, v) VALUES (?1, ?2)")?
                .execute(params![id, bytes_of(v)])?;
            Ok(())
        })?;
        self.ix()?.committed();
        Ok(())
    }
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()> {
        tx(&self.c, || {
            self.c
                .prepare_cached("UPDATE base SET v = ?2 WHERE id = ?1")?
                .execute(params![id, bytes_of(v)])?;
            Ok(())
        })?;
        self.ix()?.committed();
        Ok(())
    }
    fn delete(&mut self, id: u32) -> Res<()> {
        tx(&self.c, || {
            self.c
                .prepare_cached("DELETE FROM base WHERE id = ?1")?
                .execute(params![id])?;
            Ok(())
        })?;
        self.ix()?.committed();
        Ok(())
    }
    fn conn(&self) -> &Connection {
        &self.c
    }
    fn shape(&self) -> String {
        let Some(ix) = &self.ix else {
            return "null".into();
        };
        let (live, slots, free, retired, degree) = ix.shape();
        format!(
            "{{\"live\":{live},\"slots\":{slots},\"free\":{free},\"retired\":{retired},\"mean_degree\":{degree:.1}}}"
        )
    }
    fn bg_json(&self) -> String {
        let Some(ix) = &self.ix else {
            return "null".into();
        };
        let s = ix.stats();
        let (n, max) = self.during_snapshot.get();
        format!(
            "{{\"opened_from\":\"{}\",\"open_ms\":{:.0},\"snapshots\":{},\"snapshot_ms_total\":{:.0},\"snapshot_ms_max\":{:.0},\"snapshot_bytes_last\":{},\"snapshot_bytes_total\":{},\"trim_busy\":{},\"passes\":{},\"errors\":{},\"full_scans\":{},\"reloads\":{},\"last_error\":\"{}\",\"pending_max\":{},\"searches_during_snapshot\":{n},\"search_max_us_during_snapshot\":{max},\"rerank\":{},\"sigmas\":{},\"rows_per_search\":{:.2},\"apply\":\"{:?}\",\"list_by_tenth\":{},\"shape\":{}}}",
            s.opened_from,
            s.open_ms,
            s.snapshots,
            s.snapshot_ms_total,
            s.snapshot_ms_max,
            s.snapshot_bytes_last,
            s.snapshot_bytes_total,
            s.trim_busy,
            s.passes,
            s.errors,
            s.full_scans,
            s.reloads,
            s.last_error
                .replace(|c: char| c == '"' || c == '\\' || c.is_control(), "'"),
            ix.pending_max(),
            // null: the whole candidate list
            Some(options(1).rerank)
                .filter(|n| *n != usize::MAX)
                .map_or("null".to_string(), |n| n.to_string()),
            options(1).sigmas,
            (ix.rows_read() - self.rows_before) as f64 / self.searches.max(1) as f64,
            options(1).apply,
            by_tenth(&self.list),
            self.shape()
        )
    }
    fn mem_json(&self) -> String {
        let (mut cur, mut hi) = (0i32, 0i32);
        // SAFETY: the handle is open and owned by `c`; the two out-values are local integers
        unsafe {
            rusqlite::ffi::sqlite3_db_status(
                self.c.handle(),
                rusqlite::ffi::SQLITE_DBSTATUS_CACHE_USED,
                &mut cur,
                &mut hi,
                0,
            );
        }
        format!("\"cache_used_main_bytes\":{cur}")
    }
}

pub fn make(kind: &str, db: &Path, _n: usize) -> Res<Box<dyn Arm>> {
    if let Some(k) = crate::tv::KINDS.iter().find(|k| **k == kind) {
        return Ok(Box::new(crate::tv::TvArm::new(k, db)?));
    }
    if let Some(k) = crate::vec1::KINDS.iter().find(|k| **k == kind) {
        return Ok(Box::new(crate::vec1::Vec1Arm::new(k, db)?));
    }
    if kind != "dkm" {
        return Err(
            "the arms of this folder are dkm, the tv- arms of tv.rs and the vec1- arms of vec1.rs"
                .into(),
        );
    }
    // the database of an earlier run at this path was removed by the harness; its snapshot goes too
    let _ = std::fs::remove_file(format!("{}.dkindex", db.display()));
    Ok(Box::new(DkmArm {
        c: open_db(db)?,
        db: db.to_path_buf(),
        ix: None,
        during_snapshot: Cell::default(),
        list: Vec::new(),
        searches: 0,
        rows_before: 0,
    }))
}

/// `opentime --db F`: the time to open the database that a run left (the snapshot and the log after it), and the memory then.
pub fn opentime_cmd(a: &Args) -> Res<()> {
    let db = PathBuf::from(a.req("db"));
    if let Some(k) = a
        .get("arm")
        .filter(|k| crate::vec1::KINDS.contains(&k.as_str()))
    {
        return crate::vec1::opentime(&k, &db);
    }
    if let Some(k) = a.get("arm").filter(|k| k != "dkm") {
        return crate::tv::opentime(&k, &db);
    }
    let c = open_db(&db)?;
    let bytes: i64 = c.query_row("SELECT length(v) FROM base LIMIT 1", [], |r| r.get(0))?;
    let mut o = options(bytes as usize / 4);
    o.apply = Apply::Manual;
    let ix = Index::open(&db, o).map_err(|e| e.to_string())?;
    let s = ix.stats();
    let size = |p: String| std::fs::metadata(p).map_or(0, |m| m.len());
    println!(
        "{{\"opened_from\":\"{}\",\"open_ms\":{:.0},\"replayed_rows\":{},\"snapshot_bytes\":{},\"db_bytes\":{},\"rss_kib\":{},\"vmhwm_kib\":{}}}",
        s.opened_from,
        s.open_ms,
        s.replayed,
        size(format!("{}.dkindex", db.display())),
        size(db.display().to_string()),
        bakeoff_stream::proc::status("VmRSS:"),
        bakeoff_stream::proc::status("VmHWM:")
    );
    Ok(())
}
