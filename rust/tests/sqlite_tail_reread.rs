//! A search after a write must read the vectors of the tail rows that changed, not the whole tail (issue #825). Run with
//! `--features sqlite-bundled`.
//!
//! The cost is counted, not timed: `SqliteIndex::tail_vectors_read` is the number of vectors of tail rows that the searches of a handle
//! have read from the database. Every answer of the handle that keeps its tail is compared with that of a handle that has read nothing.
#![cfg(feature = "sqlite")]

use std::path::PathBuf;

use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::{Connection, params};
use tiervec::{Config, Hit, Metric, Scratch, SearchParams, SqliteIndex};

const DIM: usize = 8;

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

fn config(own: bool) -> Config {
    config_with(own, 4000)
}

fn config_with(own: bool, tail_limit: u32) -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = !own;
    cfg.graph.m = 8;
    cfg.graph.ef_construction = 40;
    cfg.build_threads = 1;
    cfg.tail_limit = tail_limit;
    cfg.merge_trigger_ratio = 0.0;
    cfg
}

struct Db(PathBuf);

impl Db {
    fn new(name: &str) -> Db {
        let db =
            Db(std::env::temp_dir().join(format!("tiervec-825-{}-{name}.db", std::process::id())));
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
        c.busy_timeout(std::time::Duration::from_secs(30)).unwrap();
        c
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        self.remove_files();
    }
}

/// an index over a host column, or over its own vectors, and the writes of its rows
struct Ix {
    ix: SqliteIndex,
    own: bool,
}

impl Ix {
    fn new(c: &Connection, own: bool) -> Ix {
        let cfg = config(own);
        let ix = if own {
            SqliteIndex::create(c, "ix", DIM, Metric::Cosine, cfg).unwrap()
        } else {
            c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
                .unwrap();
            SqliteIndex::create_over(c, "ix", "h", "v", DIM, Metric::Cosine, cfg).unwrap()
        };
        Ix { ix, own }
    }

    fn open(c: &Connection, own: bool) -> Ix {
        let ix = SqliteIndex::open(c, "ix", config(own)).unwrap();
        Ix { ix, own }
    }

    fn put(&self, c: &Connection, id: i64, seed: u64) {
        if self.own {
            self.ix.add(c, id, &vector(seed)).unwrap();
        } else {
            c.execute(
                "INSERT INTO h (id, v) VALUES (?1, ?2) ON CONFLICT (id) DO UPDATE SET v = excluded.v",
                params![id, blob(&vector(seed))],
            )
            .unwrap();
        }
    }

    fn delete(&self, c: &Connection, id: i64) {
        if self.own {
            assert!(self.ix.delete(c, id).unwrap());
        } else {
            assert_eq!(c.execute("DELETE FROM h WHERE id = ?1", [id]).unwrap(), 1);
        }
    }

    fn fill(&self, c: &Connection, ids: std::ops::Range<i64>) {
        c.execute_batch("BEGIN").unwrap();
        for i in ids {
            self.put(c, i, i as u64);
        }
        c.execute_batch("COMMIT").unwrap();
    }

    fn search(&self, c: &Connection, seed: u64) -> Vec<(i64, u32)> {
        search(&self.ix, c, &vector(seed))
    }

    /// one search, and how many tail vectors it read
    fn reads(&self, c: &Connection) -> u64 {
        let before = self.ix.tail_vectors_read();
        self.search(c, 1);
        self.ix.tail_vectors_read() - before
    }

    /// the kept handle answers as a handle that has read nothing, at the same moment of the same connection
    fn agree(&self, c: &Connection, why: &str) {
        let cold = Ix::open(c, self.own);
        for seed in [7, 500, 100_001, 100_002, 100_003] {
            assert_eq!(
                self.search(c, seed),
                cold.search(c, seed),
                "{why}, own {}, query {seed}",
                self.own
            );
        }
    }

    /// `seed` is the vector of `id`, and a search for it must give `id` first
    fn finds(&self, c: &Connection, id: i64, seed: u64) -> bool {
        self.search(c, seed).first().is_some_and(|h| h.0 == id)
    }
}

fn search(ix: &SqliteIndex, c: &Connection, q: &[f32]) -> Vec<(i64, u32)> {
    ix.search(c, q, &SearchParams::new(10, 80), &mut Scratch::new())
        .unwrap()
        .iter()
        .map(|h: &Hit| (h.id, h.score.to_bits()))
        .collect()
}

