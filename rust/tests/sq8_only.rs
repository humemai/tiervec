//! The SQ8-only mode (`graph.sq8Only`, footer flag bit 3, docs/SEGMENT-FORMAT.md, "Codes only", issue #562): a sealed row holds its codes and no
//! vector, every score of it is a code score, the file has no `VEC` and no `VEC16`, a merge decodes the rows, and a directory opens only in the
//! mode it was made in. The other build writes and reads the same files in `tests/seal_interop.rs` (with the Java half).

#![cfg(not(any(loom, shuttle)))]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use tiervec::{
    Config, Error, IdVector, Metric, Scratch, SearchContext, SearchParams, Segment, SegmentInfo,
    SumOrder, TieredIndex, VectorStorage,
};

const DIM: usize = 16;
const ROWS: i64 = 700;
const VEC: u16 = 4;
const VEC16: u16 = 13;
const SQ8_CODES: u16 = 11;

fn vector(seed: u64, id: i64) -> Vec<f32> {
    let mut state = seed
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(id as u64);
    (0..DIM)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 24) as f32
        })
        .collect()
}

fn config(only: bool) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.graph.sq8 = true;
    c.graph.sq8_only = only;
    c.build_threads = 1;
    c
}

fn tier(only: bool, rows: std::ops::Range<i64>) -> TieredIndex {
    let t = TieredIndex::create_with(DIM, Metric::L2, config(only), SumOrder::Scalar).unwrap();
    for id in rows {
        t.add(id, &vector(7, id)).unwrap();
    }
    t
}

fn answer(seg: &Segment, q: &[f32], k: usize) -> Vec<(i64, f32)> {
    seg.search(q, &SearchParams::new(k, 100), &mut Scratch::new())
        .unwrap()
        .iter()
        .map(|h| (h.id, h.score))
        .collect()
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tiervec-sq8only-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn top(t: &TieredIndex, q: &[f32]) -> Vec<i64> {
    t.search(q, &SearchParams::new(10, 100), &mut Scratch::new())
        .unwrap()
        .iter()
        .map(|h| h.id)
        .collect()
}

fn recall(t: &TieredIndex) -> f64 {
    let mut found = 0;
    for qid in 0..100 {
        let q = vector(123, qid);
        let mut exact: Vec<(f64, i64)> = (0..ROWS)
            .map(|id| {
                let d: f64 = q
                    .iter()
                    .zip(&vector(7, id))
                    .map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2))
                    .sum();
                (d, id)
            })
            .collect();
        exact.sort_by(|a, b| a.0.total_cmp(&b.0));
        let want: Vec<i64> = exact.iter().take(10).map(|e| e.1).collect();
        found += top(t, &q).iter().filter(|id| want.contains(id)).count();
    }
    found as f64 / 1000.0
}

#[test]
fn the_text_form_and_the_settings_refuse_what_the_mode_cannot_do() {
    let mut c = Config::defaults();
    c.graph.sq8_only = true;
    assert!(c.validate().is_err(), "codes only without SQ8");
    c.graph.sq8 = true;
    assert!(c.validate().is_ok());
    c.graph.fp16 = true;
    assert!(c.validate().is_err(), "codes only beside the fp16 copy");
    assert!(Config::from_map([("graph.sq8Only", "true")]).is_err());
    let ok = Config::from_map([("graph.sq8Only", "true"), ("graph.sq8", "true")]).unwrap();
    assert!(ok.graph.sq8_only);
    let value = |c: &Config| {
        c.to_map()
            .into_iter()
            .find(|(k, _)| *k == "graph.sq8Only")
            .map(|(_, v)| v)
    };
    assert_eq!(value(&ok).as_deref(), Some("true"));
    assert_eq!(value(&Config::defaults()).as_deref(), Some("false"));
    assert!(
        ok.fingerprint(8, Metric::L2)
            .unwrap()
            .text
            .contains("graph.sq8Only=true")
    );
    assert!(
        !Config::defaults()
            .fingerprint(8, Metric::L2)
            .unwrap()
            .text
            .contains("sq8Only")
    );
}

