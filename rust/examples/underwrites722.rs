//! Where one search spends its time while rows are added, changed and deleted (issue #722; a measurement, not part of the library).
//!
//! One large segment of `--n` rows is built once and checkpointed under `--dir`. For each `--small` size it is opened again, that many rows
//! are added and sealed into a small segment, and the tail is grown through the `--tails` sizes. Every state is searched with all sources
//! and with the sealed segments only, so the tail is the difference of the two. The index keeps 8-bit codes only (`graph.sq8Only`), centred,
//! cosine, one search thread, effort `--ef`. `work` counts the rows scored by the segments (walk on codes plus rescore), `tail` the rows of
//! the tail scan. Recall@10 is against an exact scan of the rows that are live.
//!
//! ```text
//! cargo run --release --example underwrites722 -- --data FILE.bin --dir DIR --n 100000
//! ```
//! `FILE.bin` is two little-endian u32 (rows, dim) and then the fp32 rows. The queries are the rows from `--query-from` (900,000) on, so the
//! file holds at least that many and `--queries` more; `--busy` also needs 520,000 rows. `--tails` is in rising order. `--busy` builds another index on `--busy` threads while the
//! searches run (what a merge does to the cores and caches); `--pace-us` sleeps between two searches, or with `--spin 1` busy-waits that long;
//! `--tail-quant` sets `tailQuant` (`AUTO` by default).

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tiervec::{Config, Freshness, IdVector, Metric, Scratch, SearchParams, TieredIndex};

fn arg(name: &str, default: &str) -> String {
    let mut args = std::env::args();
    while let Some(a) = args.next() {
        if a == name {
            return args.next().expect("a value");
        }
    }
    default.to_string()
}

fn list(name: &str, default: &str) -> Vec<usize> {
    arg(name, default)
        .split(',')
        .map(|x| x.parse().expect("a number"))
        .collect()
}

/// `count` rows from row `from` of the file, normalized
fn rows(file: &str, from: usize, count: usize) -> (usize, Vec<f32>) {
    let mut f = std::fs::File::open(file).expect("the data file");
    let mut head = [0u8; 8];
    f.read_exact(&mut head).unwrap();
    let dim = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
    f.seek(SeekFrom::Start(8 + (from * dim * 4) as u64))
        .unwrap();
    let mut bytes = vec![0u8; count * dim * 4];
    f.read_exact(&mut bytes).expect("enough rows in the file");
    let mut v: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| f32::from_le_bytes(b))
        .collect();
    for row in v.chunks_mut(dim) {
        let n = row.iter().map(|x| x * x).sum::<f32>().sqrt();
        if n > 0.0 {
            row.iter_mut().for_each(|x| *x /= n);
        }
    }
    (dim, v)
}

