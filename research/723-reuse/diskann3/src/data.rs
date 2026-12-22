//! Real vectors (the Wikipedia Cohere 768-d prefix of tiervec#338), the seeded stream, and the exact answers. The stream and the scorer live
//! in research/stream-common since tiervec#752 (the bake-off driver runs the same code); this file keeps what depends on this harness:
//! the metric switch of the arms and the `gen` and `metriccheck` commands.
use crate::{Args, Res};
pub use bakeoff_stream::data::{Bin, K, NCK, Op, Workload, read_queries, read_truth};
use bakeoff_stream::data::{TruthSpec, dot, write_truth};
use std::collections::HashMap;

/// Exact top-K ids of the first queries over the live set, in the metric that the arms use.
pub fn exact(bin: &Bin, qs: &[Vec<f32>], map: &HashMap<u32, usize>) -> Vec<Vec<u32>> {
    bakeoff_stream::data::exact(bin, qs, map, crate::arms::is_l2())
}

/// `gen --pool P --queries Q --n N --ops M --seed S --out F`: the exact answers at checkpoint 0 (after the load) and after each tenth
/// of the stream, for the first NCK queries. Binary: for each of 11 checkpoints, NCK*K u32 ids.
pub fn gen_cmd(a: &Args) -> Res<()> {
    let (pool, queries, mix) = (a.req("pool"), a.req("queries"), a.req("mix"));
    write_truth(
        &TruthSpec {
            pool: &pool,
            queries: &queries,
            n: a.num("n", None),
            ops: a.num("ops", None),
            seed: a.num("seed", Some(1)),
            mix: &mix,
            l2: crate::arms::is_l2(),
        },
        &a.req("out"),
    )
}

/// `metriccheck --pool P --queries Q --n N`: on the first N vectors (not unit length), how far the exact cosine and exact L2 top-10 differ.
pub fn metriccheck_cmd(a: &Args) -> Res<()> {
    let n: usize = a.num("n", Some(3000));
    let bin = Bin::open(&a.req("pool"))?;
    let qs = read_queries(&a.req("queries"), NCK)?;
    let map: HashMap<u32, usize> = (0..n).map(|i| (i as u32 + 1, i)).collect();
    let norms: Vec<f32> = (0..n)
        .map(|i| {
            let v = bin.row(i);
            dot(&v, &v).sqrt()
        })
        .collect();
    let nq: Vec<f32> = qs.iter().map(|q| dot(q, q).sqrt()).collect();
    let cos = exact(&bin, &qs, &map); // the metric is a global: switch it and run again
    crate::arms::L2.store(true, std::sync::atomic::Ordering::Relaxed);
    let l2 = exact(&bin, &qs, &map);
    let (mut same_set, mut overlap, mut same_top1) = (0, 0.0, 0);
    for (c, l) in cos.iter().zip(&l2) {
        if c.iter().all(|x| l.contains(x)) {
            same_set += 1;
        }
        overlap += c.iter().filter(|x| l.contains(x)).count() as f64 / K as f64;
        if c[0] == l[0] {
            same_top1 += 1;
        }
    }
    println!(
        "METRICCHECK n={n} vector norms {:.2}..{:.2}, query norms {:.2}..{:.2}",
        norms.iter().cloned().fold(f32::MAX, f32::min),
        norms.iter().cloned().fold(0.0, f32::max),
        nq.iter().cloned().fold(f32::MAX, f32::min),
        nq.iter().cloned().fold(0.0, f32::max)
    );
    println!(
        "METRICCHECK {} queries: identical top-10 set for {same_set}, same top-1 for {same_top1}, mean overlap of the top-10 {:.3}",
        cos.len(),
        overlap / cos.len() as f64
    );
    Ok(())
}