#[test]
fn the_file_has_no_vector_and_reads_back() {
    let dir = scratch_dir("file");
    let t = tier(true, 0..ROWS);
    assert!(t.seal_now().unwrap());
    let view = t.view().unwrap();
    let seg = view.segments()[0];
    assert!(seg.info().sq8_only);
    let path = dir.join("only.tvs");
    let written = seg.write(&path).unwrap();
    let info = SegmentInfo::inspect(&path).unwrap();
    assert!(info.sq8_only && written.sq8_only);
    // a new major: a release that does not know the mode stops on the file (unsupported) and never serves an older checkpoint instead
    assert_eq!((info.major, info.minor), (2, 0));
    assert!(info.section(VEC).is_none() && info.section(VEC16).is_none());
    assert!(info.section(SQ8_CODES).is_some());
    let loaded = Segment::load_with(&path, SumOrder::Scalar).unwrap();
    assert!(loaded.info().sq8_only);
    for id in 0..20 {
        let q = vector(99, id);
        assert_eq!(answer(&loaded, &q, 10), answer(seg, &q, 10));
    }
    // a file of the mode is smaller than the file of the same rows with vectors by the vectors
    let full = tier(false, 0..ROWS);
    assert!(full.seal_now().unwrap());
    let fview = full.view().unwrap();
    let fpath = dir.join("full.tvs");
    fview.segments()[0].write(&fpath).unwrap();
    let smaller_by = 3 * ROWS as u64 * DIM as u64;
    assert!(fs::metadata(&path).unwrap().len() + smaller_by < fs::metadata(&fpath).unwrap().len());
    let _ = fs::remove_dir_all(&dir);
}

fn crc32c_of(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0x82F6_3B78 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

#[test]
fn a_major_two_file_without_the_flag_is_unsupported_whatever_sections_it_holds() {
    let dir = scratch_dir("major-flag");
    let t = tier(true, 0..ROWS);
    assert!(t.seal_now().unwrap());
    let view = t.view().unwrap();
    let path = dir.join("only.tvs");
    view.segments()[0].write(&path).unwrap();
    // the codes-only flag cleared in a CRC-valid footer: major 2, SQ8 flag, no VEC and no VEC16. The layout check alone would call it damage, which
    // a reader falls back from; the major says it is a format this reader does not know, which stops it
    let mut bytes = fs::read(&path).unwrap();
    let n = bytes.len();
    let footer_off =
        u64::from_le_bytes(bytes[n - 32 + 8..n - 32 + 16].try_into().unwrap()) as usize;
    let footer_len =
        u32::from_le_bytes(bytes[n - 32 + 16..n - 32 + 20].try_into().unwrap()) as usize;
    let flags = u32::from_le_bytes(bytes[footer_off + 48..footer_off + 52].try_into().unwrap());
    assert_eq!(flags, 1 | 8);
    bytes[footer_off + 48..footer_off + 52].copy_from_slice(&1u32.to_le_bytes());
    let crc = crc32c_of(&bytes[footer_off..footer_off + footer_len]);
    bytes[n - 32 + 20..n - 32 + 24].copy_from_slice(&crc.to_le_bytes());
    let bad = dir.join("major2-no-flag.tvs");
    fs::write(&bad, &bytes).unwrap();
    assert!(
        matches!(
            SegmentInfo::inspect(&bad),
            Err(tiervec::Error::Unsupported(_))
        ),
        "{:?}",
        SegmentInfo::inspect(&bad).err()
    );
    // the untouched file is still accepted
    assert!(SegmentInfo::inspect(&path).unwrap().sq8_only);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_score_is_a_code_score_and_the_recall_is_close() {
    let t = tier(true, 0..ROWS);
    assert!(t.seal_now().unwrap());
    let mut worst = 0f64;
    for qid in 0..40 {
        let q = vector(55, qid);
        let hits = t
            .search(&q, &SearchParams::new(5, 100), &mut Scratch::new())
            .unwrap();
        for h in hits {
            let d: f64 = q
                .iter()
                .zip(&vector(7, h.id))
                .map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2))
                .sum();
            worst = worst.max((f64::from(h.score) + d).abs());
        }
    }
    assert!(worst < 0.01, "the largest score error is {worst}");
    let r = recall(&t);
    assert!(r > 0.9, "recall {r}");
}

