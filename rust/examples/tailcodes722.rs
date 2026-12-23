//! The exact list of new rows on SQ8 codes against the same list in fp32 (issue #722; a measurement, not part of the library).
//!
//! Three tiers of an index with `graph.sq8Only` hold the same rows: a segment of `--seal` rows and the list of new rows, with `tailQuant`
//! NONE (fp32, brute force), unset (`AUTO`), and SQ8. `recall` is the share of the brute-force top k of the list that a tier returns (100
//! queries; a filter leaves the segment's rows out). The p50 are of unfiltered searches, timed in turn for `--rounds` rounds, so each holds
//! the same walk of the small segment.
//! Before each timed search `--evict` bytes of another buffer are read, so that the list is not in the cache, as after a walk of a large
//! graph. The default is 0: searches back to back.
//!
//! ```text
//! cargo run --release --example tailcodes722 -- --cohere FILE.bin --sift vectors.f32 --evict 67108864
//! ```
//! With `--rising 1` the rows of the list are written in order of rising similarity to the first query, and every query is that one with a
//! little noise: each row then beats the k-th best so far when a scan reaches it.
//! `--cohere` is two little-endian u32 (rows, dim) and then the fp32 rows; `--sift` is fp32 rows of 128 dimensions with no header. A data
//! set whose flag is missing is left out; the clustered one is made here, `--noise` wide around its `--centres` centres.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::time::Instant;

use tiervec::{Config, IdFilter, Metric, Scratch, SearchParams, TieredIndex};

const QUERIES: usize = 100;

fn arg(name: &str, default: &str) -> String {
    let mut args = std::env::args();
    while let Some(a) = args.next() {
        if a == name {
            return args.next().expect("a value");
        }
    }
    default.to_string()
}

fn floats(file: &str, skip: usize, count: usize) -> Vec<f32> {
    let mut f = std::fs::File::open(file).expect("the data file");
    f.seek(SeekFrom::Start(skip as u64)).unwrap();
    let mut bytes = vec![0u8; count * 4];
    f.read_exact(&mut bytes).expect("enough rows in the file");
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| f32::from_le_bytes(b))
        .collect()
}

/// `rows` rows around `centres_of` centres that share a large offset: the rows of a cluster differ by little against their length
fn clustered(rows: usize, dim: usize, centres_of: usize, noise: f32) -> Vec<f32> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut unit = move || {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        (state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32 - 0.5
    };
    let offset: Vec<f32> = (0..dim).map(|_| 4.0 * unit()).collect();
    let centres: Vec<f32> = (0..centres_of * dim)
        .map(|i| offset[i % dim] + unit())
        .collect();
    let mut out = Vec::with_capacity(rows * dim);
    for r in 0..rows {
        let c = r % centres_of;
        out.extend((0..dim).map(|j| centres[c * dim + j] + noise * unit()));
    }
    out
}

/// `list` in order of rising similarity to `q`, and `QUERIES` queries near `q`
fn rising(metric: Metric, dim: usize, list: &[f32], q: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let score = |v: &[f32]| -> f32 {
        let dot: f32 = v.iter().zip(q).map(|(a, b)| a * b).sum();
        match metric {
            Metric::Dot => dot,
            Metric::Cosine => dot / v.iter().map(|x| x * x).sum::<f32>().sqrt(),
            Metric::L2 => -v.iter().zip(q).map(|(a, b)| (a - b) * (a - b)).sum::<f32>(),
        }
    };
    let mut rows: Vec<(f32, &[f32])> = list.chunks_exact(dim).map(|v| (score(v), v)).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let queries = (0..QUERIES)
        .flat_map(|i| {
            q.iter()
                .enumerate()
                .map(move |(j, &x)| x * (1.0 + 0.001 * ((i * 7 + j * 13) % 11) as f32))
        })
        .collect();
    let rows = rows.iter().flat_map(|r| r.1).copied().collect();
    (rows, queries)
}

fn tier(dim: usize, metric: Metric, quant: &str, seal: usize, rows: &[f32]) -> TieredIndex {
    let mut map: BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, v) in [
        ("tailLimit", "1000000"),
        ("tailQuant", quant),
        ("graph.sq8", "true"),
        ("graph.sq8Only", "true"),
        ("graph.sq8Centered", "true"),
        ("buildThreads", "1"),
    ] {
        map.insert(k.to_string(), v.to_string());
    }
    let t = TieredIndex::create(dim, metric, Config::from_map(map).unwrap()).unwrap();
    for (i, v) in rows.chunks_exact(dim).enumerate() {
        t.add(i as i64, v).unwrap();
        if i + 1 == seal {
            t.seal_now().unwrap();
        }
    }
    t
}

/// the rows of the list only
struct After(i64);

impl IdFilter for After {
    fn allows(&self, id: i64) -> bool {
        id >= self.0
    }
}

fn hits(t: &TieredIndex, queries: &[f32], dim: usize, k: usize, seal: usize) -> Vec<Vec<i64>> {
    let filter = After(seal as i64);
    let params = SearchParams::new(k, k).filter(&filter);
    let mut s = Scratch::new();
    queries
        .chunks_exact(dim)
        .map(|q| {
            let found = t.search(q, &params, &mut s).unwrap();
            found.iter().map(|h| h.id).collect()
        })
        .collect()
}

