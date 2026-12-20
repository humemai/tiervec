//! The search effort that the library carries (`SqliteIndex::default_params`, from `Config::defaults()`) keeps recall@10 at 0.95 or more
//! while rows are added, replaced and deleted, with L2 and with cosine (issue #736). Run with `--features sqlite-bundled`.
//!
//! The stream is seeded and the builds run on one thread, so a run is the same on every machine. It makes seals and merges (a small tail
//! limit), hides rows in the segments (updates and deletes), and compares each answer with the exact top 10 of the live rows. The vectors
//! are not unit length and have clusters, as the embeddings of the benchmark do; the data is generated, so this test does not stand in for
//! the measurement on real vectors (`research/723-reuse`, `docs/TIER-POLICY.md`).
#![cfg(feature = "sqlite")]

use rusqlite::Connection;
use tiervec::{Config, Metric, Scratch, SqliteIndex};

const DIM: usize = 48;
const CLUSTERS: u64 = 30;
const START: i64 = 6000;
const ROUNDS: usize = 6;
const CHANGES: usize = 1200;
const QUERIES: usize = 400; // with 60 the error of one round is about 0.01, more than the margin over 0.95

/// a small seeded generator (xorshift64*), so the stream does not depend on a crate
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    /// roughly normal: the sum of four uniforms, centred
    fn normal(&mut self) -> f32 {
        (self.unit() + self.unit() + self.unit() + self.unit() - 2.0) * 1.73
    }
}

/// a vector of cluster `c`: the centre of the cluster, a spread inside it, and a length that varies from row to row
fn vector(rng: &mut Rng, c: u64) -> Vec<f32> {
    let mut centre = Rng(c.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let scale = 0.8 + 0.4 * rng.unit();
    (0..DIM)
        .map(|_| (centre.normal() * 0.35 + rng.normal() * 1.0) * scale)
        .collect()
}

fn blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn exact(rows: &[(i64, Vec<f32>)], q: &[f32], metric: Metric) -> Vec<i64> {
    let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    let mut scored: Vec<(f32, i64)> = rows
        .iter()
        .map(|(id, v)| {
            let s = match metric {
                Metric::L2 => -v.iter().zip(q).map(|(a, b)| (a - b) * (a - b)).sum::<f32>(),
                _ => v.iter().zip(q).map(|(a, b)| a * b).sum::<f32>() / (norm(v) * norm(q)),
            };
            (s, *id)
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().take(10).map(|s| s.1).collect()
}

/// recall@10 at the end of each round, the least over the rounds, and the work done: seals, merges, and the most rows hidden in a segment
fn run(metric: Metric, seed: u64) -> (Vec<f64>, usize, usize) {
    let mut rng = Rng(seed);
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let mut live: Vec<(i64, Vec<f32>)> = Vec::new();
    for id in 1..=START {
        let v = {
            let c = rng.next() % CLUSTERS;
            vector(&mut rng, c)
        };
        c.execute(
            "INSERT INTO h (id, v) VALUES (?1, ?2)",
            rusqlite::params![id, blob(&v)],
        )
        .unwrap();
        live.push((id, v));
    }
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.build_threads = 1;
    // small enough that the stream seals and merges many times
    cfg.tail_limit = 250;
    let ix = SqliteIndex::create_over(&c, "ix", "h", "v", DIM, metric, cfg).unwrap();
    while ix.tail_rows(&c).unwrap() > 0 {
        assert!(ix.seal(&c).unwrap());
    }
    ix.maintain(&c).unwrap();
    let (mut sealed, mut merged, mut next) = (0, 0, START + 1);
    let mut recalls = Vec::new();
    let mut sc = Scratch::new();
    for _ in 0..ROUNDS {
        for step in 0..CHANGES {
            let r = rng.next() % 100;
            if r < 50 || live.len() < 100 {
                let v = {
                    let c = rng.next() % CLUSTERS;
                    vector(&mut rng, c)
                };
                c.execute(
                    "INSERT INTO h (id, v) VALUES (?1, ?2)",
                    rusqlite::params![next, blob(&v)],
                )
                .unwrap();
                live.push((next, v));
                next += 1;
            } else if r < 80 {
                let at = (rng.next() % live.len() as u64) as usize;
                let v = {
                    let c = rng.next() % CLUSTERS;
                    vector(&mut rng, c)
                };
                c.execute(
                    "UPDATE h SET v = ?2 WHERE id = ?1",
                    rusqlite::params![live[at].0, blob(&v)],
                )
                .unwrap();
                live[at].1 = v;
            } else {
                let at = (rng.next() % live.len() as u64) as usize;
                c.execute("DELETE FROM h WHERE id = ?1", [live[at].0])
                    .unwrap();
                live.swap_remove(at);
            }
            if step % 25 == 24 {
                let m = ix.maintain(&c).unwrap();
                (sealed, merged) = (sealed + m.sealed, merged + m.merged);
            }
        }
        let m = ix.maintain(&c).unwrap();
        (sealed, merged) = (sealed + m.sealed, merged + m.merged);
        let params = ix.default_params(10);
        let mut found = 0;
        for _ in 0..QUERIES {
            let q = {
                let c = rng.next() % CLUSTERS;
                vector(&mut rng, c)
            };
            let truth = exact(&live, &q, metric);
            let hits = ix.search(&c, &q, &params, &mut sc).unwrap();
            found += hits.iter().filter(|h| truth.contains(&h.id)).count();
        }
        recalls.push(found as f64 / (10 * QUERIES) as f64);
    }
    (recalls, sealed, merged)
}

#[test]
fn the_default_effort_holds_recall_under_updates_with_l2_and_cosine() {
    for metric in [Metric::L2, Metric::Cosine] {
        for seed in [1u64, 2] {
            let (recalls, sealed, merged) = run(metric, seed);
            assert!(
                sealed >= 10 && merged >= 3,
                "{metric:?} seed {seed}: the stream sealed {sealed} times and merged {merged} times"
            );
            let least = recalls.iter().cloned().fold(1.0, f64::min);
            assert!(
                least >= 0.95,
                "{metric:?} seed {seed}: recall@10 at the end of each round {recalls:?}"
            );
        }
    }
}
