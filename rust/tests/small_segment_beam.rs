//! `SearchParams::small_segment_beam` (on by default): on it narrows the walk of the smaller segments of codes alone only.
use tiervec::{Config, IdVector, Metric, Scratch, SearchParams, TieredIndex};

const DIM: usize = 32;

fn vector(i: u64) -> Vec<f32> {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..DIM)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % 2001) as f32 / 1000.0 - 1.0
        })
        .collect()
}

fn run(t: &TieredIndex, on: bool) -> (Vec<Vec<i64>>, u64) {
    run_at(t, on, 240)
}

fn run_at(t: &TieredIndex, on: bool, ef: usize) -> (Vec<Vec<i64>>, u64) {
    let mut s = Scratch::new();
    let params = SearchParams::new(10, ef)
        .compact_ef(ef)
        .small_segment_beam(on);
    let hits = (0..50)
        .map(|q| {
            let hits = t.search(&vector(1_000_000 + q), &params, &mut s).unwrap();
            hits.iter().map(|h| h.id).collect()
        })
        .collect();
    (hits, s.distance_work())
}

#[test]
fn narrows_only_the_smaller_segments() {
    let mut map: Vec<(&str, String)> = Config::default().to_map();
    for (k, v) in &mut map {
        if ["graph.sq8", "graph.sq8Only"].contains(k) {
            *v = "true".into();
        }
        if *k == "tailLimit" {
            *v = "1000000".into();
        }
        if *k == "tailAgeMs" {
            *v = "0".into();
        }
    }
    let cfg = Config::from_map(map).unwrap();
    let t = TieredIndex::create(DIM, Metric::Cosine, cfg.clone()).unwrap();
    t.rebuild_from((0..6000).map(|i| IdVector {
        id: i,
        v: vector(i as u64),
    }))
    .unwrap();
    assert_eq!(
        run(&t, true),
        run(&t, false),
        "one segment: nothing changes"
    );

    for i in 6000..7500 {
        t.add(i, &vector(i as u64)).unwrap();
    }
    assert!(t.seal_now().unwrap());
    let (off, on) = (run(&t, false), run(&t, true));
    assert!(on.1 < off.1, "distances: {} and {}", on.1, off.1);
    let kept: usize = off
        .0
        .iter()
        .zip(&on.0)
        .map(|(a, b)| a.iter().filter(|id| b.contains(id)).count())
        .sum();
    assert!(kept * 100 >= 50 * 10 * 95, "{kept} of 500");

    assert_eq!(
        run_at(&t, true, 128),
        run_at(&t, false, 128),
        "a beam of 128 or less is not narrowed"
    );

    // a filter keeps the full beams
    let filtered = |on: bool| {
        let mut s = Scratch::new();
        let newest = |id: i64| id >= 6000;
        let params = SearchParams::new(10, 240)
            .compact_ef(240)
            .filter(&newest)
            .small_segment_beam(on);
        let hits = t.search(&vector(1_000_000), &params, &mut s).unwrap();
        (
            hits.iter().map(|h| h.id).collect::<Vec<_>>(),
            s.distance_work(),
        )
    };
    assert_eq!(filtered(true), filtered(false));

    // a view answers as of its version, also after later deletes in either segment
    let view = t.view().unwrap();
    let held = || {
        let mut s = Scratch::new();
        let params = SearchParams::new(10, 240)
            .compact_ef(240)
            .small_segment_beam(true);
        let hits = view.search(&vector(1_000_000), &params, &mut s).unwrap();
        (
            hits.iter().map(|h| h.id).collect::<Vec<_>>(),
            s.distance_work(),
        )
    };
    let before = held();
    for id in (6000..7500).chain(0..3000).step_by(2) {
        t.delete(id).unwrap();
    }
    assert_eq!(held(), before);

    // deletes, an update, and a reopened copy
    let gone: Vec<i64> = on.0.iter().filter_map(|h| h.first().copied()).collect();
    for &id in &gone {
        t.delete(id).unwrap();
    }
    t.add(3, &vector(2_000_000)).unwrap();
    let dir = std::env::temp_dir().join(format!("tiervec-small-beam-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    t.checkpoint(&dir).unwrap();
    let after = run(&t, true).0;
    drop(t);
    let t = TieredIndex::open(&dir, cfg).unwrap();
    for hits in after.iter().chain(&run(&t, true).0) {
        assert_eq!(hits.len(), 10);
        assert!(hits.iter().all(|id| *id == 3 || !gone.contains(id)));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