/// Issue #722: a search decodes only the candidates that can be among its k best, and answers as if it had decoded all of them: the same
/// ids in the same order with the same score bits. Several segments, replaced and deleted rows, copies of one vector, a filter, rows that
/// are not sealed yet, k from 1 to more than the index holds.
#[test]
fn decoding_the_best_candidates_answers_as_decoding_all_of_them() {
    for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
        for centered in [false, true] {
            let mut c = config(true);
            c.graph.sq8_centered = Some(centered);
            let t = TieredIndex::create_with(DIM, metric, c, SumOrder::Scalar).unwrap();
            // every tenth id has the vector of the id before it, so that equal distances cross the k-th place
            let of = |id: i64| vector(7, if id % 10 == 9 { id - 1 } else { id });
            let mut live = std::collections::BTreeMap::new();
            for part in 0..3 {
                for id in part * 200..(part + 1) * 200 {
                    t.add(id, &of(id)).unwrap();
                    live.insert(id, of(id));
                }
                for id in (part * 40..part * 40 + 120).step_by(7) {
                    t.add(id, &vector(8, id)).unwrap();
                    live.insert(id, vector(8, id));
                }
                for id in (part * 50 + 3..part * 50 + 140).step_by(11) {
                    t.delete(id).unwrap();
                    live.remove(&id);
                }
                assert!(t.seal_now().unwrap());
            }
            let all = 1000;
            for tail in [false, true] {
                // rows that are not sealed: new ids, and new vectors of sealed ones. A second tier that holds these alone gives their scores
                let alone =
                    TieredIndex::create_with(DIM, metric, config(true), SumOrder::Scalar).unwrap();
                if tail {
                    for id in (600..620).chain((1..600).step_by(37)) {
                        let v = vector(9, id);
                        t.add(id, &v).unwrap();
                        alone.add(id, &v).unwrap();
                        live.insert(id, v);
                    }
                }
                let view = t.view().unwrap();
                assert_eq!(view.segments().len(), 3);
                for qid in 0..8 {
                    let q = if qid < 4 {
                        vector(99, qid)
                    } else {
                        of(qid * 40 + 8)
                    };
                    // every row decoded, the newest segment last, so that its copy of an id is the one that stays
                    let mut score = std::collections::BTreeMap::new();
                    for seg in view.segments() {
                        score.extend(answer(seg, &q, all));
                    }
                    let unsealed = SearchParams::new(all, all);
                    let unsealed = alone.search(&q, &unsealed, &mut Scratch::new()).unwrap();
                    assert_eq!(unsealed.is_empty(), !tail);
                    score.extend(unsealed.iter().map(|h| (h.id, h.score)));
                    let filter = |id: i64| id % 3 != 0;
                    for filtered in [false, true] {
                        for k in [1, 2, 10, 100, all] {
                            let mut p = SearchParams::new(k, all).compact_ef(all);
                            if filtered {
                                p = p.filter(&filter);
                            }
                            let got = t.search(&q, &p, &mut Scratch::new()).unwrap();
                            let rows = live.keys().filter(|&&id| !filtered || filter(id));
                            assert_eq!(got.len(), k.min(rows.clone().count()), "k {k}");
                            let mut want: Vec<(i64, f32)> =
                                rows.map(|&id| (id, score[&id])).collect();
                            want.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
                            want.truncate(k);
                            let got: Vec<(i64, u32)> =
                                got.iter().map(|h| (h.id, h.score.to_bits())).collect();
                            let want: Vec<(i64, u32)> =
                                want.iter().map(|h| (h.0, h.1.to_bits())).collect();
                            assert_eq!(
                                got, want,
                                "{metric:?} {centered} {tail} {qid} {k} {filtered}"
                            );
                        }
                    }
                }
            }
        }
    }
}

/// Issue #722: with one segment and a beam that does not reach every row, the answer is still that of `Segment::search`, which decodes the
/// whole beam, and far fewer rows are decoded.
#[test]
fn a_narrow_beam_answers_as_the_whole_beam_decoded() {
    for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
        let t = TieredIndex::create_with(DIM, metric, config(true), SumOrder::Scalar).unwrap();
        for id in 0..ROWS {
            t.add(id, &vector(7, id)).unwrap();
        }
        assert!(t.seal_now().unwrap());
        let view = t.view().unwrap();
        let seg = view.segments()[0];
        let (ef, mut decoded) = (80, 0);
        for qid in 0..40 {
            let q = vector(31, qid);
            for k in [1, 10, ef, ef + 20] {
                let p = SearchParams::new(k, ef).compact_ef(ef);
                let mut s = Scratch::new();
                let got = t.search(&q, &p, &mut s).unwrap();
                let want = seg.search(&q, &p, &mut Scratch::new()).unwrap();
                assert_eq!(got.len(), k);
                let bits = |h: &[tiervec::Hit]| -> Vec<(i64, u32)> {
                    h.iter().map(|h| (h.id, h.score.to_bits())).collect()
                };
                assert_eq!(bits(&got), bits(&want), "{metric:?} query {qid} k {k}");
                if k == 10 {
                    decoded += s.fp32_reads();
                }
            }
        }
        assert!(decoded < 40 * 20, "{metric:?}: {decoded} rows decoded");
    }
}

