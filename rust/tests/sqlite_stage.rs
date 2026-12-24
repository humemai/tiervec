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
        pc.query_row("SELECT (SELECT sum(length(bytes)) FROM v_tv_img) + (SELECT sum(length(bytes)) FROM v_tv_chunk)", [], |r| r.get(0))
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
    // beside the metadata it deletes the token of each row that left the tail (issue #825), some 20 bytes a row
    assert!(
        wal < 64 * 1024 + 32 * rows as u64,
        "the publish wrote {wal} bytes of WAL"
    );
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

// ---- the merge publish and its cleanup (issue #745) -----------------------------------------------------------------------------------

/// the number of image rows under the ids that `ids` names
fn image_rows(c: &Connection, ids: &[i64]) -> i64 {
    let list: Vec<String> = ids.iter().map(i64::to_string).collect();
    c.query_row(
        &format!(
            "SELECT count(*) FROM v_tv_img WHERE seg IN ({})",
            list.join(",")
        ),
        [],
        |r| r.get(0),
    )
    .unwrap()
}

fn segment_ids(c: &Connection) -> Vec<i64> {
    let mut st = c.prepare("SELECT id FROM v_tv_seg ORDER BY id").unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// three sealed segments of 300 rows (own vectors)
fn three_segments(db: &Db) -> (Connection, SqliteIndex) {
    let c = db.open();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, config()).unwrap();
    for b in 0..3i64 {
        for i in b * 300..b * 300 + 300 {
            ix.add(&c, i, &vector(i as u64)).unwrap();
        }
        assert!(ix.seal(&c).unwrap());
    }
    (c, ix)
}

#[test]
fn an_error_of_the_image_cleanup_leaves_the_merge_published_and_the_next_staging_reports_it() {
    let db = Db::new("merge-clean-error");
    let (c, ix) = three_segments(&db);
    let inputs = segment_ids(&c);
    let mut plan = ix.prepare_merge(&c, true).unwrap().unwrap();
    assert!(ix.stage_merge(&c, &mut plan).unwrap());
    // a delete of an image row fails (stands for a full disk or an I/O error)
    c.execute_batch(
        "CREATE TEMP TRIGGER no_img_delete BEFORE DELETE ON v_tv_img BEGIN SELECT RAISE(ABORT, 'disk full'); END",
    )
    .unwrap();
    // the merge committed: the cleanup after it does not turn that into an error
    assert!(ix.publish_merge(&c, &plan).unwrap());
    assert_eq!(segment_ids(&c).len(), 1);
    assert!(image_rows(&c, &inputs) > 0);
    for i in [0, 450, 899] {
        assert_eq!(nearest(&ix, &c, i), i);
    }
    // the next staging runs into the same error and returns it
    for i in 900..960 {
        ix.add(&c, i, &vector(i as u64)).unwrap();
    }
    let mut seal = ix.prepare_seal(&c).unwrap().unwrap();
    let err = ix.stage_seal(&c, &mut seal).unwrap_err();
    assert!(err.to_string().contains("disk full"), "{err}");
    // once the error is gone the next staging deletes what was left
    c.execute_batch("DROP TRIGGER no_img_delete").unwrap();
    let mut seal = ix.prepare_seal(&c).unwrap().unwrap();
    assert!(ix.stage_seal(&c, &mut seal).unwrap());
    assert_eq!(image_rows(&c, &inputs), 0);
    assert!(ix.publish(&c, &seal).unwrap());
    assert_eq!(unnamed(&c), 0);
}

