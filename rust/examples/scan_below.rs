//! The Rust half of issue #280: times `SearchParams::scan_below` 0 against 0.02, and 0 again as an A/A arm,
//! on the graphs and tiers that the Java study of `results/12/below` built, with filters of the same three kinds.
//! Every arm sets walk first itself. With `--walk-first 0`, the default here, arm B takes the sample before the walk, the plan
//! that `results/280` timed. With `--walk-first 1`, arm B walks first (issue #298, `results/298w`): the sample and the scan wait
//! for a walk that has not ended. That is the library's default plan since #298. It is not part of the library. The rules, the cells, and how a run is read are in `results/280/README.md`.
//!
//! ```text
//! cargo build --release --locked --example scan_below
//! target/release/examples/scan_below --index PATH --data DIR --metric l2|dot --rows N --round R --label L --out FILE
//!     [--dim D] [--queries 100] [--passes 2] [--shares 0.001,0.01,0.02,0.05,0.5] [--kinds random,positive,negative]
//!     [--seed 1] [--below 0.02] [--walk-first 0]
//! ```
//!
//! `--index` is a segment file (one sealed graph) or an index directory (a tier). `--data` is a directory of the benchmark's
//! `RealData` format (`vectors.f32`, `queries.f32`, `meta.properties`); the first `--rows` vectors are the rows of the index,
//! and `--dim` below the set's dimension cuts a cosine set and normalizes it again, as `FilterRange --dim` does.
//!
//! Filters, per query and share `m = round(share * rows)` allowed rows: `random` draws them with a seeded generator;
//! `positive` allows the `m` rows closest to the query and `negative` the `m` farthest (by an exact scan). The Java study took
//! whole k-means clusters in the order of their centre's similarity instead, so the correlated kinds here are the same idea in
//! a stronger form, not the same filters. The filter is a lookup in an array, as in Java, and gives no count hint.
//!
//! Per cell (kind and share) and pass, every arm searches every query; the order of the arms turns with the round and the
//! pass (`ABZ`, rotated, reversed on odd turns). One pass of arm A before the timed passes is not counted. Each line of the
//! output is one cell, arm, and pass: the per-search p50, mean, and p95 in microseconds, recall@10 against the exact top 10 of
//! the allowed rows, the share of searches that asked the filter about every row (a scan from the start), and the filter calls
//! per search. A hit that the filter does not allow stops the program with exit 1.

use std::cell::Cell;
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use tiervec::{Hit, Scratch, SealedIndex, SearchParams, Segment};

const K: usize = 10;
const EF: usize = 100;

enum Index {
    One(Box<Segment>),
    Many(SealedIndex),
}

impl Index {
    fn search(&self, q: &[f32], p: &SearchParams<'_>, s: &mut Scratch) -> Result<Vec<Hit>, String> {
        match self {
            Index::One(x) => x.search(q, p, s),
            Index::Many(x) => x.search(q, p, s),
        }
        .map_err(|e| format!("{e:?}"))
    }
}

struct Args {
    index: String,
    data: String,
    metric_l2: bool,
    rows: usize,
    dim: usize,
    queries: usize,
    passes: usize,
    shares: Vec<f64>,
    kinds: Vec<String>,
    seed: u64,
    below: f64,
    walk_first: bool,
    round: usize,
    label: String,
    out: String,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("scan_below: {e}");
            ExitCode::FAILURE
        }
    }
}

