//! Issue #642: with an fp16 copy and codes a build holds codes and fp16 rows, not fp32. Its segments must be those of an `Sq8Sym` build that
//! holds the fp32 rows: every test here makes that second build from the same rows and compares the arrays bit for bit. RaBitQ codes of a
//! packed build are made from the fp16 rows (a merge already made them so, from the widened rows of its inputs).

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

use super::*;
use crate::build::{Built, Packed, graph_form, level_value, levels16, packed_params};
use crate::config::{BuildPrecision, MergeMode};
use crate::segment::{RabitqSeg, f16_to_f32, f32_to_f16};
use crate::sq8mean::{mean_of, quantize_about};
use crate::writer::StoredVectors;

const DIM: usize = 24;

#[derive(Clone, Copy, Debug)]
enum Codes {
    Sq8,
    Rabitq(u8),
    Both,
}

fn vec_of(serial: u64) -> Vec<f32> {
    let mut z = serial.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x55;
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

fn config(codes: Codes) -> Config {
    let mut c = Config::defaults();
    c.graph.fp16 = true;
    match codes {
        Codes::Sq8 => c.graph.sq8 = true,
        Codes::Rabitq(b) => c.graph.rabitq_bits = b,
        Codes::Both => {
            c.graph.sq8 = true;
            c.graph.rabitq_bits = 4;
        }
    }
    c.build_threads = 1;
    c.small_limit = 100;
    c.tail_limit = 1_000_000;
    c.tail_age_ms = 0;
    c.merge_trigger_ratio = 0.0;
    c.max_segments = 8;
    c
}

fn tier(metric: Metric, cfg: Config) -> TieredIndex {
    TieredIndex::create_with(DIM, metric, cfg, SumOrder::Scalar).unwrap()
}

/// the builder of today: `Sq8Sym` on a builder that holds the fp32 rows
fn fp32_builder(metric: Metric, cfg: &Config) -> (GraphBuilder, GraphParams) {
    let mut p = cfg.graph;
    p.sq8 = true;
    p.build_precision = Some(BuildPrecision::Sq8Sym);
    let b = GraphBuilder::new(DIM, metric, Kernel::of(SumOrder::Scalar), &p).unwrap();
    (b, p)
}

fn add(b: &mut GraphBuilder, rows: &[(i64, Vec<f32>)], stored: bool) {
    b.add_many(
        rows.len(),
        &|i| (rows[i].0, rows[i].1.as_slice()),
        stored,
        1,
        &mut Pace::new(),
        &|_, _| Ok(()),
    )
    .unwrap();
}

fn halves(v: &[f32]) -> Vec<u16> {
    v.iter().map(|&x| f32_to_f16(x)).collect()
}

/// the segment holds the graph, the codes and the fp16 rows of `want`, and RaBitQ codes of those fp16 rows
fn assert_segment(seg: &Segment, want: &Built, cfg: &Config, metric: Metric, what: &str) {
    assert_eq!(seg.ids, want.ids, "{what}: ids");
    assert_eq!(seg.level, want.level, "{what}: levels");
    assert_eq!(seg.off0, want.off0, "{what}: layer 0 offsets");
    assert_eq!(seg.edges0, want.edges0, "{what}: layer 0 edges");
    assert_eq!(seg.up_idx, want.up_idx, "{what}");
    assert_eq!(seg.up_off, want.up_off, "{what}");
    assert_eq!(seg.up_edges, want.up_edges, "{what}: upper edges");
    assert_eq!(seg.info().entry_row, want.entry_row, "{what}");
    let StoredVectors::Half(h) = seg.stored_vectors() else {
        panic!("{what}: no fp16 copy");
    };
    let want_half = halves(&want.vectors);
    assert!(h.to_vec(DIM) == want_half, "{what}: fp16 rows");
    match (&seg.sq8, cfg.graph.sq8) {
        (Some(q), true) => {
            let w = want.sq8.as_ref().unwrap();
            assert!(q.codes == w.codes, "{what}: codes");
            let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            assert_eq!(bits(&q.base), bits(&w.base), "{what}");
            assert_eq!(bits(&q.delta), bits(&w.delta), "{what}");
            assert_eq!(bits(&q.norm), bits(&w.norm), "{what}");
        }
        (None, false) => {}
        _ => panic!("{what}: the temporary codes must not be in the segment, the index's must"),
    }
    if cfg.graph.rabitq_bits != 0 {
        let wide: Vec<f32> = want_half.iter().map(|&w| f16_to_f32(w)).collect();
        let w = RabitqSeg::make(&wide, DIM, cfg.graph.rabitq_bits, metric).unwrap();
        let r = seg.rabitq.as_ref().unwrap();
        assert!(
            r.codes.code_bytes() == w.codes.code_bytes(),
            "{what}: RaBitQ codes"
        );
        let bits = |v: Vec<f32>| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(r.codes.factors()), bits(w.codes.factors()), "{what}");
    }
}

