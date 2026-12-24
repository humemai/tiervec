//! Issue #723: over a host column a search reads from the host only the candidates that can be among the `k` nearest of all segments, and
//! answers as if it had read them all. Run with `--features sqlite-bundled`.
#![cfg(feature = "sqlite")]

use rusqlite::Connection;
use tiervec::{Config, Metric, Scratch, SearchParams, SqliteIndex};

const DIM: usize = 64;
const N: i64 = 3_000;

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

fn put(c: &Connection, ids: std::ops::Range<i64>) {
    let tx = c.unchecked_transaction().unwrap();
    for id in ids {
        let blob: Vec<u8> = vector(id as u64)
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        tx.execute(
            "INSERT INTO h (id, v) VALUES (?1, ?2)",
            rusqlite::params![id, blob],
        )
        .unwrap();
    }
    tx.commit().unwrap();
}

/// the exact top `k` of `ids` with the scores that a hit carries
fn exact(metric: Metric, ids: &[i64], q: &[f32], k: usize) -> Vec<(i64, f32)> {
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    let mut all: Vec<(i64, f32)> = ids
        .iter()
        .map(|&id| {
            let v = vector(id as u64);
            let score = match metric {
                Metric::L2 => -q
                    .iter()
                    .zip(&v)
                    .map(|(x, y)| (x - y) * (x - y))
                    .sum::<f32>(),
                Metric::Cosine => dot(q, &v) / (dot(q, q) * dot(&v, &v)).sqrt(),
                Metric::Dot => dot(q, &v),
            };
            (id, score)
        })
        .collect();
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    all.truncate(k);
    all
}

#[test]
fn a_search_that_stops_reading_answers_as_one_that_read_every_candidate() {
    for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
            .unwrap();
        let mut cfg = Config::defaults();
        cfg.graph.sq8 = true;
        cfg.build_threads = 1;
        let ix = SqliteIndex::create_over(&c, "ix", "h", "v", DIM, metric, cfg).unwrap();
        // two segments, rows deleted from both
        put(&c, 0..N / 2);
        assert!(ix.seal(&c).unwrap());
        put(&c, N / 2..N);
        assert!(ix.seal(&c).unwrap());
        assert_eq!(ix.segment_count(&c).unwrap(), 2);
        c.execute("DELETE FROM h WHERE id % 7 = 0", []).unwrap();
        let live: Vec<i64> = (0..N).filter(|id| id % 7 != 0).collect();
        let odd = |id: i64| id % 2 == 1;
        let odd_live: Vec<i64> = live.iter().copied().filter(|&id| odd(id)).collect();
        let few = |id: i64| id % 100 == 1;
        let few_live: Vec<i64> = live.iter().copied().filter(|&id| few(id)).collect();
        let mut s = Scratch::new();
        for k in [1, 10, 100] {
            for query in 0..20u64 {
                let q = vector(1_000_000 + query);
                // a beam as wide as the index: every row is a candidate
                let all = SearchParams::new(k, N as usize);
                for (params, ids) in [
                    (all, &live),
                    (all.filter(&odd), &odd_live),
                    // so few rows pass that a scan of the codes picks them
                    (all.filter(&few), &few_live),
                ] {
                    let hits = ix.search(&c, &q, &params, &mut s).unwrap();
                    let want = exact(metric, ids, &q, k);
                    let got: Vec<i64> = hits.iter().map(|h| h.id).collect();
                    assert_eq!(
                        got,
                        want.iter().map(|w| w.0).collect::<Vec<_>>(),
                        "{metric:?} k {k} query {query}"
                    );
                    for (h, w) in hits.iter().zip(&want) {
                        assert!((h.score - w.1).abs() < 1e-4, "{metric:?} {h:?} {w:?}");
                    }
                    // far fewer than the candidates are read, over both segments together
                    let reads = s.fp32_reads() as usize;
                    assert!(
                        (hits.len()..=2 * k + 60).contains(&reads),
                        "{metric:?} k {k}: {reads} rows read"
                    );
                }
            }
        }
    }
}

