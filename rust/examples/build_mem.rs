//! Peak memory of the in-memory tier's builds with codes, beside an fp16 copy (tiervec#642) or alone (`graph.sq8Only`): a bulk load (`rebuild_from`) and one big merge, with
//! recall@10 against an exact scan and the distances of each build. One JSON line per event. It times nothing that may be quoted.
//!
//! Arguments: `pool.bin queries.bin codes(sq8|rabitq4|sq8only|sq8only-centered) mode(rebuild|insert) rows seed`. The pool and query files are `u32 n, u32 d`, then
//! `n * d` little-endian f32. Linux only: it reads `/proc/self/status`.

#![allow(clippy::chunks_exact_to_as_chunks)]

use std::collections::BTreeMap;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use tiervec::{Config, IdVector, MergeMode, Metric, Scratch, SearchParams, TieredIndex, distances};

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

    fn rows(&self, row: usize, rows: usize) -> Vec<f32> {
        assert!(row + rows <= self.n, "the pool is too small");
        let mut b = vec![0u8; rows * self.dim * 4];
        self.file
            .read_exact_at(&mut b, 8 + (row * self.dim * 4) as u64)
            .unwrap();
        b.chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect()
    }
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

/// the exact 10 nearest ids of each query by cosine over `live` (id to pool row)
fn exact(pool: &Pool, queries: &[Vec<f32>], live: &BTreeMap<i64, usize>) -> Vec<Vec<i64>> {
    let mut rows: Vec<(usize, i64)> = live.iter().map(|(&id, &row)| (row, id)).collect();
    rows.sort_unstable();
    let parts: Vec<Vec<Vec<(f32, i64)>>> = std::thread::scope(|s| {
        let handles: Vec<_> = rows
            .chunks(rows.len().div_ceil(3))
            .map(|chunk| {
                s.spawn(move || {
                    let mut best = vec![Vec::<(f32, i64)>::new(); queries.len()];
                    let mut i = 0;
                    while i < chunk.len() {
                        let first = chunk[i].0;
                        let mut j = i + 1;
                        while j < chunk.len() && chunk[j].0 < first + 512 {
                            j += 1;
                        }
                        let block = pool.rows(first, chunk[j - 1].0 - first + 1);
                        for &(row, id) in &chunk[i..j] {
                            let at = (row - first) * pool.dim;
                            let mut v = block[at..at + pool.dim].to_vec();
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

/// recall@10 at the default effort and at beams 100 and 400
fn recall(t: &TieredIndex, queries: &[Vec<f32>], truth: &[Vec<i64>]) -> [f64; 3] {
    let params = [
        t.default_params(10),
        SearchParams::new(10, 100).compact_ef(100),
        SearchParams::new(10, 400).compact_ef(400),
    ];
    let mut scratch = Scratch::new();
    params.map(|p| {
        let mut found = 0;
        for (q, want) in queries.iter().zip(truth) {
            let hits = t.search(q, &p, &mut scratch).unwrap();
            found += hits.iter().filter(|h| want.contains(&h.id)).count();
        }
        found as f64 / (10 * queries.len()) as f64
    })
}

fn anon_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("RssAnon:"))
        .and_then(|v| v.split_whitespace().next().map(|n| n.parse().unwrap()))
        .unwrap()
}

fn cpu_s() -> f64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid pointer to a timespec
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) };
    t.tv_sec as f64 + t.tv_nsec as f64 / 1e9
}

/// runs a build and returns its figures as the body of a JSON object
fn measured(build: impl FnOnce()) -> String {
    // SAFETY: no preconditions
    unsafe { libc::malloc_trim(0) };
    let before = anon_kib();
    let stop = Arc::new(AtomicBool::new(false));
    let peak = Arc::new(AtomicU64::new(before));
    let (s, p) = (stop.clone(), peak.clone());
    let sampler = std::thread::spawn(move || {
        while !s.load(Ordering::Relaxed) {
            p.fetch_max(anon_kib(), Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    });
    let (dist, cpu, wall) = (distances::total(), cpu_s(), std::time::Instant::now());
    build();
    let (dist, cpu, wall) = (
        distances::total() - dist,
        cpu_s() - cpu,
        wall.elapsed().as_secs_f64(),
    );
    stop.store(true, Ordering::Relaxed);
    sampler.join().unwrap();
    format!(
        "\"anon_before_kib\":{before},\"anon_peak_kib\":{},\"anon_after_kib\":{},\"distances\":{dist},\"cpu_s\":{cpu:.1},\"wall_s\":{wall:.1}",
        peak.load(Ordering::Relaxed),
        anon_kib()
    )
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [pool_path, query_path, codes, mode, rows, seed] = &a[..] else {
        panic!("pool queries sq8|rabitq4|sq8only|sq8only-centered rebuild|insert rows seed");
    };
    let n: usize = rows.parse().unwrap();
    let pool = Pool::open(pool_path);
    let query_pool = Pool::open(query_path);
    let queries: Vec<Vec<f32>> = (0..1000)
        .map(|i| {
            let mut q = query_pool.rows(i, 1);
            unit(&mut q);
            q
        })
        .collect();
    let mut cfg = Config::defaults();
    cfg.graph.fp16 = true;
    match codes.as_str() {
        "sq8" => cfg.graph.sq8 = true,
        "rabitq4" => cfg.graph.rabitq_bits = 4,
        // codes only (`graph.sq8Only`): no copy of the rows beside the 8-bit codes
        "sq8only" | "sq8only-centered" => {
            cfg.graph.sq8 = true;
            cfg.graph.sq8_only = true;
            cfg.graph.sq8_centered = Some(codes == "sq8only-centered");
            cfg.graph.fp16 = false;
        }
        other => panic!("codes {other}"),
    }
    cfg.graph.seed = seed.parse().unwrap();
    cfg.build_threads = 3;
    cfg.merge_mode = match mode.as_str() {
        "rebuild" => MergeMode::Rebuild,
        "insert" => MergeMode::Insert,
        other => panic!("mode {other}"),
    };
    // one tail holds the whole stream, and the merge is the one that the program asks for
    cfg.tail_limit = 1_000_000;
    cfg.tail_age_ms = 0;
    cfg.merge_trigger_ratio = 0.0;
    cfg.max_segments = 8;
    cfg.merge_rate_per_sec = 0;
    let t = TieredIndex::create(pool.dim, Metric::Cosine, cfg).unwrap();
    let tag = format!("\"codes\":\"{codes}\",\"mode\":\"{mode}\",\"rows\":{n},\"seed\":{seed}");

    let load = measured(|| {
        t.rebuild_from((0..n).map(|i| IdVector {
            id: i as i64,
            v: pool.rows(i, 1),
        }))
        .unwrap();
    });
    let mut live: BTreeMap<i64, usize> = (0..n).map(|i| (i as i64, i)).collect();
    let truth = exact(&pool, &queries, &live);
    let [auto, b100, b400] = recall(&t, &queries, &truth);
    println!(
        "{{\"event\":\"load\",{tag},{load},\"bytes_held\":{},\"recall_auto\":{auto:.4},\"recall_100\":{b100:.4},\"recall_400\":{b400:.4}}}",
        t.bytes_held()
    );

    // 20 % new rows, 5 % updates and 5 % deletes of the loaded ones, then one seal: a big segment with a tenth hidden and a small one
    let mut next = n;
    for i in 0..n / 5 {
        let id = (n + i) as i64;
        t.add(id, &pool.rows(next, 1)).unwrap();
        live.insert(id, next);
        next += 1;
    }
    for i in 0..n / 20 {
        let id = (i * 20 + 3) as i64;
        t.add(id, &pool.rows(next, 1)).unwrap();
        live.insert(id, next);
        next += 1;
    }
    for i in 0..n / 20 {
        let id = (i * 20 + 11) as i64;
        assert!(t.delete(id).unwrap());
        live.remove(&id);
    }
    assert!(t.seal_now().unwrap());
    assert_eq!(t.segment_count(), 2);
    let held_before = t.bytes_held();
    let merge = measured(|| {
        assert!(t.merge_now().unwrap());
    });
    assert_eq!((t.segment_count(), t.len()), (1, live.len()));
    let truth = exact(&pool, &queries, &live);
    let [auto, b100, b400] = recall(&t, &queries, &truth);
    println!(
        "{{\"event\":\"merge\",{tag},{merge},\"live\":{},\"bytes_held_before\":{held_before},\"bytes_held\":{},\"recall_auto\":{auto:.4},\"recall_100\":{b100:.4},\"recall_400\":{b400:.4}}}",
        live.len(),
        t.bytes_held()
    );
}