#[test]
fn a_tier_keeps_only_codes_through_a_merge_a_checkpoint_and_an_open() {
    let dir = scratch_dir("tier");
    let mut c = config(true);
    c.small_limit = 10;
    let t = TieredIndex::create_with(DIM, Metric::L2, c.clone(), SumOrder::Scalar).unwrap();
    for id in 0..ROWS / 2 {
        t.add(id, &vector(7, id)).unwrap();
    }
    assert!(t.seal_now().unwrap());
    for id in ROWS / 2..ROWS {
        t.add(id, &vector(7, id)).unwrap();
    }
    assert!(t.seal_now().unwrap());
    assert_eq!(t.segment_count(), 2);
    assert!(t.merge_now().unwrap());
    assert_eq!(t.segment_count(), 1);
    let r = recall(&t);
    assert!(r > 0.9, "recall after the merge {r}");
    let qs: Vec<Vec<f32>> = (0..20).map(|i| vector(4, i)).collect();
    let before: Vec<Vec<i64>> = qs.iter().map(|q| top(&t, q)).collect();
    t.checkpoint(&dir).unwrap();
    t.close();
    for entry in fs::read_dir(&dir).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().is_some_and(|e| e == "tvs") {
            let info = SegmentInfo::inspect(&p).unwrap();
            assert!(info.sq8_only && info.section(VEC).is_none());
        }
    }
    for storage in ["HEAP", "MAPPED", "AUTO"] {
        let mut cfg = c.clone();
        cfg.vector_storage = match storage {
            "HEAP" => VectorStorage::Heap,
            "MAPPED" => VectorStorage::Mapped,
            _ => VectorStorage::Auto,
        };
        let t = TieredIndex::open_with(&dir, cfg, SumOrder::Scalar).unwrap();
        assert_eq!(t.len(), ROWS as usize, "{storage}");
        let after: Vec<Vec<i64>> = qs.iter().map(|q| top(&t, q)).collect();
        assert_eq!(before, after, "{storage}");
        t.close();
    }
    // the mode is set when the index is created
    let err = TieredIndex::open_with(&dir, config(false), SumOrder::Scalar).err();
    assert!(matches!(err, Some(Error::Mismatch(_))), "{err:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_directory_with_vectors_does_not_open_as_codes_only() {
    let dir = scratch_dir("plain");
    let t = tier(false, 0..ROWS);
    assert!(t.seal_now().unwrap());
    t.checkpoint(&dir).unwrap();
    t.close();
    let err = TieredIndex::open_with(&dir, config(true), SumOrder::Scalar).err();
    assert!(matches!(err, Some(Error::Mismatch(_))), "{err:?}");
    let _ = fs::remove_dir_all(&dir);
}

/// the codes-only mode has one layout, but it holds the same rows and the same fp32 input: AUTO still refuses what does not fit (#562)
#[test]
fn a_budget_that_is_too_small_refuses_a_codes_only_rebuild_and_merge_too() {
    let mut c = config(true);
    c.vector_storage = VectorStorage::Auto;
    c.small_limit = 0;
    let t = TieredIndex::create_with(DIM, Metric::L2, c, SumOrder::Scalar).unwrap();
    for round in 0..3i64 {
        for id in 0..60 {
            t.add(round * 100 + id, &vector(2, round * 100 + id))
                .unwrap();
        }
        assert!(t.seal_now().unwrap());
    }
    assert_eq!(t.segment_count(), 3);
    t.set_memory_budget(t.bytes_held() + 1000); // room for nothing
    assert!(matches!(t.merge_now(), Err(Error::BuildRefused { .. })));
    assert_eq!(t.segment_count(), 3);
    let rows: Vec<IdVector> = (0..2000)
        .map(|id| IdVector {
            id,
            v: vector(3, id),
        })
        .collect();
    assert!(matches!(
        t.rebuild_from(rows),
        Err(Error::BuildRefused { .. })
    ));
    assert_eq!(t.len(), 180);
    t.set_memory_budget(u64::MAX);
    assert!(t.merge_now().unwrap());
    assert_eq!(t.segment_count(), 1);
}

