//! Whole directories, in both directions (phase 4 of docs/RUST-PARITY.md, issue #434). The Java half is
//! `rust/interop/java/ai/humem/tiervec/RustDirInterop.java`. The steps, as CI runs them (`.github/workflows/rust.yml`):
//!
//! ```text
//! TIERVEC_DIR_INTEROP=root cargo test --release --test dir_interop -- --ignored 1_rust_writes
//! java ... ai.humem.tiervec.RustDirInterop root
//! TIERVEC_DIR_INTEROP=root cargo test --release --test dir_interop -- --ignored 2_rust_reads_and_goes_on
//! java ... ai.humem.tiervec.RustDirInterop root final
//! TIERVEC_DIR_INTEROP=root cargo test --release --test dir_interop -- --ignored 3_java_read_the_second_generation
//! ```
//!
//! Rust checkpoints a directory (segments, hidden rows and a tail); Java opens it, searches, goes on writing and checkpoints. Java writes a
//! directory the same way; Rust opens it, searches, goes on writing, checkpoints, and Java opens that. Every answer is compared as ids and score
//! bits, in the summation order of the JVM that ran (`lanes.tsv`).

#![cfg(not(any(loom, shuttle)))]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use tiervec::{
    Config, MergeMode, Metric, Scratch, SearchParams, SumOrder, TieredIndex, VectorStorage,
};

fn root() -> PathBuf {
    PathBuf::from(
        std::env::var("TIERVEC_DIR_INTEROP").expect("set TIERVEC_DIR_INTEROP to a directory"),
    )
}

/// splitmix64, as in `Conformance.mix` of the Java build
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

fn hex(v: &[f32]) -> String {
    v.iter()
        .map(|x| format!("{:x}", x.to_bits()))
        .collect::<Vec<_>>()
        .join(",")
}

fn unhex(s: &str) -> Vec<f32> {
    s.split(',')
        .map(|h| f32::from_bits(u32::from_str_radix(h, 16).unwrap()))
        .collect()
}

/// the cases: name, metric, dimension, seed
///
/// A case whose name ends in `-mapped` runs with `vectorStorage MAPPED` on both sides (phase 5b, #440): each side checkpoints after its first rows,
/// so that its tier has a directory and writes the files of its seals and merges when it builds them, and reads the other's directory mapped.
/// A case whose name ends in `-compact` is the compact layout (#449): `MAPPED` and `graph.sq8`, SQ8 codes on the heap and fp32 mapped. Its files
/// are compared byte for byte besides its answers: Rust and Java run the same operations with one build thread.
/// A case whose name has `-insert` in it runs with `mergeMode INSERT` on both sides (#446); its segment files are compared byte for byte too.
const CASES: [(&str, Metric, usize, i64); 12] = [
    ("l2", Metric::L2, 13, 701),
    ("cosine", Metric::Cosine, 13, 702),
    ("dot", Metric::Dot, 13, 703),
    ("l2-mapped", Metric::L2, 13, 704),
    ("cosine-mapped", Metric::Cosine, 13, 705),
    ("l2-compact", Metric::L2, 13, 706),
    ("cosine-compact", Metric::Cosine, 13, 707),
    ("dot-compact", Metric::Dot, 13, 708),
    ("l2-insert", Metric::L2, 13, 709),
    ("cosine-insert", Metric::Cosine, 13, 710),
    ("dot-insert", Metric::Dot, 13, 711),
    ("l2-compact-insert", Metric::L2, 13, 712),
];

fn is_compact(name: &str) -> bool {
    name.contains("-compact")
}

fn config_of(name: &str) -> Config {
    let mut cfg = Config::defaults();
    cfg.build_threads = 1;
    cfg.vector_storage = storage(name);
    cfg.graph.sq8 = is_compact(name);
    if name.contains("-insert") {
        cfg.merge_mode = MergeMode::Insert;
    }
    cfg
}

fn storage(name: &str) -> VectorStorage {
    if name.ends_with("-mapped") || is_compact(name) {
        VectorStorage::Mapped
    } else {
        VectorStorage::Auto
    }
}

