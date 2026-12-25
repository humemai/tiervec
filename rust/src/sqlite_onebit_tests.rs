//! Issue #803 in the SQLite adapter: which segments get the 1-bit records, by the rule of the tier, and what a search with them answers.

use super::*;
use crate::config::MergeMode;
use crate::rabitq::records::{MIN_DIM, MIN_ROWS};

const DIM: usize = MIN_DIM;
const N: i64 = MIN_ROWS as i64 + 500;

fn noise(x: &mut u64) -> f32 {
    *x ^= *x << 13;
    *x ^= *x >> 7;
    *x ^= *x << 17;
    (*x >> 40) as f32 / (1u64 << 24) as f32 - 0.5
}

/// a row of one of 40 clusters
fn vector(id: i64) -> Vec<f32> {
    let mut center = (id as u64 % 40).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    let mut own = (id as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ 0x94D0_49BB_1331_11EB;
    (0..DIM)
        .map(|_| noise(&mut center) + 0.7 * noise(&mut own))
        .collect()
}

/// `only`: codes only (`graph.sq8Only`); else codes in memory and a rescore from the host column
fn config(only: bool, walk: bool) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 12;
    c.graph.ef_construction = 80;
    c.graph.sq8 = true;
    c.graph.sq8_only = only;
    c.build_threads = 2;
    c.tail_limit = 1_000_000;
    c.merge_mode = MergeMode::Insert;
    c.merge_trigger_ratio = 0.0;
    c.max_segments = 1;
    c.one_bit_walk = walk;
    c
}

fn put(c: &Connection, ids: std::ops::Range<i64>) {
    let tx = c.unchecked_transaction().unwrap();
    for id in ids {
        let blob: Vec<u8> = vector(id).iter().flat_map(|x| x.to_le_bytes()).collect();
        tx.execute("INSERT INTO h (id, v) VALUES (?1, ?2)", params![id, blob])
            .unwrap();
    }
    tx.commit().unwrap();
}

fn sealed(only: bool) -> (Connection, SqliteIndex) {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let cfg = config(only, true);
    let ix = SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, cfg).unwrap();
    put(&c, 0..N);
    assert!(ix.seal(&c).unwrap());
    (c, ix)
}

/// the one segment of the index, as a search of this handle gets it
fn segment(c: &Connection, ix: &SqliteIndex) -> Arc<Segment> {
    let mut all = ix.segments(c, &mut || false).unwrap().unwrap();
    assert_eq!(all.len(), 1);
    all.pop().unwrap().1
}

/// the records of each row by id
fn records(c: &Connection, ix: &SqliteIndex) -> HashMap<i64, Vec<u8>> {
    let seg = segment(c, ix);
    let guard = seg.one_bit.load();
    let one = guard.as_ref().as_ref().expect("records");
    let rows = seg.ids.iter().enumerate();
    rows.map(|(r, &id)| (id, one.rows.row(r).to_vec()))
        .collect()
}

/// per query the hits
fn answers(c: &Connection, ix: &SqliteIndex, p: &SearchParams<'_>) -> Vec<Vec<Hit>> {
    let mut s = Scratch::new();
    (0..40)
        .map(|q| ix.search(c, &vector(1_000_000 + q), p, &mut s).unwrap())
        .collect()
}