/// a codes-only directory opened with another configuration is a mismatch under AUTO too, not damage after the codes were adapted
#[test]
fn an_auto_open_with_the_other_mode_is_a_mismatch() {
    let dir = scratch_dir("auto-open");
    let t = tier(true, 0..ROWS);
    assert!(t.seal_now().unwrap());
    t.checkpoint(&dir).unwrap();
    t.close();
    let mut cfg = config(false);
    cfg.graph.sq8 = false;
    cfg.vector_storage = VectorStorage::Auto;
    let err = TieredIndex::open_with(&dir, cfg, SumOrder::Scalar).err();
    assert!(matches!(err, Some(Error::Mismatch(_))), "{err:?}");
    let _ = fs::remove_dir_all(&dir);
}

/// a checkpoint with a tail and no sealed segment has nothing but the manifest to say the mode; reopening it under the other setting is refused,
/// in both directions, and under its own setting it opens (#562)
#[test]
fn a_tail_only_checkpoint_records_the_mode() {
    for only in [false, true] {
        let dir = scratch_dir(&format!("tail-only-{only}"));
        let t = tier(only, 0..ROWS);
        assert_eq!(t.segment_count(), 0, "no sealed segment");
        t.checkpoint(&dir).unwrap();
        t.close();
        let err = TieredIndex::open_with(&dir, config(!only), SumOrder::Scalar).err();
        assert!(
            matches!(&err, Some(Error::Mismatch(m)) if m.contains("sq8Only")),
            "{only}: {err:?}"
        );
        let t = TieredIndex::open_with(&dir, config(only), SumOrder::Scalar).unwrap();
        assert_eq!(t.len(), ROWS as usize, "{only}");
        t.close();
        let _ = fs::remove_dir_all(&dir);
    }
}

/// expires at the poll of number `at`, from 1, and wants the partial result
struct StopsAt {
    at: usize,
    polls: AtomicUsize,
}

impl SearchContext for StopsAt {
    fn expired(&self) -> bool {
        self.polls.fetch_add(1, Ordering::Relaxed) + 1 >= self.at
    }

    fn partial_wanted(&self) -> bool {
        true
    }
}

/// Issue #722: a search that stops while it decodes a later segment still returns the best `k` of the segment that it has finished, as a
/// `SearchContext` is promised: each segment decodes what can be among its own `k` best, whatever another segment holds.
#[test]
fn a_stop_while_a_later_segment_is_decoded_leaves_the_k_best_of_the_earlier_one() {
    let t = TieredIndex::create_with(DIM, Metric::L2, config(true), SumOrder::Scalar).unwrap();
    for part in 0..2 {
        for id in part * 2000..(part + 1) * 2000 {
            t.add(id, &vector(7, id)).unwrap();
        }
        assert!(t.seal_now().unwrap());
    }
    // every row of both segments is a candidate, and each segment decodes more rows than lie between two polls
    let (k, ef) = (1500, 4000);
    let q = vector(99, 1);
    let run = |context: &StopsAt| {
        let p = SearchParams::new(k, ef).compact_ef(ef).context(context);
        t.search(&q, &p, &mut Scratch::new())
    };
    let never = StopsAt {
        at: usize::MAX,
        polls: AtomicUsize::new(0),
    };
    assert_eq!(run(&never).unwrap().len(), k);
    let last = StopsAt {
        at: never.polls.load(Ordering::Relaxed),
        polls: AtomicUsize::new(0),
    };
    let Err(Error::SearchCancelled { partial }) = run(&last) else {
        panic!("the last poll of a search falls inside the last rescore");
    };
    // the newest segment is decoded first
    let view = t.view().unwrap();
    let newest = view.segments()[1]
        .search(
            &q,
            &SearchParams::new(k, ef).compact_ef(ef),
            &mut Scratch::new(),
        )
        .unwrap();
    let bits = |h: &[tiervec::Hit]| -> Vec<(i64, u32)> {
        h.iter().map(|h| (h.id, h.score.to_bits())).collect()
    };
    assert_eq!(partial.len(), k);
    assert_eq!(bits(&partial), bits(&newest));
}
