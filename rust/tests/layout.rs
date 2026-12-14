//! The compact layout and the AUTO choice (phase 5b of docs/RUST-PARITY.md, issue #449). Under `vectorStorage AUTO` a tier with a directory holds
//! its segments as fp32 on the heap while the rows and one more build fit in the memory budget, and compact (SQ8 codes on the heap, fp32
//! mapped) when they do not. A segment in the other layout is changed without a graph build, and a merge that would be refused in fp32
//! is built compact instead.

#![cfg(not(any(loom, shuttle)))]

use tiervec::{Config, Error, Metric, Scratch, SearchParams, SumOrder, TieredIndex, VectorStorage};

const DIM: usize = 12;

fn vector(seed: i64, id: i64) -> Vec<f32> {
    fn mix(z: u64) -> u64 {
        let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    let mut state = ((seed as u64) << 32).wrapping_add(id as u64);
    (0..DIM)
        .map(|_| {
            state = mix(state);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

fn config(storage: VectorStorage) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.build_threads = 1;
    c.small_limit = 0;
    c.max_segments = 2;
    c.merge_fan = 2;
    c.vector_storage = storage;
    c
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("tiervec-layout-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// a tier with a directory and `rounds` sealed segments of `rows` rows each
fn tier(
    name: &str,
    storage: VectorStorage,
    rounds: i64,
    rows: i64,
) -> (TieredIndex, std::path::PathBuf) {
    let dir = temp(name);
    let t = TieredIndex::create_with(DIM, Metric::L2, config(storage), SumOrder::Scalar).unwrap();
    t.checkpoint(&dir).unwrap();
    for r in 0..rounds {
        for id in 0..rows {
            t.add(r * 10_000 + id, &vector(1, r * 10_000 + id)).unwrap();
        }
        t.seal_now().unwrap();
    }
    (t, dir)
}

fn top(t: &TieredIndex, id: i64) -> Vec<i64> {
    let mut s = Scratch::new();
    t.search(&vector(1, id), &SearchParams::new(5, 100), &mut s)
        .unwrap()
        .iter()
        .map(|h| h.id)
        .collect()
}

#[test]
fn a_tier_that_does_not_fit_in_fp32_builds_compact_and_one_that_fits_does_not() {
    // 3,000 rows in fp32 plus one build take about 3.4 MB: half of 20 MB holds them, half of 6 MB does not
    for (budget, compact) in [(20_000_000u64, false), (6_000_000, true)] {
        let dir = temp("choice");
        let t = TieredIndex::create_with(
            DIM,
            Metric::L2,
            config(VectorStorage::Auto),
            SumOrder::Scalar,
        )
        .unwrap();
        t.set_memory_budget(budget);
        for id in 0..3000 {
            t.add(id, &vector(1, id)).unwrap();
        }
        assert!(!t.is_compact(), "without a directory nothing can be mapped");
        t.checkpoint(&dir).unwrap();
        assert_eq!(t.is_compact(), compact, "budget {budget}");
        t.seal_now().unwrap();
        assert_eq!(t.segments_mapped(), [compact], "budget {budget}");
        assert_eq!(top(&t, 17)[0], 17);
        t.close();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_segment_changes_its_layout_without_a_graph_build_and_keeps_its_hidden_rows() {
    let (t, dir) = tier("relayout", VectorStorage::Auto, 3, 800);
    assert_eq!(t.segments_mapped(), [false, false, false]);
    let held = t.bytes_held();
    assert!(t.delete(5).unwrap() && t.delete(10_007).unwrap());
    let before: Vec<Vec<i64>> = [3, 10_100, 20_500].iter().map(|&i| top(&t, i)).collect();
    assert!(!t.relayout_now().unwrap(), "no budget, no change");
    t.set_memory_budget(3_000_000);
    let mut changed = 0;
    while t.relayout_now().unwrap() {
        changed += 1;
    }
    assert_eq!((changed, t.segments_mapped()), (3, vec![true; 3]));
    assert!(t.bytes_held() < held, "{} against {held}", t.bytes_held());
    for (i, id) in [3, 10_100, 20_500].iter().enumerate() {
        assert_eq!(top(&t, *id)[0], before[i][0], "the query of row {id}");
    }
    assert!(!top(&t, 5).contains(&5) && !top(&t, 10_007).contains(&10_007));
    // the directory that it writes opens as it is
    t.checkpoint(&dir).unwrap();
    // and back: the rows fit again
    t.set_memory_budget(u64::MAX);
    while t.relayout_now().unwrap() {}
    assert_eq!(t.segments_mapped(), [false, false, false]);
    assert_eq!(top(&t, 3)[0], 3);
    assert!(!top(&t, 5).contains(&5));
    t.checkpoint(&dir).unwrap();
    let held_back = t.bytes_held();
    t.close();
    let reopened =
        TieredIndex::open_with(&dir, config(VectorStorage::Auto), SumOrder::Scalar).unwrap();
    // graph.sq8 is false: the files of the segments that came back from the compact layout still hold codes, and the open drops them (#461)
    assert_eq!(reopened.bytes_held(), held_back, "no codes are held");
    assert_eq!(reopened.len(), 3 * 800 - 2);
    assert_eq!(top(&reopened, 20_500)[0], 20_500);
    // a checkpoint of that tier into a new directory writes segments whose files are as long as their manifest says
    let elsewhere = temp("relayout-elsewhere");
    reopened.checkpoint(&elsewhere).unwrap(); // the tier moves to the new directory
    let held = reopened.len();
    reopened.close();
    let again =
        TieredIndex::open_with(&elsewhere, config(VectorStorage::Auto), SumOrder::Scalar).unwrap();
    assert_eq!(again.len(), held);
    assert_eq!(top(&again, 20_500)[0], 20_500);
    again.close();
    let _ = std::fs::remove_dir_all(&elsewhere);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_fp16_segment_is_converted_to_compact_once_and_not_again() {
    // the fp16 copy is never mapped: the conversion makes the codes, and a converted segment is in the compact layout (#568)
    let dir = temp("relayout-fp16");
    let mut c = config(VectorStorage::Auto);
    c.graph.fp16 = true;
    let t = TieredIndex::create_with(DIM, Metric::L2, c, SumOrder::Scalar).unwrap();
    t.checkpoint(&dir).unwrap();
    for r in 0..3 {
        for id in 0..800 {
            t.add(r * 10_000 + id, &vector(1, r * 10_000 + id)).unwrap();
        }
        t.seal_now().unwrap();
    }
    assert!(!t.relayout_now().unwrap(), "no budget, no change");
    t.set_memory_budget(3_000_000);
    let mut changed = 0;
    while t.relayout_now().unwrap() {
        changed += 1;
        assert!(changed <= 3, "the same segment is changed again and again");
    }
    assert_eq!(changed, 3);
    assert!(
        !t.relayout_now().unwrap(),
        "the converted segments are compact"
    );
    assert_eq!(top(&t, 3)[0], 3);
}

#[test]
fn an_fp32_segment_with_codes_is_converted_once_under_an_fp16_configuration() {
    // the rule comes from the precision that the segment records, not from the configuration (#568)
    let dir = temp("relayout-fp32-under-fp16");
    let mut old = config(VectorStorage::Auto);
    old.graph.sq8 = true;
    let t = TieredIndex::create_with(DIM, Metric::L2, old.clone(), SumOrder::Scalar).unwrap();
    t.checkpoint(&dir).unwrap();
    for r in 0..3 {
        for id in 0..800 {
            t.add(r * 10_000 + id, &vector(1, r * 10_000 + id)).unwrap();
        }
        t.seal_now().unwrap();
    }
    t.checkpoint(&dir).unwrap();
    t.close();
    let mut c = old;
    c.graph.fp16 = true;
    let t = TieredIndex::open_with(&dir, c, SumOrder::Scalar).unwrap();
    assert_eq!(t.segments_mapped(), [false, false, false]);
    t.set_memory_budget(3_000_000);
    let mut changed = 0;
    while t.relayout_now().unwrap() {
        changed += 1;
        assert!(changed <= 3, "the same segment is changed again and again");
    }
    assert_eq!((changed, t.segments_mapped()), (3, vec![true; 3]));
    assert!(!t.relayout_now().unwrap());
    assert_eq!(top(&t, 3)[0], 3);
}

#[test]
fn a_merge_falls_back_to_compact_before_it_is_refused() {
    let (t, dir) = tier("fallback", VectorStorage::Auto, 3, 600);
    // the smallest layout of 1,800 rows needs about 1.3 MB: 100 KB is refused, 1.5 MB builds compact
    t.set_memory_budget(100_000);
    match t.merge_now() {
        Err(Error::BuildRefused { needed, room, .. }) => assert!(needed > room && room == 100_000),
        other => panic!("{other:?}"),
    }
    assert!(!t.merge_if_due().unwrap(), "a due merge waits");
    assert_eq!(t.segment_count(), 3);
    t.set_memory_budget(1_500_000);
    assert!(t.merge_now().unwrap());
    assert_eq!((t.segment_count(), t.segments_mapped()), (1, vec![true]));
    assert!(t.bytes_held() <= 1_500_000, "{}", t.bytes_held());
    assert_eq!(top(&t, 10_050)[0], 10_050);
    // a seal is never refused for memory under AUTO: it frees memory
    t.set_memory_budget(1);
    t.add(99_999, &vector(1, 99_999)).unwrap();
    assert!(t.seal_now().unwrap());
    t.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_compact_beam_is_the_beam_of_the_search_when_it_names_none() {
    let mut cfg = config(VectorStorage::Mapped);
    cfg.graph.sq8 = true;
    cfg.compact_ef_search = 40;
    let dir = temp("beam");
    let t = TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap();
    t.checkpoint(&dir).unwrap();
    for id in 0..1500 {
        t.add(id, &vector(1, id)).unwrap();
    }
    t.seal_now().unwrap();
    let q = vector(2, 3);
    let mut s = Scratch::new();
    let named = |p: SearchParams<'_>, s: &mut Scratch| t.search(&q, &p, s).unwrap();
    let same_beam = named(SearchParams::new(10, 40), &mut s);
    assert_eq!(
        same_beam,
        named(SearchParams::new(10, 40).compact_ef(40), &mut s)
    );
    // a larger beam on the codes rescores more rows: the answer is at least as good as the exact one at the top
    let wide = named(SearchParams::new(10, 40).compact_ef(1500), &mut s);
    let exact = named(SearchParams::new(10, 1500), &mut s);
    assert_eq!(wide, exact);
    // the default parameters carry `graph.efSearch` and `compactEfSearch` of the settings: 200 and 40 here, which answer as the named ones
    let by_default = named(t.default_params(10), &mut s);
    assert_eq!(
        by_default,
        named(SearchParams::new(10, 200).compact_ef(40), &mut s)
    );
    t.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_segment_that_turns_compact_is_the_file_that_a_compact_build_writes() {
    // the same rows and one build thread give the same graph; the codes that `relayout_now` makes are those of the build
    let seg_files = |dir: &std::path::Path| -> Vec<Vec<u8>> {
        let mut v: Vec<Vec<u8>> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "tvs"))
            .map(|p| std::fs::read(p).unwrap())
            .collect();
        v.sort();
        v
    };
    let (auto, da) = tier("same-auto", VectorStorage::Auto, 1, 500);
    auto.set_memory_budget(1_000_000);
    assert!(auto.relayout_now().unwrap());
    auto.checkpoint(&da).unwrap();
    let mut cfg = config(VectorStorage::Mapped);
    cfg.graph.sq8 = true;
    let db = temp("same-built");
    let built = TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap();
    built.checkpoint(&db).unwrap();
    for id in 0..500 {
        built.add(id, &vector(1, id)).unwrap();
    }
    built.seal_now().unwrap();
    built.checkpoint(&db).unwrap();
    let (a, b) = (seg_files(&da), seg_files(&db));
    assert_eq!((a.len(), b.len()), (1, 1));
    assert!(a == b, "the relaid out file is not the built one");
    for (t, d) in [(auto, da), (built, db)] {
        t.close();
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn a_due_merge_of_a_mapped_build_counts_the_file_image_it_holds_beside_the_build() {
    // 3 segments of 600 rows in the compact layout (dimension 12, 1,800 rows). The least budget at which a due merge runs, above the bytes held,
    // was about 1.13 million before the image of the file was counted and is about 1.4 million with it (#466): the image is at least the fp32 vectors (86,400)
    // and the arrays of the build (about 320,000). A bound in between catches a regression to the old estimate.
    let (t, dir) = tier("image", VectorStorage::Auto, 3, 600);
    let held = t.bytes_held();
    t.close();
    let _ = std::fs::remove_dir_all(&dir);
    let runs = |budget: u64| {
        let (t, dir) = tier("image-run", VectorStorage::Auto, 3, 600);
        t.set_memory_budget(budget);
        let compact = t.is_compact();
        let ran = t.merge_if_due().unwrap();
        t.close();
        let _ = std::fs::remove_dir_all(&dir);
        (compact, ran)
    };
    let (mut lo, mut hi) = (held, held + 2_500_000);
    assert_eq!(runs(hi), (true, true));
    while hi - lo > 4096 {
        let mid = (lo + hi) / 2;
        let (compact, ran) = runs(mid);
        assert!(compact, "the tier is compact at {mid}");
        if ran {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    assert!(
        hi - held > 1_300_000,
        "a due merge ran with {} above the bytes held: the image of its file is not counted",
        hi - held
    );
}
