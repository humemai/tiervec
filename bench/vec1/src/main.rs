//! tiervec against SQLite vec1, one cell per process (humemai/tiervec#502).
//!
//! `truth`  exact top-k of the first `--nq` queries over the first `--n` base rows (brute force, all cores), written as u32 nq, u32 k, then
//!          nq*k u32 ids (row index + 1). With `--published <file>` it also compares the first `--k` of each published row with ours.
//! `run`    one arm on one data set and size: load, build, restart, sweep the search setting. Prints one JSON object per line to `--out`.
//!          `--phase all` (default) does everything in one process; `--phase build` loads, builds and stops, keeping the database;
//!          `--phase search --state warm|cold` opens a kept database and sweeps it (cold: every page a query touches comes from the disk).
//! `evict`  drops the operating system's cached pages of a database file (and its -wal and -shm).
//!
//! Arms (all on the one SQLite that rusqlite links, one database file each, WAL, the same cache size):
//!   vec1-opq   vec1 virtual table, OPQ codes, reranked in SQL against the vector that vec1 keeps (K=100 -> 10)
//!   vec1-ivf   vec1 virtual table, IVF with no quantizer (full vectors in the index), no rerank
//!   tv-over    tiervec `create_over` a plain table: SQ8 graph, rescored from the host column (store-once)
//!   tv-own     tiervec `create`: SQ8 graph, the index keeps its own copy of every vector (`_tv_vec`), the host table does not exist
//!   tv-codes   tiervec `create_over` with `graph.sq8Only`: SQ8 codes only, no rescore
// the distance loops chunk by 8 on purpose (they auto-vectorize), and the sweep indexes the truth by query number
#![allow(clippy::chunks_exact_to_as_chunks, clippy::needless_range_loop)]

mod churn;
mod runbook;

use rusqlite::{Connection, params};
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::time::Instant;
use tiervec::{Config, Metric, Scratch, SearchParams, SqliteIndex};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

pub fn die(msg: &str) -> ! {
    eprintln!("error: {msg}");
    std::process::exit(2)
}

pub struct Args(Vec<String>);
impl Args {
    pub fn get(&self, key: &str) -> Option<String> {
        self.0
            .windows(2)
            .find(|w| w[0] == format!("--{key}"))
            .map(|w| w[1].clone())
    }
    pub fn req(&self, key: &str) -> String {
        self.get(key)
            .unwrap_or_else(|| die(&format!("--{key} is required")))
    }
    pub fn num<T: std::str::FromStr>(&self, key: &str, default: Option<T>) -> T {
        match self.get(key) {
            Some(v) => v
                .parse()
                .unwrap_or_else(|_| die(&format!("--{key} {v}: not a number"))),
            None => default.unwrap_or_else(|| die(&format!("--{key} is required"))),
        }
    }
}

// ---- data files: u32 n, u32 d (little endian), then n*d f32 ----

struct Bin {
    file: File,
    n: usize,
    d: usize,
}
impl Bin {
    fn open(path: &str) -> Bin {
        let file = File::open(path).unwrap_or_else(|e| die(&format!("{path}: {e}")));
        let mut h = [0u8; 8];
        file.read_exact_at(&mut h, 0)
            .unwrap_or_else(|e| die(&format!("{path}: {e}")));
        let n = u32::from_le_bytes(h[0..4].try_into().unwrap()) as usize;
        let d = u32::from_le_bytes(h[4..8].try_into().unwrap()) as usize;
        Bin { file, n, d }
    }
    /// the bytes of rows `[start, start+count)`; fails when the file is shorter (the header of a prefix file may name more rows than it holds)
    fn rows(&self, start: usize, count: usize) -> Vec<u8> {
        let mut buf = vec![0u8; count * self.d * 4];
        self.file
            .read_exact_at(&mut buf, 8 + (start * self.d * 4) as u64)
            .unwrap_or_else(|e| die(&format!("read rows {start}+{count}: {e}")));
        buf
    }
}
pub fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect()
}

// ---- exact truth ----

