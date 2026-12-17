//! The SQLite adapter and a process that is killed (issue #499, slice 1 of `docs/SQLITE-ADAPTER-DESIGN.md`). Run with `--features sqlite-bundled`.
//!
//! A child process (this test binary, the ignored test `child_loops`) writes steps in the host's transactions: ten rows and one delete per
//! step, a seal inside the transaction on even steps, `maintain` (seal and merge, outside a transaction) after odd ones, and it says
//! `durable N` after the commit of step N. The parent kills it with SIGKILL after a number of steps and a short random delay, reopens the
//! file, and checks that SQLite and the index are what a commit-or-nothing host would hold: `PRAGMA integrity_check` is `ok`, the live
//! ids are those of the steps up to the last one that was reported or the one after it (the kill may fall between a commit and its
//! line), every segment has its image, and a search returns live ids only. It repeats from the same file, so the index also survives
//! a second and a third kill without a rebuild.
#![cfg(feature = "sqlite")]

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use rusqlite::Connection;
use tiervec::{Config, Metric, Scratch, SearchParams, SqliteIndex};

const DIM: usize = 8;
const ROWS: i64 = 10;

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

fn config() -> Config {
    let mut c = Config::defaults();
    c.tail_limit = 25;
    c.max_segments = 2;
    c.merge_fan = 2;
    c
}

fn open_db(path: &PathBuf) -> Connection {
    let c = Connection::open(path).unwrap();
    c.pragma_update(None, "journal_mode", "WAL").unwrap();
    // a commit that has been reported is durable: the claim that the test makes needs FULL, not the default of WAL
    c.pragma_update(None, "synchronous", "FULL").unwrap();
    c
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

/// the child of `kills_leave_a_database_that_a_commit_or_nothing_host_would_hold`
#[test]
#[ignore = "run by the test that starts a child process"]
fn child_loops() {
    let path = PathBuf::from(std::env::var("TIERVEC_CHILD_DB").unwrap());
    let first: i64 = std::env::var("TIERVEC_CHILD_FIRST")
        .unwrap()
        .parse()
        .unwrap();
    let mut c = open_db(&path);
    let ix = if first == 0 {
        SqliteIndex::create(&c, "v", DIM, Metric::L2, config()).unwrap()
    } else {
        SqliteIndex::open(&c, "v", config()).unwrap()
    };
    for s in first..i64::MAX {
        let tx = c.transaction().unwrap();
        for id in ROWS * s..ROWS * s + ROWS {
            ix.add(&tx, id, &vector(id as u64)).unwrap();
        }
        if s > 0 {
            ix.delete(&tx, ROWS * s - 5).unwrap();
        }
        if s % 2 == 0 {
            ix.seal(&tx).unwrap();
        }
        tx.commit().unwrap();
        println!("durable {s}");
        if s % 2 == 1 {
            ix.maintain(&c).unwrap();
        }
    }
}

fn check(path: &PathBuf, reported: i64) -> i64 {
    let c = open_db(path);
    let check: String = c
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(check, "ok");
    let ix = SqliteIndex::open(&c, "v", config()).unwrap();
    let len = ix.len(&c).unwrap();
    // step `reported` was committed (its line is printed after the commit); step `reported + 1` may be, when the kill came after its commit
    let steps = [reported + 1, reported + 2]
        .into_iter()
        .find(|&n| expected(n).len() == len)
        .unwrap_or_else(|| {
            panic!("{len} live rows after the step {reported}: not a whole number of steps")
        });
    let live = expected(steps);
    let segments = ix.segment_count(&c).unwrap();
    let images: i64 = c
        .query_row("SELECT count(DISTINCT seg) FROM v_tv_img", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        segments as i64, images,
        "a segment row without an image, or an image without a row"
    );
    let mut found = 0;
    for &id in &live {
        let hits = ix
            .search(
                &c,
                &vector(id as u64),
                &SearchParams::new(5, 200),
                &mut Scratch::new(),
            )
            .unwrap();
        assert!(
            hits.iter().all(|h| live.contains(&h.id)),
            "a hit that is not a live id"
        );
        found += usize::from(hits.first().is_some_and(|h| h.id == id));
    }
    assert!(
        found * 10 >= live.len() * 9,
        "{found} of {} own vectors found",
        live.len()
    );
    steps
}

#[test]
#[cfg_attr(miri, ignore = "starts a process")]
fn kills_leave_a_database_that_a_commit_or_nothing_host_would_hold() {
    let path = std::env::temp_dir().join(format!("tiervec-sqlite-crash-{}.db", std::process::id()));
    let clean = || {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut p = path.clone().into_os_string();
            p.push(suffix);
            let _ = std::fs::remove_file(p);
        }
    };
    clean();
    let exe = std::env::current_exe().unwrap();
    let mut steps = 0;
    // after how many reported steps each kill falls, and a pause (ms) after the last line, so the kill lands in different phases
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
    clean();
}
