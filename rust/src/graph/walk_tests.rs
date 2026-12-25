//! The research switches of the walk (issue #752): what must not change the answers does not, and no walk returns a deleted row.

use super::walk::{Marked, Seen};
use crate::{Config, IdVector, Metric, Scratch, TieredIndex, Walk};

fn row(id: i64, dim: usize) -> Vec<f32> {
    let mut x = (id as u64 + 3).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (0..dim)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 40) as f32 / (1u64 << 24) as f32 - 0.5
        })
        .collect()
}

#[test]
fn the_seen_set_knows_what_it_was_given_as_it_grows() {
    let mut seen = Seen::default();
    for round in 0..2 {
        seen.clear();
        for x in 0..50_000u32 {
            assert!(seen.insert(x * 7 + round), "{x}");
        }
        for x in 0..50_000u32 {
            assert!(!seen.insert(x * 7 + round), "{x}");
        }
    }
}

#[test]
fn the_marked_list_stops_at_the_cap_of_passing_rows() {
    let mut m = Marked::default();
    m.clear(2);
    m.insert(5.0, 5, false);
    m.insert(3.0, 3, true);
    m.insert(9.0, 9, true);
    // behind the second passing row: never taken
    m.insert(9.5, 10, false);
    m.insert(1.0, 1, false);
    m.insert(2.0, 2, true);
    // 9 has fallen out, and 5 behind the new second passing row with it
    let mut popped = Vec::new();
    while let Some(x) = m.pop() {
        popped.push(x);
    }
    assert_eq!(popped, [1, 2, 3]);
    assert_eq!(m.passing().map(|x| x.1).collect::<Vec<_>>(), [2, 3]);
}

/// `n` rows of `dim`, every ninth one deleted
fn aged(dim: usize, n: i64) -> TieredIndex {
    let mut map: std::collections::BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, v) in [
        ("graph.sq8", "true"),
        ("graph.sq8Only", "true"),
        ("mergeMode", "GROW"),
        ("graph.flat", "true"),
        ("graph.prunedDegree", "28"),
        ("graph.efConstruction", "64"),
        ("graph.alpha", "1.1"),
        ("deadFraction", "0.5"),
        ("buildThreads", "1"),
    ] {
        map.insert(k.to_string(), v.to_string());
    }
    let t = TieredIndex::create(dim, Metric::Cosine, Config::from_map(map).unwrap()).unwrap();
    t.rebuild_from((0..n).map(|i| IdVector {
        id: i,
        v: row(i, dim),
    }))
    .unwrap();
    for i in (0..n).step_by(9) {
        t.delete(i).unwrap();
    }
    for i in (n..n + 300).filter(|i| i % 9 != 0) {
        t.add(i, &row(i, dim)).unwrap();
    }
    t
}

fn answers(t: &TieredIndex, dim: usize, walk: &str) -> Vec<(Vec<(i64, u32)>, u64)> {
    let mut s = Scratch::new();
    s.set_walk(Walk::parse(walk).unwrap());
    let params = t.default_params(10).compact_ef(60);
    (0..40)
        .map(|q| {
            let before = s.distance_work();
            let hits = t.search(&row(1_000_000 + q, dim), &params, &mut s).unwrap();
            assert_eq!(hits.len(), 10, "{walk}");
            assert!(hits.iter().all(|h| h.id % 9 != 0), "{walk}: a deleted row");
            (
                hits.iter().map(|h| (h.id, h.score.to_bits())).collect(),
                s.distance_work() - before,
            )
        })
        .collect()
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn switches_that_keep_the_order_keep_the_answers_and_the_others_return_no_deleted_row() {
    // 512: the walk on 1-bit records (MIN_ROWS is 2,000 in tests); 24: the walk on the 8-bit codes
    for (dim, n) in [(512, 2_500), (24, 3_000)] {
        let t = aged(dim, n);
        let base = answers(&t, dim, "");
        for walk in ["sorted", "hash", "early", "tail", "sorted,hash,early,tail"] {
            assert_eq!(answers(&t, dim, walk), base, "dim {dim}: {walk}");
        }
        // the recall against the exact answer of the live rows: another width walks another way, and must not find less
        let exact: Vec<Vec<i64>> = (0..40)
            .map(|q| {
                let unit = |v: Vec<f32>| -> Vec<f32> {
                    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                    v.iter().map(|x| x / len).collect()
                };
                let q = unit(row(1_000_000 + q, dim));
                let mut all: Vec<(f32, i64)> = (0..n + 300)
                    .filter(|i| i % 9 != 0)
                    .map(|i| {
                        let v = unit(row(i, dim));
                        (q.iter().zip(&v).map(|(a, b)| a * b).sum(), i)
                    })
                    .collect();
                all.sort_by(|a, b| b.0.total_cmp(&a.0));
                all.into_iter().take(10).map(|x| x.1).collect()
            })
            .collect();
        let found = |a: &[(Vec<(i64, u32)>, u64)]| -> usize {
            a.iter()
                .zip(&exact)
                .map(|(a, b)| a.0.iter().filter(|x| b.contains(&x.0)).count())
                .sum()
        };
        for walk in ["width=4", "width=4,sorted,early,hash", "width=200"] {
            let got = answers(&t, dim, walk);
            assert!(
                found(&got) + 8 >= found(&base),
                "dim {dim}: {walk}: {} against {}",
                found(&got),
                found(&base)
            );
            assert_eq!(answers(&t, dim, walk), got, "dim {dim}: {walk} repeats");
        }
    }
}
