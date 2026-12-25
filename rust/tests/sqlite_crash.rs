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

/// the loop's configuration, or the same with one graph that grows (`MergeMode::Grow`, which needs codes alone)
fn loop_config(grow: bool, flat: bool) -> Config {
    let mut c = config();
    if grow {
        (c.graph.sq8, c.graph.sq8_only) = (true, true);
        c.merge_mode = tiervec::MergeMode::Grow;
    }
    if flat {
        (c.graph.flat, c.graph.alpha, c.graph.pruned_degree) = (true, 1.2, 24);
    }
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
    let config = loop_config(
        std::env::var_os("TIERVEC_CHILD_GROW").is_some(),
        std::env::var_os("TIERVEC_CHILD_FLAT").is_some(),
    );
    let ix = if first == 0 {
        SqliteIndex::create(&c, "v", DIM, Metric::L2, config).unwrap()
    } else {
        SqliteIndex::open(&c, "v", config).unwrap()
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

fn check(path: &PathBuf, reported: i64, grow: bool, flat: bool) -> i64 {
    let c = open_db(path);
    let check: String = c
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(check, "ok");
    let ix = SqliteIndex::open(&c, "v", loop_config(grow, flat)).unwrap();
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
    // a segment that has grown names its image in `_tv_base`, under an id of its own once it was written anew
    let grown: bool = c
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'v_tv_base')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let image_of = if grown {
        "coalesce((SELECT img FROM v_tv_base WHERE seg = s.id), s.id)"
    } else {
        "s.id"
    };
    let images: i64 = c
        .query_row(
            &format!("SELECT count(*) FROM v_tv_seg AS s WHERE EXISTS (SELECT 1 FROM v_tv_img WHERE seg = {image_of})"),
            [],
            |r| r.get(0),
        )
        .unwrap();
    // an image that no segment names is a staged one that a kill left (`maintain` stages before it publishes): it is never read
    assert_eq!(segments as i64, images, "a segment row without an image");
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
    kill_loop(false, false);
}

#[test]
#[cfg_attr(miri, ignore = "starts a process")]
fn kills_leave_a_database_of_a_grown_graph_that_a_commit_or_nothing_host_would_hold() {
    kill_loop(true, false);
}

#[test]
#[cfg_attr(miri, ignore = "starts a process")]
fn kills_leave_a_database_of_a_flat_graph_that_a_commit_or_nothing_host_would_hold() {
    kill_loop(true, true);
}

fn kill_loop(grow: bool, flat: bool) {
    let path = std::env::temp_dir().join(format!(
        "tiervec-sqlite-crash-{}-{grow}-{flat}.db",
        std::process::id()
    ));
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
        let mut command = Command::new(&exe);
        if grow {
            command.env("TIERVEC_CHILD_GROW", "1");
        }
        if flat {
            command.env("TIERVEC_CHILD_FLAT", "1");
        }
        let mut child = command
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
        steps = check(&path, reported, grow, flat);
    }
    if grow {
        assert!(
            open_db(&path)
                .query_row("SELECT count(*) FROM v_tv_base", [], |r| r.get::<_, i64>(0))
                .unwrap()
                > 0,
            "the loop grew no graph"
        );
    }
    clean();
}

// ---- kills at each named step of a publish (slice 2) ----------------------------------------------------------------------------------
//
// The library, built with the feature `kill-points`, ends the process (SIGKILL on Unix, exit code 86 elsewhere) at a step that the variable `TIERVEC_KILL_AT` names
// (`kill_point!` in `src/sqlite.rs`). The parent makes a database with three segments and a tail, a child runs one seal or one merge and is
// killed at step k, and the parent checks that the reopened database is exactly the one before the call (the transaction was open, so
// SQLite's log undoes all of it), with the invariants of the loop above, and that the same call then runs to its end.

#[cfg(feature = "kill-points")]
mod steps {
    use super::*;
    use rusqlite::limits::Limit;

    /// a connection that limits a value to 2048 bytes, so that an image of a few KB is several parts (the parent writes, the child and the
    /// checks read with the same limit: a value longer than it cannot be read back)
    fn open_small(path: &PathBuf) -> Connection {
        let c = open_db(path);
        c.set_limit(Limit::SQLITE_LIMIT_LENGTH, 2048).unwrap();
        c
    }

