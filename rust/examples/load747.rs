//! The first load of a host column into the SQLite adapter (issue #747): build time, peak memory (`VmHWM`) and recall of the segment that the
//! load makes, for the build before the change (`--arm before`: `build_precision` is named `Fp32`, so the rows are held as fp32) and after it
//! (`--arm after`: `build_precision` is `None`, so the graph is built from the 8-bit codes); `--arm fp16` names `Fp16`, the build that a merge made
//! before the change. The data are clustered vectors from a fixed seed,
//! written to the host table first (in a file under `--dir`); the peak is counted from after that and the exact answers of the queries.
//!
//! ```text
//! cargo run --release --features sqlite-bundled --example load747 -- --arm before|fp16|after [--rows 20000] [--dim 128]
//!     [--metric cosine|l2] [--op seal|merge] [--threads T] [--efs 80,160,320] [--dir DIR]
//! ```
//!
//! `--op seal` seals the whole tail in one build; `--op merge` seals two halves first (not counted) and merges them. Without `--threads`
//! the build threads are the default of `Config`. Output lines are `KEY value`; `ROWS` and `ARM` come first.

use std::collections::HashMap;
use std::fs;
use std::process::ExitCode;
use std::time::Instant;

use rusqlite::{Connection, params};
use tiervec::{BuildPrecision, Config, Metric, Scratch, SearchParams, SqliteIndex};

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
    let mut i = 0;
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

fn num<T: std::str::FromStr>(
    o: &HashMap<String, String>,
    k: &str,
    default: T,
) -> Result<T, String> {
    o.get(k).map_or(Ok(default), |s| {
        s.parse().map_err(|_| format!("--{k} is not a number"))
    })
}

/// a generator with a fixed seed (xorshift64*)
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn uniform(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// about normal: the sum of four uniforms, centred
    fn normal(&mut self) -> f32 {
        (0..4).map(|_| self.uniform()).sum::<f32>() - 2.0
    }
}

/// `n` rows around the `centres`: a row is the centre of a random cluster plus a smaller spread; unit length for cosine
fn clustered(rng: &mut Rng, centres: &[Vec<f32>], n: usize, unit: bool) -> Vec<f32> {
    let mut out = Vec::with_capacity(n * centres[0].len());
    for _ in 0..n {
        let c = &centres[(rng.next() % centres.len() as u64) as usize];
        let row: Vec<f32> = c.iter().map(|x| x + 1.5 * rng.normal()).collect();
        let norm = row.iter().map(|x| x * x).sum::<f32>().sqrt();
        if unit && norm > 0.0 {
            out.extend(row.iter().map(|x| x / norm));
        } else {
            out.extend(row);
        }
    }
    out
}

