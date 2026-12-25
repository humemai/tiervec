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
    /// over a host column, the segments holding codes alone (`graph.sq8Only`)
    HostCodes,
}

const KINDS: [Kind; 4] = [Kind::Own, Kind::OwnRabitq, Kind::Host, Kind::HostCodes];

impl Kind {
    fn hosted(self) -> bool {
        matches!(self, Kind::Host | Kind::HostCodes)
    }

    fn config(self, mode: MergeMode) -> Config {
        let mut cfg = config(mode, if self == Kind::OwnRabitq { 4 } else { 0 });
        cfg.graph.sq8_only = self == Kind::HostCodes;
        cfg
    }
}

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
        World::with_mode(kind, max_segments, MergeMode::Insert)
    }

    fn with_mode(kind: Kind, max_segments: u32, mode: MergeMode) -> World {
        let conn = Connection::open_in_memory().unwrap();
        let mut cfg = kind.config(mode);
        cfg.max_segments = max_segments;
        let ix = if kind.hosted() {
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
        if self.kind.hosted() {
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
        if self.kind.hosted() {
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
        let cfg = kind.config(MergeMode::Rebuild);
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

/// recall at 10 of the default search over a codes-only index, against an exact scan of the live rows
fn recall_at_10(conn: &Connection, ix: &SqliteIndex, live: &BTreeMap<i64, Vec<f32>>) -> f64 {
    let mut scratch = Scratch::new();
    let queries = 500u64;
    let mut found = 0;
    for q in 0..queries {
        let q = clustered(1_000_000 + q);
        let mut near: Vec<(f32, i64)> = live.iter().map(|(&id, v)| (cosine(&q, v), id)).collect();
        near.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let hits = ix
            .search(conn, &q, &ix.default_params(10), &mut scratch)
            .unwrap();
        assert!(
            hits.iter().all(|h| live.contains_key(&h.id)),
            "a row that is gone"
        );
        found += hits
            .iter()
            .filter(|h| near[..10].iter().any(|n| n.1 == h.id))
            .count();
    }
    found as f64 / (10 * queries) as f64
}

const WIDE: usize = 32;

/// a row near one of 64 centres
fn clustered(i: u64) -> Vec<f32> {
    let wide = |seed: u64| -> Vec<f32> {
        (0..WIDE as u64 / DIM as u64)
            .flat_map(|part| vector(seed * 2 + part))
            .collect()
    };
    let centre = wide(5_000_000 + i % 64);
    centre
        .iter()
        .zip(wide(i))
        .map(|(c, x)| c + 0.5 * x)
        .collect()
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()
}

/// a codes-only index over a host column after one merge of `mode`: the recall at 10, and what the merge inserted
fn codes_only_after_a_merge(mode: MergeMode) -> (f64, Option<tiervec::InsertStats>) {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let cfg = Kind::HostCodes.config(mode);
    let ix =
        SqliteIndex::create_over(&conn, "x", "h", "v", WIDE, Metric::Cosine, cfg.clone()).unwrap();
    let mut live = BTreeMap::new();
    let put = |live: &mut BTreeMap<i64, Vec<f32>>, id: i64, seed: u64| {
        let v = clustered(seed);
        conn.execute(
            "INSERT OR REPLACE INTO h (id, v) VALUES (?1, ?2)",
            rusqlite::params![id, blob(&v)],
        )
        .unwrap();
        live.insert(id, v);
    };
    for id in 0..8_000 {
        put(&mut live, id, id as u64);
    }
    assert!(ix.seal(&conn).unwrap());
    // added, replaced and deleted rows
    for id in 8_000..10_000 {
        put(&mut live, id, id as u64);
    }
    for id in (1..8_000).step_by(17) {
        put(&mut live, id, id as u64 + 100_000);
    }
    for id in (0..10_000).step_by(19) {
        conn.execute("DELETE FROM h WHERE id = ?1", [id]).unwrap();
        live.remove(&id);
    }
    assert!(ix.seal(&conn).unwrap());
    let plan = ix.prepare_merge(&conn, true).unwrap().unwrap();
    let stats = plan.inserted();
    assert!(ix.publish_merge(&conn, &plan).unwrap());
    let segments = ix.segment_stats(&conn).unwrap();
    assert_eq!(segments.len(), 1, "{segments:?}");
    assert_eq!(segments[0].rows, live.len());
    assert_eq!(segments[0].churn, stats.map_or(0, |s| s.churn));
    let recall = recall_at_10(&conn, &ix, &live);
    drop(ix);
    let ix = SqliteIndex::open(&conn, "x", cfg).unwrap();
    assert_eq!(recall_at_10(&conn, &ix, &live), recall, "after a re-open");
    (recall, stats)
}

#[test]
fn an_insert_merge_of_a_codes_only_index_over_a_host_column_keeps_the_recall() {
    let (rebuild, none) = codes_only_after_a_merge(MergeMode::Rebuild);
    assert_eq!(none, None);
    let (insert, stats) = codes_only_after_a_merge(MergeMode::Insert);
    let stats = stats.expect("an insert merge");
    assert!(stats.kept > 0 && stats.dropped > 0 && stats.added > 0);
    assert_eq!(stats.churn, (stats.dropped + stats.added) as u64);
    println!("recall at 10: rebuild {rebuild:.4}, insert {insert:.4}");
    assert!(
        insert >= rebuild - 0.005,
        "rebuild {rebuild}, insert {insert}"
    );
}

/// an insert merge that takes a codes-only index past `MEASURE_MIN_ROWS` measures the effort of the result on its codes, a later one keeps
/// it, and the segment is still one of codes alone (a handle that opens it parses it as such)
#[test]
fn an_insert_merge_of_a_codes_only_index_measures_its_effort() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let mut cfg = Kind::HostCodes.config(MergeMode::Insert);
    cfg.build_threads = 2;
    cfg.tail_limit = 200_000;
    cfg.hard_tail_factor = 100;
    let ix =
        SqliteIndex::create_over(&conn, "x", "h", "v", DIM, Metric::Cosine, cfg.clone()).unwrap();
    let fill = |from: i64, to: i64| {
        conn.execute_batch("BEGIN").unwrap();
        for id in from..to {
            conn.execute(
                "INSERT INTO h (id, v) VALUES (?1, ?2)",
                rusqlite::params![id, blob(&vector(id as u64))],
            )
            .unwrap();
        }
        conn.execute_batch("COMMIT").unwrap();
        assert!(ix.seal(&conn).unwrap());
    };
    let merge = || {
        let plan = ix.prepare_merge(&conn, true).unwrap().unwrap();
        assert!(plan.inserted().is_some(), "an insert merge");
        assert!(ix.publish_merge(&conn, &plan).unwrap());
        let s = ix.segment_stats(&conn).unwrap();
        assert_eq!(s.len(), 1, "{s:?}");
        (s[0].rows, s[0].effort, s[0].changed_since_measured)
    };
    fill(0, 49_000);
    assert_eq!(ix.segment_stats(&conn).unwrap()[0].effort, 0);
    fill(49_000, 52_000);
    let (rows, effort, changed) = merge();
    assert_eq!((rows, changed), (52_000, 0));
    assert!(effort > 0);
    fill(52_000, 53_000);
    assert_eq!(merge(), (53_000, effort, 1_000));
    let again = SqliteIndex::open(&conn, "x", cfg).unwrap();
    let hits = again
        .search(
            &conn,
            &vector(52_500),
            &SearchParams::new(1, 1000),
            &mut Scratch::new(),
        )
        .unwrap();
    assert_eq!(hits[0].id, 52_500);
}

/// an infinite component in one row (L2 takes any value a host writes) does not switch the drift test off: rows far from the kept mean are
/// still coded about a new one
#[test]
fn a_row_with_an_infinite_value_does_not_hide_that_the_mean_moved() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let mut cfg = config(MergeMode::Rebuild, 0);
    cfg.graph.sq8_centered = Some(true);
    cfg.max_segments = 1000;
    let ix = SqliteIndex::create_over(&conn, "x", "h", "v", DIM, Metric::L2, cfg).unwrap();
    let put = |id: i64, v: &[f32]| {
        conn.execute(
            "INSERT INTO h (id, v) VALUES (?1, ?2)",
            rusqlite::params![id, blob(v)],
        )
        .unwrap();
    };
    for id in 0..600 {
        let mut v = vector(id as u64);
        if id == 7 {
            v[3] = f32::INFINITY;
        }
        put(id, &v);
    }
    assert!(ix.seal(&conn).unwrap());
    for id in 600..900 {
        let v: Vec<f32> = vector(id as u64).iter().map(|x| x + 5.0).collect();
        put(id, &v);
    }
    assert!(ix.seal(&conn).unwrap());
    let plan = ix.prepare_merge(&conn, true).unwrap().unwrap();
    assert!(!plan.shared_codes(), "share {}", plan.mean_share());
}

/// every row of the inputs deleted: the merge drops them and makes no segment, so there is nothing left for another merge
#[test]
fn a_merge_of_deleted_rows_only_makes_no_segment() {
    for kind in [Kind::Host, Kind::HostCodes] {
        for mode in [MergeMode::Rebuild, MergeMode::Insert] {
            let mut w = World::with_mode(kind, 1, mode);
            for id in 0..600 {
                w.put(id, id as u64);
            }
            assert!(w.ix.seal(&w.conn).unwrap());
            for id in 0..600 {
                w.remove(id);
            }
            let plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
            assert_eq!(plan.outputs(), 0, "{kind:?} {mode:?}");
            assert!(w.ix.publish_merge(&w.conn, &plan).unwrap());
            assert_eq!(w.ix.segment_count(&w.conn).unwrap(), 0, "{kind:?} {mode:?}");
            assert!(w.ix.prepare_merge(&w.conn, true).unwrap().is_none());
        }
    }
}

/// A build from all rows over a host column shares the codes of the largest input and keeps their mean, so that the codes are never held
/// twice (issue #747). Rows that moved away from that mean send the merge to a read of all rows and new means.
#[test]
fn a_build_from_all_rows_shares_the_codes_until_the_mean_moves() {
    for kind in [Kind::Host, Kind::HostCodes] {
        let mut w = World::with_mode(kind, 1, MergeMode::Rebuild);
        for id in 0..600 {
            w.put(id, id as u64);
        }
        assert!(w.ix.seal(&w.conn).unwrap());
        for id in 600..700 {
            w.put(id, id as u64);
        }
        for id in (0..700).step_by(11) {
            w.remove(id);
        }
        for id in (1..700).step_by(13) {
            if w.live.contains_key(&id) {
                w.put(id, id as u64 + 10_000);
            }
        }
        assert!(w.ix.seal(&w.conn).unwrap());
        let plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
        assert!(plan.shared_codes(), "{kind:?}");
        assert_eq!(plan.inserted(), None);
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap());
        w.check();
    }

    // the threshold decides: rows around another point, near enough and too far (their share of the spread is about 0.015 and 0.09), and
    // codes that have no mean are shared however far the rows move
    for (kind, shift, threshold, shared) in [
        (Kind::HostCodes, 0.1f32, 0.04, true),
        (Kind::HostCodes, 0.5, 0.04, false),
        (Kind::Host, 0.5, 0.0, true),
    ] {
        let mut w = World::with_mode(kind, 1, MergeMode::Rebuild);
        w.ix.set_remean_share(threshold);
        for id in 0..200 {
            w.put(id, id as u64);
        }
        assert!(w.ix.seal(&w.conn).unwrap());
        for id in 200..300i64 {
            let v: Vec<f32> = vector(id as u64).iter().map(|x| x + shift).collect();
            w.conn
                .execute(
                    "INSERT INTO h (id, v) VALUES (?1, ?2)",
                    rusqlite::params![id, blob(&v)],
                )
                .unwrap();
        }
        assert!(w.ix.seal(&w.conn).unwrap());
        let plan = w.ix.prepare_merge(&w.conn, true).unwrap().unwrap();
        let share = plan.mean_share();
        assert_eq!(plan.shared_codes(), shared, "{kind:?} {shift}: {share}");
        assert!(w.ix.publish_merge(&w.conn, &plan).unwrap());
    }
}
