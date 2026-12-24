//! `filtercheck --pool P --work DIR --n N`: recall@10 and time of `Index::search_filtered` against the exact answer over the allowed
//! rows, with 50%, 20%, 10%, and 1% allowed, spread at random or lying close together around one row while the queries point elsewhere.
//! Cosine or L2 (`--metric`). `--walk inline|multihop|both` (default `multihop`, the default of `Options`), `--exact N` (`Options::filter_exact`, default 2000; 0
//! leaves every search to the graph).
use crate::arms::{open_db, options};
use crate::data::Bin;
use crate::{Args, Res};
use diskann3_memory_proto::{Apply, Index, Walk, vector};
use rusqlite::params;
use std::path::PathBuf;
use std::time::Instant;

pub fn filtercheck_cmd(a: &Args) -> Res<()> {
    let bin = Bin::open(&a.req("pool"))?;
    let n: usize = a.num("n", None);
    let exact: usize = a.num("exact", Some(2000));
    let queries: usize = a.num("queries", Some(200));
    let work = PathBuf::from(a.req("work"));
    std::fs::create_dir_all(&work)?;
    let db = work.join(format!("filter-{n}.db"));
    let c = open_db(&db)?;
    let mut o = options(bin.d);
    o.apply = Apply::Manual;
    o.filter_exact = exact;
    let have: i64 = c.query_row(
        "SELECT count(*) FROM sqlite_master WHERE name = 'base'",
        [],
        |r| r.get(0),
    )?;
    if have == 0 {
        c.execute_batch("CREATE TABLE base(id INTEGER PRIMARY KEY, v BLOB NOT NULL); BEGIN")?;
        for i in 0..n {
            c.execute(
                "INSERT INTO base VALUES (?1, ?2)",
                params![i as i64 + 1, bin.bytes(i)],
            )?;
        }
        c.execute_batch("COMMIT")?;
    }
    let mut vectors = Vec::with_capacity(n);
    for i in 0..n {
        vectors.push(vector(&o, &bin.bytes(i)).map_err(|e| e.to_string())?);
    }
    let dist = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f32>();
    // the rows nearest to one row, for the sets that lie close together; the queries come from rows that are not in the table
    let mut near: Vec<(f32, i64)> = (0..n)
        .map(|i| (dist(&vectors[0], &vectors[i]), i as i64 + 1))
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let q: Vec<Vec<f32>> = (0..queries)
        .map(|i| vector(&o, &bin.bytes(n + i)).map_err(|e| e.to_string()))
        .collect::<Result<_, _>>()?;
    let walks: Vec<(&str, Walk)> = [
        (
            "inline",
            Walk::Inline {
                sample: 200,
                most: 16.0,
            },
        ),
        ("multihop", Walk::Multihop),
    ]
    .into_iter()
    .filter(|w| {
        a.get("walk")
            .map_or(w.0 == "multihop", |x| x == "both" || x == w.0)
    })
    .collect();
    for (walk_name, walk) in walks {
        o.walk = walk;
        let ix = Index::open(&db, o.clone()).map_err(|e| e.to_string())?;
        for share in [50, 20, 10, 1] {
            for together in [false, true] {
                let m = n * share / 100;
                let mut allowed: Vec<i64> = if together {
                    near[..m].iter().map(|x| x.1).collect()
                } else {
                    // a fixed pseudo-random share of the ids
                    let mut all: Vec<(u64, i64)> = (1..=n as u64)
                        .map(|i| {
                            (
                                i.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                                    .rotate_left(31)
                                    .wrapping_mul(0xBF58_476D_1CE4_E5B9),
                                i as i64,
                            )
                        })
                        .collect();
                    all.sort_unstable();
                    all[..m].iter().map(|x| x.1).collect()
                };
                allowed.sort_unstable();
                let before = ix.stats();
                let (mut hit, mut short, mut us) = (0usize, 0usize, Vec::new());
                for q in &q {
                    let mut truth: Vec<(f32, i64)> = allowed
                        .iter()
                        .map(|&id| (dist(q, &vectors[id as usize - 1]), id))
                        .collect();
                    truth.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let t = Instant::now();
                    let got = ix
                        .search_filtered(&c, q, 10, &allowed)
                        .map_err(|e| e.to_string())?;
                    us.push(t.elapsed().as_micros() as u64);
                    short += usize::from(got.len() < 10.min(m));
                    hit += truth
                        .iter()
                        .take(10)
                        .filter(|x| got.iter().any(|h| h.0 == x.1))
                        .count();
                }
                us.sort_unstable();
                let after = ix.stats();
                println!(
                    "n {n} exact<={exact} walk {walk_name} allowed {share}% {}: recall@10 {:.3}, short {short}, p50 {} us, p99 {} us, exact {}, fallbacks {}",
                    if together { "together" } else { "random" },
                    hit as f64 / (10.min(m) * queries) as f64,
                    us[us.len() / 2],
                    us[us.len() * 99 / 100],
                    after.filter_exact - before.filter_exact,
                    after.filter_fallbacks - before.filter_fallbacks,
                );
            }
        }
    }
    Ok(())
}
