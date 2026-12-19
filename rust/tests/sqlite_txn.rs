//! The SQLite adapter and the transaction that a call opens (issue #499, slice 2 of `docs/SQLITE-ADAPTER-DESIGN.md`). Run with
//! `--features sqlite-bundled`.
//!
//! Two things: a publish on an idle connection in WAL mode must not fail with `SQLITE_BUSY_SNAPSHOT` when another connection commits
//! between its first read and its first write (departure 2 of the design page), and a rollback of the host's transaction must leave the
//! index exactly as it was before the `BEGIN` (the matrix at the end).
#![cfg(feature = "sqlite-bundled")]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::Connection;
use rusqlite::hooks::{AuthAction, Authorization};
use tiervec::{Config, Metric, Scratch, SearchParams, SqliteIndex};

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

/// a database file that is removed when the test ends
struct Db(PathBuf);

impl Db {
    fn new(name: &str) -> Db {
        let db = Db(std::env::temp_dir().join(format!(
            "tiervec-sqlite-txn-{}-{name}.db",
            std::process::id()
        )));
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
        c
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        self.remove_files();
    }
}

/// The two-connection race of departure 2, made deterministic: the authorizer of connection A runs when A prepares the statement that is
/// its first write (the manifest bump of `publish`), which is after A's first read took its snapshot and before A's write. There a
/// second connection B tries to commit a write.
///
/// SQLite rule (https://www.sqlite.org/isolation.html, "SQLITE_BUSY_SNAPSHOT"): in WAL mode a read transaction that is upgraded to a
/// write transaction fails with SQLITE_BUSY_SNAPSHOT when another connection has written since the read began, and the busy handler is
/// not called for it. So a publish that begins deferred fails here when B's write got in, and a publish that begins with BEGIN IMMEDIATE
/// holds the write lock from the start, so B's write is the one that waits (it gets SQLITE_BUSY at once, B has no busy timeout).
fn publish_with_a_writer_in_between(plan_is_stale: bool) -> (Result<bool, String>, bool) {
    let db = Db::new(if plan_is_stale { "stale" } else { "fresh" });
    let mut a = db.open();
    let ix = SqliteIndex::create(&a, "v", DIM, Metric::L2, Config::defaults()).unwrap();
    for i in 0..30 {
        ix.add(&a, i, &vector(i as u64)).unwrap();
    }
    let plan = ix.prepare_seal(&a).unwrap().unwrap();
    if plan_is_stale {
        // another publish came first, on another connection: the plan is stale before the race begins
        let b = db.open();
        let ixb = SqliteIndex::open(&b, "v", Config::defaults()).unwrap();
        assert!(ixb.seal(&b).unwrap());
    }
    let b_committed = Arc::new(AtomicBool::new(false));
    let path = db.0.clone();
    let seen = b_committed.clone();
    let mut fired = false;
    a.authorizer(Some(move |ctx: rusqlite::hooks::AuthContext<'_>| {
        if let AuthAction::Update { table_name, .. } = ctx.action
            && table_name == "v_tv_manifest"
            && !fired
        {
            {
                fired = true;
                let b = Connection::open(&path).unwrap();
                // B has no busy timeout: a write lock that A holds is an error here, at once
                b.busy_timeout(std::time::Duration::ZERO).unwrap();
                let wrote = b
                    .execute_batch(
                        "CREATE TABLE IF NOT EXISTS other(x); INSERT INTO other VALUES (1)",
                    )
                    .is_ok();
                seen.store(wrote, Ordering::SeqCst);
            }
        }
        Authorization::Allow
    }))
    .unwrap();
    let result = ix.publish(&a, &plan).map_err(|e| e.to_string());
    a.authorizer(None::<fn(rusqlite::hooks::AuthContext<'_>) -> Authorization>)
        .unwrap();
    (result, b_committed.load(Ordering::SeqCst))
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_publish_on_an_idle_wal_connection_is_not_a_busy_snapshot_error() {
    let (result, b_committed) = publish_with_a_writer_in_between(false);
    // whichever of the two writers got the lock first, the publish answers with a bool and not with SQLITE_BUSY_SNAPSHOT
    assert_eq!(
        result,
        Ok(true),
        "a plan that is still current is published (B committed in between: {b_committed})"
    );
    assert!(
        !b_committed,
        "the publish holds the write lock from its first statement, so B had to wait"
    );
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_stale_plan_on_an_idle_wal_connection_is_refused_not_an_error() {
    let (result, _) = publish_with_a_writer_in_between(true);
    assert_eq!(result, Ok(false), "a stale plan means prepare again");
}

// ---- the rollback matrix --------------------------------------------------------------------------------------------------------------

fn blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn cfg(host: bool) -> Config {
    let mut c = Config::defaults();
    c.graph.sq8 = host;
    c.build_threads = 1;
    c
}

/// what a caller can see of the index: the live count, the tail, the segments, the manifest version, and the hits of fifty queries
fn answers(ix: &SqliteIndex, c: &Connection) -> String {
    let (version, next_seg): (i64, i64) = c
        .query_row("SELECT version, next_seg FROM v_tv_manifest", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    let hits: Vec<String> = (0..50u64)
        .map(|q| {
            let h = ix
                .search(
                    c,
                    &vector(q),
                    &SearchParams::new(5, 100),
                    &mut Scratch::new(),
                )
                .unwrap();
            format!(
                "{:?}",
                h.iter()
                    .map(|h| (h.id, h.score.to_bits()))
                    .collect::<Vec<_>>()
            )
        })
        .collect();
    format!(
        "len {} tail {} segments {} version {version} next_seg {next_seg} {}",
        ix.len(c).unwrap(),
        ix.tail_rows(c).unwrap(),
        ix.segment_count(c).unwrap(),
        hits.join(";")
    )
}

/// One transaction of the host: `BEGIN`, the listed adapter calls (or, in host-column mode, the host's own statements), `ROLLBACK`.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_host_rollback_after_each_kind_of_call_restores_the_index() {
    let kinds: [(&str, &[&str]); 5] = [
        ("add", &["add"]),
        ("delete", &["delete"]),
        ("seal", &["seal"]),
        ("add, delete, seal", &["add", "delete", "seal"]),
        ("replace, seal, delete", &["replace", "seal", "delete"]),
    ];
    for host in [false, true] {
        for begin in ["BEGIN", "BEGIN IMMEDIATE"] {
            for (label, calls) in kinds {
                let db = Db::new(&format!("matrix-{host}-{}", label.len()));
                let c = db.open();
                let ix = if host {
                    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
                        .unwrap();
                    SqliteIndex::create_over(&c, "v", "h", "v", DIM, Metric::L2, cfg(true)).unwrap()
                } else {
                    SqliteIndex::create(&c, "v", DIM, Metric::L2, cfg(false)).unwrap()
                };
                let put = |id: i64, seed: u64| {
                    if host {
                        c.execute(
                            "INSERT OR REPLACE INTO h (id, v) VALUES (?1, ?2)",
                            rusqlite::params![id, blob(&vector(seed))],
                        )
                        .unwrap();
                    } else {
                        ix.add(&c, id, &vector(seed)).unwrap();
                    }
                };
                let remove = |id: i64| {
                    if host {
                        c.execute("DELETE FROM h WHERE id = ?1", [id]).unwrap();
                    } else {
                        assert!(ix.delete(&c, id).unwrap());
                    }
                };
                // a committed state with one segment and a tail
                (0..40).for_each(|i| put(i, i as u64));
                assert!(ix.seal(&c).unwrap());
                (40..50).for_each(|i| put(i, i as u64));
                remove(3);
                let before = answers(&ix, &c);

                c.execute_batch(begin).unwrap();
                for call in calls {
                    match *call {
                        "add" => (50..60).for_each(|i| put(i, i as u64)),
                        "replace" => (0..10).for_each(|i| put(i, 900 + i as u64)),
                        "delete" => (10..15).for_each(&remove),
                        "seal" => {
                            assert!(ix.seal(&c).unwrap(), "{label}: a seal in the transaction")
                        }
                        _ => unreachable!(),
                    }
                }
                assert_ne!(
                    answers(&ix, &c),
                    before,
                    "{label}: the transaction changed what it sees"
                );
                c.execute_batch("ROLLBACK").unwrap();
                assert_eq!(
                    answers(&ix, &c),
                    before,
                    "{label} (host {host}, {begin}): after the rollback"
                );
                // the handle that did the work and a handle of a fresh connection agree, and so does a reopen of the file
                let other = db.open();
                let again = SqliteIndex::open(&other, "v", cfg(host)).unwrap();
                assert_eq!(
                    answers(&again, &other),
                    before,
                    "{label}: a second connection"
                );
                drop((other, again));
                drop(c);
                let c = db.open();
                let ix = SqliteIndex::open(&c, "v", cfg(host)).unwrap();
                assert_eq!(answers(&ix, &c), before, "{label}: after a reopen");
            }
        }
    }
}
