//! `graph.flat` (tiervec#752): a graph without upper layers whose entry is the row nearest to the mean.

use tiervec::{Config, Error, IdVector, MergeMode, Metric, Scratch, Segment, TieredIndex};

const DIM: usize = 16;

fn vector(id: i64) -> Vec<f32> {
    let mut state = (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..DIM)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 24) as f32
        })
        .collect()
}

fn config(flat: bool, codes_only: bool) -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.m = 8;
    cfg.graph.flat = flat;
    cfg.graph.sq8 = codes_only;
    cfg.graph.sq8_only = codes_only;
    cfg.merge_mode = MergeMode::Insert;
    cfg.max_segments = 2;
    cfg.build_threads = 1;
    cfg.tail_limit = 100_000;
    cfg.tail_age_ms = 0;
    cfg
}

/// how many of the ids are found by a search for their own vector
fn found(t: &TieredIndex, ids: impl Iterator<Item = i64>) -> (usize, usize) {
    let mut s = Scratch::new();
    let params = t.default_params(10);
    let (mut hit, mut all) = (0, 0);
    for id in ids {
        let hits = t.search(&vector(id), &params, &mut s).unwrap();
        hit += usize::from(hits.iter().any(|h| h.id == id));
        all += 1;
    }
    (hit, all)
}

/// a flat index lives through a build, merges by insertion that drop deleted rows (the entry among them), small segments, and a reopen
#[test]
fn a_flat_graph_keeps_its_form_and_finds_its_rows() {
    for codes_only in [false, true] {
        let t = TieredIndex::create(DIM, Metric::Cosine, config(true, codes_only)).unwrap();
        t.rebuild_from((0..2000).map(|id| IdVector { id, v: vector(id) }))
            .unwrap();
        let mut next = 2000;
        let mut dead = 0;
        for _ in 0..4 {
            for id in dead..dead + 400 {
                assert!(t.delete(id).unwrap());
            }
            dead += 400;
            for _ in 0..400 {
                t.add(next, &vector(next)).unwrap();
                next += 1;
            }
            assert!(t.seal_now().unwrap());
            assert!(t.merge_now().unwrap());
        }
        // a sealed segment of three rows beside the large one
        for _ in 0..3 {
            t.add(next, &vector(next)).unwrap();
            next += 1;
        }
        assert!(t.seal_now().unwrap());
        let (hit, all) = found(&t, dead..next);
        assert!(
            hit * 100 >= all * 98,
            "codes_only {codes_only}: {hit}/{all}"
        );

        let dir =
            std::env::temp_dir().join(format!("tiervec-flat-{}-{codes_only}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        t.checkpoint(&dir).unwrap();
        drop(t);
        // the files record the form, and the fingerprint names it
        let segments: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "tvs"))
            .collect();
        assert!(!segments.is_empty());
        for path in segments {
            let seg = Segment::load(&path).unwrap();
            assert!(seg.info().flat && seg.info().max_level == 0, "{path:?}");
        }
        let print = |flat| {
            let c = config(flat, codes_only);
            c.fingerprint(DIM, Metric::Cosine).unwrap().text
        };
        assert!(print(true).contains(";graph.flat=true"));
        assert!(!print(false).contains("flat"));
        // the other form is refused, not mixed in
        let other = TieredIndex::open(&dir, config(false, codes_only));
        assert!(matches!(other, Err(Error::Mismatch(_))));
        let t = TieredIndex::open(&dir, config(true, codes_only)).unwrap();
        let (hit, all) = found(&t, dead..next);
        assert!(hit * 100 >= all * 98, "reopened: {hit}/{all}");
        // every hidden row is left out, and a filtered search answers from the flat graph
        let mut s = Scratch::new();
        let even = |id: i64| id % 2 == 0;
        let params = t.default_params(10).filter(&even).scan_below(0.0);
        for id in (dead..next).filter(|id| id % 2 == 0).step_by(37) {
            let hits = t.search(&vector(id), &params, &mut s).unwrap();
            assert!(hits.iter().all(|h| even(h.id) && h.id >= dead));
            assert!(hits.iter().any(|h| h.id == id), "{id}");
        }
        drop(t);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
