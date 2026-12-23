//! PROTOTYPE (#803): the walk on 8-bit codes against the walk on 1-bit codes at any size, in three steps that run as separate processes:
//! `index` builds the graph and computes the exact answers, `search` times the walks, `mem` reads the memory of one walk.
//!
//! `kit803 index --base F --queries F --n N --nq Q --dir D --threads T`
//! `kit803 search --dir D [--rounds R] [--efs a,b,c]`
//! `kit803 mem --dir D --mode base|v3 [--efs e]`
//!
//! A data file is two u32 (rows, dimensions) and the rows in fp32. A prefix of a larger file keeps the header of the larger one, so the
//! length of the file says how many rows it has.
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::Instant;
use tiervec::{Config, IdVector, Metric, Scratch, SearchParams, TieredIndex, proto};

/// more queries are read than asked for, to replace those whose row is in the base
const SPARE: usize = 200;
/// rows of the base that are held while the exact answers are computed
const BLOCK: usize = 20_000;

fn arg(name: &str, default: &str) -> String {
    let mut a = std::env::args().skip_while(|a| a != name);
    a.nth(1).unwrap_or_else(|| default.to_string())
}

fn number(name: &str, default: &str) -> usize {
    arg(name, default)
        .parse()
        .unwrap_or_else(|_| panic!("{name}"))
}

/// a data file at its first row: the reader, the dimension, and the rows that the file holds
fn open(file: &str) -> (BufReader<File>, usize, usize) {
    let f = File::open(file).unwrap_or_else(|e| panic!("{file}: {e}"));
    let len = f.metadata().unwrap().len() as usize;
    let mut r = BufReader::with_capacity(1 << 20, f);
    let mut h = [0u8; 8];
    r.read_exact(&mut h).unwrap();
    let count = u32::from_le_bytes(h[0..4].try_into().unwrap()) as usize;
    let dim = u32::from_le_bytes(h[4..8].try_into().unwrap()) as usize;
    assert!(
        (2..=8192).contains(&dim),
        "{file}: the header says {dim} dimensions"
    );
    assert!(
        (len - 8).is_multiple_of(4 * dim),
        "{file}: {len} bytes are not whole rows of {dim}"
    );
    let rows = (len - 8) / (4 * dim);
    assert!(
        rows <= count,
        "{file}: {rows} rows, and the header says {count}"
    );
    (r, dim, rows)
}

fn floats(bytes: &[u8]) -> impl Iterator<Item = f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&x| f32::from_le_bytes(x))
}

fn unit(bytes: &[u8]) -> Vec<f32> {
    let mut v: Vec<f32> = floats(bytes).collect();
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.iter_mut().for_each(|x| *x /= n.max(f32::MIN_POSITIVE));
    v
}

#[inline(always)]
fn dot_body(a: &[f32], b: &[f32]) -> f32 {
    let mut sum = [0.0f32; 32];
    let ((ac, ar), (bc, br)) = (a.as_chunks::<32>(), b.as_chunks::<32>());
    let mut tail = ar.iter().zip(br).map(|(x, y)| x * y).sum::<f32>();
    for (x, y) in ac.iter().zip(bc) {
        for i in 0..32 {
            sum[i] += x[i] * y[i];
        }
    }
    tail += sum.iter().sum::<f32>();
    tail
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn dot_wide(a: &[f32], b: &[f32]) -> f32 {
    dot_body(a, b)
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the CPU has AVX2
        return unsafe { dot_wide(a, b) };
    }
    dot_body(a, b)
}

fn config(threads: usize) -> impl Fn() -> Config {
    let mut map: BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, v) in [
        ("graph.sq8", "true"),
        ("graph.sq8Only", "true"),
        ("graph.sq8Centered", "true"),
        ("tailLimit", "2000000"),
    ] {
        map.insert(k.to_string(), v.to_string());
    }
    map.insert("buildThreads".to_string(), threads.to_string());
    move || Config::from_map(map.clone()).unwrap()
}