fn config(tail_quant: &str, threads: usize) -> Config {
    let mut map: BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, v) in [
        ("graph.sq8", "true"),
        ("graph.sq8Only", "true"),
        ("graph.sq8Centered", "true"),
        ("mergeMode", "INSERT"),
        // no automatic seal: the states are made here
        ("tailLimit", "1000000"),
        ("tailQuant", tail_quant),
    ] {
        map.insert(k.to_string(), v.to_string());
    }
    map.insert("buildThreads".to_string(), threads.to_string());
    Config::from_map(map).expect("a config")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        if e.file_name() != "LOCK" {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

struct Measured {
    p50: f64,
    p99: f64,
    work: u64,
    tail: usize,
    segments: usize,
    /// the median of the first 20 searches of the state, before anything warmed it
    first: f64,
    hits: Vec<Vec<i64>>,
}

fn measure(
    tier: &TieredIndex,
    queries: &[f32],
    dim: usize,
    ef: usize,
    freshness: Freshness,
    passes: usize,
    pace: Duration,
) -> Measured {
    let spin = arg("--spin", "0") == "1";
    let params = SearchParams::new(10, ef)
        .compact_ef(ef)
        .freshness(freshness);
    let mut s = Scratch::new();
    let count = queries.len() / dim;
    let mut times = Vec::with_capacity(passes * count);
    let (mut work, mut tail, mut segments, mut hits) = (0, 0, 0, Vec::new());
    // one pass that only the `first` column times
    let mut first = Vec::with_capacity(count);
    for q in queries.chunks_exact(dim) {
        let t = Instant::now();
        tier.search(q, &params, &mut s).unwrap();
        first.push(t.elapsed().as_secs_f64() * 1e6);
    }
    first.truncate(20);
    first.sort_by(f64::total_cmp);
    for pass in 0..passes {
        let before = s.distance_work();
        for q in queries.chunks_exact(dim) {
            if spin {
                let waited = Instant::now();
                while waited.elapsed() < pace {
                    std::hint::spin_loop();
                }
            } else if !pace.is_zero() {
                std::thread::sleep(pace);
            }
            let t = Instant::now();
            let r = tier.search_result(q, &params, &mut s).unwrap();
            times.push(t.elapsed().as_secs_f64() * 1e6);
            if pass == 0 {
                (tail, segments) = (r.tail_scanned, r.segments);
                hits.push(r.hits.iter().map(|h| h.id).collect());
            }
        }
        work = (s.distance_work() - before) / count as u64;
    }
    times.sort_by(f64::total_cmp);
    Measured {
        p50: times[times.len() / 2],
        p99: times[times.len() * 99 / 100],
        work,
        tail,
        segments,
        first: first[first.len() / 2],
        hits,
    }
}

/// recall@10 of `hits` against the exact scan of the rows `live` (ids are row numbers of `data`)
fn recall(hits: &[Vec<i64>], queries: &[f32], data: &[f32], dim: usize, live: &[usize]) -> f64 {
    let mut found = 0;
    for (q, got) in queries.chunks_exact(dim).zip(hits) {
        let mut top: Vec<(f32, usize)> = Vec::with_capacity(11);
        for &row in live {
            let d: f32 = q
                .iter()
                .zip(&data[row * dim..(row + 1) * dim])
                .map(|(a, b)| a * b)
                .sum();
            if top.len() < 10 || d > top[9].0 {
                let at = top.partition_point(|x| x.0 >= d);
                top.insert(at, (d, row));
                top.truncate(10);
            }
        }
        found += top.iter().filter(|x| got.contains(&(x.1 as i64))).count();
    }
    found as f64 / (10 * hits.len()) as f64
}

fn main() {
    let data = arg("--data", "");
    let dir = PathBuf::from(arg("--dir", ""));
    let n: usize = arg("--n", "100000").parse().unwrap();
    let smalls = list("--small", "0,4000,12000");
    let tails = list("--tails", "0,1000,2000,5000,10000");
    let ef: usize = arg("--ef", "240").parse().unwrap();
    let nq: usize = arg("--queries", "200").parse().unwrap();
    let passes: usize = arg("--passes", "3").parse().unwrap();
    let pace = Duration::from_micros(arg("--pace-us", "0").parse().unwrap());
    let busy: usize = arg("--busy", "0").parse().unwrap();
    let threads: usize = arg("--threads", "4").parse().unwrap();
    let delete: usize = arg("--delete", "0").parse().unwrap();
    let tail_quant = arg("--tail-quant", "AUTO");
    let want_recall = arg("--recall", "1") == "1";

    let from: usize = arg("--query-from", "900000").parse().unwrap();

    assert!(
        tails.is_sorted(),
        "--tails in rising order: the tail only grows"
    );
    let most = n + smalls.iter().max().unwrap() + tails.iter().max().unwrap();
    assert!(
        most <= from,
        "--query-from must lie above the {most} rows that are indexed"
    );
    let (dim, all) = rows(&data, 0, most);
    let (_, queries) = rows(&data, from, nq);
    let row = |i: usize| &all[i * dim..(i + 1) * dim];

    // a checkpoint is reused only for the data file that it was built from
    let base = dir.join(format!("base-{n}"));
    let source = dir.join(format!("base-{n}.data"));
    let meta = std::fs::metadata(&data).unwrap();
    // path, length and time of the last change: a file that was written again is another file
    let identity = format!(
        "{} {} {:?}",
        std::fs::canonicalize(&data).unwrap().display(),
        meta.len(),
        meta.modified().unwrap()
    );
    if base.exists() {
        let built_from = std::fs::read_to_string(&source).unwrap_or_default();
        assert_eq!(
            built_from,
            identity,
            "{} holds other data: remove it",
            base.display()
        );
    } else {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&source, &identity).unwrap();
        let t = Instant::now();
        let tier = TieredIndex::create(dim, Metric::Cosine, config("AUTO", threads)).unwrap();
        tier.rebuild_from((0..n).map(|i| IdVector {
            id: i as i64,
            v: row(i).to_vec(),
        }))
        .unwrap();
        tier.checkpoint(&base).unwrap();
        eprintln!("built {n} rows in {:.1} s", t.elapsed().as_secs_f64());
    }

    let stop = Arc::new(AtomicBool::new(false));
    let merger = (busy > 0).then(|| {
        let stop = Arc::clone(&stop);
        let (_, other) = rows(&data, 500_000, 20_000);
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let tier = TieredIndex::create(dim, Metric::Cosine, config("AUTO", busy)).unwrap();
                tier.rebuild_from(other.chunks_exact(dim).enumerate().map(|(i, v)| IdVector {
                    id: i as i64,
                    v: v.to_vec(),
                }))
                .unwrap();
            }
        })
    });

    println!(
        "small\ttail\tsegments\tp50_us\tp99_us\tsealed_p50_us\twork\ttail_rows\trecall\tfirst20_us"
    );
    for &small in &smalls {
        let copy = dir.join(format!("state-{n}-{small}-{}", std::process::id()));
        copy_dir(&base, &copy);
        let tier = TieredIndex::open(&copy, config(&tail_quant, threads)).unwrap();
        // every (n / delete)th row of the large segment is hidden
        let mut live: Vec<usize> = (0..n).collect();
        if let Some(step) = n.checked_div(delete) {
            for i in (0..delete).map(|i| i * step) {
                tier.delete(i as i64).unwrap();
            }
            live.retain(|i| i % step != 0 || i / step >= delete);
        }
        for i in n..n + small {
            tier.add(i as i64, row(i)).unwrap();
        }
        if small > 0 {
            tier.seal_now().unwrap();
        }
        live.extend(n..n + small);
        let mut next = n + small;
        for &tail in &tails {
            while next < n + small + tail {
                tier.add(next as i64, row(next)).unwrap();
                live.push(next);
                next += 1;
            }
            let full = measure(&tier, &queries, dim, ef, Freshness::Fresh, passes, pace);
            let sealed = measure(
                &tier,
                &queries,
                dim,
                ef,
                Freshness::SealedOnly,
                passes,
                pace,
            );
            let r = if want_recall {
                format!("{:.4}", recall(&full.hits, &queries, &all, dim, &live))
            } else {
                "-".to_string()
            };
            println!(
                "{small}\t{tail}\t{}\t{:.0}\t{:.0}\t{:.0}\t{}\t{}\t{r}\t{:.0}",
                full.segments, full.p50, full.p99, sealed.p50, full.work, full.tail, full.first
            );
        }
        drop(tier);
        std::fs::remove_dir_all(&copy).unwrap();
    }
    stop.store(true, Ordering::Relaxed);
    if let Some(m) = merger {
        m.join().unwrap();
    }
}
