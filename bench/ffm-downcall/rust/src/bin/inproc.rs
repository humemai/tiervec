//! The in-process baseline (issue #649, case d): the same searches and the same rerank as the Java harness, called as Rust functions, so
//! the difference to the Java numbers is the cost of the boundary. Prints JSON lines of the same shape as the Java harness.
//!
//! `inproc ROWS [SEARCH_ITERS]`

use std::hint::black_box;
use std::time::Instant;

use ffmshim::{ffm_empty, gen_floats, rerank};
use tiervec::{FlatIndex, Metric, Quant, Sq8Kernel, SumOrder};

const DIM: usize = 768;
const K: usize = 10;

fn report(case: &str, mut ns: Vec<u64>, per: usize) {
    ns.sort_unstable();
    let med = ns[ns.len() / 2] as f64 / per as f64;
    let p99 = ns[(ns.len() * 99 / 100).min(ns.len() - 1)] as f64 / per as f64;
    println!(
        "{{\"harness\":\"rust-inproc\",\"case\":\"{case}\",\"samples\":{},\"per_sample_calls\":{per},\"median_ns\":{med:.1},\"p99_ns\":{p99:.1}}}",
        ns.len()
    );
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let rows: usize = a.get(1).map_or(1_000_000, |s| s.parse().unwrap());
    let iters: usize = a.get(2).map_or(300, |s| s.parse().unwrap());
    let mut v = vec![0f32; DIM];
    let idx = FlatIndex::with_options(
        DIM,
        Metric::Cosine,
        Quant::Sq8,
        0,
        Sq8Kernel::F8x4,
        SumOrder::jvm_default(),
    )
    .unwrap();
    for i in 0..rows {
        gen_floats(i as u64, &mut v);
        idx.add(i as i64, &v).unwrap();
    }
    let nq = 64;
    let mut qs = vec![0f32; nq * DIM];
    for q in 0..nq {
        gen_floats(1_000_000_000 + q as u64, &mut qs[q * DIM..(q + 1) * DIM]);
    }

    // empty call, batches of 1000
    let mut s = Vec::new();
    for r in 0..2100 {
        let t = Instant::now();
        for _ in 0..1000 {
            black_box(ffm_empty());
        }
        if r >= 100 {
            s.push(t.elapsed().as_nanos() as u64);
        }
    }
    report("empty", s, 1000);

    // search
    let mut s = Vec::new();
    for r in 0..(30 + iters) {
        let q = &qs[(r % nq) * DIM..(r % nq + 1) * DIM];
        let t = Instant::now();
        let h = idx.search(black_box(q), K, None).unwrap();
        let e = t.elapsed().as_nanos() as u64;
        black_box(h);
        if r >= 30 {
            s.push(e);
        }
    }
    report("search_flat_sq8", s, 1);

    // rerank of 100 vectors
    let mut batch = vec![0f32; 100 * DIM];
    for i in 0..100 {
        gen_floats(7_000_000 + i as u64, &mut batch[i * DIM..(i + 1) * DIM]);
    }
    let (mut ids, mut sc) = ([0i64; K], [0f32; K]);
    let mut s = Vec::new();
    for r in 0..(2000 + 20000) {
        let q = &qs[(r % nq) * DIM..(r % nq + 1) * DIM];
        let t = Instant::now();
        black_box(rerank(
            black_box(q),
            black_box(&batch),
            DIM,
            &mut ids,
            &mut sc,
        ));
        let e = t.elapsed().as_nanos() as u64;
        if r >= 2000 {
            s.push(e);
        }
    }
    report("rerank_100x768", s, 1);
}
