//! Where the memory of a first load (and of a rebuild) of the SQLite adapter goes (issue #747): live heap bytes of this library with the
//! owners of the large allocations at the peak, `VmHWM`, SQLite's own high water, the WAL size, the longest time the write lock is held,
//! and recall, on vectors from an `.fbin` file (`u32 rows`, `u32 dim`, fp32). One process a step:
//!
//! ```text
//! cargo run --release --features sqlite-bundled --example loadmem747 -- --op prepare --base B.bin --queries Q.bin --rows 100000 --db X.db
//! ... --op load --db X.db [--threads 4]
//! ... --op rebuild --db X.db      (deletes 1 row in 20, then merges; `--insert 1` merges by insert, not by a new build)
//! ... `--cap N` on `load` and `rebuild` caps the rows of a segment
//! ... --op held --db X.db         (what a new handle holds after 100 searches)
//! ... --op shift --base B.bin --rows 5000 --shift 2.0 --db Y.db [--remean X]
//! ... --op stream --base B.bin --rows 100000 --db Y.db [--remean X]
//!     (rows that move away from the mean that the codes of the first ones were made with: what a build from all rows does with them, and
//!     recall; `--remean` is the share of `set_remean_share`, `TV_CODES=1` the codes-only setting)
//! ... --op intx --db X.db --cache MIB   (times a publish inside a host transaction, then rolls it back)
//! ... --op oneshot --base B.bin --rows 300000 --cache MIB --db Y.db
//!     (inserts and indexes in one process, as a host does; Y.db is removed before and after)
//! ```
//!
//! Output lines are `KEY value`. The connection has the settings of HumemDB. `--owners 1` also prints the large allocations at the peak
//! (build with `CARGO_PROFILE_RELEASE_DEBUG=1`); the backtraces are counted in the memory figures, so take those from a run without it.

use std::alloc::{GlobalAlloc, Layout, System};
use std::backtrace::Backtrace;
use std::cell::Cell;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rusqlite::{Connection, params};
use tiervec::{Config, Metric, Scratch, SearchParams, SqliteIndex};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static OWNERS: AtomicBool = AtomicBool::new(false);
static BIG: Mutex<Option<HashMap<usize, (usize, String)>>> = Mutex::new(None);
static AT_PEAK: Mutex<(usize, Vec<(usize, String)>)> = Mutex::new((0, Vec::new()));
thread_local!(static INSIDE: Cell<bool> = const { Cell::new(false) });
const BIG_BYTES: usize = 64 << 10;

struct Counting;

fn entered(f: impl FnOnce()) {
    let _ = INSIDE.try_with(|i| {
        if !i.replace(true) {
            f();
            i.set(false);
        }
    });
}

fn took(ptr: usize, size: usize) {
    let now = LIVE.fetch_add(size, Ordering::Relaxed) + size;
    let old = PEAK.fetch_max(now, Ordering::Relaxed);
    if !OWNERS.load(Ordering::Relaxed) {
        return;
    }
    entered(|| {
        let mut big = BIG.lock().unwrap();
        let big = big.get_or_insert_with(HashMap::new);
        if size >= BIG_BYTES {
            big.insert(ptr, (size, owner()));
        }
        let mut at = AT_PEAK.lock().unwrap();
        if now > old && now > at.0 + (4 << 20) {
            *at = (now, big.values().cloned().collect());
        }
    });
}

fn gave(ptr: usize, size: usize) {
    LIVE.fetch_sub(size, Ordering::Relaxed);
    if size >= BIG_BYTES && OWNERS.load(Ordering::Relaxed) {
        entered(|| {
            if let Some(b) = BIG.lock().unwrap().as_mut() {
                b.remove(&ptr);
            }
        });
    }
}

