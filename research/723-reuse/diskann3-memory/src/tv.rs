//! The arms `tv-segments`, `tv-onegraph-t5000`, and both with `-recheck`: tiervec's own SQLite adapter (`SqliteIndex`) over the same
//! `base(id, v)` table, behind the same harness as the arm `dkm`. Host-column mode (the vectors are only in `base`), 8-bit codes in the
//! segments, centred, `mergeMode` INSERT, `graph.M` 16 (32 links in layer 0), `buildThreads` 3. Without `-recheck` the codes are all that a
//! sealed row is scored on (`graph.sq8Only`): the settings `tv-c-segments` and `tv-c-onegraph-t5000` of the bake-off
//! (research/752-core-bakeoff). With `-recheck`, `graph.sq8Only` is off: a search rescores from `base` those of its candidates that can be
//! among the `k` nearest, as the arm `dkm` does, and the segments still hold no copy of the vectors. Writes are plain SQL on `base`; the
//! triggers of the adapter note them. Maintenance runs on two threads, each with its own connection, as the module comment of
//! `rust/src/sqlite.rs` says a host does: one seals and settles, one merges.
//! The connections have the database settings of the arm `dkm`: the writer as its writer, the maintenance ones as its index's own
//! connection (WAL, synchronous NORMAL, `WAL_PAGES`, SQLite's default page cache).
use crate::Res;
use crate::arms::{self, Arm, bytes_of, open_db, tx};
use crate::data::{Bin, K};
use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tiervec::{BuildPrecision, Config, MergeMode, Metric, Scratch, SearchParams, SqliteIndex};

pub const KINDS: [&str; 4] = [
    "tv-segments",
    "tv-onegraph-t5000",
    "tv-segments-recheck",
    "tv-onegraph-t5000-recheck",
];
/// the threads of a build, as in the bake-off: named, so that it does not depend on the quota
const BUILD_THREADS: u32 = 3;

pub fn config(kind: &str) -> Config {
    let mut c = Config::defaults();
    c.graph.sq8 = true;
    c.graph.sq8_only = !kind.ends_with("-recheck");
    c.graph.sq8_centered = Some(true);
    c.merge_mode = MergeMode::Insert;
    c.build_threads = BUILD_THREADS;
    if kind.starts_with("tv-onegraph-t5000") {
        c.max_segments = 1;
        c.tail_limit = 5000;
    }
    c
}

/// The kernel of the walk and of a build on the codes, and whether it is a vector kernel.
pub fn kernel() -> (String, bool) {
    let n = tiervec::build_kernel_name(BuildPrecision::Sq8Sym, tiervec::SumOrder::jvm_default());
    let ok = !n.contains("scalar") && !n.contains("portable");
    (format!("tiervec {n}"), ok || !has_avx2_fma())
}
fn has_avx2_fma() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

fn maintenance_conn(db: &Path) -> Res<Connection> {
    let c = Connection::open(db)?;
    c.busy_timeout(Duration::from_secs(60))?;
    c.execute_batch(&format!(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA wal_autocheckpoint={};",
        diskann3_memory_proto::WAL_PAGES
    ))?;
    Ok(c)
}

