//! The staging of a segment image and the cleanup of old images are many short write transactions. A waiting writer of SQLite polls, so
//! the lock has to stay free between two of them for about as long as the last one held it. Run with `--features sqlite-bundled`.
#![cfg(feature = "sqlite")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::limits::Limit;
use rusqlite::{Connection, params};
use tiervec::{Config, MergeMode, MergePlan, Metric, SqliteIndex};

const DIM: usize = 32;

fn blob(i: u64) -> Vec<u8> {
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

struct Db {
    path: PathBuf,
    /// the maintenance connection: small image parts, and each write of one made slow, so that a step is many transactions of some
    /// milliseconds on any machine
    c: Connection,
    ix: SqliteIndex,
    /// removes the files: the last field, so that the connection is closed by then (Windows removes no open file)
    _files: Files,
}

struct Files(PathBuf);

impl Drop for Files {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut p = self.0.clone().into_os_string();
            p.push(suffix);
            let _ = std::fs::remove_file(p);
        }
    }
}

fn connect(path: &PathBuf) -> Connection {
    let c = Connection::open(path).unwrap();
    c.pragma_update(None, "journal_mode", "WAL").unwrap();
    c.pragma_update(None, "synchronous", "NORMAL").unwrap();
    c
}

fn insert(c: &Connection, ids: std::ops::Range<i64>) {
    c.execute_batch("BEGIN").unwrap();
    for i in ids {
        c.execute("INSERT INTO h VALUES (?1, ?2)", params![i, blob(i as u64)])
            .unwrap();
    }
    c.execute_batch("COMMIT").unwrap();
}

/// two sealed segments, ready to be merged
fn db(name: &str) -> (Db, MergePlan) {
    let path = std::env::temp_dir().join(format!("tiervec-pace-{}-{name}.db", std::process::id()));
    let c = connect(&path);
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    // small parts, for the images of the merge's inputs too
    c.set_limit(Limit::SQLITE_LIMIT_LENGTH, 8192).unwrap();
    insert(&c, 0..3000);
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.graph.sq8_only = true;
    cfg.merge_mode = MergeMode::Insert;
    let ix = SqliteIndex::create_over(&c, "i", "h", "v", DIM, Metric::L2, cfg).unwrap();
    assert!(ix.seal(&c).unwrap());
    insert(&c, 3000..4500);
    assert!(ix.seal(&c).unwrap());
    let plan = ix.prepare_merge(&c, true).unwrap().unwrap();
    slow(&c);
    let files = Files(path.clone());
    (
        Db {
            path,
            c,
            ix,
            _files: files,
        },
        plan,
    )
}

/// makes every written and every deleted image part take some milliseconds on this connection
fn slow(c: &Connection) {
    for (trigger, event) in [("slow_in", "INSERT"), ("slow_out", "DELETE")] {
        c.execute_batch(&format!(
            "CREATE TEMP TRIGGER {trigger} AFTER {event} ON main.i_tv_img BEGIN
                 SELECT count(*) FROM (WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 60000) SELECT x FROM n);
             END"
        ))
        .unwrap();
    }
}

/// (whether a paced transaction starts, when), as the check hook hears them
type Events = Arc<Mutex<Vec<(bool, Instant)>>>;

fn record(ix: &SqliteIndex) -> Events {
    let events: Events = Arc::default();
    let seen = Arc::clone(&events);
    ix.on_maintenance_check(move |phase| {
        if phase == "write" || phase == "written" {
            seen.lock()
                .unwrap()
                .push((phase == "write", Instant::now()));
        }
    });
    events
}

/// takes the events and checks them: one transaction at a time, and before each a gap of at least the time the one before it held the
/// lock, between 1 ms and 100 ms
fn check(events: &Events, step: &str) {
    let events = std::mem::take(&mut *events.lock().unwrap());
    let holds: Vec<(Instant, Instant)> = events
        .chunks(2)
        .map(|pair| {
            assert!(pair[0].0 && !pair[1].0, "{step}: two transactions at once");
            (pair[0].1, pair[1].1)
        })
        .collect();
    assert!(holds.len() > 10, "{step}: {} transactions", holds.len());
    for two in holds.windows(2) {
        let held = two[0].1 - two[0].0;
        let free = two[1].0 - two[0].1;
        // some milliseconds less: the hook's times are just outside the ones that the pause is made from, and a busy machine can stop
        // the thread in between
        let least = held
            .min(Duration::from_millis(100))
            .saturating_sub(Duration::from_millis(3));
        assert!(free >= least, "{step}: held {held:?}, then free {free:?}");
    }
}

