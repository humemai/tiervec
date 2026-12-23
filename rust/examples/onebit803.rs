//! The walk on 1-bit records against the walk on the 8-bit codes (issue #803), both in one process on the same segment.
//!
//! `onebit803 search --base F --queries F [--n N] [--nq Q] [--dim D] [--rounds R] [--efs a,b] [--cases none,f50,f10,f1,hidden20]`
//! `onebit803 build --base F [--n N] [--rounds R]`: the time of a seal and of a merge, with and without records.
//!
//! A data file is two u32 (rows, dimensions) and the rows in fp32. The rows are normalized here (the metric is cosine). `--dim` keeps the
//! first D coordinates.
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::time::Instant;

use tiervec::{Config, IdFilter, Metric, Scratch, SearchParams, TieredIndex};

fn arg(name: &str, default: &str) -> String {
    let mut a = std::env::args().skip_while(|a| a != name);
    a.nth(1).unwrap_or_else(|| default.to_string())
}

fn number(name: &str, default: &str) -> usize {
    arg(name, default)
        .parse()
        .unwrap_or_else(|_| panic!("{name}"))
}

/// the first `n` rows of a data file, cut to `dim` coordinates (0: all) and normalized
fn read(file: &str, n: usize, dim: usize) -> (Vec<f32>, usize) {
    let f = File::open(file).unwrap_or_else(|e| panic!("{file}: {e}"));
    let mut r = BufReader::with_capacity(1 << 20, f);
    let mut h = [0u8; 8];
    r.read_exact(&mut h).unwrap();
    let full = u32::from_le_bytes(h[4..8].try_into().unwrap()) as usize;
    let dim = if dim == 0 { full } else { dim.min(full) };
    let mut row = vec![0u8; full * 4];
    let mut out = Vec::with_capacity(n * dim);
    for _ in 0..n {
        if r.read_exact(&mut row).is_err() {
            break;
        }
        let at = out.len();
        let values = row.as_chunks::<4>().0.iter().take(dim);
        out.extend(values.map(|&b| f32::from_le_bytes(b)));
        let norm = out[at..].iter().map(|x| x * x).sum::<f32>().sqrt();
        out[at..]
            .iter_mut()
            .for_each(|x| *x /= norm.max(f32::MIN_POSITIVE));
    }
    (out, dim)
}

fn config(walk: &str, merge: &str) -> Config {
    let mut map: BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, v) in [
        ("graph.sq8", "true"),
        ("graph.sq8Only", "true"),
        ("tailLimit", "2000000"),
        ("tailAgeMs", "0"),
        ("buildThreads", "3"),
        ("mergeMode", merge),
        ("oneBitWalk", walk),
    ] {
        map.insert(k.to_string(), v.to_string());
    }
    Config::from_map(map).unwrap()
}

/// the CPU time of this thread in microseconds: what a busy machine takes from it is not counted
fn cpu_us() -> f64 {
    #[cfg(unix)]
    {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the call writes the one struct that it is given
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
        t.tv_sec as f64 * 1e6 + t.tv_nsec as f64 / 1e3
    }
    #[cfg(not(unix))]
    0.0
}

fn add(t: &TieredIndex, v: &[f32], dim: usize, from: usize, to: usize) {
    for i in from..to {
        t.add(i as i64, &v[i * dim..(i + 1) * dim]).unwrap();
    }
}