#[derive(Clone, Copy, PartialEq)]
struct Key(f32, u32);
impl Eq for Key {}
impl PartialOrd for Key {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Key {
    fn cmp(&self, o: &Self) -> Ordering {
        self.0.total_cmp(&o.0).then(self.1.cmp(&o.1))
    }
}

fn l2(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    for (x, y) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for i in 0..8 {
            let t = x[i] - y[i];
            acc[i] += t * t;
        }
    }
    let mut s: f32 = acc.iter().sum();
    for (x, y) in a
        .chunks_exact(8)
        .remainder()
        .iter()
        .zip(b.chunks_exact(8).remainder())
    {
        s += (x - y) * (x - y);
    }
    s
}
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    for (x, y) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for i in 0..8 {
            acc[i] += x[i] * y[i];
        }
    }
    let mut s: f32 = acc.iter().sum();
    for (x, y) in a
        .chunks_exact(8)
        .remainder()
        .iter()
        .zip(b.chunks_exact(8).remainder())
    {
        s += x * y;
    }
    s
}

fn metric_of(name: &str) -> Metric {
    match name {
        "l2" => Metric::L2,
        "cosine" => Metric::Cosine,
        other => die(&format!("--metric {other}: l2 or cosine")),
    }
}

fn truth(a: &Args) -> Res<()> {
    let (base, queries) = (Bin::open(&a.req("data")), Bin::open(&a.req("queries")));
    let (n, nq, k): (usize, usize, usize) =
        (a.num("n", None), a.num("nq", None), a.num("k", Some(10)));
    let metric = metric_of(&a.req("metric"));
    let threads: usize = a.num("threads", Some(8));
    if base.d != queries.d || n > base.n {
        die("dimension mismatch");
    }
    if threads == 0 {
        die("--threads must be at least 1");
    }
    if k == 0 || k > n {
        die("--k must satisfy 1 <= k <= --n");
    }
    let d = base.d;
    let mut qs = floats(&queries.rows(0, nq));
    if metric == Metric::Cosine {
        for q in qs.chunks_exact_mut(d) {
            let norm = dot(q, q).sqrt();
            if norm > 0.0 {
                q.iter_mut().for_each(|x| *x /= norm);
            }
        }
    }
    const CHUNK: usize = 2048;
    let next = AtomicUsize::new(0);
    let heaps: Vec<Vec<BinaryHeap<Key>>> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut heaps: Vec<BinaryHeap<Key>> =
                        (0..nq).map(|_| BinaryHeap::new()).collect();
                    loop {
                        let c = next.fetch_add(1, AtomicOrdering::Relaxed);
                        let start = c * CHUNK;
                        if start >= n {
                            break;
                        }
                        let count = CHUNK.min(n - start);
                        let rows = floats(&base.rows(start, count));
                        for (qi, q) in qs.chunks_exact(d).enumerate() {
                            for (ri, r) in rows.chunks_exact(d).enumerate() {
                                let dist = match metric {
                                    Metric::Cosine => {
                                        // vec1 convention: a zero vector is at distance 1 from everything
                                        let rn = dot(r, r).sqrt();
                                        if rn > 0.0 { 1.0 - dot(q, r) / rn } else { 1.0 }
                                    }
                                    _ => l2(q, r),
                                };
                                let key = Key(dist, (start + ri + 1) as u32);
                                let h = &mut heaps[qi];
                                if h.len() < k {
                                    h.push(key);
                                } else if key < *h.peek().unwrap() {
                                    h.pop();
                                    h.push(key);
                                }
                            }
                        }
                    }
                    heaps
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut out: Vec<u8> = Vec::new();
    out.extend((nq as u32).to_le_bytes());
    out.extend((k as u32).to_le_bytes());
    let mut ours: Vec<Vec<u32>> = Vec::new();
    for qi in 0..nq {
        let mut all: Vec<Key> = heaps.iter().flat_map(|h| h[qi].iter().copied()).collect();
        all.sort();
        let ids: Vec<u32> = all.iter().take(k).map(|k| k.1).collect();
        ours.push(ids);
    }
    for ids in &ours {
        ids.iter().for_each(|id| out.extend(id.to_le_bytes()));
    }
    // written under a temp name and renamed once the comparison with the published truth has run, so a failed run leaves no truth file
    let final_path = a.req("out");
    let tmp_path = format!("{final_path}.part");
    fs::write(&tmp_path, &out)?;
    println!("TRUTH n={n} nq={nq} k={k} metric={}", a.req("metric"));
    if let Some(p) = a.get("published") {
        let f = File::open(&p)?;
        let mut h = [0u8; 8];
        f.read_exact_at(&mut h, 0)?;
        let (pnq, pk) = (
            u32::from_le_bytes(h[..4].try_into()?) as usize,
            u32::from_le_bytes(h[4..].try_into()?) as usize,
        );
        if pnq < nq {
            die("the published truth has fewer queries");
        }
        let mut sum = 0usize;
        for (qi, ids) in ours.iter().enumerate() {
            let mut row = vec![0u8; k * 4];
            f.read_exact_at(&mut row, 8 + (qi * pk * 4) as u64)?;
            let theirs: Vec<u32> = row
                .chunks_exact(4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()) + 1)
                .collect();
            sum += ids.iter().filter(|i| theirs.contains(i)).count();
        }
        println!(
            "PUBLISHED_AGREEMENT overlap_at_{k}={:.6} queries={nq}",
            sum as f64 / (nq * k) as f64
        );
    }
    fs::rename(&tmp_path, &final_path)?;
    Ok(())
}

