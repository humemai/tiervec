//! Merges of the SQLite adapter with `MergeMode::Rebuild` against `MergeMode::Insert` under a stream of adds, updates, and deletes.
//! It reports counts and memory: recall@10 against an exact scan, unreached rows, distances and CPU seconds per merge, bytes written,
//! peak anonymous memory during a merge, and the segments. One JSON line per event.
//!
//! Arguments: `pool.bin queries.bin codes(sq8|rabitq4) mode(rebuild|insert) seed merges limit db-file out.jsonl`
//! Environment: `ROWS`, the rows at the start (100,000), and `SEED_SPAN`, the rows of the pool kept for each seed (three times `ROWS`); a
//! merge that takes the largest segment uses about 0.1 times `ROWS` new pool rows.
//! (`sq8`: an index over a host column, whose segments hold codes and links; `rabitq4`: an index over its own vectors). The pool and
//! query files are `u32 n, u32 d`, then `n * d` little-endian f32.

#![allow(clippy::chunks_exact_to_as_chunks)]

use std::fs::File;
use std::io::{BufWriter, Write};
use std::os::unix::fs::FileExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rusqlite::{Connection, params};
use tiervec::{Config, MergeMode, Metric, Scratch, SearchParams, SqliteIndex, distances};

const QUERIES: usize = 200;

/// a positive whole number from the environment
fn setting(name: &str, default: usize) -> usize {
    match std::env::var(name) {
        Ok(v) => match v.parse() {
            Ok(n) if n > 0 => n,
            _ => panic!("{name}={v} is not a positive whole number"),
        },
        Err(std::env::VarError::NotPresent) => default,
        Err(e) => panic!("{name}: {e}"),
    }
}

struct Pool {
    file: File,
    n: usize,
    dim: usize,
}

impl Pool {
    fn open(path: &str) -> Pool {
        let file = File::open(path).unwrap();
        let mut h = [0u8; 8];
        file.read_exact_at(&mut h, 0).unwrap();
        Pool {
            file,
            n: u32::from_le_bytes(h[..4].try_into().unwrap()) as usize,
            dim: u32::from_le_bytes(h[4..].try_into().unwrap()) as usize,
        }
    }

    fn bytes(&self, row: usize, rows: usize) -> Vec<u8> {
        assert!(row + rows <= self.n, "the pool is too small");
        let mut b = vec![0u8; rows * self.dim * 4];
        self.file
            .read_exact_at(&mut b, 8 + (row * self.dim * 4) as u64)
            .unwrap();
        b
    }

    fn row(&self, row: usize) -> Vec<f32> {
        floats(&self.bytes(row, 1))
    }
}