/// records with later duplicates of some ids
fn records(n: u64) -> Vec<IdVector> {
    let mut out: Vec<IdVector> = (0..n)
        .map(|i| IdVector {
            id: i as i64,
            v: vec_of(i),
        })
        .collect();
    out.extend((0..n / 7).map(|i| IdVector {
        id: (i * 7) as i64,
        v: vec_of(10_000 + i),
    }));
    out
}

/// the rows of a rebuild from `records`: one per id, in the order of first appearance, with the last vector, in stored form
fn rows_of(metric: Metric, records: &[IdVector]) -> Vec<(i64, Vec<f32>)> {
    let mut at = BTreeMap::new();
    let mut rows: Vec<(i64, Vec<f32>)> = Vec::new();
    for r in records {
        let v = stored_form(&Kernel::of(SumOrder::Scalar), metric, &r.v);
        let i = *at.entry(r.id).or_insert_with(|| {
            rows.push((r.id, Vec::new()));
            rows.len() - 1
        });
        rows[i].1 = v;
    }
    rows
}

const ALL: [Codes; 4] = [Codes::Sq8, Codes::Rabitq(4), Codes::Rabitq(1), Codes::Both];

#[test]
fn only_an_fp16_index_with_codes_is_packed_and_a_named_precision_keeps_its_meaning() {
    let p = config(Codes::Sq8).graph;
    for chosen in [None, Some(BuildPrecision::Sq8Sym)] {
        let got = packed_params(&GraphParams {
            build_precision: chosen,
            ..p
        })
        .unwrap();
        assert_eq!(got.build_precision, Some(BuildPrecision::Sq8Sym));
    }
    for named in [
        BuildPrecision::Fp32,
        BuildPrecision::Fp16,
        BuildPrecision::Sq8,
    ] {
        assert!(
            packed_params(&GraphParams {
                build_precision: Some(named),
                ..p
            })
            .is_none()
        );
    }
    assert!(packed_params(&GraphParams { fp16: false, ..p }).is_none());
    assert!(packed_params(&GraphParams { sq8: false, ..p }).is_none());
    assert!(packed_params(&config(Codes::Rabitq(2)).graph).unwrap().sq8);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_packed_builder_gives_the_graph_of_the_fp32_builder_with_replaces_and_deletes() {
    for metric in [Metric::L2, Metric::Cosine] {
        let cfg = config(Codes::Sq8);
        let rows: Vec<(i64, Vec<f32>)> = (0..600).map(|i| (i % 550, vec_of(i as u64))).collect();
        let (mut a, p) = fp32_builder(metric, &cfg);
        let mut b =
            GraphBuilder::new_packed(DIM, metric, Kernel::of(SumOrder::Scalar), &p).unwrap();
        add(&mut a, &rows, false);
        add(&mut b, &rows, false);
        let (a, b) = (a.finish(), b.finish());
        assert!(b.vectors.is_empty(), "a packed build holds no fp32 row");
        assert_eq!((&a.ids, &a.off0, &a.edges0), (&b.ids, &b.off0, &b.edges0));
        assert_eq!(b.half.to_vec(DIM), halves(&a.vectors));
        assert!(a.sq8.unwrap().codes == b.sq8.unwrap().codes);
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn rows_put_as_they_come_and_cut_into_parts_build_the_graph_of_add_many() {
    let cfg = config(Codes::Sq8);
    let (_, p) = fp32_builder(Metric::Cosine, &cfg);
    let rows: Vec<(i64, Vec<f32>)> = (0..500).map(|i| (i, vec_of(i as u64))).collect();
    let mut packed = Packed::default();
    for (i, r) in rows.iter().enumerate() {
        packed.put(i, &graph_form(Metric::Cosine, &vec_of(9_000 + i as u64)));
        packed.put(i, &graph_form(Metric::Cosine, &r.1)); // the newer vector of the row
    }
    // 500 rows in sets of 200: the last set is smaller
    let parts = packed.into_parts(200, DIM);
    assert_eq!(parts.len(), 3);
    let mut from = 0;
    for part in parts {
        let n = 500.min(from + 200) - from;
        let (mut a, _) = fp32_builder(Metric::Cosine, &cfg);
        add(&mut a, &rows[from..from + n], false);
        let mut b = GraphBuilder::new_packed(DIM, Metric::Cosine, Kernel::of(SumOrder::Scalar), &p)
            .unwrap();
        let ids: Vec<i64> = (from..from + n).map(|i| i as i64).collect();
        b.add_many_packed(&ids, part, 1, &mut Pace::new(), &|_, _| Ok(()))
            .unwrap();
        let (a, b) = (a.finish(), b.finish());
        assert_eq!(
            (&a.off0, &a.edges0, &a.level),
            (&b.off0, &b.edges0, &b.level)
        );
        assert_eq!(b.half.to_vec(DIM), halves(&a.vectors));
        from += n;
    }
    assert_eq!(from, 500);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_rebuild_and_a_seal_give_the_segments_of_an_fp32_held_build() {
    for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
        for codes in ALL {
            let cfg = config(codes);
            let what = format!("{metric:?} {codes:?}");
            // a rebuild, with later duplicates of some ids
            let recs = records(400);
            let t = tier(metric, cfg.clone());
            t.rebuild_from(recs.clone()).unwrap();
            let (mut b, _) = fp32_builder(metric, &cfg);
            add(&mut b, &rows_of(metric, &recs), false);
            let view = t.view().unwrap();
            assert_segment(
                view.segments()[0],
                &b.finish(),
                &cfg,
                metric,
                &format!("{what} rebuild"),
            );
            // a seal of a tail with a replace and a delete
            let t = tier(metric, cfg.clone());
            for i in 0..300 {
                t.add(i, &vec_of(i as u64)).unwrap();
            }
            t.add(7, &vec_of(777)).unwrap();
            t.delete(11).unwrap();
            t.seal_now().unwrap();
            let mut rows: Vec<IdVector> = (0..300)
                .filter(|&i| i != 7 && i != 11)
                .map(|i| IdVector {
                    id: i,
                    v: vec_of(i as u64),
                })
                .collect();
            rows.push(IdVector {
                id: 7,
                v: vec_of(777),
            });
            let (mut b, _) = fp32_builder(metric, &cfg);
            add(&mut b, &rows_of(metric, &rows), false);
            let view = t.view().unwrap();
            assert_segment(
                view.segments()[0],
                &b.finish(),
                &cfg,
                metric,
                &format!("{what} seal"),
            );
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_rebuild_above_the_segment_limit_and_below_the_small_limit() {
    let mut cfg = config(Codes::Sq8);
    cfg.max_segment_rows = 150;
    let recs = records(400);
    let t = tier(Metric::Cosine, cfg.clone());
    t.rebuild_from(recs.clone()).unwrap();
    let rows = rows_of(Metric::Cosine, &recs);
    let view = t.view().unwrap();
    assert_eq!(view.segments().len(), 3);
    for (seg, part) in view.segments().iter().zip(rows.chunks(150)) {
        let (mut b, _) = fp32_builder(Metric::Cosine, &cfg);
        add(&mut b, part, false);
        assert_segment(seg, &b.finish(), &cfg, Metric::Cosine, "piece");
    }
    // below small_limit the rows go to the exact tail as fp32, as before
    let t = tier(Metric::Cosine, cfg);
    t.rebuild_from(records(50)).unwrap();
    assert_eq!((t.segment_count(), t.len(), t.pending_tail()), (0, 50, 50));
    let hit = t
        .search(&vec_of(3), &SearchParams::new(1, 100), &mut Scratch::new())
        .unwrap();
    assert_eq!(hit[0].id, 3);
}

/// the visible rows of a segment as `(version, id, widened row)`
fn visible(part: &SealedPart) -> Vec<(i64, i64, Vec<f32>)> {
    let seg = &part.segment;
    let bits = part.hidden_bits();
    (0..part.rows())
        .filter(|&r| bits[r >> 6] >> (r & 63) & 1 == 0)
        .map(|r| {
            (
                seg.versions.as_ref().unwrap()[r],
                seg.ids[r],
                seg.row_vector(r).into_owned(),
            )
        })
        .collect()
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_merge_gives_the_segment_of_an_fp32_held_build_in_both_modes() {
    for metric in [Metric::L2, Metric::Cosine] {
        for codes in ALL {
            for mode in [MergeMode::Rebuild, MergeMode::Insert] {
                let mut cfg = config(codes);
                cfg.merge_mode = mode;
                let what = format!("{metric:?} {codes:?} {mode:?}");
                let t = tier(metric, cfg.clone());
                for i in 0..500 {
                    t.add(i, &vec_of(i as u64)).unwrap();
                }
                t.seal_now().unwrap();
                for i in 500..650 {
                    t.add(i, &vec_of(i as u64)).unwrap();
                }
                for i in (0..500).step_by(17) {
                    t.add(i, &vec_of(5_000 + i as u64)).unwrap(); // updates of rows of the large segment
                }
                for i in (3..500).step_by(23) {
                    t.delete(i).unwrap();
                }
                t.seal_now().unwrap();
                let parts = lock(&t.write).segs.clone();
                assert_eq!(parts.len(), 2, "{what}");
                let (mut b, p) = fp32_builder(metric, &cfg);
                let mut rows: Vec<(i64, i64, Vec<f32>)>;
                if mode == MergeMode::Insert {
                    let big = &parts[0];
                    // today's insert merge: the graph of the large segment with its codes, or codes made of its fp16 rows (RaBitQ alone)
                    b = if cfg.graph.sq8 {
                        GraphBuilder::from_segment(DIM, metric, t.kernel, &p, &big.segment, 0)
                            .unwrap()
                    } else {
                        let mut with_codes = Segment::from_image(
                            big.segment
                                .to_image_with(Some(&big.segment.quantized(false)), true),
                            Path::new("<test>"),
                            SumOrder::Scalar,
                        )
                        .unwrap();
                        with_codes.rabitq = None;
                        GraphBuilder::from_segment(DIM, metric, t.kernel, &p, &with_codes, 0)
                            .unwrap()
                    };
                    let bits = big.hidden_bits();
                    b.delete_rows(&bits);
                    warm_start(&mut b, big.rows(), &parts[1]);
                    rows = visible(&parts[1]);
                } else {
                    rows = parts.iter().flat_map(|p| visible(p)).collect();
                }
                rows.sort_by_key(|r| r.0);
                let rows: Vec<(i64, Vec<f32>)> = rows.into_iter().map(|r| (r.1, r.2)).collect();
                add(&mut b, &rows, true);
                assert!(t.merge_now().unwrap(), "{what}");
                let view = t.view().unwrap();
                assert_eq!(view.segments().len(), 1, "{what}");
                assert_eq!(view.segments()[0].info().n, t.len(), "{what}");
                assert_segment(view.segments()[0], &b.finish(), &cfg, metric, &what);
            }
        }
    }
}

/// what `build_inserted` does before it adds the rows of `small` (its visible ones, in version order) to a copy of a graph of `first` rows
fn warm_start(b: &mut GraphBuilder, first: usize, small: &SealedPart) {
    let bits = small.hidden_bits();
    let versions = small.segment.versions.as_ref().expect("versions");
    let mut rows: Vec<(i64, u64, super::SegmentRow<'_>)> = (0..small.rows())
        .filter(|&r| bits[r >> 6] >> (r & 63) & 1 == 0)
        .map(|r| {
            let row = super::SegmentRow(&small.segment, r);
            (small.segment.ids[r], versions[r] as u64, row)
        })
        .collect();
    rows.sort_by_key(|r| r.1);
    let (off, old) = super::old_neighbors(&rows, first);
    b.set_warm(off, old);
}

/// every live id is found by its own vector, and no deleted one is returned
fn assert_model(t: &TieredIndex, model: &BTreeMap<i64, u64>, gone: &[i64], what: &str) {
    assert_eq!(t.len(), model.len(), "{what}");
    let p = SearchParams::new(3, 300).compact_ef(300);
    let mut s = Scratch::new();
    let mut found = 0;
    for (&id, &serial) in model {
        let hits = t.search(&vec_of(serial), &p, &mut s).unwrap();
        assert!(
            hits.iter().all(|h| !gone.contains(&h.id)),
            "{what}: a deleted row"
        );
        found += usize::from(hits.iter().any(|h| h.id == id));
    }
    assert!(
        found * 100 >= model.len() * 97,
        "{what}: {found} of {}",
        model.len()
    );
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn deletes_and_updates_that_arrive_during_a_build_are_in_the_result() {
    for codes in [Codes::Sq8, Codes::Rabitq(4)] {
        for mode in [MergeMode::Rebuild, MergeMode::Insert] {
            let mut cfg = config(codes);
            cfg.merge_mode = mode;
            cfg.merge_rate_per_sec = 300; // the merge below then lasts longer than the writes beside it
            let what = format!("{codes:?} {mode:?}");
            let t = std::sync::Arc::new(tier(Metric::Cosine, cfg));
            let mut model: BTreeMap<i64, u64> = (0..300).map(|i| (i, i as u64)).collect();
            // during a rebuild: writes from inside the record iterator, recorded and applied at the swap
            let writer = std::sync::Arc::clone(&t);
            t.rebuild_from((0..300).map(move |i| {
                if i == 200 {
                    writer.delete(5).unwrap();
                    writer.add(9, &vec_of(9_009)).unwrap();
                    writer.add(1_000, &vec_of(1_000)).unwrap();
                }
                IdVector {
                    id: i,
                    v: vec_of(i as u64),
                }
            }))
            .unwrap();
            model.remove(&5);
            model.insert(9, 9_009);
            model.insert(1_000, 1_000);
            assert_model(&t, &model, &[5], &format!("{what} rebuild"));
            // during a seal: after the graph is built, before it is published
            for i in 300..450 {
                t.add(i, &vec_of(i as u64)).unwrap();
                model.insert(i, i as u64);
            }
            let (weak, once) = (std::sync::Arc::downgrade(&t), AtomicBool::new(false));
            let hook: SealHook = std::sync::Arc::new(move || {
                if !once.swap(true, Ordering::AcqRel) {
                    let t = weak.upgrade().unwrap();
                    t.delete(310).unwrap();
                    t.add(320, &vec_of(9_320)).unwrap();
                    t.delete(12).unwrap();
                }
            });
            t.set_seal_hooks(Some(hook), None);
            t.seal_now().unwrap();
            t.set_seal_hooks(None, None);
            model.remove(&310);
            model.remove(&12);
            model.insert(320, 9_320);
            assert_model(&t, &model, &[5, 310, 12], &format!("{what} seal"));
            t.seal_now().unwrap();
            // during a merge: writes on this thread while another one merges
            let segments = t.segment_count();
            let merger = std::sync::Arc::clone(&t);
            let merge = std::thread::spawn(move || merger.merge_now().unwrap());
            while t.maint.merge_reserved.load(Ordering::Acquire) == 0 {
                assert!(!merge.is_finished(), "{what}: the merge took no inputs");
                std::thread::yield_now(); // set once the merge has read which rows are hidden
            }
            let mut gone = vec![5, 310, 12];
            for i in 0..40i64 {
                let (del, upd) = (20 + i * 3, 21 + i * 3);
                t.delete(del).unwrap();
                t.add(upd, &vec_of(20_000 + upd as u64)).unwrap();
                model.remove(&del);
                model.insert(upd, 20_000 + upd as u64);
                gone.push(del);
            }
            assert_eq!(t.segment_count(), segments, "{what}: the merge ended first");
            assert!(merge.join().unwrap(), "{what}");
            assert_model(&t, &model, &gone, &format!("{what} merge"));
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "files and graphs")]
fn a_packed_index_reopens_and_answers_as_before() {
    for codes in ALL {
        for storage in [VectorStorage::Auto, VectorStorage::Mapped] {
            let mut cfg = config(codes);
            cfg.vector_storage = storage;
            cfg.merge_mode = MergeMode::Insert;
            let dir = std::env::temp_dir().join(format!(
                "tiervec-642-{}-{codes:?}-{storage:?}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            let t = tier(Metric::Cosine, cfg.clone());
            t.rebuild_from(records(400)).unwrap();
            t.checkpoint(&dir).unwrap();
            // seals and a merge with a directory: under MAPPED each segment is written and mapped as it is built
            for i in 400..520 {
                t.add(i, &vec_of(i as u64)).unwrap();
            }
            t.delete(8).unwrap();
            t.seal_now().unwrap();
            assert!(t.merge_now().unwrap());
            t.checkpoint(&dir).unwrap();
            let p = SearchParams::new(10, 200).compact_ef(200);
            let answers = |t: &TieredIndex| -> Vec<Vec<(i64, u32)>> {
                let mut s = Scratch::new();
                (0..30)
                    .map(|q| {
                        let hits = t.search(&vec_of(30_000 + q), &p, &mut s).unwrap();
                        hits.iter().map(|h| (h.id, h.score.to_bits())).collect()
                    })
                    .collect()
            };
            let (before, n) = (answers(&t), t.len());
            drop(t);
            let t = TieredIndex::open_with(&dir, cfg, SumOrder::Scalar).unwrap();
            assert_eq!(t.len(), n, "{codes:?} {storage:?}");
            assert!(answers(&t) == before, "{codes:?} {storage:?}");
            drop(t);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// the mean is of the fp16 rows of the segment, and every row is coded from its fp16 row about it
fn assert_centered(seg: &Segment, mean: Option<&[f32]>, metric: Metric, what: &str) {
    let q = seg.sq8.as_ref().unwrap();
    let StoredVectors::Half(half) = seg.stored_vectors() else {
        panic!("{what}: no fp16 copy");
    };
    let wide: Vec<f32> = half.to_vec(DIM).iter().map(|&w| f16_to_f32(w)).collect();
    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    let want = mean.map_or_else(|| mean_of(&wide, DIM), <[f32]>::to_vec);
    assert_eq!(bits(&q.mean), bits(&want), "{what}: mean");
    let mut codes = vec![0i8; DIM];
    for (r, row) in wide.as_chunks::<DIM>().0.iter().enumerate() {
        let (base, delta, norm) = quantize_about(&q.mean, metric, row, &mut codes);
        assert!(codes == q.codes.row(r), "{what}: codes {r}");
        assert_eq!(
            bits(&[base, delta, norm]),
            bits(&[q.base[r], q.delta[r], q.norm[r]]),
            "{what}: numbers {r}"
        );
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn centered_packed_builds_code_the_fp16_rows_about_the_mean_of_their_segment() {
    for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
        for mode in [MergeMode::Rebuild, MergeMode::Insert] {
            let mut cfg = config(Codes::Sq8);
            cfg.graph.sq8_centered = Some(true);
            cfg.merge_mode = mode;
            assert!(packed_params(&cfg.graph).unwrap().centered());
            let what = format!("{metric:?} {mode:?}");
            // a rebuild in pieces, with later duplicates of some ids
            let mut pieces = cfg.clone();
            pieces.max_segment_rows = 150;
            let t = tier(metric, pieces);
            t.rebuild_from(records(400)).unwrap();
            let view = t.view().unwrap();
            assert_eq!(view.segments().len(), 3, "{what}");
            for seg in view.segments() {
                assert_centered(seg, None, metric, &format!("{what} rebuild"));
            }
            // two seals and a merge
            let t = tier(metric, cfg);
            for i in 0..500 {
                t.add(i, &vec_of(i as u64)).unwrap();
            }
            t.seal_now().unwrap();
            for i in 500..650 {
                t.add(i, &vec_of(i as u64)).unwrap();
            }
            for i in (0..500).step_by(17) {
                t.add(i, &vec_of(5_000 + i as u64)).unwrap();
            }
            t.seal_now().unwrap();
            let parts = lock(&t.write).segs.clone();
            for p in parts.iter() {
                assert_centered(&p.segment, None, metric, &format!("{what} seal"));
            }
            let large = parts[0].segment.sq8.as_ref().unwrap().mean.clone();
            assert!(t.merge_now().unwrap(), "{what}");
            let view = t.view().unwrap();
            assert_eq!(view.segments().len(), 1, "{what}");
            let kept = (mode == MergeMode::Insert).then_some(large.as_slice());
            assert_centered(view.segments()[0], kept, metric, &format!("{what} merge"));
        }
    }
    // the temporary codes of a RaBitQ-only index stay about zero
    let mut p = config(Codes::Rabitq(4)).graph;
    p.sq8_centered = Some(true);
    assert!(!packed_params(&p).unwrap().centered());
}

/// `graph.sq8Only` (issue #784): the build holds the codes and no fp32 row
fn codes_only(centered: bool, mode: MergeMode) -> Config {
    let mut cfg = config(Codes::Sq8);
    cfg.graph.fp16 = false;
    cfg.graph.sq8_only = true;
    cfg.graph.sq8_centered = Some(centered);
    cfg.merge_mode = mode;
    cfg
}

/// the segment holds the graph and the codes of `want`, and no vector
fn assert_codes_segment(seg: &Segment, want: &Built, what: &str) {
    assert_eq!(seg.ids, want.ids, "{what}: ids");
    assert_eq!(seg.level, want.level, "{what}: levels");
    assert_eq!(seg.off0, want.off0, "{what}: layer 0 offsets");
    assert_eq!(seg.edges0, want.edges0, "{what}: layer 0 edges");
    assert_eq!(seg.up_off, want.up_off, "{what}");
    assert_eq!(seg.up_edges, want.up_edges, "{what}: upper edges");
    assert_eq!(seg.info().entry_row, want.entry_row, "{what}");
    let (q, w) = (seg.sq8.as_ref().unwrap(), want.sq8.as_ref().unwrap());
    assert!(q.codes == w.codes, "{what}: codes");
    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&q.base), bits(&w.base), "{what}");
    assert_eq!(bits(&q.delta), bits(&w.delta), "{what}");
    assert_eq!(bits(&q.norm), bits(&w.norm), "{what}");
    assert_eq!(bits(&q.mean), bits(&w.mean), "{what}: mean");
}

#[test]
fn a_codes_only_index_is_built_from_its_codes_unless_a_precision_is_named() {
    let p = codes_only(true, MergeMode::Rebuild).graph;
    let got = packed_params(&p).unwrap();
    assert_eq!(got.build_precision, Some(BuildPrecision::Sq8Sym));
    assert!(got.sq8_only && got.centered());
    for named in [
        BuildPrecision::Fp32,
        BuildPrecision::Fp16,
        BuildPrecision::Sq8,
    ] {
        let p = GraphParams {
            build_precision: Some(named),
            ..p
        };
        assert!(packed_params(&p).is_none());
    }
}

#[test]
fn sixteen_bit_levels_hold_a_row_whose_range_exceeds_fp32() {
    let row = [-3.0e38f32, -1.0, 0.0, 1.5e38, 3.0e38];
    let mut levels = [0u16; 5];
    let (lo, step) = levels16(&row, &mut levels);
    for (&x, &l) in row.iter().zip(&levels) {
        let off = (f64::from(level_value(lo, step, l)) - f64::from(x)).abs();
        assert!(off <= 0.51 * f64::from(step), "{x}: off by {off}");
    }
    assert_eq!((levels[0], levels[4]), (0, 65_535));
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn codes_only_builds_give_the_graph_of_an_sq8sym_build_that_holds_the_fp32_rows() {
    for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
        for centered in [false, true] {
            for mode in [MergeMode::Rebuild, MergeMode::Insert] {
                let cfg = codes_only(centered, mode);
                let what = format!("{metric:?} centered {centered} {mode:?}");
                // a rebuild in pieces, with later duplicates of some ids
                let mut pieces = cfg.clone();
                pieces.max_segment_rows = 150;
                let recs = records(400);
                let t = tier(metric, pieces);
                t.rebuild_from(recs.clone()).unwrap();
                let view = t.view().unwrap();
                assert_eq!(view.segments().len(), 3, "{what}");
                for (seg, part) in view
                    .segments()
                    .iter()
                    .zip(rows_of(metric, &recs).chunks(150))
                {
                    // centered codes wait for the mean of the segment, in 16-bit levels: they are the codes of the rows read back from those
                    let part: Vec<(i64, Vec<f32>)> = part
                        .iter()
                        .map(|(id, v)| {
                            let mut row = graph_form(metric, v);
                            if centered {
                                let mut levels = vec![0u16; DIM];
                                let (lo, step) = levels16(&row, &mut levels);
                                row = levels.iter().map(|&l| level_value(lo, step, l)).collect();
                            }
                            (*id, row)
                        })
                        .collect();
                    let (mut b, _) = fp32_builder(metric, &cfg);
                    add(&mut b, &part, true);
                    assert_codes_segment(seg, &b.finish(), &format!("{what} rebuild"));
                }
                // a seal and a merge read fp32 rows: the codes are those of the rows themselves
                let t = tier(metric, cfg.clone());
                for i in 0..500 {
                    t.add(i, &vec_of(i as u64)).unwrap();
                }
                t.seal_now().unwrap();
                let rows: Vec<(i64, Vec<f32>)> = (0..500)
                    .map(|i| {
                        let v =
                            stored_form(&Kernel::of(SumOrder::Scalar), metric, &vec_of(i as u64));
                        (i, v)
                    })
                    .collect();
                let (mut b, _) = fp32_builder(metric, &cfg);
                add(&mut b, &rows, false);
                assert_codes_segment(
                    t.view().unwrap().segments()[0],
                    &b.finish(),
                    &format!("{what} seal"),
                );
                for i in 500..650 {
                    t.add(i, &vec_of(i as u64)).unwrap();
                }
                for i in (0..500).step_by(17) {
                    t.add(i, &vec_of(5_000 + i as u64)).unwrap();
                }
                t.seal_now().unwrap();
                let parts = lock(&t.write).segs.clone();
                let (mut b, p) = fp32_builder(metric, &cfg);
                let mut rows: Vec<(i64, i64, Vec<f32>)> = if mode == MergeMode::Insert {
                    let big = &parts[0];
                    b = GraphBuilder::from_segment(DIM, metric, t.kernel, &p, &big.segment, 0)
                        .unwrap();
                    let bits = big.hidden_bits();
                    b.delete_rows(&bits);
                    warm_start(&mut b, big.rows(), &parts[1]);
                    visible(&parts[1])
                } else {
                    // a rebuild of decoded codes keeps the mean of the input with the most visible rows
                    b.set_mean(parts[0].segment.sq8.as_ref().unwrap().mean.clone());
                    parts.iter().flat_map(|p| visible(p)).collect()
                };
                rows.sort_by_key(|r| r.0);
                let rows: Vec<(i64, Vec<f32>)> = rows.into_iter().map(|r| (r.1, r.2)).collect();
                add(&mut b, &rows, true);
                assert!(t.merge_now().unwrap(), "{what}");
                assert_codes_segment(
                    t.view().unwrap().segments()[0],
                    &b.finish(),
                    &format!("{what} merge"),
                );
            }
        }
    }
}

/// fp16 ends below 65,504 and loses values near zero: the copy that centered codes wait in does neither
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_centered_codes_only_rebuild_takes_values_that_fp16_cannot_hold() {
    for scale in [1.0e6f32, 1.0e-9] {
        let t = tier(Metric::L2, codes_only(true, MergeMode::Rebuild));
        let row = |i: u64| -> Vec<f32> { vec_of(i).iter().map(|x| x * scale).collect() };
        t.rebuild_from((0..300).map(|i| IdVector {
            id: i,
            v: row(i as u64),
        }))
        .unwrap();
        let view = t.view().unwrap();
        let q = view.segments()[0].sq8.as_ref().unwrap();
        assert!(q.mean.iter().all(|m| m.is_finite()), "{scale}");
        assert!(q.delta.iter().all(|d| d.is_finite() && *d > 0.0), "{scale}");
        let p = SearchParams::new(1, 300).compact_ef(300);
        let mut s = Scratch::new();
        let found = (0..300)
            .filter(|&i| t.search(&row(i), &p, &mut s).unwrap()[0].id == i as i64)
            .count();
        assert!(found >= 290, "{scale}: {found} of 300");
    }
}

/// a merge by insertion takes the versions of its rows from the places of those rows, and finds an id that two inputs show in the base segment
/// and among the other rows (no map of all ids, tiervec#773)
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_merge_by_insertion_keeps_each_version_and_refuses_an_id_that_two_inputs_show() {
    let mut cfg = config(Codes::Sq8);
    cfg.merge_mode = MergeMode::Insert;
    let t = tier(Metric::L2, cfg.clone());
    for i in 0..500 {
        t.add(i, &vec_of(i as u64)).unwrap();
    }
    t.seal_now().unwrap();
    for i in 500..650 {
        t.add(i, &vec_of(i as u64)).unwrap();
    }
    for i in (0..500).step_by(17) {
        t.add(i, &vec_of(5_000 + i as u64)).unwrap();
    }
    for i in (3..500).step_by(23) {
        t.delete(i).unwrap();
    }
    t.seal_now().unwrap();
    let parts = lock(&t.write).segs.clone();
    let versions = |parts: &[&Segment], hidden: &[Vec<u64>]| -> BTreeMap<i64, i64> {
        let mut out = BTreeMap::new();
        for (s, bits) in parts.iter().zip(hidden) {
            for r in (0..s.info().n).filter(|&r| bits[r >> 6] >> (r & 63) & 1 == 0) {
                out.insert(s.ids[r], s.versions.as_ref().unwrap()[r]);
            }
        }
        out
    };
    let inputs: Vec<&Segment> = parts.iter().map(|p| &p.segment).collect();
    let hidden: Vec<Vec<u64>> = parts.iter().map(|p| p.hidden_bits()).collect();
    let want = versions(&inputs, &hidden);

    // the rows of another input, as a merge gives them to the builder
    let base = &parts[0];
    let seen = &hidden[0];
    let insert = |others: &[i64]| {
        let v = vec_of(9);
        let rows: Vec<(i64, u64, &[f32])> =
            others.iter().map(|&id| (id, 1, v.as_slice())).collect();
        let how = t.layout_of(&lock(&t.write));
        t.build_inserted(base, seen, &rows, cfg.graph, how, 0, 1, None, false)
            .map(|_| ())
    };
    let hidden_in_base = base.segment.ids[(0..base.rows())
        .find(|&r| seen[r >> 6] >> (r & 63) & 1 != 0)
        .unwrap()];
    insert(&[hidden_in_base, 9_000]).unwrap();
    for others in [&[1][..], &[9_000, 9_000][..]] {
        let e = insert(others).unwrap_err();
        assert!(matches!(e, Error::Corrupt { .. }), "{others:?}: {e}");
    }

    assert!(t.merge_now().unwrap());
    let view = t.view().unwrap();
    let merged = view.segments()[0];
    let none = vec![vec![0u64; merged.info().n.div_ceil(64)]];
    assert_eq!(versions(&[merged], &none), want);
}
