//! The first load of a large host column into the SQLite adapter (issue #747): the time of its parts, the peak memory, and the recall of the
//! segment that the load made. One process, one step; the numbers are printed as `KEY value` lines for a script to read.
//!
//! ```text
//! cargo build --release --locked -p tiervec --features sqlite-bundled --example load747
//! load747 fill --db F --data VECTORS.f32 --src-dim 1536 --dim 768 --rows N --metric cosine|l2 --queries Q.f32 [--nq 300] [--segs 1]
//! load747 load --db F --op seal|merge --threads T [--efs 80,160,320]
//! ```
//!
//! `fill` takes the first `--rows` rows of a raw little-endian fp32 file of `--src-dim` values a row, cuts each to its first `--dim` values
//! (for cosine each is made unit length again; for l2 the cut vectors are kept as they are), writes them to the host table `h`, and seals
//! them in `--segs` equal pieces (1: the rows are left in the tail, which `load --op seal` seals; more: `load --op merge` merges the
//! segments). It also writes the exact top 10 of `--nq` queries to `F.truth`, and the queries to `F.queries`. `load` copies nothing: run it
//! on a copy of the file, because it publishes.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::process::ExitCode;
use std::time::Instant;

use rusqlite::{Connection, params};
use std::sync::atomic::{AtomicU64, Ordering};
use tiervec::{Config, Metric, Scratch, SearchParams, SqliteIndex};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("load747: {e}");
            ExitCode::FAILURE
        }
    }
}

fn opts(args: &[String]) -> Result<HashMap<String, String>, String> {
    let mut m = HashMap::new();
    let mut i = 1;
    while i < args.len() {
        let k = args[i].strip_prefix("--").ok_or("flags are --name value")?;
        m.insert(
            k.to_string(),
            args.get(i + 1).ok_or("a flag has no value")?.clone(),
        );
        i += 2;
    }
    Ok(m)
}

fn req<'a>(o: &'a HashMap<String, String>, k: &str) -> Result<&'a str, String> {
    o.get(k)
        .map(String::as_str)
        .ok_or_else(|| format!("--{k} is required"))
}

fn num<T: std::str::FromStr>(o: &HashMap<String, String>, k: &str) -> Result<T, String> {
    req(o, k)?.parse().map_err(|_| format!("--{k} is not a number"))
}

fn metric_of(s: &str) -> Result<Metric, String> {
    match s {
        "cosine" => Ok(Metric::Cosine),
        "l2" => Ok(Metric::L2),
        _ => Err("--metric is cosine or l2".into()),
    }
}

/// the configuration of both steps: SQ8 codes (a host column needs them), the rest as the defaults; the threads are set by `load`
fn config(threads: u32) -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.build_threads = threads;
    cfg.max_segments = 1000;
    cfg
}

fn read_rows(f: &mut File, from: usize, n: usize, src: usize, dim: usize, unit: bool) -> Result<Vec<f32>, String> {
    let mut b = vec![0u8; n * src * 4];
    f.seek(SeekFrom::Start((from * src * 4) as u64)).map_err(|e| e.to_string())?;
    f.read_exact(&mut b).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(n * dim);
    for r in 0..n {
        let row: Vec<f32> = b[r * src * 4..r * src * 4 + dim * 4]
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let norm = row.iter().map(|x| x * x).sum::<f32>().sqrt();
        if unit && norm > 0.0 {
            out.extend(row.iter().map(|x| x / norm));
        } else {
            out.extend(row);
        }
    }
    Ok(out)
}

fn bytes_of(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let o = opts(&args)?;
    match args.first().map(String::as_str) {
        Some("fill") => fill(&o),
        Some("load") => load(&o),
        _ => Err("use: fill | load (see the top of examples/load747.rs)".into()),
    }
}