/// the operations of a writer: adds with explicit vectors, deletes, replaces, a seal, and a checkpoint at the end
fn ops(seed: i64, dim: usize, first: i64, second: bool, mapped: bool) -> String {
    let mut s = String::new();
    let add = |s: &mut String, id: i64, salt: i64| {
        writeln!(s, "add\t{id}\t{}", hex(&vector(seed + salt, id, dim))).unwrap();
    };
    if !second {
        for id in first..first + 90 {
            add(&mut s, id, 0);
        }
        if mapped {
            s.push_str("checkpoint\n"); // the tier has a directory now: what it builds is written and mapped
        }
        s.push_str("seal\n");
        for id in first + 90..first + 110 {
            add(&mut s, id, 0);
        }
        for id in [3, 17, 50, 95, 100] {
            writeln!(s, "delete\t{}", first + id).unwrap();
        }
        add(&mut s, first + 7, 50); // a replace of a sealed row
        add(&mut s, first + 96, 50); // a replace in the tail
        add(&mut s, first + 3, 60); // an id that was deleted, added again
        s.push_str("seal\n"); // a second segment, with the hidden rows of the first
        s.push_str("merge\n"); // both into one, without the hidden rows
        add(&mut s, first + 8, 80); // a replace of a merged row
    } else {
        for id in first + 110..first + 135 {
            add(&mut s, id, 0);
        }
        for id in [1, 2, 60, 111, 120] {
            writeln!(s, "delete\t{}", first + id).unwrap();
        }
        add(&mut s, first + 10, 70);
        s.push_str("seal\n");
        s.push_str("merge\n");
        add(&mut s, first + 140, 0);
    }
    s.push_str("checkpoint\n");
    s
}

fn queries(seed: i64, dim: usize) -> Vec<(usize, usize, Vec<f32>)> {
    let mut out = Vec::new();
    for i in 0..24i64 {
        let (k, ef) = [(1, 10), (5, 50), (10, 200), (40, 100)][i as usize % 4];
        out.push((k, ef, vector(seed + 9000, i, dim)));
    }
    // a stored vector as its own query
    out.push((3, 100, vector(seed, 5, dim)));
    out.push((3, 100, vector(seed + 50, 7, dim)));
    out
}

fn apply(t: &TieredIndex, text: &str, dir: &Path) {
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f[0] {
            "add" => t.add(f[1].parse().unwrap(), &unhex(f[2])).unwrap(),
            "delete" => {
                t.delete(f[1].parse().unwrap()).unwrap();
            }
            "seal" => {
                t.seal_now().unwrap();
            }
            "merge" => {
                t.merge_now().unwrap();
            }
            "checkpoint" => t.checkpoint(dir).unwrap(),
            other => panic!("operation {other}"),
        }
    }
}

fn answers(t: &TieredIndex, case: &Path) -> String {
    let text = fs::read_to_string(case.join("queries.tsv")).unwrap();
    let mut scratch = Scratch::new();
    let mut out = String::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let params = SearchParams::new(f[1].parse().unwrap(), f[2].parse().unwrap());
        let hits = t.search(&unhex(f[3]), &params, &mut scratch).unwrap();
        let shown: Vec<String> = hits
            .iter()
            .map(|h| format!("{}:{:x}", h.id, h.score.to_bits()))
            .collect();
        writeln!(out, "{}", shown.join(",")).unwrap();
    }
    out
}

fn order(root: &Path) -> SumOrder {
    let lanes = fs::read_to_string(root.join("lanes.tsv")).expect("lanes.tsv of Java");
    let order = match lanes.trim().strip_prefix("lanes\t").unwrap() {
        "0" => SumOrder::Scalar,
        "4" => SumOrder::Lanes4,
        "8" => SumOrder::Lanes8,
        "16" => SumOrder::Lanes16,
        other => panic!("no summation order for {other} float lanes"),
    };
    if std::env::var_os("TIERVEC_INTEROP_DEFAULT_JVM").is_some() {
        assert_eq!(SumOrder::jvm_default(), order, "the order of this JVM");
    }
    order
}

/// What may differ between the scores of Java and Rust for one id. Every kernel of the JVM gives the bits of this crate at every length and in
/// every state of the JIT (issue #438, `KernelProbe` and the unit test of `kernel.rs`), and L2 and dot answers are equal bit for bit in every mode.
/// Under COSINE a JVM that runs vector code gives last bits that depend on the tier that compiled the Vector API calls of the search (C2 with its
/// vector intrinsics: the same answers from the interpreter, from C1 and from C2 with `-XX:-EnableVectorSupport` are the bits of this crate),
/// so there the ids must be equal and the scores within 1e-6 of each other, relative to 1 plus the score (`docs/CONFORMANCE.md`, "Tolerance").
fn tolerance(order: SumOrder, metric: Metric) -> u32 {
    if order == SumOrder::Scalar || metric != Metric::Cosine {
        0
    } else {
        4
    }
}

