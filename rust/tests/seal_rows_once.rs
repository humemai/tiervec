//! Issue #703: a seal builds its graph from the rows of the frozen tail where they lie. A copy of the rows of their own (one array of all the
//! vectors, as the seal made before) is a third copy beside the tail and the builder's own, and at 1M rows of 768 floats it was 2.9 GiB at
//! the peak. The test counts the large allocations that a seal makes: none may be as large as the vectors of the rows.

#![cfg(not(any(loom, shuttle)))]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use tiervec::{Config, Metric, SumOrder, TieredIndex, VectorStorage};

const DIM: usize = 256;
const ROWS: usize = 8_000;

/// the number of allocations of at least `THRESHOLD` bytes since it was last read; 0 threshold counts nothing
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
        // a buffer that grows past the threshold is a large allocation too
        let threshold = THRESHOLD.load(Ordering::Relaxed);
        if new >= threshold && l.size() < threshold {
            LARGE.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

fn vector(id: usize) -> Vec<f32> {
    let mut z = id as u64;
    (0..DIM)
        .map(|_| {
            z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((x >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

#[test]
fn a_seal_makes_no_copy_of_all_the_vectors_of_its_rows() {
    let mut cfg = Config::defaults();
    cfg.graph.m = 8;
    cfg.graph.ef_construction = 32;
    cfg.vector_storage = VectorStorage::Heap;
    cfg.build_threads = 1;
    cfg.small_limit = 0;
    cfg.tail_limit = ROWS as u32 + 10;
    let t = TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap();
    for id in 0..ROWS {
        t.add(id as i64, &vector(id)).unwrap();
    }
    let vectors = ROWS * DIM * 4; // 8 MB
    LARGE.store(0, Ordering::Relaxed);
    THRESHOLD.store(vectors, Ordering::Relaxed);
    t.seal_now().unwrap();
    THRESHOLD.store(usize::MAX, Ordering::Relaxed);
    let large = LARGE.load(Ordering::Relaxed);
    assert_eq!(t.segment_count(), 1);
    // three buffers of that size are the builder's own array (it grows to the size, one count), its segment and the hand-over; a copy of the rows for
    // the build was a fourth (measured: 4 before the rows were read in place, 3 after)
    assert!(
        large <= 3,
        "{large} allocations of {vectors} bytes or more during a seal of {ROWS} rows"
    );
}
