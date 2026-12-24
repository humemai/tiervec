//! How far the measured effort of a segment moves over merges that keep its graph (issue #810, `results/effort-810/README.md`).
//!
//! Run it on a commit from before the change of #810, where every merge of 50,000 rows or more measures its segment anew: the effort of
//! the first segment is the "carried" one, and `segments_measured` after each merge is the "fresh" one.
//!
//! ```text
//! cargo run --release --example drift810 -- --data BASE.bin --work DIR --n 200000 --queries 400
//! ```
//! `BASE.bin` is two little-endian u32 (rows, dimension) and then the rows as fp32. The vectors are used with cosine.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Mutex;
use std::time::Instant;
use tiervec::{Config, EFFORTS, MergeMode, Metric, Scratch, SearchParams, TieredIndex};

const THREADS: usize = 3;
const CLUSTERS: usize = 20;
const K: usize = 10;

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) % n as u64) as usize
    }
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i + 1));
        }
    }
}

struct Data {
    /// one cursor, shared by the threads that read rows
    file: Mutex<File>,
    rows: usize,
    dim: usize,
}

impl Data {
    fn open(path: &str) -> Data {
        let mut file = File::open(path).unwrap();
        let mut h = [0u8; 8];
        file.read_exact(&mut h).unwrap();
        let dim = u32::from_le_bytes(h[4..].try_into().unwrap()) as usize;
        // a prefix of a file keeps the row count of the whole: the length says how many rows are here
        let held = (file.metadata().unwrap().len() as usize - 8) / (dim * 4);
        Data {
            rows: held.min(u32::from_le_bytes(h[..4].try_into().unwrap()) as usize),
            dim,
            file: Mutex::new(file),
        }
    }
    /// row `i`, unit length
    fn row(&self, i: usize) -> Vec<f32> {
        let mut b = vec![0u8; self.dim * 4];
        {
            let mut file = self.file.lock().unwrap();
            let at = 8 + (i * self.dim * 4) as u64;
            file.seek(SeekFrom::Start(at)).unwrap();
            file.read_exact(&mut b).unwrap();
        }
        let mut v: Vec<f32> = b
            .as_chunks::<4>()
            .0
            .iter()
            .map(|x| f32::from_le_bytes(*x))
            .collect();
        let n = dot(&v, &v).sqrt().max(f32::MIN_POSITIVE);
        v.iter_mut().for_each(|x| *x /= n);
        v
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 16];
    for (x, y) in a.as_chunks::<16>().0.iter().zip(b.as_chunks::<16>().0) {
        for i in 0..16 {
            s[i] += x[i] * y[i];
        }
    }
    let rest = a.len() / 16 * 16;
    s.iter().sum::<f32>()
        + a[rest..]
            .iter()
            .zip(&b[rest..])
            .map(|(x, y)| x * y)
            .sum::<f32>()
}

