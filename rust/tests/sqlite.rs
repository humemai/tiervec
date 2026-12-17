//! The SQLite adapter (issue #499): the index inside the tables of a database file. Run with `--features sqlite-bundled`.
//!
//! What is checked: a round trip, the same hits as the in-memory tier for the same writes, a rollback that leaves nothing, a reopen, a
//! publish that is refused when another one came first, and the rows of an open transaction that another connection does not see.
#![cfg(feature = "sqlite")]

use std::path::PathBuf;

use rusqlite::Connection;
use tiervec::{Config, Metric, Scratch, SearchParams, SqliteIndex, TieredIndex};

const DIM: usize = 8;

/// a vector of the i-th row: a fixed pseudo-random sequence, so that every run sees the same data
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

/// a database file that is removed when the test ends
struct Db(PathBuf);

impl Db {
    fn new(name: &str) -> Db {
        let path =
            std::env::temp_dir().join(format!("tiervec-sqlite-{}-{name}.db", std::process::id()));
        let db = Db(path);
        db.remove_files();
        db
    }

    fn remove_files(&self) {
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
}

impl Drop for Db {
    fn drop(&mut self) {
        self.remove_files();
    }
}

fn ids_scores(hits: &[tiervec::Hit]) -> Vec<(i64, u32)> {
    hits.iter().map(|h| (h.id, h.score.to_bits())).collect()
}

fn search(ix: &SqliteIndex, c: &Connection, q: &[f32], k: usize) -> Vec<tiervec::Hit> {
    ix.search(c, q, &SearchParams::new(k, 200), &mut Scratch::new())
        .unwrap()
}

fn tier_search(t: &TieredIndex, q: &[f32], k: usize) -> Vec<tiervec::Hit> {
    t.search(q, &SearchParams::new(k, 200), &mut Scratch::new())
        .unwrap()
}

#[test]
fn a_round_trip_finds_what_was_added_and_not_what_was_deleted() {
    let c = Connection::open_in_memory().unwrap();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    for i in 0..20 {
        ix.add(&c, i, &vector(i as u64)).unwrap();
    }
    assert_eq!(ix.len(&c).unwrap(), 20);
    assert_eq!(search(&ix, &c, &vector(7), 1)[0].id, 7);
    assert!(ix.delete(&c, 7).unwrap());
    assert!(!ix.delete(&c, 7).unwrap());
    assert_ne!(search(&ix, &c, &vector(7), 1)[0].id, 7);
    assert!(
        ix.add(&c, 1, &[0.0; 3]).is_err(),
        "a wrong dimension is refused"
    );
    assert!(ix.add(&c, 1, &[f32::NAN; DIM]).is_err(), "a NaN is refused");
    assert_eq!(ix.len(&c).unwrap(), 19);
}

#[test]
fn the_tail_answers_as_the_in_memory_tier_does() {
    for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
        let c = Connection::open_in_memory().unwrap();
        let ix = SqliteIndex::create(&c, "v", DIM, metric, Config::defaults()).unwrap();
        let t = TieredIndex::create(DIM, metric, Config::defaults()).unwrap();
        for i in 0..100 {
            ix.add(&c, i, &vector(i as u64)).unwrap();
            t.add(i, &vector(i as u64)).unwrap();
        }
        for q in 200..210 {
            let q = vector(q);
            assert_eq!(
                ids_scores(&search(&ix, &c, &q, 10)),
                ids_scores(&tier_search(&t, &q, 10)),
                "{metric:?}"
            );
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn segments_and_tail_answer_as_the_in_memory_tier_does() {
    for metric in [Metric::L2, Metric::Cosine] {
        let c = Connection::open_in_memory().unwrap();
        let ix = SqliteIndex::create(&c, "v", DIM, metric, Config::defaults()).unwrap();
        let t = TieredIndex::create(DIM, metric, Config::defaults()).unwrap();
        for i in 0..300 {
            ix.add(&c, i, &vector(i as u64)).unwrap();
            t.add(i, &vector(i as u64)).unwrap();
        }
        assert!(ix.seal(&c).unwrap());
        assert!(t.seal_now().unwrap());
        assert_eq!(
            (ix.segment_count(&c).unwrap(), ix.tail_rows(&c).unwrap()),
            (1, 0)
        );
        // after the seal: new rows in the tail, a delete and an update of sealed rows, a delete and an update of tail rows
        for i in 300..330 {
            ix.add(&c, i, &vector(i as u64)).unwrap();
            t.add(i, &vector(i as u64)).unwrap();
        }
        for id in [3, 4, 305] {
            assert_eq!(ix.delete(&c, id).unwrap(), t.delete(id).unwrap());
        }
        for id in [10, 11, 310] {
            ix.add(&c, id, &vector(1000 + id as u64)).unwrap();
            t.add(id, &vector(1000 + id as u64)).unwrap();
        }
        for q in 500..520 {
            let q = vector(q);
            assert_eq!(
                ids_scores(&search(&ix, &c, &q, 10)),
                ids_scores(&tier_search(&t, &q, 10)),
                "{metric:?}"
            );
        }
        // a second seal holds the tail, the updated rows leave the hidden copies behind, and the answers do not change
        assert!(ix.seal(&c).unwrap());
        assert!(t.seal_now().unwrap());
        assert_eq!(ix.segment_count(&c).unwrap(), 2);
        for q in 520..540 {
            let q = vector(q);
            assert_eq!(
                ids_scores(&search(&ix, &c, &q, 10)),
                ids_scores(&tier_search(&t, &q, 10)),
                "{metric:?}"
            );
        }
        assert_eq!(ix.len(&c).unwrap(), t.len());
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_rolled_back_transaction_leaves_no_index_change() {
    let db = Db::new("rollback");
    let mut c = db.open();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    for i in 0..50 {
        ix.add(&c, i, &vector(i as u64)).unwrap();
    }
    assert!(ix.seal(&c).unwrap());
    let before = ids_scores(&search(&ix, &c, &vector(1), 5));

    let tx = c.transaction().unwrap();
    for i in 50..90 {
        ix.add(&tx, i, &vector(i as u64)).unwrap();
    }
    assert!(ix.delete(&tx, 1).unwrap());
    ix.add(&tx, 2, &vector(999)).unwrap();
    assert!(ix.seal(&tx).unwrap(), "a seal inside the transaction");
    // the transaction sees its own writes, the new segment included
    assert_eq!(ix.segment_count(&tx).unwrap(), 2);
    assert_eq!(search(&ix, &tx, &vector(60), 1)[0].id, 60);
    assert_ne!(search(&ix, &tx, &vector(1), 1)[0].id, 1);
    tx.rollback().unwrap();

    assert_eq!(ix.len(&c).unwrap(), 50);
    assert_eq!(
        (ix.segment_count(&c).unwrap(), ix.tail_rows(&c).unwrap()),
        (1, 0)
    );
    assert_eq!(ids_scores(&search(&ix, &c, &vector(1), 5)), before);
    // the same after a reopen of the file
    drop(c);
    let c = db.open();
    let ix = SqliteIndex::open(&c, "v", Config::defaults()).unwrap();
    assert_eq!(ix.len(&c).unwrap(), 50);
    assert_eq!(ids_scores(&search(&ix, &c, &vector(1), 5)), before);
}

#[test]
fn a_failed_call_inside_a_transaction_changes_nothing() {
    let c = Connection::open_in_memory().unwrap();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    ix.add(&c, 1, &vector(1)).unwrap();
    assert!(ix.add(&c, 2, &[f32::INFINITY; DIM]).is_err());
    assert_eq!(ix.len(&c).unwrap(), 1);
    // a rolled-back create leaves no table
    c.execute_batch("BEGIN").unwrap();
    SqliteIndex::create(&c, "w", DIM, Metric::L2, Config::defaults()).unwrap();
    c.execute_batch("ROLLBACK").unwrap();
    assert!(SqliteIndex::open(&c, "w", Config::defaults()).is_err());
    assert!(
        SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).is_err(),
        "a name that has an index"
    );
    assert!(
        SqliteIndex::create(&c, "a-b", DIM, Metric::L2, Config::defaults()).is_err(),
        "a name that is not an identifier"
    );
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_reopened_file_answers_as_before_and_a_mismatch_is_refused() {
    let db = Db::new("reopen");
    let before = {
        let c = db.open();
        let ix = SqliteIndex::create(&c, "v", DIM, Metric::Cosine, Config::defaults()).unwrap();
        for i in 0..200 {
            ix.add(&c, i, &vector(i as u64)).unwrap();
        }
        assert!(ix.seal(&c).unwrap());
        for i in 200..230 {
            ix.add(&c, i, &vector(i as u64)).unwrap();
        }
        ix.delete(&c, 5).unwrap();
        (300..310)
            .map(|q| ids_scores(&search(&ix, &c, &vector(q), 10)))
            .collect::<Vec<_>>()
    };
    let c = db.open();
    let ix = SqliteIndex::open(&c, "v", Config::defaults()).unwrap();
    assert_eq!(
        (ix.dim(), ix.metric(), ix.len(&c).unwrap()),
        (DIM, Metric::Cosine, 229)
    );
    let after: Vec<_> = (300..310)
        .map(|q| ids_scores(&search(&ix, &c, &vector(q), 10)))
        .collect();
    assert_eq!(after, before);
    let mut other = Config::defaults();
    other.graph.m = 8;
    assert!(matches!(
        SqliteIndex::open(&c, "v", other),
        Err(tiervec::SqliteError::Tiervec(tiervec::Error::Mismatch(_)))
    ));
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_segment_blob_is_a_segment_file_of_the_shared_format() {
    let db = Db::new("blob");
    let c = db.open();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    for i in 0..40 {
        ix.add(&c, i, &vector(i as u64)).unwrap();
    }
    ix.seal(&c).unwrap();
    let image: Vec<u8> = c
        .query_row("SELECT bytes FROM v_tv_img", [], |r| r.get(0))
        .unwrap();
    let file = db.0.with_extension("seg");
    std::fs::write(&file, &image).unwrap();
    let loaded = tiervec::Segment::load(&file);
    let info = tiervec::SegmentInfo::inspect(&file);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(loaded.unwrap().info().n, 40);
    assert_eq!(info.unwrap().dim, DIM);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_publish_is_refused_when_another_one_came_first() {
    let c = Connection::open_in_memory().unwrap();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    for i in 0..30 {
        ix.add(&c, i, &vector(i as u64)).unwrap();
    }
    let stale = ix.prepare_seal(&c).unwrap().unwrap();
    assert_eq!(stale.rows(), 30);
    assert!(ix.seal(&c).unwrap());
    assert!(
        !ix.publish(&c, &stale).unwrap(),
        "the manifest version moved"
    );
    assert_eq!(ix.segment_count(&c).unwrap(), 1);
    assert!(
        ix.prepare_seal(&c).unwrap().is_none(),
        "nothing is left in the tail"
    );
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_row_written_after_the_plan_stays_in_the_tail_and_its_old_copy_is_hidden() {
    let c = Connection::open_in_memory().unwrap();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    for i in 0..30 {
        ix.add(&c, i, &vector(i as u64)).unwrap();
    }
    let plan = ix.prepare_seal(&c).unwrap().unwrap();
    ix.add(&c, 4, &vector(777)).unwrap(); // replaced after the plan read it
    ix.delete(&c, 5).unwrap(); // deleted after the plan read it
    assert!(ix.publish(&c, &plan).unwrap());
    assert_eq!(ix.tail_rows(&c).unwrap(), 1);
    assert_eq!(
        search(&ix, &c, &vector(4), 1)[0].id,
        29.min(search(&ix, &c, &vector(4), 1)[0].id)
    );
    assert_ne!(
        search(&ix, &c, &vector(4), 1)[0].id,
        4,
        "the old vector of 4 is hidden"
    );
    assert_eq!(search(&ix, &c, &vector(777), 1)[0].id, 4);
    assert!(search(&ix, &c, &vector(5), 30).iter().all(|h| h.id != 5));
    assert_eq!(search(&ix, &c, &vector(5), 30).len(), 29);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_release_that_is_busy_ends_the_adapters_transaction() {
    let db = Db::new("busy");
    let writer = Connection::open(&db.0).unwrap();
    writer
        .pragma_update(None, "journal_mode", "DELETE")
        .unwrap();
    let ix = SqliteIndex::create(&writer, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    ix.add(&writer, 1, &vector(1)).unwrap();

    // a reader inside a read transaction keeps the writer from the exclusive lock that a commit needs
    let reader = Connection::open(&db.0).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM sqlite_master")
        .unwrap();
    let busy = ix.add(&writer, 2, &vector(2));
    assert!(busy.is_err(), "the commit cannot take the exclusive lock");
    assert!(
        writer.is_autocommit(),
        "the adapter's own transaction is over"
    );
    assert_eq!(
        ix.len(&writer).unwrap(),
        1,
        "nothing of the failed call is visible"
    );

    reader.execute_batch("COMMIT").unwrap();
    ix.add(&writer, 3, &vector(3)).unwrap();
    assert!(writer.is_autocommit());
    let other = Connection::open(&db.0).unwrap();
    let oix = SqliteIndex::open(&other, "v", Config::defaults()).unwrap();
    assert_eq!(
        oix.len(&other).unwrap(),
        2,
        "the later write is committed for real"
    );
    assert_eq!(search(&oix, &other, &vector(3), 1)[0].id, 3);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn another_connection_sees_a_commit_and_not_an_open_transaction() {
    let db = Db::new("two");
    let mut writer = db.open();
    let ix = SqliteIndex::create(&writer, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    for i in 0..40 {
        ix.add(&writer, i, &vector(i as u64)).unwrap();
    }
    let reader = db.open();
    let rix = SqliteIndex::open(&reader, "v", Config::defaults()).unwrap();
    assert_eq!(rix.len(&reader).unwrap(), 40);

    let tx = writer.transaction().unwrap();
    ix.seal(&tx).unwrap();
    ix.add(&tx, 100, &vector(100)).unwrap();
    assert_eq!(
        rix.segment_count(&reader).unwrap(),
        0,
        "an uncommitted seal is not visible"
    );
    assert_eq!(rix.len(&reader).unwrap(), 40);
    tx.commit().unwrap();
    assert_eq!(rix.segment_count(&reader).unwrap(), 1);
    assert_eq!(search(&rix, &reader, &vector(100), 1)[0].id, 100);
    assert_eq!(search(&rix, &reader, &vector(9), 1)[0].id, 9);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_plan_is_published_to_its_own_index_only() {
    let c = Connection::open_in_memory().unwrap();
    let a = SqliteIndex::create(&c, "a", DIM, Metric::L2, Config::defaults()).unwrap();
    let b = SqliteIndex::create(&c, "b", DIM, Metric::L2, Config::defaults()).unwrap();
    a.add(&c, 1, &[0.0; DIM]).unwrap();
    b.add(&c, 1, &[10.0; DIM]).unwrap();
    let plan = a.prepare_seal(&c).unwrap().unwrap();
    assert!(b.publish(&c, &plan).is_err());
    assert_eq!(b.segment_count(&c).unwrap(), 0);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_plan_of_a_rolled_back_row_does_not_take_the_row_that_replaced_it() {
    let mut c = Connection::open_in_memory().unwrap();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    let tx = c.transaction().unwrap();
    ix.add(&tx, 1, &[0.0; DIM]).unwrap();
    let plan = ix.prepare_seal(&tx).unwrap().unwrap();
    tx.rollback().unwrap();
    ix.add(&c, 1, &[10.0; DIM]).unwrap();
    assert!(ix.publish(&c, &plan).unwrap());
    assert_eq!(
        ix.tail_rows(&c).unwrap(),
        1,
        "the new row stays in the tail"
    );
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_segment_id_that_repeats_after_a_rollback_is_not_served_from_the_cache() {
    let mut c = Connection::open_in_memory().unwrap();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    let tx = c.transaction().unwrap();
    ix.add(&tx, 1, &[0.0; DIM]).unwrap();
    assert!(ix.seal(&tx).unwrap());
    assert_eq!(search(&ix, &tx, &[0.0; DIM], 1)[0].id, 1);
    tx.rollback().unwrap();
    ix.add(&c, 2, &[10.0; DIM]).unwrap();
    assert!(ix.seal(&c).unwrap());
    let hits = search(&ix, &c, &[10.0; DIM], 1);
    assert_eq!(hits[0].id, 2);
    assert_eq!(hits.len(), 1);
}

#[test]
fn a_sealed_only_search_skips_the_tail() {
    let c = Connection::open_in_memory().unwrap();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    ix.add(&c, 1, &[0.0; DIM]).unwrap();
    let p = SearchParams::new(1, 200).freshness(tiervec::Freshness::SealedOnly);
    assert!(
        ix.search(&c, &[0.0; DIM], &p, &mut Scratch::new())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn an_expired_context_stops_the_search_before_any_read() {
    let c = Connection::open_in_memory().unwrap();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    ix.add(&c, 1, &[0.0; DIM]).unwrap();
    let stop = || true;
    let p = SearchParams::new(1, 200).context(&stop);
    assert!(matches!(
        ix.search(&c, &[0.0; DIM], &p, &mut Scratch::new()),
        Err(tiervec::SqliteError::Tiervec(
            tiervec::Error::SearchCancelled { .. }
        ))
    ));
}

/// a context that says stop from its `n`-th question on
fn stops_from(
    n: usize,
) -> (
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
    impl Fn() -> bool + Sync,
) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = std::sync::Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    (calls, move || seen.fetch_add(1, Ordering::Relaxed) + 1 >= n)
}

#[test]
fn a_context_that_expires_during_the_tail_scan_stops_the_search() {
    let c = Connection::open_in_memory().unwrap();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    for id in 0..3000 {
        ix.add(&c, id, &vector(id as u64)).unwrap();
    }
    // the start and the load of 3000 rows ask three times (every 1024 rows); the scan of the loaded tail asks from the fourth time on
    let (calls, stop) = stops_from(4);
    let p = SearchParams::new(5, 200).context(&stop);
    let r = ix.search(&c, &vector(1), &p, &mut Scratch::new());
    assert!(matches!(
        r,
        Err(tiervec::SqliteError::Tiervec(
            tiervec::Error::SearchCancelled { .. }
        ))
    ));
    assert!(calls.load(std::sync::atomic::Ordering::Relaxed) >= 4);
}

#[test]
fn a_context_that_expires_while_every_segment_is_hidden_is_not_an_empty_success() {
    let c = Connection::open_in_memory().unwrap();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    ix.add(&c, 1, &vector(1)).unwrap();
    assert!(ix.seal(&c).unwrap());
    assert!(ix.delete(&c, 1).unwrap());
    // the start asks once; the reads of the segment and its tombstones come after
    let (_, stop) = stops_from(2);
    let p = SearchParams::new(1, 200)
        .freshness(tiervec::Freshness::SealedOnly)
        .context(&stop);
    assert!(matches!(
        ix.search(&c, &vector(1), &p, &mut Scratch::new()),
        Err(tiervec::SqliteError::Tiervec(
            tiervec::Error::SearchCancelled { .. }
        ))
    ));
}

#[test]
fn a_context_that_expires_before_the_second_image_load_stops_the_search_there() {
    let c = Connection::open_in_memory().unwrap();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    for id in 1..=2 {
        ix.add(&c, id, &vector(id as u64)).unwrap();
        assert!(ix.seal(&c).unwrap());
    }
    // the older segment (id 1) cannot be decoded: a search that loads it fails with a segment error, not with a cancellation
    assert_eq!(
        c.execute("UPDATE \"v_tv_img\" SET bytes = x'00' WHERE seg = 1", [])
            .unwrap(),
        1
    );
    // a cold cache: a new handle. The start asks once, the load of the newest segment twice, the load of the older one a third time
    let cold = SqliteIndex::open(&c, "v", Config::defaults()).unwrap();
    let (calls, stop) = stops_from(3);
    let p = SearchParams::new(1, 200)
        .freshness(tiervec::Freshness::SealedOnly)
        .context(&stop);
    assert!(matches!(
        cold.search(&c, &vector(2), &p, &mut Scratch::new()),
        Err(tiervec::SqliteError::Tiervec(
            tiervec::Error::SearchCancelled { .. }
        ))
    ));
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 3);
}

#[test]
fn a_segment_image_over_the_length_limit_is_stored_in_parts_and_read_back() {
    use rusqlite::limits::Limit;
    let db = Db::new("parts");
    let limit = 4096;
    let c = db.open();
    let ix = SqliteIndex::create(&c, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    for i in 0..200 {
        ix.add(&c, i, &vector(i as u64)).unwrap();
    }
    // the limit that stock SQLite puts at 1 GB, lowered so that the image is longer than one value may be
    c.set_limit(Limit::SQLITE_LIMIT_LENGTH, limit).unwrap();
    assert!(ix.seal(&c).unwrap());
    let sizes: Vec<i64> = c
        .prepare("SELECT length(bytes) FROM v_tv_img ORDER BY part")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let total: i64 = sizes.iter().sum();
    assert!(
        total > limit as i64,
        "image of {total} bytes is over the limit"
    );
    assert!(sizes.len() > 1, "more than one part: {sizes:?}");
    assert!(sizes.iter().all(|&n| n <= limit as i64));
    let q = vector(7);
    let want = ids_scores(&search(&ix, &c, &q, 5));
    assert_eq!(want[0].0, 7);
    drop(ix);
    drop(c);
    // a new connection under the same limit reads the parts back as one image
    let c = db.open();
    c.set_limit(Limit::SQLITE_LIMIT_LENGTH, limit).unwrap();
    let ix = SqliteIndex::open(&c, "v", Config::defaults()).unwrap();
    assert_eq!(ix.segment_count(&c).unwrap(), 1);
    assert_eq!(ids_scores(&search(&ix, &c, &q, 5)), want);
    // the parts are the image of the shared format, in order
    let image: Vec<u8> = c
        .prepare("SELECT bytes FROM v_tv_img ORDER BY part")
        .unwrap()
        .query_map([], |r| r.get::<_, Vec<u8>>(0))
        .unwrap()
        .flat_map(|b| b.unwrap())
        .collect();
    assert_eq!(image.len() as i64, total);
}
