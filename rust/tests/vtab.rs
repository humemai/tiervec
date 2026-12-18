//! The virtual table module of issue #500 (`src/vtab.rs`), in-process: what the conformance suite of `bench/vec1` cannot compare with
//! `vec1`, because `vec1` has no such thing (the graph index and `maintain`), and the rollback and savepoint cases of the graph index.
//! Run with `--features sqlite-bundled,vtab`.
#![cfg(feature = "vtab")]

use rusqlite::{Connection, params};
use std::collections::BTreeSet;

fn db() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    tiervec::vtab::register(&c).unwrap();
    c
}

fn ids(c: &Connection, sql: &str) -> Vec<i64> {
    let mut st = c.prepare(sql).unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(|x| x.unwrap())
        .collect()
}

fn err(c: &Connection, sql: &str) -> String {
    c.execute(sql, []).unwrap_err().to_string()
}

fn q(i: i64) -> String {
    format!(
        "vec1_from_json('[{},{},{},{}]')",
        (i * 37) % 101,
        (i * 53) % 103,
        (i * 71) % 107,
        (i * 11) % 97
    )
}

/// `n` rows with an id from 1: four floats, a colour in four values (one null), a size
fn table(c: &Connection, n: i64) {
    c.execute_batch("CREATE VIRTUAL TABLE t USING vec1(vector, color, size)")
        .unwrap();
    for i in 1..=n {
        c.execute(
            &format!(
                "INSERT INTO t(rowid, vector, color, size) VALUES (?1, {}, ?2, ?3)",
                q(i)
            ),
            params![
                i,
                [Some("red"), Some("blue"), Some("green"), None][(i % 4) as usize],
                i % 7
            ],
        )
        .unwrap();
    }
}

fn graph(c: &Connection) {
    c.execute_batch("INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\"}')")
        .unwrap();
}

fn near(k: i64) -> String {
    format!("SELECT rowid FROM t({}, {k})", q(1000))
}

#[test]
fn a_graph_table_answers_as_the_exact_one_does() {
    let c = db();
    table(&c, 300);
    let queries = [
        near(10),
        format!("SELECT rowid FROM t({}, 10) WHERE color = 'red'", q(1000)),
        format!(
            "SELECT rowid FROM t({}, 10) WHERE size > 4 AND color IS NOT NULL",
            q(1001)
        ),
        format!(
            "SELECT rowid FROM t({}, 10) WHERE size IN (1, 2) AND color IS NULL",
            q(1002)
        ),
        format!("SELECT rowid FROM t({}) WHERE size = 3 LIMIT 7", q(1003)),
    ];
    let exact: Vec<BTreeSet<i64>> = queries
        .iter()
        .map(|s| ids(&c, s).into_iter().collect())
        .collect();
    graph(&c);
    // a beam of 4092, wider than the 300 rows
    c.query_row("SELECT vec1_config('nprobe', 0.999)", [], |r| {
        r.get::<_, f64>(0)
    })
    .unwrap();
    for (s, want) in queries.iter().zip(&exact) {
        let got: BTreeSet<i64> = ids(&c, s).into_iter().collect();
        assert_eq!(got.len(), want.len(), "{s}");
        // 300 rows and a beam wider than that: the walk and the exact scan agree except for rows at one distance
        assert!(
            got.intersection(want).count() >= want.len() - 1,
            "{s}: {got:?} against {want:?}"
        );
    }
    // the distance column is the squared distance
    let mut st = c
        .prepare(&format!(
            "SELECT distance, vec1_l2_distance(vector, {}) FROM t({}, 5)",
            q(5),
            q(5)
        ))
        .unwrap();
    for r in st
        .query_map([], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?)))
        .unwrap()
    {
        let (a, b) = r.unwrap();
        assert!((a - b).abs() <= 1e-3 * b.abs().max(1.0), "{a} {b}");
    }
}

#[test]
fn a_graph_table_finds_what_the_transaction_wrote_and_loses_what_it_rolled_back() {
    let c = db();
    table(&c, 100);
    graph(&c);
    let probe = "SELECT rowid FROM t(vec1_from_json('[7,7,7,7]'), 1)";
    c.execute_batch("BEGIN").unwrap();
    c.execute_batch("INSERT INTO t(rowid, vector) VALUES (5000, vec1_from_json('[7,7,7,7]'))")
        .unwrap();
    assert_eq!(ids(&c, probe), [5000]);
    c.execute_batch(
        "SAVEPOINT s1; INSERT INTO t(rowid, vector) VALUES (5001, vec1_from_json('[7,7,7,7.5]'))",
    )
    .unwrap();
    c.execute_batch("DELETE FROM t WHERE rowid = 5000").unwrap();
    assert_eq!(ids(&c, probe), [5001]);
    c.execute_batch("ROLLBACK TO s1; RELEASE s1").unwrap();
    assert_eq!(ids(&c, probe), [5000]);
    c.execute_batch("ROLLBACK").unwrap();
    assert_ne!(ids(&c, probe), [5000]);
    assert_eq!(ids(&c, "SELECT count(*) FROM t"), [100]);
    // a committed row stays found, an update moves a row, a delete removes it
    c.execute_batch("INSERT INTO t(rowid, vector) VALUES (5002, vec1_from_json('[7,7,7,7]'))")
        .unwrap();
    assert_eq!(ids(&c, probe), [5002]);
    c.execute_batch("UPDATE t SET vector = vec1_from_json('[900,900,900,900]') WHERE rowid = 5002")
        .unwrap();
    assert_ne!(ids(&c, probe), [5002]);
    assert_eq!(
        ids(
            &c,
            "SELECT rowid FROM t(vec1_from_json('[900,900,900,900]'), 1)"
        ),
        [5002]
    );
    c.execute_batch("DELETE FROM t WHERE rowid = 5002").unwrap();
    assert!(!ids(&c, &near(200)).contains(&5002));
}