/// the frames of the library in the backtrace of an allocation, innermost first
fn owner() -> String {
    let text = Backtrace::force_capture().to_string();
    let mut out: Vec<String> = Vec::new();
    let mut name = "";
    for line in text.lines() {
        let line = line.trim();
        if let Some(at) = line.strip_prefix("at ") {
            if let Some(p) = at.find("/src/")
                // a path below the current directory is printed as `./...`
                && (at.starts_with("./") || at.contains(env!("CARGO_MANIFEST_DIR")))
                && !at.contains("examples")
                && out.len() < 3
            {
                let short = name.rsplit("::").next().unwrap_or(name);
                out.push(format!("{short}@{}", &at[p + 5..at.rfind(':').unwrap()]));
            }
        } else if let Some((_, n)) = line.split_once(": ") {
            name = n;
        }
    }
    out.join(" < ")
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            took(p as usize, l.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(l) };
        if !p.is_null() {
            took(p as usize, l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        gave(p as usize, l.size());
        unsafe { System.dealloc(p, l) };
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, new) };
        if !q.is_null() {
            gave(p as usize, l.size());
            took(q as usize, new);
        }
        q
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn status(key: &str) -> usize {
    fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|r| r.trim().trim_start_matches(':').trim().strip_suffix("kB"))
        .and_then(|n| n.trim().parse::<usize>().ok())
        .map_or(0, |k| k * 1024)
}

fn mb(b: usize) -> String {
    format!("{:.1}", b as f64 / 1e6)
}

fn open(db: &str) -> Res<Connection> {
    let conn = Connection::open(db)?;
    conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
    conn.execute_batch(
        "PRAGMA synchronous=NORMAL; PRAGMA cache_size=-32768; PRAGMA mmap_size=0; PRAGMA wal_autocheckpoint=1000;
         PRAGMA journal_size_limit=67108864; PRAGMA busy_timeout=60000;",
    )?;
    Ok(conn)
}

/// `TV_CODES=1` gives the setting that HumemDB is to ship: codes only (centered under cosine), `tailLimit` 500, `efConstruction` 140
fn config(threads: u32) -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.build_threads = threads;
    if std::env::var("TV_CODES").is_ok_and(|v| v == "1") {
        cfg.graph.sq8_only = true;
        cfg.graph.ef_construction = 140;
        cfg.tail_limit = 500;
    }
    cfg
}

struct Fbin {
    r: BufReader<File>,
    dim: usize,
}

fn fbin(path: &str) -> Res<Fbin> {
    let mut r = BufReader::with_capacity(1 << 20, File::open(path)?);
    let mut head = [0u8; 8];
    r.read_exact(&mut head)?;
    let dim = u32::from_le_bytes(head[4..].try_into()?) as usize;
    Ok(Fbin { r, dim })
}

impl Fbin {
    fn row(&mut self, bytes: &mut Vec<u8>) -> Res<Vec<f32>> {
        bytes.resize(self.dim * 4, 0);
        self.r.read_exact(bytes)?;
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect())
    }
}

fn unit(v: &[f32]) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-30);
    v.iter().map(|x| x / n).collect()
}

fn queries(path: &str, n: usize) -> Res<Vec<Vec<f32>>> {
    let mut f = fbin(path)?;
    let mut bytes = Vec::new();
    (0..n).map(|_| f.row(&mut bytes)).collect()
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 16];
    for (x, y) in a.as_chunks::<16>().0.iter().zip(b.as_chunks::<16>().0) {
        for i in 0..16 {
            acc[i] += x[i] * y[i];
        }
    }
    let mut s: f32 = acc.iter().sum();
    for i in a.len() / 16 * 16..a.len() {
        s += a[i] * b[i];
    }
    s
}

const QUERIES: usize = 500;

