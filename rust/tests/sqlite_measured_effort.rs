//! Issue #746: a segment of the SQLite adapter that walks on codes and has at least `MEASURE_MIN_ROWS` rows keeps the effort that its build
//! measured; a smaller one keeps none. A merge that builds from all rows measures the segment that it makes, and a merge that keeps the
//! graph carries the number over until enough rows have changed (issue #810). Run with `--features sqlite-bundled`.
#![cfg(feature = "sqlite")]

use rusqlite::Connection;
use tiervec::{
    Config, EFFORTS, MEASURE_MIN_ROWS, MergeMode, Metric, REMEASURE_SHARE, Scratch, SearchParams,
    SqliteIndex,
};

const DIM: usize = 8;

fn fill(c: &Connection, from: i64, to: i64) {
    let mut state = 11u64 + from as u64;
    let tx = c.unchecked_transaction().unwrap();
    {
        let mut st = tx.prepare("INSERT INTO h (id, v) VALUES (?1, ?2)").unwrap();
        for id in from..to {
            let blob: Vec<u8> = (0..DIM)
                .flat_map(|_| {
                    state = state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    ((state >> 40) as f32 / (1u64 << 24) as f32).to_le_bytes()
                })
                .collect();
            st.execute(rusqlite::params![id, blob]).unwrap();
        }
    }
    tx.commit().unwrap();
}

fn index(c: &Connection, tail_limit: u32) -> SqliteIndex {
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.build_threads = 2;
    cfg.tail_limit = tail_limit;
    cfg.hard_tail_factor = 100;
    SqliteIndex::create_over(c, "ix", "h", "v", DIM, Metric::L2, cfg).unwrap()
}

#[test]
fn a_segment_below_the_least_rows_is_not_measured() {
    let c = Connection::open_in_memory().unwrap();
    let ix = index(&c, 100_000);
    fill(&c, 0, MEASURE_MIN_ROWS as i64 - 1);
    while ix.tail_rows(&c).unwrap() > 0 {
        assert!(ix.seal(&c).unwrap());
    }
    assert_eq!(
        ix.segments_measured(&c).unwrap(),
        [(MEASURE_MIN_ROWS - 1, 0)]
    );
}

#[test]
fn a_seal_and_a_merge_keep_the_effort_of_their_own_segment() {
    let c = Connection::open_in_memory().unwrap();
    let ix = index(&c, 100_000);
    fill(&c, 0, 30_000);
    assert!(ix.seal(&c).unwrap());
    fill(&c, 30_000, 70_000);
    assert!(ix.seal(&c).unwrap());
    let before = ix.segments_measured(&c).unwrap();
    assert_eq!(before[0], (30_000, 0));
    assert_eq!(before[1].0, 40_000);
    assert_eq!(before[1].1, 0, "40,000 rows is below the least");
    ix.maintain(&c).unwrap();
    let after = ix.segments_measured(&c).unwrap();
    assert_eq!(after.len(), 1, "{after:?}");
    assert_eq!(after[0].0, 70_000);
    assert!(EFFORTS.contains(&(after[0].1 as usize)), "{after:?}");
    // the default search uses it, a named one does not; both answer
    let mut s = Scratch::new();
    let q = vec![0.5f32; DIM];
    assert_eq!(
        ix.search(&c, &q, &ix.default_params(10), &mut s)
            .unwrap()
            .len(),
        10
    );
    let named = SearchParams::new(10, 200).compact_ef(80);
    assert_eq!(ix.search(&c, &q, &named, &mut s).unwrap().len(), 10);
}