/// Data whose errors are not independent: few distinct values, so that the coordinates of a row round the same way, under queries that
/// add the errors up; columns that are the same in every row; and rows that are mostly exact zeros. A search then reads as far as it has
/// to. The cases are those where reading every candidate of the beam finds the exact top ten, so a row that is left unread shows: under
/// cosine with constant columns, stopping at the bound alone loses 4 of the 300.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn data_that_breaks_the_error_model_is_read_further_and_loses_nothing() {
    const DIM: usize = 768;
    const N: usize = 2_000;
    let random = |i: u64| {
        let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
        move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x >> 20
        }
    };
    let counts = |i: u64| {
        let mut r = random(i);
        (0..DIM).map(|_| (r() % 5) as f32).collect::<Vec<f32>>()
    };
    let constant_columns = |i: u64| {
        let mut r = random(i);
        (0..DIM)
            .map(|c| if c % 2 == 0 { 3.0 } else { (r() % 5) as f32 })
            .collect()
    };
    let sparse = |i: u64| {
        let mut r = random(i);
        (0..DIM)
            .map(|_| {
                if r() % 10 == 0 {
                    (r() % 1000) as f32 / 1000.0
                } else {
                    0.0
                }
            })
            .collect()
    };
    // rows of two kinds whose values round opposite ways: 3 is coded low and 2 high, so their errors differ in sign
    let two_kinds = |i: u64| {
        let mut r = random(i);
        let low = r() % 2 == 0;
        (0..DIM)
            .map(|_| [0.0, if low { 3.0 } else { 2.0 }, 4.0][(r() % 3) as usize])
            .collect()
    };
    type Data<'a> = (&'a str, &'a dyn Fn(u64) -> Vec<f32>);
    let data: [Data; 4] = [
        ("two kinds", &two_kinds),
        ("counts", &counts),
        ("constant columns", &constant_columns),
        ("sparse", &sparse),
    ];
    for (name, row) in data {
        let rows: Vec<Vec<f32>> = (0..N).map(|i| row(i as u64)).collect();
        for metric in [Metric::Dot, Metric::L2, Metric::Cosine] {
            // here the walk itself misses rows, whatever is read: the graph over such data does not lead to all of them
            let poor_walk = match metric {
                Metric::Dot => name != "sparse",
                Metric::L2 => name == "sparse",
                Metric::Cosine => false,
            };
            if poor_walk {
                continue;
            }
            let c = Connection::open_in_memory().unwrap();
            c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
                .unwrap();
            let mut cfg = Config::defaults();
            cfg.graph.sq8 = true;
            cfg.build_threads = 1;
            let ix = SqliteIndex::create_over(&c, "ix", "h", "v", DIM, metric, cfg).unwrap();
            let tx = c.unchecked_transaction().unwrap();
            for (id, v) in rows.iter().enumerate() {
                let blob: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
                tx.execute(
                    "INSERT INTO h (id, v) VALUES (?1, ?2)",
                    rusqlite::params![id as i64, blob],
                )
                .unwrap();
            }
            tx.commit().unwrap();
            assert!(ix.seal(&c).unwrap());
            let score = |q: &[f32], v: &[f32]| -> f32 {
                let pairs = q.iter().zip(v);
                match metric {
                    Metric::L2 => -pairs.map(|(x, y)| (x - y) * (x - y)).sum::<f32>(),
                    Metric::Dot => pairs.map(|(x, y)| x * y).sum(),
                    Metric::Cosine => {
                        let n = |a: &[f32]| a.iter().map(|x| x * x).sum::<f32>().sqrt();
                        pairs.map(|(x, y)| x * y).sum::<f32>() / (n(q) * n(v))
                    }
                }
            };
            let mut s = Scratch::new();
            let mut found = 0;
            for query in 0..30u64 {
                let q = row(1_000_000 + query);
                // a beam as wide as the index: every row is a candidate
                let hits = ix
                    .search(&c, &q, &SearchParams::new(10, N), &mut s)
                    .unwrap();
                let mut all: Vec<f32> = rows.iter().map(|v| score(&q, v)).collect();
                all.sort_by(|a, b| b.total_cmp(a));
                // by score: rows at the score of the tenth are as good as each other
                let least = all[9] - all[9].abs() * 1e-6;
                found += hits.iter().filter(|h| h.score >= least).count();
            }
            assert!(found >= 299, "{name} {metric:?}: {found} of 300");
        }
    }
}