    fn blob(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn put(c: &Connection, id: i64) {
        c.execute(
            "INSERT OR REPLACE INTO h (id, v) VALUES (?1, ?2)",
            rusqlite::params![id, blob(&vector(id as u64))],
        )
        .unwrap();
    }

    fn cfg(host: bool) -> Config {
        let mut c = Config::defaults();
        c.graph.sq8 = host;
        c.build_threads = 1;
        c
    }

    /// three sealed segments of 30 rows, one deleted row in the first, and ten rows in the tail
    fn setup(path: &PathBuf, host: bool) {
        let c = open_small(path);
        let ix = if host {
            c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
                .unwrap();
            SqliteIndex::create_over(&c, "v", "h", "v", DIM, Metric::L2, cfg(true)).unwrap()
        } else {
            SqliteIndex::create(&c, "v", DIM, Metric::L2, cfg(false)).unwrap()
        };
        let add = |id: i64| {
            if host {
                put(&c, id)
            } else {
                ix.add(&c, id, &vector(id as u64)).unwrap()
            }
        };
        for b in 0..3 {
            (30 * b..30 * b + 30).for_each(add);
            assert!(ix.seal(&c).unwrap());
        }
        if host {
            c.execute("DELETE FROM h WHERE id = 5", []).unwrap();
        } else {
            assert!(ix.delete(&c, 5).unwrap());
        }
        (90..100).for_each(add);
    }

    /// the child: one call of a publish, on a connection with the small value limit
    #[test]
    #[ignore = "run by the test that starts a child process"]
    fn child_publish() {
        let path = PathBuf::from(std::env::var("TIERVEC_CHILD_DB").unwrap());
        let host = std::env::var("TIERVEC_CHILD_HOST").unwrap() == "1";
        let op = std::env::var("TIERVEC_CHILD_OP").unwrap();
        let mut c = open_small(&path);
        let mut config = cfg(host);
        if op.ends_with("_insert") {
            config.merge_mode = tiervec::MergeMode::Insert;
        }
        let ix = SqliteIndex::open(&c, "v", config).unwrap();
        match op.as_str() {
            "seal" => assert!(ix.seal(&c).unwrap()),
            "seal_in_transaction" => {
                let tx = c.transaction().unwrap();
                assert!(ix.seal(&tx).unwrap());
                tx.commit().unwrap();
            }
            "merge" => assert!(ix.merge_now(&c).unwrap()),
            "merge_insert" => {
                let plan = ix.prepare_merge(&c, true).unwrap().unwrap();
                assert!(plan.inserted().is_some(), "not an insert merge");
                assert!(ix.publish_merge(&c, &plan).unwrap());
            }
            // the staged publish (issue #735): the image is written first, in small transactions, then the publish flips the metadata
            "stage_seal" => {
                let mut plan = ix.prepare_seal(&c).unwrap().unwrap();
                assert!(ix.stage_seal(&c, &mut plan).unwrap());
                assert!(ix.publish(&c, &plan).unwrap());
            }
            // the settle publish (issue #742): the marks of deleted rows become marks on the segments
            "settle" => assert!(ix.settle(&c).unwrap()),
            "stage_merge" => {
                let mut plan = ix.prepare_merge(&c, true).unwrap().unwrap();
                assert!(ix.stage_merge(&c, &mut plan).unwrap());
                assert!(ix.publish_merge(&c, &plan).unwrap());
            }
            other => panic!("{other}"),
        }
    }

    /// everything that the reopened database says about the index, and the checks that every state must pass
    fn state(path: &PathBuf, host: bool) -> String {
        let c = open_small(path);
        let ok: String = c
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ok, "ok");
        let ix = SqliteIndex::open(&c, "v", cfg(host)).unwrap();
        let segments = ix.segment_count(&c).unwrap();
        let images: i64 = c
            .query_row("SELECT count(DISTINCT seg) FROM v_tv_img", [], |r| r.get(0))
            .unwrap();
        assert_eq!(segments as i64, images, "a segment without an image");
        let parts: i64 = c
            .query_row("SELECT count(*) FROM v_tv_img", [], |r| r.get(0))
            .unwrap();
        let (version, next_seg): (i64, i64) = c
            .query_row("SELECT version, next_seg FROM v_tv_manifest", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        let mut answers = Vec::new();
        for q in 0..100u64 {
            let hits = ix
                .search(
                    &c,
                    &vector(q),
                    &SearchParams::new(5, 200),
                    &mut Scratch::new(),
                )
                .unwrap();
            assert!(hits.iter().all(|h| h.id != 5), "the deleted row 5 is a hit");
            answers.push(format!(
                "{:?}",
                hits.iter()
                    .map(|h| (h.id, h.score.to_bits()))
                    .collect::<Vec<_>>()
            ));
        }
        // the marks that hide a deleted row in every segment (host-column mode), which a settle turns into marks on the segments
        let marks0: i64 = c
            .query_row("SELECT count(*) FROM v_tv_del WHERE seg = 0", [], |r| {
                r.get(0)
            })
            .unwrap();
        let log: i64 = c
            .query_row("SELECT count(*) FROM v_tv_log", [], |r| r.get(0))
            .unwrap();
        format!(
            "len {} segments {segments} parts {parts} tail {} version {version} next_seg {next_seg} log {log} marks0 {marks0} {}",
            ix.len(&c).unwrap(),
            ix.tail_rows(&c).unwrap(),
            answers.join(";")
        )
    }

    /// kills the child at `point`: true when it died there, false when the call ended without reaching the step
    fn kill_at(path: &PathBuf, host: bool, op: &str, point: &str) -> bool {
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "steps::child_publish",
                "--ignored",
                "--nocapture",
            ])
            .env("TIERVEC_CHILD_DB", path)
            .env("TIERVEC_CHILD_HOST", if host { "1" } else { "0" })
            .env("TIERVEC_CHILD_OP", op)
            .env("TIERVEC_KILL_AT", point)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .status()
            .unwrap();
        let killed = died_at_kill_point(status);
        assert!(
            killed || status.success(),
            "{op} at {point}: the child failed: {status}"
        );
        killed
    }

    /// `kill_point!` raises SIGKILL on Unix
    #[cfg(unix)]
    fn died_at_kill_point(status: std::process::ExitStatus) -> bool {
        use std::os::unix::process::ExitStatusExt;
        status.signal() == Some(libc::SIGKILL)
    }

    /// elsewhere it exits with a code of its own, which neither a crash nor a failed test gives
    #[cfg(not(unix))]
    fn died_at_kill_point(status: std::process::ExitStatus) -> bool {
        status.code() == Some(86)
    }

    fn clean(path: &std::path::Path) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut p = path.to_path_buf().into_os_string();
            p.push(suffix);
            let _ = std::fs::remove_file(p);
        }
    }

    /// the steps of a publish that the kill covers; `image_part.N` runs on while the image has an N-th part
    fn points(op: &str, host: bool) -> Vec<String> {
        let kind = match op {
            "merge" | "merge_insert" => "merge",
            "settle" => "settle",
            _ => "seal",
        };
        let fixed: &[&str] = match kind {
            "merge" => &[
                "bumped",
                "inputs_removed",
                "segment_row.0",
                "rows_moved",
                "marks_settled",
                "end",
            ],
            "settle" => &["end"],
            // host-column mode only: the point is not on the path of an index over its own vectors
            _ => &["bumped", "segment_row", "marks_settled", "end"],
        };
        let mut v: Vec<String> = fixed
            .iter()
            .filter(|p| host || **p != "marks_settled")
            .map(|p| format!("{kind}.{p}"))
            .collect();
        v.extend((0..4).map(|k| format!("{kind}.image_part.{k}")));
        v
    }

    #[test]
    #[cfg_attr(miri, ignore = "starts a process")]
    fn a_kill_at_each_step_of_a_publish_leaves_the_state_before_the_call() {
        let mut covered = Vec::new();
        for host in [false, true] {
            for op in ["seal", "seal_in_transaction", "merge", "merge_insert"] {
                let path = std::env::temp_dir().join(format!(
                    "tiervec-sqlite-steps-{}-{host}-{op}.db",
                    std::process::id()
                ));
                clean(&path);
                setup(&path, host);
                let before = state(&path, host);
                let mut killed = 0;
                for point in points(op, host) {
                    let reached = kill_at(&path, host, op, &point);
                    if !point.contains("image_part") {
                        assert!(reached, "{op} (host {host}) never reached {point}");
                    }
                    if reached {
                        killed += 1;
                        covered.push(format!("{op}/host={host}/{point}"));
                    }
                    assert_eq!(
                        state(&path, host),
                        before,
                        "{op} (host {host}) killed at {point}"
                    );
                }
                assert!(killed >= 6, "{op}: only {killed} steps reached");
                // a call that runs to its end changes the state, and the next kill-free call leaves a database that passes the same checks
                assert!(!kill_at(&path, host, op, "none"));
                assert_ne!(state(&path, host), before, "{op} (host {host})");
                clean(&path);
            }
        }
        // a kill inside an image of several parts, in both calls
        assert!(covered.iter().any(|p| p.contains("seal.image_part.1")));
        assert!(covered.iter().any(|p| p.contains("merge.image_part.1")));
        println!("steps covered: {}", covered.join(" "));
    }

    /// a kill inside a settle (issue #742) leaves the state before the call; a settle that runs to its end changes the marks and nothing a
    /// search returns
    #[test]
    #[cfg_attr(miri, ignore = "starts a process")]
    fn a_kill_in_a_settle_leaves_the_state_before_the_call() {
        let path =
            std::env::temp_dir().join(format!("tiervec-sqlite-settle-{}.db", std::process::id()));
        clean(&path);
        setup(&path, true);
        // two changes of one tail row: the settle also removes the log entries that a later one supersedes
        {
            let c = open_small(&path);
            put(&c, 200);
            c.execute("UPDATE h SET v = ?1 WHERE id = 200", [blob(&vector(201))])
                .unwrap();
        }
        let before = state(&path, true);
        let point = "settle.end";
        assert!(kill_at(&path, true, "settle", point), "{point} not reached");
        assert_eq!(state(&path, true), before, "killed at {point}");
        assert!(!kill_at(&path, true, "settle", "none"));
        let after = state(&path, true);
        assert_ne!(after, before);
        // the mark of the deleted row went (that of the updated row stays), and so did the superseded entries of the log
        assert!(before.contains("marks0 2"), "{before}");
        assert!(after.contains("marks0 1"), "{after}");
        let log = |s: &str| {
            let rest = s.split_once(" log ").unwrap().1;
            rest.split_once(' ').unwrap().0.parse::<i64>().unwrap()
        };
        assert!(log(&after) < log(&before), "{after}");
        // answers are the same bits as before
        let strip = |s: &str| {
            s.split_once("marks0 ")
                .unwrap()
                .1
                .split_once(' ')
                .unwrap()
                .1
                .to_string()
        };
        assert_eq!(strip(&after), strip(&before));
        clean(&path);
    }

    /// what a reader of the reopened database sees of the index (not the rows that no segment names): `state` without the part and id counters
    fn visible(path: &PathBuf, host: bool) -> String {
        let c = open_small(path);
        let ok: String = c
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ok, "ok");
        let ix = SqliteIndex::open(&c, "v", cfg(host)).unwrap();
        let segments = ix.segment_count(&c).unwrap();
        // every segment has its whole image, and no part of a segment is missing: the parts of a named segment count from 0 without a gap
        let named: i64 = c
            .query_row(
                "SELECT count(DISTINCT seg) FROM v_tv_img WHERE seg IN (SELECT id FROM v_tv_seg)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(segments as i64, named, "a segment without an image");
        let gaps: i64 = c
            .query_row(
                "SELECT count(*) FROM (SELECT seg FROM v_tv_img GROUP BY seg HAVING max(part) + 1 <> count(*))",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(gaps, 0, "an image with a missing part");
        let mut answers = Vec::new();
        for q in 0..100u64 {
            let hits = ix
                .search(
                    &c,
                    &vector(q),
                    &SearchParams::new(5, 200),
                    &mut Scratch::new(),
                )
                .unwrap();
            answers.push(format!(
                "{:?}",
                hits.iter()
                    .map(|h| (h.id, h.score.to_bits()))
                    .collect::<Vec<_>>()
            ));
        }
        format!(
            "len {} segments {segments} tail {} {}",
            ix.len(&c).unwrap(),
            ix.tail_rows(&c).unwrap(),
            answers.join(";")
        )
    }

    /// the rows of images that no segment names
    fn unnamed(path: &PathBuf) -> i64 {
        open_small(path)
            .query_row(
                "SELECT count(*) FROM v_tv_img WHERE seg NOT IN (SELECT id FROM v_tv_seg)",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// a kill after the commit of a merge and before the cleanup of its input images (issue #745): the merge is published and correct,
    /// the images of the inputs are rows that no segment names, and the next staging deletes them
    #[test]
    #[cfg_attr(miri, ignore = "starts a process")]
    fn a_kill_between_the_merge_and_the_cleanup_of_its_images_leaves_a_correct_index() {
        for host in [false, true] {
            for op in ["merge", "stage_merge"] {
                let path = std::env::temp_dir().join(format!(
                    "tiervec-sqlite-cleanup-{}-{host}-{op}.db",
                    std::process::id()
                ));
                clean(&path);
                setup(&path, host);
                let before = visible(&path, host);
                assert!(
                    kill_at(&path, host, op, "merge.published"),
                    "{op} (host {host}) never reached the point"
                );
                let killed = visible(&path, host);
                assert_ne!(killed, before, "the merge was committed");
                assert!(unnamed(&path) > 0, "{op} (host {host}): no image left");
                // the same call without a kill gives the same answers
                let twin = std::env::temp_dir().join(format!(
                    "tiervec-sqlite-cleanup-twin-{}-{host}-{op}.db",
                    std::process::id()
                ));
                clean(&twin);
                setup(&twin, host);
                assert!(!kill_at(&twin, host, op, "none"));
                assert_eq!(visible(&twin, host), killed, "{op} (host {host})");
                assert_eq!(unnamed(&twin), 0);
                // the next staging deletes what the kill left
                assert!(!kill_at(&path, host, "stage_seal", "none"));
                assert_eq!(unnamed(&path), 0, "{op} (host {host}): rows left behind");
                clean(&path);
                clean(&twin);
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "starts a process")]
    fn a_kill_between_the_staging_and_the_publish_leaves_unnamed_rows_and_no_visible_change() {
        let mut leftovers = 0;
        for host in [false, true] {
            for op in ["stage_seal", "stage_merge"] {
                let path = std::env::temp_dir().join(format!(
                    "tiervec-sqlite-stage-{}-{host}-{op}.db",
                    std::process::id()
                ));
                clean(&path);
                setup(&path, host);
                let before = visible(&path, host);
                assert_eq!(unnamed(&path), 0);
                let kind = if op == "stage_merge" { "merge" } else { "seal" };
                let mut points: Vec<String> = ["stage.reserved", "stage.done"]
                    .iter()
                    .map(|p| p.to_string())
                    .collect();
                points.extend((0..4).map(|k| format!("stage.image_part.{k}")));
                // the publish itself, after a complete staging: the kill leaves the staged rows and the old state
                points.push(format!("{kind}.bumped"));
                points.push(format!(
                    "{kind}.segment_row{}",
                    if kind == "merge" { ".0" } else { "" }
                ));
                let mut reached_any = 0;
                for point in points {
                    let reached = kill_at(&path, host, op, &point);
                    if !point.contains("image_part") {
                        assert!(reached, "{op} (host {host}) never reached {point}");
                    }
                    if reached {
                        reached_any += 1;
                        if point != "stage.reserved" {
                            leftovers += 1;
                            assert!(unnamed(&path) > 0, "{op} killed at {point}: no staged rows");
                        }
                    }
                    assert_eq!(
                        visible(&path, host),
                        before,
                        "{op} (host {host}) killed at {point}"
                    );
                }
                assert!(reached_any >= 4);
                // the call that runs to its end publishes, and deletes the rows that the kills left (their ids are below the new segment)
                assert!(!kill_at(&path, host, op, "none"));
                assert_ne!(visible(&path, host), before, "{op} (host {host})");
                assert_eq!(unnamed(&path), 0, "{op} (host {host}): rows left behind");
                clean(&path);
            }
        }
        assert!(leftovers > 0);
    }
}