/// the recall@10 of the default search over 100 queries, against an exact scan of the host table
fn recall(c: &Connection, ix: &SqliteIndex) -> f64 {
    let mut st = c.prepare("SELECT id, v FROM h").unwrap();
    let rows: Vec<(i64, Vec<f32>)> = st
        .query_map([], |r| {
            let b: Vec<u8> = r.get(1)?;
            let v = b.as_chunks::<4>().0.iter().map(|x| f32::from_le_bytes(*x));
            Ok((r.get(0)?, v.collect()))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut s = Scratch::new();
    let mut found = 0;
    for q in 0..100 {
        // a row of the table moved a little
        let q: Vec<f32> = rows[q * 601].1.iter().map(|x| x + 0.01).collect();
        let mut near: Vec<(f32, i64)> = rows
            .iter()
            .map(|(id, v)| (v.iter().zip(&q).map(|(a, b)| (a - b) * (a - b)).sum(), *id))
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let hits = ix.search(c, &q, &ix.default_params(10), &mut s).unwrap();
        found += hits
            .iter()
            .filter(|h| near[..10].iter().any(|n| n.1 == h.id))
            .count();
    }
    found as f64 / 1000.0
}

/// seals the new rows and merges them into the graph of the large segment; returns what that segment says of its effort
fn insert_merge(c: &Connection, ix: &SqliteIndex) -> (usize, u32, u32) {
    assert!(ix.seal(c).unwrap());
    let plan = ix.prepare_merge(c, true).unwrap().unwrap();
    assert!(ix.publish_merge(c, &plan).unwrap());
    measured(c, ix)
}

/// rows, effort, and changed rows of the one segment
fn measured(c: &Connection, ix: &SqliteIndex) -> (usize, u32, u32) {
    let s = ix.segment_stats(c).unwrap();
    assert_eq!(s.len(), 1, "{s:?}");
    (s[0].rows, s[0].effort, s[0].changed_since_measured)
}

/// issue #810: a merge that copies a graph keeps its effort over a small change, counts the changed rows in the segment (so that a new
/// handle still knows them), and measures again past the share
#[test]
fn an_insert_merge_keeps_the_effort_until_enough_rows_changed() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.build_threads = 2;
    cfg.tail_limit = 200_000;
    cfg.hard_tail_factor = 100;
    cfg.merge_mode = MergeMode::Insert;
    let ix = SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::L2, cfg.clone()).unwrap();
    fill(&c, 0, 60_000);
    assert!(ix.seal(&c).unwrap());
    let (_, effort, changed) = measured(&c, &ix);
    assert!(EFFORTS.contains(&(effort as usize)));
    assert_eq!(changed, 0);

    // 2,000 rows added and 500 removed
    fill(&c, 60_000, 62_000);
    c.execute("DELETE FROM h WHERE id < 500", []).unwrap();
    assert_eq!(insert_merge(&c, &ix), (61_500, effort, 2_500));
    assert!(recall(&c, &ix) >= 0.95);

    // the count is in the segment, so a new handle adds to it
    drop(ix);
    let ix = SqliteIndex::open(&c, "ix", cfg).unwrap();
    assert_eq!(measured(&c, &ix), (61_500, effort, 2_500));
    fill(&c, 62_000, 63_000);
    assert_eq!(insert_merge(&c, &ix), (62_500, effort, 3_500));

    // past the share: measured again, and the count starts anew
    // the rows that take the changed share of the segment past `REMEASURE_SHARE`: 62,500 rows now, of which 3,500 changed
    let more = ((REMEASURE_SHARE * 62_500.0 - 3_500.0) / (1.0 - REMEASURE_SHARE)) as i64 + 1_000;
    fill(&c, 63_000, 63_000 + more);
    let (rows, again, changed) = insert_merge(&c, &ix);
    assert_eq!(rows, 62_500 + more as usize);
    assert!(EFFORTS.contains(&(again as usize)));
    assert_eq!(changed, 0);
    assert!(recall(&c, &ix) >= 0.95);
}

/// a database with a measured segment of 60,000 rows and a sealed one of 7,000 (over the share that makes `maintain` merge them)
fn two_segments(mode: MergeMode) -> (Connection, SqliteIndex, u32) {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.build_threads = 2;
    cfg.tail_limit = 200_000;
    cfg.hard_tail_factor = 100;
    cfg.merge_mode = mode;
    let ix = SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::L2, cfg).unwrap();
    fill(&c, 0, 60_000);
    assert!(ix.seal(&c).unwrap());
    let (_, effort, _) = measured(&c, &ix);
    fill(&c, 60_000, 67_000);
    assert!(ix.seal(&c).unwrap());
    (c, ix, effort)
}

/// issue #810: `maintain` writes the image of a merge before its publish, and the publish counts the bytes: a segment that keeps an effort
/// has a longer footer, and its merge is published
#[test]
fn a_staged_merge_that_keeps_the_effort_is_published() {
    let (c, ix, effort) = two_segments(MergeMode::Insert);
    assert_eq!(ix.maintain(&c).unwrap().merged, 1);
    assert_eq!(measured(&c, &ix), (67_000, effort, 7_000));
}

/// issue #810: the same for a merge whose own measurement cannot be made, which is marked to be measured again
#[cfg(feature = "sqlite-bundled")]
#[test]
fn a_staged_merge_that_could_not_be_measured_is_published() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let (mut c, ix, effort) = two_segments(MergeMode::Rebuild);
    // The statements that read the host vectors come one after another: those of the merge's own read, then the one that reads them again
    // to measure. Let the first `allowed` through and give every later one NULL. While the merge's own read is among the later ones the
    // merge is refused before it builds and changes nothing, so the least `allowed` that merges hides the vectors from the measurement alone
    let merged = (1..=8).find_map(|allowed| {
        let mut reads = 0;
        c.authorizer(Some(move |ctx: AuthContext<'_>| match ctx.action {
            AuthAction::Read {
                table_name: "h",
                column_name: "v",
            } => {
                reads += 1;
                if reads <= allowed {
                    Authorization::Allow
                } else {
                    Authorization::Ignore
                }
            }
            _ => Authorization::Allow,
        }))
        .unwrap();
        ix.maintain(&c).ok().map(|done| done.merged)
    });
    c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    assert_eq!(merged, Some(1));
    assert_eq!(measured(&c, &ix), (67_000, effort, u32::MAX));
}
