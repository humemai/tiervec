//! The SQLite adapter over a host column (issue #577, store-once): the segments hold links and SQ8 codes only, the walk runs on the codes
//! and the candidates are rescored from the host's own vector column. Run with `--features sqlite-bundled`.
//!
//! What is checked: the recall of this path against the path that keeps its own vectors, that a rescore reads the host column, that an
//! update or a delete of a host row is seen by the next search (a sealed row, a tail row, a rolled back change), that a publish does not
//! lose a row that came in after its plan, and that no table of the index holds a vector.
#![cfg(feature = "sqlite")]

use rusqlite::Connection;
use tiervec::{Config, Hit, Metric, Scratch, SearchParams, SegmentInfo, SqliteIndex};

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

fn blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn config() -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.graph.m = 12;
    cfg.graph.ef_construction = 100;
    cfg.build_threads = 1;
    cfg
}

fn host_db() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    c
}

fn put(c: &Connection, id: i64, v: &[f32]) {
    c.execute(
        "INSERT OR REPLACE INTO h (id, v) VALUES (?1, ?2)",
        rusqlite::params![id, blob(v)],
    )
    .unwrap();
}

fn search(ix: &SqliteIndex, c: &Connection, q: &[f32], k: usize, ef: usize) -> Vec<Hit> {
    ix.search(c, q, &SearchParams::new(k, ef), &mut Scratch::new())
        .unwrap()
}