fn bytes_of(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// `VmHWM` (the peak resident set) in bytes
fn hwm() -> Result<u64, String> {
    fs::read_to_string("/proc/self/status")
        .map_err(|e| format!("cannot read /proc/self/status: {e}"))?
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|r| r.trim().strip_suffix("kB"))
        .and_then(|n| n.trim().parse::<u64>().ok())
        .map(|k| k * 1024)
        .ok_or_else(|| "no VmHWM line in /proc/self/status".to_string())
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let o = opts(&args)?;
    let arm = o
        .get("arm")
        .map(String::as_str)
        .ok_or("--arm before|fp16|after is required")?;
    let precision = match arm {
        "before" => Some(BuildPrecision::Fp32),
        // the merge of host rows before #747 read them as fp16 (#734): the old default of `--op merge`
        "fp16" => Some(BuildPrecision::Fp16),
        "after" => None,
        _ => return Err("--arm is before, fp16 or after".into()),
    };
    let rows: usize = num(&o, "rows", 20_000)?;
    let dim: usize = num(&o, "dim", 128)?;
    let metric = match o.get("metric").map_or("cosine", String::as_str) {
        "cosine" => Metric::Cosine,
        "l2" => Metric::L2,
        _ => return Err("--metric is cosine or l2".into()),
    };
    let op = o.get("op").map_or("seal", String::as_str);
    if !matches!(op, "seal" | "merge") {
        return Err("--op is seal or merge".into());
    }
    let efs: Vec<usize> = o
        .get("efs")
        .map_or("80,160,320", String::as_str)
        .split(',')
        .map(|s| s.parse().map_err(|_| "--efs is a list of numbers"))
        .collect::<Result<_, _>>()?;
    let dir = o
        .get("dir")
        .cloned()
        .unwrap_or_else(|| std::env::temp_dir().to_string_lossy().into_owned());
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let db = format!("{dir}/load747-{arm}-{}.db", std::process::id());
    let unit = metric == Metric::Cosine;

    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.graph.build_precision = precision;
    cfg.max_segments = 1000;
    cfg.tail_limit = (rows as u32).saturating_mul(2).max(1_000_000);
    cfg.hard_tail_factor = 100;
    if let Some(t) = o.get("threads") {
        cfg.build_threads = t.parse().map_err(|_| "--threads is not a number")?;
    }
    println!("ROWS {rows}");
    println!("ARM {arm}");
    println!("THREADS {}", cfg.build_threads);

    // the host table is loaded first, with the data of a fixed seed
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let centres: Vec<Vec<f32>> = (0..(rows / 200).max(4))
        .map(|_| (0..dim).map(|_| 2.0 * rng.normal()).collect())
        .collect();
    let data = clustered(&mut rng, &centres, rows, unit);
    let queries = clustered(&mut rng, &centres, 200, unit);
    let _ = fs::remove_file(&db);
    let conn = Connection::open(&db).map_err(|e| e.to_string())?;
    conn.execute_batch(
        "PRAGMA synchronous=OFF; CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB NOT NULL);",
    )
    .map_err(|e| e.to_string())?;
    let ix = SqliteIndex::create_over(&conn, "x", "h", "v", dim, metric, cfg)
        .map_err(|e| e.to_string())?;
    let insert = |from: usize, to: usize| -> Result<(), String> {
        conn.execute_batch("BEGIN").map_err(|e| e.to_string())?;
        {
            let mut st = conn
                .prepare("INSERT INTO h (id, v) VALUES (?1, ?2)")
                .map_err(|e| e.to_string())?;
            for i in from..to {
                st.execute(params![i as i64, bytes_of(&data[i * dim..(i + 1) * dim])])
                    .map_err(|e| e.to_string())?;
            }
        }
        conn.execute_batch("COMMIT").map_err(|e| e.to_string())
    };
    if op == "merge" {
        insert(0, rows / 2)?;
        ix.seal(&conn).map_err(|e| e.to_string())?;
        insert(rows / 2, rows)?;
        ix.seal(&conn).map_err(|e| e.to_string())?;
    } else {
        insert(0, rows)?;
    }

    // the exact top 10 of the queries, before the peak is counted
    let truth: Vec<Vec<usize>> = queries
        .chunks_exact(dim)
        .map(|q| {
            let mut sc: Vec<(f32, usize)> = data
                .chunks_exact(dim)
                .enumerate()
                .map(|(i, r)| {
                    let d = if unit {
                        -r.iter().zip(q).map(|(a, b)| a * b).sum::<f32>()
                    } else {
                        r.iter().zip(q).map(|(a, b)| (a - b) * (a - b)).sum::<f32>()
                    };
                    (d, i)
                })
                .collect();
            sc.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            sc.iter().take(10).map(|x| x.1).collect()
        })
        .collect();
    drop(data);
    // the peak of the resident set starts here, at what the process holds now
    fs::write("/proc/self/clear_refs", "5")
        .map_err(|e| format!("the peak of the resident set could not be reset: {e}"))?;
    let start = hwm()?;
    let t = Instant::now();
    let ok = if op == "merge" {
        ix.merge_now(&conn).map_err(|e| e.to_string())?
    } else {
        ix.seal(&conn).map_err(|e| e.to_string())?
    };
    println!("T_BUILD {:.3}", t.elapsed().as_secs_f64());
    println!("DONE {ok}");
    println!("VMHWM_BYTES {}", hwm()?);
    println!("VMHWM_AT_START_BYTES {start}");
    println!(
        "SEGMENTS {}",
        ix.segment_count(&conn).map_err(|e| e.to_string())?
    );
    println!(
        "MEASURED {:?}",
        ix.segments_measured(&conn).map_err(|e| e.to_string())?
    );
    let mut scratch = Scratch::new();
    for &ef in &efs {
        let mut hit = 0usize;
        for (i, q) in queries.chunks_exact(dim).enumerate() {
            let got = ix
                .search(&conn, q, &SearchParams::new(10, ef), &mut scratch)
                .map_err(|e| e.to_string())?;
            hit += got
                .iter()
                .filter(|h| truth[i].contains(&(h.id as usize)))
                .count();
        }
        println!(
            "RECALL10_EF{ef} {:.4}",
            hit as f64 / (truth.len() * 10) as f64
        );
    }
    drop(ix);
    drop(conn);
    for ext in ["", "-wal", "-shm", "-journal"] {
        let _ = fs::remove_file(format!("{db}{ext}"));
    }
    Ok(())
}