#[test]
fn the_tail_after_a_rebuild_is_searched_and_maintain_seals_it() {
    let c = db();
    table(&c, 60);
    graph(&c);
    let segments = |c: &Connection| ids(c, "SELECT count(*) FROM t_tv_seg")[0];
    assert_eq!(segments(&c), 1);
    for i in 61..=80 {
        c.execute(
            &format!("INSERT INTO t(rowid, vector) VALUES (?1, {})", q(i)),
            [i],
        )
        .unwrap();
    }
    // 20 rows in the tail: found at once, sealed by `maintain`
    let want: BTreeSet<i64> = (61..=80).collect();
    let got: BTreeSet<i64> = ids(&c, &format!("SELECT rowid FROM t({}, 80)", q(1)))
        .into_iter()
        .filter(|i| *i > 60)
        .collect();
    assert_eq!(got, want);
    c.execute_batch("INSERT INTO t(cmd) VALUES ('maintain')")
        .unwrap();
    assert_eq!(segments(&c), 2);
    let got: BTreeSet<i64> = ids(&c, &format!("SELECT rowid FROM t({}, 80)", q(1)))
        .into_iter()
        .filter(|i| *i > 60)
        .collect();
    assert_eq!(got, want);
    // a rebuild makes one segment again
    graph(&c);
    assert_eq!(segments(&c), 1);
    assert_eq!(
        ids(&c, &format!("SELECT count(*) FROM t({}, 1000)", q(1))),
        [80]
    );
}

#[test]
fn a_rebuild_changes_the_distance_and_the_mode_both_ways() {
    let c = db();
    table(&c, 80);
    let by = |c: &Connection| ids(c, &format!("SELECT rowid FROM t({}, 6)", q(3)));
    let l2 = by(&c);
    c.execute_batch(
        "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\", distance:\"cos\"}')",
    )
    .unwrap();
    let cos_graph = by(&c);
    c.execute_batch(
        "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"flat\", distance:\"cos\"}')",
    )
    .unwrap();
    let cos_flat = by(&c);
    assert_eq!(
        cos_graph.iter().copied().collect::<BTreeSet<_>>(),
        cos_flat.iter().copied().collect::<BTreeSet<_>>()
    );
    assert_ne!(l2, cos_flat);
    // the index is still there, unused; rebuilding it with another distance empties it in place
    c.execute_batch(
        "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\", distance:\"l2\"}')",
    )
    .unwrap();
    assert_eq!(
        by(&c).iter().copied().collect::<BTreeSet<_>>(),
        l2.iter().copied().collect::<BTreeSet<_>>()
    );
    c.execute_batch("INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"none\"}')")
        .unwrap();
    assert_eq!(
        by(&c).iter().copied().collect::<BTreeSet<_>>(),
        l2.iter().copied().collect::<BTreeSet<_>>()
    );
}

#[test]
fn what_does_not_fit_is_refused_with_a_message_that_says_what_to_use() {
    let c = db();
    table(&c, 10);
    let e = err(
        &c,
        "INSERT INTO t(cmd, arg) VALUES ('rebuild', x'00000004')",
    );
    assert!(e.contains("model") && e.contains("graph"), "{e}");
    let e = c
        .query_row("SELECT vec1_train(vector) FROM t", [], |r| {
            r.get::<_, Vec<u8>>(0)
        })
        .unwrap_err()
        .to_string();
    assert!(e.contains("vec1_train") && e.contains("graph"), "{e}");
    graph(&c);
    let e = c
        .prepare(&format!(
            "SELECT rowid FROM t({}, '{{K:3, streaming:1}}')",
            q(1)
        ))
        .unwrap()
        .query_map([], |r| r.get::<_, i64>(0))
        .unwrap()
        .next()
        .unwrap()
        .unwrap_err()
        .to_string();
    assert!(e.contains("streaming"), "{e}");
    // the exact table streams: more rows than K when SQLite asks for them
    c.execute_batch("INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"flat\"}')")
        .unwrap();
    assert_eq!(
        ids(
            &c,
            &format!(
                "SELECT rowid FROM t({}, '{{K:3, streaming:1}}') WHERE size >= 0 LIMIT 8",
                q(1)
            )
        )
        .len(),
        8
    );
}

