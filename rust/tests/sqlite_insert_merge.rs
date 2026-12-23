//! Insert merges of the SQLite adapter (`MergeMode::Insert`): the graph of the largest segment that the merge takes is copied and the
//! other rows are inserted into it. What is checked: the path is taken, the answers are exact at a wide beam, no deleted or replaced row is returned, also
//! for writes between the plan and the publish, a plan that is never published changes nothing, and the limit on churn.
#![cfg(feature = "sqlite")]

use std::collections::BTreeMap;

use rusqlite::Connection;
use tiervec::{BuildPrecision, Config, MergeMode, Metric, Scratch, SearchParams, SqliteIndex};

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

fn config(mode: MergeMode, rabitq: u8) -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = rabitq == 0;
    cfg.graph.rabitq_bits = rabitq;
    cfg.graph.m = 12;
    cfg.graph.ef_construction = 100;
    cfg.build_threads = 1;
    cfg.merge_trigger_ratio = 0.0;
    cfg.max_segments = 1;
    cfg.merge_mode = mode;
    cfg
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Own,
    OwnRabitq,
    Host,
}

const KINDS: [Kind; 3] = [Kind::Own, Kind::OwnRabitq, Kind::Host];

struct World {
    kind: Kind,
    conn: Connection,
    ix: SqliteIndex,
    /// id and the number its vector was made from
    live: BTreeMap<i64, u64>,
}

impl World {
    fn new(kind: Kind) -> World {
        World::with_segments(kind, 1)
    }

    fn with_segments(kind: Kind, max_segments: u32) -> World {
        let conn = Connection::open_in_memory().unwrap();
        let mut cfg = config(
            MergeMode::Insert,
            if kind == Kind::OwnRabitq { 4 } else { 0 },
        );
        cfg.max_segments = max_segments;
        let ix = if kind == Kind::Host {
            conn.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
                .unwrap();
            SqliteIndex::create_over(&conn, "x", "h", "v", DIM, Metric::Cosine, cfg).unwrap()
        } else {
            SqliteIndex::create(&conn, "x", DIM, Metric::Cosine, cfg).unwrap()
        };
        World {
            kind,
            conn,
            ix,
            live: BTreeMap::new(),
        }
    }

    fn put(&mut self, id: i64, seed: u64) {
        let v = vector(seed);
        if self.kind == Kind::Host {
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO h (id, v) VALUES (?1, ?2)",
                    rusqlite::params![id, blob(&v)],
                )
                .unwrap();
        } else {
            self.ix.add(&self.conn, id, &v).unwrap();
        }
        self.live.insert(id, seed);
    }

    fn remove(&mut self, id: i64) {
        if self.kind == Kind::Host {
            self.conn
                .execute("DELETE FROM h WHERE id = ?1", [id])
                .unwrap();
        } else {
            assert!(self.ix.delete(&self.conn, id).unwrap());
        }
        assert!(self.live.remove(&id).is_some());
    }

    /// a segment of 600 rows and one of 100, with deletes and updates of both
    fn two_segments(kind: Kind) -> World {
        let mut w = World::new(kind);
        for id in 0..600 {
            w.put(id, id as u64);
        }
        assert!(w.ix.seal(&w.conn).unwrap());
        for id in 600..700 {
            w.put(id, id as u64);
        }
        assert!(w.ix.seal(&w.conn).unwrap());
        for id in (0..700).step_by(11) {
            w.remove(id);
        }
        for id in (1..700).step_by(13) {
            if w.live.contains_key(&id) {
                w.put(id, id as u64 + 10_000);
            }
        }
        w
    }

    /// every live row is its own best hit at a beam as wide as the index, with the score of its current vector, and no hit is a row that
    /// is gone
    fn check(&self) {
        let mut scratch = Scratch::new();
        for (&id, &seed) in &self.live {
            let hits = self
                .ix
                .search(
                    &self.conn,
                    &vector(seed),
                    &SearchParams::new(5, 1000),
                    &mut scratch,
                )
                .unwrap();
            assert!(
                hits.iter().all(|h| self.live.contains_key(&h.id)),
                "{:?}: a row that is gone",
                self.kind
            );
            assert_eq!(
                hits.first().map(|h| h.id),
                Some(id),
                "{:?}: row {id}",
                self.kind
            );
        }
        // the old vectors of updated rows are not the ones that are scored
        for (&id, &seed) in &self.live {
            if seed != id as u64 {
                let hits = self
                    .ix
                    .search(
                        &self.conn,
                        &vector(id as u64),
                        &SearchParams::new(1, 1000),
                        &mut scratch,
                    )
                    .unwrap();
                assert!(
                    hits.iter()
                        .all(|h| h.id != id || h.score.abs() > 1e-4 && h.score < 0.999),
                    "{:?}: the old vector of {id} is scored",
                    self.kind
                );
            }
        }
    }
}