/// 200 rows in a segment and `tail` rows after it
fn loaded(c: &Connection, own: bool, tail: i64) -> Ix {
    let ix = Ix::new(c, own);
    ix.fill(c, 0..200);
    assert!(ix.ix.seal(c).unwrap());
    ix.fill(c, 200..200 + tail);
    ix
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_search_after_one_write_reads_one_vector() {
    for own in [false, true] {
        let c = Connection::open_in_memory().unwrap();
        let ix = loaded(&c, own, 2000);
        assert_eq!(ix.reads(&c), 2000, "own {own}: the first search");
        assert_eq!(ix.reads(&c), 0, "own {own}: nothing changed");
        ix.put(&c, 5000, 100_001);
        assert_eq!(ix.reads(&c), 1, "own {own}: an insert");
        ix.put(&c, 300, 100_002);
        assert_eq!(ix.reads(&c), 1, "own {own}: an update of a tail row");
        ix.put(&c, 3, 100_003);
        assert_eq!(ix.reads(&c), 1, "own {own}: an update of a sealed row");
        ix.delete(&c, 301);
        assert_eq!(ix.reads(&c), 0, "own {own}: a delete");
        ix.delete(&c, 300);
        ix.put(&c, 300, 100_004);
        assert_eq!(ix.reads(&c), 1, "own {own}: a deleted id added again");
        assert!(ix.finds(&c, 5000, 100_001));
        assert!(ix.finds(&c, 3, 100_003));
        assert!(ix.finds(&c, 300, 100_004));
        assert!(!ix.finds(&c, 300, 100_002));
        ix.agree(&c, "after the writes");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_rollback_takes_back_what_a_search_kept() {
    for own in [false, true] {
        let c = Connection::open_in_memory().unwrap();
        let ix = loaded(&c, own, 50);
        ix.agree(&c, "loaded");
        c.execute_batch("BEGIN").unwrap();
        ix.put(&c, 1000, 100_001);
        ix.put(&c, 210, 100_002);
        ix.delete(&c, 211);
        assert!(ix.finds(&c, 1000, 100_001));
        c.execute_batch("ROLLBACK").unwrap();
        ix.agree(&c, "rolled back");
        // the same ids, other vectors: a token that counted would come back with these
        ix.put(&c, 1000, 100_003);
        ix.put(&c, 210, 100_004);
        assert!(ix.finds(&c, 1000, 100_003));
        assert!(ix.finds(&c, 210, 100_004));
        ix.agree(&c, "written after the rollback");

        c.execute_batch("BEGIN").unwrap();
        ix.put(&c, 220, 100_005);
        ix.agree(&c, "before the savepoint");
        c.execute_batch("SAVEPOINT s").unwrap();
        ix.put(&c, 220, 100_006);
        ix.put(&c, 1001, 100_007);
        ix.agree(&c, "inside the savepoint");
        c.execute_batch("ROLLBACK TO s").unwrap();
        ix.agree(&c, "rolled back to the savepoint");
        assert!(ix.finds(&c, 220, 100_005));
        ix.put(&c, 1001, 100_008);
        ix.agree(&c, "written after the savepoint");
        c.execute_batch("COMMIT").unwrap();
        ix.agree(&c, "committed");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_seal_and_a_merge_in_between_keep_the_answers() {
    for own in [false, true] {
        let c = Connection::open_in_memory().unwrap();
        let ix = loaded(&c, own, 100);
        ix.agree(&c, "loaded");
        ix.put(&c, 210, 100_001);
        assert!(ix.ix.seal(&c).unwrap());
        assert_eq!(ix.reads(&c), 0, "own {own}: an empty tail");
        ix.agree(&c, "sealed");
        ix.put(&c, 210, 100_002);
        ix.put(&c, 1000, 100_003);
        assert_eq!(ix.reads(&c), 2);
        ix.agree(&c, "written after the seal");
        // a plan, writes beside it, the publish
        let plan = ix.ix.prepare_seal(&c).unwrap().unwrap();
        ix.put(&c, 1001, 100_001);
        ix.put(&c, 1000, 100_004);
        ix.agree(&c, "planned");
        assert!(ix.ix.publish(&c, &plan).unwrap());
        // over a host column the publish marks row 1000, which changed after the plan, and a mark comes with a new token
        assert_eq!(ix.reads(&c), u64::from(!own), "own {own}");
        ix.agree(&c, "published");
        assert!(ix.finds(&c, 1001, 100_001));
        assert!(ix.finds(&c, 1000, 100_004));
        ix.put(&c, 1001, 100_005);
        assert_eq!(ix.reads(&c), 1);
        assert!(ix.ix.merge_now(&c).unwrap());
        assert_eq!(ix.reads(&c), 0, "own {own}: a merge changes no tail row");
        ix.agree(&c, "merged");
        assert!(ix.finds(&c, 1001, 100_005));
    }
}

/// A row that the plan read with an uncommitted change gets its mark back from the publish, and must be found in the tail again.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_plan_of_a_rolled_back_change_leaves_the_row_in_the_tail() {
    let c = Connection::open_in_memory().unwrap();
    let ix = loaded(&c, false, 20);
    c.execute_batch("BEGIN").unwrap();
    ix.put(&c, 5, 100_001);
    let plan = ix.ix.prepare_seal(&c).unwrap().unwrap();
    c.execute_batch("ROLLBACK").unwrap();
    ix.agree(&c, "rolled back");
    assert!(ix.ix.publish(&c, &plan).unwrap());
    assert!(ix.finds(&c, 5, 5));
    ix.agree(&c, "published");
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_null_vector_a_replace_and_a_moved_key_are_followed() {
    let c = Connection::open_in_memory().unwrap();
    let ix = loaded(&c, false, 50);
    ix.agree(&c, "loaded");
    c.execute("UPDATE h SET v = NULL WHERE id = 210", [])
        .unwrap();
    assert_eq!(ix.reads(&c), 0);
    ix.agree(&c, "NULL");
    c.execute("INSERT INTO h (id, v) VALUES (900, NULL)", [])
        .unwrap();
    ix.agree(&c, "inserted NULL");
    ix.put(&c, 210, 100_001);
    ix.put(&c, 900, 100_002);
    assert_eq!(ix.reads(&c), 2);
    ix.agree(&c, "vectors again");
    c.execute(
        "INSERT OR REPLACE INTO h (id, v) VALUES (220, ?1)",
        [blob(&vector(100_003))],
    )
    .unwrap();
    assert_eq!(ix.reads(&c), 1);
    assert!(ix.finds(&c, 220, 100_003));
    c.execute("UPDATE h SET id = 901 WHERE id = 220", [])
        .unwrap();
    assert_eq!(ix.reads(&c), 1);
    assert!(ix.finds(&c, 901, 100_003));
    ix.agree(&c, "moved");
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn two_connections_with_different_snapshots_share_a_handle() {
    for own in [false, true] {
        let db = Db::new(if own { "two-own" } else { "two-host" });
        let w = db.open();
        let ix = loaded(&w, own, 100);
        let old = db.open();
        old.execute_batch("BEGIN").unwrap();
        let before: Vec<_> = (0..5).map(|s| ix.search(&old, 100_000 + s)).collect();
        ix.put(&w, 210, 100_001);
        ix.put(&w, 1000, 100_002);
        ix.delete(&w, 211);
        for round in 0..3 {
            ix.agree(&w, "new snapshot");
            ix.agree(&old, "old snapshot");
            let again: Vec<_> = (0..5).map(|s| ix.search(&old, 100_000 + s)).collect();
            assert_eq!(before, again, "own {own}, round {round}");
            assert!(ix.finds(&w, 1000, 100_002));
        }
        // from one snapshot to the other: the three rows that differ, not the tail
        ix.reads(&old);
        assert_eq!(ix.reads(&w), 2, "own {own}");
        assert_eq!(ix.reads(&old), 2, "own {own}");
        old.execute_batch("COMMIT").unwrap();
    }
}

/// Retired slots of rows that change over and over are let go of, and the answers stay.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn many_updates_of_the_tail_stay_exact() {
    for own in [false, true] {
        let c = Connection::open_in_memory().unwrap();
        let ix = loaded(&c, own, 40);
        assert_eq!(ix.reads(&c), 40);
        for step in 0..600 {
            ix.put(&c, 200 + step % 40, 200_000 + step as u64);
            assert_eq!(ix.reads(&c), 1, "own {own}, step {step}");
            if step % 97 == 0 {
                ix.agree(&c, "updated");
            }
        }
        ix.agree(&c, "at the end");
    }
}

/// the database as one made before the change log: no log table, and triggers that write none
fn without_log(c: &Connection) {
    let triggers: Vec<(String, String)> = c
        .prepare("SELECT name, sql FROM sqlite_master WHERE type = 'trigger'")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for (name, mut sql) in triggers {
        for start in [" INSERT INTO \"ix_tv_log\"", " INSERT INTO ix_tv_log"] {
            while let Some(at) = sql.find(start) {
                let end = at + sql[at..].find(';').unwrap() + 1;
                sql.replace_range(at..end, "");
            }
        }
        assert!(!sql.contains("_tv_log"), "{sql}");
        c.execute_batch(&format!("DROP TRIGGER {name}; {sql};"))
            .unwrap();
    }
    c.execute_batch("DROP TABLE ix_tv_log").unwrap();
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_database_made_before_the_change_log_is_refused_and_can_be_dropped() {
    for own in [false, true] {
        let c = Connection::open_in_memory().unwrap();
        drop(loaded(&c, own, 50));
        without_log(&c);
        let e = SqliteIndex::open(&c, "ix", config(own))
            .err()
            .expect("refused")
            .to_string();
        assert!(e.contains("without the change log `ix_tv_log`"), "{e}");
        // the triggers of that layout are not the ones of this build: over a host column they are dropped by hand first
        if !own {
            assert!(e.contains("drop its triggers"), "{e}");
            let refused = SqliteIndex::drop_index(&c, "ix").expect_err("refused");
            assert!(refused.to_string().contains("by hand"), "{refused}");
            for t in ["ins", "upd", "del", "nul"] {
                c.execute_batch(&format!("DROP TRIGGER ix_tv_{t}")).unwrap();
            }
        }
        SqliteIndex::drop_index(&c, "ix").unwrap();
        let left: i64 = c
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'trigger' OR name LIKE 'ix%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0, "own {own}");
    }
}

/// Rows that the table had before the index was made are tail rows with a token too.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn the_rows_of_an_existing_table_have_tokens() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    for i in 0..30 {
        c.execute(
            "INSERT INTO h (id, v) VALUES (?1, ?2)",
            params![i, blob(&vector(i as u64))],
        )
        .unwrap();
    }
    let ix = Ix {
        ix: SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, config(false))
            .unwrap(),
        own: false,
    };
    assert_eq!(ix.reads(&c), 30);
    ix.put(&c, 3, 100_001);
    assert_eq!(ix.reads(&c), 1);
    assert!(ix.finds(&c, 3, 100_001));
    assert!(ix.finds(&c, 29, 29));
    ix.agree(&c, "existing rows");
}

/// `create_over` under an authorizer that makes the vector column read as NULL still gives every row a token, so no row is lost once a
/// search patches the kept list.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn rows_that_were_masked_at_the_creation_stay_in_the_answers() {
    let mut c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    for i in 0..30 {
        c.execute(
            "INSERT INTO h (id, v) VALUES (?1, ?2)",
            params![i, blob(&vector(i as u64))],
        )
        .unwrap();
    }
    c.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
        AuthAction::Read {
            table_name: "h",
            column_name: "v",
        } => Authorization::Ignore,
        _ => Authorization::Allow,
    }))
    .unwrap();
    let made = SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, config(false));
    c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    let ix = Ix {
        ix: made.unwrap(),
        own: false,
    };
    ix.agree(&c, "made");
    ix.delete(&c, 4);
    for id in (0..30).filter(|&id| id != 4) {
        assert!(ix.finds(&c, id, id as u64), "row {id}");
    }
    ix.agree(&c, "one row deleted");
}

