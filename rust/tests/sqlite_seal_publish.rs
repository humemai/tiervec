//! The publish of a seal over a host column checks the planned rows before it takes the write lock, and under the lock only what changed
//! since. It must leave what the full check under the lock leaves, which is what a publish inside the host's transaction does.
//! Run with `--features sqlite-bundled`.
#![cfg(feature = "sqlite")]

use std::path::PathBuf;
use std::time::Duration;

use rusqlite::{Connection, params};
use tiervec::{Config, Metric, Scratch, SealPlan, SqliteIndex};

const DIM: usize = 16;

fn vector(i: u64) -> Vec<f32> {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    (0..DIM)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            ((x >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        })
        .collect()
}

fn blob(i: u64) -> Vec<u8> {
    vector(i).iter().flat_map(|x| x.to_le_bytes()).collect()
}

struct Db {
    path: PathBuf,
    c: Connection,
    ix: SqliteIndex,
}

impl Drop for Db {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut p = self.path.clone().into_os_string();
            p.push(suffix);
            let _ = std::fs::remove_file(p);
        }
    }
}

fn config() -> Config {
    let mut c = Config::defaults();
    c.graph.sq8 = true;
    c.graph.sq8_only = true;
    c.build_threads = 1;
    c
}

fn connect(path: &PathBuf) -> Connection {
    let c = Connection::open(path).unwrap();
    c.pragma_update(None, "journal_mode", "WAL").unwrap();
    c.busy_timeout(Duration::from_secs(60)).unwrap();
    c
}

fn put(c: &Connection, id: i64, seed: u64) {
    c.execute(
        "INSERT INTO h VALUES (?1, ?2) ON CONFLICT (id) DO UPDATE SET v = excluded.v",
        params![id, blob(seed)],
    )
    .unwrap();
}

/// a sealed segment of the even ids below 1,000, and a tail of new even ids up to 1,400 with some updated sealed rows
fn db(name: &str) -> Db {
    let path = std::env::temp_dir().join(format!(
        "tiervec-seal-publish-{}-{name}.db",
        std::process::id()
    ));
    let c = connect(&path);
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    for id in (0..1000).step_by(2) {
        put(&c, id, id as u64);
    }
    let ix = SqliteIndex::create_over(&c, "i", "h", "v", DIM, Metric::L2, config()).unwrap();
    assert!(ix.seal(&c).unwrap());
    for id in (1000..1400).step_by(2) {
        put(&c, id, id as u64);
    }
    for id in (0..100).step_by(10) {
        put(&c, id, 5000 + id as u64);
    }
    Db { path, c, ix }
}

/// every change that can meet a plan: of sealed rows, of planned rows, and new rows above the new watermark
fn changes(c: &Connection) {
    c.execute_batch("BEGIN").unwrap();
    change(c);
    c.execute_batch("COMMIT").unwrap();
}

fn change(c: &Connection) {
    put(c, 200, 9000); // a sealed row, updated
    put(c, 1002, 9001); // a planned row, updated
    put(c, 20, 9002); // a planned update of a sealed row, updated again
    c.execute_batch("DELETE FROM h WHERE id IN (202, 1004, 30)")
        .unwrap();
    c.execute_batch("UPDATE h SET v = NULL WHERE id IN (204, 1006)")
        .unwrap();
    c.execute_batch("DELETE FROM h WHERE id = 1008").unwrap();
    put(c, 1008, 9003); // the same id again
    put(c, 1010, 9004);
    put(c, 1010, 1010); // and back to what the plan read
    put(c, 1500, 9005); // above the new watermark
}

/// a row written past the triggers, as `sqlite3_blob_write` does: only the publish's look at the row can find it
fn write_past_triggers(c: &Connection) {
    let sql: String = c
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = 'i_tv_upd'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    c.execute_batch("DROP TRIGGER i_tv_upd").unwrap();
    put(c, 1012, 9006);
    c.execute_batch(&sql).unwrap();
}

/// what a publish leaves: the marks, the watermark, the ids of the log, and the answers
type State = (Vec<(i64, i64)>, i64, Vec<i64>, Vec<Vec<(i64, u32)>>);