fn p50(t: &TieredIndex, queries: &[f32], dim: usize, k: usize, evict: &[u64]) -> f64 {
    let params = SearchParams::new(k, k);
    let mut s = Scratch::new();
    let mut times = Vec::new();
    for q in queries.chunks_exact(dim) {
        // one word of each cache line
        std::hint::black_box(
            evict
                .iter()
                .step_by(8)
                .fold(0u64, |a, &b| a.wrapping_add(b)),
        );
        let start = Instant::now();
        std::hint::black_box(t.search(q, &params, &mut s).unwrap());
        times.push(start.elapsed().as_secs_f64() * 1e6);
    }
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

fn median(v: &mut [f64]) -> (f64, f64, f64) {
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2], v[0], v[v.len() - 1])
}

fn main() {
    let sizes: Vec<usize> = arg("--sizes", "100,1000,5000,10000")
        .split(',')
        .map(|x| x.parse().unwrap())
        .collect();
    let ks: Vec<usize> = arg("--k", "10")
        .split(',')
        .map(|x| x.parse().unwrap())
        .collect();
    let rounds: usize = arg("--rounds", "5").parse().unwrap();
    let evict = vec![1u64; arg("--evict", "0").parse::<usize>().unwrap() / 8];
    let seal: usize = arg("--seal", "200").parse().unwrap();
    let in_rising_order = arg("--rising", "0") == "1";
    let noise: f32 = arg("--noise", "0.1").parse().unwrap();
    let centres: usize = arg("--centres", "20").parse().unwrap();
    let most = seal + *sizes.iter().max().unwrap();

    // name, dim, rows, queries
    let mut sets: Vec<(&str, usize, Vec<f32>, Vec<f32>)> = Vec::new();
    let cohere = arg("--cohere", "");
    if !cohere.is_empty() {
        let dim = 768;
        let mut head = [0u8; 8];
        std::fs::File::open(&cohere)
            .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head))
            .unwrap();
        assert_eq!(
            u32::from_le_bytes(head[4..].try_into().unwrap()),
            768,
            "--cohere must hold 768 dimensions"
        );
        let rows = floats(&cohere, 8, most * dim);
        let queries = floats(&cohere, 8 + 900_000 * dim * 4, QUERIES * dim);
        sets.push(("cohere768", dim, rows, queries));
    }
    let sift = arg("--sift", "");
    if !sift.is_empty() {
        let dim = 128;
        let rows = floats(&sift, 0, most * dim);
        let queries = floats(&sift, 900_000 * dim * 4, QUERIES * dim);
        sets.push(("sift128", dim, rows, queries));
    }
    let dim = 768;
    let mut all = clustered(most + QUERIES, dim, centres, noise);
    let queries = all.split_off(most * dim);
    sets.push(("clustered768", dim, all, queries));

    eprintln!("evict bytes: {}", 8 * evict.len());
    println!(
        "data\tmetric\trows\tk\tfp32_us\tauto_us\tauto/fp32 (low-high)\tsq8_us\tsq8/fp32 (low-high)\trecall_auto\trecall_sq8"
    );
    for (name, dim, rows, queries) in &sets {
        for (metric, label) in [
            (Metric::Cosine, "cosine"),
            (Metric::L2, "l2"),
            (Metric::Dot, "dot"),
        ] {
            for &n in &sizes {
                let mut rows = rows[..(seal + n) * dim].to_vec();
                let mut near = None;
                if in_rising_order {
                    let (list, q) = rising(metric, *dim, &rows[seal * dim..], &queries[..*dim]);
                    rows.truncate(seal * dim);
                    rows.extend(list);
                    near = Some(q);
                }
                let queries = near.as_ref().unwrap_or(queries);
                let tiers = ["NONE", "AUTO", "SQ8"].map(|q| tier(*dim, metric, q, seal, &rows));
                for &k in &ks {
                    let exact = hits(&tiers[0], queries, *dim, k, seal);
                    let recall = |t: &TieredIndex| {
                        let got = hits(t, queries, *dim, k, seal);
                        let found: usize = exact
                            .iter()
                            .zip(&got)
                            .map(|(e, h)| e.iter().filter(|id| h.contains(id)).count())
                            .sum();
                        found as f64 / exact.iter().map(Vec::len).sum::<usize>() as f64
                    };
                    let (auto, sq8) = (recall(&tiers[1]), recall(&tiers[2]));
                    let mut us: [Vec<f64>; 3] = Default::default();
                    for _ in 0..rounds {
                        for (t, v) in tiers.iter().zip(&mut us) {
                            v.push(p50(t, queries, *dim, k, &evict));
                        }
                    }
                    let over = |a: usize| {
                        let mut r: Vec<f64> = (0..rounds).map(|i| us[a][i] / us[0][i]).collect();
                        median(&mut r)
                    };
                    let (a, s8) = (over(1), over(2));
                    let [p, c, q] = us.each_mut().map(|v| median(v).0);
                    println!(
                        "{name}\t{label}\t{n}\t{k}\t{p:.1}\t{c:.1}\t{:.2} ({:.2}-{:.2})\t{q:.1}\t{:.2} ({:.2}-{:.2})\t{auto:.4}\t{sq8:.4}",
                        a.0, a.1, a.2, s8.0, s8.1, s8.2
                    );
                }
            }
        }
    }
}