/// Every transaction of a step is followed by a pause of at least the time that it held the lock.
#[test]
fn the_lock_stays_free_between_two_transactions_for_as_long_as_it_was_held() {
    let (d, mut plan) = db("gaps");
    let events = record(&d.ix);
    assert!(d.ix.stage_merge(&d.c, &mut plan).unwrap());
    check(&events, "staging");
    assert!(d.ix.publish_merge(&d.c, &plan).unwrap());
    check(&events, "cleanup");
}

/// A seal staging on one thread and the cleanup of a merge on another take turns: the gaps of one are not filled by the other.
#[test]
fn two_maintenance_threads_of_a_handle_leave_the_gaps_too() {
    let (d, mut merge) = db("two");
    insert(&d.c, 4500..6000);
    let mut seal = d.ix.prepare_seal(&d.c).unwrap().unwrap();
    assert!(d.ix.stage_merge(&d.c, &mut merge).unwrap());
    let other = connect(&d.path);
    other.set_limit(Limit::SQLITE_LIMIT_LENGTH, 8192).unwrap();
    slow(&other);
    let events = record(&d.ix);
    let both = std::sync::Barrier::new(2);
    let (ix, both, seal) = (&d.ix, &both, &mut seal);
    std::thread::scope(|s| {
        s.spawn(move || {
            both.wait();
            assert!(ix.stage_seal(&other, seal).unwrap());
        });
        both.wait();
        assert!(ix.publish_merge(&d.c, &merge).unwrap());
    });
    check(&events, "a seal staging beside a merge cleanup");
}

/// the pauses of SQLite's own busy handler (`sqlite3_busy_timeout`), in ms: it is rebuilt here so that its polls can be counted
const DELAYS: [u64; 12] = [1, 2, 5, 10, 15, 20, 25, 25, 25, 50, 50, 100];
static POLLS: AtomicU64 = AtomicU64::new(0);

fn busy(polls: i32) -> bool {
    POLLS.store(polls as u64 + 1, Ordering::SeqCst);
    let at = (polls as usize).min(DELAYS.len() - 1);
    std::thread::sleep(Duration::from_millis(DELAYS[at]));
    polls < 100
}

/// A writer that polls as SQLite's `busy_timeout` does keeps writing while a large image is staged and old ones are deleted.
#[test]
fn a_writer_with_a_busy_timeout_gets_the_lock_during_a_staging_and_a_cleanup() {
    let (d, mut plan) = db("writer");
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let (path, stop) = (d.path.clone(), Arc::clone(&stop));
        std::thread::spawn(move || {
            let mut c = connect(&path);
            c.busy_handler(Some(busy)).unwrap();
            // (writes, the most polls that one took)
            let (mut writes, mut most) = (0i64, 0);
            while !stop.load(Ordering::SeqCst) {
                POLLS.store(0, Ordering::SeqCst);
                c.execute(
                    "INSERT INTO h VALUES (?1, ?2)",
                    params![10_000 + writes, blob(writes as u64)],
                )
                .unwrap();
                most = most.max(POLLS.load(Ordering::SeqCst));
                writes += 1;
                std::thread::sleep(Duration::from_millis(3));
            }
            (writes, most)
        })
    };
    let start = Instant::now();
    assert!(d.ix.stage_merge(&d.c, &mut plan).unwrap());
    assert!(d.ix.publish_merge(&d.c, &plan).unwrap());
    let took = start.elapsed();
    stop.store(true, Ordering::SeqCst);
    let (writes, most) = writer.join().unwrap();
    // about every second poll finds the lock free: 20 polls are more than a second, and the chance of that many failed ones in a row is one in a million
    assert!(writes > 5, "{writes} writes in {took:?}");
    assert!(
        most <= 20,
        "a write took {most} polls ({writes} writes in {took:?})"
    );
}