fn prepare(o: &HashMap<String, String>) -> Res<()> {
    let db = &o["db"];
    for ext in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{db}{ext}"));
    }
    let rows: usize = o["rows"].parse()?;
    let qs: Vec<Vec<f32>> = queries(&o["queries"], QUERIES)?
        .iter()
        .map(|q| unit(q))
        .collect();
    let mut base = fbin(&o["base"])?;
    let dim = base.dim;
    {
        let conn = Connection::open(db)?;
        let mut reserve: std::os::raw::c_int = 8;
        // SQLITE_FCNTL_RESERVE_BYTES before the first page is written
        unsafe {
            rusqlite::ffi::sqlite3_file_control(
                conn.handle(),
                std::ptr::null(),
                38,
                (&raw mut reserve).cast(),
            );
        }
        conn.execute_batch(
            "PRAGMA page_size=4096; CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB NOT NULL);",
        )?;
    }
    let conn = open(db)?;
    let mut top: Vec<Vec<(f32, i64)>> = vec![Vec::new(); qs.len()];
    let mut bytes = Vec::new();
    let mut id = 0usize;
    while id < rows {
        let n = 10_000.min(rows - id);
        let mut block = Vec::with_capacity(n);
        conn.execute_batch("BEGIN")?;
        {
            let mut st = conn.prepare("INSERT INTO h (id, v) VALUES (?1, ?2)")?;
            for k in 0..n {
                let v = base.row(&mut bytes)?;
                st.execute(params![(id + k) as i64, &bytes[..]])?;
                block.push(unit(&v));
            }
        }
        conn.execute_batch("COMMIT")?;
        let per = qs.len().div_ceil(4);
        std::thread::scope(|s| {
            for (qs, top) in qs.chunks(per).zip(top.chunks_mut(per)) {
                let block = &block;
                s.spawn(move || {
                    for (q, t) in qs.iter().zip(top) {
                        for (k, r) in block.iter().enumerate() {
                            let score = dot(q, r);
                            if t.len() < 10 || score > t[9].0 {
                                let at = t.partition_point(|x| x.0 >= score);
                                t.insert(at, (score, (id + k) as i64));
                                t.truncate(10);
                            }
                        }
                    }
                });
            }
        });
        id += n;
    }
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    let mut out = File::create(format!("{db}.truth"))?;
    for t in &top {
        for x in t {
            write!(out, "{} ", x.1)?;
        }
        writeln!(out)?;
    }
    fs::write(format!("{db}.queries"), &o["queries"])?;
    SqliteIndex::create_over(&conn, "x", "h", "v", dim, Metric::Cosine, config(4))?;
    Ok(())
}

/// `deleted`: the rows that the rebuild step deleted leave the exact answers, and recall is over what is left of them
fn recall(ix: &SqliteIndex, conn: &Connection, db: &str, deleted: bool) -> Res<()> {
    let qs = queries(&fs::read_to_string(format!("{db}.queries"))?, QUERIES)?;
    let truth: Vec<Vec<i64>> = fs::read_to_string(format!("{db}.truth"))?
        .lines()
        .map(|l| l.split_whitespace().map(|x| x.parse().unwrap()).collect())
        .collect();
    let mut scratch = Scratch::new();
    for ef in [40usize, 80, 160] {
        let mut hit = 0;
        let t = Instant::now();
        for (q, want) in qs.iter().zip(&truth) {
            // as many hits as there are exact rows left, so that a deleted row leaves no spare place
            let k = want
                .iter()
                .filter(|&&id| !(deleted && id % 20 == 7))
                .count();
            let got = ix.search(conn, q, &SearchParams::new(k, ef), &mut scratch)?;
            hit += got
                .iter()
                .filter(|h| want.contains(&h.id) && !(deleted && h.id % 20 == 7))
                .count();
        }
        let want: usize = truth
            .iter()
            .map(|t| t.iter().filter(|&&id| !(deleted && id % 20 == 7)).count())
            .sum();
        println!("RECALL10_EF{ef} {:.4}", hit as f64 / want as f64);
        println!(
            "SEARCH_MS_EF{ef} {:.2}",
            t.elapsed().as_secs_f64() * 1e3 / qs.len() as f64
        );
    }
    Ok(())
}

