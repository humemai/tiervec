//! The connections of a process on one database file share the segments of a graph table: what each of them finds (its own
//! uncommitted rows, an old snapshot, the rows of another file of the same name) and how much memory they hold. Run with
//! `--features sqlite-bundled,vtab`. The memory is what Rust's allocator holds, which is the index: SQLite's own pages are not in it.
#![cfg(feature = "vtab")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Barrier, Mutex};

use rusqlite::{Connection, params};
use tiervec::vtab::Upkeep;
use tiervec::{Config, SqliteIndex};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system allocator as it came
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size(), Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// the tests run one at a time: they count the memory of the process
static ONE: Mutex<()> = Mutex::new(());

const DIM: usize = 64;

fn blob(i: i64) -> Vec<u8> {
    let mut x = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    (0..DIM)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (((x >> 40) as f32 / (1u64 << 24) as f32) - 0.5).to_le_bytes()
        })
        .collect()
}

struct Files(Vec<PathBuf>);

impl Drop for Files {
    fn drop(&mut self) {
        for p in &self.0 {
            clean(p);
        }
    }
}

fn clean(path: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut p = path.to_path_buf().into_os_string();
        p.push(suffix);
        let _ = std::fs::remove_file(p);
    }
}

fn file(name: &str) -> (PathBuf, Files) {
    let p = std::env::temp_dir().join(format!("tiervec-shared-{name}-{}.db", std::process::id()));
    clean(&p);
    (p.clone(), Files(vec![p]))
}

fn open(path: &Path) -> Connection {
    let c = Connection::open(path).unwrap();
    c.pragma_update(None, "journal_mode", "WAL").unwrap();
    tiervec::vtab::register(&c).unwrap();
    c
}

fn add(c: &Connection, id: i64, of: i64) {
    c.execute(
        "INSERT INTO t(rowid, vector) VALUES (?1, ?2)",
        params![id, blob(of)],
    )
    .unwrap();
}

/// a graph table of the rows `1..=n`, the vector of row `i` that of `i + shift`
fn make(c: &Connection, n: i64, shift: i64) {
    c.execute_batch("CREATE VIRTUAL TABLE t USING vec1(vector); BEGIN")
        .unwrap();
    for i in 1..=n {
        add(c, i, i + shift);
    }
    c.execute_batch(
        "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\", distance:\"cos\"}'); COMMIT",
    )
    .unwrap();
}

fn hits(c: &Connection, of: i64, k: usize) -> Vec<i64> {
    let mut st = c.prepare_cached("SELECT rowid FROM t(?1, ?2)").unwrap();
    st.query_map(params![blob(of), k as i64], |r| r.get(0))
        .unwrap()
        .map(|x| x.unwrap())
        .collect()
}

fn first(c: &Connection, of: i64) -> i64 {
    hits(c, of, 1)[0]
}

#[test]
fn connections_that_share_the_segments_read_their_own_state() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (path, _files) = file("state");
    let writer = open(&path);
    make(&writer, 3000, 0);
    let old = open(&path);
    old.execute_batch("BEGIN").unwrap();
    assert_eq!(first(&old, 7), 7);
    // committed after the old snapshot: rows, a delete, and a seal and merge of the upkeep, so that the two states list other segments
    add(&writer, 10_000, 10_000);
    writer
        .execute_batch("DELETE FROM t WHERE rowid = 7; BEGIN")
        .unwrap();
    for i in 3001..=5500 {
        add(&writer, i, i);
    }
    writer.execute_batch("COMMIT").unwrap();
    assert!(Upkeep::new().maintain(&open(&path), "t").unwrap().sealed >= 1);
    // and not committed
    writer.execute_batch("BEGIN").unwrap();
    add(&writer, 20_000, 20_000);
    writer
        .execute_batch("DELETE FROM t WHERE rowid = 8")
        .unwrap();

    let readers = [open(&path), open(&path)];
    let start = Barrier::new(4);
    std::thread::scope(|s| {
        for c in readers {
            let start = &start;
            s.spawn(move || {
                start.wait();
                for _ in 0..100 {
                    assert_eq!(first(&c, 10_000), 10_000);
                    assert_ne!(first(&c, 7), 7);
                    assert_eq!(first(&c, 8), 8);
                    assert_ne!(first(&c, 20_000), 20_000);
                    assert_eq!(first(&c, 5400), 5400);
                }
            });
        }
        let start = &start;
        s.spawn(move || {
            start.wait();
            for _ in 0..100 {
                assert_eq!(first(&old, 7), 7);
                assert_eq!(first(&old, 8), 8);
                assert_ne!(first(&old, 10_000), 10_000);
                assert_ne!(first(&old, 20_000), 20_000);
                assert_ne!(first(&old, 5400), 5400);
            }
        });
        s.spawn(move || {
            start.wait();
            for round in 0..100 {
                assert_eq!(first(&writer, 20_000), 20_000);
                assert_ne!(first(&writer, 7), 7);
                assert_ne!(first(&writer, 8), 8);
                writer.execute_batch("SAVEPOINT s").unwrap();
                add(&writer, 30_000 + round, 30_000);
                assert_eq!(first(&writer, 30_000), 30_000 + round);
                writer.execute_batch("ROLLBACK TO s; RELEASE s").unwrap();
                assert_ne!(first(&writer, 30_000), 30_000 + round);
            }
            writer.execute_batch("ROLLBACK").unwrap();
            assert_eq!(first(&writer, 8), 8);
        });
    });
}

