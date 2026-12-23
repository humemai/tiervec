//! What a search costs right after one write, against a search with nothing changed, for a tail of 0 to 5,000 rows over one sealed
//! segment (the SQLite adapter), and what a write costs. Generated vectors of 768 dimensions. A measurement, not a test.
//! `cargo run --release --features search-profile --example tail_reread -- <empty dir> [sealed rows]`

use std::path::Path;
use std::time::Instant;

use rusqlite::{Connection, params};
use tiervec::{Config, Metric, Scratch, SearchParams, SqliteIndex, profile};

const DIM: usize = 768;
const REPEATS: usize = 40;

fn next(x: &mut u64) -> u64 {
    *x ^= *x << 13;
    *x ^= *x >> 7;
    *x ^= *x << 17;
    *x
}

fn uniform(x: &mut u64) -> f32 {
    (next(x) >> 40) as f32 / (1u64 << 24) as f32 - 0.5
}

/// a vector near one of 200 centres
fn vector(seed: u64) -> Vec<f32> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut c = (next(&mut x) % 200).wrapping_mul(0xD1B5_4A32_D192_ED03) | 1;
    (0..DIM)
        .map(|_| uniform(&mut c) + 0.5 * uniform(&mut x))
        .collect()
}

fn blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn config(host: bool) -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = host;
    cfg.tail_limit = 10_000;
    cfg
}

fn open(path: &Path) -> Connection {
    let c = Connection::open(path).unwrap();
    c.pragma_update(None, "journal_mode", "WAL").unwrap();
    c.pragma_update(None, "synchronous", "NORMAL").unwrap();
    c
}

fn write(ix: &SqliteIndex, c: &Connection, host: bool, id: i64, seed: u64) {
    if host {
        c.prepare_cached(
            "INSERT INTO h (id, v) VALUES (?1, ?2) ON CONFLICT (id) DO UPDATE SET v = excluded.v",
        )
        .unwrap()
        .execute(params![id, blob(&vector(seed))])
        .unwrap();
    } else {
        ix.add(c, id, &vector(seed)).unwrap();
    }
}

fn delete(ix: &SqliteIndex, c: &Connection, host: bool, id: i64) {
    if host {
        c.execute("DELETE FROM h WHERE id = ?1", [id]).unwrap();
    } else {
        ix.delete(c, id).unwrap();
    }
}

