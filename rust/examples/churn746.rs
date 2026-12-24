//! End-to-end check of issue #746 (not part of the library): a merge through the SQLite adapter while rows change, against the same merge
//! with no change. Two halves of `--n` clustered rows are sealed (and measured), the database is copied, and the two inputs are merged: copy
//! A alone, copy B while a second connection updates and deletes rows at `--rate` a second. Each result is searched with the default
//! parameters of the index (`default_params`, no effort named) and scored against an exact scan of its own host table.
//!
//! ```text
//! cargo run --release --features sqlite-bundled --example churn746 -- --dir DIR --n 120000 --dim 64 --m 8 --rate 200
//! ```
#[cfg(feature = "sqlite")]
fn main() {
    driver::main()
}
#[cfg(not(feature = "sqlite"))]
fn main() {}

#[cfg(feature = "sqlite")]
mod driver {
    use rusqlite::{Connection, params};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    use tiervec::{Config, Metric, Scratch, SqliteIndex};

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
        fn normal(&mut self) -> f32 {
            (self.unit() + self.unit() + self.unit() + self.unit() - 2.0) * 1.73
        }
    }

    fn vector(rng: &mut Rng, c: u64, dim: usize) -> Vec<f32> {
        let mut centre = Rng(c.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        (0..dim)
            .map(|_| centre.normal() * 0.35 + rng.normal())
            .collect()
    }

    fn blob(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn arg<T: std::str::FromStr>(name: &str, default: T) -> T {
        let a: Vec<String> = std::env::args().collect();
        a.iter()
            .position(|x| x == name)
            .and_then(|i| a.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    }

    fn config(m: u32) -> Config {
        let mut cfg = Config::defaults();
        cfg.graph.sq8 = true;
        cfg.graph.m = m;
        cfg.build_threads = 4;
        cfg.max_segments = 1000;
        cfg.tail_limit = 10_000_000;
        cfg.hard_tail_factor = 100;
        cfg
    }

    fn live(c: &Connection, dim: usize) -> Vec<(i64, Vec<f32>)> {
        let mut st = c.prepare("SELECT id, v FROM h ORDER BY id").unwrap();
        st.query_map([], |r| {
            let b: Vec<u8> = r.get(1)?;
            Ok((
                r.get::<_, i64>(0)?,
                b.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|x| f32::from_le_bytes(*x))
                    .collect::<Vec<f32>>(),
            ))
        })
        .unwrap()
        .map(|x| x.unwrap())
        .filter(|(_, v)| v.len() == dim)
        .collect()
    }

    fn recall(c: &Connection, ix: &SqliteIndex, dim: usize, queries: &[Vec<f32>]) -> f64 {
        let rows = live(c, dim);
        let params = ix.default_params(10);
        let mut sc = Scratch::new();
        let mut hit = 0;
        for q in queries {
            let mut scored: Vec<(f32, i64)> = rows
                .iter()
                .map(|(id, v)| (v.iter().zip(q).map(|(a, b)| (a - b) * (a - b)).sum(), *id))
                .collect();
            scored.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let truth: Vec<i64> = scored.iter().take(10).map(|s| s.1).collect();
            hit += ix
                .search(c, q, &params, &mut sc)
                .unwrap()
                .iter()
                .filter(|h| truth.contains(&h.id))
                .count();
        }
        hit as f64 / (10 * queries.len()) as f64
    }

    pub fn main() {
        let dir = std::path::PathBuf::from(arg("--dir", String::from(".")));
        let n: usize = arg("--n", 120_000);
        let dim: usize = arg("--dim", 64);
        let m: u32 = arg("--m", 8);
        let rate: u64 = arg("--rate", 200);
        let clusters = 300u64;
        std::fs::create_dir_all(&dir).unwrap();
        let (fa, fb) = (dir.join("a.db"), dir.join("b.db"));
        for f in ["a.db", "a.db-journal", "b.db", "b.db-journal"] {
            let _ = std::fs::remove_file(dir.join(f));
        }
        let mut rng = Rng(7);
        {
            let c = Connection::open(&fa).unwrap();
            c.execute_batch(
                "PRAGMA synchronous=OFF; CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)",
            )
            .unwrap();
            let ix =
                SqliteIndex::create_over(&c, "ix", "h", "v", dim, Metric::L2, config(m)).unwrap();
            for half in 0..2 {
                let tx = c.unchecked_transaction().unwrap();
                for i in 0..n / 2 {
                    let id = (half * (n / 2) + i) as i64;
                    let v = {
                        let c = rng.next() % clusters;
                        vector(&mut rng, c, dim)
                    };
                    tx.execute(
                        "INSERT INTO h (id, v) VALUES (?1, ?2)",
                        params![id, blob(&v)],
                    )
                    .unwrap();
                }
                tx.commit().unwrap();
                assert!(ix.seal(&c).unwrap());
            }
            println!("inputs: {:?}", ix.segments_measured(&c).unwrap());
            if arg("--probe", 0) == 1 {
                return;
            }
        }
        std::fs::copy(&fa, &fb).unwrap();
        let queries: Vec<Vec<f32>> = (0..300)
            .map(|_| {
                let c = rng.next() % clusters;
                vector(&mut rng, c, dim)
            })
            .collect();
        for (label, file, churn) in [("no change", &fa, false), ("changing", &fb, true)] {
            let c = Connection::open(file).unwrap();
            c.busy_timeout(Duration::from_secs(60)).unwrap();
            c.execute_batch("PRAGMA synchronous=OFF").unwrap();
            let ix = SqliteIndex::open(&c, "ix", config(m)).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let changed = Arc::new(AtomicUsize::new(0));
            let writer = churn.then(|| {
                let (stop, changed, file) = (stop.clone(), changed.clone(), file.clone());
                std::thread::spawn(move || {
                    let w = Connection::open(file).unwrap();
                    w.busy_timeout(Duration::from_secs(60)).unwrap();
                    w.execute_batch("PRAGMA synchronous=OFF").unwrap();
                    let mut rng = Rng(99);
                    let start = Instant::now();
                    let mut i = 0u64;
                    while !stop.load(Ordering::Relaxed) {
                        let due = start + Duration::from_micros(i * 1_000_000 / rate.max(1));
                        std::thread::sleep(due.saturating_duration_since(Instant::now()));
                        i += 1;
                        let id = (rng.next() % n as u64) as i64;
                        // 60% updates, 40% deletes of a live row of the inputs
                        let done = if rng.next() % 10 < 6 {
                            let v = {
                                let c = rng.next() % clusters;
                                vector(&mut rng, c, dim)
                            };
                            w.execute("UPDATE h SET v = ?2 WHERE id = ?1", params![id, blob(&v)])
                        } else {
                            w.execute("DELETE FROM h WHERE id = ?1", [id])
                        };
                        if done.map(|c| c > 0).unwrap_or(false) {
                            changed.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                })
            });
            let t = Instant::now();
            let plan = ix.prepare_merge(&c, true).unwrap().unwrap();
            stop.store(true, Ordering::Relaxed);
            if let Some(w) = writer {
                w.join().unwrap();
            }
            let secs = t.elapsed().as_secs_f64();
            let published = ix.publish_merge(&c, &plan).unwrap();
            let seg = ix.segments_measured(&c).unwrap();
            let r = recall(&c, &ix, dim, &queries);
            println!(
                "{label}: merge {secs:.1} s, rows changed during it {}, published {published}, segments {seg:?}, recall@10 at the default parameters {r:.4}",
                changed.load(Ordering::Relaxed)
            );
        }
    }
}