fn parse() -> Result<Args, String> {
    let mut a = Args {
        index: String::new(),
        data: String::new(),
        metric_l2: false,
        rows: 0,
        dim: 0,
        queries: 100,
        passes: 2,
        shares: vec![0.001, 0.01, 0.02, 0.05, 0.5],
        kinds: vec!["random".into(), "positive".into(), "negative".into()],
        seed: 1,
        below: 0.02,
        walk_first: false,
        round: 1,
        label: String::new(),
        out: String::new(),
    };
    let mut metric = String::new();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let v = it
            .next()
            .ok_or_else(|| format!("{flag} needs a value"))?
            .clone();
        let num = |v: &str| v.parse::<usize>().map_err(|e| format!("{flag}: {e}"));
        match flag.as_str() {
            "--index" => a.index = v,
            "--data" => a.data = v,
            "--metric" => metric = v,
            "--rows" => a.rows = num(&v)?,
            "--dim" => a.dim = num(&v)?,
            "--queries" => a.queries = num(&v)?,
            "--passes" => a.passes = num(&v)?,
            "--round" => a.round = num(&v)?,
            "--seed" => a.seed = num(&v)? as u64,
            "--below" => a.below = v.parse().map_err(|e| format!("--below: {e}"))?,
            "--walk-first" => {
                a.walk_first = match v.as_str() {
                    "0" => false,
                    "1" => true,
                    _ => return Err("--walk-first is 0 or 1".into()),
                }
            }
            "--shares" => {
                a.shares = v
                    .split(',')
                    .map(|s| s.parse::<f64>().map_err(|e| format!("--shares: {e}")))
                    .collect::<Result<_, _>>()?
            }
            "--kinds" => a.kinds = v.split(',').map(str::to_owned).collect(),
            "--label" => a.label = v,
            "--out" => a.out = v,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    a.metric_l2 = match metric.as_str() {
        "l2" => true,
        "dot" => false,
        _ => return Err("--metric is l2 or dot".into()),
    };
    if a.index.is_empty()
        || a.data.is_empty()
        || a.out.is_empty()
        || a.label.is_empty()
        || a.rows == 0
    {
        return Err("--index, --data, --rows, --label and --out are required".into());
    }
    if a.passes < 1 || a.queries < 1 || a.shares.iter().any(|s| !(*s > 0.0 && *s <= 1.0)) {
        return Err("--passes and --queries are at least 1, --shares above 0 and at most 1".into());
    }
    if a.kinds
        .iter()
        .any(|k| !matches!(k.as_str(), "random" | "positive" | "negative"))
    {
        return Err("--kinds are random, positive, negative".into());
    }
    Ok(a)
}

fn meta_dim(dir: &Path) -> Result<usize, String> {
    let text = std::fs::read_to_string(dir.join("meta.properties"))
        .map_err(|e| format!("meta.properties: {e}"))?;
    text.lines()
        .find_map(|l| l.strip_prefix("dim="))
        .ok_or("meta.properties has no dim")?
        .trim()
        .parse()
        .map_err(|e| format!("dim: {e}"))
}

/// The first `n` vectors of a little-endian f32 file of `file_dim` floats each, cut to `dim` and normalized when cut.
fn read_f32(path: &Path, n: usize, file_dim: usize, dim: usize) -> Result<Vec<Vec<f32>>, String> {
    let mut r = BufReader::new(File::open(path).map_err(|e| format!("{}: {e}", path.display()))?);
    let mut buf = vec![0u8; file_dim * 4];
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        r.read_exact(&mut buf)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut v: Vec<f32> = buf[..dim * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        if dim < file_dim {
            let norm = v
                .iter()
                .map(|x| f64::from(*x) * f64::from(*x))
                .sum::<f64>()
                .sqrt();
            if norm > 0.0 {
                v.iter_mut()
                    .for_each(|x| *x = (f64::from(*x) / norm) as f32);
            }
        }
        out.push(v);
    }
    Ok(out)
}

fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn quantile(sorted: &[f64], q: f64) -> f64 {
    sorted[(((sorted.len() - 1) as f64) * q).round() as usize]
}

fn run() -> Result<(), String> {
    let started = Instant::now();
    let a = parse()?;
    let data = Path::new(&a.data);
    let file_dim = meta_dim(data)?;
    let dim = if a.dim == 0 { file_dim } else { a.dim };
    if dim > file_dim {
        return Err(format!("--dim {dim} is above the set's {file_dim}"));
    }
    let rows = read_f32(&data.join("vectors.f32"), a.rows, file_dim, dim)?;
    let queries = read_f32(&data.join("queries.f32"), a.queries, file_dim, dim)?;
    let t = Instant::now();
    let index = if Path::new(&a.index).is_dir() {
        Index::Many(SealedIndex::open(&a.index).map_err(|e| format!("{}: {e:?}", a.index))?)
    } else {
        Index::One(Box::new(
            Segment::load(&a.index).map_err(|e| format!("{}: {e:?}", a.index))?,
        ))
    };
    let load_ms = t.elapsed().as_millis();
    let n = rows.len();

    // the exact ranking of every row per query, best first
    let t = Instant::now();
    let rankings: Vec<Vec<u32>> = queries
        .iter()
        .map(|q| {
            let sims: Vec<f32> = rows
                .iter()
                .map(|r| {
                    if a.metric_l2 {
                        -q.iter().zip(r).map(|(x, y)| (x - y) * (x - y)).sum::<f32>()
                    } else {
                        q.iter().zip(r).map(|(x, y)| x * y).sum::<f32>()
                    }
                })
                .collect();
            let mut order: Vec<u32> = (0..n as u32).collect();
            order.sort_by(|x, y| {
                sims[*y as usize]
                    .total_cmp(&sims[*x as usize])
                    .then(x.cmp(y))
            });
            order
        })
        .collect();
    let exact_ms = t.elapsed().as_millis();
    drop(rows);

    let mut out = BufWriter::new(File::create(&a.out).map_err(|e| format!("{}: {e}", a.out))?);
    writeln!(
        out,
        "label\tround\trows\tkind\tshare\tallowed\tarm\tpass\tp50_us\tmean_us\tp95_us\trecall\tscanned\tcalls_per_search"
    )
    .map_err(|e| e.to_string())?;
    let arms = [('A', 0.0), ('B', a.below), ('Z', 0.0)];
    let mut scratch = Scratch::new();
    let mut cells = 0;
    for (ki, kind) in a.kinds.iter().enumerate() {
        for (si, share) in a.shares.iter().enumerate() {
            let m = ((share * n as f64).round() as usize).clamp(1, n);
            // the allowed rows and the exact top K of each query
            let mut allowed = Vec::with_capacity(queries.len());
            let mut truth = Vec::with_capacity(queries.len());
            for (qi, order) in rankings.iter().enumerate() {
                let mut ok = vec![false; n];
                match kind.as_str() {
                    "positive" => order[..m].iter().for_each(|r| ok[*r as usize] = true),
                    "negative" => order[n - m..].iter().for_each(|r| ok[*r as usize] = true),
                    _ => {
                        let mut st = a.seed ^ ((ki as u64) << 48) ^ ((si as u64) << 32) ^ qi as u64;
                        let mut left = m;
                        while left > 0 {
                            let r = (splitmix(&mut st) % n as u64) as usize;
                            if !ok[r] {
                                ok[r] = true;
                                left -= 1;
                            }
                        }
                    }
                }
                let top: HashSet<i64> = order
                    .iter()
                    .filter(|r| ok[**r as usize])
                    .take(K)
                    .map(|r| i64::from(*r))
                    .collect();
                allowed.push(ok);
                truth.push(top);
            }
            let calls = Cell::new(0u64);
            let mut one_pass = |arm: (char, f64),
                                timed: bool,
                                pass: usize,
                                out: &mut BufWriter<File>|
             -> Result<(), String> {
                let (mut ns, mut recall, mut scanned, mut total_calls) =
                    (Vec::with_capacity(queries.len()), 0.0, 0usize, 0u64);
                for (qi, q) in queries.iter().enumerate() {
                    let ok = &allowed[qi];
                    let filter = |id: i64| {
                        calls.set(calls.get() + 1);
                        ok[id as usize]
                    };
                    let params = SearchParams::new(K, EF)
                        .filter(&filter)
                        .scan_below(arm.1)
                        .walk_first(a.walk_first && arm.0 == 'B');
                    calls.set(0);
                    let t = Instant::now();
                    let hits = index.search(q, &params, &mut scratch)?;
                    ns.push(t.elapsed().as_nanos() as f64);
                    if hits.iter().any(|h| !ok[h.id as usize]) {
                        return Err(format!(
                            "arm {} returned a row that the filter does not allow ({kind} {share})",
                            arm.0
                        ));
                    }
                    let want = &truth[qi];
                    let found = hits.iter().filter(|h| want.contains(&h.id)).count();
                    recall += if want.is_empty() {
                        1.0
                    } else {
                        found as f64 / want.len() as f64
                    };
                    let c = calls.get();
                    total_calls += c;
                    if c >= n as u64 {
                        scanned += 1;
                    }
                }
                if !timed {
                    return Ok(());
                }
                let nq = queries.len() as f64;
                let mean = ns.iter().sum::<f64>() / nq / 1e3;
                ns.sort_by(f64::total_cmp);
                writeln!(
                    out,
                    "{}\t{}\t{n}\t{kind}\t{share}\t{m}\t{}\t{pass}\t{:.3}\t{mean:.3}\t{:.3}\t{:.4}\t{:.4}\t{:.1}",
                    a.label,
                    a.round,
                    arm.0,
                    quantile(&ns, 0.5) / 1e3,
                    quantile(&ns, 0.95) / 1e3,
                    recall / nq,
                    scanned as f64 / nq,
                    total_calls as f64 / nq
                )
                .map_err(|e| e.to_string())
            };
            one_pass(arms[0], false, 0, &mut out)?;
            for pass in 1..=a.passes {
                let turn = a.round + pass;
                let mut order: Vec<(char, f64)> = (0..3).map(|i| arms[(i + turn) % 3]).collect();
                if turn % 2 == 1 {
                    order.reverse();
                }
                for arm in order {
                    one_pass(arm, true, pass, &mut out)?;
                }
            }
            cells += 1;
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    println!(
        "DONE label={} round={} rows={n} dim={dim} cells={cells} load_ms={load_ms} exact_ms={exact_ms} wall_ms={}",
        a.label,
        a.round,
        started.elapsed().as_millis()
    );
    Ok(())
}