/// a number that spreads the ids evenly over 0..100
fn bucket(id: i64) -> u64 {
    (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32 & 0xffff_ffff
}

fn passes(case: &str, id: i64) -> bool {
    let share = match case {
        "f50" => 50,
        "f10" => 10,
        "f1" => 1,
        _ => return true,
    };
    bucket(id) % 100 < share
}

fn hidden(id: i64) -> bool {
    (bucket(id) / 100).is_multiple_of(5)
}

fn search() {
    let n = number("--n", "100000");
    let (base, dim) = read(&arg("--base", ""), n, number("--dim", "0"));
    let n = base.len() / dim;
    let (queries, _) = read(&arg("--queries", ""), number("--nq", "500"), dim);
    let nq = queries.len() / dim;
    let rounds = number("--rounds", "5");
    let efs: Vec<usize> = arg("--efs", "40,80,120,160,240,320,480")
        .split(',')
        .map(|x| x.parse().unwrap())
        .collect();
    let cases = arg("--cases", "none,f50,f10,f1,hidden20");

    let new = TieredIndex::create(dim, Metric::Cosine, config("AUTO", "REBUILD")).unwrap();
    let t = Instant::now();
    new.rebuild_from(
        base.chunks_exact(dim)
            .enumerate()
            .map(|(i, v)| tiervec::IdVector {
                id: i as i64,
                v: v.to_vec(),
            }),
    )
    .unwrap();
    let dir = std::path::PathBuf::from(arg("--dir", "onebit803-dir"));
    let _ = std::fs::remove_dir_all(&dir);
    new.checkpoint(&dir).unwrap();
    // the same segment without records: a second tier opened from the checkpoint with the walk off
    let copy = dir.with_extension("old");
    let _ = std::fs::remove_dir_all(&copy);
    std::fs::create_dir_all(&copy).unwrap();
    for f in std::fs::read_dir(&dir).unwrap() {
        let f = f.unwrap().path();
        std::fs::copy(&f, copy.join(f.file_name().unwrap())).unwrap();
    }
    let old = TieredIndex::open(&copy, config("false", "REBUILD")).unwrap();
    eprintln!(
        "built {n} rows of {dim} in {:.0} s; bytes a row: old {:.1}, new {:.1}",
        t.elapsed().as_secs_f64(),
        old.bytes_held() as f64 / n as f64,
        new.bytes_held() as f64 / n as f64
    );

    let mut s = Scratch::new();
    println!("case\tround\twalk\tef\trecall\tcpu_us");
    let mut deleted = false;
    for case in cases.split(',') {
        if case == "hidden20" && !deleted {
            for id in (0..n as i64).filter(|&id| hidden(id)) {
                old.delete(id).unwrap();
                new.delete(id).unwrap();
            }
            deleted = true;
        }
        let truth: Vec<Vec<i64>> = queries
            .chunks_exact(dim)
            .map(|q| {
                let mut top: Vec<(f32, i64)> = Vec::with_capacity(11);
                for (i, v) in base.chunks_exact(dim).enumerate() {
                    let id = i as i64;
                    if !passes(case, id) || (deleted && hidden(id)) {
                        continue;
                    }
                    let d = q.iter().zip(v).map(|(a, b)| a * b).sum::<f32>();
                    if top.len() < 10 || d > top[9].0 {
                        top.insert(top.partition_point(|x| x.0 >= d), (d, id));
                        top.truncate(10);
                    }
                }
                top.into_iter().map(|x| x.1).collect()
            })
            .collect();
        let allow = |id: i64| passes(case, id);
        let filter: Option<&dyn IdFilter> = case.starts_with('f').then_some(&allow);
        for round in 0..rounds {
            for (at, &ef) in efs.iter().enumerate() {
                let mut walks = [("old", &old), ("new", &new)];
                if (round + at) % 2 == 1 {
                    walks.reverse();
                }
                for (name, tier) in walks {
                    let mut params = SearchParams::new(10, ef).compact_ef(ef);
                    if let Some(f) = filter {
                        params = params.filter(f);
                    }
                    let mut found = 0;
                    let cpu = cpu_us();
                    for (q, want) in queries.chunks_exact(dim).zip(&truth) {
                        let hits = tier.search(q, &params, &mut s).unwrap();
                        assert!(
                            hits.iter()
                                .all(|h| passes(case, h.id) && !(deleted && hidden(h.id)))
                        );
                        found += hits.iter().filter(|h| want.contains(&h.id)).count();
                    }
                    let cpu = (cpu_us() - cpu) / nq as f64;
                    println!(
                        "{case}\t{round}\t{name}\t{ef}\t{:.4}\t{cpu:.1}",
                        found as f64 / (10 * nq) as f64
                    );
                }
            }
        }
        // a search that names no effort
        for (name, tier) in [("old", &old), ("new", &new)] {
            let mut params = tier.default_params(10);
            if let Some(f) = filter {
                params = params.filter(f);
            }
            let found: usize = queries
                .chunks_exact(dim)
                .zip(&truth)
                .map(|(q, want)| {
                    let hits = tier.search(q, &params, &mut s).unwrap();
                    hits.iter().filter(|h| want.contains(&h.id)).count()
                })
                .sum();
            eprintln!(
                "default effort {case} {name}: recall {:.4}, measured {:?}",
                found as f64 / (10 * nq) as f64,
                tier.segments_measured()
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&copy);
}

fn build() {
    let n = number("--n", "100000");
    let (base, dim) = read(&arg("--base", ""), n, 0);
    let n = base.len() / dim;
    let large = n * 9 / 10;
    println!("round\twalk\tstep\tseconds\tbytes_a_row");
    for round in 0..number("--rounds", "3") {
        let mut walks = ["false", "AUTO"];
        if round % 2 == 1 {
            walks.reverse();
        }
        for merge in ["INSERT", "REBUILD"] {
            for walk in walks {
                let t = TieredIndex::create(dim, Metric::Cosine, config(walk, merge)).unwrap();
                for (step, from, to) in [("seal", 0, large), ("seal_small", large, n)] {
                    add(&t, &base, dim, from, to);
                    let at = Instant::now();
                    assert!(t.seal_now().unwrap());
                    println!(
                        "{round}\t{walk}\t{step}\t{:.2}\t{:.1}",
                        at.elapsed().as_secs_f64(),
                        t.bytes_held() as f64 / to as f64
                    );
                }
                let at = Instant::now();
                assert!(t.merge_now().unwrap());
                println!(
                    "{round}\t{walk}\tmerge_{merge}\t{:.2}\t{:.1}",
                    at.elapsed().as_secs_f64(),
                    t.bytes_held() as f64 / n as f64
                );
            }
        }
    }
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("search") => search(),
        Some("build") => build(),
        _ => panic!("search or build"),
    }
}