#[test]
fn four_connections_hold_one_copy_and_the_last_one_frees_it() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (path, _files) = file("memory");
    let rows = 50_000;
    make(&open(&path), rows, 0);
    let link = path.with_extension("link");
    let _ = std::fs::remove_file(&link);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&path, &link).unwrap();
    #[cfg(not(unix))]
    let link = path.clone();

    let search = |c: &Connection| {
        for i in 1..=20 {
            assert_eq!(first(c, i * 1000), i * 1000);
        }
    };
    let before = LIVE.load(Ordering::Relaxed);
    let one = open(&path);
    search(&one);
    let of_one = LIVE.load(Ordering::Relaxed) - before;
    // one of the other three comes by another path to the same file
    let more = [open(&path), open(&path), open(&link)];
    more.iter().for_each(search);
    let upkeep = Upkeep::new();
    upkeep.maintain(&open(&path), "t").unwrap();
    let of_four = LIVE.load(Ordering::Relaxed) - before;
    println!(
        "{rows} rows of {DIM}: one connection holds {of_one} bytes, four and an upkeep {of_four}"
    );
    assert!(
        of_one > rows as usize * DIM,
        "the segments are not counted: {of_one}"
    );
    assert!(of_four < of_one + of_one / 5, "{of_one} {of_four}");
    drop((one, more, upkeep));
    let left = LIVE.load(Ordering::Relaxed).saturating_sub(before);
    println!("after the last one closed: {left} bytes");
    assert!(left < of_one / 10, "{left} of {of_one}");
    let _ = std::fs::remove_file(path.with_extension("link"));
}

#[test]
fn a_merge_leaves_no_old_segments_behind() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (path, _files) = file("merge");
    let c = open(&path);
    make(&c, 20_000, 0);
    c.execute_batch("BEGIN").unwrap();
    for i in 20_001..=23_000 {
        add(&c, i, i);
    }
    c.execute_batch("COMMIT").unwrap();
    // sealed by a handle of the adapter, which does not merge: two segments
    let other = open(&path);
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    let ix = SqliteIndex::open(&other, "t", cfg).unwrap();
    assert!(ix.seal(&other).unwrap());
    assert_eq!(ix.segment_count(&other).unwrap(), 2);
    let reader = open(&path);
    let before = LIVE.load(Ordering::Relaxed);
    assert_eq!(first(&reader, 22_000), 22_000);
    let two = LIVE.load(Ordering::Relaxed) - before;
    assert!(ix.merge_now(&other).unwrap());
    assert_eq!(ix.segment_count(&other).unwrap(), 1);
    drop(ix);
    for _ in 0..3 {
        assert_eq!(first(&reader, 22_000), 22_000);
    }
    let one = LIVE.load(Ordering::Relaxed) - before;
    println!("before the merge {two} bytes, after it {one}");
    assert!(one < two + two / 2, "{two} {one}");
}

#[test]
fn another_database_of_the_same_table_name_has_its_own_handle() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // two in memory
    let [a, b] = [0, 1000].map(|shift| {
        let c = Connection::open_in_memory().unwrap();
        tiervec::vtab::register(&c).unwrap();
        make(&c, 500, shift);
        c
    });
    assert_eq!(first(&b, 1400), 400);
    assert_eq!(first(&a, 400), 400);
    // a file that is deleted and made again while a connection of the old one is open
    let (path, _files) = file("again");
    let old = open(&path);
    make(&old, 500, 0);
    assert_eq!(first(&old, 400), 400);
    clean(&path);
    let new = open(&path);
    make(&new, 500, 1000);
    assert_eq!(first(&new, 1400), 400);
}

#[test]
fn a_k_of_every_row_gives_every_row_at_any_size() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let c = Connection::open_in_memory().unwrap();
    tiervec::vtab::register(&c).unwrap();
    make(&c, 3000, 0);
    for k in [3000, 4000] {
        let mut got = hits(&c, 1, k);
        got.sort_unstable();
        assert_eq!(got, (1..=3000).collect::<Vec<_>>(), "K = {k}");
    }
    // rows that are all the same: a graph of them may not lead to every one
    c.execute_batch("BEGIN").unwrap();
    for i in 1..=3000 {
        c.execute(
            "UPDATE t SET vector = ?1 WHERE rowid = ?2",
            params![blob(i % 3), i],
        )
        .unwrap();
    }
    c.execute_batch("INSERT INTO t(cmd, arg) VALUES ('rebuild', NULL); COMMIT")
        .unwrap();
    assert_eq!(hits(&c, 1, 3000).len(), 3000);
}
