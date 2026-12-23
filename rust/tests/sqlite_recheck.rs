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
