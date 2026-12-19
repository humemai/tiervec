//! Issue #734: a seal and a merge of the SQLite adapter hold the rows of their segment once. Before, a merge of N rows held them four times
//! (a buffer a row as the SQLite read made them, a second one in stored form, the builder's own array, and the image), which at 100,000 rows of
//! 768 floats was most of a 2.9 GB peak. The test counts the bytes that the program has requested from the allocator and not freed (the
//! count does not depend on the system allocator, on the threads, or on what the allocator keeps), and asserts the peak of each step over
//! its start, in multiples of the size of the rows of the step.
#![cfg(feature = "sqlite")]
#![cfg(not(any(loom, shuttle)))]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use rusqlite::Connection;
use tiervec::{Config, Metric, SqliteIndex};

const DIM: usize = 768;
const HALF: usize = 3_000;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

struct Counting;

fn grow(by: usize) {
    let now = NOW.fetch_add(by, Ordering::Relaxed) + by;
    PEAK.fetch_max(now, Ordering::Relaxed);
}

// SAFETY: every call goes to the system allocator; the counters are atomics.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        grow(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        grow(l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        NOW.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        if new >= l.size() {
            grow(new - l.size());
        } else {
            NOW.fetch_sub(l.size() - new, Ordering::Relaxed);
        }
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

fn vector(i: u64) -> Vec<u8> {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    (0..DIM)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (((x >> 40) as f32 / (1u64 << 24) as f32) - 0.5).to_le_bytes()
        })
        .collect()
}

/// runs `step` and returns the most bytes that the program held above what it held at the start
fn peak_over<T>(step: impl FnOnce() -> T) -> (usize, T) {
    let start = NOW.load(Ordering::Relaxed);
    PEAK.store(start, Ordering::Relaxed);
    let out = step();
    (PEAK.load(Ordering::Relaxed).saturating_sub(start), out)
}

fn fill(c: &Connection, from: usize, to: usize) {
    let mut st = c.prepare("INSERT INTO h (id, v) VALUES (?1, ?2)").unwrap();
    for id in from..to {
        st.execute(rusqlite::params![id as i64, vector(id as u64)])
            .unwrap();
    }
}

#[test]
fn a_seal_and_a_merge_hold_the_rows_of_their_segment_once() {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.graph.m = 12;
    cfg.graph.ef_construction = 60;
    cfg.build_threads = 1;
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    fill(&c, 0, HALF);
    let ix = SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, cfg).unwrap();
    let raw = HALF * DIM * 4;

    let (seal, sealed) = peak_over(|| ix.seal(&c).unwrap());
    assert!(sealed);
    fill(&c, HALF, 2 * HALF);
    let (seal2, sealed) = peak_over(|| ix.seal(&c).unwrap());
    assert!(sealed);
    assert_eq!(ix.segment_count(&c).unwrap(), 2);
    let (merge, merged) = peak_over(|| ix.merge_now(&c).unwrap());
    assert!(merged);
    assert_eq!(ix.segment_count(&c).unwrap(), 1);
    println!(
        "raw {raw}: seal {seal} ({:.2}), seal {seal2}, merge {merge} ({:.2} of the rows of the merge)",
        seal as f64 / raw as f64,
        merge as f64 / (2 * raw) as f64
    );
    // the rows once, with the codes, the lists and the image beside them. The copies that the SQLite read and the stored form made came to
    // more than three times the rows
    let bound = |rows: usize| rows * DIM * 4 * 18 / 10;
    assert!(
        seal <= bound(HALF),
        "a seal held {seal} bytes more, the rows are {raw}"
    );
    assert!(
        seal2 <= bound(HALF),
        "a seal held {seal2} bytes more, the rows are {raw}"
    );
    assert!(
        merge <= bound(2 * HALF),
        "a merge held {merge} bytes more, its rows are {}",
        2 * raw
    );
}
