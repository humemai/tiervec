//! The timed churn replay of humemai/tiervec#632 for tiervec's SQLite adapter (#640): the same rules as `research/632-churn/churn_sqlite.py`
//! (the load is applied at once and not measured; operation i of the window is scheduled at start + i / rate, a late operation does not
//! move the schedule, latency runs from the scheduled start; recall at 10 of a sample of the runbook's searches (those of the load included: they are held-out queries of the same clusters) is scored against exact search
//! over the live rows after the window, untimed), the same SQLite settings (WAL, `synchronous=NORMAL`, 256 MiB page cache, no mmap), and the
//! same result lines (`ARM`, `LOAD`, `RUNG` with the keys of `AgentMemoryTimed`, `SUMMARY`), so `summarize.py` reads both.
//!
//! Arm: `SqliteIndex::create_over` on a plain table `base(id INTEGER PRIMARY KEY, v BLOB)` (store-once, `graph.sq8`), written with plain SQL,
//! one autocommit statement per write (a batch is applied statement by statement, as in the Python arms), then `maintain` after each write
//! operation (it seals at `tailLimit` and merges when due, the call a host makes after a commit; its time is in the write latency).

use crate::runbook::{self, DELETE, Params, RbOp, Res, Runbook, W};
use crate::{Args, die, dot, proc_kib};
use rusqlite::{Connection, params};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tiervec::{Config, Metric, Scratch, SearchParams, SqliteIndex};

const K: usize = 10;

pub fn write_runbook_cmd(a: &Args) -> Res<()> {
    let rows: i32 = a.num("rows", None);
    let mix = a.req("mix");
    let spw = match mix.as_str() {
        "read" => 4.0,
        "write" => 0.125,
        _ => die("--mix is read or write"),
    };
    let pool = a.get("pool");
    let p = Params {
        seed: a.num("seed", Some(1)),
        dim: a.num("dim", None),
        rows,
        turnover: a.num("turnover", Some(3.0)),
        clusters: if pool.is_some() {
            8
        } else {
            (rows / 20).clamp(4, 16)
        },
        searches_per_write: spw,
        checkpoints: 10,
        queries: 50,
        max_batch: 50,
        latent: a.num("latent", Some(0)),
    };
    let out = a.req("out");
    let want: i32 = a.num("min-window-ops", Some(0));
    let (sha, meta, after_load) =
        runbook::write_runbook(&p, pool.as_deref().map(Path::new), Path::new(&out), want)?;
    println!(
        "RUNBOOK sha256={sha} params={} operationsAfterLoad={after_load}",
        p.describe()
    );

    if pool.is_some() {
        println!("POOL {meta}");
    }
    Ok(())
}

fn cpu_seconds() -> f64 {
    #[repr(C)]
    struct Timespec {
        sec: i64,
        nsec: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(clk: i32, ts: *mut Timespec) -> i32;
    }
    let mut ts = Timespec { sec: 0, nsec: 0 };
    // SAFETY: ts is a valid timespec; 2 is CLOCK_PROCESS_CPUTIME_ID
    unsafe { clock_gettime(2, &mut ts) };
    ts.sec as f64 + ts.nsec as f64 * 1e-9
}

/// the thread of `--maintain thread` and the first error it met
struct Worker {
    stop: Arc<AtomicBool>,
    failure: Arc<Mutex<Option<String>>>,
    handle: JoinHandle<()>,
}

