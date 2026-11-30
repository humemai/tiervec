//! The Rust driver of the comparison of issue #71 (`research/71-rust-pilot/PLAN.md`), arms `R` and `Z`. It does the steps of the Java
//! driver (`research/71-rust-pilot/harness/java/ai/humem/tiervec/Pilot71Driver.java`) in the same order and writes the same files, and
//! the runner (`research/71-rust-pilot/harness/run.py`) computes every figure from them. It is not part of the library.
//!
//! ```text
//! cargo build --release --locked --example pilot71
//! target/release/examples/pilot71 CELL ANSWERS LATENCIES [--warmup N] [--threads T]
//! ```

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Barrier;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use tiervec::{Hit, Scratch, SealedIndex, SearchParams, SumOrder};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pilot71: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let started = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        return Err("usage: pilot71 CELL ANSWERS LATENCIES [--warmup N] [--threads T]".into());
    }
    let cell = Path::new(&args[0]);
    let (mut warmup, mut threads) = (1usize, 0usize);
    let mut rest = args[3..].iter();
    while let Some(flag) = rest.next() {
        let value = rest
            .next()
            .ok_or_else(|| format!("{flag} needs a value"))?
            .parse::<usize>()
            .map_err(|e| format!("{flag}: {e}"))?;
        match flag.as_str() {
            "--warmup" => warmup = value,
            "--threads" => threads = value,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if warmup < 1 {
        return Err("--warmup is at least 1: the first untimed pass gives the answers".into());
    }
    let props = properties(&cell.join("cell.properties"))?;
    let get = |key: &str| -> Result<usize, String> {
        props
            .get(key)
            .ok_or_else(|| format!("cell.properties has no {key}"))?
            .parse::<usize>()
            .map_err(|e| format!("{key}: {e}"))
    };
    let (dim, k, ef) = (get("dim")?, get("k")?, get("ef")?);
    let queries = read_queries(&cell.join("queries.f32"), dim)?;

    let order = SumOrder::jvm_default();
    let index = SealedIndex::open_with(cell.join("index"), order).map_err(|e| e.to_string())?;
    let params = SearchParams::new(k, ef);
    let mut scratch = Scratch::new();
    let search = |q: &[f32], scratch: &mut Scratch| -> Result<Vec<Hit>, String> {
        index.search(q, &params, scratch).map_err(|e| e.to_string())
    };
    let first = search(&queries[0], &mut scratch)?;
    let first_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let first_in_process = started.elapsed().as_nanos();
    if first.is_empty() {
        return Err("query 0 found nothing".into());
    }

    let mut got: Vec<Vec<Hit>> = Vec::with_capacity(queries.len());
    for pass in 0..warmup {
        for q in &queries {
            let hits = search(q, &mut scratch)?;
            if pass == 0 {
                got.push(hits);
            }
        }
    }
    let rss = status("VmRSS:");

    let mut lat = Vec::with_capacity(queries.len());
    let mut mismatch = 0usize;
    let pass_start = Instant::now();
    for (q, want) in queries.iter().zip(&got) {
        let a = Instant::now();
        let hits = search(q, &mut scratch)?;
        lat.push(a.elapsed().as_nanos());
        if !same(&hits, want) {
            mismatch += 1;
        }
    }
    let pass_ns = pass_start.elapsed().as_nanos();

    let mut many_ns = 0u128;
    if threads > 1 {
        let go = Barrier::new(threads + 1);
        let bad: Vec<usize> = std::thread::scope(|s| {
            let workers: Vec<_> = (0..threads)
                .map(|_| {
                    s.spawn(|| {
                        // a search parameter set per thread: it may hold a filter, which need not be shared between threads
                        let params = SearchParams::new(k, ef);
                        let mut scratch = Scratch::new();
                        go.wait();
                        let mut bad = 0usize;
                        for (q, want) in queries.iter().zip(&got) {
                            match index.search(q, &params, &mut scratch) {
                                Ok(h) if same(&h, want) => {}
                                _ => bad += 1,
                            }
                        }
                        bad
                    })
                })
                .collect();
            go.wait();
            let a = Instant::now();
            let bad = workers
                .into_iter()
                .map(|w| w.join().expect("a search thread panicked"))
                .collect();
            many_ns = a.elapsed().as_nanos();
            bad
        });
        mismatch += bad.iter().sum::<usize>();
    }
    let peak = status("VmHWM:");

    let mut text = String::new();
    for hits in &got {
        let line: Vec<String> = hits
            .iter()
            .map(|h| format!("{}:{:x}", h.id, h.score.to_bits()))
            .collect();
        text.push_str(&line.join(","));
        text.push('\n');
    }
    fs::write(&args[1], text).map_err(|e| format!("{}: {e}", args[1]))?;
    let lines: String = lat.iter().map(|x| format!("{x}\n")).collect();
    fs::write(&args[2], lines).map_err(|e| format!("{}: {e}", args[2]))?;

    let out = [
        ("impl", "rust".to_string()),
        ("order", format!("{order:?}")),
        ("first_answer_unix_ns", first_at.to_string()),
        ("first_answer_in_process_ns", first_in_process.to_string()),
        ("segments", index.segment_count().to_string()),
        ("rows", index.len().to_string()),
        ("queries", queries.len().to_string()),
        ("warmup", warmup.to_string()),
        ("rss_kib", rss.to_string()),
        ("peak_rss_kib", peak.to_string()),
        ("timed_pass_ns", pass_ns.to_string()),
        ("threads", threads.to_string()),
        ("threads_pass_ns", many_ns.to_string()),
        ("repeat_mismatch", mismatch.to_string()),
    ];
    let mut stdout = std::io::stdout().lock();
    for (key, value) in out {
        writeln!(stdout, "{key}\t{value}").map_err(|e| e.to_string())?;
    }
    stdout.flush().map_err(|e| e.to_string())
}

fn same(a: &[Hit], b: &[Hit]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.id == y.id && x.score.to_bits() == y.score.to_bits())
}

fn properties(path: &Path) -> Result<HashMap<String, String>, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(text
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect())
}

fn read_queries(path: &Path, dim: usize) -> Result<Vec<Vec<f32>>, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if dim == 0 || bytes.len() % (dim * 4) != 0 {
        return Err(format!(
            "{}: {} bytes is not a whole number of rows",
            path.display(),
            bytes.len()
        ));
    }
    Ok(bytes
        .chunks_exact(dim * 4)
        .map(|row| {
            row.chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect()
        })
        .collect())
}

/// A `kB` line of `/proc/self/status`, or -1 where there is none.
fn status(key: &str) -> i64 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|l| l.strip_prefix(key))
                .and_then(|v| v.split_whitespace().next())
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(-1)
}