#[test]
fn the_publish_of_a_merge_does_not_delete_the_images_of_its_inputs_and_the_staging_does() {
    let db = Db::new("merge-keeps");
    let (c, ix) = three_segments(&db);
    let inputs = segment_ids(&c);
    assert!(image_rows(&c, &inputs) > 0);
    let mut plan = ix.prepare_merge(&c, true).unwrap().unwrap();
    assert!(ix.stage_merge(&c, &mut plan).unwrap());
    // the host owns the transaction: the publish deletes nothing, before or after the commit
    c.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(ix.publish_merge(&c, &plan).unwrap());
    assert_eq!(segment_ids(&c).len(), 1);
    assert!(
        image_rows(&c, &inputs) > 0,
        "the publish deleted the images of its inputs inside its transaction"
    );
    c.execute_batch("COMMIT").unwrap();
    assert!(
        image_rows(&c, &inputs) > 0,
        "nothing deletes them at a commit"
    );
    // a search does not read them, and answers from the new segment
    for i in [0, 450, 899] {
        assert_eq!(nearest(&ix, &c, i), i);
    }
    // the next staging (here a seal's) deletes them
    for i in 900..960 {
        ix.add(&c, i, &vector(i as u64)).unwrap();
    }
    let mut seal = ix.prepare_seal(&c).unwrap().unwrap();
    assert!(ix.stage_seal(&c, &mut seal).unwrap());
    assert_eq!(image_rows(&c, &inputs), 0);
    assert!(ix.publish(&c, &seal).unwrap());
    assert_eq!(unnamed(&c), 0);
}

#[test]
fn a_merge_on_an_idle_connection_deletes_the_images_of_its_inputs_in_small_transactions() {
    let db = Db::new("merge-cleans");
    let (c, ix) = three_segments(&db);
    let inputs = segment_ids(&c);
    let mut plan = ix.prepare_merge(&c, true).unwrap().unwrap();
    assert!(ix.stage_merge(&c, &mut plan).unwrap());
    let _ = ix.take_cleanup_longest_ns();
    assert!(ix.publish_merge(&c, &plan).unwrap());
    assert_eq!(image_rows(&c, &inputs), 0);
    assert_eq!(unnamed(&c), 0);
    assert!(ix.take_cleanup_longest_ns() > 0, "the cleanup ran");
    // `maintain` does the same
    let mut cfg = config();
    cfg.max_segments = 2;
    cfg.merge_fan = 2;
    let db3 = Db::new("merge-cleans-maintain2");
    let c3 = db3.open();
    let ix3 = SqliteIndex::create(&c3, "v", DIM, Metric::L2, cfg).unwrap();
    for b in 0..3i64 {
        for i in b * 300..b * 300 + 300 {
            ix3.add(&c3, i, &vector(i as u64)).unwrap();
        }
        assert!(ix3.seal(&c3).unwrap());
    }
    let before = segment_ids(&c3);
    assert!(ix3.maintain(&c3).unwrap().merged > 0);
    assert_eq!(image_rows(&c3, &before), 0);
    assert_eq!(unnamed(&c3), 0);
}

#[test]
fn the_first_search_after_a_merge_reads_no_image_from_the_database() {
    let db = Db::new("handover");
    let (c, ix) = three_segments(&db);
    // the inputs are cached
    for i in [0, 450, 899] {
        assert_eq!(nearest(&ix, &c, i), i);
    }
    // a reader on the snapshot before the merge
    let old = db.open();
    old.execute_batch("BEGIN").unwrap();
    let before: i64 = old
        .query_row("SELECT count(*) FROM v_tv_seg", [], |r| r.get(0))
        .unwrap();
    assert_eq!(before, 3);
    let mut plan = ix.prepare_merge(&c, true).unwrap().unwrap();
    assert!(ix.stage_merge(&c, &mut plan).unwrap());
    assert!(ix.publish_merge(&c, &plan).unwrap());
    let reads = ix.image_reads();
    // a search on the older snapshot in between: it sees the three inputs and drops from the cache what it does not list
    assert_eq!(nearest(&ix, &old, 450), 450);
    old.execute_batch("COMMIT").unwrap();
    for i in [0, 450, 899] {
        assert_eq!(nearest(&ix, &c, i), i);
    }
    assert_eq!(
        ix.image_reads(),
        reads,
        "a search read an image of the new segment from the database"
    );
    // another handle reads from the database, as before
    let other = db.open();
    let ix2 = SqliteIndex::open(&other, "v", config()).unwrap();
    assert_eq!(nearest(&ix2, &other, 450), 450);
    assert_eq!(ix2.image_reads(), 1);
}

