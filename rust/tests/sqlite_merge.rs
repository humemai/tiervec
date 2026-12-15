//! Merge and maintenance of the SQLite adapter (issue #499): segments are merged inside the host's database, in both modes (the index
//! keeps its own vectors, or reads the host column). Run with `--features sqlite-bundled`.
//!
//! What is checked: a merge keeps the answers and drops the hidden rows, a rolled back merge changes nothing, a plan is refused when its
//! inputs are gone, a write between the plan and the publish is not lost, a merge needs a connection outside a transaction, and
//! `maintain` seals and merges by the settings.
#![cfg(feature = "sqlite")]

use std::collections::BTreeMap;

use rusqlite::Connection;
use tiervec::{Config, Hit, Metric, Scratch, SearchParams, SqliteIndex};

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
    // the count rule only: three segments are one too many
    cfg.merge_trigger_ratio = 0.0;
    cfg.max_segments = 2;
    cfg.merge_fan = 2;
    cfg
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    Own,
    Host,
}

/// an index in one of the two modes, with the rows that it should hold
struct World {
    mode: Mode,
    conn: Connection,
    ix: SqliteIndex,
    live: BTreeMap<i64, Vec<f32>>,
}

impl World {
    fn new(mode: Mode, cfg: Config) -> World {
        let conn = Connection::open_in_memory().unwrap();
        let ix = match mode {
            Mode::Own => SqliteIndex::create(&conn, "x", DIM, Metric::L2, cfg).unwrap(),
            Mode::Host => {
                conn.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
                    .unwrap();
                SqliteIndex::create_over(&conn, "x", "h", "v", DIM, Metric::L2, cfg).unwrap()
            }
        };
        World {
            mode,
            conn,
            ix,
            live: BTreeMap::new(),
        }
    }

    fn put(&mut self, id: i64, v: Vec<f32>) {
        match self.mode {
            Mode::Own => self.ix.add(&self.conn, id, &v).unwrap(),
            Mode::Host => {
                self.conn
                    .execute(
                        "INSERT OR REPLACE INTO h (id, v) VALUES (?1, ?2)",
                        rusqlite::params![id, blob(&v)],
                    )
                    .unwrap();
            }
        }
        self.live.insert(id, v);
    }

    fn remove(&mut self, id: i64) {
        match self.mode {
            Mode::Own => assert!(self.ix.delete(&self.conn, id).unwrap()),
            Mode::Host => {
                self.conn
                    .execute("DELETE FROM h WHERE id = ?1", [id])
                    .unwrap();
            }
        }
        assert!(self.live.remove(&id).is_some());
    }

    /// `rows` ids from `from`, then a seal
    fn batch(&mut self, from: i64, rows: i64) {
        for id in from..from + rows {
            self.put(id, vector(id as u64));
        }
        assert!(self.ix.seal(&self.conn).unwrap());
    }

    fn hits(&self, q: &[f32], k: usize) -> Vec<Hit> {
        // a beam as wide as the index: the answer is the exact one
        self.ix
            .search(
                &self.conn,
                q,
                &SearchParams::new(k, 400),
                &mut Scratch::new(),
            )
            .unwrap()
    }

    fn truth(&self, q: &[f32], k: usize) -> Vec<i64> {
        let mut s: Vec<(f32, i64)> = self
            .live
            .iter()
            .map(|(id, v)| {
                (
                    v.iter().zip(q).map(|(a, b)| (a - b) * (a - b)).sum::<f32>(),
                    *id,
                )
            })
            .collect();
        s.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        s.into_iter().take(k).map(|x| x.1).collect()
    }

    /// the recall of 30 queries against the exact answer of `live`
    fn recall(&self) -> f64 {
        let (mut found, mut all) = (0usize, 0usize);
        for q in 0..30u64 {
            let q = vector(50_000 + q);
            let truth = self.truth(&q, 10);
            let hits = self.hits(&q, 10);
            found += hits.iter().filter(|h| truth.contains(&h.id)).count();
            all += truth.len();
        }
        found as f64 / all as f64
    }