/// the exact top `k` ids of the live vectors, by the metric
fn exact(rows: &[(i64, Vec<f32>)], q: &[f32], metric: Metric, k: usize) -> Vec<i64> {
    let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    let mut scored: Vec<(f32, i64)> = rows
        .iter()
        .map(|(id, v)| {
            let s = match metric {
                Metric::L2 => -v.iter().zip(q).map(|(a, b)| (a - b) * (a - b)).sum::<f32>(),
                Metric::Dot => v.iter().zip(q).map(|(a, b)| a * b).sum::<f32>(),
                Metric::Cosine => {
                    v.iter().zip(q).map(|(a, b)| a * b).sum::<f32>() / (norm(v) * norm(q))
                }
            };
            (s, *id)
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().take(k).map(|s| s.1).collect()
}

fn recall(hits: &[Hit], truth: &[i64]) -> f64 {
    let found = hits.iter().filter(|h| truth.contains(&h.id)).count();
    found as f64 / truth.len() as f64
}

/// the recall of the external-vector path equals that of the path that keeps its own vectors, within `BAR` (the same graph, the same codes,
/// and a rescore from the same values; cosine differs in the last bits of the stored vector only)
const BAR: f64 = 0.005;

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn the_recall_of_the_host_column_path_equals_the_own_vector_path() {
    let (n, extra, queries, k, ef) = (1500i64, 100i64, 100u64, 10usize, 24usize);
    for metric in [Metric::L2, Metric::Cosine] {
        let own_c = Connection::open_in_memory().unwrap();
        let own = SqliteIndex::create(&own_c, "o", DIM, metric, config()).unwrap();
        let host_c = host_db();
        let rows: Vec<(i64, Vec<f32>)> = (0..n + extra).map(|i| (i, vector(i as u64))).collect();
        for (id, v) in &rows[..n as usize] {
            own.add(&own_c, *id, v).unwrap();
            put(&host_c, *id, v);
        }
        let host = SqliteIndex::create_over(&host_c, "x", "h", "v", DIM, metric, config()).unwrap();
        assert!(own.seal(&own_c).unwrap());
        assert!(host.seal(&host_c).unwrap());
        // a tail beside the segment, in both
        for (id, v) in &rows[n as usize..] {
            own.add(&own_c, *id, v).unwrap();
            put(&host_c, *id, v);
        }
        assert_eq!(host.tail_rows(&host_c).unwrap(), extra as usize);
        let (mut r_own, mut r_host, mut same) = (0.0, 0.0, 0);
        for q in 0..queries {
            let q = vector(10_000 + q);
            let truth = exact(&rows, &q, metric, k);
            let a = search(&own, &own_c, &q, k, ef);
            let b = search(&host, &host_c, &q, k, ef);
            r_own += recall(&a, &truth);
            r_host += recall(&b, &truth);
            same += usize::from(
                a.iter()
                    .map(|h| (h.id, h.score.to_bits()))
                    .eq(b.iter().map(|h| (h.id, h.score.to_bits()))),
            );
        }
        let (r_own, r_host) = (r_own / queries as f64, r_host / queries as f64);
        println!(
            "RESULT recall@{k} {metric:?} n={} ef={ef} own_vectors={r_own:.4} host_column={r_host:.4} identical_lists={same}/{queries}",
            n + extra
        );
        assert!(
            (r_own - r_host).abs() <= BAR,
            "{metric:?}: own {r_own}, host column {r_host}"
        );
        if metric == Metric::L2 {
            // the rescore reads the same values, so the lists are the same to the last bit
            assert_eq!(same as u64, queries, "L2 lists differ");
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn no_table_of_the_index_holds_a_vector_and_the_segment_says_so() {
    let c = host_db();
    for i in 0..200 {
        put(&c, i, &vector(i as u64));
    }
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    assert!(ix.seal(&c).unwrap());
    let tables: Vec<String> = c
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        tables,
        [
            "h",
            "x_tv_del",
            "x_tv_img",
            "x_tv_log",
            "x_tv_manifest",
            "x_tv_seg"
        ]
    );
    let image: Vec<u8> = c
        .query_row("SELECT bytes FROM x_tv_img", [], |r| r.get(0))
        .unwrap();
    let file = std::env::temp_dir().join(format!("tiervec-577-{}.seg", std::process::id()));
    std::fs::write(&file, &image).unwrap();
    let info = SegmentInfo::inspect(&file).unwrap();
    let loaded = tiervec::Segment::load(&file);
    std::fs::remove_file(&file).unwrap();
    assert!(info.external && info.sq8 && !info.fp16);
    assert_eq!(info.minor, 2);
    assert_eq!(info.n, 200);
    for id in [4u16, 13] {
        assert!(
            info.section(id).is_none(),
            "section {id} (VEC, VEC16) is in the image"
        );
    }
    // a file reader has no source for the rows, and says so
    assert!(matches!(loaded, Err(tiervec::Error::Unsupported(_))));
    // the rows of an index over a host column are not written through the index
    assert!(ix.add(&c, 1, &vector(1)).is_err());
    assert!(ix.delete(&c, 1).is_err());
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_rescore_reads_the_host_column() {
    let c = host_db();
    for i in 0..300 {
        put(&c, i, &vector(i as u64));
    }
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    assert!(ix.seal(&c).unwrap());
    // the triggers are what tells the index about a change: without them the row 42 stays a plain candidate of the segment, with the
    // codes of its old vector, and only the rescore can see the new value that the host column holds. The new value is near the old one:
    // a search reads only the rows whose codes say that they can be among the nearest (issue #723)
    c.execute_batch("DROP TRIGGER x_tv_upd").unwrap();
    let mut q = vector(42);
    q[0] += 0.01;
    c.execute(
        "UPDATE h SET v = ?1 WHERE id = 42",
        rusqlite::params![blob(&q)],
    )
    .unwrap();
    let hits = search(&ix, &c, &q, 3, 400);
    assert_eq!(hits[0].id, 42);
    assert_eq!(hits[0].score, 0.0, "the rescore did not read the host row");
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_host_update_or_delete_is_seen_by_the_next_search() {
    let c = host_db();
    let mut rows: Vec<(i64, Vec<f32>)> = (0..400).map(|i| (i, vector(i as u64))).collect();
    for (id, v) in &rows {
        put(&c, *id, v);
    }
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    assert!(ix.seal(&c).unwrap());
    assert_eq!(ix.tail_rows(&c).unwrap(), 0);
    let top = |q: &[f32]| search(&ix, &c, q, 1, 400)[0];

    // an update of a sealed row: found by its new vector at once (the tail), not by the old one
    let q = vector(50_000);
    put(&c, 7, &q);
    rows[7].1 = q.clone();
    assert_eq!((top(&q).id, top(&q).score), (7, 0.0));
    assert_ne!(top(&vector(7)).id, 7);
    assert_eq!(ix.tail_rows(&c).unwrap(), 1);

    // a delete of a sealed row
    assert_eq!(top(&vector(8)).id, 8);
    c.execute("DELETE FROM h WHERE id = 8", []).unwrap();
    rows.retain(|r| r.0 != 8);
    assert_ne!(top(&vector(8)).id, 8);

    // a change that is rolled back leaves no trace, and one inside the transaction is seen by its own search
    let q2 = vector(50_001);
    c.execute_batch("BEGIN").unwrap();
    put(&c, 9, &q2);
    assert_eq!(top(&q2).id, 9);
    c.execute_batch("ROLLBACK").unwrap();
    assert_ne!(top(&q2).id, 9);
    assert_eq!(top(&vector(9)).id, 9);

    // a row below the watermark that is deleted and written again, and one above it
    c.execute("DELETE FROM h WHERE id = 3", []).unwrap();
    let q3 = vector(50_002);
    put(&c, 3, &q3);
    put(&c, 9_000, &vector(50_003));
    rows.retain(|r| r.0 != 3);
    rows.push((3, q3.clone()));
    rows.push((9_000, vector(50_003)));
    assert_eq!(top(&q3).id, 3);
    assert_eq!(top(&vector(50_003)).id, 9_000);

    // after a second seal the changes are folded in: the old copies stay hidden, the new ones are found, nothing is lost
    assert!(ix.seal(&c).unwrap());
    assert_eq!(ix.segment_count(&c).unwrap(), 2);
    assert_eq!(ix.tail_rows(&c).unwrap(), 0);
    assert_eq!((top(&q).id, top(&q).score), (7, 0.0));
    assert_eq!(top(&q3).id, 3);
    assert_eq!(top(&vector(50_003)).id, 9_000);
    assert_ne!(top(&vector(8)).id, 8);
    assert_ne!(top(&vector(7)).id, 7);
    let mut found = 0.0;
    for qi in 0..40u64 {
        let q = vector(60_000 + qi);
        found += recall(
            &search(&ix, &c, &q, 10, 200),
            &exact(&rows, &q, Metric::L2, 10),
        );
    }
    println!(
        "RESULT recall@10 after updates, deletes and a second seal: {:.4}",
        found / 40.0
    );
    assert!(found / 40.0 >= 0.95);
    // an update after the second seal hides the copy of the newest segment too
    let q4 = vector(50_004);
    put(&c, 100, &q4);
    assert_eq!((top(&q4).id, top(&q4).score), (100, 0.0));
    assert_ne!(top(&vector(100)).id, 100);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_publish_does_not_lose_a_row_that_came_after_its_plan() {
    let c = host_db();
    for i in 0..100 {
        put(&c, i, &vector(i as u64));
    }
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    let plan = ix.prepare_seal(&c).unwrap().unwrap();
    // an insert inside the range that the plan would cover (an id below its highest) came after the plan was read
    c.execute("DELETE FROM h WHERE id = 50", []).unwrap();
    put(&c, 50, &vector(50_000));
    c.execute("DELETE FROM h WHERE id = 60", []).unwrap();
    put(&c, 1_000, &vector(1_000));
    // 50 and 60 are rows of the plan that changed; 1000 is above its watermark of 99, so it is the tail
    assert!(ix.publish(&c, &plan).unwrap());
    assert_eq!(ix.tail_rows(&c).unwrap(), 2);
    assert_eq!(search(&ix, &c, &vector(50_000), 1, 200)[0].id, 50);
    assert_eq!(search(&ix, &c, &vector(1_000), 1, 200)[0].id, 1_000);
    assert_ne!(search(&ix, &c, &vector(60), 1, 200)[0].id, 60);
    assert_ne!(search(&ix, &c, &vector(50), 1, 200)[0].id, 50);

    // a row that appears in the range after the plan, with an id that the plan did not read, refuses the publish
    let c2 = host_db();
    for i in (0..100).step_by(2) {
        put(&c2, i, &vector(i as u64));
    }
    let ix2 = SqliteIndex::create_over(&c2, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    let plan = ix2.prepare_seal(&c2).unwrap().unwrap();
    put(&c2, 51, &vector(51));
    assert!(!ix2.publish(&c2, &plan).unwrap());
    let again = ix2.prepare_seal(&c2).unwrap().unwrap();
    assert!(ix2.publish(&c2, &again).unwrap());
    assert_eq!(search(&ix2, &c2, &vector(51), 1, 200)[0].id, 51);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_reopened_database_and_a_dropped_index() {
    let c = host_db();
    for i in 0..120 {
        put(&c, i, &vector(i as u64));
    }
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::Cosine, config()).unwrap();
    assert!(ix.seal(&c).unwrap());
    let ix = SqliteIndex::open(&c, "x", config()).unwrap();
    assert_eq!(search(&ix, &c, &vector(5), 1, 100)[0].id, 5);
    c.execute(
        "UPDATE h SET v = ?1 WHERE id = 5",
        rusqlite::params![blob(&vector(500))],
    )
    .unwrap();
    assert_eq!(search(&ix, &c, &vector(500), 1, 100)[0].id, 5);
    SqliteIndex::drop_index(&c, "x").unwrap();
    // the host table is untouched and writes to it no longer reach an index
    c.execute(
        "UPDATE h SET v = ?1 WHERE id = 6",
        rusqlite::params![blob(&vector(501))],
    )
    .unwrap();
    let left: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name LIKE 'x_tv%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
    assert!(
        SqliteIndex::create_over(&c, "y", "h", "v", DIM, Metric::L2, Config::defaults()).is_err(),
        "an index over a host column needs SQ8 codes"
    );
    assert!(SqliteIndex::create_over(&c, "y", "nope", "v", DIM, Metric::L2, config()).is_err());
    let none: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name LIKE 'y_tv%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(none, 0, "a refused create leaves nothing behind");
}

#[test]
fn a_missing_column_or_an_unstable_row_id_is_refused_and_leaves_nothing() {
    let c = host_db();
    // a SQLite that reads a double-quoted name that does not exist as a string would let a prepare of the column pass
    c.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DQS_DML, true)
        .unwrap();
    let e = SqliteIndex::create_over(&c, "x", "h", "missing", DIM, Metric::L2, config());
    assert!(e.is_err(), "a column that does not exist");
    // a table without an INTEGER PRIMARY KEY: VACUUM may renumber its rowids
    c.execute_batch("CREATE TABLE loose (v BLOB)").unwrap();
    let e = SqliteIndex::create_over(&c, "y", "loose", "v", DIM, Metric::L2, config());
    assert!(
        format!("{}", e.err().unwrap()).contains("INTEGER PRIMARY KEY"),
        "the error names the fix"
    );
    let left: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name LIKE 'x_tv%' OR name LIKE 'y_tv%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_row_with_the_lowest_id_is_in_the_initial_tail() {
    let c = host_db();
    put(&c, i64::MIN, &vector(1));
    put(&c, 5, &vector(2));
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    assert_eq!(ix.tail_rows(&c).unwrap(), 2);
    assert_eq!(search(&ix, &c, &vector(1), 1, 50)[0].id, i64::MIN);
    assert!(ix.seal(&c).unwrap());
    assert_eq!(ix.tail_rows(&c).unwrap(), 0);
    assert_eq!(search(&ix, &c, &vector(1), 1, 50)[0].id, i64::MIN);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn an_update_with_any_conflict_policy_changes_the_mark_version() {
    let c = host_db();
    for i in 0..100 {
        put(&c, i, &vector(i as u64));
    }
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    assert!(ix.seal(&c).unwrap());
    let first = vector(70_000);
    c.execute("UPDATE h SET v = ?1 WHERE id = 7", [blob(&first)])
        .unwrap();
    let ver = |c: &Connection| -> i64 {
        c.query_row(
            "SELECT ver FROM x_tv_del WHERE seg = 0 AND id = 7",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    let plan = ix.prepare_seal(&c).unwrap().unwrap();
    for (n, policy) in ["IGNORE", "ABORT", "REPLACE"].into_iter().enumerate() {
        let q = vector(70_001 + n as u64);
        let before = ver(&c);
        c.execute(
            &format!("UPDATE OR {policy} h SET v = ?1 WHERE id = 7"),
            [blob(&q)],
        )
        .unwrap();
        assert_ne!(ver(&c), before, "{policy} left the mark version");
        assert_eq!(search(&ix, &c, &q, 1, 200)[0].id, 7, "{policy}");
    }
    // end to end: a plan that read the first version does not absorb the row that the updates changed
    assert!(ix.publish(&c, &plan).unwrap());
    assert_eq!(ix.tail_rows(&c).unwrap(), 1);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_plan_does_not_absorb_a_row_that_a_rollback_replaced() {
    let c = host_db();
    for i in 0..100 {
        put(&c, i, &vector(i as u64));
    }
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    assert!(ix.seal(&c).unwrap());
    c.execute_batch("BEGIN").unwrap();
    put(&c, 100, &vector(80_000));
    let plan = ix.prepare_seal(&c).unwrap().unwrap();
    c.execute_batch("ROLLBACK").unwrap();
    let b = vector(80_001);
    put(&c, 100, &b);
    assert!(ix.publish(&c, &plan).unwrap());
    // the row holds other bytes than the plan read: it stays in the exact tail
    assert_eq!(ix.tail_rows(&c).unwrap(), 1);
    let top = search(&ix, &c, &b, 1, 200)[0];
    assert_eq!((top.id, top.score), (100, 0.0));
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_preparation_holds_no_read_lock_while_it_builds() {
    let path = std::env::temp_dir().join(format!("tiervec-577-lock-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let open = || {
        let c = Connection::open(&path).unwrap();
        c.pragma_update(None, "journal_mode", "DELETE").unwrap();
        c.busy_timeout(std::time::Duration::ZERO).unwrap();
        c
    };
    let c = open();
    c.execute_batch(
        "CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB); CREATE TABLE side (a INTEGER)",
    )
    .unwrap();
    c.execute_batch("BEGIN").unwrap();
    for i in 0..200 {
        put(&c, i, &vector(i as u64));
    }
    c.execute_batch("COMMIT").unwrap();
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    // the build calls this from inside, and a write of another connection must commit then: no read lock is held
    let writer = std::sync::Mutex::new(open());
    let (calls, locked) = (
        std::sync::atomic::AtomicUsize::new(0),
        std::sync::atomic::AtomicUsize::new(0),
    );
    let during = || {
        calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if writer
            .lock()
            .unwrap()
            .execute("INSERT INTO side VALUES (1)", [])
            .is_err()
        {
            locked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    };
    let plan = ix.prepare_seal_observed(&c, &during);
    drop(writer);
    let _ = std::fs::remove_file(&path);
    assert_eq!(plan.unwrap().unwrap().rows(), 200);
    assert!(calls.into_inner() > 0, "the build never called back");
    assert_eq!(
        locked.into_inner(),
        0,
        "a write found the database locked during the build"
    );
}

#[test]
fn a_temp_table_of_the_same_name_does_not_answer_the_host_reads() {
    let c = host_db();
    for i in 0..100 {
        put(&c, i, &vector(i as u64));
    }
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    assert!(ix.seal(&c).unwrap());
    c.execute_batch("CREATE TEMP TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    for i in 0..100 {
        c.execute(
            "INSERT INTO temp.h VALUES (?1, ?2)",
            rusqlite::params![i, blob(&vector(5_000 + i as u64))],
        )
        .unwrap();
    }
    let top = search(&ix, &c, &vector(7), 1, 200)[0];
    assert_eq!((top.id, top.score), (7, 0.0));
}

#[test]
fn a_column_called_rowid_does_not_stand_for_the_id() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, rowid INTEGER, v BLOB)")
        .unwrap();
    for (id, seed) in [(5, 1u64), (9, 2)] {
        c.execute(
            "INSERT INTO h (id, rowid, v) VALUES (?1, 7, ?2)",
            rusqlite::params![id, blob(&vector(seed))],
        )
        .unwrap();
    }
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    let mut ids: Vec<i64> = search(&ix, &c, &vector(1), 5, 50)
        .iter()
        .map(|h| h.id)
        .collect();
    ids.sort();
    assert_eq!(ids, [5, 9]);
    assert!(ix.seal(&c).unwrap());
    assert_eq!(search(&ix, &c, &vector(2), 1, 50)[0].id, 9);
}

#[test]
fn a_host_table_with_another_unique_constraint_is_refused() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, k INTEGER UNIQUE, v BLOB)")
        .unwrap();
    let e = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config());
    assert!(format!("{}", e.err().unwrap()).contains("UNIQUE"));
}

#[test]
fn an_index_of_the_older_layout_is_refused_with_the_fix() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch(
        "CREATE TABLE o_tv_manifest (k INTEGER PRIMARY KEY CHECK (k = 1), fingerprint TEXT NOT NULL, dim INTEGER NOT NULL,
            metric INTEGER NOT NULL, version INTEGER NOT NULL, next_seg INTEGER NOT NULL);
         INSERT INTO o_tv_manifest VALUES (1, 'x', 8, 2, 0, 1);",
    )
    .unwrap();
    let e = SqliteIndex::open(&c, "o", config());
    let text = format!("{}", e.err().unwrap());
    assert!(
        text.contains("drop_index")
            && text.contains("create it again")
            && text.contains("o_tv_vec")
            && text.contains("export"),
        "{text}"
    );
}

#[test]
fn drop_index_leaves_a_trigger_of_the_host_with_the_same_name() {
    let c = host_db();
    let ix = SqliteIndex::create(&c, "x", DIM, Metric::L2, config()).unwrap();
    drop(ix);
    c.execute_batch("CREATE TRIGGER x_tv_ins AFTER INSERT ON h BEGIN SELECT 1; END")
        .unwrap();
    SqliteIndex::drop_index(&c, "x").unwrap();
    let kept: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'trigger' AND name = 'x_tv_ins'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(kept, 1);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_plan_is_refused_when_the_watermark_is_not_the_one_it_read() {
    let c = host_db();
    for i in 0..100 {
        put(&c, i, &vector(i as u64));
    }
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    assert!(ix.seal(&c).unwrap());
    c.execute_batch("BEGIN").unwrap();
    for i in 100..200 {
        put(&c, i, &vector(i as u64));
    }
    assert!(ix.seal(&c).unwrap());
    put(&c, 300, &vector(300));
    let plan = ix.prepare_seal(&c).unwrap().unwrap();
    c.execute_batch("ROLLBACK").unwrap();
    // the same manifest version again, with another watermark, and a row that no plan has read
    for i in 100..110 {
        put(&c, i, &vector(i as u64));
    }
    assert!(ix.seal(&c).unwrap());
    put(&c, 150, &vector(150));
    assert!(!ix.publish(&c, &plan).unwrap());
    assert_eq!(ix.tail_rows(&c).unwrap(), 1);
    assert_eq!(search(&ix, &c, &vector(150), 1, 200)[0].id, 150);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_planned_row_that_the_host_lost_is_not_offered_by_the_segment() {
    let c = host_db();
    put(&c, 1, &vector(1));
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    assert!(ix.seal(&c).unwrap());
    c.execute_batch("BEGIN").unwrap();
    put(&c, 2, &vector(2));
    let plan = ix.prepare_seal(&c).unwrap().unwrap();
    c.execute_batch("ROLLBACK").unwrap();
    assert!(ix.publish(&c, &plan).unwrap());
    // the lost row would take the only rescore slot
    let hits = search(&ix, &c, &vector(2), 1, 1);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, 1);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_seal_writes_marks_only_for_segments_that_hold_the_id() {
    let c = host_db();
    put(&c, 1_000, &vector(1_000));
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    assert!(ix.seal(&c).unwrap());
    for i in 0..12 {
        put(&c, i, &vector(i as u64));
        assert!(ix.seal(&c).unwrap());
    }
    // the row `seg = -2` is the token of the marks (issue #742), not a mark
    let marks: i64 = c
        .query_row("SELECT count(*) FROM x_tv_del WHERE seg <> -2", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(marks, 0, "no older segment holds any of these ids");
    // an update still hides the old copy in every segment that has it
    put(&c, 3, &vector(9_003));
    assert!(ix.seal(&c).unwrap());
    // the older segment that held id 3 (the 5th, after the one of id 1000 and the ids 0, 1, 2) has its tombstone, and no other one has any
    let tombstones: Vec<(i64, i64)> = c
        .prepare("SELECT seg, id FROM x_tv_del WHERE seg <> -2 ORDER BY seg, id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(tombstones, vec![(5, 3)]);
    let q = vector(3);
    assert_ne!(search(&ix, &c, &q, 1, 200)[0].id, 3);
    assert_eq!(search(&ix, &c, &vector(9_003), 1, 200)[0].id, 3);
}

#[test]
fn a_primary_key_that_is_not_a_rowid_alias_is_refused() {
    for ddl in [
        "CREATE TABLE h (id INTEGER PRIMARY KEY DESC, v BLOB)",
        "CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB) WITHOUT ROWID",
    ] {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(ddl).unwrap();
        let e = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config());
        assert!(
            format!("{}", e.err().unwrap()).contains("alias of the rowid"),
            "{ddl}"
        );
    }
}

/// a database file that two connections open
fn file_db(name: &str) -> (std::path::PathBuf, impl Fn() -> Connection) {
    let path = std::env::temp_dir().join(format!("tiervec-577-{name}-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let p = path.clone();
    (path, move || {
        let c = Connection::open(&p).unwrap();
        c.pragma_update(None, "journal_mode", "DELETE").unwrap();
        c.busy_timeout(std::time::Duration::ZERO).unwrap();
        c
    })
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn the_own_vector_search_holds_no_read_lock_while_it_walks() {
    let (path, open) = file_db("walk");
    let c = open();
    let ix = SqliteIndex::create(&c, "x", DIM, Metric::L2, config()).unwrap();
    for i in 0..100 {
        ix.add(&c, i, &vector(i as u64)).unwrap();
    }
    assert!(ix.seal(&c).unwrap());
    let other = std::sync::Mutex::new(open());
    other
        .lock()
        .unwrap()
        .execute_batch("CREATE TABLE side (a INTEGER)")
        .unwrap();
    let (calls, locked) = (
        std::sync::atomic::AtomicUsize::new(0),
        std::sync::atomic::AtomicUsize::new(0),
    );
    // the filter runs during the walk of the segment: a commit of another connection must go through then
    let filter = |_id: i64| {
        calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if other
            .lock()
            .unwrap()
            .execute("INSERT INTO side VALUES (1)", [])
            .is_err()
        {
            locked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        true
    };
    let params = SearchParams::new(5, 50).filter(&filter);
    let hits = ix.search(&c, &vector(3), &params, &mut Scratch::new());
    drop(other);
    let _ = std::fs::remove_file(&path);
    assert_eq!(hits.unwrap().len(), 5);
    assert!(calls.into_inner() > 0);
    assert_eq!(locked.into_inner(), 0, "a write was blocked by the search");
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_filter_that_panics_leaves_no_transaction_of_the_adapter_open() {
    let (path, open) = file_db("panic");
    let c = open();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    for i in 0..100 {
        put(&c, i, &vector(i as u64));
    }
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    assert!(ix.seal(&c).unwrap());
    // a hosted search calls the filter inside its snapshot
    let filter = |_id: i64| -> bool { panic!("the filter fails") };
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let params = SearchParams::new(5, 50).filter(&filter);
        let _ = ix.search(&c, &vector(3), &params, &mut Scratch::new());
    }));
    assert!(caught.is_err());
    assert!(c.is_autocommit(), "the adapter's transaction is still open");
    let other = open();
    other
        .execute_batch("CREATE TABLE side (a INTEGER)")
        .expect("another connection cannot write");
    // a transaction of the caller is left alone
    c.execute_batch("BEGIN").unwrap();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let params = SearchParams::new(5, 50).filter(&filter);
        let _ = ix.search(&c, &vector(3), &params, &mut Scratch::new());
    }));
    assert!(caught.is_err());
    assert!(!c.is_autocommit());
    c.execute_batch("ROLLBACK").unwrap();
    drop(other);
    drop(c);
    let _ = std::fs::remove_file(&path);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn temp_tables_named_like_the_index_tables_are_left_alone_and_not_read() {
    let c = host_db();
    for i in 0..100 {
        put(&c, i, &vector(i as u64));
    }
    c.execute_batch(
        "CREATE TEMP TABLE x_tv_vec (a); CREATE TEMP TABLE x_tv_del (seg INTEGER, id INTEGER, ver INTEGER);",
    )
    .unwrap();
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    let temp: i64 = c
        .query_row(
            "SELECT count(*) FROM temp.sqlite_master WHERE name IN ('x_tv_vec', 'x_tv_del')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(temp, 2, "create_over dropped a TEMP table of the caller");
    assert!(ix.seal(&c).unwrap());
    // the trigger writes the mark to main.x_tv_del: the read must see it, not the empty TEMP table of that name
    put(&c, 7, &vector(9_007));
    let top = search(&ix, &c, &vector(9_007), 1, 200)[0];
    assert_eq!((top.id, top.score), (7, 0.0));
    assert_ne!(search(&ix, &c, &vector(7), 1, 200)[0].id, 7);
    assert!(ix.seal(&c).unwrap());
    SqliteIndex::drop_index(&c, "x").unwrap();
    let temp: i64 = c
        .query_row(
            "SELECT count(*) FROM temp.sqlite_master WHERE name IN ('x_tv_vec', 'x_tv_del')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(temp, 2, "drop_index dropped a TEMP table of the caller");
    let main: i64 = c
        .query_row(
            "SELECT count(*) FROM main.sqlite_master WHERE name LIKE 'x_tv_%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(main, 0);
}

#[test]
fn drop_index_finds_the_triggers_of_a_host_table_spelled_in_another_case() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE H (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    SqliteIndex::drop_index(&c, "x").unwrap();
    let left: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'trigger'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
    // a write to the host must not fail on a trigger that points at dropped tables
    c.execute("INSERT INTO H VALUES (1, ?1)", [blob(&vector(1))])
        .unwrap();
    c.execute("UPDATE H SET v = ?1", [blob(&vector(2))])
        .unwrap();
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_plan_of_a_dropped_index_is_not_published_into_the_one_made_again() {
    let c = host_db();
    for i in 0..50 {
        put(&c, i, &vector(i as u64));
    }
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    let plan = ix.prepare_seal(&c).unwrap().unwrap();
    SqliteIndex::drop_index(&c, "x").unwrap();
    let again = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    // the same name, the same version 0 and the same watermark: only the instance tells them apart (the handle knows its own, so this is an error)
    assert!(again.publish(&c, &plan).is_err());
    assert_eq!(again.segment_count(&c).unwrap(), 0);
    assert_eq!(again.tail_rows(&c).unwrap(), 50);
    // the plan of the index itself is still good, also through another handle of it
    let opened = SqliteIndex::open(&c, "x", config()).unwrap();
    let own = opened.prepare_seal(&c).unwrap().unwrap();
    assert!(again.publish(&c, &own).unwrap());
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_rolled_back_replace_with_the_same_bytes_leaves_one_live_copy() {
    let c = host_db();
    put(&c, 1, &[0.0; DIM]);
    put(&c, 2, &[1.0; DIM]);
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    assert!(ix.seal(&c).unwrap());
    c.execute_batch("BEGIN").unwrap();
    put(&c, 1, &[0.0; DIM]);
    let plan = ix.prepare_seal(&c).unwrap().unwrap();
    c.execute_batch("ROLLBACK").unwrap();
    assert!(ix.publish(&c, &plan).unwrap());
    // two copies of row 1 would take both rescore slots and leave row 2 out
    let mut ids: Vec<i64> = search(&ix, &c, &[0.0; DIM], 2, 2)
        .iter()
        .map(|h| h.id)
        .collect();
    ids.sort();
    assert_eq!(ids, vec![1, 2]);
}

fn only_config() -> Config {
    let mut cfg = config();
    cfg.graph.sq8_only = true;
    cfg
}

/// the same rows in an index of the given mode (`own`: the index keeps the vectors, else they stay in the host column), sealed in `batches`
fn filled(
    cfg: Config,
    own: bool,
    rows: &[(i64, Vec<f32>)],
    batches: usize,
) -> (Connection, SqliteIndex) {
    let c = host_db();
    let ix = if own {
        SqliteIndex::create(&c, "x", DIM, Metric::L2, cfg).unwrap()
    } else {
        SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, cfg).unwrap()
    };
    for part in rows.chunks(rows.len().div_ceil(batches)) {
        for (id, v) in part {
            if own {
                ix.add(&c, *id, v).unwrap();
            } else {
                put(&c, *id, v);
            }
        }
        assert!(ix.seal(&c).unwrap());
    }
    (c, ix)
}

fn recall_of(ix: &SqliteIndex, c: &Connection, rows: &[(i64, Vec<f32>)]) -> f64 {
    let (mut found, mut all) = (0usize, 0usize);
    for q in 0..40u64 {
        let q = vector(70_000 + q);
        let truth = exact(rows, &q, Metric::L2, 10);
        let got = search(ix, c, &q, 10, 200);
        found += got.iter().filter(|h| truth.contains(&h.id)).count();
        all += truth.len();
    }
    found as f64 / all as f64
}

/// the codes-only mode (`graph.sq8Only`, #562, #597) is accepted by both kinds of index and searches from the codes: its recall is that of
/// the fp32 path on the same rows, to within what the codes cost, and a merge keeps it
#[test]
fn the_codes_only_mode_searches_from_codes_in_both_kinds_of_index() {
    let rows: Vec<(i64, Vec<f32>)> = (0..900).map(|i| (i, vector(i as u64))).collect();
    for own in [true, false] {
        let (c0, base) = filled(config(), own, &rows, 3);
        let base_recall = recall_of(&base, &c0, &rows);
        let (c, ix) = filled(only_config(), own, &rows, 3);
        let r = recall_of(&ix, &c, &rows);
        assert!(base_recall >= 0.99, "own={own}: fp32 path {base_recall}");
        assert!(
            r >= 0.9,
            "own={own}: codes only {r} (fp32 path {base_recall})"
        );
        // a delete and an update of sealed rows are honoured, a merge keeps the answers
        if own {
            assert!(ix.delete(&c, 5).unwrap());
            ix.add(&c, 6, &vector(9_006)).unwrap();
        } else {
            c.execute("DELETE FROM h WHERE id = 5", []).unwrap();
            put(&c, 6, &vector(9_006));
        }
        assert!(
            search(&ix, &c, &vector(5), 5, 200)
                .iter()
                .all(|h| h.id != 5)
        );
        assert_eq!(search(&ix, &c, &vector(9_006), 1, 200)[0].id, 6);
        while ix.merge_now(&c).unwrap() {}
        assert_eq!(ix.segment_count(&c).unwrap(), 1);
        assert!(
            search(&ix, &c, &vector(5), 5, 200)
                .iter()
                .all(|h| h.id != 5)
        );
        assert_eq!(search(&ix, &c, &vector(9_006), 1, 200)[0].id, 6);
    }
}

/// a search of a codes-only index over a host column never reads the host column when the tail is empty, and reads it for the tail only
#[cfg(feature = "sqlite-bundled")]
#[test]
fn a_codes_only_search_does_not_read_the_host_column() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let rows: Vec<(i64, Vec<f32>)> = (0..600).map(|i| (i, vector(i as u64))).collect();
    for only in [true, false] {
        let (mut c, ix) = filled(if only { only_config() } else { config() }, false, &rows, 2);
        let reads = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&reads);
        c.authorizer(Some(move |ctx: AuthContext<'_>| {
            if let AuthAction::Read {
                table_name: "h",
                column_name: "v",
            } = ctx.action
            {
                seen.fetch_add(1, Ordering::SeqCst);
            }
            Authorization::Allow
        }))
        .unwrap();
        let hits = search(&ix, &c, &vector(300), 5, 100);
        assert!(!hits.is_empty());
        let n = reads.load(Ordering::SeqCst);
        // the fp32 path rescores from the host column; codes only does not touch it
        assert_eq!(n == 0, only, "only={only}: {n} reads of the host column");
        if only {
            // a row of the tail is read, exactly, and the sealed rows still need nothing from the host
            put(&c, 5_000, &vector(5_000));
            reads.store(0, Ordering::SeqCst);
            assert_eq!(search(&ix, &c, &vector(5_000), 1, 100)[0].id, 5_000);
            assert!(reads.load(Ordering::SeqCst) > 0);
            // and a denied host column does not stop a search that has no tail
            assert!(ix.seal(&c).unwrap());
            c.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
                AuthAction::Read {
                    table_name: "h",
                    column_name: "v",
                } => Authorization::Deny,
                _ => Authorization::Allow,
            }))
            .unwrap();
            assert_eq!(search(&ix, &c, &vector(300), 1, 100)[0].id, 300);
        }
    }
}

/// a host row with a NULL vector is not in the tail, so a codes-only search with no real tail row never names the host column (#603)
#[cfg(feature = "sqlite-bundled")]
#[test]
fn a_null_vector_row_does_not_make_a_codes_only_search_read_the_host_column() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let rows: Vec<(i64, Vec<f32>)> = (0..600).map(|i| (i, vector(i as u64))).collect();
    let (mut c, ix) = filled(only_config(), false, &rows, 2);
    let deny = |c: &mut Connection, on: bool| {
        if on {
            c.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
                AuthAction::Read {
                    table_name: "h",
                    column_name: "v",
                } => Authorization::Deny,
                _ => Authorization::Allow,
            }))
            .unwrap();
        } else {
            c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
                .unwrap();
        }
    };
    // a search with the host column denied: it finds the sealed row, or it fails
    let sealed = |c: &mut Connection, what: &str| {
        deny(c, true);
        let found = ix.search(
            c,
            &vector(300),
            &SearchParams::new(1, 100),
            &mut Scratch::new(),
        );
        deny(c, false);
        let hits = found.unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(hits[0].id, 300, "{what}");
    };
    sealed(&mut c, "sealed only");
    // an unsealed row with no vector
    c.execute("INSERT INTO h (id, v) VALUES (5000, NULL)", [])
        .unwrap();
    sealed(&mut c, "inserted NULL");
    // a sealed row set to NULL (it has a `seg = 0` mark), and another one deleted
    c.execute("UPDATE h SET v = NULL WHERE id = 7", []).unwrap();
    c.execute("DELETE FROM h WHERE id = 8", []).unwrap();
    sealed(&mut c, "sealed row set to NULL");
    // a NULL row that gets a vector (by a replace, and by an update) is in the tail again, and the search finds it
    put(&c, 5000, &vector(5000));
    assert_eq!(search(&ix, &c, &vector(5000), 1, 100)[0].id, 5000);
    c.execute("UPDATE h SET v = NULL WHERE id = 5000", [])
        .unwrap();
    sealed(&mut c, "set back to NULL");
    c.execute("UPDATE h SET v = ?1 WHERE id = 7", [blob(&vector(7))])
        .unwrap();
    assert_eq!(search(&ix, &c, &vector(7), 1, 100)[0].id, 7);
    // an index made over a table that already holds a NULL row
    let c2 = host_db();
    c2.execute("INSERT INTO h (id, v) VALUES (1, NULL)", [])
        .unwrap();
    let ix2 = SqliteIndex::create_over(&c2, "x", "h", "v", DIM, Metric::L2, only_config()).unwrap();
    put(&c2, 2, &vector(2));
    assert!(ix2.seal(&c2).unwrap());
    let mut c2 = c2;
    deny(&mut c2, true);
    let hits = ix2.search(
        &c2,
        &vector(2),
        &SearchParams::new(1, 100),
        &mut Scratch::new(),
    );
    assert_eq!(hits.unwrap()[0].id, 2);
}

/// a `seg = -1` mark that was written from a masked read (an authorizer answered `Ignore` to the host vector column, so it read as NULL) does
/// not hide a row that holds a vector: the backfill of `create_over` and the insert trigger both run under the caller's authorizer (#603, review)
#[cfg(feature = "sqlite-bundled")]
#[test]
fn a_mark_written_under_a_masking_authorizer_does_not_hide_the_row() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let mask = |c: &mut Connection, on: bool| {
        if on {
            c.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
                AuthAction::Read {
                    table_name: "h",
                    column_name: "v",
                } => Authorization::Ignore,
                _ => Authorization::Allow,
            }))
            .unwrap();
        } else {
            c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
                .unwrap();
        }
    };
    // the backfill: a row with a vector exists when the index is made on a masked connection
    let mut c = host_db();
    put(&c, 1, &vector(1));
    mask(&mut c, true);
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, only_config()).unwrap();
    // the insert trigger: a row is written on a masked connection
    put(&c, 2, &vector(2));
    mask(&mut c, false);
    assert_eq!(search(&ix, &c, &vector(1), 1, 100)[0].id, 1);
    assert_eq!(search(&ix, &c, &vector(2), 1, 100)[0].id, 2);
    // a genuinely NULL row is still left out of the probe
    c.execute("INSERT INTO h (id, v) VALUES (3, NULL)", [])
        .unwrap();
    let ids: Vec<i64> = search(&ix, &c, &vector(2), 5, 100)
        .iter()
        .map(|h| h.id)
        .collect();
    assert!(!ids.contains(&3), "{ids:?}");
}

