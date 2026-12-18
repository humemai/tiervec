//! The code-width screen of issue #74 at 1,000,000 rows, small enough to pack beside other jobs: one process per data set and width. It scans the
//! codes of one width in a flat scan, takes the best `10 * factor` rows, reranks them from the fp32 vectors with the exact metric, and reports
//! the recall@10 against an exact scan (ground truth computed in blocks, never held in memory). The vectors are mapped from the file, never
//! copied, so the resident bytes of the process are the codes and little else. No search latency is measured.
//!
//! Widths: `rabitq1`, `rabitq2`, `rabitq4` (`RabitqCodes`, one estimate per row) and `sq8` (`FlatIndex` with SQ8 codes and rerank factor 1,
//! asked for `10 * factor` hits). 16 bits (fp16) has no scan on main: it is only the construction precision of a graph build, so it is not here.
//!
//! ```text
//! cargo build --release --locked --example width74
//! width74 --width rabitq2 --metric dot --data base.bin --queries q.bin --dim 768 --rows 1000000 --nq 1000 --seed 1 --out OUT
//! ```
//!
//! Files: `base.bin` and `q.bin` are the big-ann layout (u32 rows, u32 dim, then fp32 rows); the file may hold fewer rows than its header says.
//! Writes `recall.tsv` (one line per factor), `build.tsv` (one line: kernel, cpu, commit, build seconds, memory, host load) and `truth.txt`.

#![allow(clippy::chunks_exact_to_as_chunks)]

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Instant;

use memmap2::Mmap;
use tiervec::{
    FlatIndex, Metric, Quant, Rabitq, RabitqCodes, RabitqQuery, Sq8Kernel, SumOrder,
    rabitq_kernel_name,
};

const K: usize = 10;
/// the rerank depths, fixed in the kit README before any run: the rerank looks at `K * factor` rows
const FACTORS: [usize; 6] = [1, 2, 4, 8, 16, 32];

struct Bin {
    map: Mmap,
    rows: usize,
    dim: usize,
    unit: bool,
}

impl Bin {
    fn open(path: &str, want: usize, dim: usize, unit: bool) -> Result<Bin, String> {
        let f = fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
        // SAFETY: the file is read only and is not changed while the screen runs
        let map = unsafe { Mmap::map(&f) }.map_err(|e| format!("{path}: {e}"))?;
        if map.len() < 8 {
            return Err(format!("{path}: shorter than its header"));
        }
        let head_dim = u32::from_le_bytes(map[4..8].try_into().expect("4")) as usize;
        if head_dim != dim {
            return Err(format!("{path}: dim {head_dim}, {dim} asked"));
        }
        let have = (map.len() - 8) / (4 * dim);
        if have < want {
            return Err(format!("{path}: {have} rows in the file, {want} asked"));
        }
        Ok(Bin {
            map,
            rows: want,
            dim,
            unit,
        })
    }

    fn row(&self, i: usize, out: &mut [f32]) {
        let s = 8 + i * self.dim * 4;
        for (o, b) in out
            .iter_mut()
            .zip(self.map[s..s + self.dim * 4].chunks_exact(4))
        {
            *o = f32::from_le_bytes(b.try_into().expect("4"));
        }
        if self.unit {
            let n = out.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
            out.iter_mut().for_each(|x| *x /= n);
        }
    }

    fn vec(&self, i: usize) -> Vec<f32> {
        let mut v = vec![0.0f32; self.dim];
        self.row(i, &mut v);
        v
    }
}

/// higher is nearer: the dot product, or the negative squared distance
fn score(metric: Metric, a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0.0f32; 8];
    for (x, y) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for l in 0..8 {
            acc[l] += if metric == Metric::L2 {
                let d = x[l] - y[l];
                -d * d
            } else {
                x[l] * y[l]
            };
        }
    }
    let mut s: f32 = acc.iter().sum();
    for (x, y) in a
        .chunks_exact(8)
        .remainder()
        .iter()
        .zip(b.chunks_exact(8).remainder())
    {
        s += if metric == Metric::L2 {
            -(x - y) * (x - y)
        } else {
            x * y
        };
    }
    s
}

