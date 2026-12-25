//! What a handle keeps between searches (issue #735): the tail as a flat index and the marks that hide rows of the segments, valid while
//! the tag of the snapshot (the manifest's `instance` and `stamp`) is the one they were read in. Run with `--features sqlite-bundled`.
//!
//! The rule that every test checks: a search with a handle that keeps its reads answers as a search with a handle that has read nothing
//! yet (a fresh `SqliteIndex::open` on the same connection at the same moment). The tests differ in how the state moves: the connection's
//! own commits, its open transaction, a rollback, a rollback to a savepoint, the commits of another connection and of another process, a
//! reader inside an older snapshot, a dropped and made again index, a reopen, an index of the layout before the stamp.
#![cfg(feature = "sqlite")]

use std::path::PathBuf;

use rusqlite::{Connection, params};
use tiervec::{Config, Hit, Metric, Scratch, SearchParams, SqliteIndex};

const DIM: usize = 12;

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

fn config(tail_limit: u32) -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.graph.m = 8;
    cfg.graph.ef_construction = 60;
    cfg.build_threads = 1;
    cfg.tail_limit = tail_limit;
    cfg
}

/// a database file that is removed when the test ends (in `TMPDIR`)
struct Db(PathBuf);

impl Db {
    fn new(name: &str) -> Db {
        let db =
            Db(std::env::temp_dir().join(format!("tiervec-735-{}-{name}.db", std::process::id())));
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
        c.busy_timeout(std::time::Duration::from_secs(20)).unwrap();
        c
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        self.remove_files();
    }
}

fn put(c: &Connection, id: i64, seed: u64) {
    c.execute(
        "INSERT OR REPLACE INTO h (id, v) VALUES (?1, ?2)",
        params![id, blob(&vector(seed))],
    )
    .unwrap();
}

fn host(c: &Connection) {
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
}

fn ids_scores(hits: &[Hit]) -> Vec<(i64, u32)> {
    hits.iter().map(|h| (h.id, h.score.to_bits())).collect()
}

fn search(ix: &SqliteIndex, c: &Connection, q: &[f32]) -> Vec<Hit> {
    ix.search(c, q, &SearchParams::new(10, 40), &mut Scratch::new())
        .unwrap()
}

/// the answer of a handle that has read nothing yet: the same connection, the same moment
fn cold(c: &Connection, name: &str, cfg: Config, q: &[f32]) -> Vec<(i64, u32)> {
    let ix = SqliteIndex::open(c, name, cfg).unwrap();
    ids_scores(&search(&ix, c, q))
}

/// the kept handle answers as a cold one, for a few queries
fn agree(ix: &SqliteIndex, c: &Connection, name: &str, cfg: &Config, why: &str) {
    for s in [1000u64, 1001, 1002] {
        let q = vector(s);
        assert_eq!(
            ids_scores(&search(ix, c, &q)),
            cold(c, name, cfg.clone(), &q),
            "{why}, query {s}"
        );
    }
}

fn has(hits: &[Hit], id: i64) -> bool {
    hits.iter().any(|h| h.id == id)
}