struct TvArm {
    c: Connection,
    ix: Option<Arc<SqliteIndex>>,
    /// `--maintain thread`: the seals and merges run on this thread, on its own connection, and the op thread never calls `maintain`
    worker: Option<Worker>,
    db: PathBuf,
    cache_kib: i64,
    cfg: Config,
    ef: usize,
    compact_ef: usize,
    scratch: Scratch,
    tx: bool,
    n: usize,
}
impl TvArm {
    fn open(db: &Path, cache_kib: i64, cfg: Config, ef: usize, compact_ef: usize) -> Res<TvArm> {
        let c = Connection::open(db)?;
        c.execute_batch(&format!(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-{cache_kib}; PRAGMA mmap_size=0;
             CREATE TABLE base (id INTEGER PRIMARY KEY, v BLOB NOT NULL)"
        ))?;
        Ok(TvArm {
            c,
            ix: None,
            worker: None,
            db: db.to_path_buf(),
            cache_kib,
            cfg,
            ef,
            compact_ef,
            scratch: Scratch::new(),
            tx: false,
            n: 0,
        })
    }
    fn begin_load(&mut self) -> Res<()> {
        self.c.execute_batch("BEGIN")?;
        self.tx = true;
        Ok(())
    }
    fn after(&mut self) -> Res<()> {
        if self.tx {
            self.n += 1;
            if self.n.is_multiple_of(5000) {
                self.c.execute_batch("COMMIT; BEGIN")?;
            }
        }
        Ok(())
    }
    /// the load is in the table: commit, make the index over it, seal the tail and merge, as the head-to-head harness builds it
    fn end_load(&mut self, dim: usize) -> Res<String> {
        self.c.execute_batch("COMMIT")?;
        self.tx = false;
        let ix = SqliteIndex::create_over(
            &self.c,
            "ix",
            "base",
            "v",
            dim,
            Metric::Cosine,
            self.cfg.clone(),
        )?;
        while ix.tail_rows(&self.c)? > 0 {
            if !ix.seal(&self.c)? {
                break;
            }
        }
        ix.maintain(&self.c)?;
        let segments = ix.segment_count(&self.c)?;
        self.ix = Some(Arc::new(ix));
        Ok(format!("[built over N={}: segments={segments}]", self.n))
    }
    fn put(&mut self, id: i64, v: &[f32], exists: bool) -> Res<()> {
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        if exists {
            self.c
                .prepare_cached("UPDATE base SET v = ?1 WHERE id = ?2")?
                .execute(params![bytes, id])?;
        } else {
            self.c
                .prepare_cached("INSERT INTO base(id, v) VALUES (?1, ?2)")?
                .execute(params![id, bytes])?;
        }
        self.after()
    }
    fn delete(&mut self, id: i64) -> Res<()> {
        self.c
            .prepare_cached("DELETE FROM base WHERE id = ?1")?
            .execute(params![id])?;
        self.after()
    }
    fn maintain(&mut self) -> Res<()> {
        if let Some(w) = &self.worker {
            if let Some(e) = w.failure.lock().unwrap().clone() {
                return Err(format!("maintenance thread: {e}").into());
            }
            return Ok(());
        }
        if let Some(ix) = &self.ix {
            ix.maintain(&self.c)?;
        }
        Ok(())
    }
    /// `--maintain thread`: seals and merges move to their own thread and connection (the adapter builds from a read snapshot and holds
    /// the write lock only for each publish), so a build of seconds delays no search and no write
    fn start_maintenance(&mut self) -> Res<()> {
        let ix = self.ix.clone().ok_or("no index to maintain")?;
        let conn = Connection::open(&self.db)?;
        conn.execute_batch(&format!(
            "PRAGMA synchronous=NORMAL; PRAGMA cache_size=-{}; PRAGMA mmap_size=0; PRAGMA busy_timeout=60000",
            self.cache_kib
        ))?;
        let stop = Arc::new(AtomicBool::new(false));
        let failure = Arc::new(Mutex::new(None));
        let (s, f) = (stop.clone(), failure.clone());
        let handle = std::thread::spawn(move || {
            while !s.load(AtomicOrdering::Acquire) {
                if let Err(e) = ix.maintain(&conn) {
                    *f.lock().unwrap() = Some(e.to_string().replace(' ', "_"));
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        self.worker = Some(Worker {
            stop,
            failure,
            handle,
        });
        Ok(())
    }
    /// ends the maintenance thread (after the window, before the untimed scoring)
    fn stop_maintenance(&mut self) {
        if let Some(w) = self.worker.take() {
            w.stop.store(true, AtomicOrdering::Release);
            let _ = w.handle.join();
        }
    }
    fn search(&mut self, q: &[f32]) -> Res<Vec<i64>> {
        let ix = self.ix.as_ref().ok_or("search before the load ended")?;
        let hits = ix.search(
            &self.c,
            q,
            &SearchParams::new(K, self.ef).compact_ef(self.compact_ef),
            &mut self.scratch,
        )?;
        Ok(hits.iter().map(|h| h.id).collect())
    }
}

#[derive(PartialEq)]
struct Key(f32, i64);
impl Eq for Key {}
impl PartialOrd for Key {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Key {
    fn cmp(&self, o: &Self) -> Ordering {
        // a max-heap on "worst first": the lowest score is the top
        o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
    }
}

/// the exact top 10 ids of each query over the live rows (dot product of unit vectors = cosine)
fn exact_top(
    rb: &Runbook,
    live: &HashMap<i64, u64>,
    queries: &[Vec<f32>],
    threads: usize,
) -> Res<Vec<Vec<i64>>> {
    let items: Vec<(i64, u64)> = live.iter().map(|(a, b)| (*a, *b)).collect();
    let per = items.len().div_ceil(threads.max(1)).max(1);
    let parts: Vec<Result<Vec<BinaryHeap<Key>>, String>> = std::thread::scope(|s| {
        let hs: Vec<_> = items
            .chunks(per)
            .map(|part| {
                s.spawn(move || -> Result<Vec<BinaryHeap<Key>>, String> {
                    let mut heaps: Vec<BinaryHeap<Key>> =
                        queries.iter().map(|_| BinaryHeap::new()).collect();
                    let mut v = vec![0f32; rb.dim];
                    for (id, off) in part {
                        rb.vec(*off, &mut v).map_err(|e| e.to_string())?;
                        for (qi, q) in queries.iter().enumerate() {
                            let key = Key(dot(q, &v), *id);
                            let h = &mut heaps[qi];
                            if h.len() < K {
                                h.push(key);
                            } else if key < *h.peek().unwrap() {
                                h.pop();
                                h.push(key);
                            }
                        }
                    }
                    Ok(heaps)
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut out = vec![Vec::new(); queries.len()];
    let mut all: Vec<Vec<Key>> = (0..queries.len()).map(|_| Vec::new()).collect();
    for p in parts {
        for (qi, h) in p.map_err(|e| e.to_string())?.into_iter().enumerate() {
            all[qi].extend(h);
        }
    }
    for (qi, mut keys) in all.into_iter().enumerate() {
        keys.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        out[qi] = keys.iter().take(K).map(|k| k.1).collect();
    }
    Ok(out)
}

fn pct(sorted: &[u64], p: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    sorted[((p * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len()) - 1]
}

fn live_until(rb: &Runbook, upto: usize) -> HashMap<i64, u64> {
    let mut live = HashMap::new();
    let mut apply = |w: &W| match (w.kind, w.off) {
        (DELETE, _) => {
            live.remove(&w.id);
        }
        (_, Some(o)) => {
            live.insert(w.id, o);
        }
        _ => {}
    };
    rb.load.iter().for_each(&mut apply);
    for op in &rb.window[..upto] {
        if let RbOp::Write(ws) = op {
            ws.iter().for_each(&mut apply);
        }
    }
    live
}

/// An error after the arguments are accepted (a failed build, load or search of the engine, or a bad runbook) is written as a failed result, so it stays visible:
/// `result.txt` has a `SUMMARY status=FAILED` line and no `RUNG` line, and the exit status is 1.
pub fn run(a: &Args) -> Res<()> {
    if let Err(e) = run_inner(a) {
        let msg = e.to_string().replace([' ', '\n'], "_");
        let text = format!(
            "AGENT-MEMORY-TIMED format=1 (vec1-head-to-head churn)\nSUMMARY status=FAILED failures=1 error={msg}\n"
        );
        let out = PathBuf::from(a.req("out"));
        let _ = fs::create_dir_all(&out);
        let _ = fs::write(out.join("result.txt"), &text);
        print!("{text}");
        std::process::exit(1);
    }
    Ok(())
}

fn run_inner(a: &Args) -> Res<()> {
    let arm_name = a.req("arm");
    if arm_name != "tv-sqlite" && arm_name != "tv-sqlite-aa" {
        die("--arm is tv-sqlite or tv-sqlite-aa (the other arms are churn_sqlite.py)");
    }
    let rate: f64 = a.num("rate", None);
    if !rate.is_finite() || rate <= 0.0 {
        die("--rate is a positive number of operations per second");
    }
    let window_ops: usize = a.num("window-ops", Some(0));
    let warmup: f64 = a.num("warmup", Some(0.2));
    let backlog_ms: i64 = a.num("backlog-ms", Some(1000));
    let abort_s: f64 = a.num("abort-s", Some(30.0));
    let score_queries: usize = a.num("score-queries", Some(0));
    let threads: u32 = a.num("threads", Some(6));
    let cache_kib: i64 = a.num("cache-kib", Some(262_144));
    // inline: `maintain` after each write operation, in its latency (the shipped call of a single-threaded host); thread: on its own thread and connection
    let maintain = a.get("maintain").unwrap_or_else(|| "inline".into());
    if maintain != "inline" && maintain != "thread" {
        die("--maintain is inline or thread");
    }
    let host_label = a.get("host-label").unwrap_or_else(|| "unlabelled".into());
    let rb_path = PathBuf::from(a.req("runbook"));
    let sha = a
        .get("runbook-sha256")
        .unwrap_or_else(|| "not given".into());
    let work = PathBuf::from(a.req("work"));
    let out_dir = PathBuf::from(a.req("out"));
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.build_threads = threads;
    let ef: usize = a.num("ef", Some(cfg.graph.ef_search as usize));
    let compact_ef: usize = a.num("compact-ef", Some(cfg.compact_ef_search as usize));
    let mut lines = vec!["AGENT-MEMORY-TIMED format=1 (vec1-head-to-head churn)".to_string()];
    let rb = Runbook::open(&rb_path, window_ops)?;
    if window_ops > 0 && rb.window.len() < window_ops {
        die(&format!(
            "the runbook has {} operations after the load and the window asks for {window_ops}: a shorter window than the study says",
            rb.window.len()
        ));
    }
    fs::create_dir_all(&work)?;
    let db = work.join(format!("{arm_name}.db"));
    for ext in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{ext}", db.display()));
    }
    let n_ops = rb.n_ops();
    // the writes of the load count too, as in churn_sqlite.py
    let writes = rb.load.len()
        + rb.window
            .iter()
            .filter(|o| matches!(o, RbOp::Write(_)))
            .count();
    let end_live = live_until(&rb, rb.window.len());
    lines.push(format!(
        "RUN started={} host={host_label} cpus={}",
        utc_now(),
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(0),
    ));
    lines.push(format!("RUNBOOK sha256={sha} dim={}", rb.dim));
    lines.push(format!(
        "PLAN operations={n_ops} writeOperations={writes} liveRowsAtEnd={} variant={arm_name} loadOps={}",
        end_live.len(),
        rb.load_ops
    ));
    let warm = rb.load_ops + ((n_ops - rb.load_ops) as f64 * warmup) as usize;
    if warm >= n_ops {
        die("no operation is left to measure after the load and the warm-up");
    }
    let dim = rb.dim;
    // the ids of the runbook are dense: a bit per id says whether the table holds the row (not charged to the engine: made before the base)
    let mut present = vec![false; rb.max_id as usize + 2];
    let mut vbuf = vec![0f32; dim];
    let rss_base = proc_kib("VmRSS:") * 1024;
    let _ = fs::write("/proc/self/clear_refs", "5");
    let mut arm = TvArm::open(&db, cache_kib, cfg.clone(), ef, compact_ef)?;
    let (mut wlat, mut slat): (Vec<u64>, Vec<u64>) = (Vec::new(), Vec::new());
    let (mut refused, mut writes_rows) = (0usize, 0usize);
    let mut failure = String::new();
    let (mut cpu0, mut first_late, mut last_late, mut measured) = (0f64, 0i64, 0i64, 0usize);
    let (mut win_start, mut win_end): (Option<Instant>, Option<Instant>) = (None, None);
    let mut aborted: Option<usize> = None;
    let t_load = Instant::now();
    arm.begin_load()?;
    // the load: the writes before the first checkpoint, unpaced
    for w in &rb.load {
        if w.kind == DELETE {
            arm.delete(w.id)?;
            present[w.id as usize] = false;
        } else {
            rb.vec(w.off.unwrap(), &mut vbuf)?;
            arm.put(w.id, &vbuf, present[w.id as usize])?;
            present[w.id as usize] = true;
        }
    }
    let built = arm.end_load(dim)?;
    let loaded_rows = present.iter().filter(|p| **p).count();
    let load_s = t_load.elapsed().as_secs_f64();
    if maintain == "thread" {
        arm.start_maintenance()?;
    }
    let start = Instant::now() + Duration::from_millis(20);
    let mut last_idx = 0usize;
    let mut applied = 0usize;
    for (wi, op) in rb.window.iter().enumerate() {
        let sched = start + Duration::from_nanos(((wi as f64 * 1e9) / rate) as u64);
        loop {
            let now = Instant::now();
            if now >= sched {
                break;
            }
            let left = sched - now;
            if left > Duration::from_micros(300) {
                std::thread::sleep(left - Duration::from_micros(200));
            }
        }
        let idx = rb.load_ops + wi;
        if idx == warm {
            cpu0 = cpu_seconds();
            win_start = Some(sched);
        }
        let mut failed = false;
        let res: Res<()> = (|| {
            match op {
                RbOp::Search(off) => {
                    rb.vec(*off, &mut vbuf)?;
                    arm.search(&vbuf)?;
                }
                RbOp::Write(ws) => {
                    for w in ws {
                        if w.kind == DELETE {
                            arm.delete(w.id)?;
                            present[w.id as usize] = false;
                        } else {
                            rb.vec(w.off.unwrap(), &mut vbuf)?;
                            arm.put(w.id, &vbuf, present[w.id as usize])?;
                            present[w.id as usize] = true;
                        }
                    }
                    arm.maintain()?;
                }
            }
            Ok(())
        })();
        if let Err(e) = res {
            failed = true;
            refused += 1;
            failure = format!("operation {idx}: {e}").replace(' ', "_");
        }
        let done = Instant::now();
        last_idx = wi;
        if !failed {
            applied = wi + 1;
        }
        if idx >= warm {
            let lat = done.saturating_duration_since(sched).as_nanos() as u64;
            match op {
                RbOp::Search(_) => slat.push(lat),
                RbOp::Write(ws) => {
                    wlat.push(lat);
                    if !failed {
                        writes_rows += ws.iter().filter(|w| w.kind != DELETE).count();
                    }
                }
            }
            if measured == 0 {
                first_late = lat as i64;
            }
            last_late = lat as i64;
            measured += 1;
            win_end = Some(done);
        }
        if failed {
            break;
        }
        if done.saturating_duration_since(sched).as_secs_f64() > abort_s {
            aborted = Some(wi);
            break;
        }
    }
    let _ = last_idx;
    arm.stop_maintenance();
    let cpu1 = cpu_seconds();
    let seconds = match (win_start, win_end) {
        (Some(s), Some(e)) => e.saturating_duration_since(s).as_secs_f64().max(1e-9),
        _ => 1e-9,
    };
    let (rss, hwm) = (proc_kib("VmRSS:") * 1024, proc_kib("VmHWM:") * 1024);
    let rss_file = proc_kib("RssFile:") * 1024;
    wlat.sort_unstable();
    slat.sort_unstable();
    // the rows the arm holds are those of the operations applied so far
    let live = if aborted.is_some() || failed_any(&failure) {
        live_until(&rb, applied)
    } else {
        end_live
    };
    let (mut recall, mut scored) = (0.0f64, 0usize);
    if score_queries > 0 && failure.is_empty() {
        let step = (rb.searches.len() / score_queries).max(1);
        let picked: Vec<Vec<f32>> = rb
            .searches
            .iter()
            .step_by(step)
            .take(score_queries)
            .map(|o| rb.vec_vec(*o))
            .collect::<Res<_>>()?;
        let truth = exact_top(&rb, &live, &picked, threads as usize)?;
        let mut hits = 0usize;
        for (q, t) in picked.iter().zip(&truth) {
            let got = arm.search(q)?;
            hits += got.iter().filter(|g| t.contains(g)).count();
        }
        scored = picked.len();
        recall = if scored > 0 {
            hits as f64 / (K * scored) as f64
        } else {
            0.0
        };
    }
    let backlog = last_late - first_late;
    let sustained = refused == 0 && aborted.is_none() && backlog <= backlog_ms * 1_000_000;
    lines.push(format!(
        "ARM tiervec SqliteIndex (rust, this checkout) create_over (store-once) on SQLite {} (rusqlite bundled); plain table base(id INTEGER PRIMARY KEY, v BLOB), cosine, graph.sq8; \
         search ef={ef} compactEf={compact_ef} k={K}; config {}; build_threads={threads}; one autocommit statement per write, {}; \
         WAL + synchronous NORMAL + {} KiB page cache (the other SQLite arms: 262144). {built}",
        rusqlite::version(),
        cfg.to_map().iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(","),
        if maintain == "thread" {
            "maintain on its own thread and connection (seals and merges are not in an operation's latency)"
        } else {
            "maintain after each write operation (inside the write latency)"
        },
        cache_kib
    ));
    lines.push(format!("LOAD seconds={load_s:.1} rows={}", loaded_rows));
    lines.push(format!(
        "RUNG rate={rate:.1} sustained={sustained} operations={measured} achievedOps={:.1} backlogMs={:.1} refused={refused} writeRowsPerSecond={:.1} \
         writeLatencyUs(p50={} p99={} max={} n={}) searchLatencyUs(p50={} p99={} max={} n={}) cpuSecondsPer1000Ops={:.4} rowsBuiltPerRowWritten=0.000 liveRows={} \
         heapBytesPerRow=0.0 bytesHeldPerRow=0.0 vmRssBytes={rss} vmHwmBytes={hwm} rssFileBytes={rss_file} rssDeltaBytes={} hwmDeltaBytes={} recallAt10={recall:.4} scoredQueries={scored}{}{}",
        measured as f64 / seconds,
        backlog as f64 / 1e6,
        writes_rows as f64 / seconds,
        pct(&wlat, 0.5) / 1000,
        pct(&wlat, 0.99) / 1000,
        pct(&wlat, 1.0) / 1000,
        wlat.len(),
        pct(&slat, 0.5) / 1000,
        pct(&slat, 0.99) / 1000,
        pct(&slat, 1.0) / 1000,
        slat.len(),
        if measured > 0 { (cpu1 - cpu0) / measured as f64 * 1000.0 } else { 0.0 },
        live.len(),
        rss as i64 - rss_base as i64,
        hwm as i64 - rss_base as i64,
        aborted.map(|w| format!(" abortedAtOp={w}")).unwrap_or_default(),
        if failure.is_empty() { String::new() } else { format!(" failure={failure}") },
    ));
    lines.push(format!(
        "SUMMARY status={} failures={refused}",
        if refused == 0 { "OK" } else { "FAILED" }
    ));
    fs::create_dir_all(&out_dir)?;
    fs::write(out_dir.join("result.txt"), lines.join("\n") + "\n")?;
    println!("{}", lines.join("\n"));
    std::process::exit(if refused == 0 { 0 } else { 1 });
}

fn failed_any(f: &str) -> bool {
    !f.is_empty()
}

fn utc_now() -> String {
    let s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let (days, rem) = (s.div_euclid(86400), s.rem_euclid(86400));
    // civil from days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}