fn status(key: &str) -> u64 {
    fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with(key))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
        * 1024
}

fn load_line() -> String {
    let la = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let psi = fs::read_to_string("/proc/pressure/cpu").unwrap_or_default();
    let psi = psi.lines().next().unwrap_or("").to_string();
    format!(
        "loadavg={} psi_cpu={}",
        la.split_whitespace().take(3).collect::<Vec<_>>().join("/"),
        psi.replace(' ', ";")
    )
}

fn cpu_model() -> String {
    fs::read_to_string("/proc/cpuinfo")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with("model name") || l.starts_with("Model name"))
        .and_then(|l| l.split_once(':'))
        .map_or("unknown".into(), |p| p.1.trim().to_string())
}

/// exact top-K of every query, rows split over `threads`, vectors decoded once per block
fn truth(base: &Bin, qs: &[Vec<f32>], metric: Metric, threads: usize) -> Vec<Vec<u32>> {
    let per = base.rows.div_ceil(threads);
    let parts: Vec<Vec<Vec<(f32, u32)>>> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads)
            .map(|t| {
                s.spawn(move || {
                    let (lo, hi) = (t * per, ((t + 1) * per).min(base.rows));
                    let mut best: Vec<Vec<(f32, u32)>> = vec![Vec::with_capacity(K + 1); qs.len()];
                    let mut v = vec![0.0f32; base.dim];
                    for r in lo..hi {
                        base.row(r, &mut v);
                        for (q, b) in qs.iter().zip(best.iter_mut()) {
                            let sc = score(metric, q, &v);
                            if b.len() < K || sc > b[b.len() - 1].0 {
                                let at = b.partition_point(|x| x.0 >= sc);
                                b.insert(at, (sc, r as u32));
                                b.truncate(K);
                            }
                        }
                    }
                    best
                })
            })
            .collect();
        hs.into_iter()
            .map(|h| h.join().expect("truth thread"))
            .collect()
    });
    (0..qs.len())
        .map(|i| {
            let mut all: Vec<(f32, u32)> =
                parts.iter().flat_map(|p| p[i].iter().copied()).collect();
            all.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            all.iter().take(K).map(|x| x.1).collect()
        })
        .collect()
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let o: HashMap<&str, &str> = args
        .chunks(2)
        .filter(|c| c.len() == 2)
        .map(|c| (c[0].trim_start_matches("--"), c[1].as_str()))
        .collect();
    let need = |k: &str| o.get(k).copied().ok_or(format!("--{k} is required"));
    let num = |k: &str, d: usize| {
        o.get(k).map_or(Ok(d), |v| {
            v.parse::<usize>().map_err(|e| format!("--{k}: {e}"))
        })
    };
    let (dim, rows, nq, seed, threads) = (
        num("dim", 768)?,
        num("rows", 1_000_000)?,
        num("nq", 1000)?,
        num("seed", 1)?,
        num("threads", 4)?.max(1),
    );
    let unit = o.get("unit").is_some_and(|u| *u == "1");
    let width = need("width")?;
    let metric = match need("metric")? {
        "dot" => Metric::Dot,
        "l2" => Metric::L2,
        m => return Err(format!("--metric dot or l2, not {m}")),
    };
    let out = Path::new(need("out")?);
    fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let base = Bin::open(need("data")?, rows, dim, unit)?;
    let queries = Bin::open(need("queries")?, nq, dim, unit)?;
    let qs: Vec<Vec<f32>> = (0..nq).map(|i| queries.vec(i)).collect();
    let commit = o.get("commit").copied().unwrap_or("unknown");
    let dataset = o.get("name").copied().unwrap_or("data");

    // ground truth, in blocks of rows; checked against the published truth when the file is given
    let t0 = Instant::now();
    let tr = truth(&base, &qs, metric, threads);
    let mut note = format!(
        "truth: {nq} queries x {rows} rows, {threads} threads, {:.1} s",
        t0.elapsed().as_secs_f64()
    );
    if let Some(gt) = o.get("gt") {
        let bytes = fs::read(gt).map_err(|e| format!("{gt}: {e}"))?;
        if bytes.len() < 8 {
            return Err(format!("{gt}: shorter than its header"));
        }
        let (gn, gk) = (
            u32::from_le_bytes(bytes[0..4].try_into().expect("4")) as usize,
            u32::from_le_bytes(bytes[4..8].try_into().expect("4")) as usize,
        );
        if gk < K || bytes.len() < 8 + gn * gk * 4 {
            return Err(format!(
                "{gt}: not a truth file of at least {K} ids per query"
            ));
        }
        let check = nq.min(gn);
        let mut same = 0usize;
        for (i, t) in tr.iter().take(check).enumerate() {
            let ids: Vec<u32> = (0..K)
                .map(|j| {
                    let p = 8 + (i * gk + j) * 4;
                    u32::from_le_bytes(bytes[p..p + 4].try_into().expect("4"))
                })
                .collect();
            same += t.iter().filter(|x| ids.contains(x)).count();
        }
        note += &format!(
            "; share of our top {K} that the published truth has, first {check} queries: {:.4}",
            same as f64 / (check * K) as f64
        );
    }
    fs::write(out.join("truth.txt"), format!("{note}\n")).map_err(|e| e.to_string())?;
    println!("{note}");

    let kernel: String;
    let anon0 = status("RssAnon:");
    let load0 = load_line();
    let tb = Instant::now();
    // the width under test: build the codes, and a closure that returns the best `n` row ids for a query
    let mut centroid = vec![0.0f64; dim];
    let mut rq_opt: Option<Rabitq> = None;
    let mut codes = RabitqCodes::new();
    let mut flat: Option<FlatIndex> = None;
    let mut v = vec![0.0f32; dim];
    let code_row_bytes: usize;
    match width {
        "rabitq1" | "rabitq2" | "rabitq4" => {
            let bits: usize = width[6..].parse().map_err(|_| "width".to_string())?;
            for r in 0..rows {
                base.row(r, &mut v);
                for (c, x) in centroid.iter_mut().zip(&v) {
                    *c += f64::from(*x);
                }
            }
            let cen: Vec<f32> = centroid.iter().map(|c| (c / rows as f64) as f32).collect();
            let rq = Rabitq::new(dim, bits, metric, Some(&cen), seed as u64)
                .map_err(|e| e.to_string())?;
            for r in 0..rows {
                base.row(r, &mut v);
                codes.push(&rq, &v);
            }
            code_row_bytes = rq.code_bytes() + 20;
            kernel = rq.kernel_name().to_string();
            rq_opt = Some(rq);
        }
        "sq8" => {
            let f = FlatIndex::with_options(
                dim,
                metric,
                Quant::Sq8,
                1,
                Sq8Kernel::DEFAULT,
                SumOrder::jvm_default(),
            )
            .map_err(|e| e.to_string())?;
            for r in 0..rows {
                base.row(r, &mut v);
                f.add(r as i64, &v).map_err(|e| e.to_string())?;
            }
            // the flat index also keeps the fp32 rows on the heap: bytes_held counts them, the codes are dim + 16 per row
            code_row_bytes = dim + 16; // SQ8 codes and the three per-row floats
            kernel = "flat-sq8-f8x4".to_string();
            flat = Some(f);
        }
        w => {
            return Err(format!(
                "width {w}: rabitq1, rabitq2, rabitq4 or sq8 (16 bits has no scan on main)"
            ));
        }
    }
    let build_s = tb.elapsed().as_secs_f64();
    let (anon1, file1, hwm) = (status("RssAnon:"), status("RssFile:"), status("VmHWM:"));
    let load1 = load_line();
    let anon_per_row = anon1.saturating_sub(anon0) as f64 / rows as f64;
    let held = flat.as_ref().map_or(0, |f| f.bytes_held());
    fs::write(
        out.join("build.tsv"),
        format!(
            "dataset\twidth\trows\tdim\tqueries\tseed\tkernel\tcpu\tcommit\tbuild_seconds\tcode_bytes_per_row\tanon_bytes_per_row\theld_bytes_per_row\tfile_rss_bytes\tpeak_rss_bytes\thost_cpu\thost_memory_gb\tload_before\tload_after\n{dataset}\t{width}\t{rows}\t{dim}\t{nq}\t{seed}\t{kernel}\t{}\t{commit}\t{build_s:.2}\t{code_row_bytes}\t{anon_per_row:.1}\t{:.1}\t{}\t{hwm}\t{}\t{}\t{load0}\t{load1}\n",
            cpu_model(),
            held as f64 / rows as f64,
            file1,
            std::env::var("HUMEM_HOST_CPU").unwrap_or_default(),
            std::env::var("HUMEM_HOST_MEMORY_GB").unwrap_or_default(),
        ),
    )
    .map_err(|e| e.to_string())?;
    println!(
        "BUILD width={width} kernel={kernel} seconds={build_s:.2} anon_bytes_per_row={anon_per_row:.1} code_bytes_per_row={code_row_bytes}"
    );

    let maxn = K * FACTORS[FACTORS.len() - 1];
    let mut hits = [0usize; FACTORS.len()];
    let mut reranked = [0usize; FACTORS.len()];
    let mut v2 = vec![0.0f32; dim];
    for (q, t) in qs.iter().zip(&tr) {
        let cand: Vec<u32> = if let Some(rq) = &rq_opt {
            let pq = RabitqQuery::new(rq, q);
            codes.top(rq, &pq, maxn).iter().map(|c| c.0).collect()
        } else {
            Vec::new()
        };
        // for the codes arms the order is the code estimate; for sq8 it is already the exact order of `10 * factor` rows, and a prefix of
        // the sq8 hits is not "the rerank of fewer rows", so the sq8 arm asks again per factor below
        for (fi, &fac) in FACTORS.iter().enumerate() {
            let picked: Vec<u32> = if rq_opt.is_some() {
                cand.iter().take(K * fac).copied().collect()
            } else {
                let f = flat.as_ref().expect("flat");
                f.search(q, K * fac, None)
                    .map_err(|e| e.to_string())?
                    .iter()
                    .map(|h| h.id as u32)
                    .collect()
            };
            let mut sc: Vec<(f32, u32)> = picked
                .iter()
                .map(|&r| {
                    base.row(r as usize, &mut v2);
                    (score(metric, q, &v2), r)
                })
                .collect();
            reranked[fi] += sc.len();
            sc.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            hits[fi] += sc.iter().take(K).filter(|x| t.contains(&x.1)).count();
        }
    }
    let mut tsv = String::from(
        "dataset\twidth\tkernel\tfactor\tcandidates\trecall@10\tqueries\treranked_rows\n",
    );
    for (fi, &fac) in FACTORS.iter().enumerate() {
        tsv += &format!(
            "{dataset}\t{width}\t{kernel}\t{fac}\t{}\t{:.4}\t{nq}\t{}\n",
            K * fac,
            hits[fi] as f64 / (nq * K) as f64,
            reranked[fi]
        );
    }
    fs::write(out.join("recall.tsv"), &tsv).map_err(|e| e.to_string())?;
    print!("{tsv}");
    println!("DONE kernel_of_rabitq_build={}", rabitq_kernel_name());
    Ok(())
}