fn index(dir: &Path) {
    let (n, nq, threads) = (
        number("--n", "0"),
        number("--nq", "1000"),
        number("--threads", "1"),
    );
    let (base, queries) = (arg("--base", ""), arg("--queries", ""));
    let (_, dim, rows) = open(&base);
    let (mut qr, qdim, qrows) = open(&queries);
    assert_eq!(dim, qdim, "base and queries differ in dimensions");
    assert!(rows >= n, "{base} holds {rows} rows, the run wants {n}");
    let candidates = (nq + SPARE).min(qrows);
    let mut raw = vec![0u8; candidates * dim * 4];
    qr.read_exact(&mut raw).unwrap();
    let wanted: HashMap<&[u8], usize> = raw
        .chunks_exact(dim * 4)
        .enumerate()
        .map(|(i, r)| (r, i))
        .collect();
    let vectors: Vec<Vec<f32>> = raw.chunks_exact(dim * 4).map(unit).collect();
    let cfg = config(threads);

    let t = Instant::now();
    let tier = TieredIndex::create(dim, Metric::Cosine, cfg()).unwrap();
    let (mut r, _, _) = open(&base);
    let mut row = vec![0u8; dim * 4];
    tier.rebuild_from((0..n).map(|i| {
        r.read_exact(&mut row).unwrap();
        IdVector {
            id: i as i64,
            v: unit(&row),
        }
    }))
    .unwrap();
    tier.checkpoint(dir).unwrap();
    drop(tier);
    let build_s = t.elapsed().as_secs_f64();

    // the exact answers: the base a block at a time, the queries split over the threads; and which queries are rows of the base
    let t = Instant::now();
    let mut in_base = vec![false; candidates];
    let mut top: Vec<Vec<(f32, i64)>> = vec![Vec::with_capacity(11); candidates];
    let (mut r, _, _) = open(&base);
    let mut bytes = vec![0u8; BLOCK * dim * 4];
    for start in (0..n).step_by(BLOCK) {
        let block = &mut bytes[..BLOCK.min(n - start) * dim * 4];
        r.read_exact(block).unwrap();
        let mut data = Vec::with_capacity(block.len() / 4);
        for row in block.chunks_exact(dim * 4) {
            if let Some(&q) = wanted.get(row) {
                in_base[q] = true;
            }
            data.extend(unit(row));
        }
        let part = candidates.div_ceil(threads);
        std::thread::scope(|sc| {
            for (tops, qs) in top.chunks_mut(part).zip(vectors.chunks(part)) {
                let data = &data;
                sc.spawn(move || {
                    for (top, q) in tops.iter_mut().zip(qs) {
                        for (i, v) in data.chunks_exact(dim).enumerate() {
                            let d = dot(q, v);
                            if top.len() < 10 || d > top[9].0 {
                                top.insert(
                                    top.partition_point(|x| x.0 >= d),
                                    (d, (start + i) as i64),
                                );
                                top.truncate(10);
                            }
                        }
                    }
                });
            }
        });
    }
    // two queries with the same bytes share one place of the map: both count as in the base when one does
    for (i, q) in raw.chunks_exact(dim * 4).enumerate() {
        in_base[i] |= in_base[wanted[q]];
    }
    let chosen: Vec<usize> = (0..candidates).filter(|&i| !in_base[i]).take(nq).collect();
    assert_eq!(
        chosen.len(),
        nq,
        "not enough queries that are not rows of the base"
    );
    let dropped = in_base[..=chosen[nq - 1]].iter().filter(|&&x| x).count();
    let near = chosen.iter().filter(|&&i| top[i][0].0 > 0.99999).count();
    let q: Vec<u8> = chosen
        .iter()
        .flat_map(|&i| vectors[i].iter().flat_map(|x| x.to_le_bytes()))
        .collect();
    let truth: Vec<u8> = chosen
        .iter()
        .flat_map(|&i| top[i].iter().flat_map(|x| x.1.to_le_bytes()))
        .collect();
    std::fs::write(dir.join("queries.f32"), q).unwrap();
    std::fs::write(dir.join("truth.i64"), truth).unwrap();
    let meta = format!("{n} {dim} {nq}");
    std::fs::write(dir.join("meta"), meta).unwrap();
    println!(
        "index n {n} dim {dim} queries {nq} dropped_as_base_rows {dropped} queries_with_a_base_row_at_cosine_above_0.99999 {near} build_s {build_s:.0} truth_s {:.0} peak_rss_kib {}",
        t.elapsed().as_secs_f64(),
        status("VmHWM:")
    );
}

/// the queries, their exact answers, and the index of `dir`
fn load(dir: &Path) -> (usize, usize, Vec<f32>, Vec<Vec<i64>>, TieredIndex) {
    let meta =
        std::fs::read_to_string(dir.join("meta")).expect("no index here: run `kit803 index`");
    let m: Vec<usize> = meta
        .split_whitespace()
        .map(|x| x.parse().unwrap())
        .collect();
    let (n, dim, nq) = (m[0], m[1], m[2]);
    let queries: Vec<f32> = floats(&std::fs::read(dir.join("queries.f32")).unwrap()).collect();
    let ids: Vec<i64> = std::fs::read(dir.join("truth.i64"))
        .unwrap()
        .as_chunks::<8>()
        .0
        .iter()
        .map(|&x| i64::from_le_bytes(x))
        .collect();
    assert!(queries.len() == nq * dim && ids.len() == 10 * nq);
    let tier = TieredIndex::open(dir, config(1)()).unwrap();
    (
        n,
        dim,
        queries,
        ids.chunks(10).map(<[i64]>::to_vec).collect(),
        tier,
    )
}

