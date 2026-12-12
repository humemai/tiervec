//! The parallel graph build (row `graph-build-parallel` of docs/RUST-PARITY.md, issue #418): a seal with `build_threads` above 1 inserts ranges
//! of rows on several threads, as `insertAll` of Java does. Its graph depends on the schedule, so it is checked as docs/CONFORMANCE.md says
//! ("Graphs that no build reproduces"): by recall against the exact top-k, which must reach that of the build with one thread.

#![cfg(not(any(loom, shuttle)))]

use tiervec::{Config, Metric, Scratch, SearchParams, SumOrder, TieredIndex};

const DIM: usize = 16;
const K: usize = 10;
const EF: usize = 100;

/// splitmix64 as a float in [-1, 1)
fn vector(id: i64) -> Vec<f32> {
    let mut z = (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5555;
    (0..DIM)
        .map(|_| {
            z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = z;
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            x ^= x >> 31;
            ((x >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

fn l2(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum()
}

/// a tier that holds `n` rows in one sealed segment, built with `threads` build threads
fn sealed(n: i64, threads: u32) -> TieredIndex {
    sealed_with(n, threads, 0)
}

/// the same with `draws` for `graph.outsideDraws`
fn sealed_with(n: i64, threads: u32, draws: u32) -> TieredIndex {
    let mut c = Config::defaults();
    c.tail_limit = 1_000_000;
    c.graph.m = 12;
    c.graph.ef_construction = 80;
    c.build_threads = threads;
    c.graph.outside_draws = draws;
    let t = TieredIndex::create_with(DIM, Metric::L2, c, SumOrder::Scalar).unwrap();
    for id in 0..n {
        t.add(id, &vector(id)).unwrap();
    }
    assert!(t.seal_now().unwrap());
    assert_eq!(t.segment_count(), 1);
    t
}

/// recall at 10 of `queries` searches (ef 100) against the exact top 10 of the first `n` rows
fn recall(t: &TieredIndex, n: i64, queries: i64) -> f64 {
    let mut scratch = Scratch::new();
    let mut found = 0usize;
    for q in 0..queries {
        let query = vector(1_000_000 + q);
        let mut exact: Vec<(f32, i64)> = (0..n).map(|id| (l2(&query, &vector(id)), id)).collect();
        exact.sort_by(|a, b| a.0.total_cmp(&b.0));
        let top: Vec<i64> = exact[..K].iter().map(|e| e.1).collect();
        let hits = t
            .search(&query, &SearchParams::new(K, EF), &mut scratch)
            .unwrap();
        found += hits.iter().filter(|h| top.contains(&h.id)).count();
    }
    found as f64 / (queries as usize * K) as f64
}

#[test]
fn a_build_with_several_threads_reaches_the_recall_of_one_thread() {
    // 3000 rows: min(4, 3000 / 256 + 1) = 4 ranges of 750 rows
    let (n, queries) = (3000, 60);
    let single = recall(&sealed(n, 1), n, queries);
    assert!(
        single >= 0.9,
        "the build with one thread has recall {single}"
    );
    // a parallel graph is not reproducible: three builds, three schedules
    for run in 0..3 {
        let parallel = recall(&sealed(n, 4), n, queries);
        assert!(
            parallel >= single - 0.02 && parallel >= 0.9,
            "run {run}: recall {parallel} with 4 threads, {single} with 1"
        );
    }
}

#[test]
fn a_build_with_one_thread_is_the_same_graph_every_time() {
    // the order of the rows is the order of the inserts: nothing depends on a schedule (the reason that the golden files can hold such a graph)
    let n = 600;
    let (a, b) = (sealed(n, 1), sealed(n, 1));
    let mut scratch = Scratch::new();
    for q in 0..20 {
        let query = vector(2_000_000 + q);
        let p = SearchParams::new(K, 40);
        let ha = a.search(&query, &p, &mut scratch).unwrap();
        let hb = b.search(&query, &p, &mut scratch).unwrap();
        let key = |h: &[tiervec::Hit]| -> Vec<(i64, u32)> {
            h.iter().map(|h| (h.id, h.score.to_bits())).collect()
        };
        assert_eq!(key(&ha), key(&hb));
    }
}

#[test]
fn every_row_of_a_parallel_build_is_found_by_its_own_vector() {
    // a row that no list leads to would be missed here (the repair of orphans runs after the inserts)
    let n = 1200;
    let t = sealed(n, 3);
    let mut scratch = Scratch::new();
    let missed = (0..n)
        .filter(|&id| {
            let hits = t
                .search(&vector(id), &SearchParams::new(1, EF), &mut scratch)
                .unwrap();
            hits.first().map(|h| h.id) != Some(id)
        })
        .count();
    assert_eq!(missed, 0, "rows that their own vector does not find");
}

#[test]
fn a_parallel_build_with_the_outside_slot_reaches_the_recall_of_one_thread_and_finds_every_row() {
    // the draw takes the next number of one counter on every thread and the entry of a row is written under its lock, so the build with
    // several threads must give a sound graph: the recall of the build with one thread, and no row that its own vector misses
    let (n, queries) = (3000, 60);
    let single = recall(&sealed_with(n, 1, 3), n, queries);
    assert!(single >= 0.9, "one thread, 3 draws: recall {single}");
    for run in 0..3 {
        let t = sealed_with(n, 4, 3);
        let parallel = recall(&t, n, queries);
        assert!(
            parallel >= single - 0.02 && parallel >= 0.9,
            "run {run}: recall {parallel} with 4 threads and 3 draws, {single} with 1"
        );
        let mut scratch = Scratch::new();
        let missed = (0..n)
            .filter(|&id| {
                let hits = t
                    .search(&vector(id), &SearchParams::new(1, EF), &mut scratch)
                    .unwrap();
                hits.first().map(|h| h.id) != Some(id)
            })
            .count();
        assert_eq!(missed, 0, "run {run}: rows that their own vector misses");
    }
}