fn state(d: &Db) -> State {
    let marks =
        d.c.prepare("SELECT seg, id FROM i_tv_del WHERE seg >= -1 ORDER BY seg, id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
    let watermark =
        d.c.query_row("SELECT watermark FROM i_tv_manifest", [], |r| r.get(0))
            .unwrap();
    let log =
        d.c.prepare("SELECT id FROM i_tv_log ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
    let mut scratch = Scratch::new();
    let queries = (0..40u64)
        .map(|q| q + 100_000)
        .chain([9000, 9001, 9002, 9003, 9005, 9006, 1010]);
    let answers = queries
        .map(|q| {
            let params = d.ix.default_params(10);
            let hits = d.ix.search(&d.c, &vector(q), &params, &mut scratch);
            hits.unwrap()
                .iter()
                .map(|h| (h.id, h.score.to_bits()))
                .collect()
        })
        .collect();
    (marks, watermark, log, answers)
}

fn plan(d: &Db, staged: bool) -> SealPlan {
    let mut plan = d.ix.prepare_seal(&d.c).unwrap().unwrap();
    if staged {
        assert!(d.ix.stage_seal(&d.c, &mut plan).unwrap());
    }
    plan
}

/// the publish with the full check under the lock
fn publish_in_transaction(d: &Db, plan: &SealPlan) -> bool {
    d.c.execute_batch("BEGIN IMMEDIATE").unwrap();
    let published = d.ix.publish(&d.c, plan).unwrap();
    d.c.execute_batch("COMMIT").unwrap();
    published
}

#[test]
fn changes_between_prepare_and_publish_are_seen() {
    let (full, short) = (db("before-full"), db("before-short"));
    let (p, q) = (plan(&full, true), plan(&short, true));
    for d in [&full, &short] {
        changes(&d.c);
        write_past_triggers(&d.c);
    }
    assert!(publish_in_transaction(&full, &p));
    assert!(short.ix.publish(&short.c, &q).unwrap());
    assert_eq!(state(&short), state(&full));
    let answers = state(&short).3;
    // the row that was written past the triggers is found by its new vector
    assert_eq!(answers[45][0].0, 1012);
}

/// The changes are made in a write transaction that is open before the publish starts: the check of the publish does not see them, and
/// they commit while the publish waits for the lock.
#[test]
fn a_commit_between_the_check_and_the_lock_is_seen() {
    for staged in [true, false] {
        let (full, short) = (
            db(&format!("commit-full-{staged}")),
            db(&format!("commit-short-{staged}")),
        );
        let p = plan(&full, staged);
        changes(&full.c);
        assert!(publish_in_transaction(&full, &p));
        let q = plan(&short, staged);
        assert!(publish_while_another_commits(&short, &q, change));
        assert_eq!(state(&short), state(&full));
    }
}

#[test]
fn a_row_committed_into_the_range_while_the_publish_waits_refuses_it() {
    let d = db("range-waits");
    let p = plan(&d, true);
    assert!(!publish_while_another_commits(&d, &p, |c| put(
        c, 1001, 9100
    )));
}

fn publish_while_another_commits(d: &Db, plan: &SealPlan, change: fn(&Connection)) -> bool {
    let writer = connect(&d.path);
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    change(&writer);
    let publisher = connect(&d.path);
    std::thread::scope(|scope| {
        scope.spawn(move || {
            // long enough for the check of the publish; a slower machine only checks after the commit, with the same outcome
            std::thread::sleep(Duration::from_millis(500));
            writer.execute_batch("COMMIT").unwrap();
        });
        d.ix.publish(&publisher, plan).unwrap()
    })
}

#[test]
fn a_row_new_in_the_range_of_the_plan_refuses_the_publish() {
    let d = db("range");
    let p = plan(&d, true);
    put(&d.c, 1001, 9100);
    assert!(!d.ix.publish(&d.c, &p).unwrap());
    let q = plan(&d, true);
    assert!(d.ix.publish(&d.c, &q).unwrap());
    assert_eq!(state(&d).3[0].len(), 10);
}

#[test]
fn a_rolled_back_publish_can_be_published_again() {
    let (full, short) = (db("rollback-full"), db("rollback-short"));
    let (p, q) = (plan(&full, true), plan(&short, true));
    for (d, plan) in [(&full, &p), (&short, &q)] {
        d.c.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(d.ix.publish(&d.c, plan).unwrap());
        d.c.execute_batch("ROLLBACK").unwrap();
        changes(&d.c);
    }
    assert!(publish_in_transaction(&full, &p));
    assert!(short.ix.publish(&short.c, &q).unwrap());
    assert_eq!(state(&short), state(&full));
}

/// A settle between the plan and the publish cuts entries of the change log and replaces the stamp.
#[test]
fn a_settle_between_prepare_and_publish_is_seen() {
    let (full, short) = (db("settle-full"), db("settle-short"));
    let (p, q) = (plan(&full, true), plan(&short, true));
    for d in [&full, &short] {
        changes(&d.c);
        assert!(d.ix.settle(&d.c).unwrap());
    }
    assert!(publish_in_transaction(&full, &p));
    assert!(short.ix.publish(&short.c, &q).unwrap());
    assert_eq!(state(&short), state(&full));
}