/// A vector that was written past the triggers after the plan read it: the publish finds the other bytes, and the next search reads them.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_publish_that_finds_other_bytes_makes_the_search_read_them() {
    let c = Connection::open_in_memory().unwrap();
    let ix = loaded(&c, false, 50);
    ix.agree(&c, "loaded");
    let plan = ix.ix.prepare_seal(&c).unwrap().unwrap();
    // the triggers do not run, as with `sqlite3_blob_write`
    c.set_db_config(
        rusqlite::config::DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER,
        false,
    )
    .unwrap();
    ix.put(&c, 210, 100_001);
    c.set_db_config(
        rusqlite::config::DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER,
        true,
    )
    .unwrap();
    assert!(ix.ix.publish(&c, &plan).unwrap());
    assert!(ix.finds(&c, 210, 100_001));
    ix.agree(&c, "published");
}

/// A tail is above `tail_limit` while its seal builds: the handle keeps it up to twice that, and no further.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_tail_above_its_limit_is_still_kept() {
    for own in [false, true] {
        let c = Connection::open_in_memory().unwrap();
        // the limit of these tests is 4000 rows
        let ix = loaded(&c, own, 6000);
        ix.search(&c, 1);
        ix.put(&c, 9000, 100_001);
        assert_eq!(ix.reads(&c), 1, "own {own}: above the limit");
        ix.agree(&c, "above the limit");
        ix.fill(&c, 6200..8300);
        ix.search(&c, 1);
        ix.put(&c, 9001, 100_002);
        assert!(ix.reads(&c) > 8000, "own {own}: above twice the limit");
        ix.agree(&c, "above twice the limit");
    }
}

