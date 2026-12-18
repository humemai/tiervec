//! Mechanism check for issue #607, item 1: times the graph walk with and without the prefetch of the neighbor rows, on random rows.
//! It is not a result and not part of the library: the timed head-to-head runs on a quiet host.
//!
//! ```text
//! cargo run --release --locked --example prefetch607 -- [--rows 100000] [--dim 768] [--mode sq8|fp32] [--queries 500] [--rounds 7] [--ef 100]
//!     [--seed N] [--threads 3] [--data BASE.bin --queries-file QUERIES.bin]
//! ```
//!
//! `--seed` seeds the random rows (the queries use seed + 1). `--data` reads the first `--rows` rows of a file of fp32 rows (8 byte header, then
//! row-major little-endian; `--dim` must match the header) in place of the random rows, and `--queries-file` the first `--queries` queries of
//! such a file. Besides the summary line, every round prints one `ROUND` line (microseconds per search of each arm), and `ROUNDS epoch_start`
//! and `ROUNDS epoch_end` (Unix seconds) bound the timed part, so that a host's heat samples can be compared with it.
//!
//! Builds one sealed segment of `--rows` random unit vectors in memory (`--mode sq8` walks on SQ8 codes, `fp32` on the fp32 rows), then
//! searches every query with the prefetch forced on (at any size, which the library does not do by default below 2 MiB of codes) and forced off, the order of the two arms alternating per round. The hits of the two arms must be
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

/// calls `f(row number, row)` for the first `n` rows of a file of fp32 rows with an 8 byte header (u32 rows, u32 dim), one row in memory at a time
fn each_row(
    path: &str,
    n: usize,
    dim: usize,
    mut f: impl FnMut(usize, &[f32]) -> Result<(), String>,
) -> Result<(), String> {
    use std::io::Read;
    let mut file = std::io::BufReader::with_capacity(
        1 << 20,
        std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?,
    );
    let mut h = [0u8; 8];
    file.read_exact(&mut h)
        .map_err(|e| format!("{path}: {e}"))?;
    let (total, d) = (
        u32::from_le_bytes(h[..4].try_into().unwrap()) as usize,
        u32::from_le_bytes(h[4..].try_into().unwrap()) as usize,
    );
    if d != dim || total < n {
        return Err(format!("{path}: has {total} x {d}, wanted {n} x {dim}"));
    }
    let mut buf = vec![0u8; dim * 4];
    for i in 0..n {
        file.read_exact(&mut buf)
            .map_err(|e| format!("{path}: {e}"))?;
        let v: Vec<f32> = buf
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect();
        f(i, &v)?;
    }
    Ok(())
}

fn build(
    rows: usize,
    dim: usize,
    sq8: bool,
    seed: u64,
    threads: usize,
    data: Option<&str>,
) -> Result<TieredIndex, String> {
    let mut cfg = Config::defaults();
    cfg.tail_limit = u32::MAX / 2;
    cfg.tail_age_ms = 0;
    cfg.small_limit = 1;
    cfg.graph.m = 16;
    cfg.graph.ef_construction = 64;
    cfg.graph.sq8 = sq8;
    cfg.build_threads = threads as u32;
    let e = |e: tiervec::Error| format!("{e:?}");
    let t = TieredIndex::create(dim, Metric::Cosine, cfg).map_err(e)?;
    if let Some(path) = data {
        each_row(path, rows, dim, |id, v| t.add(id as i64, v).map_err(e))?;
    } else {
        let mut rng = Rng(seed);
        for id in 0..rows as i64 {
            t.add(id, &rng.unit(dim)).map_err(e)?;
        }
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
    if queries == 0 || rounds == 0 {
        return Err("--queries and --rounds are at least 1".into());
    }
    let mode = arg(&args, "--mode", "sq8");
    if mode != "sq8" && mode != "fp32" {
        return Err("--mode is sq8 or fp32".into());
    }
    let sq8 = mode == "sq8";
    let seed: u64 = arg(&args, "--seed", "11400714819323198485")
        .parse()
        .map_err(|_| "seed")?;
    let threads: usize = arg(&args, "--threads", "3")
        .parse()
        .map_err(|_| "threads")?;
    let data = arg(&args, "--data", "");
    let qfile = arg(&args, "--queries-file", "");
    let t = Instant::now();
    let index = build(
        rows,
        dim,
        sq8,
        seed,
        threads,
        (!data.is_empty()).then_some(data.as_str()),
    )?;
    eprintln!("built {rows} x {dim} in {:.0} s", t.elapsed().as_secs_f64());
    if index.segment_count() != 1 || index.pending_tail() != 0 {
        return Err("expected one sealed segment and an empty tail".into());
    }
    let qs: Vec<Vec<f32>> = if qfile.is_empty() {
        let mut rng = Rng(seed.wrapping_add(1));
        (0..queries).map(|_| rng.unit(dim)).collect()
    } else {
        let mut v = Vec::with_capacity(queries);
        each_row(&qfile, queries, dim, |_, q| {
            v.push(q.to_vec());
            Ok(())
        })?;
        v
    };
    let params = tiervec::SearchParams::new(10, ef).compact_ef(ef);
    let (mut on, mut off) = (Scratch::new(), Scratch::new());
    off.set_prefetch(Some(false));
    on.set_prefetch(Some(true)); // forced on at every size, to time the prefetch below its default size too
    let search = |s: &mut Scratch| -> Result<(Vec<(i64, u32)>, f64), String> {
        let mut all = Vec::new();
        let t = Instant::now();
        for q in &qs {
            let hits = index.search(q, &params, s).map_err(|e| format!("{e:?}"))?;
            all.extend(hits.iter().map(|h| (h.id, h.score.to_bits())));
        }
        Ok((all, t.elapsed().as_secs_f64() * 1e6 / qs.len() as f64))
    };
    search(&mut on)?; // warm the page cache and the caches, and give both scratches their stamp and heap storage
    search(&mut off)?;
    let (mut t_on, mut t_off) = (Vec::new(), Vec::new());
    let epoch = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    };
    println!("ROUNDS epoch_start {:.3}", epoch());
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
        println!(
            "ROUND {} rows {rows} dim {dim} mode {mode} off_us {:.2} on_us {:.2}",
            r + 1,
            t_off[r],
            t_on[r]
        );
    }
    println!("ROUNDS epoch_end {:.3}", epoch());
    let quart = |v: &[f64]| {
        let mut w = v.to_vec();
        w.sort_by(|a, b| a.total_cmp(b));
        (w[w.len() / 4], w[w.len() / 2], w[(3 * w.len()) / 4])
    };
    let ratios: Vec<f64> = t_off.iter().zip(&t_on).map(|(a, b)| a / b).collect();
    let (rq1, rmed, rq3) = quart(&ratios);
    let (oq1, omed, oq3) = quart(&t_off);
    let (nq1, nmed, nq3) = quart(&t_on);
    println!(
        "SUMMARY rows {rows} dim {dim} mode {mode} rounds {rounds} off_us q1 {oq1:.2} med {omed:.2} q3 {oq3:.2} on_us q1 {nq1:.2} med {nmed:.2} q3 {nq3:.2} ratio_off_over_on q1 {rq1:.3} med {rmed:.3} q3 {rq3:.3} hits_equal_every_round true"
    );
    let med = |v: &mut Vec<f64>| {
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    let (a, b) = (med(&mut t_off), med(&mut t_on));
    println!(
        "rows {rows} dim {dim} mode {} ef {ef} queries {queries} rounds {rounds}: median us per search, without {a:.1}, with {b:.1}, ratio {:.3}; hits equal in every round",
        mode,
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