/// the mean of a part over the searches at or below the median
fn part(report: &str, name: &str) -> f64 {
    let at = report.find(&format!("\"{name}\":")).unwrap() + name.len() + 3;
    let rest = &report[at..];
    let end = rest.find([',', '}']).unwrap();
    rest[..end].parse().unwrap()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = Path::new(&args[1]);
    let sealed: i64 = args.get(2).map_or(20_000, |s| s.parse().unwrap());
    for host in [true, false] {
        let mode = if host { "host column" } else { "own vectors" };
        let base = dir.join(format!("base-{host}.db"));
        {
            let c = open(&base);
            let ix = if host {
                c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
                    .unwrap();
                SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, config(host))
                    .unwrap()
            } else {
                SqliteIndex::create(&c, "ix", DIM, Metric::Cosine, config(host)).unwrap()
            };
            c.execute_batch("BEGIN").unwrap();
            for id in 1..=sealed {
                write(&ix, &c, host, id, id as u64);
            }
            c.execute_batch("COMMIT").unwrap();
            assert!(ix.seal(&c).unwrap());
            c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        }
        for tail in [0i64, 500, 2000, 5000] {
            let path = dir.join(format!("t{tail}-{host}.db"));
            std::fs::copy(&base, &path).unwrap();
            let c = open(&path);
            let ix = SqliteIndex::open(&c, "ix", config(host)).unwrap();
            c.execute_batch("BEGIN").unwrap();
            for id in sealed + 1..=sealed + tail {
                write(&ix, &c, host, id, id as u64);
            }
            c.execute_batch("COMMIT").unwrap();
            assert_eq!(ix.tail_rows(&c).unwrap() as i64, tail);
            let p = SearchParams::new(10, 100);
            let mut scratch = Scratch::new();
            let mut search = |seed: u64| {
                ix.search(&c, &vector(seed), &p, &mut scratch).unwrap();
            };
            search(1);
            let mut x = 7u64;
            for after_write in [true, false] {
                profile::reset();
                let read = ix.tail_vectors_read();
                for i in 0..REPEATS {
                    if after_write {
                        if tail == 0 {
                            delete(&ix, &c, host, 1 + i as i64);
                        } else {
                            let id = sealed + 1 + (next(&mut x) % tail as u64) as i64;
                            write(&ix, &c, host, id, 1_000_000 + i as u64);
                        }
                    }
                    search(2_000_000 + i as u64);
                    profile::commit();
                }
                let r = profile::report();
                let r = &r[..r.find("\"slowest_1pct\"").unwrap()];
                let what = if after_write {
                    "after one write"
                } else {
                    "nothing changed"
                };
                let read = (ix.tail_vectors_read() - read) as f64 / REPEATS as f64;
                println!(
                    "{mode} | tail {tail} | {what} | read {read:.2} | total {:.0} us | probe {:.0} | tail_read {:.0} | segments {:.0} | hidden {:.0} | flat_scan {:.0} | graph {:.0} | end {:.0}",
                    part(r, "total_us"),
                    part(r, "probe_us"),
                    part(r, "tail_read_us"),
                    part(r, "segments_us"),
                    part(r, "hidden_us"),
                    part(r, "flat_scan_us"),
                    part(r, "graph_us"),
                    part(r, "end_us"),
                );
            }
        }
        // what the publish of a seal costs, its image staged before it: the time that it holds the write lock
        for tail in [2000i64, 5000] {
            let mut times = Vec::new();
            for run in 0..5 {
                let path = dir.join(format!("p-{host}-{tail}-{run}.db"));
                std::fs::copy(&base, &path).unwrap();
                let c = open(&path);
                let ix = SqliteIndex::open(&c, "ix", config(host)).unwrap();
                c.execute_batch("BEGIN").unwrap();
                for id in sealed + 1..=sealed + tail {
                    write(&ix, &c, host, id, id as u64);
                }
                c.execute_batch("COMMIT").unwrap();
                let mut plan = ix.prepare_seal(&c).unwrap().unwrap();
                assert!(ix.stage_seal(&c, &mut plan).unwrap());
                let t = Instant::now();
                assert!(ix.publish(&c, &plan).unwrap());
                times.push(t.elapsed().as_secs_f64() * 1e3);
                drop(c);
                std::fs::remove_file(&path).unwrap();
            }
            times.sort_by(f64::total_cmp);
            println!(
                "{mode} | publish | tail {tail} | {:.1} ms (median of 5, {:.1} to {:.1})",
                times[2], times[0], times[4]
            );
        }
        // what a write costs: 2,000 new rows in one transaction, and 2,000 transactions of one row
        for batched in [true, false] {
            let mut times = Vec::new();
            for run in 0..5 {
                let path = dir.join(format!("w-{host}-{batched}-{run}.db"));
                std::fs::copy(&base, &path).unwrap();
                let c = open(&path);
                c.pragma_update(None, "synchronous", "OFF").unwrap();
                let ix = SqliteIndex::open(&c, "ix", config(host)).unwrap();
                let rows: Vec<Vec<f32>> = (0..2000).map(|i| vector(3_000_000 + i)).collect();
                let blobs: Vec<Vec<u8>> = rows.iter().map(|v| blob(v)).collect();
                let t = Instant::now();
                if batched {
                    c.execute_batch("BEGIN").unwrap();
                }
                for i in 0..2000usize {
                    let id = sealed + 1 + i as i64;
                    if host {
                        c.prepare_cached("INSERT INTO h (id, v) VALUES (?1, ?2)")
                            .unwrap()
                            .execute(params![id, blobs[i]])
                            .unwrap();
                    } else {
                        ix.add(&c, id, &rows[i]).unwrap();
                    }
                }
                if batched {
                    c.execute_batch("COMMIT").unwrap();
                }
                times.push(t.elapsed().as_secs_f64() * 1e6 / 2000.0);
                drop(c);
                std::fs::remove_file(&path).unwrap();
            }
            times.sort_by(f64::total_cmp);
            println!(
                "{mode} | write | {} | {:.1} us a row (median of 5, {:.1} to {:.1})",
                if batched {
                    "one transaction"
                } else {
                    "one transaction a row"
                },
                times[2],
                times[0],
                times[4]
            );
        }
    }
}