/// The marks that a search applied leave its bits again when a rollback takes them back.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_rolled_back_mark_leaves_the_hidden_rows() {
    let c = Connection::open_in_memory().unwrap();
    let ix = loaded(&c, false, 50);
    ix.delete(&c, 7);
    assert!(!ix.finds(&c, 7, 7));
    c.execute_batch("BEGIN").unwrap();
    ix.delete(&c, 8);
    ix.delete(&c, 3);
    assert!(!ix.finds(&c, 8, 8));
    c.execute_batch("ROLLBACK").unwrap();
    assert!(ix.finds(&c, 8, 8));
    assert!(ix.finds(&c, 3, 3));
    ix.agree(&c, "rolled back");
    // another mark in the place of the ones that went
    ix.delete(&c, 150);
    assert!(!ix.finds(&c, 150, 150));
    assert!(ix.finds(&c, 8, 8));
    ix.agree(&c, "marked after the rollback");
}

/// Updated, inserted, and deleted rows in the order that the listing of the tail merges them: ids below and above the watermark.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn mixed_writes_around_the_watermark_stay_exact() {
    let c = Connection::open_in_memory().unwrap();
    let ix = loaded(&c, false, 100);
    ix.search(&c, 1);
    for i in 0..60u64 {
        let seed = 200_000 + i;
        match i % 4 {
            0 => ix.put(&c, 1000 + i as i64, seed),
            1 => ix.put(&c, (i * 7 % 200) as i64, seed),
            2 => ix.put(&c, 200 + (i * 3 % 100) as i64, seed),
            _ => {
                let id = (i * 7 % 200) as i64 - 14;
                c.execute("DELETE FROM h WHERE id = ?1", [id]).unwrap();
            }
        }
        ix.agree(&c, "mixed writes");
    }
}

/// Rows without a vector do not count towards the limit of what a handle keeps.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn many_rows_without_a_vector_do_not_stop_the_tail_from_being_kept() {
    let c = Connection::open_in_memory().unwrap();
    let ix = loaded(&c, false, 50);
    c.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1000 UNION ALL SELECT i + 1 FROM n WHERE i < 5999)
         INSERT INTO h (id, v) SELECT i, NULL FROM n",
    )
    .unwrap();
    ix.search(&c, 1);
    ix.put(&c, 1000, 100_001);
    assert_eq!(ix.reads(&c), 1);
    assert!(ix.finds(&c, 1000, 100_001));
    ix.agree(&c, "NULL rows");
}

/// A row that was inserted while the triggers were gone (a table that was rebuilt, say) has no token, and must not leave the answers.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_row_written_while_the_triggers_were_gone_stays_in_the_answers() {
    let c = Connection::open_in_memory().unwrap();
    let ix = loaded(&c, false, 50);
    ix.agree(&c, "loaded");
    let triggers: Vec<(String, String)> = c
        .prepare("SELECT name, sql FROM sqlite_master WHERE type = 'trigger'")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for (name, _) in &triggers {
        c.execute_batch(&format!("DROP TRIGGER \"{name}\""))
            .unwrap();
    }
    ix.put(&c, 500, 100_001);
    for (_, sql) in &triggers {
        c.execute_batch(sql).unwrap();
    }
    for id in 1000..1003 {
        ix.put(&c, id, id as u64);
        assert!(ix.finds(&c, 500, 100_001), "after row {id}");
        ix.agree(&c, "a row without a token");
    }
}

fn count(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// A rollback gives a `seq` of the log out again, to another row: the token tells the two entries apart.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_seq_that_is_given_out_again_is_not_taken_for_the_old_entry() {
    for own in [false, true] {
        let c = Connection::open_in_memory().unwrap();
        let ix = loaded(&c, own, 50);
        let last = "SELECT max(seq) FROM ix_tv_log";
        for savepoint in [false, true] {
            ix.search(&c, 1);
            c.execute_batch(if savepoint {
                "BEGIN; SAVEPOINT s"
            } else {
                "BEGIN"
            })
            .unwrap();
            ix.put(&c, 1000, 100_001);
            let taken = count(&c, last);
            assert!(ix.finds(&c, 1000, 100_001));
            c.execute_batch(if savepoint {
                "ROLLBACK TO s"
            } else {
                "ROLLBACK; BEGIN"
            })
            .unwrap();
            ix.put(&c, 1001, 100_002);
            assert_eq!(count(&c, last), taken, "the seq is reused");
            assert!(ix.finds(&c, 1001, 100_002));
            assert!(!ix.finds(&c, 1000, 100_001));
            ix.agree(&c, "the same seq, another row");
            c.execute_batch("ROLLBACK").unwrap();
            ix.agree(&c, "rolled back");
        }
    }
}