fn copy_dir(from: &Path, to: &Path) {
    let _ = fs::remove_dir_all(to);
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        fs::copy(e.path(), to.join(e.file_name())).unwrap();
    }
}

/// the difference, relative to the score plus 1, that two scores of one id may have when the JVM runs vector code (`tolerance`)
const LOOSE: f32 = 1e-6;

/// Whether two answers (`id:hex bits` separated by commas) are the same: the same ids, and the scores equal bit for bit, in the same order. With
/// `ulps` above 0 the scores of an id may differ by `LOOSE` (relative), and two ids whose scores are that close may change places.
fn alike(a: &str, b: &str, ulps: u32) -> bool {
    if ulps == 0 {
        return a == b;
    }
    let parse = |s: &str| -> std::collections::BTreeMap<i64, u32> {
        s.split(',')
            .filter(|e| !e.is_empty())
            .map(|e| {
                let (i, h) = e.split_once(':').unwrap();
                (i.parse().unwrap(), u32::from_str_radix(h, 16).unwrap())
            })
            .collect()
    };
    let (x, y) = (parse(a), parse(b));
    // the last bits of a score that is a sum of terms that cancel are far from the last bit of the score, so the limit is absolute
    x.len() == y.len()
        && x.iter().all(|(id, s)| {
            y.get(id).is_some_and(|t| {
                let (s, t) = (f32::from_bits(*s), f32::from_bits(*t));
                (s - t).abs() <= LOOSE * (1.0 + s.abs())
            })
        })
}

/// the answers differ: the first lines that do
fn same(what: &str, rust: &str, java: &str, ulps: u32) -> Result<usize, String> {
    let (r, j): (Vec<&str>, Vec<&str>) = (rust.lines().collect(), java.lines().collect());
    if r.len() != j.len() {
        return Err(format!(
            "{what}: {} answers of Rust, {} of Java",
            r.len(),
            j.len()
        ));
    }
    let wrong: Vec<String> = r
        .iter()
        .zip(&j)
        .enumerate()
        .filter(|(_, (a, b))| !alike(a, b, ulps))
        .map(|(i, (a, b))| format!("{what}: search {i}: Rust {a}, Java {b}"))
        .collect();
    if wrong.is_empty() {
        Ok(r.iter()
            .map(|l| l.split(',').filter(|s| !s.is_empty()).count())
            .sum())
    } else {
        Err(wrong.join("\n"))
    }
}

#[test]
#[ignore = "needs the Java half; see the header of this file"]
fn t1_rust_writes() {
    let root = root();
    for (name, metric, dim, seed) in CASES {
        let mapped = storage(name) == VectorStorage::Mapped;
        let case = root.join(name);
        let _ = fs::remove_dir_all(&case);
        fs::create_dir_all(&case).unwrap();
        fs::write(
            case.join("spec.tsv"),
            format!(
                "dim\t{dim}\nmetric\t{}\n",
                match metric {
                    Metric::L2 => "L2",
                    Metric::Cosine => "COSINE",
                    Metric::Dot => "DOT",
                }
            ),
        )
        .unwrap();
        let q: String = queries(seed, dim)
            .iter()
            .map(|(k, ef, v)| format!("q\t{k}\t{ef}\t{}\n", hex(v)))
            .collect();
        fs::write(case.join("queries.tsv"), q).unwrap();
        // the ids of Java's directory and of Rust's do not overlap in the files, so the two directions have their own rows
        fs::write(case.join("ops-a.tsv"), ops(seed, dim, 0, false, mapped)).unwrap();
        fs::write(case.join("ops-b.tsv"), ops(seed, dim, 0, true, mapped)).unwrap();
        let cfg = config_of(name);
        let t = TieredIndex::create_with(dim, metric, cfg, SumOrder::Scalar).unwrap();
        let dir = case.join("rust-first");
        apply(
            &t,
            &fs::read_to_string(case.join("ops-a.tsv")).unwrap(),
            &dir,
        );
        assert_eq!(t.segment_count(), 1);
        assert_eq!(t.segments_mapped(), [mapped], "{name}");
        assert!(t.pending_tail() > 0, "the directory has a tail");
        t.close();
        copy_dir(&dir, &case.join("rust-first-copy"));
    }
}