/// 60 rows in the host table, 40 of them sealed into a segment and 20 in the tail
fn loaded(c: &Connection, cfg: &Config) -> SqliteIndex {
    host(c);
    for i in 0..40 {
        put(c, i, i as u64);
    }
    let ix = SqliteIndex::create_over(c, "ix", "h", "v", DIM, Metric::Cosine, cfg.clone()).unwrap();
    assert!(ix.seal(c).unwrap());
    for i in 40..60 {
        put(c, i, i as u64);
    }
    ix
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_search_with_nothing_changed_reads_nothing_again() {
    let c = Connection::open_in_memory().unwrap();
    let cfg = config(100);
    let ix = loaded(&c, &cfg);
    let q = vector(5);
    let first = ids_scores(&search(&ix, &c, &q));
    assert_eq!(ix.snapshot_reads(), 1);
    for _ in 0..5 {
        assert_eq!(ids_scores(&search(&ix, &c, &q)), first);
    }
    assert_eq!(
        ix.snapshot_reads(),
        1,
        "five more searches took what the first kept"
    );
    put(&c, 500, 500);
    search(&ix, &c, &q);
    assert_eq!(ix.snapshot_reads(), 2, "a host insert is a change");
    c.execute("DELETE FROM h WHERE id = 3", []).unwrap();
    search(&ix, &c, &q);
    assert_eq!(ix.snapshot_reads(), 3, "a host delete is a change");
    c.execute("UPDATE h SET v = ?1 WHERE id = 4", [blob(&vector(77))])
        .unwrap();
    search(&ix, &c, &q);
    assert_eq!(ix.snapshot_reads(), 4, "a host update is a change");
    agree(&ix, &c, "ix", &cfg, "after the changes");
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn the_own_transaction_is_seen_and_a_rollback_takes_it_back() {
    let c = Connection::open_in_memory().unwrap();
    let cfg = config(100);
    let ix = loaded(&c, &cfg);
    let q = vector(900);
    assert!(!has(&search(&ix, &c, &q), 900));
    c.execute_batch("BEGIN").unwrap();
    put(&c, 900, 900);
    assert!(
        has(&search(&ix, &c, &q), 900),
        "an own uncommitted row is seen"
    );
    agree(&ix, &c, "ix", &cfg, "inside the transaction");
    c.execute_batch("ROLLBACK").unwrap();
    assert!(!has(&search(&ix, &c, &q), 900), "a rolled back row is gone");
    agree(&ix, &c, "ix", &cfg, "after the rollback");
    // a delete that is rolled back
    c.execute_batch("BEGIN").unwrap();
    c.execute("DELETE FROM h WHERE id = 5", []).unwrap();
    assert!(!has(&search(&ix, &c, &vector(5)), 5));
    c.execute_batch("ROLLBACK").unwrap();
    assert!(
        has(&search(&ix, &c, &vector(5)), 5),
        "a rolled back delete is gone"
    );
    // an update of a sealed row that is rolled back
    c.execute_batch("BEGIN").unwrap();
    c.execute("UPDATE h SET v = ?1 WHERE id = 6", [blob(&vector(901))])
        .unwrap();
    agree(&ix, &c, "ix", &cfg, "an update inside the transaction");
    c.execute_batch("ROLLBACK").unwrap();
    agree(&ix, &c, "ix", &cfg, "the update rolled back");
    assert!(has(&search(&ix, &c, &vector(6)), 6));
    c.execute_batch("BEGIN").unwrap();
    put(&c, 902, 902);
    c.execute_batch("COMMIT").unwrap();
    assert!(
        has(&search(&ix, &c, &vector(902)), 902),
        "a committed row is seen"
    );
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_rollback_to_a_savepoint_takes_back_what_a_search_saw() {
    let c = Connection::open_in_memory().unwrap();
    let cfg = config(100);
    let ix = loaded(&c, &cfg);
    c.execute_batch("BEGIN").unwrap();
    put(&c, 800, 800);
    assert!(has(&search(&ix, &c, &vector(800)), 800));
    c.execute_batch("SAVEPOINT a").unwrap();
    put(&c, 801, 801);
    c.execute("DELETE FROM h WHERE id = 7", []).unwrap();
    assert!(has(&search(&ix, &c, &vector(801)), 801));
    assert!(!has(&search(&ix, &c, &vector(7)), 7));
    c.execute_batch("ROLLBACK TO a").unwrap();
    assert!(
        !has(&search(&ix, &c, &vector(801)), 801),
        "a row of the rolled back savepoint is gone"
    );
    assert!(
        has(&search(&ix, &c, &vector(7)), 7),
        "a delete of the rolled back savepoint is gone"
    );
    assert!(
        has(&search(&ix, &c, &vector(800)), 800),
        "a row from before the savepoint stays"
    );
    agree(&ix, &c, "ix", &cfg, "after the rollback to the savepoint");
    // the same stamp cannot come back with other contents: write again after the rollback
    put(&c, 803, 803);
    assert!(has(&search(&ix, &c, &vector(803)), 803));
    c.execute_batch("RELEASE a; COMMIT").unwrap();
    agree(&ix, &c, "ix", &cfg, "after the commit");
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn the_commits_of_another_connection_are_seen() {
    let db = Db::new("other");
    let a = db.open();
    let cfg = config(100);
    let ix = loaded(&a, &cfg);
    let b = db.open();
    let q = vector(700);
    assert!(!has(&search(&ix, &a, &q), 700));
    put(&b, 700, 700);
    assert!(
        has(&search(&ix, &a, &q), 700),
        "a row that another connection committed"
    );
    b.execute("DELETE FROM h WHERE id = 8", []).unwrap();
    assert!(
        !has(&search(&ix, &a, &vector(8)), 8),
        "a delete that another connection committed"
    );
    // the other connection seals and merges: the segments and the marks move
    let other = SqliteIndex::open(&b, "ix", cfg.clone()).unwrap();
    assert!(other.seal(&b).unwrap());
    agree(&ix, &a, "ix", &cfg, "after another connection sealed");
    for i in 100..140 {
        put(&b, i, i as u64);
    }
    while other.seal(&b).unwrap() {}
    other.merge_now(&b).unwrap();
    agree(&ix, &a, "ix", &cfg, "after another connection merged");
    // an uncommitted change of the other connection is not seen
    b.execute_batch("BEGIN").unwrap();
    put(&b, 701, 701);
    assert!(
        !has(&search(&ix, &a, &vector(701)), 701),
        "an uncommitted row of another connection"
    );
    b.execute_batch("ROLLBACK").unwrap();
    assert!(!has(&search(&ix, &a, &vector(701)), 701));
}

/// the child of the test of another process: writes a row into the database that the parent names and ends
#[test]
fn child_writer() {
    let Ok(path) = std::env::var("TIERVEC_735_CHILD_DB") else {
        return;
    };
    let c = Connection::open(path).unwrap();
    c.busy_timeout(std::time::Duration::from_secs(20)).unwrap();
    put(&c, 600, 600);
    c.execute("DELETE FROM h WHERE id = 9", []).unwrap();
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs and starts a process")]
fn the_commits_of_another_process_are_seen() {
    let db = Db::new("process");
    let a = db.open();
    let cfg = config(100);
    let ix = loaded(&a, &cfg);
    assert!(!has(&search(&ix, &a, &vector(600)), 600));
    assert!(has(&search(&ix, &a, &vector(9)), 9));
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_writer", "--nocapture"])
        .env("TIERVEC_735_CHILD_DB", &db.0)
        .status()
        .unwrap();
    assert!(status.success());
    assert!(
        has(&search(&ix, &a, &vector(600)), 600),
        "a row that another process committed"
    );
    assert!(
        !has(&search(&ix, &a, &vector(9)), 9),
        "a delete that another process committed"
    );
    agree(&ix, &a, "ix", &cfg, "after the other process");
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_reader_inside_an_older_snapshot_keeps_seeing_its_snapshot() {
    let db = Db::new("snapshot");
    let a = db.open();
    let cfg = config(100);
    let ix = loaded(&a, &cfg);
    let b = db.open();
    let q = vector(650);
    // `a` pins its snapshot with a read
    a.execute_batch("BEGIN").unwrap();
    let _: i64 = a
        .query_row("SELECT count(*) FROM h", [], |r| r.get(0))
        .unwrap();
    assert!(!has(&search(&ix, &a, &q), 650));
    // `b` commits, and a search of `b` with the same handle keeps the new state
    put(&b, 650, 650);
    let at_b = SqliteIndex::open(&b, "ix", cfg.clone()).unwrap();
    assert!(has(&search(&at_b, &b, &q), 650));
    assert!(
        has(&search(&ix, &b, &q), 650),
        "the same handle on the newer snapshot"
    );
    // `a` still sees the old state, with the handle that has just kept the new one
    assert!(
        !has(&search(&ix, &a, &q), 650),
        "an older snapshot does not see the commit"
    );
    assert_eq!(
        ids_scores(&search(&ix, &a, &q)),
        cold(&a, "ix", cfg.clone(), &q)
    );
    a.execute_batch("COMMIT").unwrap();
    assert!(has(&search(&ix, &a, &q), 650), "the new snapshot sees it");
    assert_eq!(
        ids_scores(&search(&ix, &a, &q)),
        cold(&a, "ix", cfg.clone(), &q)
    );
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_dropped_and_made_again_index_is_not_answered_from_what_was_kept() {
    let c = Connection::open_in_memory().unwrap();
    let cfg = config(100);
    let old = loaded(&c, &cfg);
    let q = vector(3);
    assert!(has(&search(&old, &c, &q), 3));
    SqliteIndex::drop_index(&c, "ix").unwrap();
    // the new index holds other rows, and the same ids may be there with other vectors
    c.execute_batch("DELETE FROM h").unwrap();
    for i in 0..30 {
        put(&c, i, 5000 + i as u64);
    }
    let fresh =
        SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, cfg.clone()).unwrap();
    assert!(fresh.seal(&c).unwrap());
    let want = cold(&c, "ix", cfg.clone(), &q);
    assert_eq!(ids_scores(&search(&fresh, &c, &q)), want);
    // the handle of the dropped index is refused or answers from the new tables, never from what it kept
    if let Ok(hits) = old.search(&c, &q, &SearchParams::new(10, 40), &mut Scratch::new()) {
        assert_eq!(ids_scores(&hits), want);
    }
    // a host schema change leaves the answers alone, and is a reason to read again
    let reads = fresh.snapshot_reads();
    c.execute_batch("ALTER TABLE h ADD COLUMN note TEXT")
        .unwrap();
    assert_eq!(ids_scores(&search(&fresh, &c, &q)), want);
    assert_eq!(
        fresh.snapshot_reads(),
        reads + 1,
        "a schema change moves the tag"
    );
    let reads = fresh.snapshot_reads();
    c.execute_batch("DROP TABLE h").unwrap();
    assert!(
        fresh
            .search(&c, &q, &SearchParams::new(10, 40), &mut Scratch::new())
            .is_err(),
        "the first search after the drop fails"
    );
    assert_eq!(
        fresh.snapshot_reads(),
        reads + 1,
        "a dropped host table is not answered from what was kept"
    );
    assert!(
        fresh
            .search(&c, &q, &SearchParams::new(10, 40), &mut Scratch::new())
            .is_err(),
        "the host table is gone: an error, not the kept answer"
    );
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_reopened_database_answers_as_before() {
    let db = Db::new("reopen");
    let cfg = config(100);
    let q = vector(2);
    let (before, ids) = {
        let a = db.open();
        let ix = loaded(&a, &cfg);
        put(&a, 61, 61);
        let hits = search(&ix, &a, &q);
        (ids_scores(&hits), hits.len())
    };
    assert!(ids > 0);
    let a = db.open();
    let ix = SqliteIndex::open(&a, "ix", cfg.clone()).unwrap();
    assert_eq!(ids_scores(&search(&ix, &a, &q)), before);
    assert_eq!(ix.snapshot_reads(), 1);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_tail_over_twice_the_limit_is_not_kept() {
    let c = Connection::open_in_memory().unwrap();
    let cfg = config(9);
    let ix = loaded(&c, &cfg);
    let q = vector(5);
    for _ in 0..3 {
        search(&ix, &c, &q);
    }
    assert_eq!(
        ix.snapshot_reads(),
        3,
        "20 tail rows over twice a limit of 9: read at every search"
    );
    agree(&ix, &c, "ix", &cfg, "a large tail");
    while ix.seal(&c).unwrap() {}
    for _ in 0..3 {
        search(&ix, &c, &q);
    }
    // 3 reads before, 3 of `agree`, one now that the tail is empty and then two that take it
    assert_eq!(ix.snapshot_reads(), 7, "an empty tail is kept");
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn own_vector_mode_keeps_and_stays_exact() {
    let c = Connection::open_in_memory().unwrap();
    let cfg = config(100);
    let ix = SqliteIndex::create(&c, "ov", DIM, Metric::Cosine, cfg.clone()).unwrap();
    for i in 0..40 {
        ix.add(&c, i, &vector(i as u64)).unwrap();
    }
    assert!(ix.seal(&c).unwrap());
    for i in 40..50 {
        ix.add(&c, i, &vector(i as u64)).unwrap();
    }
    let q = vector(41);
    let a = ids_scores(&search(&ix, &c, &q));
    assert_eq!(ids_scores(&search(&ix, &c, &q)), a);
    assert_eq!(ix.snapshot_reads(), 1);
    ix.add(&c, 99, &vector(99)).unwrap();
    assert!(has(&search(&ix, &c, &vector(99)), 99));
    ix.delete(&c, 99).unwrap();
    assert!(!has(&search(&ix, &c, &vector(99)), 99));
    ix.delete(&c, 3).unwrap();
    assert!(!has(&search(&ix, &c, &vector(3)), 3));
    c.execute_batch("BEGIN").unwrap();
    ix.add(&c, 98, &vector(98)).unwrap();
    assert!(has(&search(&ix, &c, &vector(98)), 98));
    c.execute_batch("SAVEPOINT s").unwrap();
    ix.add(&c, 97, &vector(97)).unwrap();
    ix.delete(&c, 4).unwrap();
    agree(&ix, &c, "ov", &cfg, "inside");
    c.execute_batch("ROLLBACK TO s").unwrap();
    assert!(!has(&search(&ix, &c, &vector(97)), 97));
    assert!(has(&search(&ix, &c, &vector(4)), 4));
    c.execute_batch("ROLLBACK").unwrap();
    assert!(!has(&search(&ix, &c, &vector(98)), 98));
    agree(&ix, &c, "ov", &cfg, "after");
}

/// a small deterministic generator
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// a stream of host writes, transactions, savepoints, rollbacks and the maintenance of a second connection: after every step the kept
/// handle must answer as a cold one, on the writing connection and on the other one
/// Two connections with a handle each, as two processes have them: one writes and maintains, the other only searches. After a plain write
/// the reader reads the changed rows only (`changed_reads`), and after a publish all; both times it answers as a cold handle does.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn what_a_search_skips_is_right_when_another_connection_writes() {
    for grow in [false, true] {
        let mut cfg = config(24);
        cfg.graph.sq8_only = true;
        if grow {
            cfg.merge_mode = tiervec::MergeMode::Grow;
        }
        let db = Db::new(&format!("skips-{grow}"));
        let (w, r) = (db.open(), db.open());
        let mut writer = loaded(&w, &cfg);
        let reader = SqliteIndex::open(&r, "ix", cfg.clone()).unwrap();
        agree(&reader, &r, "ix", &cfg, "the start");
        // (what, whether the reader may read the changed rows only)
        let check = |what: &str, short: bool| {
            let before = (reader.snapshot_reads(), reader.changed_reads());
            agree(&reader, &r, "ix", &cfg, &format!("grow {grow}: {what}"));
            let after = (reader.snapshot_reads(), reader.changed_reads());
            assert_eq!(after.0 - before.0, 1, "grow {grow}: {what}: reads");
            assert_eq!(
                after.1 - before.1,
                u64::from(short),
                "grow {grow}: {what}: short reads"
            );
        };
        let run = |sql: &str| w.execute_batch(sql).unwrap();
        let found = |id: i64, seed: u64| has(&search(&reader, &r, &vector(seed)), id);
        put(&w, 100, 100);
        check("a new row", true);
        assert!(found(100, 100));
        put(&w, 5, 205);
        check("an update of a sealed row", true);
        assert!(found(5, 205));
        put(&w, 45, 245);
        check("an update of a tail row", true);
        run("DELETE FROM h WHERE id = 7");
        check("a delete of a sealed row", true);
        assert!(!found(7, 7));
        run("DELETE FROM h WHERE id = 100");
        check("a delete of a tail row", true);
        assert!(!found(100, 100));
        put(&w, 7, 307);
        check("a deleted id that comes back", true);
        assert!(found(7, 307));
        run("UPDATE h SET v = NULL WHERE id = 46; INSERT INTO h (id, v) VALUES (101, NULL)");
        check("rows with no vector", true);
        run("UPDATE h SET id = 300 WHERE id = 47");
        check("a row that gets another id", true);
        assert!(found(300, 47) && !found(47, 47));
        run("BEGIN");
        for i in 110..115 {
            put(&w, i, i as u64);
        }
        run("DELETE FROM h WHERE id IN (8, 9, 110); COMMIT");
        check("several changes in one transaction", true);
        run("BEGIN");
        put(&w, 120, 120);
        run("ROLLBACK");
        put(&w, 121, 121);
        check("a rollback, then a row", true);
        assert!(!found(120, 120) && found(121, 121));

        // the publishes: the stamp is another one
        assert!(writer.seal(&w).unwrap());
        check("a seal", false);
        put(&w, 130, 130);
        // the seal left no tail, so none is kept
        check("the first row after a seal", false);
        put(&w, 131, 131);
        check("the second one", true);
        run("DELETE FROM h WHERE id IN (130, 131)");
        check("the last tail rows leave", true);
        put(&w, 132, 132);
        check("a row after an empty tail", true);
        assert!(found(132, 132));
        // deletes only: the marks move to the segments, and no row of the log goes that the reader needs
        run("DELETE FROM h WHERE id BETWEEN 10 AND 14");
        check("deletes of sealed rows", true);
        assert!(writer.settle(&w).unwrap());
        check("a settle", false);
        put(&w, 11, 311);
        check("a row that a settle hid comes back", true);
        assert!(found(11, 311));
        assert!(writer.seal(&w).unwrap());
        writer.merge_now(&w).unwrap();
        check("a seal and a merge", false);
        put(&w, 140, 140);
        check("a row after them", false);
        // a rebuild while the reader has its handle: another instance over the same table
        put(&w, 141, 141);
        check("one more", true);
        SqliteIndex::drop_index(&w, "ix").unwrap();
        writer =
            SqliteIndex::create_over(&w, "ix", "h", "v", DIM, Metric::Cosine, cfg.clone()).unwrap();
        while writer.seal(&w).unwrap() {}
        assert!(
            reader
                .search(
                    &r,
                    &vector(1),
                    &SearchParams::new(10, 40),
                    &mut Scratch::new()
                )
                .is_ok_and(|h| ids_scores(&h) == cold(&r, "ix", cfg.clone(), &vector(1))),
            "grow {grow}: a rebuild"
        );
        for i in 150..153 {
            put(&w, i, i as u64);
            agree(&reader, &r, "ix", &cfg, "a row after a rebuild");
            assert!(found(i, i as u64));
        }
    }
}

/// A settle that changes marks of a segment and removes no entry of the log gives a new `stamp` as well: a search reads those marks again
/// only when the stamp is another one. The entry is taken out by hand, as if it had been cut before.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_settle_that_changes_only_marks_gives_a_new_stamp() {
    let mut cfg = config(24);
    cfg.graph.sq8_only = true;
    let db = Db::new("settle-stamp");
    let (w, r) = (db.open(), db.open());
    let writer = loaded(&w, &cfg);
    let reader = SqliteIndex::open(&r, "ix", cfg.clone()).unwrap();
    w.execute_batch("DELETE FROM h WHERE id = 10").unwrap();
    put(&w, 150, 150);
    agree(&reader, &r, "ix", &cfg, "before the settle");
    let gone = w
        .execute("DELETE FROM ix_tv_log WHERE id = 10", [])
        .unwrap();
    assert_eq!(gone, 1);
    let stamp = || -> (i64, i64) {
        w.query_row(
            "SELECT stamp, (SELECT count(*) FROM ix_tv_log) FROM ix_tv_manifest",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    };
    let before = stamp();
    assert!(writer.settle(&w).unwrap());
    let after = stamp();
    assert_eq!(before.1, after.1, "the settle was to leave the log alone");
    assert_ne!(before.0, after.0, "the marks changed under the same stamp");
    put(&w, 151, 151);
    let short = reader.changed_reads();
    agree(&reader, &r, "ix", &cfg, "after the settle");
    assert_eq!(reader.changed_reads(), short, "the new marks were not read");
}

/// a reader that holds an older snapshot shares its handle with a connection that is ahead of it: each sees its own state
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn what_a_search_skips_is_right_for_two_snapshots_of_one_handle() {
    let mut cfg = config(24);
    cfg.graph.sq8_only = true;
    let db = Db::new("two-snapshots");
    let (w, old, new) = (db.open(), db.open(), db.open());
    let writer = loaded(&w, &cfg);
    let shared = SqliteIndex::open(&old, "ix", cfg.clone()).unwrap();
    for round in 0..6u64 {
        old.execute_batch("BEGIN").unwrap();
        agree(&shared, &old, "ix", &cfg, "the older snapshot, first");
        for i in 0..4 {
            put(&w, 200 + (round * 4 + i) as i64, 1000 * round + i);
            put(&w, (round * 4 + i) as i64, 5000 * round + i);
            agree(&shared, &new, "ix", &cfg, "the newer one");
            agree(&shared, &old, "ix", &cfg, "the older one");
        }
        if round % 2 == 1 {
            writer.seal(&w).unwrap();
            agree(&shared, &new, "ix", &cfg, "the newer one after a seal");
            agree(&shared, &old, "ix", &cfg, "the older one after a seal");
        }
        old.execute_batch("COMMIT").unwrap();
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_random_stream_answers_as_a_cold_handle_does() {
    for seed in 1..=4u64 {
        for own in [false, true] {
            stream(seed, own);
        }
    }
}

fn stream(seed: u64, own: bool) {
    let db = Db::new(&format!("stream-{seed}-{own}"));
    let cfg = config(24);
    let a = db.open();
    let b = db.open();
    let mut rng = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
    let ix;
    if own {
        ix = SqliteIndex::create(&a, "ix", DIM, Metric::Cosine, cfg.clone()).unwrap();
        for i in 0..30 {
            ix.add(&a, i, &vector(i as u64)).unwrap();
        }
    } else {
        host(&a);
        for i in 0..30 {
            put(&a, i, i as u64);
        }
        ix =
            SqliteIndex::create_over(&a, "ix", "h", "v", DIM, Metric::Cosine, cfg.clone()).unwrap();
    }
    ix.seal(&a).unwrap();
    let maint = SqliteIndex::open(&b, "ix", cfg.clone()).unwrap();
    let on_b = SqliteIndex::open(&b, "ix", cfg.clone()).unwrap();
    let mut in_txn = false;
    let mut savepoints = 0;
    let mut next_seed = 1000u64;
    for step in 0..120 {
        let id = rng.below(60) as i64;
        let write = |c: &Connection, ix: &SqliteIndex, op: u64, id: i64, s: u64| {
            if own {
                match op {
                    0 | 1 => ix.add(c, id, &vector(s)).unwrap(),
                    _ => {
                        ix.delete(c, id).unwrap();
                    }
                }
            } else {
                match op {
                    0 => put(c, id, s),
                    1 => {
                        c.execute(
                            "UPDATE h SET v = ?2 WHERE id = ?1",
                            params![id, blob(&vector(s))],
                        )
                        .unwrap();
                    }
                    _ => {
                        c.execute("DELETE FROM h WHERE id = ?1", [id]).unwrap();
                    }
                }
            }
        };
        match rng.below(10) {
            0..=3 => {
                next_seed += 1;
                write(&a, &ix, rng.below(3), id, next_seed);
            }
            4 if !in_txn => {
                a.execute_batch("BEGIN").unwrap();
                in_txn = true;
            }
            5 if in_txn && savepoints < 3 => {
                a.execute_batch(&format!("SAVEPOINT s{savepoints}"))
                    .unwrap();
                savepoints += 1;
            }
            6 if in_txn && savepoints > 0 => {
                savepoints -= 1;
                a.execute_batch(&format!("ROLLBACK TO s{savepoints}; RELEASE s{savepoints}"))
                    .unwrap();
            }
            7 if in_txn => {
                if rng.below(2) == 0 {
                    a.execute_batch("COMMIT").unwrap();
                } else {
                    a.execute_batch("ROLLBACK").unwrap();
                }
                in_txn = false;
                savepoints = 0;
            }
            8 if !in_txn => {
                // the other connection writes and runs the maintenance
                next_seed += 1;
                write(&b, &maint, rng.below(3), id, next_seed);
                // every public entry that writes the segments or the marks, as the host's maintenance thread calls them
                match rng.below(7) {
                    0 => {
                        maint.seal(&b).unwrap();
                    }
                    1 => {
                        maint.merge_now(&b).unwrap();
                    }
                    2 => {
                        maint.maintain(&b).unwrap();
                    }
                    3 => {
                        if let Some(plan) = maint.prepare_seal(&b).unwrap() {
                            maint.publish(&b, &plan).unwrap();
                        }
                    }
                    4 => {
                        if let Some(plan) = maint.prepare_merge(&b, true).unwrap() {
                            maint.publish_merge(&b, &plan).unwrap();
                        }
                    }
                    // the marks of deleted rows become marks on the segments (issue #742)
                    5 => {
                        maint.settle(&b).unwrap();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        let q = vector(rng.below(2000));
        let why = format!("seed {seed} own {own} step {step} in_txn {in_txn}");
        assert_eq!(
            ids_scores(&search(&ix, &a, &q)),
            cold(&a, "ix", cfg.clone(), &q),
            "{why}: the writing connection"
        );
        if !own {
            // no hit is a row that the host table no longer has
            for h in search(&ix, &a, &q) {
                let n: i64 = a
                    .query_row("SELECT count(*) FROM h WHERE id = ?1", [h.id], |r| r.get(0))
                    .unwrap();
                assert_eq!(n, 1, "{why}: hit {} is not a live row", h.id);
            }
        }
        if !in_txn {
            assert_eq!(
                ids_scores(&search(&on_b, &b, &q)),
                cold(&b, "ix", cfg.clone(), &q),
                "{why}: the other connection"
            );
        }
    }
    if in_txn {
        a.execute_batch("ROLLBACK").unwrap();
    }
    assert!(ix.snapshot_reads() > 0);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_host_that_denies_pragma_still_gets_fresh_answers() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let mut c = Connection::open_in_memory().unwrap();
    let cfg = config(100);
    let ix = loaded(&c, &cfg);
    let q = vector(5);
    let want = ids_scores(&search(&ix, &c, &q));
    c.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
        AuthAction::Pragma { .. } => Authorization::Deny,
        _ => Authorization::Allow,
    }))
    .unwrap();
    assert_eq!(ids_scores(&search(&ix, &c, &q)), want);
    let reads = ix.snapshot_reads();
    put(&c, 61, 61);
    assert!(has(&search(&ix, &c, &vector(61)), 61));
    assert_eq!(ix.snapshot_reads(), reads + 1);
}