/// A reader holds its snapshot while the writer seals, writes and merges: each sees its own state through the one handle.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_reader_keeps_its_tail_across_a_seal_and_a_merge() {
    for own in [false, true] {
        let db = Db::new(if own { "seal-own" } else { "seal-host" });
        let w = db.open();
        let ix = loaded(&w, own, 100);
        let old = db.open();
        old.execute_batch("BEGIN").unwrap();
        let before: Vec<_> = (0..5).map(|s| ix.search(&old, 100_000 + s)).collect();
        let same = |why: &str| {
            let again: Vec<_> = (0..5).map(|s| ix.search(&old, 100_000 + s)).collect();
            assert_eq!(before, again, "own {own}: {why}");
        };
        // written twice between two searches, a delete, and a sealed row that changes
        ix.put(&w, 1000, 100_001);
        ix.put(&w, 1000, 100_002);
        ix.delete(&w, 210);
        ix.put(&w, 3, 100_003);
        ix.agree(&w, "written");
        same("written");
        assert!(ix.ix.seal(&w).unwrap());
        same("sealed");
        ix.agree(&w, "sealed");
        ix.put(&w, 1001, 100_004);
        ix.delete(&w, 1000);
        assert!(ix.ix.merge_now(&w).unwrap());
        same("merged");
        ix.agree(&w, "merged");
        assert!(ix.finds(&w, 1001, 100_004) && ix.finds(&w, 3, 100_003));
        assert!(!ix.finds(&w, 1000, 100_002));
        old.execute_batch("COMMIT").unwrap();
        ix.agree(&old, "the reader moves on");
    }
}

/// Changes of the same few rows fill no tail, so no seal comes: `maintain` keeps the log short, and a reader still reads one vector a
/// change.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn updates_of_the_same_rows_leave_a_short_log() {
    for own in [false, true] {
        let db = Db::new(if own { "log-own" } else { "log-host" });
        let w = db.open();
        let cfg = config_with(own, 100);
        let ix = Ix::new(&w, own);
        let ix = Ix {
            ix: {
                drop(ix);
                SqliteIndex::open(&w, "ix", cfg.clone()).unwrap()
            },
            own,
        };
        ix.fill(&w, 0..50);
        assert!(ix.ix.seal(&w).unwrap());
        ix.fill(&w, 50..80);
        let old = db.open();
        old.execute_batch("BEGIN").unwrap();
        let before = ix.search(&old, 100_000);
        ix.search(&w, 1);
        let log = "SELECT count(*) FROM ix_tv_log";
        let (mut settled, mut longest) = (0, 0);
        for step in 0..1000 {
            // two tail rows in turn, and a sealed one
            let id = [60, 61, 3][step % 3];
            ix.put(&w, id, 200_000 + step as u64);
            let read = ix.reads(&w);
            assert!(read <= 1, "own {own}, step {step}: {read} vectors");
            if step % 50 == 49 {
                longest = longest.max(count(&w, log));
                settled += ix.ix.maintain(&w).unwrap().settled;
                ix.agree(&w, "maintained");
                assert_eq!(ix.search(&old, 100_000), before, "own {own}, step {step}");
                // the kept list comes back from the old snapshot: the rows that differ, not one
                ix.search(&w, 1);
            }
        }
        assert!(settled > 0, "own {own}");
        // twice the limit, and what comes between two calls
        assert!(longest <= 250, "own {own}: {longest} entries");
        assert!(!ix.ix.settle_due(&w).unwrap());
        old.execute_batch("COMMIT").unwrap();
        ix.agree(&old, "the reader moves on");
    }
}

/// On codes only nothing but the marks hides the old copy of a sealed row that changed or went: a connection that gets NULL for every
/// column of the log must not take the log for an empty one.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_masked_log_does_not_bring_back_changed_rows_on_codes_only() {
    for answer in [Authorization::Deny, Authorization::Ignore] {
        let db = Db::new("auth-codes");
        let w = db.open();
        let mut cfg = config(false);
        cfg.graph.sq8_only = true;
        w.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
            .unwrap();
        let ix = Ix {
            ix: SqliteIndex::create_over(&w, "ix", "h", "v", DIM, Metric::Cosine, cfg).unwrap(),
            own: false,
        };
        ix.fill(&w, 0..200);
        assert!(ix.ix.seal(&w).unwrap());
        ix.delete(&w, 3);
        ix.put(&w, 4, 100_001);
        let mut blind = db.open();
        blind
            .authorizer(Some(move |ctx: AuthContext<'_>| match ctx.action {
                AuthAction::Read {
                    table_name: "ix_tv_log",
                    ..
                } => answer,
                _ => Authorization::Allow,
            }))
            .unwrap();
        for seed in [3, 4] {
            let hits = ix.search(&blind, seed);
            assert_ne!(hits[0].0, seed as i64, "the old copy of {seed}");
            assert_eq!(hits, ix.search(&w, seed));
        }
        assert!(ix.finds(&blind, 4, 100_001));
    }
}

