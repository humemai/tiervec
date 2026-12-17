//! The RaBitQ code widths (issue #74, #164, `src/rabitq.rs`) at the scale of a laptop: recall@10 of a scan of 1-, 2- and 4-bit codes plus an exact rerank
//! of the best `k * factor` rows, against an exact scan. It reads the data of the other screens (a directory with `meta.properties`, `vectors.f32` and
//! `queries.f32`), or draws clustered Gaussian vectors when `--data` is absent. It prints one TSV line per arm and factor, with the kernel that ran
//! (`TIERVEC_QUANT_KERNEL=portable` forces the portable form). It times nothing: a timed run is a kit on a bench host.
//!
//! ```text
//! cargo run --release --locked --example rabitq74 -- [--data DIR] --dim 768 --rows 20000 --queries 200 --seed 1
//! ```

#![allow(clippy::chunks_exact_to_as_chunks)]

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use tiervec::{Metric, Rabitq, RabitqCodes, RabitqQuery, rabitq_kernel_name, rabitq_mean};

const K: usize = 10;
const FACTORS: [usize; 5] = [1, 2, 4, 8, 16];

fn next(s: &mut u64) -> u64 {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    s.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

fn gauss(s: &mut u64) -> f32 {
    let u = |s: &mut u64| ((next(s) >> 11) as f64 + 1.0) / (1u64 << 53) as f64;
    let (a, b) = (u(s), u(s));
    ((-2.0 * a.ln()).sqrt() * (2.0 * std::f64::consts::PI * b).cos()) as f32
}

fn unit(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    v.iter_mut().for_each(|x| *x /= n);
}

fn read_floats(path: &Path, rows: usize, dim: usize) -> Result<Vec<f32>, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let want = rows * dim * 4;
    if bytes.len() < want {
        return Err(format!(
            "{} has {} bytes, {want} needed",
            path.display(),
            bytes.len()
        ));
    }
    Ok(bytes[..want]
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes(b.try_into().expect("4 bytes")))
        .collect())
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let o: HashMap<&str, &str> = args
        .chunks(2)
        .filter(|c| c.len() == 2)
        .map(|c| (c[0].trim_start_matches("--"), c[1].as_str()))
        .collect();
    let get = |k: &str, d: usize| {
        o.get(k)
            .map_or(Ok(d), |v| v.parse::<usize>().map_err(|e| e.to_string()))
    };
    let (dim, rows, nq, seed) = (
        get("dim", 768)?,
        get("rows", 20_000)?,
        get("queries", 200)?,
        get("seed", 1)?,
    );
    let (mut base, mut asked) = (Vec::with_capacity(rows * dim), Vec::with_capacity(nq * dim));
    if let Some(dir) = o.get("data") {
        let dir = Path::new(dir);
        let meta: HashMap<String, String> = fs::read_to_string(dir.join("meta.properties"))
            .map_err(|e| e.to_string())?
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        let data_dim: usize = meta
            .get("dim")
            .ok_or("meta.properties has no dim")?
            .parse()
            .map_err(|e: std::num::ParseIntError| e.to_string())?;
        if dim > data_dim {
            return Err(format!("the data has {data_dim} dimensions, {dim} asked"));
        }
        for (all, n, out) in [
            (
                read_floats(&dir.join("vectors.f32"), rows, data_dim)?,
                rows,
                &mut base,
            ),
            (
                read_floats(&dir.join("queries.f32"), nq, data_dim)?,
                nq,
                &mut asked,
            ),
        ] {
            for r in 0..n {
                let mut v = all[r * data_dim..r * data_dim + dim].to_vec();
                unit(&mut v);
                out.extend(v);
            }
        }
    } else {
        let mut s = 0x9E37_79B9 ^ seed as u64;
        let centres: Vec<f32> = (0..16 * dim).map(|_| gauss(&mut s)).collect();
        for (n, out) in [(rows, &mut base), (nq, &mut asked)] {
            for i in 0..n {
                let c = &centres[(i % 16) * dim..(i % 16 + 1) * dim];
                let mut v: Vec<f32> = c.iter().map(|x| x + 0.8 * gauss(&mut s)).collect();
                unit(&mut v);
                out.extend(v);
            }
        }
    }
    println!(
        "DATA rows={rows} dim={dim} queries={nq} seed={seed} kernel={}",
        rabitq_kernel_name()
    );
    let score = |q: &[f32], r: usize| -> f32 {
        base[r * dim..(r + 1) * dim]
            .iter()
            .zip(q)
            .map(|(a, b)| a * b)
            .sum()
    };
    let truth: Vec<Vec<usize>> = asked
        .chunks_exact(dim)
        .map(|q| {
            let mut all: Vec<(usize, f32)> = (0..rows).map(|r| (r, score(q, r))).collect();
            all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            all[..K].iter().map(|t| t.0).collect()
        })
        .collect();
    let centroid = rabitq_mean(&base, dim);
    println!("arm\tbytes_per_row\tkernel\tfactor\trecall@{K}");
    for bits in [1usize, 2, 4] {
        let rq = Rabitq::new(dim, bits, Metric::Dot, Some(&centroid), seed as u64)
            .map_err(|e| e.to_string())?;
        let mut codes = RabitqCodes::new();
        for row in base.chunks_exact(dim) {
            codes.push(&rq, row);
        }
        for factor in FACTORS {
            let mut hit = 0;
            for (q, t) in asked.chunks_exact(dim).zip(&truth) {
                let prepared = RabitqQuery::new(&rq, q);
                let mut picked: Vec<(usize, f32)> = codes
                    .top(&rq, &prepared, K * factor)
                    .iter()
                    .map(|&(r, _)| (r as usize, score(q, r as usize)))
                    .collect();
                picked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
                hit += picked[..K.min(picked.len())]
                    .iter()
                    .filter(|p| t.contains(&p.0))
                    .count();
            }
            println!(
                "rabitq{bits}\t{}\t{}\t{factor}\t{:.4}",
                rq.code_bytes() + 16,
                rq.kernel_name(),
                hit as f64 / (nq * K) as f64
            );
        }
    }
    Ok(())
}
