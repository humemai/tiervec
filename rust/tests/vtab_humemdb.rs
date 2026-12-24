//! What HumemDB asks of an engine that takes the place of `vec1` (humemai/humemdb#479), on a graph table of the virtual table module: the
//! statements it sends, transactions, readers, connections and processes, the search among the rowids of a condition, and the upkeep that
//! its own thread calls. Run with `--features sqlite-bundled,vtab`.
#![cfg(feature = "vtab")]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rusqlite::{Connection, params};
use tiervec::vtab::Upkeep;
use tiervec::{Config, Metric, SqliteError, SqliteIndex};

const DIM: usize = 16;

/// the vector of row `i`, as a blob of 32-bit floats
fn blob(i: i64) -> Vec<u8> {
    let mut x = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    (0..DIM)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (((x >> 40) as f32 / (1u64 << 24) as f32) - 0.5).to_le_bytes()
        })
        .collect()
}

struct Db(PathBuf);

impl Db {
    fn new(name: &str) -> Db {
        let p = std::env::temp_dir().join(format!("tiervec-vtab-{name}-{}.db", std::process::id()));
        clean(&p);
        Db(p)
    }
    fn open(&self) -> Connection {
        open(&self.0)
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        clean(&self.0);
    }
}

fn clean(path: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut p = path.to_path_buf().into_os_string();
        p.push(suffix);
        let _ = std::fs::remove_file(p);
    }
}

fn open(path: &Path) -> Connection {
    let c = Connection::open(path).unwrap();
    c.pragma_update(None, "journal_mode", "WAL").unwrap();
    c.busy_timeout(Duration::from_secs(30)).unwrap();
    tiervec::vtab::register(&c).unwrap();
    c
}

/// HumemDB's shape: its rows are in a table of its own, and triggers keep the vector table `t` in step
fn source(c: &Connection, n: i64) {
    c.execute_batch(
        "CREATE TABLE docs (id INTEGER PRIMARY KEY, kind INTEGER NOT NULL, emb BLOB NOT NULL);",
    )
    .unwrap();
    let tx = c.unchecked_transaction().unwrap();
    for i in 1..=n {
        add(&tx, i);
    }
    tx.commit().unwrap();
}

fn add(c: &Connection, id: i64) {
    c.execute(
        "INSERT INTO docs(id, kind, emb) VALUES (?1, ?2, ?3)",
        params![id, id % 10, blob(id)],
    )
    .unwrap();
}

/// create, fill, build, triggers, as HumemDB sends them (with `graph` for `flat`)
fn make(c: &Connection, distance: &str) {
    c.execute_batch("CREATE VIRTUAL TABLE t USING vec1(vector)")
        .unwrap();
    c.execute_batch("INSERT INTO t(rowid, vector) SELECT id, emb FROM docs")
        .unwrap();
    c.execute(
        "INSERT INTO t(cmd, arg) VALUES ('rebuild', ?1)",
        [format!("{{index:\"graph\", distance:\"{distance}\"}}")],
    )
    .unwrap();
    c.execute_batch(
        "CREATE TRIGGER docs_add AFTER INSERT ON docs BEGIN
           INSERT INTO t(rowid, vector) VALUES (new.id, new.emb); END;
         CREATE TRIGGER docs_del AFTER DELETE ON docs BEGIN
           DELETE FROM t WHERE rowid = old.id; END;
         CREATE TRIGGER docs_upd AFTER UPDATE ON docs BEGIN
           DELETE FROM t WHERE rowid = old.id;
           INSERT INTO t(rowid, vector) VALUES (new.id, new.emb); END;",
    )
    .unwrap();
}