/// a trigger name that the host already uses is refused by `create_over` with nothing created, and `drop_index` leaves a trigger of the host
/// alone when it has the name of one of the index's triggers but is not the index's (#610)
#[test]
fn the_trigger_names_of_an_index_belong_to_it() {
    let tables = |c: &Connection| -> i64 {
        c.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name LIKE 'x\\_tv\\_%' ESCAPE '\\' AND type = 'table'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    for suffix in ["ins", "upd", "del", "nul"] {
        let c = host_db();
        c.execute_batch(&format!(
            "CREATE TABLE other (a); CREATE TRIGGER x_tv_{suffix} AFTER INSERT ON other BEGIN SELECT 1; END;"
        ))
        .unwrap();
        let e = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, only_config())
            .err()
            .unwrap()
            .to_string();
        assert!(
            e.contains(&format!("x_tv_{suffix}")) && e.contains("another name"),
            "{suffix}: {e}"
        );
        assert_eq!(tables(&c), 0, "{suffix}: a table was left behind");
        let n: i64 = c
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'trigger'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "{suffix}: only the host's trigger remains");
    }
    // a normal create and drop remove all four triggers and the tables
    let c = host_db();
    SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, only_config()).unwrap();
    let triggers = |c: &Connection| -> i64 {
        c.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'trigger'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(triggers(&c), 4);
    SqliteIndex::drop_index(&c, "x").unwrap();
    assert_eq!((triggers(&c), tables(&c)), (0, 0));
    // the host replaces one of the index's triggers by its own of the same name (on the same table): the drop leaves it
    let c = host_db();
    SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, only_config()).unwrap();
    c.execute_batch(
        "DROP TRIGGER x_tv_upd; CREATE TRIGGER x_tv_upd AFTER UPDATE ON h BEGIN SELECT 1; END;",
    )
    .unwrap();
    let e = SqliteIndex::drop_index(&c, "x").err().unwrap().to_string();
    assert!(e.contains("x_tv_upd") && e.contains("by hand"), "{e}");
    assert_eq!(triggers(&c), 4, "nothing was dropped");
    SqliteIndex::open(&c, "x", only_config()).unwrap();
}

