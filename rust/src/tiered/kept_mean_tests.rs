//! Issue #779: under `graph.sq8Only` the rows of a segment exist as codes alone. A merge that builds them again codes them about the mean
//! that the largest of its inputs was coded about, so that a row keeps its values however often it is merged.

use super::*;
use crate::config::MergeMode;

const DIM: usize = 24;
const FIRST: i64 = 600;

/// a cluster per `group`: the same offset in every dimension, and noise that is different for each row
fn vector(id: i64, group: i64) -> Vec<f32> {
    let mut x = (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    (0..DIM)
        .map(|j| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let noise = (x >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
            let offset = if j as i64 % 9 == group { 4.0 } else { 1.0 };
            offset + noise
        })
        .collect()
}

fn config() -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 64;
    c.graph.sq8 = true;
    c.graph.sq8_only = true;
    c.graph.sq8_centered = Some(true);
    c.merge_mode = MergeMode::Rebuild;
    c.build_threads = 1;
    c.small_limit = 0;
    c.tail_limit = 1_000_000;
    c.tail_age_ms = 0;
    c.merge_trigger_ratio = 0.0;
    c.max_segments = 1;
    c
}

/// the decoded rows of the ids below `FIRST`, and the mean of each segment
fn decoded(t: &TieredIndex) -> (std::collections::BTreeMap<i64, Vec<f32>>, Vec<Vec<f32>>) {
    let view = t.view().unwrap();
    let mut rows = std::collections::BTreeMap::new();
    let mut means = Vec::new();
    for seg in view.segments() {
        means.push(seg.sq8.as_ref().unwrap().mean.clone());
        for (r, &id) in seg.ids.iter().enumerate() {
            if id < FIRST {
                rows.insert(id, seg.row_vector(r).into_owned());
            }
        }
    }
    (rows, means)
}

/// Eight merges, each of the large segment and a small one of another cluster. The mean stays, and so do the decoded values of the first
/// rows, up to the rounding of fp32: a recoding takes the minimum and the step again from decoded values of magnitude below 8, whose last
/// place is below 1e-6, and the step of a code here is above 1e-3. With a new mean at each merge the codes move by parts of a step.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn rebuild_merges_of_codes_alone_keep_the_mean_and_the_values_of_the_rows() {
    for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
        let t = TieredIndex::create_with(DIM, metric, config(), SumOrder::Scalar).unwrap();
        for id in 0..FIRST {
            t.add(id, &vector(id, 0)).unwrap();
        }
        assert!(t.seal_now().unwrap());
        let (_, first_mean) = decoded(&t);
        let mut after_one = None;
        for round in 1..=8 {
            for id in FIRST + (round - 1) * 50..FIRST + round * 50 {
                t.add(id, &vector(id, round)).unwrap();
            }
            assert!(t.seal_now().unwrap());
            assert!(t.merge_now().unwrap(), "{metric:?} merge {round}");
            let (rows, means) = decoded(&t);
            assert_eq!(means, first_mean, "{metric:?} merge {round}");
            assert_eq!(rows.len() as i64, FIRST);
            after_one.get_or_insert(rows);
        }
        let (last, _) = decoded(&t);
        let worst = after_one
            .unwrap()
            .iter()
            .flat_map(|(id, v)| v.iter().zip(&last[id]).map(|(a, b)| (a - b).abs()))
            .fold(0.0f32, f32::max);
        assert!(worst < 2e-5, "{metric:?}: a value moved by {worst}");
    }
}

/// a merge that is cut into several segments codes each about the kept mean
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_merge_in_pieces_of_codes_alone_keeps_one_mean() {
    let mut cfg = config();
    cfg.max_segment_rows = 400;
    let t = TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap();
    for (batch, n) in [(0, 400), (1, 300), (2, 300)] {
        for id in batch * 400..batch * 400 + n {
            t.add(id, &vector(id, batch)).unwrap();
        }
        assert!(t.seal_now().unwrap());
    }
    let (_, means) = decoded(&t);
    for id in (0..400).step_by(10) {
        t.delete(id).unwrap(); // the first segment stays the largest
    }
    for id in (400..1100).step_by(3) {
        t.delete(id).unwrap();
    }
    assert!(t.merge_now().unwrap());
    let (_, merged) = decoded(&t);
    assert!(merged.len() > 1 && merged.len() < 3, "{}", merged.len());
    for m in &merged {
        assert_eq!(m, &means[0]);
    }
}