fn hits(c: &Connection, query: i64, k: usize) -> Vec<(i64, f64)> {
    let mut st = c
        .prepare_cached("SELECT rowid, distance FROM t(?1, ?2)")
        .unwrap();
    st.query_map(params![blob(query), format!("{{K:{k}}}")], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .unwrap()
    .map(|x| x.unwrap())
    .collect()
}

fn first(c: &Connection, query: i64) -> i64 {
    hits(c, query, 1)[0].0
}

fn ids(c: &Connection, sql: &str, query: i64) -> Vec<i64> {
    let mut st = c.prepare(sql).unwrap();
    st.query_map(params![blob(query)], |r| r.get(0))
        .unwrap()
        .map(|x| x.unwrap())
        .collect()
}

fn count(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// of the exact 10 nearest rows of `docs` under `condition`, how many the search found, over some queries
fn overlap(c: &Connection, distance: &str, condition: &str, search: &str) -> (usize, usize) {
    let (mut found, mut all) = (0, 0);
    for query in 100_000..100_020 {
        let want = ids(
            c,
            &format!(
                "SELECT id FROM docs WHERE {condition} ORDER BY vec1_{distance}_distance(emb, ?1), id LIMIT 10"
            ),
            query,
        );
        let got = ids(c, search, query);
        assert_eq!(got.len(), want.len(), "{search}");
        found += got.iter().filter(|i| want.contains(i)).count();
        all += want.len();
    }
    (found, all)
}

fn segments(c: &Connection) -> usize {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    SqliteIndex::open(c, "t", cfg)
        .unwrap()
        .segment_count(c)
        .unwrap()
}

#[test]
fn the_statements_of_humemdb_on_a_graph_table() {
    for (name, distance, metric) in [("cos", "cos", Metric::Cosine), ("l2", "l2", Metric::L2)] {
        let db = Db::new(name);
        let c = db.open();
        source(&c, 1500);
        make(&c, distance);
        assert_eq!(segments(&c), 1);
        assert_eq!(c_metric(&c), metric);
        let (found, all) = overlap(&c, distance, "1", "SELECT rowid FROM t(?1, '{K:10}')");
        assert!(found * 100 >= all * 95, "{found} of {all}");
        // the distance is the one of the scalar function of the same blobs
        for (id, d) in hits(&c, 7, 10) {
            let exact: f64 = c
                .query_row(
                    &format!("SELECT vec1_{distance}_distance(emb, ?1) FROM docs WHERE id = ?2"),
                    params![blob(7), id],
                    |r| r.get(0),
                )
                .unwrap();
            assert!((d - exact).abs() <= 1e-4, "{d} {exact}");
        }
        // add, update and delete in the triggers
        add(&c, 5000);
        assert_eq!(first(&c, 5000), 5000);
        c.execute("UPDATE docs SET emb = ?1 WHERE id = 7", [blob(6000)])
            .unwrap();
        assert_eq!(first(&c, 6000), 7);
        assert_ne!(first(&c, 7), 7);
        c.execute_batch("DELETE FROM docs WHERE id = 5000").unwrap();
        assert_ne!(first(&c, 5000), 5000);
        assert_eq!(count(&c, "SELECT count(*) FROM t"), 1500);
        // remove
        c.execute_batch(
            "DROP TRIGGER docs_add; DROP TRIGGER docs_del; DROP TRIGGER docs_upd; DROP TABLE t",
        )
        .unwrap();
        assert_eq!(
            count(
                &c,
                "SELECT count(*) FROM sqlite_schema WHERE name <> 'docs'"
            ),
            0
        );
    }
}

fn c_metric(c: &Connection) -> Metric {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    SqliteIndex::open(c, "t", cfg).unwrap().metric()
}

#[test]
fn transactions_savepoints_and_a_reader_that_keeps_its_snapshot() {
    let db = Db::new("txn");
    let writer = db.open();
    source(&writer, 500);
    make(&writer, "cos");
    let reader = db.open();

    writer.execute_batch("BEGIN").unwrap();
    add(&writer, 5000);
    assert_eq!(first(&writer, 5000), 5000, "own write");
    assert_ne!(first(&reader, 5000), 5000, "not committed");
    writer
        .execute_batch("SAVEPOINT s; DELETE FROM docs WHERE id = 5000")
        .unwrap();
    add(&writer, 5001);
    assert_ne!(first(&writer, 5000), 5000);
    assert_eq!(first(&writer, 5001), 5001);
    writer.execute_batch("ROLLBACK TO s; RELEASE s").unwrap();
    assert_eq!(first(&writer, 5000), 5000);
    assert_ne!(first(&writer, 5001), 5001);
    writer.execute_batch("ROLLBACK").unwrap();
    assert_ne!(first(&writer, 5000), 5000);
    assert_eq!(count(&writer, "SELECT count(*) FROM t"), 500);

    reader.execute_batch("BEGIN").unwrap();
    let before = hits(&reader, 7, 10);
    add(&writer, 5000);
    writer
        .execute_batch("DELETE FROM docs WHERE id = 7")
        .unwrap();
    assert_eq!(hits(&reader, 7, 10), before);
    assert_ne!(first(&reader, 5000), 5000);
    // a rebuild and the upkeep of another connection do not move the snapshot either
    writer
        .execute_batch("INSERT INTO t(cmd, arg) VALUES ('rebuild', NULL)")
        .unwrap();
    Upkeep::new().maintain(&db.open(), "t").unwrap();
    assert_eq!(hits(&reader, 7, 10), before);
    reader.execute_batch("COMMIT").unwrap();
    assert_eq!(first(&reader, 5000), 5000);
    assert_ne!(first(&reader, 7), 7);
}

#[test]
fn a_search_among_the_rowids_of_a_condition() {
    let db = Db::new("filter");
    let c = db.open();
    source(&c, 2000);
    make(&c, "cos");
    // rows of the tail too: some that pass and some that do not
    for i in 3000..3040 {
        add(&c, i);
    }
    for (condition, k) in [("kind = 3", 10), ("kind < 8", 10), ("id <= 5", 5)] {
        let search = format!(
            "SELECT rowid FROM t(?1, '{{K:10}}') WHERE rowid IN (SELECT id FROM docs WHERE {condition})"
        );
        let (found, all) = overlap(&c, "cos", condition, &search);
        assert_eq!(all, 20 * k);
        assert!(found * 100 >= all * 95, "{condition}: {found} of {all}");
    }
    let q = 100_000;
    let all = |sql: &str| ids(&c, sql, q);
    let search = "SELECT rowid FROM t(?1, '{K:10}') WHERE rowid IN";
    assert!(all(&format!("{search} (SELECT id FROM docs WHERE 0)")).is_empty());
    assert!(all(&format!("{search} (999999, NULL)")).is_empty());
    assert_eq!(all(&format!("{search} (5.0, '6', 5, 999999)")).len(), 2);
    // two lists are both kept to, and LIMIT counts what passes them
    let both = all(
        "SELECT rowid FROM t(?1) WHERE rowid IN (SELECT id FROM docs WHERE kind = 3) AND rowid IN (SELECT id FROM docs WHERE id < 500) LIMIT 4",
    );
    assert_eq!(both.len(), 4);
    assert!(both.iter().all(|i| i % 10 == 3 && *i < 500), "{both:?}");
    // a join is not a filter: it answers with those of the K nearest that it matches
    let joined = all("SELECT docs.id FROM t(?1, '{K:10}') AS s JOIN docs ON docs.id = s.rowid");
    assert_eq!(joined.len(), 10);
    // the same on a flat table, with more ids than SQLite has variables
    c.execute_batch(
        "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"flat\", distance:\"cos\"}')",
    )
    .unwrap();
    let many = all(&format!(
        "{search} (WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40000) SELECT i FROM n)"
    ));
    assert_eq!(many.len(), 10);
    let (found, total) = overlap(
        &c,
        "cos",
        "kind = 3",
        "SELECT rowid FROM t(?1, '{K:10}') WHERE rowid IN (SELECT id FROM docs WHERE kind = 3)",
    );
    assert_eq!(found, total);
}

#[test]
fn a_k_of_every_row_of_a_large_graph_table_is_answered_in_full_and_in_order() {
    let db = Db::new("every");
    let c = db.open();
    source(&c, 6000);
    make(&c, "l2");
    let all = hits(&c, 1, 6000);
    assert_eq!(all.len(), 6000);
    assert!(all.windows(2).all(|w| w[0].1 <= w[1].1));
}

#[test]
fn the_upkeep_seals_and_merges_what_the_writes_left_in_the_tail() {
    let db = Db::new("upkeep");
    let c = db.open();
    source(&c, 500);
    make(&c, "cos");
    let other = db.open();
    let upkeep = Upkeep::new();
    let done = upkeep.maintain(&other, "t").unwrap();
    assert_eq!((done.sealed, done.merged), (0, 0));
    let tx = c.unchecked_transaction().unwrap();
    for i in 501..=3000 {
        add(&tx, i);
    }
    tx.commit().unwrap();
    let done = upkeep.maintain(&other, "t").unwrap();
    assert_eq!(done.sealed, 1, "{done:?}");
    assert!(segments(&c) >= 1);
    assert_eq!(first(&c, 2999), 2999);
    let (found, all) = overlap(&c, "cos", "1", "SELECT rowid FROM t(?1, '{K:10}')");
    assert!(found * 100 >= all * 95, "{found} of {all}");
    // a rebuild by the writer: the next round opens the new index
    c.execute_batch(
        "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\", distance:\"l2\"}')",
    )
    .unwrap();
    upkeep.maintain(&other, "t").unwrap();
    assert_eq!(first(&c, 2999), 2999);
    // a flat table and a table that is gone have nothing to do
    c.execute_batch(
        "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"flat\", distance:\"l2\"}')",
    )
    .unwrap();
    upkeep.maintain(&other, "t").unwrap();
    c.execute_batch(
        "DROP TRIGGER docs_add; DROP TRIGGER docs_del; DROP TRIGGER docs_upd; DROP TABLE t",
    )
    .unwrap();
    upkeep.maintain(&other, "t").unwrap();
    upkeep.maintain(&other, "never_was").unwrap();
    // a table name in another case is the same table
    c.execute_batch("CREATE VIRTUAL TABLE Docs2 USING vec1(vector); INSERT INTO Docs2(cmd, arg) VALUES ('rebuild', '{index:\"graph\"}')")
        .unwrap();
    c.execute_batch("BEGIN").unwrap();
    for i in 1..=2100 {
        c.execute(
            "INSERT INTO Docs2(rowid, vector) VALUES (?1, ?2)",
            params![i, blob(i)],
        )
        .unwrap();
    }
    c.execute_batch("COMMIT").unwrap();
    assert_eq!(upkeep.maintain(&other, "docs2").unwrap().sealed, 1);
}

#[test]
fn a_table_that_was_built_empty_is_built_by_the_upkeep() {
    let db = Db::new("empty");
    let c = db.open();
    source(&c, 0);
    make(&c, "cos");
    for i in 1..=50 {
        add(&c, i);
    }
    let (upkeep, other) = (Upkeep::new(), db.open());
    assert_eq!(upkeep.maintain(&other, "t").unwrap().sealed, 0);
    assert_eq!(segments(&c), 0);
    assert_eq!(first(&c, 33), 33);
    // a fill after that is sealed by the upkeep, with no statement of the writer building anything
    let tx = c.unchecked_transaction().unwrap();
    for i in 51..=2500 {
        add(&tx, i);
    }
    tx.commit().unwrap();
    assert_eq!(upkeep.maintain(&other, "t").unwrap().sealed, 1);
    assert_eq!(first(&c, 33), 33);
}

#[test]
fn a_stop_ends_the_upkeep_and_the_next_one_goes_on() {
    let db = Db::new("stop");
    let c = db.open();
    source(&c, 100);
    make(&c, "cos");
    let tx = c.unchecked_transaction().unwrap();
    for i in 101..=8000 {
        add(&tx, i);
    }
    tx.commit().unwrap();
    let upkeep = Upkeep::new();
    let ended = AtomicBool::new(false);
    let path = db.0.clone();
    let (result, waited) = std::thread::scope(|s| {
        let run = s.spawn(|| {
            let r = upkeep.maintain(&open(&path), "t");
            ended.store(true, Ordering::SeqCst);
            r
        });
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            !ended.load(Ordering::SeqCst),
            "the round was too short to stop"
        );
        let at = Instant::now();
        upkeep.stop(true);
        let r = run.join().unwrap();
        (r, at.elapsed())
    });
    assert!(matches!(result, Err(SqliteError::Stopped)), "{result:?}");
    // generous: a debug build on a shared runner
    assert!(waited < Duration::from_secs(10), "{waited:?}");
    assert!(matches!(
        upkeep.maintain(&c, "t"),
        Err(SqliteError::Stopped)
    ));
    assert_eq!(first(&c, 7999), 7999);
    upkeep.stop(false);
    assert_eq!(upkeep.maintain(&c, "t").unwrap().sealed, 1);
    assert_eq!(first(&c, 7999), 7999);
}

#[test]
fn writes_and_searches_go_on_beside_the_upkeep() {
    let db = Db::new("beside");
    let c = db.open();
    source(&c, 2500);
    make(&c, "cos");
    let done = AtomicBool::new(false);
    let path = db.0.clone();
    std::thread::scope(|s| {
        let upkeep = s.spawn(|| {
            let (up, conn) = (Upkeep::new(), open(&path));
            let mut sealed = 0;
            while !done.load(Ordering::SeqCst) {
                sealed += up.maintain(&conn, "t").unwrap().sealed;
                std::thread::sleep(Duration::from_millis(5));
            }
            sealed + up.maintain(&conn, "t").unwrap().sealed
        });
        for batch in 0..30 {
            let tx =
                rusqlite::Transaction::new_unchecked(&c, rusqlite::TransactionBehavior::Immediate)
                    .unwrap();
            for i in 0..200 {
                add(&tx, 10_000 + batch * 200 + i);
            }
            tx.execute("DELETE FROM docs WHERE id = ?1", [batch + 1])
                .unwrap();
            tx.commit().unwrap();
            let last = 10_000 + batch * 200 + 199;
            assert_eq!(first(&c, last), last);
            assert_ne!(first(&c, batch + 1), batch + 1);
        }
        done.store(true, Ordering::SeqCst);
        assert!(upkeep.join().unwrap() >= 1);
    });
    assert_eq!(count(&c, "SELECT count(*) FROM t"), 2500 + 30 * 199);
    assert_eq!(first(&c, 12_345), 12_345);
}

/// the child of `another_process_reads_and_another_one_writes`: it does what each line of its input says, and answers with a line
#[test]
#[ignore = "run by the test that starts a child process"]
fn child_commands() {
    let c = open(Path::new(&std::env::var("TIERVEC_CHILD_DB").unwrap()));
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let (cmd, id) = line.split_once(' ').unwrap();
        let id: i64 = id.parse().unwrap();
        match cmd {
            "first" => println!("answer {}", first(&c, id)),
            "add" => {
                add(&c, id);
                println!("answer {id}");
            }
            "upkeep" => println!("answer {}", Upkeep::new().maintain(&c, "t").unwrap().sealed),
            _ => panic!("{line}"),
        }
    }
}