/// `drop_index` takes a trigger as the index's own only when its SQL is the text that `create_over` wrote (#610, review of #620)
#[cfg(feature = "sqlite-bundled")]
#[test]
fn drop_index_recognizes_its_triggers_by_their_text_and_name_as_sqlite_does() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let names = |c: &Connection| -> Vec<String> {
        c.prepare("SELECT name FROM sqlite_master WHERE type = 'trigger' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    };
    // a trigger of the host that has the index's name and quotes the mark table in a literal is not the index's
    let c = host_db();
    SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, only_config()).unwrap();
    c.execute_batch(
        "DROP TRIGGER x_tv_nul; CREATE TRIGGER x_tv_nul AFTER INSERT ON h BEGIN SELECT 'INTO \"x_tv_del\"'; END;",
    )
    .unwrap();
    let e = SqliteIndex::drop_index(&c, "x").err().unwrap().to_string();
    assert!(e.contains("x_tv_nul") && e.contains("by hand"), "{e}");
    assert_eq!(names(&c).len(), 4, "nothing was dropped");
    SqliteIndex::open(&c, "x", only_config()).unwrap();
    // dropped by hand, the index drops
    c.execute_batch("DROP TRIGGER x_tv_nul").unwrap();
    c.execute_batch(
        "CREATE TRIGGER x_tv_nul AFTER INSERT ON h BEGIN SELECT 1; END; DROP TRIGGER x_tv_nul",
    )
    .unwrap();
    SqliteIndex::drop_index(&c, "x").unwrap();
    assert!(names(&c).is_empty());
    // another spelling of the index name finds and drops its triggers and tables
    let c = host_db();
    SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, only_config()).unwrap();
    SqliteIndex::drop_index(&c, "X").unwrap();
    assert!(names(&c).is_empty(), "{:?}", names(&c));
    let left: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name LIKE 'x\\_tv\\_%' ESCAPE '\\'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
    // a masked `sqlite_master.sql` is an error that names the cause, and nothing is dropped
    let mut c = host_db();
    SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, only_config()).unwrap();
    let before = names(&c);
    c.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
        AuthAction::Read {
            table_name: "sqlite_master",
            column_name: "sql",
        } => Authorization::Ignore,
        _ => Authorization::Allow,
    }))
    .unwrap();
    let e = SqliteIndex::drop_index(&c, "x").err().unwrap().to_string();
    c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    assert!(
        e.contains("sqlite_master.sql") && e.contains("nothing was dropped"),
        "{e}"
    );
    assert_eq!(names(&c), before);
    SqliteIndex::open(&c, "x", only_config()).unwrap();
}

