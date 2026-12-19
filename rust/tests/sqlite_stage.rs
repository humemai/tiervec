//! The staged publish of the SQLite adapter (issue #735): the image of a segment is written in small transactions before the publish, so
//! that the publish transaction carries no image bytes and the write lock is held for a short time whatever the size of the segment.
//! Run with `--features sqlite-bundled`.
#![cfg(feature = "sqlite")]

use std::path::PathBuf;

use rusqlite::Connection;
use tiervec::{Config, Metric, Scratch, SearchParams, SqliteIndex};

const DIM: usize = 64;
const ROWS: i64 = 3000;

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

struct Db(PathBuf);

impl Db {
    fn new(name: &str) -> Db {
        let db =
            Db(std::env::temp_dir()
                .join(format!("tiervec-stage-{}-{name}.db", std::process::id())));
        db.remove();
        db
    }
    fn remove(&self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut p = self.0.clone().into_os_string();
            p.push(suffix);
            let _ = std::fs::remove_file(p);
        }
    }
    fn open(&self) -> Connection {
        let c = Connection::open(&self.0).unwrap();
        c.pragma_update(None, "journal_mode", "WAL").unwrap();
        c
    }
    fn wal_bytes(&self) -> u64 {
        let mut p = self.0.clone().into_os_string();
        p.push("-wal");
        std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        self.remove();
    }
}

fn config() -> Config {
    let mut c = Config::defaults();
    c.build_threads = 1;
    c
}

fn filled(db: &Db, from: i64, to: i64) -> (Connection, SqliteIndex) {
    let c = db.open();
    let ix = if from == 0 {
        SqliteIndex::create(&c, "v", DIM, Metric::L2, config()).unwrap()
    } else {
        SqliteIndex::open(&c, "v", config()).unwrap()
    };
    c.execute_batch("BEGIN").unwrap();
    for i in from..to {
        ix.add(&c, i, &vector(i as u64)).unwrap();
    }
    c.execute_batch("COMMIT").unwrap();
    (c, ix)
}

