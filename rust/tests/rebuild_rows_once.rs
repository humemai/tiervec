//! A rebuild that holds its rows as fp16 and codes cuts them into the sets of its segments without a second copy of the rows that are not cut
//! yet. Cut from the front, the first set of `s` left the other `s - 1` to be copied to an allocation of their own (almost twice the rows at
//! once), and so on for every segment. The test counts the large allocations of a rebuild of 8 segments: none may be as large as half of one
//! of its arrays of rows.

#![cfg(not(any(loom, shuttle)))]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use tiervec::{Config, IdVector, Metric, SumOrder, TieredIndex, VectorStorage};

const DIM: usize = 256;
const ROWS: usize = 8_000;
const SEGMENT_ROWS: usize = 1_000;

/// an allocation of at least `THRESHOLD` bytes is counted; a buffer that grows where it is (`realloc`) is not
static THRESHOLD: AtomicUsize = AtomicUsize::new(usize::MAX);
static LARGE: AtomicUsize = AtomicUsize::new(0);

struct Counting;

// SAFETY: every call goes to the system allocator; the counters are atomics.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if l.size() >= THRESHOLD.load(Ordering::Relaxed) {
            LARGE.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

fn record(id: usize) -> IdVector {
    let mut z = id as u64;
    let v = (0..DIM)
        .map(|_| {
            z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((x >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect();
    IdVector { id: id as i64, v }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_rebuild_copies_no_rows_that_it_has_not_cut_yet() {
    let mut cfg = Config::defaults();
    cfg.graph.m = 8;
    cfg.graph.ef_construction = 32;
    cfg.graph.sq8 = true;
    cfg.graph.fp16 = true;
    cfg.vector_storage = VectorStorage::Heap;
    cfg.build_threads = 1;
    cfg.max_segment_rows = SEGMENT_ROWS as u32;
    cfg.max_segments = 100;
    let t = TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap();
    LARGE.store(0, Ordering::Relaxed);
    THRESHOLD.store(ROWS * DIM, Ordering::Relaxed); // half of the fp16 array of all rows
    t.rebuild_from((0..ROWS).map(record)).unwrap();
    THRESHOLD.store(usize::MAX, Ordering::Relaxed);
    assert_eq!(t.segment_count(), ROWS / SEGMENT_ROWS);
    assert_eq!(LARGE.load(Ordering::Relaxed), 0);
}
