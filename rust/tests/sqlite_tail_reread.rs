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
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = !own;
    cfg.graph.m = 8;
    cfg.graph.ef_construction = 40;
    cfg.build_threads = 1;
    cfg.tail_limit = 4000;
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

/// the triggers as an index made before the tokens has them, and no token row
fn without_tokens(c: &Connection) {
    for name in ["ix_tv_nul", "ix_tv_upd", "ix_tv_del"] {
        let mut sql: String = c
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?1",
                [name],
                |r| r.get(0),
            )
            .unwrap();
        for start in [
            " INSERT INTO \"ix_tv_del\" (seg, id, ver) VALUES (-4,",
            " DELETE FROM \"ix_tv_del\" WHERE seg = -4",
        ] {
            while let Some(at) = sql.find(start) {
                let end = at + sql[at..].find(';').unwrap() + 1;
                sql.replace_range(at..end, "");
            }
        }
        c.execute_batch(&format!("DROP TRIGGER {name}; {sql};"))
            .unwrap();
    }
    c.execute("DELETE FROM ix_tv_del WHERE seg = -4", [])
        .unwrap();
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn an_index_made_before_the_tokens_reads_as_before_and_can_be_dropped() {
    let c = Connection::open_in_memory().unwrap();
    drop(loaded(&c, false, 50));
    without_tokens(&c);
    let ix = Ix::open(&c, false);
    assert_eq!(ix.reads(&c), 50);
    ix.put(&c, 1000, 100_001);
    assert_eq!(ix.reads(&c), 51, "every tail vector, as before");
    // a row above the watermark that is replaced: nothing but the read of its vector tells
    c.execute(
        "INSERT OR REPLACE INTO h (id, v) VALUES (210, ?1)",
        [blob(&vector(100_002))],
    )
    .unwrap();
    assert!(ix.finds(&c, 210, 100_002));
    ix.agree(&c, "without tokens");
    assert!(ix.ix.seal(&c).unwrap());
    ix.put(&c, 1001, 100_003);
    ix.agree(&c, "sealed without tokens");
    SqliteIndex::drop_index(&c, "ix").unwrap();
    let triggers: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'trigger'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(triggers, 0);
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