fn floats(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

fn unit(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 16];
    let (xs, ys) = (a.chunks_exact(16), b.chunks_exact(16));
    let rest = xs.remainder().iter().zip(ys.remainder());
    let rest: f32 = rest.map(|(x, y)| x * y).sum();
    for (x, y) in xs.zip(ys) {
        for i in 0..16 {
            acc[i] += x[i] * y[i];
        }
    }
    acc.iter().sum::<f32>() + rest
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// the live rows: ids, and the pool row of each
struct Live {
    ids: Vec<i64>,
    at: std::collections::HashMap<i64, (usize, usize)>,
}

impl Live {
    fn put(&mut self, id: i64, row: usize) {
        match self.at.get_mut(&id) {
            Some(e) => e.1 = row,
            None => {
                self.at.insert(id, (self.ids.len(), row));
                self.ids.push(id);
            }
        }
    }

    fn remove(&mut self, id: i64) {
        let (at, _) = self.at.remove(&id).unwrap();
        self.ids.swap_remove(at);
        if let Some(&moved) = self.ids.get(at) {
            self.at.get_mut(&moved).unwrap().0 = at;
        }
    }

    /// the exact 10 nearest ids of each query by cosine, by a scan of the pool rows of the live ids
    fn exact(&self, pool: &Pool, queries: &[Vec<f32>]) -> Vec<Vec<i64>> {
        let mut rows: Vec<(usize, i64)> = self.at.iter().map(|(&id, e)| (e.1, id)).collect();
        rows.sort_unstable();
        let threads = 3;
        let parts: Vec<Vec<Vec<(f32, i64)>>> = std::thread::scope(|s| {
            let handles: Vec<_> = rows
                .chunks(rows.len().div_ceil(threads))
                .map(|chunk| {
                    s.spawn(move || {
                        let mut best = vec![Vec::<(f32, i64)>::new(); queries.len()];
                        let mut i = 0;
                        while i < chunk.len() {
                            // one read per run of rows that lie close together
                            let first = chunk[i].0;
                            let mut j = i + 1;
                            while j < chunk.len() && chunk[j].0 < first + 512 {
                                j += 1;
                            }
                            let block = pool.bytes(first, chunk[j - 1].0 - first + 1);
                            for &(row, id) in &chunk[i..j] {
                                let at = (row - first) * pool.dim * 4;
                                let mut v = floats(&block[at..at + pool.dim * 4]);
                                unit(&mut v);
                                for (q, b) in queries.iter().zip(&mut best) {
                                    let d = -dot(q, &v);
                                    if b.len() < 10 || d < b[9].0 {
                                        let p = b.partition_point(|x| x.0 <= d);
                                        b.insert(p, (d, id));
                                        b.truncate(10);
                                    }
                                }
                            }
                            i = j;
                        }
                        best
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        (0..queries.len())
            .map(|q| {
                let mut all: Vec<(f32, i64)> =
                    parts.iter().flat_map(|p| p[q].iter().copied()).collect();
                all.sort_by(|a, b| a.0.total_cmp(&b.0));
                all.into_iter().take(10).map(|x| x.1).collect()
            })
            .collect()
    }
}

fn proc_field(path: &str, key: &str) -> u64 {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|v| v.split_whitespace().next().map(|n| n.parse().unwrap()))
        .unwrap()
}

fn rss_anon_kib() -> u64 {
    proc_field("/proc/self/status", "RssAnon:")
}

fn cpu_ns(clock: libc::clockid_t) -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid pointer to a timespec
    unsafe { libc::clock_gettime(clock, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

/// samples the anonymous memory of the process until stopped; returns the peak
struct Sampler {
    stop: Arc<AtomicBool>,
    peak: Arc<AtomicU64>,
    own_cpu: Arc<AtomicU64>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Sampler {
    fn start() -> Sampler {
        let stop = Arc::new(AtomicBool::new(false));
        let peak = Arc::new(AtomicU64::new(rss_anon_kib()));
        let own_cpu = Arc::new(AtomicU64::new(0));
        let (s, p, c) = (stop.clone(), peak.clone(), own_cpu.clone());
        let thread = std::thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                p.fetch_max(rss_anon_kib(), Ordering::Relaxed);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            c.store(cpu_ns(libc::CLOCK_THREAD_CPUTIME_ID), Ordering::Relaxed);
        });
        Sampler {
            stop,
            peak,
            own_cpu,
            thread: Some(thread),
        }
    }

    fn finish(mut self) -> (u64, u64) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap();
        (
            self.peak.load(Ordering::Relaxed),
            self.own_cpu.load(Ordering::Relaxed),
        )
    }
}

struct World {
    conn: Connection,
    ix: SqliteIndex,
    host: bool,
}

impl World {
    fn put(&self, id: i64, bytes: &[u8]) {
        if self.host {
            self.conn
                .prepare_cached(
                    "INSERT INTO h (id, v) VALUES (?1, ?2) ON CONFLICT (id) DO UPDATE SET v = ?2",
                )
                .unwrap()
                .execute(params![id, bytes])
                .unwrap();
        } else {
            self.ix.add(&self.conn, id, &floats(bytes)).unwrap();
        }
    }

    fn delete(&self, id: i64) {
        if self.host {
            self.conn
                .prepare_cached("DELETE FROM h WHERE id = ?1")
                .unwrap()
                .execute([id])
                .unwrap();
        } else {
            assert!(self.ix.delete(&self.conn, id).unwrap());
        }
    }

    fn seal(&self) {
        if let Some(mut plan) = self.ix.prepare_seal(&self.conn).unwrap() {
            self.ix.stage_seal(&self.conn, &mut plan).unwrap();
            assert!(self.ix.publish(&self.conn, &plan).unwrap());
            self.ix.checkpoint_wal(&self.conn).unwrap();
        }
    }

    fn segments_json(&self) -> (String, usize) {
        let stats = self.ix.segment_stats(&self.conn).unwrap();
        let unreached = stats.iter().map(|s| s.unreached).sum();
        let list: Vec<String> = stats
            .iter()
            .map(|s| {
                format!(
                    "{{\"id\":{},\"rows\":{},\"hidden\":{},\"unreached\":{},\"effort\":{},\"churn\":{}}}",
                    s.id, s.rows, s.hidden, s.unreached, s.effort, s.churn
                )
            })
            .collect();
        (format!("[{}]", list.join(",")), unreached)
    }

    /// recall@10 at the default effort of a search and at two named ones
    fn recall(&self, queries: &[Vec<f32>], truth: &[Vec<i64>], live: &Live) -> [f64; 3] {
        let params = [
            self.ix.default_params(10),
            SearchParams::new(10, 100),
            SearchParams::new(10, 400),
        ];
        let mut scratch = Scratch::new();
        params.map(|p| {
            let mut found = 0;
            for (q, t) in queries.iter().zip(truth) {
                let hits = self.ix.search(&self.conn, q, &p, &mut scratch).unwrap();
                assert!(
                    hits.iter().all(|h| live.at.contains_key(&h.id)),
                    "a deleted row was returned"
                );
                found += hits.iter().filter(|h| t.contains(&h.id)).count();
            }
            found as f64 / (10 * queries.len()) as f64
        })
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [
        pool_path,
        query_path,
        codes,
        mode,
        seed,
        merges,
        limit,
        db,
        out,
    ] = &a[..]
    else {
        panic!("pool queries sq8|rabitq4 rebuild|insert seed merges limit db out");
    };
    let seed: u64 = seed.parse().unwrap();
    let merges: usize = merges.parse().unwrap();
    let limit: f64 = limit.parse().unwrap();
    let pool = Pool::open(pool_path);
    let query_pool = Pool::open(query_path);
    let queries: Vec<Vec<f32>> = (0..QUERIES)
        .map(|i| {
            let mut q = query_pool.row(i);
            unit(&mut q);
            q
        })
        .collect();
    let dim = pool.dim;
    let initial = setting("ROWS", 100_000);
    let seed_span = setting("SEED_SPAN", 3 * initial);
    assert!(
        seed_span >= initial,
        "SEED_SPAN is smaller than ROWS: the seeds would share rows"
    );
    // changes between two calls of the merge policy, and the rows from which a merge took the largest segment
    let (step, large) = ((initial * 3 / 100).max(1), initial / 2);
    let base_row = (seed as usize - 1) * seed_span;

    let host = codes == "sq8";
    let mut cfg = Config::defaults();
    match codes.as_str() {
        "sq8" => cfg.graph.sq8 = true,
        "rabitq4" => cfg.graph.rabitq_bits = 4,
        other => panic!("codes {other}"),
    }
    cfg.graph.seed = seed as i64;
    cfg.build_threads = 3;
    cfg.merge_mode = match mode.as_str() {
        "rebuild" => MergeMode::Rebuild,
        "insert" => MergeMode::Insert,
        other => panic!("mode {other}"),
    };

    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{db}{suffix}"));
    }
    let conn = Connection::open(db).unwrap();
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    conn.pragma_update(None, "synchronous", "NORMAL").unwrap();
    let mut ix = if host {
        conn.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
            .unwrap();
        SqliteIndex::create_over(&conn, "x", "h", "v", dim, Metric::Cosine, cfg).unwrap()
    } else {
        SqliteIndex::create(&conn, "x", dim, Metric::Cosine, cfg).unwrap()
    };
    ix.set_insert_limit(limit);
    let w = World { conn, ix, host };
    let mut out = BufWriter::new(File::create(out).unwrap());

    let mut live = Live {
        ids: Vec::new(),
        at: Default::default(),
    };
    let (mut next_row, mut next_id) = (base_row, 0i64);
    w.conn.execute_batch("BEGIN").unwrap();
    for _ in 0..initial {
        w.put(next_id, &pool.bytes(next_row, 1));
        live.put(next_id, next_row);
        next_id += 1;
        next_row += 1;
    }
    w.conn.execute_batch("COMMIT").unwrap();
    w.seal();

    let mut rng = Rng(seed);
    let (mut big, mut merge_no, mut changes) = (0usize, 0usize, 0usize);
    let checkpoint = |w: &World,
                      live: &Live,
                      out: &mut BufWriter<File>,
                      big: usize,
                      changes: usize| {
        let truth = live.exact(&pool, &queries);
        let [auto, ef100, ef400] = w.recall(&queries, &truth, live);
        let (segments, unreached) = w.segments_json();
        writeln!(
            out,
            "{{\"event\":\"checkpoint\",\"big_merges\":{big},\"changes\":{changes},\"live\":{},\"recall_auto\":{auto:.4},\"recall_ef100\":{ef100:.4},\"recall_ef400\":{ef400:.4},\"unreached\":{unreached},\"segments\":{segments}}}",
            live.ids.len()
        )
        .unwrap();
        out.flush().unwrap();
    };
    checkpoint(&w, &live, &mut out, 0, 0);
    while big < merges {
        w.conn.execute_batch("BEGIN").unwrap();
        // 35 % adds, 30 % updates, 35 % deletes: the number of live rows stays near the initial one
        for _ in 0..step {
            let what = rng.next() % 100;
            if what < 35 {
                w.put(next_id, &pool.bytes(next_row, 1));
                live.put(next_id, next_row);
                next_id += 1;
                next_row += 1;
            } else {
                let id = live.ids[(rng.next() % live.ids.len() as u64) as usize];
                if what < 65 {
                    w.put(id, &pool.bytes(next_row, 1));
                    live.put(id, next_row);
                    next_row += 1;
                } else {
                    w.delete(id);
                    live.remove(id);
                }
            }
        }
        w.conn.execute_batch("COMMIT").unwrap();
        changes += step;
        assert!(
            next_row <= base_row + seed_span,
            "the pool span of the seed is used up"
        );
        w.seal();
        loop {
            // the segments are in the handle before the measurement starts, as after a search
            let mut scratch = Scratch::new();
            w.ix.search(&w.conn, &queries[0], &w.ix.default_params(10), &mut scratch)
                .unwrap();
            drop(scratch);
            w.ix.checkpoint_wal(&w.conn).unwrap();
            // SAFETY: no preconditions
            unsafe { libc::malloc_trim(0) };
            let anon_before = rss_anon_kib();
            let written = proc_field("/proc/self/io", "wchar:");
            let dist = distances::total();
            let sampler = Sampler::start();
            let cpu = cpu_ns(libc::CLOCK_PROCESS_CPUTIME_ID);
            let Some(mut plan) = w.ix.prepare_merge(&w.conn, false).unwrap() else {
                sampler.finish();
                break;
            };
            assert!(w.ix.stage_merge(&w.conn, &mut plan).unwrap());
            assert!(w.ix.publish_merge(&w.conn, &plan).unwrap());
            w.ix.checkpoint_wal(&w.conn).unwrap();
            let cpu = cpu_ns(libc::CLOCK_PROCESS_CPUTIME_ID) - cpu;
            let (peak, sampler_cpu) = sampler.finish();
            let written = proc_field("/proc/self/io", "wchar:") - written;
            let dist = distances::total() - dist;
            let images: i64 = w
                .conn
                .query_row(
                    // the image and the chunks of codes that it names
                    "SELECT (SELECT coalesce(sum(length(bytes)), 0) FROM x_tv_img WHERE seg = (SELECT max(id) FROM x_tv_seg)) + (SELECT coalesce(sum(length(c.bytes)), 0) FROM x_tv_ref r JOIN x_tv_chunk c ON c.id = r.chunk WHERE r.seg = (SELECT max(id) FROM x_tv_seg))",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            merge_no += 1;
            let rows = plan.rows();
            let is_big = rows >= large;
            let stats = plan.inserted().map_or("null".to_string(), |s| {
                format!(
                    "{{\"kept\":{},\"dropped\":{},\"added\":{},\"churn\":{}}}",
                    s.kept, s.dropped, s.added, s.churn
                )
            });
            let inputs = plan.inputs();
            drop(plan);
            writeln!(
                out,
                "{{\"event\":\"merge\",\"merge\":{merge_no},\"big\":{is_big},\"inputs\":{inputs},\"rows\":{rows},\"insert\":{stats},\"distances\":{dist},\"cpu_s\":{:.2},\"written_bytes\":{written},\"image_bytes\":{images},\"anon_before_kib\":{anon_before},\"anon_peak_kib\":{peak}}}",
                (cpu - sampler_cpu) as f64 / 1e9
            )
            .unwrap();
            out.flush().unwrap();
            if is_big {
                big += 1;
                checkpoint(&w, &live, &mut out, big, changes);
            }
        }
    }
    writeln!(
        out,
        "{{\"event\":\"done\",\"merges\":{merge_no},\"big_merges\":{big},\"changes\":{changes}}}"
    )
    .unwrap();
}