#[test]
#[ignore = "needs the Java half; see the header of this file"]
fn t2_rust_reads_and_goes_on() {
    let root = root();
    let order = order(&root);
    let (mut searches, mut hits) = (0, 0);
    let mut wrong = Vec::new();
    for (name, metric, _, _) in CASES {
        let case = root.join(name);
        let ulps = tolerance(order, metric);
        let cfg = || config_of(name);
        let mut check = |what: &str, got: String, want: &str| match same(what, &got, want, ulps) {
            Ok(n) => {
                searches += got.lines().count();
                hits += n;
            }
            Err(e) => wrong.push(e),
        };
        // the same operations, one build thread: the compact segment files of the two builds are the same bytes (#449)
        // (only in a JVM with the scalar twins: the graph is built in the summation order of the JVM, and the tier here builds in the scalar one)
        if (is_compact(name) || name.contains("-insert")) && order == SumOrder::Scalar {
            let files = |d: &str| -> Vec<Vec<u8>> {
                let mut v: Vec<Vec<u8>> = fs::read_dir(case.join(d))
                    .unwrap()
                    .map(|e| e.unwrap().path())
                    .filter(|p| p.extension().is_some_and(|e| e == "tvs"))
                    .map(|p| fs::read(p).unwrap())
                    .collect();
                v.sort();
                v
            };
            let (rust, java) = (files("rust-first-copy"), files("java-first"));
            assert!(!rust.is_empty(), "{name}: Rust wrote no segment file");
            assert_eq!(
                rust.iter().map(Vec::len).collect::<Vec<_>>(),
                java.iter().map(Vec::len).collect::<Vec<_>>(),
                "{name}: the segment files differ in size"
            );
            assert!(rust == java, "{name}: the segment files differ in content");
        }
        // Rust wrote, Java opened and answered: Rust opens a copy of the directory as it was, and answers the same
        let t = TieredIndex::open_with(case.join("rust-first-copy"), cfg(), order).unwrap();
        let java = fs::read_to_string(case.join("ans-java-open.tsv")).unwrap();
        check(
            &format!("{name}: Java opens the directory of Rust"),
            answers(&t, &case),
            &java,
        );
        t.close();
        // Java went on and checkpointed: Rust opens that generation
        let t = TieredIndex::open_with(case.join("rust-first"), cfg(), order).unwrap();
        let java = fs::read_to_string(case.join("ans-java-b.tsv")).unwrap();
        check(
            &format!("{name}: Rust opens the directory that Java went on with"),
            answers(&t, &case),
            &java,
        );
        t.close();
        // Java wrote: Rust opens it, then goes on writing and checkpoints; Java opens that in the next step
        let dir = case.join("java-first");
        let t = TieredIndex::open_with(&dir, cfg(), order).unwrap();
        let java = fs::read_to_string(case.join("ans-java-a.tsv")).unwrap();
        check(
            &format!("{name}: Rust opens the directory of Java"),
            answers(&t, &case),
            &java,
        );
        apply(
            &t,
            &fs::read_to_string(case.join("ops-b.tsv")).unwrap(),
            &dir,
        );
        let live = answers(&t, &case);
        t.close();
        // what Rust answers from memory, after it sealed and checkpointed, is what it answers from the files
        let t = TieredIndex::open_with(&dir, cfg(), order).unwrap();
        let reopened = answers(&t, &case);
        t.close();
        check(
            &format!("{name}: Rust reopens the generation that it wrote"),
            reopened.clone(),
            &live,
        );
        fs::write(case.join("ans-rust-b.tsv"), reopened).unwrap();
    }
    println!("dir_interop: {searches} searches, {hits} hits");
    assert!(
        wrong.is_empty(),
        "{} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(hits > 0);
}

#[test]
#[ignore = "needs the Java half; see the header of this file"]
fn t3_java_read_the_second_generation() {
    let root = root();
    let order = order(&root);
    let mut wrong = Vec::new();
    let mut hits = 0;
    for (name, metric, _, _) in CASES {
        let case = root.join(name);
        let ulps = tolerance(order, metric);
        let rust = fs::read_to_string(case.join("ans-rust-b.tsv")).unwrap();
        let java = fs::read_to_string(case.join("ans-java-after-rust.tsv")).unwrap();
        match same(
            &format!("{name}: Java opens the generation of Rust"),
            &rust,
            &java,
            ulps,
        ) {
            Ok(n) => hits += n,
            Err(e) => wrong.push(e),
        }
    }
    println!("dir_interop: Java read the second generation of Rust, {hits} hits");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(hits > 0);
}