fn measure(o: &HashMap<String, String>, rebuild: bool) -> Res<()> {
    let db = o["db"].clone();
    let threads = o.get("threads").map_or(Ok(4), |t| t.parse())?;
    let conn = open(&db)?;
    let mut cfg = config(threads);
    if !std::env::var("TV_CODES").is_ok_and(|v| v == "1") {
        cfg.tail_limit = 2000;
    }
    // for the rebuild design: a merge that keeps the graph, and segments of at most `--cap` rows
    if o.get("insert").is_some_and(|v| v == "1") {
        cfg.merge_mode = tiervec::MergeMode::Insert;
    }
    if let Some(c) = o.get("cap") {
        cfg.max_segment_rows = c.parse()?;
        cfg.max_segments = 64;
    }
    let ix = SqliteIndex::open(&conn, "x", cfg)?;
    if rebuild {
        conn.execute_batch("DELETE FROM h WHERE id % 20 = 7")?;
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    }
    let done = AtomicBool::new(false);
    let wal = AtomicUsize::new(0);
    let locked_ms = AtomicUsize::new(0);
    OWNERS.store(o.contains_key("owners"), Ordering::Relaxed);
    let base_live = LIVE.load(Ordering::Relaxed);
    fs::write("/proc/self/clear_refs", "5")?;
    let rss0 = status("VmRSS");
    unsafe { rusqlite::ffi::sqlite3_memory_highwater(1) };
    PEAK.store(base_live, Ordering::Relaxed);
    let t = Instant::now();
    let secs = std::thread::scope(|s| -> Res<f64> {
        s.spawn(|| {
            // how long a writer would wait: the longest run of refused `BEGIN IMMEDIATE`
            let probe = Connection::open(&db).unwrap();
            probe.busy_timeout(Duration::ZERO).unwrap();
            let mut since: Option<Instant> = None;
            let mut said = false;
            while !done.load(Ordering::Relaxed) {
                match probe.execute_batch("BEGIN IMMEDIATE; ROLLBACK") {
                    Ok(()) => {
                        if let (true, Some(f)) = (said, since) {
                            eprintln!("HELD ended after {} ms", f.elapsed().as_millis());
                        }
                        said = false;
                        since = None;
                    }
                    Err(_) => {
                        let from = *since.get_or_insert_with(Instant::now);
                        locked_ms
                            .fetch_max(from.elapsed().as_millis() as usize + 1, Ordering::Relaxed);
                        if !said && from.elapsed() > Duration::from_millis(100) {
                            eprintln!("HELD over 100 ms");
                            said = true;
                        }
                    }
                }
                wal.fetch_max(
                    fs::metadata(format!("{db}-wal")).map_or(0, |m| m.len() as usize),
                    Ordering::Relaxed,
                );
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        let out = if rebuild {
            // what `maintain` does for a merge, forced
            (|| {
                let Some(mut plan) = ix.prepare_merge(&conn, true)? else {
                    println!("MERGED false");
                    return Ok(());
                };
                eprintln!("PHASE stage");
                ix.stage_merge(&conn, &mut plan)?;
                eprintln!("PHASE publish");
                println!("SHARED_CODES {}", plan.shared_codes()); // NEW-API
                println!("SHARE {:.4}", plan.mean_share()); // NEW-API
                println!("MERGED {}", ix.publish_merge(&conn, &plan)?);
                eprintln!("PHASE done");
                Ok::<(), tiervec::SqliteError>(())
            })()
        } else {
            ix.maintain(&conn)
                .map(|m| println!("SEALED {} MERGED {}", m.sealed, m.merged))
        };
        done.store(true, Ordering::Relaxed);
        out?;
        Ok(t.elapsed().as_secs_f64())
    })?;
    OWNERS.store(false, Ordering::Relaxed);
    println!("SECONDS {secs:.2}");
    println!("PEAK_RSS_MB {}", mb(status("VmHWM").saturating_sub(rss0)));
    println!(
        "PEAK_HEAP_MB {}",
        mb(PEAK.load(Ordering::Relaxed) - base_live)
    );
    println!(
        "SQLITE_PEAK_MB {}",
        mb(unsafe { rusqlite::ffi::sqlite3_memory_highwater(0) } as usize)
    );
    println!(
        "LEFT_HEAP_MB {}",
        mb(LIVE.load(Ordering::Relaxed) - base_live)
    );
    println!("LEFT_RSS_MB {}", mb(status("VmRSS").saturating_sub(rss0)));
    println!("WAL_PEAK_MB {}", mb(wal.load(Ordering::Relaxed)));
    println!("LOCK_LONGEST_MS {}", locked_ms.load(Ordering::Relaxed));
    println!("SEGMENTS {}", ix.segment_count(&conn)?);
    let at = AT_PEAK.lock().unwrap();
    let mut by: HashMap<&str, usize> = HashMap::new();
    for (size, who) in &at.1 {
        *by.entry(who).or_default() += size;
    }
    let mut by: Vec<_> = by.into_iter().collect();
    by.sort_by_key(|x| std::cmp::Reverse(x.1));
    if at.0 > 0 {
        println!("OWNERS_AT_LIVE_MB {}", mb(at.0 - base_live));
    }
    for (who, size) in by.into_iter().take(14) {
        println!("OWNER {:>8} {who}", mb(size));
    }
    drop(at);
    // what the finished index holds: a new handle after one search
    drop(ix);
    let before = LIVE.load(Ordering::Relaxed);
    let mut cfg = config(threads);
    if let Some(c) = o.get("cap") {
        cfg.max_segment_rows = c.parse()?;
        cfg.max_segments = 64;
    }
    let ix = SqliteIndex::open(&conn, "x", cfg)?;
    let mut scratch = Scratch::new();
    let q = queries(&fs::read_to_string(format!("{db}.queries"))?, 1)?;
    ix.search(&conn, &q[0], &SearchParams::new(10, 40), &mut scratch)?;
    println!("HELD_HEAP_MB {}", mb(LIVE.load(Ordering::Relaxed) - before));
    recall(&ix, &conn, &db, rebuild)?;
    if o.contains_key("cap") {
        println!("CAPPED_SEGMENTS {}", ix.segment_count(&conn)?);
    }
    // the database is left in one file, so that it can be copied for the next step
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    Ok(())
}

/// what the finished index holds, in a process that only opens it and searches once
fn held(o: &HashMap<String, String>) -> Res<()> {
    let db = &o["db"];
    let q = queries(&fs::read_to_string(format!("{db}.queries"))?, 100)?;
    let conn = open(db)?;
    let base_live = LIVE.load(Ordering::Relaxed);
    let rss0 = status("VmRSS");
    let ix = SqliteIndex::open(&conn, "x", config(4))?;
    let mut scratch = Scratch::new();
    for q in &q {
        ix.search(&conn, q, &SearchParams::new(10, 40), &mut scratch)?;
    }
    println!(
        "HELD_HEAP_MB {}",
        mb(LIVE.load(Ordering::Relaxed) - base_live)
    );
    println!("HELD_RSS_MB {}", mb(status("VmRSS").saturating_sub(rss0)));
    Ok(())
}

/// The time of a publish inside the host's own transaction, which holds the write lock: nothing is checked ahead there
fn intx(o: &HashMap<String, String>) -> Res<()> {
    let conn = open(&o["db"])?;
    let cache: usize = o["cache"].parse()?;
    conn.execute_batch(&format!("PRAGMA cache_size=-{}", cache * 1024))?;
    let ix = SqliteIndex::open(&conn, "x", config(4))?;
    let mut plan = ix.prepare_seal(&conn)?.ok_or("nothing to seal")?;
    ix.stage_seal(&conn, &mut plan)?;
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let t = Instant::now();
    let ok = ix.publish(&conn, &plan)?;
    println!("PUBLISHED {ok}");
    println!("PUBLISH_MS {:.0}", t.elapsed().as_secs_f64() * 1e3);
    // left as it was, so that the step can be timed again on the same file
    conn.execute_batch("ROLLBACK")?;
    Ok(())
}

/// The load as a host that inserts and indexes in one process sees it: `VmHWM` counts the inserts, which fill SQLite's page cache up to
/// `--cache` MiB, and then `maintain`.
fn oneshot(o: &HashMap<String, String>) -> Res<()> {
    let db = &o["db"];
    for ext in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{db}{ext}"));
    }
    let rows: usize = o["rows"].parse()?;
    let cache: usize = o["cache"].parse()?;
    let mut base = fbin(&o["base"])?;
    let conn = open(db)?;
    conn.execute_batch(&format!("PRAGMA cache_size=-{}", cache * 1024))?;
    conn.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB NOT NULL)")?;
    let ix = SqliteIndex::create_over(&conn, "x", "h", "v", base.dim, Metric::Cosine, config(4))?;
    let mut bytes = Vec::new();
    for from in (0..rows).step_by(5000) {
        conn.execute_batch("BEGIN")?;
        {
            let mut st = conn.prepare_cached("INSERT INTO h (id, v) VALUES (?1, ?2)")?;
            for id in from..rows.min(from + 5000) {
                base.row(&mut bytes)?;
                st.execute(params![id as i64, &bytes[..]])?;
            }
        }
        conn.execute_batch("COMMIT")?;
    }
    let used = || {
        let (mut now, mut hi) = (0, 0);
        unsafe {
            rusqlite::ffi::sqlite3_status(
                rusqlite::ffi::SQLITE_STATUS_MEMORY_USED,
                &mut now,
                &mut hi,
                0,
            )
        };
        now as usize
    };
    println!("AFTER_INSERT_RSS_MB {}", mb(status("VmRSS")));
    println!("AFTER_INSERT_SQLITE_MB {}", mb(used()));
    println!("AFTER_INSERT_VMHWM_MB {}", mb(status("VmHWM")));
    fs::write("/proc/self/clear_refs", "5")?;
    ix.maintain(&conn)?;
    println!("MAINTAIN_VMHWM_MB {}", mb(status("VmHWM")));
    println!("AFTER_MAINTAIN_SQLITE_MB {}", mb(used()));
    println!("AFTER_MAINTAIN_RSS_MB {}", mb(status("VmRSS")));
    drop(ix);
    drop(conn);
    for ext in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{db}{ext}"));
    }
    Ok(())
}