fn fill(o: &HashMap<String, String>) -> Result<(), String> {
    let db = req(o, "db")?;
    let (src, dim, rows): (usize, usize, usize) = (num(o, "src-dim")?, num(o, "dim")?, num(o, "rows")?);
    let nq: usize = o.get("nq").map_or(Ok(300), |s| s.parse()).map_err(|_| "nq")?;
    let segs: usize = o.get("segs").map_or(Ok(1), |s| s.parse()).map_err(|_| "segs")?;
    let metric = metric_of(req(o, "metric")?)?;
    let unit = metric == Metric::Cosine;
    let mut data = File::open(req(o, "data")?).map_err(|e| e.to_string())?;
    for ext in ["", "-wal", "-shm", "-journal"] {
        let _ = fs::remove_file(format!("{db}{ext}"));
    }
    let conn = Connection::open(db).map_err(|e| e.to_string())?;
    conn.execute_batch("PRAGMA synchronous=OFF; CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB NOT NULL);")
        .map_err(|e| e.to_string())?;
    let ix = SqliteIndex::create_over(&conn, "x", "h", "v", dim, metric, config(2)).map_err(|e| e.to_string())?;
    let mut base: Vec<f32> = Vec::with_capacity(rows * dim);
    for s in 0..segs {
        let (from, to) = (rows * s / segs, rows * (s + 1) / segs);
        let part = read_rows(&mut data, from, to - from, src, dim, unit)?;
        conn.execute_batch("BEGIN").map_err(|e| e.to_string())?;
        {
            let mut st = conn.prepare("INSERT INTO h (id, v) VALUES (?1, ?2)").map_err(|e| e.to_string())?;
            for (i, row) in part.chunks_exact(dim).enumerate() {
                st.execute(params![(from + i) as i64, bytes_of(row)]).map_err(|e| e.to_string())?;
            }
        }
        conn.execute_batch("COMMIT").map_err(|e| e.to_string())?;
        base.extend_from_slice(&part);
        if segs > 1 {
            ix.seal(&conn).map_err(|e| e.to_string())?;
        }
    }
    // the queries, and their exact top 10 over the rows
    let mut q = File::open(req(o, "queries")?).map_err(|e| e.to_string())?;
    let queries = read_rows(&mut q, 0, nq, src, dim, unit)?;
    fs::write(format!("{db}.queries"), bytes_of(&queries)).map_err(|e| e.to_string())?;
    let mut truth = Vec::new();
    for qv in queries.chunks_exact(dim) {
        let mut sc: Vec<(f32, u32)> = base
            .chunks_exact(dim)
            .enumerate()
            .map(|(i, r)| {
                let d: f32 = if unit {
                    -r.iter().zip(qv).map(|(a, b)| a * b).sum::<f32>()
                } else {
                    r.iter().zip(qv).map(|(a, b)| (a - b) * (a - b)).sum::<f32>()
                };
                (d, i as u32)
            })
            .collect();
        sc.select_nth_unstable_by(9, |a, b| a.0.total_cmp(&b.0));
        sc.truncate(10);
        truth.extend(sc.iter().map(|x| x.1.to_le_bytes()).flatten());
    }
    fs::write(format!("{db}.truth"), truth).map_err(|e| e.to_string())?;
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").ok();
    println!("FILL rows={rows} dim={dim} metric={} segs={segs} nq={nq}", req(o, "metric")?);
    Ok(())
}

/// `VmHWM` (the peak resident set) in bytes
fn hwm() -> u64 {
    fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|r| r.trim().strip_suffix("kB"))
        .and_then(|n| n.trim().parse::<u64>().ok())
        .map_or(0, |k| k * 1024)
}

