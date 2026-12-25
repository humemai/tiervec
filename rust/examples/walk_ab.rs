//! Research only (tiervec#752, theme `walk`): the switches of the walk, interleaved in one process on one graph.
//!
//! `walk_ab --base base.bin --queries q.bin [--n 100000] [--delete PERCENT] [--tail ROWS] [--efs 80,240] [--arms 'base;width=4;sorted']
//! [--rounds 6] [--nq 1000] [--insert-batches 0] [--threads T]`
//!
//! `base.bin` and `q.bin` are two `u32` (rows, 768) and then the rows in little-endian f32. The graph is the setting v64a11, built once by
//! `rebuild_from`. The searches run on the fresh graph, and again after `--delete` percent of the rows are deleted, each with `--tail`
//! rows in the tail. A round runs every arm over every query, in order and then in reverse (A B B A). `--insert-batches N` then times
//! seals of 500 rows by growth, the arms in the same order. Built with `--features walk-count,dist-count` it prints counts too, and its
//! times are then not to be used.
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::time::Instant;

use tiervec::{Config, IdVector, Metric, Scratch, TieredIndex, Walk, set_walk_default};

const DIM: usize = 768;

fn arg(name: &str, default: &str) -> String {
    let mut a = std::env::args().skip_while(|a| a != name);
    a.nth(1).unwrap_or_else(|| default.to_string())
}

fn num(name: &str, default: usize) -> usize {
    arg(name, &default.to_string()).parse().unwrap()
}

/// `n` rows from row `from`, at length 1
fn read(file: &str, from: usize, n: usize) -> Vec<f32> {
    let mut f = std::fs::File::open(file).unwrap_or_else(|e| panic!("{file}: {e}"));
    f.seek(SeekFrom::Start(8 + (from * DIM * 4) as u64))
        .unwrap();
    let mut bytes = vec![0u8; n * DIM * 4];
    f.read_exact(&mut bytes).unwrap();
    let (words, _) = bytes.as_chunks::<4>();
    let mut v: Vec<f32> = words.iter().map(|&x| f32::from_le_bytes(x)).collect();
    for row in v.as_chunks_mut::<DIM>().0 {
        let len = dot(row, row).sqrt().max(1e-20);
        row.iter_mut().for_each(|x| *x /= len);
    }
    v
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 16];
    for (x, y) in a.as_chunks::<16>().0.iter().zip(b.as_chunks::<16>().0) {
        for i in 0..16 {
            s[i] += x[i] * y[i];
        }
    }
    s.iter().sum()
}

fn config(threads: usize) -> Config {
    let mut map: BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, v) in [
        ("graph.sq8", "true".to_string()),
        ("graph.sq8Only", "true".to_string()),
        ("mergeMode", "GROW".to_string()),
        // the seals are called by the run, so that a run repeats
        ("tailLimit", "2000000".to_string()),
        ("tailAgeMs", "0".to_string()),
        ("deadFraction", "0.1".to_string()),
        ("buildThreads", threads.to_string()),
        ("graph.flat", "true".to_string()),
        ("graph.prunedDegree", "28".to_string()),
        ("graph.M", "16".to_string()),
        ("graph.efConstruction", "64".to_string()),
        ("graph.alpha", "1.1".to_string()),
    ] {
        map.insert(k.to_string(), v);
    }
    Config::from_map(map).unwrap()
}