/// a renamed column rewrites the triggers: `drop_index` refuses, and drops once they are dropped by hand; a masked manifest field refuses (#620)
#[cfg(feature = "sqlite-bundled")]
#[test]
fn drop_index_refuses_triggers_that_are_not_its_text_and_unreadable_fields() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let c = host_db();
    SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, only_config()).unwrap();
    c.execute_batch("ALTER TABLE h RENAME COLUMN v TO w")
        .unwrap();
    let e = SqliteIndex::drop_index(&c, "x").err().unwrap().to_string();
    assert!(
        e.contains("trigger `x_tv_upd` on `h` is not the text this index created")
            && e.contains("drop that trigger by hand, then drop the index again"),
        "{e}"
    );
    let n = |c: &Connection, ty: &str| -> i64 {
        c.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = ?1 AND name LIKE 'x\\_tv\\_%' ESCAPE '\\'",
            [ty],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!((n(&c, "trigger"), n(&c, "table")), (4, 5));
    c.execute_batch(
        "DROP TRIGGER x_tv_ins; DROP TRIGGER x_tv_upd; DROP TRIGGER x_tv_del; DROP TRIGGER x_tv_nul",
    )
    .unwrap();
    SqliteIndex::drop_index(&c, "x").unwrap();
    assert_eq!((n(&c, "trigger"), n(&c, "table")), (0, 0));
    // a masked `host_col` of the manifest
    let mut c = host_db();
    SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, only_config()).unwrap();
    c.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
        AuthAction::Read {
            table_name: "x_tv_manifest",
            column_name: "host_col",
        } => Authorization::Ignore,
        _ => Authorization::Allow,
    }))
    .unwrap();
    let e = SqliteIndex::drop_index(&c, "x").err().unwrap().to_string();
    c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    assert!(
        e.contains("x_tv_manifest") && e.contains("nothing was dropped"),
        "{e}"
    );
    assert_eq!((n(&c, "trigger"), n(&c, "table")), (4, 5));
    // a stray table of the name of the vector table does not turn a host-column index into an own-vector one
    let c = host_db();
    SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, only_config()).unwrap();
    c.execute_batch("CREATE TABLE x_tv_vec (a)").unwrap();
    let e = SqliteIndex::drop_index(&c, "x").err().unwrap().to_string();
    assert!(
        e.contains("`_tv_vec`") && e.contains("nothing was dropped"),
        "{e}"
    );
    assert_eq!((n(&c, "trigger"), n(&c, "table")), (4, 6));
    c.execute_batch("DROP TABLE x_tv_vec").unwrap();
    SqliteIndex::drop_index(&c, "x").unwrap();
    assert_eq!((n(&c, "trigger"), n(&c, "table")), (0, 0));
}