/// an index over a new host table, with the threshold of `--remean` when given
fn moving(o: &HashMap<String, String>, dim: usize) -> Res<(Connection, SqliteIndex)> {
    let db = &o["db"];
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{db}{suffix}"));
    }
    let conn = open(db)?;
    conn.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")?;
    #[allow(unused_mut)]
    let mut ix = SqliteIndex::create_over(&conn, "x", "h", "v", dim, Metric::Cosine, config(4))?;
    if let Some(_share) = o.get("remean") {
        ix.set_remean_share(_share.parse()?); // NEW-API
    }
    Ok((conn, ix))
}

/// the first `--rows` unit vectors of `--base`
fn units(o: &HashMap<String, String>) -> Res<Vec<Vec<f32>>> {
    let rows: usize = o["rows"].parse()?;
    let mut base = fbin(&o["base"])?;
    let mut bytes = Vec::new();
    (0..rows)
        .map(|_| Ok(unit(&base.row(&mut bytes)?)))
        .collect()
}

/// inserts the rows `from..to` and seals them
fn add_and_seal(
    conn: &Connection,
    ix: &SqliteIndex,
    all: &[Vec<f32>],
    from: usize,
    to: usize,
) -> Res<()> {
    conn.execute_batch("BEGIN")?;
    for (id, v) in all.iter().enumerate().take(to).skip(from) {
        let blob: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        conn.execute(
            "INSERT INTO h VALUES (?1, ?2)",
            rusqlite::params![id as i64, blob],
        )?;
    }
    conn.execute_batch("COMMIT")?;
    ix.seal(conn)?;
    Ok(())
}