fn unnamed(c: &Connection) -> i64 {
    c.query_row(
        "SELECT count(*) FROM v_tv_img WHERE seg NOT IN (SELECT id FROM v_tv_seg)",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

fn nearest(ix: &SqliteIndex, c: &Connection, i: i64) -> i64 {
    ix.search(
        c,
        &vector(i as u64),
        &SearchParams::new(1, 100),
        &mut Scratch::new(),
    )
    .unwrap()[0]
        .id
}

/// the bytes that the WAL holds after one call that starts from an empty WAL
fn wal_after(db: &Db, c: &Connection, call: impl FnOnce()) -> u64 {
    c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    assert_eq!(db.wal_bytes(), 0);
    call();
    db.wal_bytes()
}

/// an index over a host column (what HumemDB and the benchmark use): the publish moves a watermark and writes no vector
fn hosted(db: &Db, rows: i64) -> (Connection, SqliteIndex) {
    let c = db.open();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let mut cfg = config();
    cfg.graph.sq8 = true;
    let ix = SqliteIndex::create_over(&c, "v", "h", "v", DIM, Metric::L2, cfg).unwrap();
    c.execute_batch("BEGIN").unwrap();
    for i in 0..rows {
        let b: Vec<u8> = vector(i as u64)
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        c.execute(
            "INSERT INTO h (id, v) VALUES (?1, ?2)",
            rusqlite::params![i, b],
        )
        .unwrap();
    }
    c.execute_batch("COMMIT").unwrap();
    (c, ix)
}

#[test]
fn the_publish_of_a_staged_image_writes_a_bounded_number_of_pages() {
    let rows = 6000;
    let image: i64 = {
        // the size of the image, from an unstaged seal of the same rows
        let probe = Db::new("bounded-probe");
        let (pc, pix) = hosted(&probe, rows);
        assert!(pix.seal(&pc).unwrap());
        pc.query_row("SELECT sum(length(bytes)) FROM v_tv_img", [], |r| r.get(0))
            .unwrap()
    };
    assert!(image > 500_000, "image of {image} bytes");
    let db = Db::new("bounded");
    let (c, ix) = hosted(&db, rows);
    let mut plan = ix.prepare_seal(&c).unwrap().unwrap();
    assert!(ix.stage_seal(&c, &mut plan).unwrap());
    // the staging made the image rows, named by no segment yet
    assert!(unnamed(&c) > 0);
    assert_eq!(ix.segment_count(&c).unwrap(), 0);
    let wal = wal_after(&db, &c, || assert!(ix.publish(&c, &plan).unwrap()));
    assert!(
        (wal as i64) * 8 < image,
        "the publish wrote {wal} bytes of WAL for an image of {image} bytes"
    );
    assert!(wal < 64 * 1024, "the publish wrote {wal} bytes of WAL");
    assert_eq!(unnamed(&c), 0);
    assert_eq!(ix.segment_count(&c).unwrap(), 1);
    // a reopened handle reads the staged parts back as one image
    drop(ix);
    let ix = SqliteIndex::open(&c, "v", {
        let mut g = config();
        g.graph.sq8 = true;
        g
    })
    .unwrap();
    let hits = ix
        .search(
            &c,
            &vector(5),
            &SearchParams::new(1, 100),
            &mut Scratch::new(),
        )
        .unwrap();
    assert_eq!(hits[0].id, 5);
    // the parts are small: the staging never ran a write transaction of more than one of them
    let biggest: i64 = c
        .query_row("SELECT max(length(bytes)) FROM v_tv_img", [], |r| r.get(0))
        .unwrap();
    assert!(biggest <= 1 << 20);
}

#[test]
fn the_unstaged_publish_still_writes_the_whole_image_in_its_transaction() {
    let db = Db::new("unstaged");
    let (c, ix) = filled(&db, 0, ROWS);
    let plan = ix.prepare_seal(&c).unwrap().unwrap();
    let wal = wal_after(&db, &c, || assert!(ix.publish(&c, &plan).unwrap()));
    assert!(wal > 200_000, "the unstaged publish wrote {wal} bytes");
}

#[test]
fn staged_rows_that_no_publish_named_are_deleted_by_the_next_staging() {
    let db = Db::new("orphans");
    let (c, ix) = filled(&db, 0, 1000);
    // a plan that is staged and dropped, as after a kill
    let mut lost = ix.prepare_seal(&c).unwrap().unwrap();
    assert!(ix.stage_seal(&c, &mut lost).unwrap());
    drop(lost);
    let first = unnamed(&c);
    assert!(first > 0);
    // the same tail is sealed by another plan; its id is above the dropped one
    let mut plan = ix.prepare_seal(&c).unwrap().unwrap();
    assert!(ix.stage_seal(&c, &mut plan).unwrap());
    assert!(ix.publish(&c, &plan).unwrap());
    // the dropped plan's rows are below the new segment, so the next staging takes them
    let (c2, ix2) = filled(&db, 1000, 2000);
    drop((c2, ix2));
    let mut next = ix.prepare_seal(&c).unwrap().unwrap();
    assert!(ix.stage_seal(&c, &mut next).unwrap());
    assert!(ix.publish(&c, &next).unwrap());
    assert_eq!(unnamed(&c), 0);
    assert_eq!(ix.segment_count(&c).unwrap(), 2);
    assert_eq!(nearest(&ix, &c, 1500), 1500);
}

#[test]
fn a_staged_plan_that_another_publish_overtook_is_refused_and_nothing_changes() {
    let db = Db::new("stale");
    let (c, ix) = filled(&db, 0, 500);
    let mut plan = ix.prepare_seal(&c).unwrap().unwrap();
    assert!(ix.stage_seal(&c, &mut plan).unwrap());
    let other = db.open();
    let ix2 = SqliteIndex::open(&other, "v", config()).unwrap();
    assert!(ix2.seal(&other).unwrap());
    assert!(!ix.publish(&c, &plan).unwrap());
    assert_eq!(ix.segment_count(&c).unwrap(), 1);
    assert_eq!(nearest(&ix, &c, 3), 3);
}

#[test]
fn a_staged_plan_whose_rows_were_taken_away_is_refused() {
    let db = Db::new("taken");
    let (c, ix) = filled(&db, 0, 500);
    let mut plan = ix.prepare_seal(&c).unwrap().unwrap();
    assert!(ix.stage_seal(&c, &mut plan).unwrap());
    c.execute("DELETE FROM v_tv_img WHERE part = 0", [])
        .unwrap();
    assert!(!ix.publish(&c, &plan).unwrap());
    assert_eq!(ix.segment_count(&c).unwrap(), 0);
}

#[test]
fn inside_a_transaction_the_staging_is_declined_and_the_publish_writes_the_image() {
    let db = Db::new("intx");
    let (mut c, ix) = filled(&db, 0, 500);
    let mut plan = ix.prepare_seal(&c).unwrap().unwrap();
    let tx = c.transaction().unwrap();
    assert!(!ix.stage_seal(&tx, &mut plan).unwrap());
    assert!(ix.publish(&tx, &plan).unwrap());
    tx.commit().unwrap();
    assert_eq!(nearest(&ix, &c, 9), 9);
}

#[test]
fn maintain_stages_seals_and_merges_and_leaves_the_automatic_checkpoint_as_it_was() {
    let db = Db::new("maintain");
    let mut cfg = config();
    cfg.tail_limit = 200;
    cfg.max_segments = 2;
    cfg.merge_fan = 2;
    let c = db.open();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, cfg.clone()).unwrap();
    for round in 0..4i64 {
        for i in round * 200..round * 200 + 200 {
            ix.add(&c, i, &vector(i as u64)).unwrap();
        }
        let done = ix.maintain(&c).unwrap();
        assert_eq!(done.sealed, 1, "round {round}");
    }
    assert!(ix.segment_count(&c).unwrap() <= 2 + 1);
    assert_eq!(unnamed(&c), 0);
    let pages: i64 = c
        .query_row("PRAGMA wal_autocheckpoint", [], |r| r.get(0))
        .unwrap();
    assert_eq!(pages, 1000);
    for i in [0, 399, 799] {
        assert_eq!(nearest(&ix, &c, i), i);
    }
}

#[test]
fn a_merge_plan_is_staged_and_published_with_its_outputs_named_by_the_staged_ids() {
    let db = Db::new("merge");
    let c = db.open();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, config()).unwrap();
    for b in 0..3i64 {
        for i in b * 300..b * 300 + 300 {
            ix.add(&c, i, &vector(i as u64)).unwrap();
        }
        assert!(ix.seal(&c).unwrap());
    }
    let mut plan = ix.prepare_merge(&c, true).unwrap().unwrap();
    assert!(ix.stage_merge(&c, &mut plan).unwrap());
    assert!(unnamed(&c) > 0);
    assert!(ix.publish_merge(&c, &plan).unwrap());
    assert_eq!(unnamed(&c), 0);
    assert_eq!(ix.segment_count(&c).unwrap(), 1);
    for i in [0, 450, 899] {
        assert_eq!(nearest(&ix, &c, i), i);
    }
}
