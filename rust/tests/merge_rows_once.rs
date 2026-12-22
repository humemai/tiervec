//! Issue #752: a merge of fp16 segments widens a row when its build takes it. It made an fp32 copy of every row of its inputs first and held
//! it for the whole build, beside the builder's own fp32 copy: `4 * dim` bytes a row more at the peak (3 GiB at 1M rows of 768 floats), which
//! is what the tier held after a stream of changes plus what its next merge added. The test counts the bytes that the merge has allocated at
//! its peak, above what the tier held before it.

#![cfg(not(any(loom, shuttle)))]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use tiervec::{Config, Metric, SumOrder, TieredIndex, VectorStorage};

const DIM: usize = 1024;
/// a power of two, so that the arrays that the builder grows end at their size and not above it
const ROWS: usize = 4096;

static HELD: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

struct Counting;

fn grew(by: usize) {
    let now = HELD.fetch_add(by, Ordering::Relaxed) + by;
    PEAK.fetch_max(now, Ordering::Relaxed);
}

// SAFETY: every call goes to the system allocator; the counters are atomics.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        grew(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        HELD.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        if new > l.size() {
            grew(new - l.size());
        } else {
            HELD.fetch_sub(l.size() - new, Ordering::Relaxed);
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
fn a_merge_of_fp16_segments_holds_no_fp32_copy_of_its_inputs() {
    let mut cfg = Config::defaults();
    cfg.graph.m = 8;
    cfg.graph.ef_construction = 32;
    cfg.graph.sq8 = true;
    cfg.graph.fp16 = true;
    cfg.vector_storage = VectorStorage::Heap;
    cfg.build_threads = 1;
    cfg.small_limit = 0;
    cfg.tail_limit = ROWS as u32;
    let t = TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap();
    // a stream of changes: two sealed segments, with rows of the first replaced and deleted
    for id in 0..ROWS / 2 {
        t.add(id as i64, &vector(id)).unwrap();
    }
    t.seal_now().unwrap();
    for id in ROWS / 2..ROWS + 200 {
        t.add(id as i64, &vector(id)).unwrap();
    }
    for id in 0..100 {
        t.add(id as i64, &vector(id + 10 * ROWS)).unwrap();
    }
    for id in 100..300 {
        assert!(t.delete(id as i64).unwrap());
    }
    t.seal_now().unwrap();
    assert_eq!((t.segment_count(), t.len()), (2, ROWS));

    let before = HELD.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    assert!(t.merge_now().unwrap());
    let extra = PEAK.load(Ordering::Relaxed) - before;
    assert_eq!((t.segment_count(), t.len()), (1, ROWS));
    println!(
        "a merge of {ROWS} rows: {} bytes a row at its peak",
        extra / ROWS
    );
    // the builder holds the fp32 row and its codes (5 * dim), and the file image that it writes holds the fp16 row and the codes (3 * dim);
    // the copy was 4 * dim more
    assert!(
        extra < ROWS * DIM * 10,
        "a merge of {ROWS} rows held {extra} bytes more at its peak"
    );
}