fn cache_used(c: &Connection) -> u64 {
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

#[derive(Default)]
struct Counts {
    seals: AtomicU64,
    merges: AtomicU64,
    settles: AtomicU64,
    /// publishes that the adapter refused because the plan was stale
    refused: AtomicU64,
    errors: AtomicU64,
    last_error: Mutex<String>,
    seal_us_max: AtomicU64,
    merge_us_max: AtomicU64,
    /// the page cache of the two maintenance connections, summed (bytes)
    cache: AtomicU64,
}

fn seal_step(ix: &SqliteIndex, c: &Connection, tail_limit: usize, n: &Counts) -> Res<()> {
    if ix.tail_rows(c)? >= tail_limit {
        let t = Instant::now();
        if let Some(mut plan) = ix.prepare_seal(c)? {
            ix.stage_seal(c, &mut plan)?;
            if ix.publish(c, &plan)? {
                n.seals.fetch_add(1, Relaxed);
            } else {
                n.refused.fetch_add(1, Relaxed);
            }
            ix.checkpoint_wal(c)?;
            n.seal_us_max
                .fetch_max(t.elapsed().as_micros() as u64, Relaxed);
        }
    }
    if ix.settle_due(c)? && ix.settle(c)? {
        n.settles.fetch_add(1, Relaxed);
    }
    Ok(())
}

fn merge_step(ix: &SqliteIndex, c: &Connection, n: &Counts) -> Res<()> {
    // the loop of `SqliteIndex::maintain`
    for _ in 0..=ix.segment_count(c)? {
        let t = Instant::now();
        let Some(mut plan) = ix.prepare_merge(c, false)? else {
            break;
        };
        ix.stage_merge(c, &mut plan)?;
        let done = ix.publish_merge(c, &plan)?;
        ix.checkpoint_wal(c)?;
        n.merge_us_max
            .fetch_max(t.elapsed().as_micros() as u64, Relaxed);
        if !done {
            n.refused.fetch_add(1, Relaxed);
            break;
        }
        n.merges.fetch_add(1, Relaxed);
    }
    Ok(())
}

pub struct TvArm {
    kind: &'static str,
    c: Connection,
    db: PathBuf,
    ix: Option<Arc<SqliteIndex>>,
    ef: usize,
    sc: Scratch,
    stop: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
    n: Arc<Counts>,
    /// searches of the stream, and the host rows that they read for their recheck
    searches: u64,
    rows_read: u64,
}

impl TvArm {
    pub fn new(kind: &'static str, db: &Path) -> Res<TvArm> {
        Ok(TvArm {
            kind,
            c: open_db(db)?,
            db: db.to_path_buf(),
            ix: None,
            ef: 80,
            sc: Scratch::new(),
            stop: Arc::default(),
            workers: Vec::new(),
            n: Arc::default(),
            searches: 0,
            rows_read: 0,
        })
    }
    fn ix(&self) -> Res<&Arc<SqliteIndex>> {
        self.ix
            .as_ref()
            .ok_or_else(|| "the index is not open".into())
    }
    fn write(&self, sql: &str, p: impl rusqlite::Params) -> Res<()> {
        tx(&self.c, || {
            self.c.prepare_cached(sql)?.execute(p)?;
            Ok(())
        })
    }
}

impl Drop for TvArm {
    fn drop(&mut self) {
        let t = Instant::now();
        self.stop.store(true, Relaxed);
        for h in self.workers.drain(..) {
            let _ = h.join();
        }
        eprintln!(
            "close: the maintenance threads stopped in {:.0} ms",
            t.elapsed().as_secs_f64() * 1e3
        );
    }
}

impl Arm for TvArm {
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
        let c = maintenance_conn(&self.db)?;
        let metric = if arms::is_l2() {
            Metric::L2
        } else {
            Metric::Cosine
        };
        let ix = SqliteIndex::create_over(&c, "ix", "base", "v", bin.d, metric, config(self.kind))?;
        while ix.tail_rows(&c)? > 0 {
            let Some(mut plan) = ix.prepare_seal(&c)? else {
                break;
            };
            ix.stage_seal(&c, &mut plan)?;
            if !ix.publish(&c, &plan)? {
                return Err("the seal of the load was refused".into());
            }
        }
        ix.maintain(&c)?;
        ix.checkpoint_wal(&c)?;
        self.ix = Some(Arc::new(ix));
        Ok(())
    }
    fn reopen(&mut self) -> Res<()> {
        self.ix = Some(Arc::new(SqliteIndex::open(
            &self.c,
            "ix",
            config(self.kind),
        )?));
        Ok(())
    }
    fn start_background(&mut self) -> Res<()> {
        (self.searches, self.rows_read) = (0, 0);
        let tail_limit = config(self.kind).tail_limit as usize;
        for merger in [false, true] {
            let ix = self.ix()?.clone();
            let c = maintenance_conn(&self.db)?;
            let (stop, n) = (self.stop.clone(), self.n.clone());
            self.workers.push(std::thread::spawn(move || {
                // each thread adds the change of its own part of the sum
                let mut mine = 0u64;
                while !stop.load(Relaxed) {
                    let now = cache_used(&c);
                    n.cache.fetch_add(now.wrapping_sub(mine), Relaxed);
                    mine = now;
                    let r = if merger {
                        merge_step(&ix, &c, &n)
                    } else {
                        seal_step(&ix, &c, tail_limit, &n)
                    };
                    let pause = match r {
                        Ok(()) => 20,
                        Err(e) => {
                            let role = if merger { "merge" } else { "seal" };
                            eprintln!("maintenance ({role}): {e}");
                            n.errors.fetch_add(1, Relaxed);
                            *n.last_error.lock().unwrap() = format!("{role}: {e}");
                            100
                        }
                    };
                    std::thread::sleep(Duration::from_millis(pause));
                }
                n.cache.fetch_sub(mine, Relaxed);
            }));
        }
        Ok(())
    }
    fn settings(&self) -> Vec<f64> {
        arms::EFFORTS.to_vec()
    }
    fn set(&mut self, s: f64) {
        self.ef = s as usize;
    }
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>> {
        let ix = self.ix.as_ref().ok_or("the index is not open")?;
        let p = SearchParams::new(K, self.ef).compact_ef(self.ef);
        let h = ix.search(&self.c, q, &p, &mut self.sc)?;
        self.searches += 1;
        self.rows_read += self.sc.fp32_reads();
        Ok(h.iter().map(|h| h.id as u32).collect())
    }
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()> {
        self.write(
            "INSERT INTO base(id, v) VALUES (?1, ?2)",
            params![id, bytes_of(v)],
        )
    }
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()> {
        self.write(
            "UPDATE base SET v = ?2 WHERE id = ?1",
            params![id, bytes_of(v)],
        )
    }
    fn delete(&mut self, id: u32) -> Res<()> {
        self.write("DELETE FROM base WHERE id = ?1", params![id])
    }
    fn conn(&self) -> &Connection {
        &self.c
    }
    fn work(&self) -> u64 {
        self.sc.distance_work()
    }
    fn shape(&self) -> String {
        // one read transaction: the segments [id, rows, hidden rows], the marks and the tail of one snapshot
        let read = || -> Res<String> {
            let t = self.c.unchecked_transaction()?;
            let segs: Vec<(i64, i64)> = t
                .prepare("SELECT id, n FROM ix_tv_seg ORDER BY id")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            let mut hide = t.prepare("SELECT count(*) FROM ix_tv_del WHERE seg = ?1")?;
            let mut out = Vec::new();
            for (id, n) in segs {
                let hidden: i64 = hide.query_row([id], |r| r.get(0))?;
                out.push(format!("[{id},{n},{hidden}]"));
            }
            let marks: i64 = hide.query_row([0], |r| r.get(0))?;
            let tail = self.ix()?.tail_rows(&t)?;
            Ok(format!(
                "{{\"segments\":[{}],\"marks_all\":{marks},\"tail\":{tail}}}",
                out.join(",")
            ))
        };
        read().unwrap_or_else(|_| "null".into())
    }
    fn bg_json(&self) -> String {
        let n = &self.n;
        let cfg = config(self.kind);
        let stopped = self.workers.iter().filter(|h| h.is_finished()).count();
        let clean = n
            .last_error
            .lock()
            .unwrap()
            .replace(|c: char| c == '"' || c == '\\' || c.is_control(), "'");
        // codes only: a sealed row is never read from the host, and the counter counts decoded codes
        let rows_per_search = if cfg.graph.sq8_only {
            "null".to_string()
        } else {
            format!("{:.2}", self.rows_read as f64 / self.searches.max(1) as f64)
        };
        format!(
            "{{\"rows_per_search\":{rows_per_search},\"setting\":\"{}\",\"sq8_only\":{},\"build_threads\":{},\"tail_limit\":{},\"max_segments\":{},\"seals\":{},\"merges\":{},\"settles\":{},\"refused\":{},\"seal_ms_max\":{:.0},\"merge_ms_max\":{:.0},\"errors\":{},\"dead_threads\":{stopped},\"last_error\":\"{clean}\",\"shape\":{}}}",
            self.kind,
            cfg.graph.sq8_only,
            cfg.build_threads,
            cfg.tail_limit,
            cfg.max_segments,
            n.seals.load(Relaxed),
            n.merges.load(Relaxed),
            n.settles.load(Relaxed),
            n.refused.load(Relaxed),
            n.seal_us_max.load(Relaxed) as f64 / 1e3,
            n.merge_us_max.load(Relaxed) as f64 / 1e3,
            // a thread that panicked is an error too
            n.errors.load(Relaxed) + stopped as u64,
            self.shape()
        )
    }
    fn mem_json(&self) -> String {
        format!(
            "\"cache_used_main_bytes\":{},\"cache_used_background_bytes\":{},\"tiervec_heap_bytes\":{}",
            cache_used(&self.c),
            self.n.cache.load(Relaxed),
            tiervec::heap_total()
        )
    }
}

