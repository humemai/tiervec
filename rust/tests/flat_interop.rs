//! The flat index against the Java `FlatIndex`, in both directions (phase 7 of `docs/RUST-PARITY.md`). Run by the job `rust` of the
//! workflow, with `RustFlatInterop.java`:
//!
//! 1. `java_writes`: Java builds 18 indexes (every metric; no codes, SQ8 with the four kernels, binary codes) and saves them. `rust_reads`
//!    loads each file, searches, and returns the same ids and score bits; saving what it loaded gives the bytes of the file of Java.
//! 2. `rust_writes_and_java_reads`: Rust builds the same indexes, saves them and records its answers; Java loads the files, gives the same
//!    answers, and saves them again to the same bytes.
//!
//! The scores that come back are fp32 scores of the stored vector, in the summation order of the JVM (`SumOrder`), so L2 and dot are equal
//! to the bit. Cosine is equal to the bit in the scalar JVM and within 1e-6 (relative) in a vector JVM, where the normalization of the
//! vector may differ in the last bit. A search that scans SQ8 codes picks its candidates with the arithmetic of the scalar twins of Java,
//! so in a vector JVM a candidate list can differ at a tie of the approximate scores: there the check is the overlap of the answers (at
//! least 90 percent) and equal scores for the ids that both return.

#![cfg(not(any(loom, shuttle)))]

use std::fs;
use std::path::PathBuf;

use tiervec::{FlatIndex, IdFilter, Metric, Quant, Sq8Kernel, SumOrder};

const ROWS: i64 = 700;
const QUERIES: i64 = 12;
const QSEED: i64 = 7;

struct Spec {
    name: String,
    dim: usize,
    metric: Metric,
    quant: Quant,
    sq8: Sq8Kernel,
}

fn specs() -> Vec<Spec> {
    let mut out = Vec::new();
    for (mname, metric) in [
        ("COSINE", Metric::Cosine),
        ("DOT", Metric::Dot),
        ("L2", Metric::L2),
    ] {
        out.push(Spec {
            name: format!("none-{mname}"),
            dim: 37,
            metric,
            quant: Quant::None,
            sq8: Sq8Kernel::DEFAULT,
        });
        for (kname, sq8) in [
            ("I8", Sq8Kernel::I8),
            ("F8", Sq8Kernel::F8),
            ("F8X4", Sq8Kernel::F8x4),
            ("BLOCK", Sq8Kernel::Block),
        ] {
            out.push(Spec {
                name: format!("sq8-{kname}-{mname}"),
                dim: 37,
                metric,
                quant: Quant::Sq8,
                sq8,
            });
        }
        out.push(Spec {
            name: format!("binary-{mname}"),
            dim: 130,
            metric,
            quant: Quant::Binary,
            sq8: Sq8Kernel::DEFAULT,
        });
    }
    out
}

fn mix(z: u64) -> u64 {
    let z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// the vector of the conformance set: a pure function of a seed and an id
fn vec(seed: i64, id: i64, dim: usize) -> Vec<f32> {
    let mut x = ((seed as u64) << 32).wrapping_add(id as u64);
    (0..dim)
        .map(|_| {
            x = mix(x);
            (((x >> 40) as i64 - (1 << 23)) as f32) / (1 << 23) as f32
        })
        .collect()
}

fn build(s: &Spec, order: SumOrder) -> FlatIndex {
    let f = FlatIndex::with_options(s.dim, s.metric, s.quant, 0, s.sq8, order).expect("create");
    for id in 0..ROWS {
        f.add(id, &vec(1, id, s.dim)).expect("add");
    }
    for id in 0..ROWS {
        if id % 11 == 7 {
            f.delete(id);
        }
    }
    for id in 3..13 {
        f.add(id, &vec(2, id, s.dim)).expect("replace");
    }
    f
}

struct Mod(i64, i64);

impl IdFilter for Mod {
    fn allows(&self, id: i64) -> bool {
        id.rem_euclid(self.0) == self.1
    }
}

fn search(f: &FlatIndex, dim: usize, k: usize, flt: &str, q: i64) -> String {
    let query = vec(QSEED, q, dim);
    let m = Mod(3, 1);
    let allow: Option<&dyn IdFilter> = if flt == "none" { None } else { Some(&m) };
    let hits = f.search(&query, k, allow).expect("search");
    hits.iter()
        .map(|h| format!("{}:{:x}", h.id, h.score.to_bits()))
        .collect::<Vec<_>>()
        .join(",")
}

fn root() -> PathBuf {
    PathBuf::from(
        std::env::var("TIERVEC_FLAT_INTEROP")
            .expect("set TIERVEC_FLAT_INTEROP to the directory of the run"),
    )
}

fn order_of(lanes: &str) -> SumOrder {
    match lanes {
        "0" => SumOrder::Scalar,
        "4" => SumOrder::Lanes4,
        "8" => SumOrder::Lanes8,
        "16" => SumOrder::Lanes16,
        other => panic!("no summation order for {other} float lanes"),
    }
}

fn lanes_name(order: SumOrder) -> &'static str {
    match order {
        SumOrder::Scalar => "0",
        SumOrder::Lanes4 => "4",
        SumOrder::Lanes8 => "8",
        SumOrder::Lanes16 => "16",
    }
}

