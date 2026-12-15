//! Mechanism check for issue #607, item 1: times the graph walk with and without the prefetch of the neighbor rows, on random rows.
//! It is not a result and not part of the library: the timed head-to-head runs on a quiet host.
//!
//! ```text
//! cargo run --release --locked --example prefetch607 -- [--rows 100000] [--dim 768] [--mode sq8|fp32] [--queries 500] [--rounds 7] [--ef 100]
//! ```
//!
//! Builds one sealed segment of `--rows` random unit vectors in memory (`--mode sq8` walks on SQ8 codes, `fp32` on the fp32 rows), then
//! searches every query with the prefetch on and off, the order of the two arms alternating per round. The hits of the two arms must be
//! equal, id and score bits, or the program exits with 1.

use std::process::ExitCode;
use std::time::Instant;

use tiervec::{Config, Metric, Scratch, TieredIndex};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn unit(&mut self, dim: usize) -> Vec<f32> {
        let mut v: Vec<f32> = (0..dim)
            .map(|_| (self.next() >> 40) as f32 / (1u64 << 24) as f32 - 0.5)
            .collect();
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.iter_mut().for_each(|x| *x /= n);
        v
    }
}

fn arg(args: &[String], name: &str, default: &str) -> String {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
        .unwrap_or_else(|| default.to_string())
}

fn build(rows: usize, dim: usize, sq8: bool) -> Result<TieredIndex, String> {
    let mut cfg = Config::defaults();
    cfg.tail_limit = u32::MAX / 2;
    cfg.tail_age_ms = 0;
    cfg.small_limit = 1;
    cfg.graph.m = 16;
    cfg.graph.ef_construction = 64;
    cfg.graph.sq8 = sq8;
    cfg.build_threads = 3;
    let e = |e: tiervec::Error| format!("{e:?}");
    let t = TieredIndex::create(dim, Metric::Cosine, cfg).map_err(e)?;
    let mut rng = Rng(0x9e3779b97f4a7c15);
    for id in 0..rows as i64 {
        t.add(id, &rng.unit(dim)).map_err(e)?;
    }
    t.seal_now().map_err(e)?;
    Ok(t)
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let rows: usize = arg(&args, "--rows", "100000").parse().map_err(|_| "rows")?;
    let dim: usize = arg(&args, "--dim", "768").parse().map_err(|_| "dim")?;
    let queries: usize = arg(&args, "--queries", "500")
        .parse()
        .map_err(|_| "queries")?;
    let rounds: usize = arg(&args, "--rounds", "7").parse().map_err(|_| "rounds")?;
    let ef: usize = arg(&args, "--ef", "100").parse().map_err(|_| "ef")?;
    let sq8 = arg(&args, "--mode", "sq8") == "sq8";
    let t = Instant::now();
    let index = build(rows, dim, sq8)?;
    eprintln!("built {rows} x {dim} in {:.0} s", t.elapsed().as_secs_f64());
    if index.segment_count() != 1 || index.pending_tail() != 0 {
        return Err("expected one sealed segment and an empty tail".into());
    }
    let mut rng = Rng(12345);
    let qs: Vec<Vec<f32>> = (0..queries).map(|_| rng.unit(dim)).collect();
    let params = tiervec::SearchParams::new(10, ef).compact_ef(ef);
    let (mut on, mut off) = (Scratch::new(), Scratch::new());
    off.set_prefetch(false);
    let search = |s: &mut Scratch| -> Result<(Vec<(i64, u32)>, f64), String> {
        let mut all = Vec::new();
        let t = Instant::now();
        for q in &qs {
            let hits = index.search(q, &params, s).map_err(|e| format!("{e:?}"))?;
            all.extend(hits.iter().map(|h| (h.id, h.score.to_bits())));
        }
        Ok((all, t.elapsed().as_secs_f64() * 1e6 / qs.len() as f64))
    };
    search(&mut on)?; // warm the page cache and the caches
    let (mut t_on, mut t_off) = (Vec::new(), Vec::new());
    for r in 0..rounds {
        let order = if r % 2 == 0 {
            [true, false]
        } else {
            [false, true]
        };
        let mut got = [None, None];
        for arm in order {
            let (h, us) = if arm {
                search(&mut on)?
            } else {
                search(&mut off)?
            };
            if arm {
                t_on.push(us)
            } else {
                t_off.push(us)
            }
            got[arm as usize] = Some(h);
        }
        if got[0] != got[1] {
            return Err("the hits differ between the arms".into());
        }
    }
    let med = |v: &mut Vec<f64>| {
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    let (a, b) = (med(&mut t_off), med(&mut t_on));
    println!(
        "rows {rows} dim {dim} mode {} ef {ef} queries {queries} rounds {rounds}: median us per search, without {a:.1}, with {b:.1}, ratio {:.3}; hits equal in every round",
        if sq8 { "sq8" } else { "fp32" },
        a / b
    );
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("prefetch607: {e}");
            ExitCode::FAILURE
        }
    }
}