/// `opentime` for these arms. `SqliteIndex::open` reads the manifest only; the segments and the tail are read by the first search, so the
/// open time is the two together. The fields have the names of the arm `dkm`: `replayed_rows` is the rows of the tail (not in a segment), and
/// `snapshot_bytes` the segment images and the chunks of codes, which lie inside the database file (`db_bytes`).
pub fn opentime(kind: &str, db: &Path) -> Res<()> {
    let c = open_db(db)?;
    let first: Vec<u8> = c.query_row("SELECT v FROM base LIMIT 1", [], |r| r.get(0))?;
    let q: Vec<f32> = first
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let t = Instant::now();
    let ix = SqliteIndex::open(&c, "ix", config(kind))?;
    let open_call_ms = t.elapsed().as_secs_f64() * 1e3;
    let hits = ix.search(&c, &q, &ix.default_params(K), &mut Scratch::new())?;
    let open_ms = t.elapsed().as_secs_f64() * 1e3;
    let (rss, hwm) = (
        bakeoff_stream::proc::status("VmRSS:"),
        bakeoff_stream::proc::status("VmHWM:"),
    );
    if hits.len() != K {
        return Err(format!("the first search after the open found {} rows", hits.len()).into());
    }
    let images: i64 = c.query_row(
        "SELECT (SELECT coalesce(sum(length(bytes)), 0) FROM ix_tv_img WHERE seg IN (SELECT id FROM ix_tv_seg)) \
         + (SELECT coalesce(sum(length(bytes)), 0) FROM ix_tv_chunk)",
        [],
        |r| r.get(0),
    )?;
    println!(
        "{{\"opened_from\":\"database\",\"open_ms\":{open_ms:.0},\"open_call_ms\":{open_call_ms:.1},\"replayed_rows\":{},\"snapshot_bytes\":{images},\"db_bytes\":{},\"rss_kib\":{rss},\"vmhwm_kib\":{hwm}}}",
        ix.tail_rows(&c)?,
        std::fs::metadata(db)?.len()
    );
    Ok(())
}
