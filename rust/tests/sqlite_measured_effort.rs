//! Issue #746: a segment of the SQLite adapter that walks on codes and has at least `MEASURE_MIN_ROWS` rows keeps the effort that its build
//! measured; a smaller one keeps none, and a merge measures the segment that it makes. Run with `--features sqlite-bundled`.
#![cfg(feature = "sqlite")]

use rusqlite::Connection;
use tiervec::{Config, EFFORTS, MEASURE_MIN_ROWS, Metric, Scratch, SearchParams, SqliteIndex};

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
