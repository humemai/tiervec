//! The fp16 copy of the vectors (`graph.fp16`, section `VEC16`, docs/SEGMENT-FORMAT.md, "The fp16 copy", issue #568): the rerank reads the
//! copy, the recall equals that of the fp32 copy, the default writes the file it always wrote, and a file of the fp32 copy still reads. The
//! other build writes and reads the same files in `tests/interop.rs` and `tests/seal_interop.rs` (with the Java half).

#![cfg(not(any(loom, shuttle)))]

use std::fs;
use std::path::PathBuf;

use tiervec::{Config, Metric, Scratch, SearchParams, Segment, SegmentInfo, SumOrder, TieredIndex};

const DIM: usize = 16;
const ROWS: i64 = 700;
const VEC: u16 = 4;
const VEC16: u16 = 13;

/// a vector of an id: values in (-0.5, 0.5), the same on every run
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

/// the fp16 value nearest to `x` (ties to even), by arithmetic and not by bits, so that it does not share a mistake with the library
fn round16(x: f32) -> f32 {
    if x == 0.0 {
        return 0.0;
    }
    let exponent = (((x.to_bits() >> 23) & 0xff) as i32 - 127).max(-14);
    let unit = 2f64.powi(exponent - 10);
    ((f64::from(x) / unit).round_ties_even() * unit) as f32
}

fn config(fp16: bool) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.graph.sq8 = true;
    c.graph.fp16 = fp16;
    c.build_threads = 1;
    c
}

/// a tier of `ROWS` rows with one sealed segment, which `f` gets
fn with_segment<T>(fp16: bool, f: impl FnOnce(&Segment) -> T) -> T {
    let tier = TieredIndex::create_with(DIM, Metric::L2, config(fp16), SumOrder::Scalar).unwrap();
    for id in 0..ROWS {
        tier.add(id, &vector(7, id)).unwrap();
    }
    assert!(tier.seal_now().unwrap());
    let view = tier.view().unwrap();
    let segments = view.segments();
    assert_eq!(segments.len(), 1);
    f(segments[0])
}

fn answer(seg: &Segment, q: &[f32], k: usize) -> Vec<(i64, f32)> {
    seg.search(q, &SearchParams::new(k, 100), &mut Scratch::new())
        .unwrap()
        .iter()
        .map(|h| (h.id, h.score))
        .collect()
}

fn scratch_file(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tiervec-fp16-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
fn the_copy_is_in_the_file_and_the_default_is_the_file_it_always_was() {
    let half = scratch_file("half.tvs");
    let full = scratch_file("full.tvs");
    let _ = fs::remove_file(&half);
    let _ = fs::remove_file(&full);
    let written16 = with_segment(true, |seg| {
        assert!(seg.info().fp16);
        seg.write(&half).unwrap()
    });
    let written32 = with_segment(false, |seg| {
        assert!(!seg.info().fp16);
        seg.write(&full).unwrap()
    });
    for (path, written, copy) in [(&half, &written16, true), (&full, &written32, false)] {
        let info = SegmentInfo::inspect(path).unwrap();
        assert_eq!(info.fp16, copy);
        assert_eq!(info.fp16, written.fp16);
        assert_eq!(info.minor, u16::from(copy));
        assert_eq!(info.section(VEC16).is_some(), copy);
        assert_eq!(info.section(VEC).is_some(), !copy);
        let section = info.section(if copy { VEC16 } else { VEC }).unwrap();
        let width: u64 = if copy { 2 } else { 4 };
        assert_eq!(section.length, ROWS as u64 * DIM as u64 * width);
    }
    assert!(fs::metadata(&half).unwrap().len() < fs::metadata(&full).unwrap().len());

    // a file of either copy is read, and a file reads back as the segment that wrote it answers
    for path in [&half, &full] {
        let loaded = Segment::load_with(path, SumOrder::Scalar).unwrap();
        assert_eq!(loaded.info().n, ROWS as usize);
        let copy = path == &half;
        assert_eq!(loaded.info().fp16, copy);
        with_segment(copy, |seg| {
            for id in 0..20 {
                let q = vector(99, id);
                assert_eq!(answer(&loaded, &q, 10), answer(seg, &q, 10));
            }
        });
    }
    let _ = fs::remove_file(&half);
    let _ = fs::remove_file(&full);
}

#[test]
fn the_rerank_reads_the_fp16_copy() {
    with_segment(true, |seg| {
        let (mut checked, mut differs) = (0, 0);
        for qid in 0..40 {
            let q = vector(55, qid);
            for (id, score) in answer(seg, &q, 5) {
                let v = vector(7, id);
                let (mut on_copy, mut on_original) = (0f64, 0f64);
                for (x, y) in q.iter().zip(&v) {
                    let a = f64::from(*x) - f64::from(round16(*y));
                    let b = f64::from(*x) - f64::from(*y);
                    on_copy += a * a;
                    on_original += b * b;
                }
                assert!(
                    (f64::from(score) + on_copy).abs() < 2e-5,
                    "the score of {id} is {score}, the distance to the fp16 copy is {on_copy}"
                );
                if (f64::from(score) + on_original).abs() > 5e-5 {
                    differs += 1;
                }
                checked += 1;
            }
        }
        assert!(checked >= 200, "{checked} hits");
        assert!(differs > 0, "no score told the copy from the fp32 vector");
    });
}

#[test]
fn the_recall_equals_that_of_the_fp32_copy() {
    let queries: Vec<Vec<f32>> = (0..100).map(|i| vector(123, i)).collect();
    let recall = |seg: &Segment| {
        let mut found = 0;
        for q in &queries {
            let mut exact: Vec<(f64, i64)> = (0..ROWS)
                .map(|id| {
                    let v = vector(7, id);
                    let d: f64 = q
                        .iter()
                        .zip(&v)
                        .map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2))
                        .sum();
                    (d, id)
                })
                .collect();
            exact.sort_by(|a, b| a.0.total_cmp(&b.0));
            let top: Vec<i64> = exact.iter().take(10).map(|e| e.1).collect();
            found += answer(seg, q, 10)
                .iter()
                .filter(|(id, _)| top.contains(id))
                .count();
        }
        found as f64 / (10 * queries.len()) as f64
    };
    let r32 = with_segment(false, recall);
    let r16 = with_segment(true, recall);
    assert!(r32 > 0.8, "the fp32 copy has recall {r32}");
    assert!(
        (r32 - r16).abs() <= 0.005,
        "recall of the fp16 copy {r16}, of the fp32 copy {r32}"
    );
}