#[test]
fn another_process_reads_and_another_one_writes() {
    let db = Db::new("process");
    let c = db.open();
    source(&c, 500);
    make(&c, "cos");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "child_commands",
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("TIERVEC_CHILD_DB", &db.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut ask = |line: String| -> i64 {
        writeln!(input, "{line}").unwrap();
        loop {
            let got = output.next().expect("the child ended").unwrap();
            if let Some(at) = got.find("answer ") {
                return got[at + 7..].parse().unwrap();
            }
        }
    };
    assert_eq!(ask("first 7".into()), 7);
    // it reads what this process writes
    add(&c, 5000);
    assert_eq!(ask("first 5000".into()), 5000);
    // and this process reads what it writes and seals
    ask("add 6000".into());
    assert_eq!(first(&c, 6000), 6000);
    let tx = c.unchecked_transaction().unwrap();
    for i in 501..=2600 {
        add(&tx, i);
    }
    tx.commit().unwrap();
    assert_eq!(ask("upkeep 0".into()), 1);
    assert_eq!(first(&c, 2599), 2599);
    assert_eq!(ask("first 2599".into()), 2599);
    drop(input);
    assert!(child.wait().unwrap().success());
}

/// HumemDB makes the index over rows it already has: it rebuilds while the table is empty and fills it in one transaction. Until the
/// upkeep has sealed them, every row is found: inside the filling transaction, after it, among given rowids, and with a K of every row
#[test]
fn a_fill_after_an_empty_rebuild_builds_nothing_and_every_row_is_found() {
    let db = Db::new("fill");
    let c = db.open();
    let n = 2500;
    source(&c, n);
    c.execute_batch(
        "CREATE VIRTUAL TABLE t USING vec1(vector); INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\", distance:\"cos\"}'); BEGIN IMMEDIATE",
    )
    .unwrap();
    c.execute_batch("INSERT INTO t(rowid, vector) SELECT id, emb FROM docs")
        .unwrap();
    let check = |c: &Connection, rows: i64| {
        for i in [1, 777, rows] {
            assert_eq!(first(c, i), i);
        }
        assert_eq!(
            ids(
                c,
                "SELECT rowid FROM t(?1, '{K:1}') WHERE rowid IN (SELECT id FROM docs WHERE id % 10 = 7)",
                777
            ),
            [777]
        );
        assert_eq!(hits(c, 1, rows as usize).len(), rows as usize);
    };
    let no_index = "SELECT count(*) FROM sqlite_schema WHERE name = 't_tv_manifest'";
    check(&c, n);
    assert_eq!(count(&c, no_index), 0);
    c.execute_batch("COMMIT").unwrap();
    check(&c, n);
    // the same after the index was made and before it sealed anything: an upkeep that was stopped leaves that state, and so does
    // a fill after an upkeep that found few rows
    c.execute_batch("DELETE FROM t WHERE rowid > 100").unwrap();
    let (upkeep, other) = (Upkeep::new(), db.open());
    assert_eq!(upkeep.maintain(&other, "t").unwrap().sealed, 0);
    assert_eq!(count(&c, no_index), 1);
    c.execute_batch(
        "BEGIN IMMEDIATE; INSERT INTO t(rowid, vector) SELECT id, emb FROM docs WHERE id > 100",
    )
    .unwrap();
    check(&c, n);
    c.execute_batch("COMMIT").unwrap();
    check(&c, n);
    assert_eq!(segments(&c), 0);
}