/// runs `f` over `0..n` on `THREADS` threads and returns the results in order
fn par<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let f = &f;
    let mut all: Vec<(usize, T)> = std::thread::scope(|s| {
        let h: Vec<_> = (0..THREADS)
            .map(|t| {
                s.spawn(move || {
                    (t..n)
                        .step_by(THREADS)
                        .map(|i| (i, f(i)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        h.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    all.sort_by_key(|x| x.0);
    all.into_iter().map(|x| x.1).collect()
}

/// spherical k-means on a sample, then the cluster of every row of `rows`
fn clusters(data: &Data, rows: &[usize]) -> Vec<usize> {
    let sample: Vec<Vec<f32>> = rows.iter().take(8000).map(|&i| data.row(i)).collect();
    let mut c: Vec<Vec<f32>> = sample.iter().take(CLUSTERS).cloned().collect();
    let near = |c: &[Vec<f32>], v: &[f32]| {
        (0..c.len())
            .map(|k| (dot(&c[k], v), k))
            .fold((f32::MIN, 0), |a, b| if b.0 > a.0 { b } else { a })
            .1
    };
    for _ in 0..8 {
        let at = par(sample.len(), |i| near(&c, &sample[i]));
        let mut sum = vec![vec![0f32; data.dim]; CLUSTERS];
        for (v, &k) in sample.iter().zip(&at) {
            sum[k].iter_mut().zip(v).for_each(|(s, x)| *s += x);
        }
        for (k, mut s) in sum.into_iter().enumerate() {
            let n = dot(&s, &s).sqrt();
            if n > 0.0 {
                s.iter_mut().for_each(|x| *x /= n);
                c[k] = s;
            }
        }
    }
    par(rows.len(), |i| near(&c, &data.row(rows[i])))
}

fn config() -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.build_threads = THREADS as u32;
    cfg.merge_mode = MergeMode::Insert;
    cfg.tail_limit = 100_000_000;
    cfg.hard_tail_factor = 4;
    cfg.max_segments = 1000;
    cfg.dead_fraction = 1.0; // every merge keeps the graph of the large segment
    cfg.merge_rate_per_sec = 0;
    cfg
}

/// per query the ids (row numbers of the file) of the exact top 10 among `live`
fn truth(data: &Data, live: &[usize], queries: &[Vec<f32>]) -> Vec<Vec<i64>> {
    let mut best: Vec<Vec<(f32, i64)>> = vec![Vec::new(); queries.len()];
    for block in live.chunks(4096) {
        let rows = par(block.len(), |i| data.row(block[i]));
        best = par(queries.len(), |q| {
            let mut top = best[q].clone();
            for (row, &id) in rows.iter().zip(block) {
                let d = -dot(&queries[q], row);
                if top.len() < K || d < top[K - 1].0 {
                    let at = top.partition_point(|x| x.0 <= d);
                    top.insert(at, (d, id as i64));
                    top.truncate(K);
                }
            }
            top
        });
    }
    best.into_iter()
        .map(|t| t.into_iter().map(|x| x.1).collect())
        .collect()
}

/// the recall of each query at beam `ef`
fn recalls(t: &TieredIndex, queries: &[Vec<f32>], truth: &[Vec<i64>], ef: usize) -> Vec<f64> {
    let view = t.view().unwrap();
    par(queries.len(), |q| {
        let p = SearchParams::new(K, ef).compact_ef(ef);
        let got = view.search(&queries[q], &p, &mut Scratch::new()).unwrap();
        got.iter().filter(|h| truth[q].contains(&h.id)).count() as f64 / K as f64
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str, default: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .map_or(default.to_string(), String::clone)
    };
    let data = Data::open(&arg("--data", ""));
    let work = std::path::PathBuf::from(arg("--work", "."));
    let n0: usize = arg("--n", "200000").parse().unwrap();
    let nq: usize = arg("--queries", "400").parse().unwrap();

    // the pool: a shuffle of the file's first 3.3 n rows, split by cluster into "in" (the first data) and "out" (a different topic)
    let mut rng = Rng(810);
    let mut pool: Vec<usize> = (0..data.rows.min(n0 * 33 / 10)).collect();
    rng.shuffle(&mut pool);
    let at = clusters(&data, &pool);
    let mut size = [0usize; CLUSTERS];
    at.iter().for_each(|&k| size[k] += 1);
    let mut order: Vec<usize> = (0..CLUSTERS).collect();
    rng.shuffle(&mut order);
    let mut out = [false; CLUSTERS];
    let mut held = 0;
    for k in order {
        if held >= pool.len() * 35 / 100 {
            break;
        }
        out[k] = true;
        held += size[k];
    }
    let of = |o: bool| -> Vec<usize> {
        pool.iter()
            .zip(&at)
            .filter(|&(_, &k)| out[k] == o)
            .map(|(&i, _)| i)
            .collect()
    };
    let (mut inside, mut outside) = (of(false), of(true));
    // whether each row of the pool is of the other topic
    let topic: HashMap<usize, bool> = pool.iter().zip(&at).map(|(&i, &k)| (i, out[k])).collect();
    // the queries are rows that are never added
    let q_in: Vec<Vec<f32>> = inside.drain(..nq).map(|i| data.row(i)).collect();
    let q_out: Vec<Vec<f32>> = outside.drain(..nq).map(|i| data.row(i)).collect();
    let queries: Vec<Vec<f32>> = q_in.iter().chain(&q_out).cloned().collect();
    eprintln!(
        "pool {} in {} out {}",
        pool.len(),
        inside.len(),
        outside.len()
    );
    assert!(inside.len() >= n0, "too few rows");

    let base: Vec<usize> = inside[..n0].to_vec();
    let more = &inside[n0..];
    let dir = work.join("base");
    {
        let t = TieredIndex::create(data.dim, Metric::Cosine, config()).unwrap();
        let start = Instant::now();
        for &i in &base {
            t.add(i as i64, &data.row(i)).unwrap();
        }
        assert!(t.seal_now().unwrap());
        eprintln!("base built in {:.0} s", start.elapsed().as_secs_f64());
        t.checkpoint(&dir).unwrap();
        t.close();
    }

    const GROW: [f64; 6] = [0.05, 0.1, 0.2, 0.3, 0.4, 0.5];
    const SWAP: [f64; 7] = [0.05, 0.1, 0.2, 0.3, 0.5, 0.75, 1.0];
    // (name, the rows that arrive, whether as many rows of the base leave, the shares of changed rows)
    let scenarios: [(&str, &[usize], bool, &[f64]); 4] = [
        ("grow", more, false, &GROW),
        ("replace", more, true, &SWAP),
        ("topic-grow", &outside, false, &GROW),
        ("topic-replace", &outside, true, &SWAP),
    ];
    for (name, arriving, leaving, shares) in scenarios {
        // the work of a scenario is done on a copy of the base directory: a merge removes the files of its inputs
        let copy = work.join(name);
        let _ = std::fs::remove_dir_all(&copy);
        std::fs::create_dir_all(&copy).unwrap();
        for e in std::fs::read_dir(&dir).unwrap() {
            let e = e.unwrap();
            std::fs::copy(e.path(), copy.join(e.file_name())).unwrap();
        }
        let t = TieredIndex::open(&copy, config()).unwrap();
        let carried = t.segments_measured()[0].1 as usize;
        let mut live: BTreeMap<usize, bool> = base.iter().map(|&i| (i, topic[&i])).collect();
        let mut victims = base.clone();
        rng.shuffle(&mut victims);
        let (mut added, mut removed) = (0usize, 0usize);
        for &share in std::iter::once(&0.0).chain(shares) {
            // share = rows added and removed since the base, over the rows of the segment
            let (a, r) = if leaving {
                let r = (share * n0 as f64 / 2.0) as usize;
                (r, r)
            } else {
                ((share * n0 as f64 / (1.0 - share)) as usize, 0)
            };
            let a = a.min(arriving.len());
            let start = Instant::now();
            if a > added || r > removed {
                for &i in &victims[removed..r] {
                    assert!(t.delete(i as i64).unwrap());
                    live.remove(&i);
                }
                for &i in &arriving[added..a] {
                    t.add(i as i64, &data.row(i)).unwrap();
                    live.insert(i, topic[&i]);
                }
                (added, removed) = (a, r);
                t.seal_now().unwrap();
                t.merge_now().unwrap();
            }
            let secs = start.elapsed().as_secs_f64();
            let segs = t.segments_measured();
            assert_eq!(segs.len(), 1, "one segment after the merge");
            assert_eq!(segs[0].0, live.len());
            let fresh = segs[0].1 as usize;
            let rows: Vec<usize> = live.keys().copied().collect();
            let exact = truth(&data, &rows, &queries);
            let part = live.values().filter(|&&o| o).count() as f64 / live.len() as f64;
            // recall per beam on the queries of the first topic, of the other topic, and weighted by the rows of each
            let per: Vec<String> = EFFORTS
                .iter()
                .map(|&ef| {
                    let r = recalls(&t, &queries, &exact, ef);
                    let a = r[..nq].iter().sum::<f64>() / nq as f64;
                    let b = r[nq..].iter().sum::<f64>() / nq as f64;
                    format!(
                        "\"{ef}\":[{:.4},{:.4},{:.4}]",
                        a,
                        b,
                        a * (1.0 - part) + b * part
                    )
                })
                .collect();
            println!(
                "{{\"scenario\":\"{name}\",\"share\":{:.3},\"rows\":{},\"added\":{added},\"removed\":{removed},\"out_part\":{part:.3},\"carried\":{carried},\"fresh\":{fresh},\"merge_s\":{secs:.0},\"recall\":{{{}}}}}",
                (added + removed) as f64 / live.len() as f64,
                live.len(),
                per.join(",")
            );
        }
        t.close();
        drop(t);
        let _ = std::fs::remove_dir_all(&copy);
    }
}
