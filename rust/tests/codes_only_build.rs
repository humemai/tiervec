//! Issue #784: a build of an index that keeps the codes alone (`graph.sq8Only`) holds no fp32 row. It held every row of the segment that it
//! built in fp32 (`4 * dim` bytes a row) beside the codes. The test counts the bytes that the program has requested from the allocator and not
//! freed. Each bound on the peak of a step over its start lies below what the step held with the fp32 rows.

#![cfg(not(any(loom, shuttle)))]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use tiervec::{Config, IdVector, MergeMode, Metric, SumOrder, TieredIndex, VectorStorage};

const DIM: usize = 1024;
/// a power of two, so that the arrays that the builder grows end at their size and not above it
const ROWS: usize = 1024;
/// the fp32 rows of one segment of `ROWS` rows
const FP32: usize = 4 * DIM * ROWS;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

struct Counting;

fn grew(by: usize) {
    let now = NOW.fetch_add(by, Ordering::Relaxed) + by;
    PEAK.fetch_max(now, Ordering::Relaxed);
}

// SAFETY: every call goes to the system allocator; the counters are atomics.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        grew(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        grew(l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        NOW.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        if new >= l.size() {
            grew(new - l.size());
        } else {
            NOW.fetch_sub(l.size() - new, Ordering::Relaxed);
        }
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

// the counters are the process's: the tests run one after the other
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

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

/// runs `step` and returns the most bytes that the program held above what it held at the start
fn peak_over(step: impl FnOnce()) -> usize {
    let start = NOW.load(Ordering::Relaxed);
    PEAK.store(start, Ordering::Relaxed);
    step();
    PEAK.load(Ordering::Relaxed).saturating_sub(start)
}

fn config(centered: bool, mode: MergeMode) -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.m = 8;
    cfg.graph.ef_construction = 32;
    cfg.graph.sq8 = true;
    cfg.graph.sq8_only = true;
    cfg.graph.sq8_centered = Some(centered);
    cfg.vector_storage = VectorStorage::Heap;
    cfg.merge_mode = mode;
    cfg.build_threads = 1;
    cfg.small_limit = 100;
    cfg.tail_limit = 2 * ROWS as u32;
    cfg.tail_age_ms = 0;
    cfg.merge_trigger_ratio = 0.0;
    cfg
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_codes_only_seal_rebuild_and_merge_hold_no_fp32_rows() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    for centered in [false, true] {
        for mode in [MergeMode::Rebuild, MergeMode::Insert] {
            let cfg = config(centered, mode);
            let t = TieredIndex::create_with(DIM, Metric::Cosine, cfg, SumOrder::Scalar).unwrap();
            let rebuild = peak_over(|| {
                t.rebuild_from((0..ROWS).map(|i| IdVector {
                    id: i as i64,
                    v: vector(i),
                }))
                .unwrap();
            });
            for id in ROWS..ROWS + ROWS / 2 {
                t.add(id as i64, &vector(id)).unwrap();
            }
            // the tail holds its rows before the seal starts: they are not counted
            let seal = peak_over(|| assert!(t.seal_now().unwrap()));
            assert_eq!(t.segment_count(), 2);
            let merge = peak_over(|| assert!(t.merge_now().unwrap()));
            assert_eq!((t.segment_count(), t.len()), (1, ROWS + ROWS / 2));
            let what = format!("centered {centered} {mode:?}");
            println!("{what}: fp32 {FP32}: rebuild {rebuild}, seal {seal}, merge {merge}");
            assert!(rebuild < FP32 * 3 / 2, "{what}: a rebuild held {rebuild}");
            assert!(seal < FP32 * 3 / 4, "{what}: a seal held {seal}");
            assert!(merge < FP32 * 2, "{what}: a merge held {merge}");
        }
    }
}

/// the SQLite adapter, over a host column and with its own vectors
#[cfg(feature = "sqlite")]
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_codes_only_seal_and_merge_of_the_sqlite_adapter_hold_no_fp32_rows() {
    use rusqlite::Connection;
    use tiervec::SqliteIndex;

    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let blob = |id: usize| -> Vec<u8> { vector(id).iter().flat_map(|x| x.to_le_bytes()).collect() };
    for (centered, over_host) in [(false, true), (true, true), (false, false), (true, false)] {
        let cfg = config(centered, MergeMode::Rebuild);
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
            .unwrap();
        let ix = if over_host {
            SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, cfg).unwrap()
        } else {
            SqliteIndex::create(&c, "ix", DIM, Metric::Cosine, cfg).unwrap()
        };
        let fill = |from: usize, to: usize| {
            let tx = c.unchecked_transaction().unwrap();
            for id in from..to {
                if over_host {
                    c.execute(
                        "INSERT INTO h (id, v) VALUES (?1, ?2)",
                        rusqlite::params![id as i64, blob(id)],
                    )
                    .unwrap();
                } else {
                    ix.add(&c, id as i64, &vector(id)).unwrap();
                }
            }
            tx.commit().unwrap();
        };
        fill(0, ROWS);
        let seal = peak_over(|| assert!(ix.seal(&c).unwrap()));
        fill(ROWS, ROWS + ROWS / 2);
        assert!(ix.seal(&c).unwrap());
        assert_eq!(ix.segment_count(&c).unwrap(), 2);
        let merge = peak_over(|| assert!(ix.merge_now(&c).unwrap()));
        assert_eq!(ix.segment_count(&c).unwrap(), 1);
        let what = format!("centered {centered} over a host column {over_host}");
        println!("{what}: fp32 {FP32}: seal {seal}, merge {merge}");
        assert!(seal < FP32 * 5 / 4, "{what}: a seal held {seal}");
        assert!(merge < FP32 * 2, "{what}: a merge held {merge}");
    }
}
