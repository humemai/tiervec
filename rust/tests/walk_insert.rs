//! The research switches of the walk in the inserts of a growth (issue #752). Alone in its process: it sets the process default.

use std::collections::BTreeMap;

use tiervec::{Config, IdVector, Metric, Scratch, TieredIndex, Walk, set_walk_default};

const DIM: usize = 24;

fn row(id: i64) -> Vec<f32> {
    let mut x = (id as u64 + 3).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (0..DIM)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 40) as f32 / (1u64 << 24) as f32 - 0.5
        })
        .collect()
}

/// loads, deletes, and grows by two seals; what each new row and query then finds
fn run(walk: &str) -> Vec<Vec<i64>> {
    set_walk_default(Walk::parse(walk).unwrap());
    let mut map: BTreeMap<String, String> = Config::defaults()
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
    let t = TieredIndex::create(DIM, Metric::Cosine, Config::from_map(map).unwrap()).unwrap();
    t.rebuild_from((0..3_000).map(|i| IdVector { id: i, v: row(i) }))
        .unwrap();
    for i in (0..3_000).step_by(9) {
        t.delete(i).unwrap();
    }
    for seal in 0..2 {
        for i in 3_000 + seal * 400..3_400 + seal * 400 {
            t.add(i, &row(i)).unwrap();
        }
        t.seal_now().unwrap();
    }
    let mut s = Scratch::new();
    let params = t.default_params(10).compact_ef(80);
    let mut found = 0;
    let out: Vec<Vec<i64>> = (3_000..3_800)
        .map(|i| {
            let hits = t.search(&row(i), &params, &mut s).unwrap();
            assert!(
                hits.iter().all(|h| h.id >= 3_000 || h.id % 9 != 0),
                "{walk}: a deleted row"
            );
            found += usize::from(hits.first().is_some_and(|h| h.id == i));
            hits.iter().map(|h| h.id).collect()
        })
        .collect();
    assert!(found >= 792, "{walk}: {found} of 800 new rows found");
    set_walk_default(Walk::default());
    out
}

#[test]
fn a_growth_with_the_switches_links_every_row() {
    let base = run("");
    // these keep the order of the walk, so the graph is the same
    assert_eq!(run("sorted,hash,early"), base);
    let wide = run("iwidth=4,sorted,hash,early");
    assert_eq!(wide.len(), base.len());
}
