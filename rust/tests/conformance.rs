//! The conformance set (issue #418, phase 1): `conformance/cases/<name>/` holds a golden index directory that the Java build wrote from a
//! seeded operation list, and `case.tsv` with the operations, the hashes of the files and the answers of Java, score bits included. Each case
//! is a check that Rust either passes or does not pass yet:
//!
//! - read: open a copy of the files, apply the operations that come after the open, search, and return the recorded ids and score bits;
//! - replay: run the operation list itself and return the recorded bits (a flat scan) or a recall of the recorded bound (a graph).
//!
//! `conformance/rust-expected-fail.tsv` lists the cases that fail today. The test fails when a case that is not listed fails, and also when a
//! listed case passes (remove it from the list and run `scripts/parity.py --write`), so that the parity table cannot go stale. The outcome of
//! every case is written to `target/conformance-results.tsv` (or the path in `TIERVEC_CONFORMANCE_RESULTS`), which `scripts/parity.py` reads.
//! `conformance/README.md` gives the format of the files.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use tiervec::{Hit, IdFilter, Scratch, SealedIndex, SearchParams, SumOrder};

// ---------------------------------------------------------------------------------------------------------------- SHA-256 (FIPS 180-4)

fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [
                t1.wrapping_add(t2),
                v[0],
                v[1],
                v[2],
                v[3].wrapping_add(t1),
                v[4],
                v[5],
                v[6],
            ];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[test]