// ---- measurement helpers ----

pub fn proc_kib(key: &str) -> u64 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(key))
                .map(|l| l.to_string())
        })
        .and_then(|l| l.split_whitespace().nth(1).and_then(|v| v.parse().ok()))
        .unwrap_or(0)
}
/// the peak of VmRSS restarts here (Linux: 5 in clear_refs)
fn reset_peak() {
    let _ = fs::write("/proc/self/clear_refs", "5");
}
/// (rchar, read_bytes) of this process from /proc/self/io: read_bytes counts only what the block layer fetched from the disk
fn read_io() -> (u64, u64) {
    let s = fs::read_to_string("/proc/self/io").unwrap_or_default();
    let f = |k: &str| {
        s.lines()
            .find(|l| l.starts_with(k))
            .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
            .unwrap_or(0)
    };
    (f("rchar:"), f("read_bytes:"))
}
/// peak memory of this process's cgroup (cgroup v2 memory.peak, page cache included), 0 when the file is not there
fn cgroup_peak_kib() -> u64 {
    let cg = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    let rel = cg.lines().find_map(|l| l.strip_prefix("0::")).unwrap_or("");
    fs::read_to_string(format!("/sys/fs/cgroup{rel}/memory.peak"))
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(0, |b| b / 1024)
}
unsafe extern "C" {
    fn posix_fadvise(fd: i32, offset: i64, len: i64, advice: i32) -> i32;
}
const POSIX_FADV_DONTNEED: i32 = 4;
/// Drops the cached pages of the database file, its -wal and its -shm for this host's page cache only (no root, no host-wide drop):
/// fsync first (DONTNEED skips dirty pages), then posix_fadvise(DONTNEED) on the whole file. A nonzero return is an error.
fn evict(db: &Path) -> Res<()> {
    for ext in ["", "-wal", "-shm"] {
        let p = format!("{}{ext}", db.display());
        let Ok(f) = File::open(&p) else { continue };
        f.sync_all()?;
        // SAFETY: the descriptor is open and owned by `f`; offset 0 and length 0 mean the whole file
        let rc = unsafe { posix_fadvise(f.as_raw_fd(), 0, 0, POSIX_FADV_DONTNEED) };
        if rc != 0 {
            return Err(format!("posix_fadvise({p}) returned {rc}").into());
        }
    }
    Ok(())
}
/// Reads the database file once, front to back, so that the operating system holds all of its pages (the cached state).
fn read_through(db: &Path) -> Res<()> {
    let mut buf = vec![0u8; 8 << 20];
    for ext in ["", "-wal"] {
        let Ok(mut f) = File::open(format!("{}{ext}", db.display())) else {
            continue;
        };
        while f.read(&mut buf)? > 0 {}
    }
    Ok(())
}
fn file_size(p: &Path) -> u64 {
    fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

/// A string as a JSON string literal (quotes included).
fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

struct Out {
    file: File,
    common: String,
}
impl Out {
    fn line(&mut self, kind: &str, fields: &str) {
        use std::io::Write;
        let l = format!("{{\"kind\":\"{kind}\",{}{}}}\n", self.common, fields);
        print!("{l}");
        self.file.write_all(l.as_bytes()).unwrap();
    }
}

#[cfg(vec1_avx2)]
unsafe extern "C" {
    fn sqlite3Vec1InitAVX2(
        db: *mut rusqlite::ffi::sqlite3,
        err: *mut *mut std::ffi::c_char,
        api: *const std::ffi::c_void,
    ) -> std::ffi::c_int;
}
unsafe extern "C" {
    fn h2h_vec1_init(
        db: *mut rusqlite::ffi::sqlite3,
        err: *mut *mut std::ffi::c_char,
        api: *const std::ffi::c_void,
    ) -> std::ffi::c_int;
}

fn register_vec1(c: &Connection) -> Res<()> {
    let mut err: *mut std::ffi::c_char = std::ptr::null_mut();
    #[cfg(vec1_avx2)]
    let init = if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
        sqlite3Vec1InitAVX2
    } else {
        h2h_vec1_init
    };
    #[cfg(not(vec1_avx2))]
    let init = h2h_vec1_init;
    // SAFETY: the handle is open and owned by `c`; with VEC1_STATIC the API table is not read
    let rc = unsafe { init(c.handle(), &mut err, std::ptr::null()) };
    if rc != rusqlite::ffi::SQLITE_OK {
        return Err(format!("vec1 init failed: code {rc}").into());
    }
    Ok(())
}

