//! `recheck --pool P --queries Q --work DIR --n N --reps R [--metric l2]`: what the bound of `Options::sigmas` saves (issue #723). One graph
//! over N rows, then per effort of the harness the variants one after the other, R times over: recall@10 against the exact answers, search
//! time, and rows of `base` asked for. The database stays in DIR.
use crate::arms::{is_l2, open_db, options};
use crate::data::{Bin, K, NCK, exact, read_queries};
use crate::{Args, Res};
use diskann3_memory_proto::{Apply, Index};
use rusqlite::params;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

/// name, sigmas, the cap of the candidates
const VARIANTS: [(&str, f32, usize); 4] = [
    ("before-40", 0.0, 40),
    ("bound-whole-list", 4.0, usize::MAX),
    ("bound-cap-40", 4.0, 40),
    ("read-whole-list", 0.0, usize::MAX),
];
/// efforts over the range of the arm `dkm`, fewer than the stream tries (`arms::EFFORTS`)
const EFFORTS: [usize; 8] = [20, 30, 40, 60, 80, 120, 200, 320];
/// queries of the finer recall figure and of the times
const QUERIES: usize = 1000;

pub fn recheck_cmd(a: &Args) -> Res<()> {
    let bin = Bin::open(&a.req("pool"))?;
    let n: usize = a.num("n", Some(100_000));
    let reps: usize = a.num("reps", Some(3));
    let work = PathBuf::from(a.req("work"));
    let least = options(bin.d).min_rows;
    if n < least {
        return Err(format!("--n {n}: below {least} rows there is no graph").into());
    }
    std::fs::create_dir_all(&work)?;
    let metric = if is_l2() { "l2" } else { "cos" };
    let db = work.join(format!("recheck-{metric}-{n}.db"));
    let c = open_db(&db)?;
    let have: i64 = c.query_row(
        "SELECT count(*) FROM sqlite_master WHERE name = 'base'",
        [],
        |r| r.get(0),
    )?;
    if have == 0 {
        // one transaction: a load that is cut short leaves no table, and the next run loads again
        c.execute_batch("BEGIN; CREATE TABLE pool(file TEXT NOT NULL); CREATE TABLE base(id INTEGER PRIMARY KEY, v BLOB NOT NULL)")?;
        c.execute("INSERT INTO pool VALUES (?1)", [a.req("pool")])?;
        for i in 0..n {
            c.execute(
                "INSERT INTO base VALUES (?1, ?2)",
                params![i as i64 + 1, bin.bytes(i)],
            )?;
        }
        c.execute_batch("COMMIT")?;
    }
    let loaded: String = c.query_row("SELECT file FROM pool", [], |r| r.get(0))?;
    if loaded != a.req("pool") {
        return Err(format!("{} holds rows of {loaded}: remove it first", db.display()).into());
    }
    let mut o = options(bin.d);
    o.apply = Apply::Manual;
    let ix = Index::open(&db, o).map_err(|e| e.to_string())?;
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    let qs = read_queries(&a.req("queries"), QUERIES)?;
    let map: HashMap<u32, usize> = (0..n).map(|i| (i as u32 + 1, i)).collect();
    let truth = exact(&bin, &qs, &map);
    eprintln!("opened from {}", ix.stats().opened_from);

    // the error of the estimates, over the candidates of the widest effort
    ix.set_effort(320, usize::MAX);
    let mut z = Vec::new();
    for q in &qs[..NCK] {
        z.extend(ix.bound_errors(&c, q).map_err(|e| e.to_string())?);
    }
    z.sort_by(f32::total_cmp);
    let m = z.len() as f64;
    let mean = z.iter().map(|x| f64::from(*x)).sum::<f64>() / m;
    let sd = (z
        .iter()
        .map(|x| (f64::from(*x) - mean).powi(2))
        .sum::<f64>()
        / m)
        .sqrt();
    let beyond = |s: f32| z.iter().filter(|x| **x > s).count();
    println!(
        "ERRORS {metric} {} candidates: mean {mean:.2} sd {sd:.2} min {:.2} max {:.2}, above 2: {}, above 3: {}, above 4: {}",
        z.len(),
        z[0],
        z[z.len() - 1],
        beyond(2.0),
        beyond(3.0),
        beyond(4.0)
    );

    for rep in 1..=reps {
        for l in EFFORTS {
            for (name, sigmas, cap) in VARIANTS {
                ix.set_effort(l, cap.min(l));
                ix.set_sigmas(sigmas);
                let mut found = Vec::new();
                let mut lat = Vec::new();
                let before = ix.rows_read();
                // a pass to warm up, then the timed one
                for timed in [false, true] {
                    found.clear();
                    for q in &qs {
                        let t = Instant::now();
                        let r = ix.search(&c, q, K).map_err(|e| e.to_string())?;
                        if timed {
                            lat.push(t.elapsed().as_nanos() as u64);
                        }
                        found.push(r);
                    }
                }
                let reads = (ix.rows_read() - before) as f64 / (2 * qs.len()) as f64;
                lat.sort_unstable();
                let pct = |p: f64| lat[((lat.len() - 1) as f64 * p) as usize] as f64 / 1e3;
                let recall = |count: usize| {
                    let hit: usize = found[..count]
                        .iter()
                        .zip(&truth)
                        .map(|(f, t)| f.iter().filter(|x| t.contains(&(x.0 as u32))).count())
                        .sum();
                    hit as f64 / (count * K) as f64
                };
                println!(
                    "ROW {metric} rep {rep} l {l} {name} recall100 {:.4} recall1000 {:.4} p50_us {:.0} p99_us {:.0} rows {reads:.1}",
                    recall(NCK),
                    recall(QUERIES),
                    pct(0.5),
                    pct(0.99)
                );
            }
        }
    }
    Ok(())
}