    /// `(id, n)` of each stored segment
    fn segments(&self) -> Vec<(i64, i64)> {
        let mut st = self
            .conn
            .prepare("SELECT id, n FROM x_tv_seg ORDER BY id")
            .unwrap();
        st.query_map([], |r| Ok((r.get(0).unwrap(), r.get(1).unwrap())))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn marks(&self) -> i64 {
        self.conn
            .query_row("SELECT count(*) FROM x_tv_del WHERE seg > 0", [], |r| {
                r.get(0)
            })
            .unwrap()
    }
}

const MODES: [Mode; 2] = [Mode::Own, Mode::Host];

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_merge_keeps_the_answers_and_drops_the_hidden_rows() {
    for mode in MODES {
        let mut w = World::new(mode, config());
        w.batch(0, 300);
        w.batch(300, 300);
        w.batch(600, 300);
        // an update of a sealed row, deletes in two segments, and a row in the tail
        w.put(5, vector(9_000));
        for id in [7, 8, 9, 310, 311, 650] {
            w.remove(id);
        }
        w.put(1000, vector(1000));
        assert_eq!(w.segments().len(), 3);
        let before = w.recall();
        assert!(before >= 0.99, "{mode:?}: recall before {before}");
        assert!(w.ix.merge(&w.conn).unwrap(), "{mode:?}: a merge is due");
        let segs = w.segments();
        assert!(segs.len() < 3, "{mode:?}: {segs:?}");
        // the picked segments hold no hidden row any more
        let held: i64 = segs.iter().map(|s| s.1).sum();
        assert!(
            held < 900,
            "{mode:?}: {held} rows held, the hidden ones are dropped"
        );
        let after = w.recall();
        assert!(after >= 0.99, "{mode:?}: recall after {after}");
        // a forced merge folds the rest, and every id is still found
        while w.ix.merge_now(&w.conn).unwrap() {}
        assert_eq!(w.segments().len(), 1, "{mode:?}");
        assert_eq!(
            w.marks(),
            0,
            "{mode:?}: no mark of a merged segment is left"
        );
        assert_eq!(
            w.segments()[0].1 as usize,
            w.live.len() - 2,
            "{mode:?}: all rows but the two in the tail"
        );
        let q = vector(5);
        assert_eq!(w.hits(&q, 1)[0].id, w.truth(&q, 1)[0], "{mode:?}");
        assert!(w.recall() >= 0.99, "{mode:?}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_merge_of_a_segment_that_is_entirely_hidden_publishes_no_image() {
    for mode in MODES {
        let mut w = World::new(mode, config());
        w.batch(0, 100);
        w.batch(100, 100);
        for id in 0..100 {
            w.remove(id);
        }
        let survivor = w.segments()[1];
        // the due merge: the dead rule takes the hidden segment alone, and there is nothing to build
        let plan = w.ix.prepare_merge(&w.conn, false).unwrap().unwrap();
        assert_eq!(
            (plan.inputs(), plan.rows(), plan.outputs()),
            (1, 0, 0),
            "{mode:?}"
        );
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap(), "{mode:?}");
        assert_eq!(
            w.segments(),
            vec![survivor],
            "{mode:?}: the other segment keeps its id"
        );
        assert_eq!(w.marks(), 0, "{mode:?}");
        assert!(w.recall() >= 0.99, "{mode:?}");
        // and again: nothing is due
        assert!(!w.ix.merge(&w.conn).unwrap(), "{mode:?}");
        assert!(!w.ix.merge_now(&w.conn).unwrap(), "{mode:?}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_rolled_back_publish_of_a_merge_changes_nothing() {
    for mode in MODES {
        let mut w = World::new(mode, config());
        w.batch(0, 200);
        w.batch(200, 200);
        w.batch(400, 200);
        let plan = w.ix.prepare_merge(&w.conn, false).unwrap().unwrap();
        assert!(plan.inputs() >= 2 && plan.rows() > 0);
        let segments = w.segments();
        w.conn.execute_batch("BEGIN").unwrap();
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap());
        assert_ne!(
            w.segments(),
            segments,
            "{mode:?}: the transaction sees its merge"
        );
        w.conn.execute_batch("ROLLBACK").unwrap();
        assert_eq!(w.segments(), segments, "{mode:?}");
        assert!(w.recall() >= 0.99, "{mode:?}");
        // the same plan still publishes
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap(), "{mode:?}");
        assert!(w.recall() >= 0.99, "{mode:?}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_plan_is_refused_when_its_inputs_are_gone() {
    for mode in MODES {
        let mut w = World::new(mode, config());
        w.batch(0, 100);
        w.batch(100, 100);
        w.batch(200, 100);
        let plan = w.ix.prepare_merge(&w.conn, false).unwrap().unwrap();
        let again = w.ix.prepare_merge(&w.conn, false).unwrap().unwrap();
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap());
        let segments = w.segments();
        assert!(!w.ix.publish_merge(&w.conn, &again).unwrap(), "{mode:?}");
        assert_eq!(w.segments(), segments, "{mode:?}");
        // a plan of an index that was dropped and made again is not published into it
        SqliteIndex::drop_index(&w.conn, "x").unwrap();
        let Mode::Own = mode else { continue };
        let fresh = SqliteIndex::create(&w.conn, "x", DIM, Metric::L2, config()).unwrap();
        assert!(fresh.publish_merge(&w.conn, &again).is_err());
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_write_between_the_plan_and_the_publish_is_not_lost() {
    for mode in MODES {
        let mut w = World::new(mode, config());
        w.batch(0, 200);
        w.batch(200, 200);
        w.batch(400, 200);
        let plan = w.ix.prepare_merge(&w.conn, false).unwrap().unwrap();
        // the two newest segments are the inputs; after the plan read its rows: a delete, an update, and a delete and re-insert of sealed rows
        let victim = *w.live.keys().nth(250).unwrap();
        let moved = *w.live.keys().nth(260).unwrap();
        let again = *w.live.keys().nth(270).unwrap();
        w.remove(victim);
        w.put(moved, vector(77_000));
        w.remove(again);
        w.put(again, vector(78_000));
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap(), "{mode:?}");
        let ids: Vec<i64> = [victim, moved, again].to_vec();
        for id in ids {
            let q = w
                .live
                .get(&id)
                .cloned()
                .unwrap_or_else(|| vector(id as u64));
            let hits = w.hits(&q, 3);
            match w.live.get(&id) {
                None => assert!(hits.iter().all(|h| h.id != id), "{mode:?}: {id} is deleted"),
                Some(_) => {
                    assert_eq!(hits[0].id, id, "{mode:?}: {id}");
                    assert_eq!(hits[0].score, 0.0, "{mode:?}: {id} is the new vector");
                }
            }
        }
        // the old vector of an updated row is gone
        assert!(
            w.hits(&vector(moved as u64), 3)
                .iter()
                .all(|h| h.score != 0.0 || h.id != moved)
        );
        assert!(w.recall() >= 0.99, "{mode:?}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_plan_is_built_from_committed_state_only() {
    for mode in MODES {
        let mut w = World::new(mode, config());
        w.batch(0, 100);
        w.batch(100, 100);
        w.batch(200, 100);
        w.conn.execute_batch("BEGIN").unwrap();
        let e = w.ix.prepare_merge(&w.conn, false).err().unwrap();
        assert!(e.to_string().contains("outside a transaction"), "{e}");
        w.conn.execute_batch("ROLLBACK").unwrap();
        assert!(w.ix.prepare_merge(&w.conn, false).unwrap().is_some());
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn maintain_seals_the_tail_and_merges_by_the_settings() {
    for mode in MODES {
        let mut cfg = config();
        cfg.tail_limit = 150;
        let mut w = World::new(mode, cfg);
        let mut next = 0;
        let mut sealed = 0;
        for _ in 0..8 {
            for id in next..next + 100 {
                w.put(id, vector(id as u64));
            }
            next += 100;
            let m = w.ix.maintain(&w.conn).unwrap();
            sealed += m.sealed;
            // the count rule holds after every call
            assert!(w.segments().len() <= 2, "{mode:?}: {:?}", w.segments());
        }
        assert!(sealed >= 3, "{mode:?}: {sealed} seals");
        assert!(w.recall() >= 0.99, "{mode:?}");
        // below the limit nothing is sealed
        w.put(5000, vector(5000));
        assert_eq!(w.ix.maintain(&w.conn).unwrap().sealed, 0, "{mode:?}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_seal_between_the_plan_and_the_publish_does_not_stale_the_merge_or_bring_back_a_copy() {
    for mode in MODES {
        let mut w = World::new(mode, config());
        w.batch(0, 200);
        w.batch(200, 200);
        w.batch(400, 200);
        let plan = w.ix.prepare_merge(&w.conn, false).unwrap().unwrap();
        // a row of an input is updated and a new row comes in; the seal publishes both (the update leaves the input's copy hidden)
        w.put(250, vector(90_000));
        w.put(2000, vector(2000));
        assert!(w.ix.seal(&w.conn).unwrap());
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap(), "{mode:?}");
        let hits = w.hits(&vector(90_000), 3);
        assert_eq!((hits[0].id, hits[0].score), (250, 0.0), "{mode:?}");
        // the old vector of 250 is nowhere: the best hit for it is another row
        let old = w.hits(&vector(250), 1);
        assert!(old[0].id != 250 || old[0].score != 0.0, "{mode:?}");
        assert!(w.recall() >= 0.99, "{mode:?}");
        assert_eq!(w.hits(&vector(2000), 1)[0].id, 2000, "{mode:?}");
    }
}

fn capped(cap: u32) -> Config {
    let mut cfg = config();
    cfg.max_segment_rows = cap;
    cfg
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_forced_merge_that_needs_several_capped_segments_builds_them_all() {
    for mode in MODES {
        let mut w = World::new(mode, capped(10));
        w.batch(0, 4);
        w.batch(4, 7);
        w.batch(11, 7);
        let plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
        assert_eq!(
            (plan.inputs(), plan.outputs(), plan.rows()),
            (3, 2, 18),
            "{mode:?}"
        );
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap(), "{mode:?}");
        let sizes: Vec<i64> = w.segments().iter().map(|s| s.1).collect();
        assert_eq!(sizes, vec![9, 9], "{mode:?}: at most the cap, balanced");
        assert!(w.recall() >= 0.99, "{mode:?}");
        // nothing more to gain
        assert!(!w.ix.merge_now(&w.conn).unwrap(), "{mode:?}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_forced_merge_compacts_a_fitting_segment_behind_a_clean_small_one() {
    for mode in MODES {
        let mut w = World::new(mode, capped(100));
        w.batch(0, 40);
        w.batch(40, 80);
        for id in 40..50 {
            w.remove(id);
        }
        // the segment of 70 live rows and 10 hidden ones fits with the clean one of 40 only as 110 rows: two outputs, and the hidden rows go
        assert!(w.ix.merge_now(&w.conn).unwrap(), "{mode:?}");
        let held: i64 = w.segments().iter().map(|s| s.1).sum();
        assert_eq!(held, 110, "{mode:?}: the hidden rows are dropped");
        assert_eq!(w.marks(), 0, "{mode:?}");
        assert!(w.recall() >= 0.99, "{mode:?}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_handle_of_a_dropped_index_does_not_merge_into_the_one_made_again() {
    // the old handle has the dimension of the first index: its reads would skip every row of the new one
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let old = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    SqliteIndex::drop_index(&c, "x").unwrap();
    c.execute("DELETE FROM h", []).unwrap();
    let fresh = SqliteIndex::create_over(&c, "x", "h", "v", 8, Metric::L2, config()).unwrap();
    for batch in 0..2 {
        for id in batch * 50..batch * 50 + 50 {
            let v: Vec<f32> = vector(id as u64)[..8].to_vec();
            c.execute(
                "INSERT INTO h (id, v) VALUES (?1, ?2)",
                rusqlite::params![id, blob(&v)],
            )
            .unwrap();
        }
        assert!(fresh.seal(&c).unwrap());
    }
    let segments = || -> Vec<(i64, i64)> {
        let mut st = c.prepare("SELECT id, n FROM x_tv_seg ORDER BY id").unwrap();
        st.query_map([], |r| Ok((r.get(0).unwrap(), r.get(1).unwrap())))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let before = segments();
    assert_eq!(before.len(), 2);
    assert!(old.prepare_merge(&c, true).is_err());
    assert!(old.merge_now(&c).is_err());
    assert!(old.maintain(&c).is_err());
    assert_eq!(segments(), before);
    // a plan of the new handle is not published through the old one either
    let plan = fresh.prepare_merge(&c, true).unwrap().unwrap();
    assert!(old.publish_merge(&c, &plan).is_err());
    assert_eq!(segments(), before);
    assert!(fresh.publish_merge(&c, &plan).unwrap());
    // own vectors, the same
    let own_old = SqliteIndex::create(&c, "y", DIM, Metric::L2, config()).unwrap();
    SqliteIndex::drop_index(&c, "y").unwrap();
    let own = SqliteIndex::create(&c, "y", 8, Metric::L2, config()).unwrap();
    for batch in 0..2 {
        for id in batch * 50..batch * 50 + 50 {
            own.add(&c, id, &vector(id as u64)[..8]).unwrap();
        }
        assert!(own.seal(&c).unwrap());
    }
    let own_before: i64 = c
        .query_row("SELECT count(*) FROM y_tv_seg", [], |r| r.get(0))
        .unwrap();
    assert!(own_old.merge_now(&c).is_err());
    let plan = own.prepare_merge(&c, true).unwrap().unwrap();
    assert!(own_old.publish_merge(&c, &plan).is_err());
    let after: i64 = c
        .query_row("SELECT count(*) FROM y_tv_seg", [], |r| r.get(0))
        .unwrap();
    assert_eq!(after, own_before);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn another_connection_to_the_same_index_merges_through_its_own_handle() {
    let path = std::env::temp_dir().join(format!("tiervec-merge-{}.db", std::process::id()));
    let files = |p: &std::path::Path| {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut f = p.to_path_buf().into_os_string();
            f.push(suffix);
            let _ = std::fs::remove_file(f);
        }
    };
    files(&path);
    {
        let a = Connection::open(&path).unwrap();
        a.pragma_update(None, "journal_mode", "WAL").unwrap();
        let ix = SqliteIndex::create(&a, "x", DIM, Metric::L2, config()).unwrap();
        for batch in 0..3i64 {
            for id in batch * 60..batch * 60 + 60 {
                ix.add(&a, id, &vector(id as u64)).unwrap();
            }
            assert!(ix.seal(&a).unwrap());
        }
        let b = Connection::open(&path).unwrap();
        let other = SqliteIndex::open(&b, "x", config()).unwrap();
        assert!(other.merge(&b).unwrap());
        let n: i64 = a
            .query_row("SELECT count(*) FROM x_tv_seg", [], |r| r.get(0))
            .unwrap();
        assert!(n < 3);
        // the first handle still answers, and may merge
        let hits = ix
            .search(
                &a,
                &vector(7),
                &SearchParams::new(1, 100),
                &mut Scratch::new(),
            )
            .unwrap();
        assert_eq!(hits[0].id, 7);
        let _ = ix.merge_now(&a).unwrap();
    }
    files(&path);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_refused_publish_leaves_nothing_of_its_swap() {
    let mut w = World::new(Mode::Own, config());
    w.batch(0, 100);
    w.batch(100, 100);
    w.batch(200, 100);
    let before = w.segments();
    let vec_segs = |w: &World| -> Vec<(i64, i64)> {
        let mut st = w
            .conn
            .prepare("SELECT id, seg FROM x_tv_vec ORDER BY id")
            .unwrap();
        st.query_map([], |r| Ok((r.get(0).unwrap(), r.get(1).unwrap())))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let vecs = vec_segs(&w);
    let manifest = |w: &World| -> (i64, i64) {
        w.conn
            .query_row("SELECT version, next_seg FROM x_tv_manifest", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap()
    };
    let manifest_before = manifest(&w);
    let plan = w.ix.prepare_merge(&w.conn, false).unwrap().unwrap();
    // a host that denies the reassignment of the vectors: the publish finds live vectors on its inputs and refuses
    w.conn
        .execute_batch(
            "CREATE TRIGGER block BEFORE UPDATE ON x_tv_vec BEGIN SELECT RAISE(IGNORE); END",
        )
        .unwrap();
    assert!(!w.ix.publish_merge(&w.conn, &plan).unwrap());
    assert_eq!(w.segments(), before, "the segments are as before");
    assert_eq!(vec_segs(&w), vecs);
    let marks: i64 = w
        .conn
        .query_row("SELECT count(*) FROM x_tv_del", [], |r| r.get(0))
        .unwrap();
    assert_eq!(marks, 0);
    assert_eq!(
        manifest(&w),
        manifest_before,
        "version and next_seg are as before"
    );
    w.conn.execute_batch("DROP TRIGGER block").unwrap();
    assert!(w.ix.publish_merge(&w.conn, &plan).unwrap());
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn maintain_in_a_transaction_is_refused_before_it_seals() {
    for mode in MODES {
        let mut cfg = config();
        cfg.tail_limit = 50;
        let mut w = World::new(mode, cfg);
        for id in 0..100 {
            w.put(id, vector(id as u64));
        }
        w.conn.execute_batch("BEGIN").unwrap();
        let e = w.ix.maintain(&w.conn).unwrap_err();
        assert!(e.to_string().contains("outside a transaction"), "{e}");
        w.conn.execute_batch("COMMIT").unwrap();
        assert!(
            w.segments().is_empty(),
            "{mode:?}: nothing was sealed into the transaction"
        );
        // a seal alone may run in a host transaction
        w.conn.execute_batch("BEGIN").unwrap();
        assert!(w.ix.seal(&w.conn).unwrap());
        w.conn.execute_batch("COMMIT").unwrap();
        assert_eq!(w.segments().len(), 1, "{mode:?}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_handle_of_a_dropped_index_does_not_write_into_the_one_made_again() {
    let c = Connection::open_in_memory().unwrap();
    // own vectors: add, delete, seal and publish through the old handle
    let old = SqliteIndex::create(&c, "y", DIM, Metric::L2, config()).unwrap();
    SqliteIndex::drop_index(&c, "y").unwrap();
    let fresh = SqliteIndex::create(&c, "y", DIM, Metric::L2, config()).unwrap();
    for id in 0..20 {
        fresh.add(&c, id, &vector(id as u64)).unwrap();
    }
    let plan = fresh.prepare_seal(&c).unwrap().unwrap();
    let state = |c: &Connection| -> (i64, i64) {
        let v: i64 = c
            .query_row("SELECT count(*) FROM y_tv_vec", [], |r| r.get(0))
            .unwrap();
        let s: i64 = c
            .query_row("SELECT count(*) FROM y_tv_seg", [], |r| r.get(0))
            .unwrap();
        (v, s)
    };
    let before = state(&c);
    assert!(old.add(&c, 99, &vector(99)).is_err());
    assert!(old.delete(&c, 3).is_err());
    assert!(old.prepare_seal(&c).is_err());
    assert!(old.seal(&c).is_err());
    assert!(old.publish(&c, &plan).is_err());
    assert_eq!(state(&c), before);
    assert!(fresh.publish(&c, &plan).unwrap());
    // host column: seal through an old handle of another dimension
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let old = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
    SqliteIndex::drop_index(&c, "x").unwrap();
    let fresh = SqliteIndex::create_over(&c, "x", "h", "v", 8, Metric::L2, config()).unwrap();
    for id in 0..20 {
        c.execute(
            "INSERT INTO h (id, v) VALUES (?1, ?2)",
            rusqlite::params![id, blob(&vector(id as u64)[..8])],
        )
        .unwrap();
    }
    assert!(old.seal(&c).is_err());
    let n: i64 = c
        .query_row("SELECT count(*) FROM x_tv_seg", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
    assert!(fresh.seal(&c).unwrap());
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn open_reads_the_definition_and_the_instance_from_one_snapshot() {
    let path = std::env::temp_dir().join(format!("tiervec-open-{}.db", std::process::id()));
    let files = |p: &std::path::Path| {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut f = p.to_path_buf().into_os_string();
            f.push(suffix);
            let _ = std::fs::remove_file(f);
        }
    };
    files(&path);
    {
        let a = Connection::open(&path).unwrap();
        a.pragma_update(None, "journal_mode", "WAL").unwrap();
        SqliteIndex::create(&a, "x", DIM, Metric::L2, config()).unwrap();
        let b = Connection::open(&path).unwrap();
        // another connection drops the index and makes it again, with another dimension, after the definition was read
        let handle = SqliteIndex::open_observed(&a, "x", config(), &|| {
            SqliteIndex::drop_index(&b, "x").unwrap();
            let fresh = SqliteIndex::create(&b, "x", 8, Metric::L2, config()).unwrap();
            for id in 0..10 {
                fresh.add(&b, id, &vector(id as u64)[..8]).unwrap();
            }
        })
        .unwrap();
        // the handle is the old index (its dimension and its instance), so it must not write into the new one
        assert_eq!(handle.dim(), DIM);
        a.execute_batch("PRAGMA wal_checkpoint(PASSIVE)").unwrap();
        assert!(handle.add(&a, 99, &vector(99)).is_err());
        assert!(handle.seal(&a).is_err());
        let n: i64 = b
            .query_row("SELECT count(*) FROM x_tv_vec", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 10);
    }
    files(&path);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_host_trigger_that_ignores_the_segment_insert_does_not_lose_the_rows() {
    for mode in MODES {
        let mut w = World::new(mode, config());
        w.batch(0, 100);
        w.batch(100, 100);
        w.batch(200, 100);
        let before = w.segments();
        let manifest = |w: &World| -> (i64, i64) {
            w.conn
                .query_row("SELECT version, next_seg FROM x_tv_manifest", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap()
        };
        let m = manifest(&w);
        let plan = w.ix.prepare_merge(&w.conn, false).unwrap().unwrap();
        w.conn
            .execute_batch(
                "CREATE TRIGGER skip BEFORE INSERT ON x_tv_seg BEGIN SELECT RAISE(IGNORE); END",
            )
            .unwrap();
        assert!(!w.ix.publish_merge(&w.conn, &plan).unwrap(), "{mode:?}");
        assert_eq!(w.segments(), before, "{mode:?}: the inputs are still there");
        assert_eq!(manifest(&w), m, "{mode:?}");
        assert!(w.recall() >= 0.99, "{mode:?}");
        // a seal whose segment insert is ignored is refused too, and keeps the tail
        w.put(5000, vector(5000));
        assert!(!w.ix.seal(&w.conn).unwrap(), "{mode:?}");
        assert_eq!(w.segments(), before, "{mode:?}");
        assert_eq!(manifest(&w), m, "{mode:?}");
        assert_eq!(w.hits(&vector(5000), 1)[0].id, 5000, "{mode:?}");
        w.conn.execute_batch("DROP TRIGGER skip").unwrap();
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap(), "{mode:?}");
    }
}

#[test]
#[cfg(feature = "sqlite-bundled")]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_refusal_whose_rollback_fails_is_an_error_not_a_clean_false() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
    let mut w = World::new(Mode::Own, config());
    w.batch(0, 100);
    w.batch(100, 100);
    w.batch(200, 100);
    let before = w.segments();
    let plan = w.ix.prepare_merge(&w.conn, false).unwrap().unwrap();
    w.conn
        .execute_batch(
            "CREATE TRIGGER block BEFORE UPDATE ON x_tv_vec BEGIN SELECT RAISE(IGNORE); END",
        )
        .unwrap();
    // inside a host transaction, a host that denies `ROLLBACK TO`: the publish is refused (orphan check) and cannot undo its swap
    w.conn.execute_batch("BEGIN").unwrap();
    w.conn
        .authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
            AuthAction::Savepoint {
                operation: TransactionOperation::Rollback,
                ..
            } => Authorization::Deny,
            _ => Authorization::Allow,
        }))
        .unwrap();
    let e = w.ix.publish_merge(&w.conn, &plan).unwrap_err();
    assert!(matches!(e, tiervec::SqliteError::Cleanup(_)), "{e}");
    assert!(
        e.to_string().contains("roll it back and do not commit it"),
        "{e}"
    );
    w.conn
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    // the caller does what the error says
    w.conn.execute_batch("ROLLBACK").unwrap();
    assert_eq!(w.segments(), before);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_host_trigger_that_ignores_a_mark_does_not_bring_a_deleted_vector_back() {
    const BLOCK: &str =
        "CREATE TRIGGER skip BEFORE INSERT ON x_tv_del BEGIN SELECT RAISE(IGNORE); END";
    for mode in MODES {
        // a merge: A is in the plan, is deleted after it, and the new segment would hold it with no mark
        let mut w = World::new(mode, config());
        w.batch(0, 100);
        w.batch(100, 100);
        w.batch(200, 100);
        let plan = w.ix.prepare_merge(&w.conn, false).unwrap().unwrap();
        let a = 250;
        w.remove(a);
        let before = w.segments();
        w.conn.execute_batch(BLOCK).unwrap();
        assert!(w.ix.publish_merge(&w.conn, &plan).is_err(), "{mode:?}");
        assert_eq!(w.segments(), before, "{mode:?}: nothing changed");
        w.conn.execute_batch("DROP TRIGGER skip").unwrap();
        assert!(
            w.hits(&vector(a as u64), 3).iter().all(|h| h.id != a),
            "{mode:?}"
        );
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap(), "{mode:?}");
        assert!(
            w.hits(&vector(a as u64), 3).iter().all(|h| h.id != a),
            "{mode:?}"
        );
    }
    // a delete of a sealed vector (own vectors): the mark is ignored, so the delete is refused and the vector stays
    let mut w = World::new(Mode::Own, config());
    w.batch(0, 50);
    w.conn.execute_batch(BLOCK).unwrap();
    assert!(w.ix.delete(&w.conn, 7).is_err());
    let n: i64 = w
        .conn
        .query_row("SELECT count(*) FROM x_tv_vec", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 50);
    assert_eq!(w.hits(&vector(7), 1)[0].id, 7);
}

#[test]
#[cfg(feature = "sqlite-bundled")]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_live_row_whose_vector_cannot_be_read_refuses_the_merge_and_is_not_lost() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let mut w = World::new(Mode::Host, config());
    w.batch(0, 100);
    w.batch(100, 100);
    w.batch(200, 100);
    let before = w.segments();
    // an authorizer of this connection that makes the vector column read as NULL
    w.conn
        .authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
            AuthAction::Read {
                table_name: "h",
                column_name: "v",
            } => Authorization::Ignore,
            _ => Authorization::Allow,
        }))
        .unwrap();
    let e = w.ix.prepare_merge(&w.conn, true).err().unwrap();
    assert!(e.to_string().contains("no readable vector"), "{e}");
    assert!(w.ix.merge_now(&w.conn).is_err());
    w.conn
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    assert_eq!(w.segments(), before, "nothing was merged");
    assert_eq!(w.hits(&vector(150), 1)[0].id, 150);
    assert!(w.recall() >= 0.99);
    // a host update to NULL is a marked change: the merge goes on without that row
    w.conn
        .execute("UPDATE h SET v = NULL WHERE id = 150", [])
        .unwrap();
    assert!(w.ix.merge_now(&w.conn).unwrap());
    assert!(w.hits(&vector(150), 3).iter().all(|h| h.id != 150));
}

/// an authorizer on the connection that answers `how` to a read of `table.column` and allows the rest
#[cfg(feature = "sqlite-bundled")]
fn mask(
    conn: &mut Connection,
    table: &'static str,
    column: &'static str,
    how: rusqlite::hooks::Authorization,
) {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    conn.authorizer(Some(move |ctx: AuthContext<'_>| match ctx.action {
        AuthAction::Read {
            table_name,
            column_name,
        } if table_name == table && column_name == column => how,
        _ => Authorization::Allow,
    }))
    .unwrap();
}

#[cfg(feature = "sqlite-bundled")]
fn unmask(conn: &mut Connection) {
    use rusqlite::hooks::{AuthContext, Authorization};
    conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
}

fn del_marks_of_host_rows(w: &World) -> i64 {
    w.conn
        .query_row("SELECT count(*) FROM x_tv_del WHERE seg = 0", [], |r| {
            r.get(0)
        })
        .unwrap()
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_merge_drops_the_marks_of_deleted_host_rows_and_keeps_the_ones_a_row_needs() {
    let mut w = World::new(Mode::Host, config());
    w.batch(0, 100);
    w.batch(100, 100);
    w.batch(200, 100);
    // the history of deletes, and an update: the updated row stays in the host, so its mark is still needed (the tail reads it)
    for id in [5, 6, 7, 150, 151, 280] {
        w.remove(id);
    }
    w.put(250, vector(9_250));
    assert_eq!(del_marks_of_host_rows(&w), 7);
    while w.ix.merge_now(&w.conn).unwrap() {}
    assert_eq!(w.segments().len(), 1);
    assert_eq!(
        del_marks_of_host_rows(&w),
        1,
        "only the mark of the updated row is left"
    );
    // a delete after the merge is a mark again, and the next merge reclaims it
    w.remove(10);
    assert_eq!(del_marks_of_host_rows(&w), 2);
    assert!(w.ix.merge_now(&w.conn).unwrap());
    assert_eq!(del_marks_of_host_rows(&w), 1);
    // the answers are those of the live set
    assert!(w.recall() >= 0.99);
    assert!(w.hits(&vector(5), 5).iter().all(|h| h.id != 5));
    assert_eq!(w.hits(&vector(9_250), 1)[0].id, 250);
}

#[test]
#[cfg(feature = "sqlite-bundled")]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_masked_segment_column_of_the_vector_table_refuses_the_merge_and_keeps_the_vectors() {
    use rusqlite::hooks::Authorization;
    for how in [Authorization::Ignore, Authorization::Deny] {
        let mut w = World::new(Mode::Own, config());
        w.batch(0, 100);
        w.batch(100, 100);
        w.batch(200, 100);
        let before = w.segments();
        // at the plan: no live vector would be seen, and the inputs would be dropped
        mask(&mut w.conn, "x_tv_vec", "seg", how);
        let e = w.ix.prepare_merge(&w.conn, true).err().unwrap();
        assert!(e.to_string().contains("x_tv_vec.seg"), "{how:?}: {e}");
        assert!(e.to_string().contains("authorizer"), "{how:?}: {e}");
        // at the publish: a plan that was built on a connection that could read the column
        unmask(&mut w.conn);
        let plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
        mask(&mut w.conn, "x_tv_vec", "seg", how);
        let e = w.ix.publish_merge(&w.conn, &plan).unwrap_err();
        assert!(e.to_string().contains("x_tv_vec.seg"), "{how:?}: {e}");
        unmask(&mut w.conn);
        assert_eq!(w.segments(), before, "{how:?}: nothing was merged");
        assert_eq!(w.hits(&vector(150), 1)[0].id, 150);
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap(), "{how:?}");
        assert!(w.recall() >= 0.99, "{how:?}");
    }
}

#[test]
#[cfg(feature = "sqlite-bundled")]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_masked_segment_column_of_the_tombstones_refuses_the_publish() {
    use rusqlite::hooks::Authorization;
    for mode in MODES {
        for how in [Authorization::Ignore, Authorization::Deny] {
            let mut w = World::new(mode, config());
            w.batch(0, 100);
            w.batch(100, 100);
            w.batch(200, 100);
            w.remove(7);
            let plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
            // a host update between the plan and the publish: its mark would read as absent, and the stale copy would stay visible
            w.put(150, vector(9_150));
            let before = w.segments();
            mask(&mut w.conn, "x_tv_del", "seg", how);
            let e = w.ix.publish_merge(&w.conn, &plan).unwrap_err();
            assert!(
                e.to_string().contains("x_tv_del.seg"),
                "{mode:?} {how:?}: {e}"
            );
            let e = w.ix.prepare_merge(&w.conn, true).err().unwrap();
            assert!(
                e.to_string().contains("x_tv_del.seg"),
                "{mode:?} {how:?}: {e}"
            );
            unmask(&mut w.conn);
            assert_eq!(w.segments(), before, "{mode:?} {how:?}");
            assert!(w.ix.publish_merge(&w.conn, &plan).unwrap());
            assert_eq!(w.hits(&vector(9_150), 1)[0].id, 150);
        }
    }
}

#[test]
#[cfg(feature = "sqlite-bundled")]
fn a_masked_instance_column_refuses_open_and_names_the_column() {
    use rusqlite::hooks::Authorization;
    for mode in MODES {
        for how in [Authorization::Ignore, Authorization::Deny] {
            let mut w = World::new(mode, config());
            mask(&mut w.conn, "x_tv_manifest", "instance", how);
            let e = SqliteIndex::open(&w.conn, "x", config()).err().unwrap();
            let text = e.to_string();
            assert!(
                text.contains("x_tv_manifest.instance") && text.contains("authorizer"),
                "{mode:?} {how:?}: {text}"
            );
            unmask(&mut w.conn);
            SqliteIndex::open(&w.conn, "x", config()).unwrap();
        }
    }
}

/// a host table whose name or key column equals an alias of the reclaim query: the marks of deleted rows go, the mark of a live row stays
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn the_mark_reclaim_is_not_confused_by_the_names_of_the_host_table() {
    for (table, key) in [
        ("m", "id"),
        ("m", "pk"),
        ("tv_mark", "id"),
        ("tv_host", "m"),
    ] {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(&format!(
            "CREATE TABLE {table} ({key} INTEGER PRIMARY KEY, v BLOB)"
        ))
        .unwrap();
        let ix =
            SqliteIndex::create_over(&conn, "x", table, "v", DIM, Metric::L2, config()).unwrap();
        for from in [0i64, 100, 200] {
            for id in from..from + 100 {
                conn.execute(
                    &format!("INSERT INTO {table} ({key}, v) VALUES (?1, ?2)"),
                    rusqlite::params![id, blob(&vector(id as u64))],
                )
                .unwrap();
            }
            assert!(ix.seal(&conn).unwrap());
        }
        for id in [5, 6, 150] {
            conn.execute(&format!("DELETE FROM {table} WHERE {key} = ?1"), [id])
                .unwrap();
        }
        conn.execute(
            &format!("UPDATE {table} SET v = ?1 WHERE {key} = 250"),
            [blob(&vector(9_250))],
        )
        .unwrap();
        let marks = |c: &Connection| -> i64 {
            c.query_row("SELECT count(*) FROM x_tv_del WHERE seg = 0", [], |r| {
                r.get(0)
            })
            .unwrap()
        };
        assert_eq!(marks(&conn), 4, "{table}.{key}");
        while ix.merge_now(&conn).unwrap() {}
        assert_eq!(
            marks(&conn),
            1,
            "{table}.{key}: the updated row keeps its mark"
        );
        let found = ix
            .search(
                &conn,
                &vector(9_250),
                &SearchParams::new(1, 400),
                &mut Scratch::new(),
            )
            .unwrap();
        assert_eq!(found[0].id, 250, "{table}.{key}");
    }
}

#[test]
#[cfg(feature = "sqlite-bundled")]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_masked_host_key_refuses_the_merge_and_keeps_the_marks() {
    use rusqlite::hooks::Authorization;
    for how in [Authorization::Ignore, Authorization::Deny] {
        let mut w = World::new(Mode::Host, config());
        w.batch(0, 100);
        w.batch(100, 100);
        w.batch(200, 100);
        w.remove(7);
        w.put(250, vector(9_250));
        let marks = del_marks_of_host_rows(&w);
        let before = w.segments();
        let plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
        mask(&mut w.conn, "h", "id", how);
        let e = w.ix.publish_merge(&w.conn, &plan).unwrap_err();
        assert!(e.to_string().contains("h.id"), "{how:?}: {e}");
        let e = w.ix.prepare_merge(&w.conn, true).err().unwrap();
        assert!(e.to_string().contains("h.id"), "{how:?}: {e}");
        unmask(&mut w.conn);
        assert_eq!(del_marks_of_host_rows(&w), marks, "{how:?}: marks kept");
        assert_eq!(w.segments(), before, "{how:?}");
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap(), "{how:?}");
        assert_eq!(w.hits(&vector(9_250), 1)[0].id, 250);
    }
}