/// A settle or a seal on a connection that gets NULL for a column that says which entries of the log are needed is refused, and the log
/// stays as it is: the other connections go by it.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_connection_with_a_masked_column_does_not_cut_the_log() {
    for own in [false, true] {
        let rows = if own { "ix_tv_vec" } else { "ix_tv_del" };
        for (table, column) in [
            ("ix_tv_log", "seq"),
            ("ix_tv_log", "id"),
            (rows, "seg"),
            (rows, "id"),
        ] {
            let db = Db::new(&format!("auth-cut-{own}-{table}-{column}"));
            let w = db.open();
            let ix = loaded(&w, own, 20);
            ix.put(&w, 5, 100_001);
            ix.delete(&w, 6);
            let entries = "SELECT count(*) FROM ix_tv_log";
            let before = count(&w, entries);
            let mut masked = db.open();
            masked
                .authorizer(Some(move |ctx: AuthContext<'_>| match ctx.action {
                    AuthAction::Read {
                        table_name,
                        column_name,
                    } if table_name == table && column_name == column => Authorization::Ignore,
                    _ => Authorization::Allow,
                }))
                .unwrap();
            assert!(ix.ix.settle(&masked).is_err(), "settle, {table}.{column}");
            let _ = ix.ix.seal(&masked);
            assert_eq!(count(&w, entries), before, "{table}.{column}");
            assert!(ix.finds(&w, 5, 100_001));
            ix.agree(&w, "after a refused settle");
        }
    }
}

/// A connection that may not read the log reads the whole tail at every change, and answers the same.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_connection_that_may_not_read_the_log_reads_the_whole_tail() {
    for (own, answer) in [
        (false, Authorization::Deny),
        (false, Authorization::Ignore),
        (true, Authorization::Deny),
        (true, Authorization::Ignore),
    ] {
        let db = Db::new(if own { "auth-own" } else { "auth-host" });
        let w = db.open();
        let ix = loaded(&w, own, 50);
        let mut blind = db.open();
        blind
            .authorizer(Some(move |ctx: AuthContext<'_>| match ctx.action {
                AuthAction::Read {
                    table_name: "ix_tv_log",
                    ..
                } => answer,
                _ => Authorization::Allow,
            }))
            .unwrap();
        for step in 0..3 {
            ix.put(&w, 1000 + step, 100_001 + step as u64);
            ix.delete(&w, 3 + step);
            assert!(ix.finds(&blind, 1000 + step, 100_001 + step as u64));
            assert_eq!(ix.search(&blind, 7), ix.search(&w, 7), "own {own}");
            ix.agree(&w, "beside a blind reader");
        }
    }
}

/// Random writes, rollbacks, savepoints, seals, merges, and settles, with a second connection that holds old snapshots: the answers are
/// those of an exact search over a model of the rows, and those of a handle that has read nothing.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn random_changes_answer_as_an_exact_search() {
    use std::collections::BTreeMap;
    type Model = BTreeMap<i64, u64>;
    fn exact(model: &Model, seed: u64) -> Vec<i64> {
        let unit = |v: Vec<f32>| {
            let n = v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
            v.into_iter()
                .map(|x| f64::from(x) / n)
                .collect::<Vec<f64>>()
        };
        let q = unit(vector(seed));
        let mut all: Vec<(f64, i64)> = model
            .iter()
            .map(|(&id, &s)| {
                let v = unit(vector(s));
                (q.iter().zip(&v).map(|(a, b)| a * b).sum::<f64>(), id)
            })
            .collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        all.iter().take(10).map(|a| a.1).collect()
    }
    fn check(ix: &Ix, c: &Connection, model: &Model, seed: u64, why: &str) {
        let q = vector(seed);
        let hits: Vec<i64> = ix
            .ix
            .search(c, &q, &SearchParams::new(10, 400), &mut Scratch::new())
            .unwrap()
            .iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(hits, exact(model, seed), "{why}");
    }
    for (own, start) in [(false, 1u64), (false, 2), (true, 3), (true, 4)] {
        let db = Db::new(&format!("random-{own}-{start}"));
        let w = db.open();
        drop(Ix::new(&w, own));
        let open = |c: &Connection| Ix {
            ix: SqliteIndex::open(c, "ix", config_with(own, 32)).unwrap(),
            own,
        };
        // the handle that searches, and a second one that writes as another host would
        let (ix, other) = (open(&w), open(&w));
        let r = db.open();
        let mut x = start.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut rnd = move |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        let mut model = Model::new();
        // the model as of the last commit, the one of an open transaction's savepoint, and the one that `r` holds
        let (mut committed, mut saved, mut held) = (None::<Model>, None::<Model>, None::<Model>);
        for step in 0..1500u64 {
            let why = format!("own {own}, start {start}, step {step}");
            let span = if rnd(2) == 0 { 8 } else { 150 };
            let id = rnd(span) as i64;
            let writer = if rnd(4) == 0 { &other } else { &ix };
            match rnd(20) {
                0..=7 => {
                    writer.put(&w, id, step + 1000);
                    model.insert(id, step + 1000);
                }
                8 if !own => {
                    w.execute(
                        "INSERT OR REPLACE INTO h (id, v) VALUES (?1, ?2)",
                        params![id, blob(&vector(step + 1000))],
                    )
                    .unwrap();
                    model.insert(id, step + 1000);
                }
                8..=10 => {
                    if model.remove(&id).is_some() {
                        writer.delete(&w, id);
                    }
                }
                11 => match committed.take() {
                    None => {
                        w.execute_batch("BEGIN IMMEDIATE").unwrap();
                        committed = Some(model.clone());
                    }
                    Some(before) => {
                        if rnd(2) == 0 {
                            w.execute_batch("ROLLBACK").unwrap();
                            model = before;
                        } else {
                            w.execute_batch("COMMIT").unwrap();
                        }
                        saved = None;
                    }
                },
                12 if committed.is_some() => match saved.take() {
                    None => {
                        w.execute_batch("SAVEPOINT s").unwrap();
                        saved = Some(model.clone());
                    }
                    Some(before) => {
                        w.execute_batch("ROLLBACK TO s; RELEASE s").unwrap();
                        model = before;
                    }
                },
                13 => {
                    ix.ix.seal(&w).unwrap();
                }
                14 if committed.is_none() => {
                    ix.ix.merge_now(&w).unwrap();
                }
                15 if committed.is_none() => {
                    ix.ix.maintain(&w).unwrap();
                }
                16 => {
                    ix.ix.settle(&w).unwrap();
                }
                17 => match held.take() {
                    None => {
                        r.execute_batch("BEGIN").unwrap();
                        // the read pins the snapshot
                        count(&r, "SELECT count(*) FROM ix_tv_log");
                        held = Some(committed.clone().unwrap_or_else(|| model.clone()));
                    }
                    Some(_) => r.execute_batch("COMMIT").unwrap(),
                },
                _ => {}
            }
            if rnd(3) == 0 {
                check(&ix, &w, &model, rnd(50), &why);
            }
            if let Some(held) = &held
                && rnd(6) == 0
            {
                check(&ix, &r, held, rnd(50), &format!("{why}, old snapshot"));
            }
            if step % 101 == 0 {
                ix.agree(&w, &why);
            }
        }
    }
}