#[test]
fn an_insert_merge_keeps_the_answers_and_drops_the_hidden_rows() {
    for kind in KINDS {
        let w = World::two_segments(kind);
        // the rows of the second seal and the updates that no seal holds yet
        assert!(w.ix.seal(&w.conn).unwrap());
        let plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
        let stats = plan.inserted().expect("an insert merge");
        assert!(
            stats.kept > 400 && stats.dropped > 0 && stats.added > 80,
            "{stats:?}"
        );
        assert_eq!(stats.kept + stats.added, w.live.len(), "{kind:?}");
        assert_eq!(stats.churn, (stats.dropped + stats.added) as u64);
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap());
        let segments = w.ix.segment_stats(&w.conn).unwrap();
        assert_eq!(segments.len(), 1);
        assert_eq!(
            (segments[0].rows, segments[0].hidden, segments[0].unreached),
            (w.live.len(), 0, 0),
            "{kind:?}"
        );
        assert_eq!(segments[0].churn, stats.churn);
        w.check();
    }
}

#[test]
fn writes_between_the_plan_and_the_publish_of_an_insert_merge_are_not_lost() {
    for kind in KINDS {
        for staged in [false, true] {
            let mut w = World::two_segments(kind);
            assert!(w.ix.seal(&w.conn).unwrap());
            let mut plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
            assert!(plan.inserted().is_some());
            // rows of the copied graph and of the inserted segment are deleted and replaced, and a row is new
            for id in [2, 4, 650, 661] {
                w.remove(id);
            }
            for id in [3, 5, 651] {
                w.put(id, id as u64 + 20_000);
            }
            w.put(5000, 5000);
            if staged {
                assert!(w.ix.stage_merge(&w.conn, &mut plan).unwrap());
            }
            assert!(w.ix.publish_merge(&w.conn, &plan).unwrap());
            w.check();
            // and the next insert merge, which removes them from the graph
            assert!(w.ix.seal(&w.conn).unwrap());
            let plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
            let stats = plan.inserted().expect("an insert merge");
            assert_eq!(stats.kept + stats.added, w.live.len());
            assert!(w.ix.publish_merge(&w.conn, &plan).unwrap());
            w.check();
        }
    }
}

#[test]
fn an_insert_merge_that_is_not_published_changes_nothing() {
    for kind in KINDS {
        let w = World::two_segments(kind);
        assert!(w.ix.seal(&w.conn).unwrap());
        let before = w.ix.segment_stats(&w.conn).unwrap();
        let mut plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
        assert!(plan.inserted().is_some());
        assert!(w.ix.stage_merge(&w.conn, &mut plan).unwrap());
        drop(plan);
        let after = w.ix.segment_stats(&w.conn).unwrap();
        assert_eq!(format!("{before:?}"), format!("{after:?}"));
        w.check();
    }
}

#[test]
fn an_insert_merge_over_the_limit_builds_from_all_rows() {
    for kind in KINDS {
        let mut w = World::two_segments(kind);
        assert!(w.ix.seal(&w.conn).unwrap());
        w.ix.set_insert_limit(0.01);
        let plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
        assert_eq!(plan.inserted(), None);
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap());
        assert_eq!(w.ix.segment_stats(&w.conn).unwrap()[0].churn, 0);
        w.check();
    }
}

#[test]
fn the_churn_of_an_insert_merge_is_kept_when_a_handle_of_the_other_mode_publishes_it() {
    for kind in KINDS {
        let w = World::two_segments(kind);
        assert!(w.ix.seal(&w.conn).unwrap());
        let cfg = config(
            MergeMode::Rebuild,
            if kind == Kind::OwnRabitq { 4 } else { 0 },
        );
        let other = SqliteIndex::open(&w.conn, "x", cfg).unwrap();
        let plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
        let stats = plan.inserted().expect("an insert merge");
        assert!(stats.churn > 0);
        assert!(other.publish_merge(&w.conn, &plan).unwrap());
        assert_eq!(w.ix.segment_stats(&w.conn).unwrap()[0].churn, stats.churn);
        w.check();
    }
}