fn open(path: &Path, cache_kib: i64) -> Res<Connection> {
    let c = Connection::open(path)?;
    c.execute_batch(&format!(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-{cache_kib}; PRAGMA mmap_size=0;"
    ))?;
    register_vec1(&c)?;
    Ok(c)
}

pub fn percentile(sorted: &[u64], p: f64) -> f64 {
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[i] as f64 / 1000.0
}

const HOST_TABLE: &str = "base";
const INDEX: &str = "ix";

fn tv_config(arm: &str, threads: u32) -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.graph.sq8_only = arm == "tv-codes"; // tv-own and tv-over keep the codes and rescore
    cfg.graph.sq8_centered = Some(false); // as in the published runs, not the default of a new cosine index (#779)
    cfg.build_threads = threads;
    cfg
}

fn run(a: &Args) -> Res<()> {
    let arm = a.req("arm");
    let (base, queries) = (Bin::open(&a.req("data")), Bin::open(&a.req("queries")));
    let (n, nq): (usize, usize) = (a.num("n", None), a.num("nq", None));
    let (metric_name, threads): (String, usize) = (a.req("metric"), a.num("threads", Some(8)));
    let cache_kib: i64 = a.num("cache-kib", Some(262_144));
    let rep: usize = a.num("rep", Some(1));
    let label = a.req("label");
    let phase = a.get("phase").unwrap_or_else(|| "all".into());
    let state = a.get("state").unwrap_or_else(|| "none".into());
    if !["all", "build", "search"].contains(&phase.as_str())
        || !["none", "warm", "cold"].contains(&state.as_str())
    {
        die("--phase all|build|search, --state none|warm|cold");
    }
    if (phase == "search") != (state != "none") {
        die("--state warm|cold goes with --phase search, and only with it");
    }
    let cold = state == "cold";
    let work = PathBuf::from(a.req("work"));
    fs::create_dir_all(&work)?;
    let db = work.join("db.sqlite");
    if phase != "search" {
        for ext in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{ext}", db.display()));
        }
    } else if !db.exists() {
        die("--phase search needs the database of a build phase in --work");
    }
    let metric = metric_of(&metric_name);
    if base.d != queries.d || n > base.n {
        die("dimension mismatch or --n above the rows of the file");
    }
    let d = base.d;
    let k = 10usize;
    let tr = fs::read(a.req("truth"))?;
    let (tnq, tk) = (
        u32::from_le_bytes(tr[0..4].try_into()?) as usize,
        u32::from_le_bytes(tr[4..8].try_into()?) as usize,
    );
    if tnq < nq || tk < k {
        die("the truth file has fewer queries or a smaller k");
    }
    let truth_ids: Vec<Vec<i64>> = (0..nq)
        .map(|q| {
            (0..k)
                .map(|i| {
                    u32::from_le_bytes(
                        tr[8 + (q * tk + i) * 4..12 + (q * tk + i) * 4]
                            .try_into()
                            .unwrap(),
                    ) as i64
                })
                .collect()
        })
        .collect();
    let qbytes = queries.rows(0, nq);
    let qfloats = floats(&qbytes);
    let is_vec1 = arm.starts_with("vec1");
    let nbucket = ((n as f64).sqrt().round() as usize).max(2);
    let codesize: usize = a.num("codesize", Some(48));
    let dist_json = if metric == Metric::Cosine {
        "cos"
    } else {
        "l2"
    };
    let dist_fn = if metric == Metric::Cosine {
        "vec1_cos_distance"
    } else {
        "vec1_l2_distance"
    };
    let mut out = Out {
        file: fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(a.req("out"))?,
        common: format!(
            "\"label\":{},\"arm\":{},\"phase\":\"{phase}\",\"state\":\"{state}\",\"n\":{n},\"dim\":{d},\"metric\":{},\"rep\":{rep},\"threads\":{threads},\"nq\":{nq},\"cache_kib\":{cache_kib},\"sqlite\":{},",
            json_str(&label),
            json_str(&arm),
            json_str(&metric_name),
            json_str(rusqlite::version())
        ),
    };

    if phase != "search" {
        // ---- load ----
        let c = open(&db, cache_kib)?;
        let t0 = Instant::now();
        if is_vec1 {
            c.query_row(
                "SELECT vec1_config('nthread', ?1)",
                params![threads as i64],
                |_| Ok(()),
            )?;
            c.execute_batch("CREATE VIRTUAL TABLE v USING vec1(vector)")?;
        } else if arm != "tv-own" {
            c.execute_batch(&format!(
                "CREATE TABLE {HOST_TABLE} (id INTEGER PRIMARY KEY, v BLOB NOT NULL)"
            ))?;
        }
        // tv-own: the index owns the vectors (store twice: the index's own table and the segment), fed through `add`
        let mut own_ix: Option<SqliteIndex> = if arm == "tv-own" {
            Some(SqliteIndex::create(
                &c,
                INDEX,
                d,
                metric,
                tv_config(&arm, threads as u32),
            )?)
        } else {
            None
        };
        const BATCH: usize = 5000;
        let mut start = 0;
        while start < n {
            let count = BATCH.min(n - start);
            let rows = base.rows(start, count);
            let tx = c.unchecked_transaction()?;
            if let Some(ix) = &own_ix {
                for (i, r) in rows.chunks_exact(d * 4).enumerate() {
                    ix.add(&tx, (start + i + 1) as i64, &floats(r))?;
                }
            } else {
                let mut st = if is_vec1 {
                    tx.prepare_cached("INSERT INTO v(rowid, vector) VALUES (?1, ?2)")?
                } else {
                    tx.prepare_cached(&format!("INSERT INTO {HOST_TABLE}(id, v) VALUES (?1, ?2)"))?
                };
                for (i, r) in rows.chunks_exact(d * 4).enumerate() {
                    st.execute(params![(start + i + 1) as i64, r])?;
                }
            }
            tx.commit()?;
            start += count;
        }
        let load_s = t0.elapsed().as_secs_f64();
        out.line("load", &format!("\"load_s\":{load_s:.3}"));

        // ---- build ----
        let t1 = Instant::now();
        let (mut train_s, mut rebuild_s, mut segments) = (0.0, 0.0, 0usize);
        let cfg = tv_config(&arm, threads as u32);
        let ix: Option<SqliteIndex> = if is_vec1 {
            let (q, cs) = if arm == "vec1-opq" {
                ("opq", codesize)
            } else {
                ("none", 0)
            };
            let json = format!(
                "{{nbucket:{nbucket}, codesize:{cs}, quantizer:\"{q}\", distance:\"{dist_json}\", nthread:{threads}}}"
            );
            let stride = (n / (100 * nbucket)).max(1) as i64;
            let tt = Instant::now();
            let model: Vec<u8> = c.query_row(
                "SELECT vec1_train(vector, ?1) FROM v WHERE rowid % ?2 = 0",
                params![json, stride],
                |r| r.get(0),
            )?;
            train_s = tt.elapsed().as_secs_f64();
            let tr = Instant::now();
            c.execute(
                "INSERT INTO v(cmd, arg) VALUES ('rebuild', ?1)",
                params![model],
            )?;
            rebuild_s = tr.elapsed().as_secs_f64();
            None
        } else {
            let ix = match own_ix.take() {
                Some(ix) => ix,
                None => {
                    SqliteIndex::create_over(&c, INDEX, HOST_TABLE, "v", d, metric, cfg.clone())?
                }
            };
            while ix.tail_rows(&c)? > 0 {
                if !ix.seal(&c)? {
                    break;
                }
            }
            ix.maintain(&c)?;
            segments = ix.segment_count(&c)?;
            Some(ix)
        };
        let build_s = t1.elapsed().as_secs_f64();
        let hwm_build = proc_kib("VmHWM:");
        out.line(
        "build",
        &format!(
            "\"build_s\":{build_s:.3},\"train_s\":{train_s:.3},\"rebuild_s\":{rebuild_s:.3},\"segments\":{segments},\"nbucket\":{nbucket},\"codesize\":{codesize},\"hwm_load_build_kib\":{hwm_build},\"cgroup_peak_kib\":{},\"rss_after_build_kib\":{}",
            cgroup_peak_kib(),
            proc_kib("VmRSS:")
        ),
    );
        drop(ix);
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
        drop(c);
        let size = file_size(&db) + file_size(Path::new(&format!("{}-wal", db.display())));
        let raw = n as u64 * d as u64 * 4;
        out.line(
            "size",
            &format!("\"db_bytes\":{size},\"raw_vectors_bytes\":{raw}"),
        );
    }
    if phase == "build" {
        return Ok(());
    }

    // ---- the cache state of a search phase, before the process opens the file ----
    let io_prep = read_io();
    if cold {
        evict(&db)?;
    } else if phase == "search" {
        read_through(&db)?;
    }
    if phase == "search" {
        let io = read_io();
        out.line(
            "prep",
            &format!(
                "\"db_bytes\":{},\"prep_read_bytes\":{},\"prep_rchar\":{}",
                file_size(&db),
                io.1 - io_prep.1,
                io.0 - io_prep.0
            ),
        );
    }

    // ---- restart: a new connection, the model or index loaded by the first query ----
    reset_peak();
    let t2 = Instant::now();
    let c = open(&db, cache_kib)?;
    if is_vec1 {
        c.query_row(
            "SELECT vec1_config('nthread', ?1)",
            params![threads as i64],
            |_| Ok(()),
        )?;
    }
    let ix = if is_vec1 {
        None
    } else {
        Some(SqliteIndex::open(
            &c,
            INDEX,
            tv_config(&arm, threads as u32),
        )?)
    };
    let mut scratch = Scratch::new();
    let query_once = |qi: usize, setting: f64, scratch: &mut Scratch| -> Res<Vec<i64>> {
        let q = &qfloats[qi * d..(qi + 1) * d];
        if let Some(ix) = &ix {
            let ef = setting as usize;
            let hits = ix.search(&c, q, &SearchParams::new(k, ef).compact_ef(ef), scratch)?;
            Ok(hits.iter().map(|h| h.id).collect())
        } else {
            let blob = &qbytes[qi * d * 4..(qi + 1) * d * 4];
            let (sql, kk) = if arm == "vec1-opq" {
                (
                    format!("SELECT rowid FROM v(?1, ?2) ORDER BY {dist_fn}(?1, vector) LIMIT {k}"),
                    100,
                )
            } else {
                ("SELECT rowid FROM v(?1, ?2)".to_string(), k)
            };
            let mut st = c.prepare_cached(&sql)?;
            let arg = format!("{{K:{kk}, nprobe:{setting}}}");
            let rows = st.query_map(params![blob, arg], |r| r.get::<_, i64>(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        }
    };
    let first = query_once(0, if is_vec1 { 8.0 } else { 40.0 }, &mut scratch)?;
    let restart_s = t2.elapsed().as_secs_f64();
    out.line(
        "restart",
        &format!(
            "\"restart_to_first_query_s\":{restart_s:.4},\"rss_resting_kib\":{},\"first_hits\":{}",
            proc_kib("VmRSS:"),
            first.len()
        ),
    );

    // ---- sweep ----
    let settings: Vec<f64> = match a.get("settings") {
        Some(s) => s
            .split(',')
            .map(|x| {
                let v: f64 = x.parse().unwrap_or_else(|_| die("--settings: numbers"));
                // vec1 reads a nprobe below 1 as a fraction of the buckets; tiervec's beam needs at least 1
                let lo = if is_vec1 { f64::MIN_POSITIVE } else { 1.0 };
                if !v.is_finite() || v < lo {
                    die(if is_vec1 {
                        "--settings: finite numbers above 0 for vec1"
                    } else {
                        "--settings: finite numbers of at least 1 for tiervec"
                    });
                }
                // keep the value inside a 32-bit int: vec1 casts nprobe to int (the vendored vec1.c stays unpatched)
                v.min(1_000_000.0)
            })
            .collect(),
        None if is_vec1 => vec![2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0],
        None => vec![10.0, 20.0, 40.0, 60.0, 100.0, 150.0, 250.0, 400.0],
    };
    let pname = if is_vec1 { "nprobe" } else { "ef" };
    // cold: before every query, untimed, the operating system drops the file's pages and SQLite drops its own page cache, so every page
    // that the query touches is read from the disk (tiervec keeps its graph and codes in the process after the open: for it that is the full vectors)
    let before_query = |c: &Connection| -> Res<()> {
        if cold {
            evict(&db)?;
            c.execute_batch("PRAGMA shrink_memory")?;
        }
        Ok(())
    };
    let io_sweep0 = read_io();
    for s in settings {
        for qi in 0..nq.min(100) {
            before_query(&c)?;
            query_once(qi, s, &mut scratch)?;
        }
        let io_a = read_io();
        let mut lat: Vec<u64> = Vec::with_capacity(nq);
        let mut found = 0usize;
        for qi in 0..nq {
            before_query(&c)?;
            let t = Instant::now();
            let ids = query_once(qi, s, &mut scratch)?;
            lat.push(t.elapsed().as_nanos() as u64);
            found += ids
                .iter()
                .take(k)
                .filter(|i| truth_ids[qi].contains(i))
                .count();
        }
        let total: u64 = lat.iter().sum();
        let io_b = read_io();
        if cold && io_b.1 == io_a.1 {
            die(
                "a cold setting read 0 bytes from the disk in its timed queries: the eviction did not work here (tmpfs, or a file system that keeps its cache); this result is not valid",
            );
        }
        lat.sort_unstable();
        out.line(
            "query",
            &format!(
                "\"param\":\"{pname}\",\"value\":{s},\"recall_at_10\":{:.5},\"p50_us\":{:.1},\"p99_us\":{:.1},\"mean_us\":{:.1},\"qps_one_thread\":{:.1},\"io_read_bytes\":{},\"io_rchar\":{},\"rss_kib\":{}",
                found as f64 / (nq * k) as f64,
                percentile(&lat, 0.5),
                percentile(&lat, 0.99),
                total as f64 / nq as f64 / 1000.0,
                nq as f64 / (total as f64 / 1e9),
                io_b.1 - io_a.1,
                io_b.0 - io_a.0,
                proc_kib("VmRSS:")
            ),
        );
    }
    let io_end = read_io();
    out.line(
        "peak",
        &format!(
            "\"hwm_query_kib\":{},\"cgroup_peak_kib\":{},\"io_sweep_read_bytes\":{},\"rss_end_kib\":{}",
            proc_kib("VmHWM:"),
            cgroup_peak_kib(),
            io_end.1 - io_sweep0.1,
            proc_kib("VmRSS:")
        ),
    );
    if cold && io_end.1 == io_sweep0.1 {
        die(
            "the cold sweep read 0 bytes from the disk: the eviction did not work here (tmpfs, or a file system that keeps its cache); this result is not valid",
        );
    }
    Ok(())
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let a = Args(argv.clone());
    let r = match argv.first().map(String::as_str) {
        Some("truth") => truth(&a),
        Some("run") => run(&a),
        Some("evict") => evict(Path::new(&a.req("path"))),
        Some("write-runbook") => churn::write_runbook_cmd(&a),
        Some("churn") => churn::run(&a),
        _ => die("usage: vec1-head-to-head truth|run|write-runbook|churn --key value ..."),
    };
    if let Err(e) = r {
        die(&e.to_string());
    }
}
