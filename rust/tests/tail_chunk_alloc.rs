//! An `add` that starts a chunk of the tail must not clear the chunk's large arrays: it holds the write lock. The large arrays are mapped
//! memory, which the system zeroes as it is written, so they do not pass through the allocator. Counted, not timed.
#![cfg(not(any(loom, shuttle, miri)))]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use tiervec::{Config, Metric, TieredIndex};

struct Counting;

thread_local! {
    /// the allocations of a mebibyte or more that this thread has made
    static LARGE: Cell<usize> = const { Cell::new(0) };
}

fn note(size: usize) {
    if size >= 1 << 20 {
        let _ = LARGE.try_with(|n| n.set(n.get() + 1));
    }
}

// SAFETY: every call goes to the system allocator as it came
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        // SAFETY: the caller's
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        // SAFETY: the caller's
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        note(size);
        // SAFETY: the caller's
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const DIM: usize = 768;

#[test]
fn an_add_that_starts_a_chunk_allocates_no_large_array() {
    let mut cfg = Config::defaults();
    cfg.tail_quant = Some(tiervec::Quant::Sq8);
    // no seal: the tail grows through every chunk size, past the first of the largest ones
    cfg.tail_limit = 100_000;
    cfg.tail_age_ms = 0;
    let index = TieredIndex::create(DIM, Metric::L2, cfg).unwrap();
    let mut row = vec![0.0f32; DIM];
    let before = LARGE.with(Cell::get);
    for id in 0..9000 {
        row[id as usize % DIM] = 1.0 + id as f32;
        index.add(id, &row).unwrap();
    }
    assert_eq!(LARGE.with(Cell::get) - before, 0);
    assert_eq!(index.len(), 9000);
}