/// a masked `pragma_table_info.name` must not make a current manifest read as the layout before host columns: `drop_index` refuses before any
/// DDL, so no host trigger is left writing a dropped table (#624)
#[cfg(feature = "sqlite-bundled")]
#[test]
fn drop_index_refuses_a_masked_table_info() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let mut c = host_db();
    SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, only_config()).unwrap();
    let count = |c: &Connection| -> i64 {
        c.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name LIKE 'x\\_tv\\_%' ESCAPE '\\'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    let before = count(&c);
    assert_eq!(before, 9);
    c.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
        AuthAction::Read {
            table_name: "pragma_table_info",
            column_name: "name",
        } => Authorization::Ignore,
        _ => Authorization::Allow,
    }))
    .unwrap();
    let e = SqliteIndex::drop_index(&c, "x").err().unwrap().to_string();
    c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    assert!(
        e.contains("column names of the manifest cannot be read")
            && e.contains("nothing was dropped"),
        "{e}"
    );
    assert_eq!(count(&c), before);
    // the host still writes, and the index drops once the metadata is readable
    c.execute_batch("INSERT INTO h (id) VALUES (1000)").unwrap();
    SqliteIndex::drop_index(&c, "x").unwrap();
    assert_eq!(count(&c), 0);
}

/// an index made before the host columns (its manifest has none) is dropped as an own-vector index (#620)
#[test]
fn drop_index_drops_an_index_of_the_layout_before_host_columns() {
    let c = host_db();
    SqliteIndex::create(&c, "x", DIM, Metric::L2, config()).unwrap();
    for col in ["host_table", "host_col", "host_id", "watermark"] {
        c.execute_batch(&format!("ALTER TABLE x_tv_manifest DROP COLUMN {col}"))
            .unwrap();
    }
    SqliteIndex::drop_index(&c, "x").unwrap();
    let left: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name LIKE 'x\\_tv\\_%' ESCAPE '\\'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

/// an own-vector index whose trigger of one of our names has SQL that cannot be read is refused, not taken for the host's (#620)
#[cfg(feature = "sqlite-bundled")]
#[test]
fn drop_index_refuses_an_own_vector_trigger_with_masked_sql() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let mut c = host_db();
    SqliteIndex::create(&c, "x", DIM, Metric::L2, config()).unwrap();
    c.execute_batch("CREATE TRIGGER x_tv_ins AFTER INSERT ON h BEGIN SELECT 1; END")
        .unwrap();
    c.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
        AuthAction::Read {
            table_name: "sqlite_master",
            column_name: "sql",
        } => Authorization::Ignore,
        _ => Authorization::Allow,
    }))
    .unwrap();
    let e = SqliteIndex::drop_index(&c, "x").err().unwrap().to_string();
    c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    assert!(
        e.contains("x_tv_ins") && e.contains("cannot be read") && e.contains("nothing was dropped"),
        "{e}"
    );
    SqliteIndex::open(&c, "x", config()).unwrap();
}

