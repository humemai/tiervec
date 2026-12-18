//! The prefetch of the walk (issue #607, item 1) is a hint: the hits of a search are the same with it on, off and automatic. One segment
//! lies below the size from which the automatic choice asks for the SQ8 codes of the neighbors (2 MiB of codes) and one above it, and each is
//! searched with an SQ8 walk and with an fp32 walk.

#![cfg(not(any(loom, shuttle)))]

use tiervec::{Config, Metric, Scratch, SearchParams, TieredIndex};

const DIM: usize = 32;

fn vector(id: i64) -> Vec<f32> {
    let mut state = (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    (0..DIM)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 24) as f32
        })
        .collect()
}

fn tier(rows: i64, sq8: bool) -> TieredIndex {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 32;
    c.graph.sq8 = sq8;
    c.build_threads = 2;
    c.tail_limit = u32::MAX / 2;
    c.tail_age_ms = 0;
    c.small_limit = 1;
    let t = TieredIndex::create(DIM, Metric::Cosine, c).unwrap();
    for id in 0..rows {
        t.add(id, &vector(id)).unwrap();
    }
    t.seal_now().unwrap();
    assert_eq!(t.segment_count(), 1);
    assert_eq!(t.pending_tail(), 0);
    t
}

fn hits(t: &TieredIndex, force: Option<bool>) -> Vec<(i64, u32)> {
    let mut s = Scratch::new();
    s.set_prefetch(force);
    let params = SearchParams::new(10, 64).compact_ef(64);
    let mut all = Vec::new();
    for q in 0..40 {
        let h = t.search(&vector(1_000_000 + q), &params, &mut s).unwrap();
        assert_eq!(h.len(), 10);
        all.extend(h.iter().map(|h| (h.id, h.score.to_bits())));
    }
    all
}

fn same_everywhere(rows: i64, sq8: bool) {
    let t = tier(rows, sq8);
    let auto = hits(&t, None);
    assert_eq!(auto, hits(&t, Some(false)));
    assert_eq!(auto, hits(&t, Some(true)));
}

#[test]
fn below_the_size_for_the_codes_the_hits_do_not_depend_on_the_hint() {
    // 5,000 x 32 bytes of codes: 160,000 bytes, under 2 MiB
    same_everywhere(5_000, true);
    same_everywhere(5_000, false);
}

#[test]
fn above_the_size_for_the_codes_the_hits_do_not_depend_on_the_hint() {
    // 70,000 x 32 bytes of codes: 2,240,000 bytes, over 2 MiB (2,097,152)
    same_everywhere(70_000, true);
    same_everywhere(70_000, false);
}