fn parse(answer: &str) -> Vec<(i64, u32)> {
    if answer.is_empty() {
        return Vec::new();
    }
    answer
        .split(',')
        .map(|h| {
            let (id, bits) = h.split_once(':').expect("id:bits");
            (
                id.parse().expect("id"),
                u32::from_str_radix(bits, 16).expect("bits"),
            )
        })
        .collect()
}

/// whether the answer of Rust is the answer of Java, under the rules in the header of this file
fn same(case: &Spec, lanes: &str, got: &str, want: &str) -> Result<(), String> {
    if got == want {
        return Ok(());
    }
    let vector_jvm = lanes != "0";
    let (g, w) = (parse(got), parse(want));
    let close = |a: u32, b: u32| {
        let (a, b) = (f64::from(f32::from_bits(a)), f64::from(f32::from_bits(b)));
        (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1e-30)
    };
    if case.metric == Metric::Cosine
        && vector_jvm
        && g.len() == w.len()
        && g.iter().zip(&w).all(|(a, b)| a.0 == b.0 && close(a.1, b.1))
    {
        return Ok(());
    }
    if vector_jvm && case.quant == Quant::Sq8 {
        let common: Vec<_> = g.iter().filter(|a| w.iter().any(|b| b.0 == a.0)).collect();
        let same_scores = common.iter().all(|a| {
            let b = w.iter().find(|b| b.0 == a.0).expect("common");
            if case.metric == Metric::Cosine {
                close(a.1, b.1)
            } else {
                a.1 == b.1
            }
        });
        if same_scores && g.len() == w.len() && common.len() * 10 >= w.len() * 9 {
            return Ok(());
        }
    }
    Err(format!("{}: Rust {got}\n  Java {want}", case.name))
}

#[test]
#[ignore = "needs the files that rust/interop/java/ai/humem/tiervec/RustFlatInterop.java writes"]
fn java_writes_rust_reads() {
    let dir = root().join("java");
    let text = fs::read_to_string(dir.join("expected.tsv")).expect("expected.tsv");
    let mut lines = text.lines();
    let lanes = lines
        .next()
        .and_then(|l| l.strip_prefix("lanes\t"))
        .expect("lanes")
        .to_string();
    let order = order_of(&lanes);
    if std::env::var_os("TIERVEC_INTEROP_DEFAULT_JVM").is_some() {
        assert_eq!(
            SumOrder::jvm_default(),
            order,
            "the default order of the crate is not the one of this JVM"
        );
    }
    let all = specs();
    let mut current: Option<(&Spec, FlatIndex)> = None;
    let (mut files, mut searches) = (0, 0);
    let mut wrong = Vec::new();
    for line in lines {
        let p: Vec<&str> = line.split('\t').collect();
        match p.as_slice() {
            ["case", name, file] => {
                let spec = all
                    .iter()
                    .find(|s| s.name == *name)
                    .unwrap_or_else(|| panic!("unknown case {name}"));
                let bytes = fs::read(dir.join(file)).expect("file");
                let f = FlatIndex::load_with(&bytes[..], order)
                    .unwrap_or_else(|e| panic!("{name}: {e}"));
                let mut again = Vec::new();
                f.serialize(&mut again).expect("serialize");
                assert!(
                    again == bytes,
                    "{name}: Rust saves other bytes than the file of Java"
                );
                // the index that Rust builds from the same operations saves the same file
                let mut built = Vec::new();
                build(spec, order).serialize(&mut built).expect("serialize");
                assert!(
                    built == bytes,
                    "{name}: the index that Rust builds saves other bytes than Java"
                );
                current = Some((spec, f));
                files += 1;
            }
            ["q", k, flt, q, want] => {
                let (spec, f) = current.as_ref().expect("a case first");
                let got = search(
                    f,
                    spec.dim,
                    k.parse().expect("k"),
                    flt,
                    q.parse().expect("q"),
                );
                if let Err(e) = same(spec, &lanes, &got, want) {
                    wrong.push(e);
                }
                searches += 1;
            }
            _ => panic!("line {line}"),
        }
    }
    assert_eq!(files, all.len());
    println!(
        "Rust read {files} files of Java ({lanes} lanes) and gave {searches} answers, {} differ",
        wrong.len()
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
#[ignore = "writes the files that RustFlatInterop.java reads"]
fn rust_writes() {
    let dir = root().join("rust");
    fs::create_dir_all(&dir).expect("dir");
    let order = std::env::var("TIERVEC_FLAT_LANES")
        .map_or_else(|_| SumOrder::jvm_default(), |l| order_of(&l));
    let mut out = format!("lanes\t{}\n", lanes_name(order));
    for s in specs() {
        let f = build(&s, order);
        let file = format!("{}.flat", s.name);
        let mut bytes = Vec::new();
        f.serialize(&mut bytes).expect("serialize");
        fs::write(dir.join(&file), &bytes).expect("write");
        out.push_str(&format!("case\t{}\t{file}\n", s.name));
        for q in 0..QUERIES {
            for k in [1usize, 10, 60] {
                for flt in ["none", "eq:3:1"] {
                    out.push_str(&format!(
                        "q\t{k}\t{flt}\t{q}\t{}\n",
                        search(&f, s.dim, k, flt, q)
                    ));
                }
            }
        }
    }
    fs::write(dir.join("expected.tsv"), out).expect("expected.tsv");
}
