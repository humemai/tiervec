//! Rust writes, Java reads (phase 3 of docs/RUST-PARITY.md, issue #71): tiers are built and sealed here, the segments are written with
//! `Segment::write`, and Java opens them with `SealedGraph.load` and searches (`rust/interop/java/.../RustSealInterop.java`). The other
//! direction, Java writes and Rust reads, is `tests/interop.rs` and `tests/conformance.rs`. Both tests here need the Java half and are
//! ignored by default; `rust/README.md` says how CI runs them:
//!
//! ```text
//! TIERVEC_SEAL_DIR=dir cargo test --release --test seal_interop -- --ignored write_segments
//! java ... ai.humem.tiervec.RustSealInterop dir
//! TIERVEC_SEAL_DIR=dir cargo test --release --test seal_interop -- --ignored java_returns_what_rust_returns
//! ```

#![cfg(not(any(loom, shuttle)))]

use std::fs;
use std::path::PathBuf;

use tiervec::{
    Config, Hit, IdFilter, Metric, Scratch, SearchParams, Segment, SumOrder, TieredIndex,
};

fn dir() -> PathBuf {
    PathBuf::from(std::env::var("TIERVEC_SEAL_DIR").expect("set TIERVEC_SEAL_DIR to a directory"))
}

/// splitmix64, as in `Conformance.mix` of the Java build (the same function is in tests/conformance.rs)
fn vector(seed: i64, id: i64, dim: usize) -> Vec<f32> {
    fn mix(z: u64) -> u64 {
        let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    let mut state = ((seed as u64) << 32).wrapping_add(id as u64);
    (0..dim)
        .map(|_| {
            state = mix(state);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

struct Query {
    k: usize,
    ef: usize,
    scan_below: f64,
    filter: &'static str,
    v: Vec<f32>,
}

struct Modulus(i64, i64);

impl IdFilter for Modulus {
    fn allows(&self, id: i64) -> bool {
        id.rem_euclid(self.0) == self.1
    }
}

fn search(seg: &Segment, q: &Query) -> Vec<Hit> {
    let eq = Modulus(3, 1);
    let mut params = SearchParams::new(q.k, q.ef).scan_below(q.scan_below);
    if q.filter != "none" {
        params = params.filter(&eq);
    }
    seg.search(&q.v, &params, &mut Scratch::new())
        .expect("search")
}

fn queries(dim: usize, seed: i64) -> Vec<Query> {
    let mut out = Vec::new();
    for i in 0..12i64 {
        let v = vector(seed, 1_000_000 + i, dim);
        out.push(Query {
            k: 10,
            ef: 60,
            scan_below: 0.02,
            filter: "none",
            v: v.clone(),
        });
        out.push(Query {
            k: 5,
            ef: 40,
            scan_below: 0.5,
            filter: "eq:3:1",
            v: v.clone(),
        });
        out.push(Query {
            k: 5,
            ef: 40,
            scan_below: 0.0,
            filter: "eq:3:1",
            v,
        });
    }
    out
}

fn shown(hits: &[Hit]) -> String {
    hits.iter()
        .map(|h| format!("{}:{:x}", h.id, h.score.to_bits()))
        .collect::<Vec<_>>()
        .join(",")
}

/// the tiers: both metrics that differ in the build (cosine normalizes), L2 and dot, with and without SQ8 codes, in dimensions that leave no
/// rest, a rest of 1, and a rest of several lanes; each tier is sealed twice, so the files are two segments of one tier. The fp16 copy of
/// the vectors (section `VEC16`, issue #568) is a third kind, with and without SQ8 codes: Rust writes it and Java reads it
fn tiers() -> Vec<(String, Metric, bool, bool, bool, usize)> {
    let mut out = Vec::new();
    for (name, metric) in [
        ("l2", Metric::L2),
        ("dot", Metric::Dot),
        ("cosine", Metric::Cosine),
    ] {
        for (kind, sq8, fp16, only) in [
            ("fp32", false, false, false),
            ("sq8", true, false, false),
            ("sq8-fp16", true, true, false),
            ("fp16", false, true, false),
            ("sq8only", true, false, true),
        ] {
            for dim in [3usize, 37, 128] {
                out.push((format!("{name}-{kind}-{dim}"), metric, sq8, fp16, only, dim));
            }
        }
    }
    out
}

#[test]
#[ignore = "needs the Java half; see the header of this file"]
fn write_segments() {
    let root = dir();
    fs::create_dir_all(&root).unwrap();
    let mut cases = String::new();
    let mut seed = 500;
    for (name, metric, sq8, fp16, only, dim) in tiers() {
        seed += 1;
        let mut cfg = Config::defaults();
        cfg.graph.m = 8;
        cfg.graph.ef_construction = 48;
        cfg.graph.sq8 = sq8;
        cfg.graph.fp16 = fp16;
        cfg.graph.sq8_only = only;
        let tier = TieredIndex::create_with(dim, metric, cfg, SumOrder::Scalar).unwrap();
        // 700 rows: more than 256, where the Java build starts to use several threads; this build is one thread whatever the setting
        for part in 0..2i64 {
            for id in part * 350..(part + 1) * 350 {
                tier.add(id, &vector(seed, id, dim)).unwrap();
            }
            if part == 0 {
                tier.add(5, &vector(seed + 1, 5, dim)).unwrap(); // a replace inside the tail: the segment holds the new copy only
            }
            assert!(tier.seal_now().unwrap());
        }
        let view = tier.view().unwrap();
        assert_eq!(view.segments().len(), 2);
        for (i, seg) in view.segments().iter().enumerate() {
            let file = format!("{name}-{i}.tvs");
            let _ = fs::remove_file(root.join(&file));
            seg.write(root.join(&file)).expect("write a segment");
            cases.push_str(&format!("case\t{file}\n"));
            for q in queries(dim, seed) {
                let hex: Vec<String> = q.v.iter().map(|x| format!("{:x}", x.to_bits())).collect();
                cases.push_str(&format!(
                    "q\t{}\t{}\t{}\t{}\t{}\n",
                    q.k,
                    q.ef,
                    q.scan_below,
                    q.filter,
                    hex.join(",")
                ));
            }
        }
    }
    fs::write(root.join("cases.tsv"), cases).unwrap();
}

#[test]
#[ignore = "needs the Java half; see the header of this file"]
fn java_returns_what_rust_returns() {
    let root = dir();
    let cases = fs::read_to_string(root.join("cases.tsv")).expect("cases.tsv");
    let answers = fs::read_to_string(root.join("answers.tsv")).expect("answers.tsv of Java");
    let mut a = answers.lines();
    let lanes = a.next().and_then(|l| l.strip_prefix("lanes\t")).unwrap();
    let order = match lanes {
        "0" => SumOrder::Scalar,
        "4" => SumOrder::Lanes4,
        "8" => SumOrder::Lanes8,
        "16" => SumOrder::Lanes16,
        other => panic!("no summation order for {other} float lanes"),
    };
    if std::env::var_os("TIERVEC_INTEROP_DEFAULT_JVM").is_some() {
        assert_eq!(SumOrder::jvm_default(), order, "the order of this JVM");
    }
    let mut seg: Option<Segment> = None;
    let (mut files, mut searches, mut hits) = (0, 0, 0);
    let mut wrong = Vec::new();
    for line in cases.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["case", file] => {
                let java = a.next().expect("a case line of Java");
                let g: Vec<&str> = java.split('\t').collect();
                assert_eq!(g[1], *file, "the answers are for another file");
                let s = Segment::load_with(root.join(file), order).expect("Rust reads its file");
                assert_eq!(
                    g[2].parse::<usize>().unwrap(),
                    s.info().n,
                    "{file}: the rows that Java loaded"
                );
                seg = Some(s);
                files += 1;
            }
            ["q", k, ef, sb, filter, hex] => {
                let v: Vec<f32> = hex
                    .split(',')
                    .map(|h| f32::from_bits(u32::from_str_radix(h, 16).unwrap()))
                    .collect();
                let q = Query {
                    k: k.parse().unwrap(),
                    ef: ef.parse().unwrap(),
                    scan_below: sb.parse().unwrap(),
                    filter: if *filter == "none" { "none" } else { "eq:3:1" },
                    v,
                };
                let got = shown(&search(seg.as_ref().unwrap(), &q));
                let java = a
                    .next()
                    .and_then(|l| l.strip_prefix("a\t"))
                    .expect("an answer of Java");
                searches += 1;
                hits += got.split(',').filter(|s| !s.is_empty()).count();
                if got != java {
                    wrong.push(format!("search {searches}: Rust {got}, Java {java}"));
                }
            }
            _ => panic!("line {line}"),
        }
    }
    assert!(a.next().is_none(), "Java answered more than was asked");
    assert!(files >= 36 && hits > 0, "{files} files, {hits} hits");
    println!(
        "seal_interop: {files} files written by Rust and read by Java, {searches} searches, {hits} hits"
    );
    assert!(
        wrong.is_empty(),
        "{} differ:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(10)].join("\n")
    );
}
