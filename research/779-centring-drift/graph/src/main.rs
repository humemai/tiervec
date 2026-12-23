//! Recall@10 of one tiervec index at fixed efforts, built from rows in arrival order (humemai/tiervec#779, drift of the mean).
//!
//! usage: centring-drift ROWS QUERIES TRUTH DIM METRIC CODES JOIN FIRST CHUNK SEED EFS NEW_FROM
//! ROWS and QUERIES are headerless f32, TRUTH is i32, ten ids a query. CODES: `off` (sq8Only), `centred` (sq8Only, sq8Centered), `off-rescore` and
//! `centred-rescore` (sq8 with the fp32 rescore), `fp32` (no codes). JOIN: `insert` (seal FIRST rows, then add CHUNK rows at a time, each
//! time seal and INSERT-merge into the one segment, which keeps the mean of the first seal), `once` (one seal of everything: the mean of all
//! rows), `segments` (a seal per FIRST, then per CHUNK rows, no merge: a mean per segment). Queries below NEW_FROM are "old", the rest "new".

use std::collections::HashSet;

use tiervec::{Config, MergeMode, Metric, Scratch, SearchParams, TieredIndex};

fn floats(path: &str) -> Vec<f32> {
    let bytes = std::fs::read(path).unwrap();
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| f32::from_le_bytes(b))
        .collect()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [
        rows,
        queries,
        truth,
        dim,
        metric,
        codes,
        join,
        first,
        chunk,
        seed,
        efs,
        new_from,
    ] = &a[..]
    else {
        panic!("12 arguments");
    };
    let dim: usize = dim.parse().unwrap();
    let first: usize = first.parse().unwrap();
    let chunk: usize = chunk.parse().unwrap();
    let new_from: usize = new_from.parse().unwrap();
    let metric = match metric.as_str() {
        "cos" => Metric::Cosine,
        "l2" => Metric::L2,
        "dot" => Metric::Dot,
        m => panic!("metric {m}"),
    };
    let rows = floats(rows);
    let queries = floats(queries);
    let truth: Vec<i64> = std::fs::read(truth)
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| i64::from(i32::from_le_bytes(b)))
        .collect();
    let n = rows.len() / dim;

    let mut cfg = Config::defaults();
    cfg.tail_limit = 1 << 28;
    cfg.tail_age_ms = 0;
    cfg.small_limit = 0;
    cfg.max_segments = if join == "segments" { 1000 } else { 1 };
    cfg.merge_mode = MergeMode::Insert;
    cfg.merge_rate_per_sec = 0;
    cfg.build_threads = 3;
    cfg.graph.seed = seed.parse().unwrap();
    cfg.graph.sq8 = codes != "fp32";
    cfg.graph.sq8_only = codes == "off" || codes == "centred";
    cfg.graph.sq8_centered = Some(codes.starts_with("centred"));
    let index = TieredIndex::create(dim, metric, cfg).unwrap();

    let mut at = 0;
    while at < n {
        let step = match (join.as_str(), at) {
            ("once", _) => n,
            (_, 0) => first,
            _ => chunk,
        };
        let end = n.min(at + step);
        for i in at..end {
            index.add(i as i64, &rows[i * dim..(i + 1) * dim]).unwrap();
        }
        assert!(index.seal_now().unwrap());
        if join == "insert" && at > 0 {
            assert!(index.merge_now().unwrap());
            assert_eq!(index.segment_count(), 1);
        }
        at = end;
    }
    assert_eq!(index.len(), n);
    assert_eq!(index.pending_tail(), 0);

    let nq = queries.len() / dim;
    assert_eq!(truth.len(), nq * 10);
    for ef in efs.split(',').map(|e| e.parse::<usize>().unwrap()) {
        let params = SearchParams::new(10, ef).compact_ef(ef);
        let mut scratch = Scratch::new();
        let mut found = [0usize; 2];
        let mut asked = [0usize; 2];
        for (i, (q, want)) in queries
            .chunks_exact(dim)
            .zip(truth.as_chunks::<10>().0)
            .enumerate()
        {
            let want: HashSet<i64> = want.iter().copied().collect();
            let hits = index.search(q, &params, &mut scratch).unwrap();
            let group = usize::from(i >= new_from);
            found[group] += hits.iter().filter(|h| want.contains(&h.id)).count();
            asked[group] += 10;
        }
        let recall = |g: usize| {
            if asked[g] == 0 {
                f64::NAN
            } else {
                found[g] as f64 / asked[g] as f64
            }
        };
        println!(
            "{ef}\t{}\t{:.4}\t{:.4}",
            index.segment_count(),
            recall(0),
            recall(1)
        );
    }
}
