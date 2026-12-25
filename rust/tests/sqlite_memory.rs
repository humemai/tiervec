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
/// rows of each of the two segments of the scan test: the table (2 x this x 3 KB) is much larger than the step of the release
const SCAN_HALF: usize = 6_000;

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
    let tx = c.unchecked_transaction().unwrap();
    {
        let mut st = c.prepare("INSERT INTO h (id, v) VALUES (?1, ?2)").unwrap();
        for id in from..to {
            st.execute(rusqlite::params![id as i64, vector(id as u64)])
                .unwrap();
        }
    }
    tx.commit().unwrap();
}

// the SQLite high-water mark is the process's: the two tests run one after the other
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn a_seal_and_a_merge_hold_the_rows_of_their_segment_once() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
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

/// Issue #734, second part: the scan of a merge (and of a seal) reads the rows through the connection's page cache. On a connection that has
/// not got them and whose cache may hold the whole table, the pages of the scan were kept until the scan ended, beside the array of the
/// rows (0.57 GB of a 1.25 GB peak at 100,000 rows of 768 floats). The scans give their clean pages back as they go, so the cache grows
/// by a few megabytes, not by the table. The test reads SQLite's own high-water mark of the memory that it has allocated (the page cache
/// included) for the plan of the merge; the seal is printed, not asserted (its count query reads the whole host table once, before the array).
#[test]
fn the_scan_of_a_merge_does_not_keep_the_table_in_the_page_cache() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("TMPDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let path = dir.join(format!("tiervec-scan-{}.db", std::process::id()));
    let files = |p: &std::path::Path| {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut f = p.to_path_buf().into_os_string();
            f.push(suffix);
            let _ = std::fs::remove_file(f);
        }
    };
    files(&path);
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.graph.m = 12;
    cfg.graph.ef_construction = 60;
    cfg.build_threads = 1;
    {
        let c = Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
            .unwrap();
        fill(&c, 0, SCAN_HALF);
        let ix =
            SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, cfg.clone()).unwrap();
        assert!(ix.seal(&c).unwrap());
        // the second half is the tail that the seal below reads
        fill(&c, SCAN_HALF, 2 * SCAN_HALF);
    }
    let table = 2 * SCAN_HALF * DIM * 4;
    // a new connection: its cache is cold, and it may grow to four times the table
    let c = Connection::open(&path).unwrap();
    c.pragma_update(None, "cache_size", -((table * 4 / 1024) as i64))
        .unwrap();
    let ix = SqliteIndex::open(&c, "ix", cfg).unwrap();
    // the most that SQLite's memory grew over its start while `step` ran
    let grew_in = |step: &mut dyn FnMut()| -> usize {
        // SAFETY: the calls take no pointer
        let now = unsafe {
            rusqlite::ffi::sqlite3_memory_highwater(1);
            rusqlite::ffi::sqlite3_memory_used()
        };
        step();
        // SAFETY: as above
        let high = unsafe { rusqlite::ffi::sqlite3_memory_highwater(0) };
        (high - now).max(0) as usize
    };
    let mut seal = None;
    let grew_seal = grew_in(&mut || seal = Some(ix.prepare_seal(&c).unwrap().unwrap()));
    assert!(ix.publish(&c, &seal.unwrap()).unwrap());
    let mut merge = None;
    let grew_merge = grew_in(&mut || merge = Some(ix.prepare_merge(&c, false).unwrap().unwrap()));
    assert!(ix.publish_merge(&c, &merge.unwrap()).unwrap());
    println!(
        "table {table}: SQLite memory grew by {grew_seal} at most during the plan of the seal ({:.2} of the rows read) and by {grew_merge} during the plan of the merge ({:.2} of the table)",
        grew_seal as f64 / (table / 2) as f64,
        grew_merge as f64 / table as f64
    );
    drop(ix);
    drop(c);
    files(&path);
    assert!(
        grew_merge <= table / 2,
        "the scan of a merge brought {grew_merge} bytes into the page cache, the table is {table}"
    );
}

/// Issue #747: the publish of a seal reads every planned row of a host column again, to see that it still holds what the plan read. Those
/// reads give their pages back as they go, as the scan of the build does: a first load on a connection with a large cache ended with a copy
/// of the whole table in that cache, beside the new segment.
#[test]
fn the_publish_of_a_seal_does_not_keep_the_table_in_the_page_cache() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("TMPDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let path = dir.join(format!("tiervec-publish-{}.db", std::process::id()));
    let files = |p: &std::path::Path| {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut f = p.to_path_buf().into_os_string();
            f.push(suffix);
            let _ = std::fs::remove_file(f);
        }
    };
    files(&path);
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.graph.m = 12;
    cfg.graph.ef_construction = 60;
    cfg.build_threads = 1;
    // several times the growth from which the publish gives pages back
    let rows = 4 * SCAN_HALF;
    {
        let c = Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
            .unwrap();
        fill(&c, 0, rows);
        SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, cfg.clone()).unwrap();
    }
    let table = rows * DIM * 4;
    let c = Connection::open(&path).unwrap();
    c.pragma_update(None, "cache_size", -((table * 4 / 1024) as i64))
        .unwrap();
    let ix = SqliteIndex::open(&c, "ix", cfg).unwrap();
    let mut plan = ix.prepare_seal(&c).unwrap().unwrap();
    // the image is written before the measurement: the publish then only reads
    assert!(ix.stage_seal(&c, &mut plan).unwrap());
    // SAFETY: the calls take no pointer
    let now = unsafe {
        rusqlite::ffi::sqlite3_memory_highwater(1);
        rusqlite::ffi::sqlite3_memory_used()
    };
    assert!(ix.publish(&c, &plan).unwrap());
    // SAFETY: as above
    let grew = (unsafe { rusqlite::ffi::sqlite3_memory_highwater(0) } - now).max(0) as usize;
    println!(
        "table {table}: SQLite memory grew by {grew} at most during the publish ({:.2} of the table)",
        grew as f64 / table as f64
    );
    drop(plan);
    drop(ix);
    drop(c);
    files(&path);
    assert!(
        grew <= table * 3 / 4,
        "the publish brought {grew} bytes into the page cache, the table is {table}"
    );
}