/// the share of the exact top 10 that `got` holds
fn recall(got: &[Vec<Hit>]) -> f64 {
    let unit = |v: Vec<f32>| {
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.into_iter().map(|x| x / n).collect::<Vec<_>>()
    };
    let rows: Vec<Vec<f32>> = (0..N).map(|id| unit(vector(id))).collect();
    let mut found = 0;
    for (q, hits) in got.iter().enumerate() {
        let query = unit(vector(1_000_000 + q as i64));
        let mut all: Vec<(f32, i64)> = rows
            .iter()
            .enumerate()
            .map(|(id, r)| (r.iter().zip(&query).map(|(a, b)| a * b).sum(), id as i64))
            .collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        found += all[..10]
            .iter()
            .filter(|(_, id)| hits.iter().any(|h| h.id == *id))
            .count();
    }
    found as f64 / (got.len() * 10) as f64
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn codes_only_has_records_after_a_seal_and_after_an_open() {
    let (c, ix) = sealed(true);
    let built = records(&c, &ix);
    let read = SqliteIndex::open(&c, "ix", config(true, true)).unwrap();
    assert!(
        records(&c, &read) == built,
        "the same records after an open"
    );
    let off = SqliteIndex::open(&c, "ix", config(true, false)).unwrap();
    assert!(segment(&c, &off).one_bit.load().is_none());

    let p = SearchParams::new(10, 120).compact_ef(120);
    let (with, without) = (answers(&c, &read, &p), answers(&c, &off, &p));
    let (a, b) = (recall(&with), recall(&without));
    assert!(a >= b - 0.01, "recall {a} with records, {b} without");
    // a hit of both has the same score, that of the 8-bit codes
    for (x, y) in with.iter().zip(&without) {
        for h in x {
            assert!(y.iter().all(|o| o.id != h.id || o.score == h.score));
        }
    }
    assert!(recall(&answers(&c, &read, &read.default_params(10))) >= 0.9);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn codes_rescored_from_a_host_column_have_no_records() {
    let (c, ix) = sealed(false);
    assert!(segment(&c, &ix).one_bit.load().is_none());
    let read = SqliteIndex::open(&c, "ix", config(false, true)).unwrap();
    assert!(segment(&c, &read).one_bit.load().is_none());
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_merge_makes_records() {
    for mode in [MergeMode::Insert, MergeMode::Rebuild] {
        a_merge_in(mode);
    }
}

fn a_merge_in(mode: MergeMode) {
    let (c, _) = sealed(true);
    let mut cfg = config(true, true);
    cfg.merge_mode = mode;
    let ix = SqliteIndex::open(&c, "ix", cfg.clone()).unwrap();
    c.execute("DELETE FROM h WHERE id % 9 = 0", []).unwrap();
    put(&c, N..N + 300);
    assert!(ix.seal(&c).unwrap());
    let mut plan = ix.prepare_merge(&c, false).unwrap().expect("a merge");
    assert_eq!(plan.inserted().is_some(), mode == MergeMode::Insert);
    // staged, as `maintain` does: the handle then gets the segment that the plan built, not one read from the database
    assert!(ix.stage_merge(&c, &mut plan).unwrap());
    assert!(ix.publish_merge(&c, &plan).unwrap());
    let reads = ix.image_reads();
    let rows = segment(&c, &ix).ids.len();
    let made = records(&c, &ix);
    assert_eq!(made.len(), rows);
    assert_eq!(ix.image_reads(), reads, "the built segment was handed over");
    let read = SqliteIndex::open(&c, "ix", cfg).unwrap();
    assert!(records(&c, &read) == made, "as a handle that reads it");
}

/// `MergeMode::Grow`: a growth carries the records and codes the rows that it wrote, and a handle that reads the image and the deltas, all
/// at once or one after the other, has the same ones.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_growth_and_its_deltas_keep_the_records() {
    let grow = |walk| {
        let mut cfg = config(true, walk);
        cfg.merge_mode = MergeMode::Grow;
        cfg
    };
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let ix = SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, grow(true)).unwrap();
    put(&c, 0..N);
    assert!(ix.seal(&c).unwrap());
    let follower = SqliteIndex::open(&c, "ix", grow(true)).unwrap();
    assert!(records(&c, &follower) == records(&c, &ix));
    for round in 0..3 {
        // new rows, and rows with another vector, which take the places that they had
        put(&c, N + 100 * round..N + 100 * (round + 1));
        for id in 40 * round..40 * (round + 1) {
            let v: Vec<u8> = (vector(500_000 + id).iter())
                .flat_map(|x| x.to_le_bytes())
                .collect();
            c.execute("UPDATE h SET v = ?2 WHERE id = ?1", params![id, v])
                .unwrap();
        }
        assert!(ix.seal(&c).unwrap());
        let grown = records(&c, &ix);
        assert_eq!(grown.len() as i64, N + 100 * (round + 1));
        assert!(records(&c, &follower) == grown, "delta after delta");
        let read = SqliteIndex::open(&c, "ix", grow(true)).unwrap();
        assert!(records(&c, &read) == grown, "the image and all deltas");
        // the codes of the records are those of the rows as they are now
        let seg = segment(&c, &read);
        let mean = &seg.sq8.as_ref().unwrap().mean;
        assert!(!mean.is_empty());
        let plan = read.one_bit_plan(seg.info().n).unwrap();
        assert!(seg.make_one_bit(plan, &|| false));
        assert!(records(&c, &read) == grown, "as coded from all rows");
    }
    let deltas: i64 = c
        .query_row("SELECT count(*) FROM ix_tv_delta", [], |r| r.get(0))
        .unwrap();
    assert!(deltas > 0, "the seals grew the segment");
    let off = SqliteIndex::open(&c, "ix", grow(false)).unwrap();
    assert!(segment(&c, &off).one_bit.load().is_none());
    let p = SearchParams::new(10, 120).compact_ef(120);
    let (with, without) = (answers(&c, &follower, &p), answers(&c, &off, &p));
    let same = (with.iter().flatten())
        .zip(without.iter().flatten())
        .filter(|(a, b)| a.id == b.id)
        .count();
    assert!(
        same >= 380,
        "{same} of 400 hits are those of the 8-bit walk"
    );
}

/// A segment that grows to the size from which records pay gets them, in the handle that grew it and in one that reads it.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_segment_that_grows_past_the_smallest_size_gets_records() {
    let mut cfg = config(true, true);
    cfg.merge_mode = MergeMode::Grow;
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let ix = SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, cfg.clone());
    let ix = ix.unwrap();
    let small = MIN_ROWS as i64 - 100;
    put(&c, 0..small);
    assert!(ix.seal(&c).unwrap());
    assert!(segment(&c, &ix).one_bit.load().is_none());
    put(&c, small..small + 200);
    assert!(ix.seal(&c).unwrap());
    let read = SqliteIndex::open(&c, "ix", cfg).unwrap();
    assert_eq!(records(&c, &ix).len() as i64, small + 200);
    assert!(records(&c, &read) == records(&c, &ix));
}