/// The calls that a host runs when `settle_due` says so, which must come to an end.
fn settle_while_due(ix: &Ix, c: &Connection, why: &str) {
    for _ in 0..3 {
        if !ix.ix.settle_due(c).unwrap() {
            return;
        }
        ix.ix.settle(c).unwrap();
    }
    panic!("{why}: still due after three settles");
}

/// an index whose log is long at more than 100 entries
fn short(c: &Connection, own: bool) -> Ix {
    drop(Ix::new(c, own));
    Ix {
        ix: SqliteIndex::open(c, "ix", config_with(own, 50)).unwrap(),
        own,
    }
}

const LOG: &str = "SELECT count(*) FROM ix_tv_log";

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn deletes_only_leave_a_short_log() {
    for own in [false, true] {
        let c = Connection::open_in_memory().unwrap();
        let ix = short(&c, own);
        ix.fill(&c, 0..400);
        assert!(ix.ix.seal(&c).unwrap());
        for id in 0..300 {
            ix.delete(&c, id);
        }
        settle_while_due(&ix, &c, &format!("own {own}"));
        assert!(count(&c, LOG) <= 100, "own {own}: {}", count(&c, LOG));
        ix.agree(&c, "deleted");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn rows_added_and_soon_deleted_leave_a_short_log() {
    for own in [false, true] {
        let c = Connection::open_in_memory().unwrap();
        let ix = short(&c, own);
        ix.fill(&c, 0..20);
        for step in 0..600 {
            ix.put(&c, 1000 + step, step as u64);
            ix.delete(&c, 1000 + step);
            if step % 20 == 19 {
                ix.ix.maintain(&c).unwrap();
                let n = count(&c, LOG);
                assert!(n <= 160, "own {own}, step {step}: {n} entries");
                ix.agree(&c, "added and deleted");
            }
        }
        settle_while_due(&ix, &c, &format!("own {own}"));
    }
}

/// Rows without a vector are no tail rows, and their entries do not keep `settle_due` true.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn rows_without_a_vector_do_not_keep_a_settle_due() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch(
        "CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB);
         WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 499)
         INSERT INTO h (id, v) SELECT i, NULL FROM n",
    )
    .unwrap();
    SqliteIndex::create_over(
        &c,
        "ix",
        "h",
        "v",
        DIM,
        Metric::Cosine,
        config_with(false, 50),
    )
    .unwrap();
    let ix = Ix::open(&c, false);
    let ix = Ix {
        ix: SqliteIndex::open(&c, "ix", config_with(false, 50)).unwrap(),
        ..ix
    };
    settle_while_due(&ix, &c, "NULL rows");
    for round in 0..3 {
        assert_eq!(ix.ix.maintain(&c).unwrap().settled, 0, "round {round}");
    }
    ix.put(&c, 3, 100_001);
    assert!(ix.finds(&c, 3, 100_001));
    // a few of them are written over and over: the log stays short of what is there
    for step in 0..1200 {
        ix.put(&c, 3 + step % 3, step as u64);
        if step % 20 == 19 {
            ix.ix.maintain(&c).unwrap();
            let n = count(&c, LOG);
            // twice what a settle leaves (the 500 rows), and what comes between two calls
            assert!(n <= 1020, "step {step}: {n} entries");
        }
    }
    ix.agree(&c, "NULL rows");
}

/// A settle that takes entries out of the log must tell the readers: the entry that a reader stopped at can still be there. A seal that is
/// being built stays valid.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_settle_that_removes_a_row_is_seen_by_a_reader_and_keeps_a_plan_valid() {
    for own in [false, true] {
        let c = Connection::open_in_memory().unwrap();
        let ix = loaded(&c, own, 50);
        ix.put(&c, 1000, 100_001);
        assert!(ix.finds(&c, 1000, 100_001));
        let plan = ix.ix.prepare_seal(&c).unwrap().unwrap();
        // the delete and a later change: the settle removes the entry of the deleted row and keeps the one the reader has
        ix.delete(&c, 210);
        ix.put(&c, 1001, 100_002);
        ix.ix.settle(&c).unwrap();
        assert!(!ix.finds(&c, 210, 210), "own {own}: the deleted row");
        assert!(ix.finds(&c, 1001, 100_002));
        ix.agree(&c, "settled");
        assert!(ix.ix.publish(&c, &plan).unwrap(), "own {own}: the plan");
        assert!(!ix.finds(&c, 210, 210));
        ix.agree(&c, "published");
    }
}

