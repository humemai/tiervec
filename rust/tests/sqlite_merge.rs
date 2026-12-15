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
fn a_merge_of_segments_that_are_entirely_hidden_only_drops_them() {
    for mode in MODES {
        let mut w = World::new(mode, config());
        w.batch(0, 100);
        w.batch(100, 100);
        for id in 0..100 {
            w.remove(id);
        }
        // the first segment is all hidden: the dead rule takes it alone
        assert!(w.ix.merge_now(&w.conn).unwrap(), "{mode:?}");
        assert_eq!(w.segments().len(), 1, "{mode:?}");
        assert_eq!(w.segments()[0].1, 100, "{mode:?}");
        assert_eq!(w.marks(), 0, "{mode:?}");
        assert!(w.recall() >= 0.99, "{mode:?}");
        // and again: nothing is due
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
        assert!(!fresh.publish_merge(&w.conn, &again).unwrap());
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
