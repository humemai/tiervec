//! The IVF index against the Java `IvfIndex` (phase 7 of `docs/RUST-PARITY.md`). Java has no file for an IVF index, so the test is a
//! reproduction: `RustIvfInterop.java` builds 24 indexes from fixed operation lists (a bulk build, a build that the index starts itself at
//! `trainAt`, deletes, replaces, `compact`, `retrain`, overlap 2) and records the number of lists, the size of every list and what its
//! searches returned. The Rust index runs the same operations and must give the same lists, which means the same centroids and the same
//! assignment, and the same ids and score bits. Run by the job `rust` of the workflow.
//!
//! Tolerances as in `flat_interop.rs`: L2 and dot to the bit; cosine to the bit in the scalar JVM and within 1e-6 (relative) in a vector JVM;
//! a search on SQ8 codes picks its candidates with the arithmetic of the scalar twins of Java, so in a vector JVM the check is the overlap of
//! the answers (at least 90 percent) and equal scores for the ids that both return.

#![cfg(not(any(loom, shuttle)))]

use std::fs;
use std::path::PathBuf;

use tiervec::{IdFilter, IvfIndex, IvfParams, Metric, Quant, SumOrder};

const QSEED: i64 = 11;
const QUERIES: i64 = 10;

struct Spec {
    name: String,
    dim: usize,
    metric: Metric,
    quant: Quant,
    overlap: usize,
    nlist: usize,
    train_at: usize,
    seed: i64,
    kind: &'static str,
}

fn specs() -> Vec<Spec> {
    let mut out = Vec::new();
    for (mname, metric) in [
        ("COSINE", Metric::Cosine),
        ("DOT", Metric::Dot),
        ("L2", Metric::L2),
    ] {
        for (qname, quant) in [("NONE", Quant::None), ("SQ8", Quant::Sq8)] {
            let mut push = |prefix: &str,
                            dim: usize,
                            overlap: usize,
                            nlist: usize,
                            train_at: usize,
                            seed: i64,
                            kind: &'static str| {
                out.push(Spec {
                    name: format!("{prefix}-{qname}-{mname}"),
                    dim,
                    metric,
                    quant,
                    overlap,
                    nlist,
                    train_at,
                    seed,
                    kind,
                })
            };
            push("bulk", 24, 1, 0, 1000, 42, "bulk");
            push("overlap", 24, 2, 30, 1000, 7, "bulk");
            push("grown", 17, 1, 0, 700, 3, "grown");
            push("churn", 17, 2, 0, 500, 5, "churn");
        }
    }
    out
}

fn mix(z: u64) -> u64 {
    let z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn vec(seed: i64, id: i64, dim: usize) -> Vec<f32> {
    let mut x = ((seed as u64) << 32).wrapping_add(id as u64);
    (0..dim)
        .map(|_| {
            x = mix(x);
            (((x >> 40) as i64 - (1 << 23)) as f32) / (1 << 23) as f32
        })
        .collect()
}

fn build(s: &Spec, order: SumOrder) -> IvfIndex {
    let p = IvfParams {
        quant: s.quant,
        overlap: s.overlap,
        nlist: s.nlist,
        train_at: s.train_at,
        seed: s.seed,
        threads: 2,
        ..IvfParams::default()
    };
    let (dim, metric) = (s.dim, s.metric);
    match s.kind {
        "bulk" => {
            let n = 2500i64;
            let ids: Vec<i64> = (0..n).collect();
            let flat: Vec<f32> = ids.iter().flat_map(|&i| vec(1, i, dim)).collect();
            IvfIndex::from_vectors(&ids, &flat, dim, metric, p, order).expect("from_vectors")
        }
        "grown" => {
            let x = IvfIndex::new(dim, metric, p, order).expect("new");
            for id in 0..1500 {
                x.add(id, &vec(1, id, dim)).expect("add");
            }
            for id in (0..1500).step_by(9) {
                x.delete(id);
            }
            x
        }
        _ => {
            let x = IvfIndex::new(dim, metric, p, order).expect("new");
            for id in 0..1200 {
                x.add(id, &vec(1, id, dim)).expect("add");
            }
            for id in (0..1200).step_by(5) {
                x.delete(id);
            }
            for id in (1..1200).step_by(13) {
                x.add(id, &vec(2, id, dim)).expect("replace");
            }
            x.compact();
            x.retrain();
            for id in 1200..1500 {
                x.add(id, &vec(1, id, dim)).expect("add");
            }
            x
        }
    }
}

struct Mod(i64, i64);

impl IdFilter for Mod {
    fn allows(&self, id: i64) -> bool {
        id.rem_euclid(self.0) == self.1
    }
}

fn search(x: &IvfIndex, dim: usize, k: usize, flt: &str, np: usize, q: i64) -> String {
    let m = Mod(3, 1);
    let allow: Option<&dyn IdFilter> = if flt == "none" { None } else { Some(&m) };
    let hits = x.search(&vec(QSEED, q, dim), k, allow, np).expect("search");
    hits.iter()
        .map(|h| format!("{}:{:x}", h.id, h.score.to_bits()))
        .collect::<Vec<_>>()
        .join(",")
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
#[ignore = "needs the file that rust/interop/java/ai/humem/tiervec/RustIvfInterop.java writes"]
fn rust_reproduces_the_indexes_of_java() {
    let root = PathBuf::from(
        std::env::var("TIERVEC_IVF_INTEROP").expect("set TIERVEC_IVF_INTEROP to the directory"),
    );
    let text = fs::read_to_string(root.join("expected.tsv")).expect("expected.tsv");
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
    let mut current: Option<(&Spec, IvfIndex)> = None;
    let (mut cases, mut searches) = (0, 0);
    let mut wrong = Vec::new();
    for line in lines {
        let p: Vec<&str> = line.split('\t').collect();
        match p.as_slice() {
            ["case", name, nlist, size, sizes] => {
                let spec = all
                    .iter()
                    .find(|s| s.name == *name)
                    .unwrap_or_else(|| panic!("unknown case {name}"));
                let x = build(spec, order);
                assert_eq!(x.nlist().to_string(), *nlist, "{name}: lists");
                assert_eq!(x.size().to_string(), *size, "{name}: size");
                let mine: Vec<String> = x.list_sizes().iter().map(|n| n.to_string()).collect();
                assert_eq!(&mine.join(","), sizes, "{name}: the size of every list");
                current = Some((spec, x));
                cases += 1;
            }
            ["q", k, flt, np, q, want] => {
                let (spec, x) = current.as_ref().expect("a case first");
                let got = search(
                    x,
                    spec.dim,
                    k.parse().expect("k"),
                    flt,
                    np.parse().expect("nprobe"),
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
    assert_eq!(cases, all.len());
    let _ = QUERIES;
    println!(
        "Rust rebuilt {cases} indexes of Java ({lanes} lanes) with the same lists and gave {searches} answers, {} differ",
        wrong.len()
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