/// name, `proto::set`, `proto::variant`
const MODES: [(&str, usize, usize); 3] = [("base", 0, 0), ("trim10", 2_000_010, 0), ("v3", 10, 3)];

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

fn search(dir: &Path) {
    let (_, dim, queries, truth, tier) = load(dir);
    let nq = truth.len();
    let rounds = number("--rounds", "7");
    let efs: Vec<usize> = arg("--efs", "40,80,120,160,240,320,480,640,960,1280")
        .split(',')
        .map(|x| x.parse().unwrap())
        .collect();
    let mut s = Scratch::new();
    // every mode once over all queries, untimed: the records are made and the pages are touched
    for (_, r, variant) in MODES {
        proto::set(r, 1.0);
        proto::variant(variant);
        for q in queries.chunks_exact(dim) {
            tier.search(q, &SearchParams::new(10, 160).compact_ef(160), &mut s)
                .unwrap();
        }
    }
    println!("round\tmode\tef\trecall\tp50_us\tmean_us\test\td8\twork\tcpu_us");
    for round in 0..rounds {
        for &ef in &efs {
            let params = SearchParams::new(10, ef).compact_ef(ef);
            for m in 0..MODES.len() {
                let (name, r, variant) = MODES[(m + round) % MODES.len()];
                proto::set(r, 1.0);
                proto::variant(variant);
                proto::take();
                let before = s.distance_work();
                let mut times = Vec::with_capacity(nq);
                let (mut found, mut returned) = (0, 0);
                let cpu = cpu_us();
                for (q, want) in queries.chunks_exact(dim).zip(&truth) {
                    let t = Instant::now();
                    let hits = tier.search(q, &params, &mut s).unwrap();
                    times.push(t.elapsed().as_secs_f64() * 1e6);
                    returned += hits.len();
                    found += hits.iter().filter(|h| want.contains(&h.id)).count();
                }
                let cpu = (cpu_us() - cpu) / nq as f64;
                assert!(
                    returned == 10 * nq && found > 0,
                    "{name} ef {ef}: {returned} rows returned, {found} true"
                );
                let mean = times.iter().sum::<f64>() / nq as f64;
                times.sort_by(f64::total_cmp);
                let (est, d8) = proto::take();
                assert!(
                    (name == "v3") == (est > 0),
                    "{name}: {est} 1-bit estimates, so another walk ran"
                );
                let q = nq as u64;
                println!(
                    "{round}\t{name}\t{ef}\t{:.4}\t{:.1}\t{mean:.1}\t{}\t{}\t{}\t{cpu:.1}",
                    found as f64 / (10 * nq) as f64,
                    times[nq / 2],
                    est / q,
                    d8 / q,
                    (s.distance_work() - before) / q
                );
            }
        }
    }
    eprintln!(
        "search peak_rss_kib {} rss_anon_kib {}",
        status("VmHWM:"),
        status("RssAnon:")
    );
}

/// a field of `/proc/self/status` in KiB
fn status(field: &str) -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = s
        .lines()
        .find(|l| l.starts_with(field))
        .unwrap_or_else(|| panic!("no {field}"));
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn mem(dir: &Path) {
    let mode = arg("--mode", "");
    let (_, r, variant) = MODES
        .into_iter()
        .find(|m| m.0 == mode)
        .expect("--mode base|trim10|v3");
    let (n, dim, queries, _, tier) = load(dir);
    let ef = number("--efs", "160");
    let opened = status("RssAnon:");
    proto::set(r, 1.0);
    proto::variant(variant);
    let mut s = Scratch::new();
    for q in queries.chunks_exact(dim) {
        tier.search(q, &SearchParams::new(10, ef).compact_ef(ef), &mut s)
            .unwrap();
    }
    let (bytes, us) = proto::records();
    assert!(
        (mode == "v3") == (bytes > 0),
        "records of {bytes} bytes under {mode}"
    );
    println!(
        "{mode}\t{n}\t{dim}\t{opened}\t{}\t{}\t{}\t{:.2}",
        status("RssAnon:"),
        status("VmHWM:"),
        bytes / n as u64,
        us as f64 / n as f64
    );
}

fn main() {
    let dir = PathBuf::from(arg("--dir", ""));
    assert!(!dir.as_os_str().is_empty(), "--dir");
    match std::env::args().nth(1).as_deref() {
        Some("index") => index(&dir),
        Some("search") => search(&dir),
        Some("mem") => mem(&dir),
        _ => panic!("index, search or mem"),
    }
}