fn sha256_known_answers() {
    assert_eq!(
        sha256(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

// ---------------------------------------------------------------------------------------------------------------- the files of a case

struct Case {
    name: String,
    row: String,
    kind: String,
    replay: String,
    segments: Option<usize>,
    ops: Vec<String>,
    after: Vec<String>,
    files: Vec<(String, u64, String)>,
    exact: Vec<Search>,
    bound: Vec<Search>,
    dir: PathBuf,
    qseed: i64,
    dim: usize,
}

struct Search {
    k: usize,
    ef: usize,
    scan_below: f64,
    filter: String,
    qindex: i64,
    /// the recorded hits, or for a bound the true top k ids
    answer: String,
    min_recall: f64,
}

fn read_case(dir: &Path) -> Case {
    let text = fs::read_to_string(dir.join("case.tsv")).expect("case.tsv");
    let mut case = Case {
        name: String::new(),
        row: String::new(),
        kind: String::new(),
        replay: String::new(),
        segments: None,
        ops: vec![],
        after: vec![],
        files: vec![],
        exact: vec![],
        bound: vec![],
        dir: dir.to_path_buf(),
        qseed: 0,
        dim: 0,
    };
    let mut lanes = String::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["conformance", v] => assert_eq!(*v, "1", "format of the files"),
            ["case", v] => case.name = v.to_string(),
            ["row", v] => case.row = v.to_string(),
            ["kind", v] => case.kind = v.to_string(),
            ["replay", v] => case.replay = v.to_string(),
            ["lanes", v] => lanes = v.to_string(),
            ["segments", v] => case.segments = Some(v.parse().expect("segments")),
            ["qseed", v] => case.qseed = v.parse().expect("qseed"),
            ["dim", v] => case.dim = v.parse().expect("dim"),
            ["op", v] => case.ops.push(v.to_string()),
            ["after", v] => case.after.push(v.to_string()),
            ["file", name, size, hash] => case.files.push((
                name.to_string(),
                size.parse().expect("size"),
                hash.to_string(),
            )),
            ["exact", k, ef, sb, filter, q, hits] => case.exact.push(Search {
                k: k.parse().expect("k"),
                ef: ef.parse().expect("ef"),
                scan_below: sb.parse().expect("scan below"),
                filter: filter.to_string(),
                qindex: q.parse().expect("query index"),
                answer: hits.to_string(),
                min_recall: 1.0,
            }),
            ["bound", k, ef, sb, filter, q, min, truth] => case.bound.push(Search {
                k: k.parse().expect("k"),
                ef: ef.parse().expect("ef"),
                scan_below: sb.parse().expect("scan below"),
                filter: filter.to_string(),
                qindex: q.parse().expect("query index"),
                answer: truth.to_string(),
                min_recall: min.parse().expect("min recall"),
            }),
            _ => {}
        }
    }
    assert_eq!(lanes, "0", "{}: the files hold scalar scores", case.name);
    case
}

/// splitmix64, as in `Conformance.mix` of the Java build
fn mix(z: u64) -> u64 {
    let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The vector of a row or of a query, as `Conformance.vec` of the Java build writes it down in `conformance/README.md`.
fn vec(seed: i64, id: i64, dim: usize) -> Vec<f32> {
    let mut state = ((seed as u64) << 32).wrapping_add(id as u64);
    (0..dim)
        .map(|_| {
            state = mix(state);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

struct Set(HashSet<i64>);

impl IdFilter for Set {
    fn allows(&self, id: i64) -> bool {
        self.0.contains(&id)
    }
    fn allowed_count(&self) -> Option<u64> {
        Some(self.0.len() as u64)
    }
}

fn filter(spec: &str) -> Option<Box<dyn IdFilter>> {
    let parts: Vec<&str> = spec.split(':').collect();
    let number = |s: &str| s.parse::<i64>().expect("a number in a filter");
    match parts.as_slice() {
        ["none"] => None,
        ["eq", m, r] => {
            let (m, r) = (number(m), number(r));
            Some(Box::new(move |id: i64| id.rem_euclid(m) == r))
        }
        ["ne", m, r] => {
            let (m, r) = (number(m), number(r));
            Some(Box::new(move |id: i64| id.rem_euclid(m) != r))
        }
        ["set", ids] => Some(Box::new(Set(ids.split(';').map(number).collect()))),
        _ => panic!("unknown filter {spec}"),
    }
}

fn shown(hits: &[Hit]) -> String {
    hits.iter()
        .map(|h| format!("{}:{:x}", h.id, h.score.to_bits()))
        .collect::<Vec<_>>()
        .join(",")
}

// ---------------------------------------------------------------------------------------------------------------- the checks

type Outcome = Result<(), String>;

fn verify_files(case: &Case) -> Outcome {
    let index = case.dir.join("index");
    let mut on_disk: Vec<String> = match fs::read_dir(&index) {
        Ok(rd) => rd
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => vec![],
    };
    on_disk.sort();
    let recorded: Vec<String> = case.files.iter().map(|f| f.0.clone()).collect();
    assert_eq!(on_disk, recorded, "{}: files of the directory", case.name);
    for (name, size, hash) in &case.files {
        let bytes = fs::read(index.join(name)).expect("read a golden file");
        assert_eq!(bytes.len() as u64, *size, "{}: size of {name}", case.name);
        assert_eq!(&sha256(&bytes), hash, "{}: hash of {name}", case.name);
    }
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) {
    let _ = fs::remove_dir_all(to);
    fs::create_dir_all(to).expect("make a directory");
    if let Ok(rd) = fs::read_dir(from) {
        for e in rd {
            let e = e.expect("entry");
            fs::copy(e.path(), to.join(e.file_name())).expect("copy a file");
        }
    }
}

/// The operations that Rust can run. None yet: each of them waits for the write path (phase 2 and later of docs/RUST-PARITY.md).
fn run_op(op: &str) -> Outcome {
    let word = op.split(' ').next().unwrap_or("");
    Err(format!("no `{word}` yet (operation `{op}`)"))
}

/// Read: open the files of Java, apply what comes after, and answer as Java did.
fn read_check(case: &Case, work: &Path, order: SumOrder) -> Outcome {
    if case.kind == "flat" {
        return Err("no flat index yet".into());
    }
    copy_dir(&case.dir.join("index"), work);
    let index = SealedIndex::open_with(work, order).map_err(|e| format!("open: {e}"))?;
    if let Some(n) = case.segments
        && index.segment_count() != n
    {
        return Err(format!("{} segments, Java has {n}", index.segment_count()));
    }
    for op in &case.after {
        run_op(op)?;
    }
    let (seed, dim) = (case.qseed, case.dim);
    let mut scratch = Scratch::new();
    for s in &case.exact {
        let q = vec(seed, s.qindex, dim);
        let allow = filter(&s.filter);
        let mut params = SearchParams::new(s.k, s.ef).scan_below(s.scan_below);
        if let Some(a) = &allow {
            params = params.filter(a.as_ref());
        }
        let found = index
            .search(&q, &params, &mut scratch)
            .map_err(|e| format!("search: {e}"))?;
        if shown(&found) != s.answer {
            return Err(format!(
                "query {} (k={} ef={} filter={}) differs from Java",
                s.qindex, s.k, s.ef, s.filter
            ));
        }
    }
    Ok(())
}

/// Replay: run the operation list from scratch. Rust has no write path yet, so the first operation ends it; when it can run them all, the
/// answers are compared here (the same bits for a replay marked `exact`, the recall bound for `bound`).
fn replay_check(case: &Case) -> Outcome {
    if case.replay == "none" {
        return Ok(());
    }
    // the files must hold what the replay will be compared with
    match case.replay.as_str() {
        "exact" => assert!(!case.exact.is_empty(), "{}: no answers", case.name),
        "bound" => assert!(
            !case.bound.is_empty()
                && case
                    .bound
                    .iter()
                    .all(|b| b.min_recall > 0.0 && b.min_recall <= 1.0),
            "{}: no bounds",
            case.name
        ),
        other => panic!("{}: unknown replay kind {other}", case.name),
    }
    for op in &case.ops {
        run_op(op)?;
    }
    Err("the replay has no way to search yet".into())
}

fn run_case(case: &Case, work: &Path) -> Outcome {
    verify_files(case)?;
    read_check(case, work, SumOrder::Scalar)?;
    replay_check(case)
}

// ---------------------------------------------------------------------------------------------------------------- the test

fn conformance_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../conformance")
}

#[test]
fn conformance_cases_pass_or_are_listed() {
    let root = conformance_dir();
    let mut dirs: Vec<PathBuf> = fs::read_dir(root.join("cases"))
        .expect("conformance/cases")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    assert!(dirs.len() >= 30, "too few cases: {}", dirs.len());

    let listed_text =
        fs::read_to_string(root.join("rust-expected-fail.tsv")).expect("rust-expected-fail.tsv");
    let listed: Vec<String> = listed_text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| l.to_string())
        .collect();
    let mut sorted = listed.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(
        listed, sorted,
        "rust-expected-fail.tsv: one case per line, sorted, no duplicates"
    );

    let work = Path::new(env!("CARGO_TARGET_TMPDIR")).join("conformance");
    let mut results = String::from("case\trow\tstatus\tdetail\n");
    let (mut pass, mut xfail) = (0, 0);
    let mut problems = Vec::new();
    let mut names = HashSet::new();
    for dir in &dirs {
        let case = read_case(dir);
        assert_eq!(dir.file_name().unwrap().to_string_lossy(), case.name);
        names.insert(case.name.clone());
        let expected_fail = listed.contains(&case.name);
        let outcome = run_case(&case, &work);
        let (status, detail) = match (&outcome, expected_fail) {
            (Ok(()), false) => {
                pass += 1;
                ("pass", String::new())
            }
            (Err(why), true) => {
                xfail += 1;
                ("xfail", why.clone())
            }
            (Ok(()), true) => {
                problems.push(format!(
                    "{}: passes now. Remove it from conformance/rust-expected-fail.tsv and run `uv run scripts/parity.py --write` (row `{}`)",
                    case.name, case.row
                ));
                ("xpass", String::new())
            }
            (Err(why), false) => {
                problems.push(format!("{}: fails: {why}", case.name));
                ("fail", why.clone())
            }
        };
        results.push_str(&format!(
            "{}\t{}\t{status}\t{detail}\n",
            case.name, case.row
        ));
    }
    for name in &listed {
        if !names.contains(name) {
            problems.push(format!(
                "{name}: listed in rust-expected-fail.tsv but there is no such case"
            ));
        }
    }
    let out = std::env::var_os("TIERVEC_CONFORMANCE_RESULTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_TARGET_TMPDIR")).join("conformance-results.tsv"));
    fs::write(&out, &results).expect("write the results");
    println!(
        "conformance: {} cases, {pass} pass, {xfail} expected to fail; results in {}",
        dirs.len(),
        out.display()
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