/// the ten nearest live ids of every query
fn truth(pool: &[f32], queries: &[f32], live: &[(i64, usize)]) -> Vec<Vec<i64>> {
    let queries = queries.as_chunks::<DIM>().0;
    let threads = threads();
    let per = queries.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let parts: Vec<_> = queries
            .chunks(per)
            .map(|part| {
                scope.spawn(move || {
                    part.iter()
                        .map(|q| {
                            let mut best: Vec<(f32, i64)> = Vec::new();
                            for &(id, row) in live {
                                let s = dot(q, &pool[row * DIM..(row + 1) * DIM]);
                                if best.len() < 10 || s > best[9].0 {
                                    let at = best.partition_point(|x| x.0 > s);
                                    best.insert(at, (s, id));
                                    best.truncate(10);
                                }
                            }
                            best.into_iter().map(|x| x.1).collect::<Vec<i64>>()
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
    })
}

/// `--threads`, of the build and of the exact truth; the searches and the seals that are timed run on one
fn threads() -> usize {
    let all = std::thread::available_parallelism().map_or(1, |n| n.get());
    num("--threads", all)
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// instructions, L1d load misses and dTLB load misses of this thread, where the kernel gives them
mod counters {
    #[cfg(target_os = "linux")]
    pub struct Counters(Vec<i32>);

    #[cfg(target_os = "linux")]
    impl Counters {
        pub fn open() -> Counters {
            // type, config: instructions; L1d read misses; dTLB read misses
            let events: [(u32, u64); 3] = [(0, 1), (3, 1 << 16), (3, 3 | 1 << 16)];
            Counters(
                events
                    .iter()
                    .map(|&(kind, config)| {
                        // perf_event_attr, version 0: type, size, config, and exclude_kernel and exclude_hv among the flags
                        let mut attr = [0u64; 8];
                        attr[0] = u64::from(kind) | 64 << 32;
                        attr[1] = config;
                        attr[5] = 1 << 5 | 1 << 6;
                        // SAFETY: the kernel reads 64 bytes of `attr`, which is what it says its size is
                        unsafe {
                            libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 0)
                                as i32
                        }
                    })
                    .collect(),
            )
        }

        pub fn read(&self) -> [u64; 3] {
            std::array::from_fn(|i| {
                let mut x = 0u64;
                // SAFETY: eight bytes into eight bytes; a descriptor that did not open gives an error and leaves 0
                unsafe { libc::read(self.0[i], (&raw mut x).cast(), 8) };
                x
            })
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub struct Counters;

    #[cfg(not(target_os = "linux"))]
    impl Counters {
        pub fn open() -> Counters {
            Counters
        }

        pub fn read(&self) -> [u64; 3] {
            [0; 3]
        }
    }
}

fn searches(
    t: &TieredIndex,
    queries: &[f32],
    want: &[Vec<i64>],
    arms: &[(String, Walk)],
    state: &str,
) {
    let nq = want.len();
    let rounds = num("--rounds", 6);
    let perf = counters::Counters::open();
    for ef in arg("--efs", "80,240").split(',') {
        let params = t.default_params(10).compact_ef(ef.parse().unwrap());
        let mut scratch: Vec<Scratch> = arms
            .iter()
            .map(|a| {
                let mut s = Scratch::new();
                s.set_walk(a.1);
                s
            })
            .collect();
        let mut times: Vec<Vec<f64>> = vec![Vec::new(); arms.len()];
        let mut ratios: Vec<Vec<f64>> = vec![Vec::new(); arms.len()];
        let mut events = vec![[0u64; 3]; arms.len()];
        let mut found = vec![0usize; arms.len()];
        #[cfg(feature = "walk-count")]
        let mut walked = vec![[0u64; 4]; arms.len()];
        // round 0 warms the caches, finds the recall, and is not timed
        for round in 0..=rounds {
            let order: Vec<usize> = (0..arms.len()).chain((0..arms.len()).rev()).collect();
            let order = if round == 0 {
                (0..arms.len()).collect()
            } else {
                order
            };
            let mut total = vec![0.0; arms.len()];
            for &a in &order {
                #[cfg(feature = "walk-count")]
                tiervec::walk_counts::take();
                let before = perf.read();
                for (q, want) in queries.as_chunks::<DIM>().0.iter().zip(want) {
                    let started = Instant::now();
                    let got = t.search(q, &params, &mut scratch[a]).unwrap();
                    let us = started.elapsed().as_secs_f64() * 1e6;
                    if round == 0 {
                        found[a] += got.iter().filter(|h| want.contains(&h.id)).count();
                    } else {
                        times[a].push(us);
                        total[a] += us;
                    }
                }
                let after = perf.read();
                if round > 0 {
                    (0..3).for_each(|i| events[a][i] += after[i] - before[i]);
                }
                #[cfg(feature = "walk-count")]
                if round == 0 {
                    walked[a] = tiervec::walk_counts::take();
                }
            }
            if round > 0 {
                (0..arms.len()).for_each(|a| ratios[a].push(total[a] / total[0]));
            }
        }
        for (a, (name, _)) in arms.iter().enumerate() {
            let per = (2 * rounds * nq).max(1) as f64;
            let mean = times[a].iter().sum::<f64>() / per;
            println!(
                "SEARCH {state} ef {ef} arm {name}: recall {:.4} p50_us {:.1} mean_us {:.1} time_to_first {:.4} instr {:.0} l1d_miss {:.0} dtlb_miss {:.0}",
                found[a] as f64 / (10 * nq) as f64,
                median(&mut times[a]),
                mean,
                median(&mut ratios[a]),
                events[a][0] as f64 / per,
                events[a][1] as f64 / per,
                events[a][2] as f64 / per,
            );
            #[cfg(feature = "walk-count")]
            {
                let w = walked[a].map(|x| x as f64 / nq as f64);
                println!(
                    "COUNT {state} ef {ef} arm {name}: expanded {:.1} estimates {:.1} code_dists {:.1} upper {:.1}",
                    w[0], w[1], w[2], w[3]
                );
            }
        }
    }
}

fn main() {
    let (base, qfile) = (arg("--base", ""), arg("--queries", ""));
    let n = num("--n", 100_000);
    let tail = num("--tail", 250);
    let batches = num("--insert-batches", 0);
    let arms: Vec<(String, Walk)> = arg(
        "--arms",
        "base;width=2;width=4;sorted;early;hash;width=4,sorted,early,hash",
    )
    .split(';')
    .map(|a| {
        let text = if a == "base" { "" } else { a };
        let walk = Walk::parse(text).unwrap_or_else(|| panic!("bad arm {a}"));
        (a.to_string(), walk)
    })
    .collect();
    set_walk_default(Walk::default());
    let extra = batches * 500;
    let pool = read(&base, 0, n + tail + extra);
    // queries 1500.. as vamana_count takes them
    let queries = read(&qfile, num("--first-query", 1500), num("--nq", 1000));
    let t = TieredIndex::create(DIM, Metric::Cosine, config(threads())).unwrap();
    let row = |i: usize| &pool[i * DIM..(i + 1) * DIM];
    let started = Instant::now();
    t.rebuild_from((0..n).map(|i| IdVector {
        id: i as i64,
        v: row(i).to_vec(),
    }))
    .unwrap();
    println!("BUILT {n} rows in {:.1} s", started.elapsed().as_secs_f64());
    for i in n..n + tail {
        t.add(i as i64, row(i)).unwrap();
    }
    let mut live: Vec<(i64, usize)> = (0..n + tail).map(|i| (i as i64, i)).collect();
    let want = truth(&pool, &queries, &live);
    searches(&t, &queries, &want, &arms, "fresh");
    let percent = num("--delete", 5);
    if percent > 0 {
        // spread over the graph, the same rows in every run
        let gone =
            |i: usize| i < n && (i as u64).wrapping_mul(2_654_435_761) % 100 < percent as u64;
        for i in (0..n).filter(|&i| gone(i)) {
            t.delete(i as i64).unwrap();
        }
        live.retain(|x| !gone(x.1));
        let want = truth(&pool, &queries, &live);
        searches(&t, &queries, &want, &arms, "deleted");
    }
    if batches > 0 {
        // the tail first, so that every timed seal holds 500 rows
        t.seal_now().unwrap();
        let mut next = n + tail;
        let mut ms: Vec<Vec<f64>> = vec![Vec::new(); arms.len()];
        #[cfg(feature = "dist-count")]
        let mut dists = vec![0u64; arms.len()];
        #[cfg(feature = "walk-count")]
        let mut walked = vec![[0u64; 4]; arms.len()];
        #[cfg(feature = "walk-count")]
        tiervec::walk_counts::take();
        for b in 0..batches {
            // A B .. B A over the batches
            let at = b % (2 * arms.len());
            let a = at.min(2 * arms.len() - 1 - at);
            for i in next..next + 500 {
                t.add(i as i64, row(i)).unwrap();
            }
            next += 500;
            set_walk_default(arms[a].1);
            #[cfg(feature = "dist-count")]
            let before = tiervec::distances::total();
            let started = Instant::now();
            t.seal_now().unwrap();
            ms[a].push(started.elapsed().as_secs_f64() * 1e3);
            #[cfg(feature = "dist-count")]
            {
                dists[a] += tiervec::distances::total() - before;
            }
            #[cfg(feature = "walk-count")]
            {
                let w = tiervec::walk_counts::take();
                (0..4).for_each(|i| walked[a][i] += w[i]);
            }
            set_walk_default(Walk::default());
        }
        for (a, (name, _)) in arms.iter().enumerate() {
            println!(
                "INSERT arm {name}: seals {} median_seal_ms {:.1}",
                ms[a].len(),
                median(&mut ms[a])
            );
            #[cfg(feature = "dist-count")]
            println!(
                "INSERTCOUNT arm {name}: build_dists_per_row {:.1}",
                dists[a] as f64 / (500 * ms[a].len().max(1)) as f64
            );
            #[cfg(feature = "walk-count")]
            {
                let per = (500 * ms[a].len().max(1)) as f64;
                let w = walked[a].map(|x| x as f64 / per);
                println!(
                    "INSERTWALK arm {name}: expanded {:.1} estimates {:.1} code_dists {:.1} upper {:.1}",
                    w[0], w[1], w[2], w[3]
                );
            }
        }
    }
}