fn load(o: &HashMap<String, String>) -> Result<(), String> {
    let db = req(o, "db")?;
    let op = req(o, "op")?;
    let threads: u32 = num(o, "threads")?;
    let efs: Vec<usize> = o
        .get("efs")
        .map_or("80,160,320", String::as_str)
        .split(',')
        .map(|s| s.parse().map_err(|_| "efs"))
        .collect::<Result<_, _>>()?;
    let conn = Connection::open(db).map_err(|e| e.to_string())?;
    // the dimension is read from a stored vector
    let dim = conn
        .query_row("SELECT length(v) FROM h LIMIT 1", [], |r| r.get::<_, i64>(0))
        .map_err(|e| e.to_string())? as usize
        / 4;
    let ix = SqliteIndex::open(&conn, "x", config(threads)).map_err(|e| e.to_string())?;
    // the host column read once with nothing done to it, for the share of the read in the load (the file is in the operating system's cache
    // for both runs that are compared)
    let t = Instant::now();
    let mut total = 0u64;
    {
        let mut st = conn.prepare("SELECT v FROM h").map_err(|e| e.to_string())?;
        let mut it = st.query([]).map_err(|e| e.to_string())?;
        while let Some(r) = it.next().map_err(|e| e.to_string())? {
            total += r.get_ref(0).map_err(|e| e.to_string())?.as_blob().map_err(|e| e.to_string())?.len() as u64;
        }
    }
    println!("T_SCAN {:.3}", t.elapsed().as_secs_f64());
    println!("SCANNED_BYTES {total}");
    let started = Instant::now();
    let first_tick = AtomicU64::new(0);
    let tick = || {
        let _ = first_tick.compare_exchange(0, started.elapsed().as_nanos() as u64 + 1, Ordering::Relaxed, Ordering::Relaxed);
    };
    let t = Instant::now();
    let published = match op {
        "seal" => {
            let plan = ix.prepare_seal_observed(&conn, &tick).map_err(|e| e.to_string())?.ok_or("no tail")?;
            println!("T_PREPARE {:.3}", t.elapsed().as_secs_f64());
            let ft = first_tick.load(Ordering::Relaxed);
            if ft > 0 {
                println!("T_READ_ENCODE {:.3}", (ft - 1) as f64 / 1e9);
                println!("T_GRAPH_IMAGE {:.3}", t.elapsed().as_secs_f64() - (ft - 1) as f64 / 1e9);
            }
            let t2 = Instant::now();
            let ok = ix.publish(&conn, &plan).map_err(|e| e.to_string())?;
            println!("T_PUBLISH {:.3}", t2.elapsed().as_secs_f64());
            ok
        }
        "merge" => {
            let plan = ix.prepare_merge(&conn, true).map_err(|e| e.to_string())?.ok_or("no merge")?;
            println!("T_PREPARE {:.3}", t.elapsed().as_secs_f64());
            let t2 = Instant::now();
            let ok = ix.publish_merge(&conn, &plan).map_err(|e| e.to_string())?;
            println!("T_PUBLISH {:.3}", t2.elapsed().as_secs_f64());
            ok
        }
        _ => return Err("--op is seal or merge".into()),
    };
    println!("T_TOTAL {:.3}", t.elapsed().as_secs_f64());
    println!("PUBLISHED {published}");
    println!("VMHWM_BYTES {}", hwm());
    println!("SEGMENTS {}", ix.segment_count(&conn).map_err(|e| e.to_string())?);
    // recall@10 at each effort, with queries that are not rows of the host table
    let qb = fs::read(format!("{db}.queries")).map_err(|e| e.to_string())?;
    let tb = fs::read(format!("{db}.truth")).map_err(|e| e.to_string())?;
    let queries: Vec<f32> = qb.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    let truth: Vec<u32> = tb.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    let nq = queries.len() / dim;
    let mut scratch = Scratch::new();
    for &ef in &efs {
        let mut hit = 0usize;
        for (i, q) in queries.chunks_exact(dim).enumerate() {
            let got = ix.search(&conn, q, &SearchParams::new(10, ef), &mut scratch).map_err(|e| e.to_string())?;
            let want = &truth[i * 10..(i + 1) * 10];
            hit += got.iter().filter(|h| want.contains(&(h.id as u32))).count();
        }
        println!("RECALL10_EF{ef} {:.4}", hit as f64 / (nq * 10) as f64);
    }
    let _ = std::io::stdout().flush();
    Ok(())
}