#[test]
fn a_seal_hands_its_segment_to_the_handle_too() {
    let db = Db::new("handover-seal");
    let (c, ix) = filled(&db, 0, 500);
    let mut plan = ix.prepare_seal(&c).unwrap().unwrap();
    assert!(ix.stage_seal(&c, &mut plan).unwrap());
    assert!(ix.publish(&c, &plan).unwrap());
    let reads = ix.image_reads();
    assert_eq!(nearest(&ix, &c, 17), 17);
    assert_eq!(ix.image_reads(), reads);
}

#[test]
fn a_handed_segment_is_taken_only_under_its_own_uid() {
    let db = Db::new("handover-uid");
    let (c, ix) = three_segments(&db);
    let mut plan = ix.prepare_merge(&c, true).unwrap().unwrap();
    assert!(ix.stage_merge(&c, &mut plan).unwrap());
    assert!(ix.publish_merge(&c, &plan).unwrap());
    let reads = ix.image_reads();
    // another segment under the same id has another uid: the image in the database is the one to read
    c.execute_batch("UPDATE v_tv_seg SET uid = uid + 1")
        .unwrap();
    assert_eq!(nearest(&ix, &c, 450), 450);
    assert_eq!(ix.image_reads(), reads + 1);
}

#[test]
fn a_merge_that_the_host_rolls_back_leaves_no_wrong_segment() {
    let db = Db::new("handover-rollback");
    let (c, ix) = three_segments(&db);
    let inputs = segment_ids(&c);
    let mut plan = ix.prepare_merge(&c, true).unwrap().unwrap();
    assert!(ix.stage_merge(&c, &mut plan).unwrap());
    c.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(ix.publish_merge(&c, &plan).unwrap());
    // inside the transaction the new segment answers
    assert_eq!(nearest(&ix, &c, 450), 450);
    c.execute_batch("ROLLBACK").unwrap();
    // the plan of the rolled back publish is given up: its staged image is deleted by the next staging
    drop(plan);
    assert_eq!(segment_ids(&c), inputs);
    assert!(image_rows(&c, &inputs) > 0);
    for i in [0, 450, 899] {
        assert_eq!(nearest(&ix, &c, i), i);
    }
    // a row of the first segment is deleted, then the merge is made again: the answers are those of the live rows
    assert!(ix.delete(&c, 10).unwrap());
    let mut again = ix.prepare_merge(&c, true).unwrap().unwrap();
    assert!(ix.stage_merge(&c, &mut again).unwrap());
    assert!(ix.publish_merge(&c, &again).unwrap());
    let reads = ix.image_reads();
    assert_eq!(nearest(&ix, &c, 450), 450);
    assert_ne!(nearest(&ix, &c, 10), 10, "a deleted row came back");
    assert_eq!(ix.image_reads(), reads);
    assert_eq!(ix.len(&c).unwrap(), 899);
    assert_eq!(unnamed(&c), 0);
}

#[test]
fn the_staging_checkpoints_as_it_goes_so_the_wal_stays_bounded() {
    // the checkpoint falls after a part of the image (1 MiB), so the image is several parts
    SqliteIndex::set_stage_checkpoint_bytes(1 << 20);
    let db = Db::new("wal-bounded");
    let (c, ix) = hosted(&db, 40_000);
    let mut plan = ix.prepare_seal(&c).unwrap().unwrap();
    // no reader is open on the database
    let wal = wal_after(&db, &c, || assert!(ix.stage_seal(&c, &mut plan).unwrap()));
    let image: i64 = c
        .query_row("SELECT (SELECT sum(length(bytes)) FROM v_tv_img) + (SELECT sum(length(bytes)) FROM v_tv_chunk)", [], |r| r.get(0))
        .unwrap();
    assert!(image > 6 << 20, "image of {image} bytes");
    assert!(
        (wal as i64) * 3 < image,
        "the WAL holds {wal} bytes after the staging of an image of {image} bytes"
    );
    assert!(ix.publish(&c, &plan).unwrap());
    assert_eq!(nearest(&ix, &c, 5), 5);
}