#[test]
fn drop_table_removes_every_shadow_table_and_trigger() {
    let c = db();
    table(&c, 20);
    graph(&c);
    let names = |c: &Connection| {
        ids(
            c,
            "SELECT count(*) FROM sqlite_schema WHERE name LIKE 't\\_tv\\_%' ESCAPE '\\'",
        )[0]
    };
    assert!(names(&c) >= 8);
    c.execute_batch("DROP TABLE t").unwrap();
    assert_eq!(
        ids(
            &c,
            "SELECT count(*) FROM sqlite_schema WHERE name LIKE 't%'"
        ),
        [0]
    );
    // the same name again, with another dimension
    c.execute_batch("CREATE VIRTUAL TABLE t USING vec1(vector); INSERT INTO t(vector) VALUES (vec1_from_json('[1,2]'))").unwrap();
    graph(&c);
    assert_eq!(
        ids(&c, "SELECT rowid FROM t(vec1_from_json('[1,2]'), 1)"),
        [1]
    );
}

#[test]
fn another_connection_sees_the_rebuild_the_writes_and_the_next_rebuild() {
    let dir = std::env::temp_dir().join(format!("tiervec-vtab-two-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("db.sqlite");
    let open = || {
        let c = Connection::open(&path).unwrap();
        c.pragma_update(None, "journal_mode", "WAL").unwrap();
        tiervec::vtab::register(&c).unwrap();
        c
    };
    let (a, b) = (open(), open());
    table(&a, 50);
    graph(&a);
    let probe = "SELECT rowid FROM t(vec1_from_json('[7,7,7,7]'), 1)";
    assert_ne!(ids(&b, probe), [900]);
    a.execute_batch("INSERT INTO t(rowid, vector) VALUES (900, vec1_from_json('[7,7,7,7]'))")
        .unwrap();
    assert_eq!(ids(&b, probe), [900]);
    // b rebuilds with the other distance and a goes on with the new index
    b.execute_batch(
        "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\", distance:\"cos\"}')",
    )
    .unwrap();
    assert_eq!(ids(&a, probe), [900]);
    a.execute_batch("INSERT INTO t(rowid, vector) VALUES (901, vec1_from_json('[90,1,1,1]'))")
        .unwrap();
    assert_eq!(
        ids(&b, "SELECT rowid FROM t(vec1_from_json('[90,1,1,1]'), 1)"),
        [901]
    );
    let check: String = a
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(check, "ok");
    drop((a, b));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_vec1_names_are_left_to_a_real_vec1() {
    let c = Connection::open_in_memory().unwrap();
    // a connection that has its own vec1_l2_distance (the real vec1 has it): only the names with the prefix tiervec_ are added
    c.create_scalar_function(
        "vec1_l2_distance",
        2,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8,
        |_| Ok(42.0f64),
    )
    .unwrap();
    tiervec::vtab::register(&c).unwrap();
    let e = c
        .execute_batch("CREATE VIRTUAL TABLE x USING vec1")
        .unwrap_err()
        .to_string();
    assert!(e.contains("no such module"), "{e}");
    c.execute_batch("CREATE VIRTUAL TABLE x USING tiervec(vector)")
        .unwrap();
    let d: f64 = c
        .query_row("SELECT vec1_l2_distance(x'00', x'00')", [], |r| r.get(0))
        .unwrap();
    assert_eq!(d, 42.0);
    let d: f64 = c
        .query_row(
            "SELECT tiervec_l2_distance(x'0000803f00000040', x'000080400000c040')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    // [1, 2] and [4, 6]: 3 * 3 + 4 * 4
    assert_eq!(d, 25.0);
}

#[test]
fn a_renamed_table_says_so_when_it_is_opened_again_and_works_after_the_rename_back() {
    let dir = std::env::temp_dir().join(format!("tiervec-vtab-rename-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("db.sqlite");
    let open = || {
        let c = Connection::open(&path).unwrap();
        tiervec::vtab::register(&c).unwrap();
        c
    };
    let c = open();
    table(&c, 10);
    // SQLite renames a virtual table without asking the module (rusqlite has no `xRename`)
    c.execute_batch("ALTER TABLE t RENAME TO t2").unwrap();
    drop(c);
    let c = open();
    let e = c
        .query_row("SELECT count(*) FROM t2", [], |r| r.get::<_, i64>(0))
        .unwrap_err()
        .to_string();
    assert!(e.contains("renamed") && e.contains("rename it back"), "{e}");
    c.execute_batch("ALTER TABLE t2 RENAME TO t").unwrap();
    assert_eq!(ids(&c, "SELECT count(*) FROM t"), [10]);
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}
