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
    assert_eq!(tables, ["h", "x_tv_del", "x_tv_manifest", "x_tv_seg"]);
    let image: Vec<u8> = c
        .query_row("SELECT image FROM x_tv_seg", [], |r| r.get(0))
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
    // codes of its old vector, and only the rescore can see the new value that the host column holds
    c.execute_batch("DROP TRIGGER x_tv_upd").unwrap();
    let q = vector(77_777);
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
    let plan = ix.prepare_seal(&c).unwrap().unwrap();
    for policy in ["IGNORE", "ABORT", "REPLACE"] {
        let q = vector(70_001);
        c.execute(
            &format!("UPDATE OR {policy} h SET v = ?1 WHERE id = 7"),
            [blob(&q)],
        )
        .unwrap();
        assert_eq!(search(&ix, &c, &q, 1, 200)[0].id, 7, "{policy}");
        c.execute("UPDATE h SET v = ?1 WHERE id = 7", [blob(&first)])
            .unwrap();
    }
    let q = vector(70_002);
    c.execute("UPDATE OR IGNORE h SET v = ?1 WHERE id = 7", [blob(&q)])
        .unwrap();
    // the plan read the first version of the mark; the update moved it, so the segment does not absorb the row
    assert!(ix.publish(&c, &plan).unwrap());
    assert_eq!(ix.tail_rows(&c).unwrap(), 1);
    assert_eq!(search(&ix, &c, &q, 1, 200)[0].score, 0.0);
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
    let dir = std::env::temp_dir().join(format!("tiervec-577-lock-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&dir);
    let open = || {
        let c = Connection::open(&dir).unwrap();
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
    for i in 0..4000 {
        put(&c, i, &vector(i as u64));
    }
    c.execute_batch("COMMIT").unwrap();
    let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    let done = std::sync::atomic::AtomicBool::new(false);
    let (busy, tries) = std::thread::scope(|s| {
        let writer = s.spawn(|| {
            let w = open();
            let (mut busy, mut tries) = (0, 0);
            while !done.load(std::sync::atomic::Ordering::Acquire) {
                tries += 1;
                if w.execute("INSERT INTO side VALUES (1)", []).is_err() {
                    busy += 1;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            (busy, tries)
        });
        let plan = ix.prepare_seal(&c).unwrap().unwrap();
        done.store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(plan.rows(), 4000);
        writer.join().unwrap()
    });
    let _ = std::fs::remove_file(&dir);
    assert!(tries > 5, "the writer ran {tries} times");
    // a write may meet the short read of the tail; with the lock held through the build almost all of them would
    assert!(
        busy * 2 < tries,
        "{busy} of {tries} writes found the database locked during the build"
    );
}
