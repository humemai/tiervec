//! Issue #796: a merge that keeps the graph (`MergeMode::Insert`) shares the chunks of the code arrays of the segment that it copies (the SQ8
//! codes and the fp16 copy, `rows.rs`) with the new segment. A chunk of a test build holds 64 rows.

use std::collections::BTreeMap;

use super::*;
use crate::config::MergeMode;
use crate::mapped::{HalfWords, Vectors};
use crate::rows::{CHUNK_ROWS, Rows};

const DIM: usize = 16;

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

#[derive(Clone, Copy, Debug)]
enum Layout {
    Codes,
    Centered,
    CodesAndHalf,
    CodesAndFp32,
}

const LAYOUTS: [Layout; 4] = [
    Layout::Codes,
    Layout::Centered,
    Layout::CodesAndHalf,
    Layout::CodesAndFp32,
];

fn tier(layout: Layout) -> TieredIndex {
    let mut c = Config::defaults();
    c.graph.sq8 = true;
    match layout {
        Layout::Codes => c.graph.sq8_only = true,
        Layout::Centered => {
            c.graph.sq8_only = true;
            c.graph.sq8_centered = Some(true);
        }
        Layout::CodesAndHalf => c.graph.fp16 = true,
        Layout::CodesAndFp32 => {}
    }
    c.merge_mode = MergeMode::Insert;
    c.build_threads = 1;
    c.small_limit = 50;
    c.tail_limit = 1_000_000;
    c.tail_age_ms = 0;
    c.merge_trigger_ratio = 0.0;
    c.max_segments = 8;
    TieredIndex::create_with(DIM, Metric::Cosine, c, SumOrder::Scalar).unwrap()
}

fn large_part(t: &TieredIndex) -> Arc<SealedPart> {
    let w = lock(&t.write);
    w.segs.iter().max_by_key(|p| p.rows()).unwrap().clone()
}

fn codes(p: &SealedPart) -> &Rows<i8> {
    &p.segment.sq8.as_ref().unwrap().codes
}

fn half(p: &SealedPart) -> Option<&Rows<u16>> {
    match &p.segment.vectors {
        Vectors::Half(HalfWords::Heap(h)) => Some(h),
        _ => None,
    }
}

/// adds the rows `ids` with the vectors of `serial + id`
fn add(
    t: &TieredIndex,
    live: &mut BTreeMap<i64, u64>,
    ids: impl Iterator<Item = i64>,
    serial: u64,
) {
    for id in ids {
        t.add(id, &vec_of(serial + id as u64)).unwrap();
        live.insert(id, serial + id as u64);
    }
}

/// every live id is a hit of its own vector, and the segment holds the live rows only
fn assert_holds(t: &TieredIndex, live: &BTreeMap<i64, u64>, what: &str) {
    assert_eq!((t.segment_count(), t.len()), (1, live.len()), "{what}");
    let part = large_part(t);
    assert_eq!(part.rows(), live.len(), "{what}: no removed row is a row");
    let mut scratch = Scratch::new();
    let params = SearchParams::new(3, 200).compact_ef(200);
    for (&id, &serial) in live {
        let hits = t.search(&vec_of(serial), &params, &mut scratch).unwrap();
        assert!(hits.iter().any(|h| h.id == id), "{what}: id {id} {hits:?}");
    }
}