/// one forced merge: whether it shared codes, and the share of the mean that decided it
fn merge_once(conn: &Connection, ix: &SqliteIndex) -> Res<(bool, f64)> {
    let plan = ix.prepare_merge(conn, true)?.ok_or("nothing to merge")?;
    #[allow(unused_mut, unused_assignments)]
    let mut says = (false, 0.0);
    says = (plan.shared_codes(), plan.mean_share()); // NEW-API
    ix.publish_merge(conn, &plan)?;
    Ok(says)
}

/// recall@10 of 500 rows from `from` on as queries, each without itself among the answers
fn moved_recall(conn: &Connection, ix: &SqliteIndex, all: &[Vec<f32>], from: usize) -> Res<()> {
    let mut scratch = Scratch::new();
    let asked: Vec<usize> = (0..500)
        .map(|k| from + k * (all.len() - from) / 500)
        .collect();
    for ef in [40, 80, 160] {
        let mut hit = 0;
        for &q in &asked {
            let mut exact: Vec<(f32, usize)> = all
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != q)
                .map(|(i, v)| (dot(v, &all[q]), i))
                .collect();
            exact.select_nth_unstable_by(9, |a, b| b.0.total_cmp(&a.0));
            let got = ix.search(conn, &all[q], &SearchParams::new(11, ef), &mut scratch)?;
            hit += got
                .iter()
                .filter(|h| h.id != q as i64)
                .take(10)
                .filter(|h| exact[..10].iter().any(|e| e.1 == h.id as usize))
                .count();
        }
        println!("RECALL10_EF{ef} {:.4}", hit as f64 / 5000.0);
    }
    Ok(())
}

