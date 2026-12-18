//! The virtual table module and a process that is killed (issue #500, the SQL level of `tests/sqlite_crash.rs`). Run with
//! `--features sqlite-bundled,vtab` (the loop) and `--features sqlite-bundled,vtab,kill-points` (the named steps).
//!
//! The table is plain SQL on shadow tables, so a rollback, a savepoint and a crash are SQLite's own; the index that `rebuild` and
//! `maintain` write is the one of `SqliteIndex`, inside the statement. What is checked here is that nothing of the module breaks that:
//!   - a loop: a child process writes steps in transactions through the table (ten rows and one delete per step, `rebuild` with the graph
//!     index in the transaction of step 0, `maintain` after odd steps) and says `durable N` after each commit; the parent kills it with
//!     SIGKILL, reopens the file, and checks `PRAGMA integrity_check`, the live rows, and that a search returns live ids only.
//!   - named steps (`kill-points`): a child runs one `rebuild` or one `maintain` and is killed at a step of the seal inside it; the
//!     reopened database must be exactly the one before the statement, and the same statement must then run to its end.
#![cfg(feature = "vtab")]

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rusqlite::Connection;

const DIM: usize = 8;
const ROWS: i64 = 10;

fn json(i: u64) -> String {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    let v: Vec<String> = (0..DIM)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            format!("{:.4}", ((x >> 40) as f32 / (1u64 << 24) as f32) - 0.5)
        })
        .collect();
    format!("[{}]", v.join(","))
}

fn open_db(path: &Path) -> Connection {
    let c = Connection::open(path).unwrap();
    c.pragma_update(None, "journal_mode", "WAL").unwrap();
    // a commit that has been reported is durable: the claim needs FULL, not the default of WAL
    c.pragma_update(None, "synchronous", "FULL").unwrap();
    tiervec::vtab::register(&c).unwrap();
    c
}

fn insert(c: &Connection, id: i64) {
    c.execute(
        "INSERT INTO t(rowid, vector, tag) VALUES (?1, vec1_from_json(?2), ?3)",
        rusqlite::params![id, json(id as u64), id % 3],
    )
    .unwrap();
}

fn clean(path: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut p = path.to_path_buf().into_os_string();
        p.push(suffix);
        let _ = std::fs::remove_file(p);
    }
}

fn ids(c: &Connection, sql: &str) -> Vec<i64> {
    let mut st = c.prepare(sql).unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(|x| x.unwrap())
        .collect()
}

/// the ids that steps `0..steps` leave: step `s` adds `10s..10s+10` and deletes `10s - 5`
fn expected(steps: i64) -> BTreeSet<i64> {
    let mut live = BTreeSet::new();
    for s in 0..steps {
        live.extend(ROWS * s..ROWS * s + ROWS);
        if s > 0 {
            live.remove(&(ROWS * s - 5));
        }
    }
    live
}

/// the child of `kills_leave_a_table_that_a_commit_or_nothing_host_would_hold`
#[test]
#[ignore = "run by the test that starts a child process"]
fn child_loops() {
    let path = PathBuf::from(std::env::var("TIERVEC_CHILD_DB").unwrap());
    let first: i64 = std::env::var("TIERVEC_CHILD_FIRST")
        .unwrap()
        .parse()
        .unwrap();
    let c = open_db(&path);
    for s in first..i64::MAX {
        c.execute_batch("BEGIN").unwrap();
        if s == 0 {
            c.execute_batch("CREATE VIRTUAL TABLE t USING vec1(vector, tag)")
                .unwrap();
        }
        for id in ROWS * s..ROWS * s + ROWS {
            insert(&c, id);
        }
        if s > 0 {
            c.execute("DELETE FROM t WHERE rowid = ?1", [ROWS * s - 5])
                .unwrap();
        }
        if s == 0 {
            c.execute_batch("INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\"}')")
                .unwrap();
        }
        c.execute_batch("COMMIT").unwrap();
        println!("durable {s}");
        if s % 2 == 1 {
            c.execute_batch("INSERT INTO t(cmd) VALUES ('maintain')")
                .unwrap();
        }
    }
}

fn check(path: &Path, reported: i64) -> i64 {
    let c = open_db(path);
    let ok: String = c
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ok, "ok");
    let rows: BTreeSet<i64> = ids(&c, "SELECT rowid FROM t").into_iter().collect();
    // step `reported` was committed (its line is printed after the commit); step `reported + 1` may be, when the kill came after its commit
    let steps = [reported + 1, reported + 2]
        .into_iter()
        .find(|&n| expected(n) == rows)
        .unwrap_or_else(|| {
            panic!(
                "{} rows after the step {reported}: not a whole number of steps",
                rows.len()
            )
        });
    let mut found = 0;
    for &id in &rows {
        let hits = ids(
            &c,
            &format!(
                "SELECT rowid FROM t(vec1_from_json('{}'), 5)",
                json(id as u64)
            ),
        );
        assert!(
            hits.iter().all(|h| rows.contains(h)),
            "a hit that is not a live id"
        );
        found += usize::from(hits.first() == Some(&id));
    }
    assert!(
        found * 10 >= rows.len() * 9,
        "{found} of {} own vectors found",
        rows.len()
    );
    // the shadow tables of the module and of the index are all there
    assert_eq!(
        ids(&c, "SELECT count(*) FROM t_tv_seg")[0] as usize,
        ids(&c, "SELECT count(DISTINCT seg) FROM t_tv_img")[0] as usize,
        "a segment row without an image, or an image without a row"
    );
    steps
}