/// the codes of every row, as the file of the segment holds them, are the codes of the rows in memory, however they lie in chunks
fn assert_image(p: &SealedPart, what: &str) {
    let read = Segment::from_image_ref(
        &p.segment.to_image(),
        std::path::Path::new("<image>"),
        SumOrder::Scalar,
        false,
    )
    .unwrap();
    assert_eq!(read.ids, p.segment.ids, "{what}");
    assert!(
        read.sq8.as_ref().unwrap().codes == *codes(p),
        "{what}: codes"
    );
    for r in (0..p.rows()).step_by(7) {
        assert_eq!(
            read.row_vector(r),
            p.segment.row_vector(r),
            "{what}: row {r}"
        );
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn an_insert_merge_shares_the_chunks_and_they_are_freed_with_the_last_segment_that_holds_them() {
    for layout in LAYOUTS {
        let what = format!("{layout:?}");
        let t = tier(layout);
        let mut live = BTreeMap::new();
        add(&t, &mut live, 0..20 * CHUNK_ROWS as i64, 0);
        assert!(t.seal_now().unwrap());
        add(&t, &mut live, 10_000..10_200, 0);
        for id in (0..1000).step_by(20) {
            assert!(t.delete(id).unwrap());
            live.remove(&id);
        }
        assert!(t.seal_now().unwrap());
        let old = large_part(&t);
        let view = t.view().unwrap();
        let query = vec_of(77);
        let params = SearchParams::new(10, 100).compact_ef(100);
        let before = view.search(&query, &params, &mut Scratch::new()).unwrap();
        let held = t.bytes_held();

        assert!(t.merge_now().unwrap());

        let new = large_part(&t);
        let chunks = codes(&old).weak_chunks();
        let shared = codes(&new).shared_with(codes(&old));
        assert_eq!(shared, chunks.len(), "{what}: no chunk is copied");
        if let Layout::CodesAndHalf = layout {
            let (a, b) = (half(&new).unwrap(), half(&old).unwrap());
            assert_eq!(a.shared_with(b), b.weak_chunks().len(), "{what}: fp16");
        }
        assert!(
            t.bytes_held() < held * 3 / 2,
            "{what}: one copy of the codes"
        );
        // a view from before the merge answers as it did
        let again = view.search(&query, &params, &mut Scratch::new()).unwrap();
        assert_eq!(before, again, "{what}");
        assert_holds(&t, &live, &what);
        assert_image(&new, &what);
        // the shared chunks live as long as the new segment does
        drop((view, old));
        assert!(chunks.iter().all(|c| c.strong_count() == 1), "{what}");
        drop(new);
        drop(t);
        assert!(chunks.iter().all(|c| c.strong_count() == 0), "{what}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn many_insert_merges_with_deletes_do_not_grow() {
    for layout in [Layout::Centered, Layout::CodesAndHalf] {
        let t = tier(layout);
        let mut live = BTreeMap::new();
        let n = 16 * CHUNK_ROWS as i64;
        add(&t, &mut live, 0..n, 0);
        assert!(t.seal_now().unwrap());
        let mut next = n;
        let mut held = Vec::new();
        for generation in 0..50u64 {
            let what = format!("{layout:?} generation {generation}");
            let ids: Vec<i64> = live.keys().copied().collect();
            // a twentieth removed and replaced by new ids, and a twentieth updated
            for id in ids.iter().skip(generation as usize % 7).step_by(20) {
                assert!(t.delete(*id).unwrap());
                live.remove(id);
            }
            let updated: Vec<i64> = ids.iter().skip(11).step_by(20).copied().collect();
            add(
                &t,
                &mut live,
                updated.into_iter(),
                1_000_000 * (generation + 1),
            );
            let fresh = n - live.len() as i64;
            add(&t, &mut live, next..next + fresh, 0);
            next = live.keys().next_back().unwrap() + 1;
            assert!(t.seal_now().unwrap());
            assert!(t.merge_now().unwrap());
            let part = large_part(&t);
            assert_eq!(part.rows(), live.len(), "{what}");
            // at most a third more than the rows, the slot table, and a last chunk
            let bound =
                |width: usize| (part.rows() * 4 / 3 + 2 * CHUNK_ROWS) * width + 4 * part.rows();
            assert!(codes(&part).held_bytes() <= bound(DIM), "{what}: codes");
            if let Some(h) = half(&part) {
                assert!(h.held_bytes() <= bound(2 * DIM), "{what}: fp16");
            }
            held.push(t.bytes_held());
            if generation % 10 == 9 {
                assert_holds(&t, &live, &what);
                assert_image(&part, &what);
            }
        }
        let max = |r: std::ops::Range<usize>| *held[r].iter().max().unwrap();
        assert!(max(25..50) <= max(0..25) * 11 / 10, "{layout:?}: {held:?}");
    }
}