/// Two thirds of the rows are sealed as they are, the last third shifted by `--shift` along the all-ones direction, then one forced merge.
fn shift(o: &HashMap<String, String>) -> Res<()> {
    let mut all = units(o)?;
    let old = all.len() * 2 / 3;
    let by: f32 = o["shift"].parse()?;
    for v in &mut all[old..] {
        let each = by / (v.len() as f32).sqrt();
        *v = unit(&v.iter().map(|x| x + each).collect::<Vec<_>>());
    }
    let (conn, ix) = moving(o, all[0].len())?;
    add_and_seal(&conn, &ix, &all, 0, old)?;
    add_and_seal(&conn, &ix, &all, old, all.len())?;
    let (shared, share) = merge_once(&conn, &ix)?;
    println!("SHARE {share:.4}");
    println!("SHARED_CODES {shared}");
    moved_recall(&conn, &ix, &all, old)
}

/// A stream that starts in one topic: the tenth of the rows nearest to a seed row (of 32 seeds, the one whose tenth lies farthest from the
/// mean of all rows) is sealed first, the rest follow in 10 batches with a forced merge after each.
fn stream(o: &HashMap<String, String>) -> Res<()> {
    let all = units(o)?;
    let (n, dim) = (all.len(), all[0].len());
    let tenth = n / 10;
    let mean_of = |rows: &mut dyn Iterator<Item = usize>| -> Vec<f32> {
        let mut sum = vec![0f32; dim];
        let mut k = 0;
        for r in rows {
            sum.iter_mut().zip(&all[r]).for_each(|(s, x)| *s += x);
            k += 1;
        }
        sum.iter().map(|s| s / k as f32).collect()
    };
    let whole = mean_of(&mut (0..n));
    let nearest = |seed: usize| -> Vec<usize> {
        let mut by: Vec<(f32, usize)> = (0..n).map(|i| (dot(&all[i], &all[seed]), i)).collect();
        by.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        by.into_iter().take(tenth).map(|x| x.1).collect()
    };
    let far = |rows: &[usize]| -> f32 {
        let m = mean_of(&mut rows.iter().copied());
        m.iter().zip(&whole).map(|(a, b)| (a - b) * (a - b)).sum()
    };
    let topic = (0..32)
        .map(|k| nearest(k * n / 32))
        .map(|rows| (far(&rows), rows))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .ok_or("no seed")?
        .1;
    let mut first = vec![false; n];
    topic.iter().for_each(|&i| first[i] = true);
    let order: Vec<Vec<f32>> = topic
        .iter()
        .copied()
        .chain((0..n).filter(|&i| !first[i]))
        .map(|i| all[i].clone())
        .collect();
    let (conn, ix) = moving(o, dim)?;
    add_and_seal(&conn, &ix, &order, 0, tenth)?;
    let (mut shared_merges, mut shared, mut share, mut most) = (0, false, 0.0, 0f64);
    for k in 0..10 {
        add_and_seal(
            &conn,
            &ix,
            &order,
            tenth + (n - tenth) * k / 10,
            tenth + (n - tenth) * (k + 1) / 10,
        )?;
        (shared, share) = merge_once(&conn, &ix)?;
        shared_merges += usize::from(shared);
        most = most.max(share);
    }
    println!("SHARE {share:.4}");
    println!("SHARE_MAX {most:.4}");
    println!("SHARED_CODES {shared}");
    println!("SHARED_MERGES {shared_merges}");
    moved_recall(&conn, &ix, &order, tenth)
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut o = HashMap::new();
    for pair in args.chunks(2) {
        o.insert(
            pair[0].trim_start_matches("--").to_string(),
            pair.get(1).cloned().unwrap_or_default(),
        );
    }
    match o.get("op").map(String::as_str) {
        Some("prepare") => prepare(&o),
        Some("load") => measure(&o, false),
        Some("rebuild") => measure(&o, true),
        Some("held") => held(&o),
        Some("oneshot") => oneshot(&o),
        Some("intx") => intx(&o),
        Some("shift") => shift(&o),
        Some("stream") => stream(&o),
        _ => Err("--op prepare|load|rebuild|held|oneshot|intx|shift|stream".into()),
    }
}