#[test]
#[cfg_attr(miri, ignore = "starts a process")]
fn kills_leave_a_table_that_a_commit_or_nothing_host_would_hold() {
    let path = std::env::temp_dir().join(format!("tiervec-vtab-crash-{}.db", std::process::id()));
    clean(&path);
    let exe = std::env::current_exe().unwrap();
    let mut steps = 0;
    for (after, pause) in [(1, 0), (4, 3), (7, 1), (6, 7), (9, 0), (5, 2)] {
        let mut child = Command::new(&exe)
            .args(["--exact", "child_loops", "--ignored", "--nocapture"])
            .env("TIERVEC_CHILD_DB", &path)
            .env("TIERVEC_CHILD_FIRST", steps.to_string())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut reported = steps - 1;
        while reported < steps + after - 1 {
            let line = lines.next().expect("the child ended").unwrap();
            if let Some(n) = line.strip_prefix("durable ") {
                reported = n.parse().unwrap();
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(pause));
        child.kill().unwrap();
        child.wait().unwrap();
        // the child goes on committing during the pause: read what it printed before the kill, so `reported` is its last line
        for line in lines.map_while(Result::ok) {
            if let Some(n) = line.strip_prefix("durable ") {
                reported = n.parse().unwrap();
            }
        }
        steps = check(&path, reported);
    }
    clean(&path);
}

// ---- kills at each named step of the seal inside a statement ------------------------------------------------------------------------

#[cfg(feature = "kill-points")]
mod steps {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    /// 40 rows, a graph index over them, then 10 more rows in the tail
    fn setup(path: &Path) {
        let c = open_db(path);
        c.execute_batch("CREATE VIRTUAL TABLE t USING vec1(vector, tag)")
            .unwrap();
        c.execute_batch("BEGIN").unwrap();
        (0..40).for_each(|i| insert(&c, i));
        c.execute_batch("COMMIT").unwrap();
        c.execute_batch("INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\"}')")
            .unwrap();
        c.execute_batch("BEGIN").unwrap();
        (40..50).for_each(|i| insert(&c, i));
        c.execute_batch("COMMIT").unwrap();
    }

    /// the child: one statement of the module
    #[test]
    #[ignore = "run by the test that starts a child process"]
    fn child_statement() {
        let path = PathBuf::from(std::env::var("TIERVEC_CHILD_DB").unwrap());
        let sql = match std::env::var("TIERVEC_CHILD_OP").unwrap().as_str() {
            "maintain" => "INSERT INTO t(cmd) VALUES ('maintain')",
            "rebuild" => "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\"}')",
            "rebuild_cos" => {
                "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\", distance:\"cos\"}')"
            }
            other => panic!("{other}"),
        };
        open_db(&path).execute_batch(sql).unwrap();
    }

    /// everything that the reopened database says about the table: the checks that every state must pass, and the state
    fn state(path: &Path) -> String {
        let c = open_db(path);
        let ok: String = c
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ok, "ok");
        let conf: String = c
            .query_row("SELECT dim || ',' || dist || ',' || mode || ',' || built || ',' || gen FROM t_tv_conf", [], |r| r.get(0))
            .unwrap();
        let segments = ids(&c, "SELECT count(*) FROM t_tv_seg")[0];
        let images = ids(&c, "SELECT count(DISTINCT seg) FROM t_tv_img")[0];
        let (version, next_seg): (i64, i64) = c
            .query_row("SELECT version, next_seg FROM t_tv_manifest", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        let mut answers = Vec::new();
        for q in 0..50u64 {
            let hits = ids(
                &c,
                &format!("SELECT rowid FROM t(vec1_from_json('{}'), 5)", json(q)),
            );
            answers.push(format!("{hits:?}"));
        }
        format!(
            "rows {} conf {conf} segments {segments} images {images} version {version} next_seg {next_seg} {}",
            ids(&c, "SELECT count(*) FROM t")[0],
            answers.join(";")
        )
    }

    fn kill_at(path: &Path, op: &str, point: &str) -> bool {
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "steps::child_statement",
                "--ignored",
                "--nocapture",
            ])
            .env("TIERVEC_CHILD_DB", path)
            .env("TIERVEC_CHILD_OP", op)
            .env("TIERVEC_KILL_AT", point)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .status()
            .unwrap();
        match status.signal() {
            Some(libc::SIGKILL) => true,
            Some(s) => panic!("{op} at {point}: killed by signal {s}"),
            None => {
                assert!(
                    status.success(),
                    "{op} at {point}: the child failed: {status}"
                );
                false
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "starts a process")]
    fn a_kill_at_each_step_of_a_statement_leaves_the_state_before_it() {
        let mut covered = Vec::new();
        for op in ["maintain", "rebuild", "rebuild_cos"] {
            let path = std::env::temp_dir()
                .join(format!("tiervec-vtab-steps-{}-{op}.db", std::process::id()));
            clean(&path);
            setup(&path);
            let before = state(&path);
            for point in [
                "seal.bumped",
                "seal.segment_row",
                "seal.end",
                "seal.image_part.0",
            ] {
                let reached = kill_at(&path, op, point);
                if reached {
                    covered.push(format!("{op}/{point}"));
                }
                assert!(
                    reached || point.contains("image_part"),
                    "{op} never reached {point}"
                );
                assert_eq!(state(&path), before, "{op} killed at {point}");
            }
            assert!(covered.len() >= 3, "{covered:?}");
            // the same statement then runs to its end and changes the state, which passes the same checks
            assert!(!kill_at(&path, op, "none"));
            assert_ne!(state(&path), before, "{op}");
            clean(&path);
        }
        println!("steps covered: {}", covered.join(" "));
    }
}