/// `add` and `delete` leave the host's `last_insert_rowid` as a write of the row alone would.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn add_and_delete_keep_the_last_insert_rowid_of_the_host() {
    let c = Connection::open_in_memory().unwrap();
    let ix = loaded(&c, true, 10);
    c.execute_batch("CREATE TABLE docs (id INTEGER PRIMARY KEY)")
        .unwrap();
    c.execute("INSERT INTO docs VALUES (500)", []).unwrap();
    ix.put(&c, 3, 100_001);
    assert_eq!(c.last_insert_rowid(), 500, "an add of a sealed id");
    ix.put(&c, 205, 100_002);
    assert_eq!(c.last_insert_rowid(), 500, "an add of a tail id");
    ix.delete(&c, 4);
    assert_eq!(c.last_insert_rowid(), 500, "a delete");
    // a new row of the vector table is an insert of its id
    ix.put(&c, 4, 100_003);
    assert_eq!(c.last_insert_rowid(), 4);
}

/// `tail_reaches` answers as `tail_rows >= limit`, at every stage of an index, also on a connection that may not read the log.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn tail_reaches_answers_as_the_count_of_the_tail() {
    let check = |ix: &Ix, c: &Connection, why: &str| {
        let n = ix.ix.tail_rows(c).unwrap();
        for limit in [0, 1, n.saturating_sub(1), n, n + 1, n + 50, usize::MAX] {
            assert_eq!(
                ix.ix.tail_reaches(c, limit).unwrap(),
                n >= limit,
                "{why}, own {}, {n} rows, limit {limit}",
                ix.own
            );
        }
    };
    for own in [false, true] {
        let db = Db::new(&format!("reaches-{own}"));
        let c = db.open();
        let ix = Ix::new(&c, own);
        check(&ix, &c, "empty");
        ix.fill(&c, 0..120);
        check(&ix, &c, "before the first seal");
        assert!(ix.ix.seal(&c).unwrap());
        check(&ix, &c, "after a seal");
        for i in 0..30 {
            ix.put(&c, i, 100_000 + i as u64);
            ix.put(&c, i, 200_000 + i as u64); // a row that is written twice counts once
            ix.put(&c, 500 + i, 500 + i as u64);
        }
        for i in 25..40 {
            ix.delete(&c, i);
        }
        check(&ix, &c, "after writes");
        for answer in [Authorization::Deny, Authorization::Ignore] {
            let mut blind = db.open();
            blind
                .authorizer(Some(move |ctx: AuthContext<'_>| match ctx.action {
                    AuthAction::Read {
                        table_name: "ix_tv_log",
                        ..
                    } => answer,
                    _ => Authorization::Allow,
                }))
                .unwrap();
            check(&ix, &blind, "a log that cannot be read");
        }
        assert!(ix.ix.seal(&c).unwrap());
        check(&ix, &c, "after the second seal");
    }
    // rows that were there before the index are in the log too
    let db = Db::new("reaches-over");
    let c = db.open();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    for i in 0..60 {
        c.execute(
            "INSERT INTO h (id, v) VALUES (?1, ?2)",
            params![i, blob(&vector(i as u64))],
        )
        .unwrap();
    }
    let ix = SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, config(false));
    let ix = Ix {
        ix: ix.unwrap(),
        own: false,
    };
    check(&ix, &c, "over a filled table");
}

/// Below its limit `tail_reaches` reads no row of the host table: before the first seal that is the whole table.
#[test]
fn tail_reaches_reads_no_host_row_below_the_limit() {
    let db = Db::new("reaches-no-read");
    let mut c = db.open();
    let ix = Ix::new(&c, false);
    ix.fill(&c, 0..40);
    c.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
        AuthAction::Read {
            table_name: "h", ..
        } => Authorization::Deny,
        _ => Authorization::Allow,
    }))
    .unwrap();
    assert!(!ix.ix.tail_reaches(&c, 41).unwrap());
    assert!(ix.ix.tail_rows(&c).is_err());
    c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    assert!(ix.ix.tail_reaches(&c, 40).unwrap());
}

/// SQLite asks the authorizer when it compiles a statement: a search after a write compiles none that an earlier one has compiled.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_later_search_compiles_no_statement() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    for own in [false, true] {
        let db = Db::new(&format!("prepared-{own}"));
        let w = db.open();
        let ix = loaded(&w, own, 20);
        let mut r = db.open();
        let asked = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&asked);
        r.authorizer(Some(move |_: AuthContext<'_>| {
            seen.fetch_add(1, Ordering::Relaxed);
            Authorization::Allow
        }))
        .unwrap();
        for step in 0..6 {
            ix.put(&w, 2000 + step, 100_001 + step as u64);
            ix.put(&w, 5, 300_001 + step as u64);
            let before = asked.load(Ordering::Relaxed);
            assert!(ix.finds(&r, 2000 + step, 100_001 + step as u64));
            let now = asked.load(Ordering::Relaxed) - before;
            assert!(step < 3 || now == 0, "own {own}, search {step}: {now}");
        }
    }
}