/// an index opens only with the codes-only setting that it was made with
#[test]
fn the_codes_only_setting_is_fixed_when_the_index_is_made() {
    let rows: Vec<(i64, Vec<f32>)> = (0..60).map(|i| (i, vector(i as u64))).collect();
    for own in [true, false] {
        let (c, _) = filled(only_config(), own, &rows, 1);
        let e = SqliteIndex::open(&c, "x", config()).err().unwrap();
        assert!(
            matches!(
                e,
                tiervec::SqliteError::Tiervec(tiervec::Error::Mismatch(_))
            ),
            "own={own}: {e}"
        );
        SqliteIndex::open(&c, "x", only_config()).unwrap();
        let (c, _) = filled(config(), own, &rows, 1);
        let e = SqliteIndex::open(&c, "x", only_config()).err().unwrap();
        assert!(
            matches!(
                e,
                tiervec::SqliteError::Tiervec(tiervec::Error::Mismatch(_))
            ),
            "own={own}: {e}"
        );
    }
}

/// an index over a host column makes no `_tv_vec` table, so a table of that name is refused when the index is made (as the CREATE of it
/// was before), and `drop_index` can still tell the two kinds of index apart
#[test]
fn create_over_refuses_a_name_whose_vec_table_exists() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB); CREATE TABLE ix_tv_vec (x)")
        .unwrap();
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    let e = SqliteIndex::create_over(&c, "ix", "h", "v", 4, Metric::L2, cfg)
        .err()
        .expect("the name is refused");
    assert!(e.to_string().contains("ix_tv_vec"), "{e}");
    // nothing of the index was made
    let n: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name LIKE 'ix\\_tv\\_%' ESCAPE '\\' AND name <> 'ix_tv_vec'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
}