#[test]
fn a_publish_whose_churn_is_not_stored_is_refused() {
    for kind in KINDS {
        let w = World::two_segments(kind);
        assert!(w.ix.seal(&w.conn).unwrap());
        let before = format!("{:?}", w.ix.segment_stats(&w.conn).unwrap());
        let plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
        let stats = plan.inserted().expect("an insert merge");
        // the record of the churn is the only row with seg = -3
        w.conn
            .execute_batch(
                "CREATE TRIGGER skip BEFORE INSERT ON x_tv_del WHEN NEW.seg = -3 BEGIN SELECT RAISE(IGNORE); END",
            )
            .unwrap();
        assert!(!w.ix.publish_merge(&w.conn, &plan).unwrap(), "{kind:?}");
        assert_eq!(
            format!("{:?}", w.ix.segment_stats(&w.conn).unwrap()),
            before,
            "{kind:?}"
        );
        w.check();
        w.conn.execute_batch("DROP TRIGGER skip").unwrap();
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap(), "{kind:?}");
        assert_eq!(w.ix.segment_stats(&w.conn).unwrap()[0].churn, stats.churn);
        w.check();
    }
}

#[test]
fn an_insert_merge_copies_a_graph_whose_vectors_are_fp16() {
    let conn = Connection::open_in_memory().unwrap();
    let mut cfg = config(MergeMode::Insert, 0);
    cfg.graph.fp16 = true;
    cfg.graph.build_precision = Some(BuildPrecision::Fp16);
    let ix = SqliteIndex::create(&conn, "x", DIM, Metric::Cosine, cfg).unwrap();
    for ids in [0..600i64, 600..700] {
        for id in ids {
            ix.add(&conn, id, &vector(id as u64)).unwrap();
        }
        assert!(ix.seal(&conn).unwrap());
    }
    let plan = ix.prepare_merge(&conn, true).unwrap().unwrap();
    let stats = plan.inserted().expect("an insert merge");
    assert_eq!((stats.kept, stats.added), (600, 100));
    assert!(ix.publish_merge(&conn, &plan).unwrap());
    let mut scratch = Scratch::new();
    for id in 0..700 {
        let hits = ix
            .search(
                &conn,
                &vector(id as u64),
                &SearchParams::new(1, 1000),
                &mut scratch,
            )
            .unwrap();
        assert_eq!(hits[0].id, id);
    }
}

#[test]
fn the_default_mode_builds_from_all_rows() {
    let conn = Connection::open_in_memory().unwrap();
    let cfg = config(MergeMode::Rebuild, 0);
    let ix = SqliteIndex::create(&conn, "x", DIM, Metric::L2, cfg).unwrap();
    for b in 0..2 {
        for id in 300 * b..300 * b + 300 {
            ix.add(&conn, id, &vector(id as u64)).unwrap();
        }
        assert!(ix.seal(&conn).unwrap());
    }
    let plan = ix.prepare_merge(&conn, true).unwrap().unwrap();
    assert_eq!(plan.inserted(), None);
}

/// Issue #809: a merge that does not take the largest segment copies the graph of the largest segment that it takes.
#[test]
fn merges_of_small_segments_keep_the_graph_of_the_larger_one() {
    for kind in KINDS {
        let mut w = World::with_segments(kind, 2);
        for id in 0..600 {
            w.put(id, id as u64);
        }
        assert!(w.ix.seal(&w.conn).unwrap());
        for id in 600..700 {
            w.put(id, id as u64);
        }
        assert!(w.ix.seal(&w.conn).unwrap());
        let mut next = 700i64;
        for round in 0..5i64 {
            // new rows, updates of new and old rows, and deletes of both
            for id in next..next + 20 {
                w.put(id, id as u64);
            }
            next += 20;
            for id in [3 + round, 603 + round] {
                w.put(id, id as u64 + 10_000);
            }
            for id in [50 + round, 650 + round] {
                w.remove(id);
            }
            assert!(w.ix.seal(&w.conn).unwrap());
            let plan =
                w.ix.prepare_merge(&w.conn, false)
                    .unwrap()
                    .expect("a merge is due");
            let stats = plan.inserted().expect("an insert merge");
            assert!(
                (90..250).contains(&stats.kept),
                "{kind:?} round {round}: {stats:?}"
            );
            assert!(w.ix.publish_merge(&w.conn, &plan).unwrap());
            let segments = w.ix.segment_stats(&w.conn).unwrap();
            assert_eq!(segments.len(), 2);
            let small = segments.iter().min_by_key(|s| s.rows).unwrap();
            assert_eq!((small.churn, small.unreached), (stats.churn, 0), "{kind:?}");
            w.check();
        }
    }
}
