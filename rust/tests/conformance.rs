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

#![cfg(not(any(loom, shuttle)))]

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use tiervec::{
    Batch, Config, FlatIndex, Hit, IdFilter, IdVector, Metric, Quant, Scratch, SearchParams,
    Sq8Kernel, SumOrder, TieredIndex,
};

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
    /// `mergeMaxSegmentRows`: the size limit of the tier that a `merge` operation opens (0: not set)
    merge_rows: u32,
    name: String,
    row: String,
    kind: String,
    replay: String,
    segments: Option<usize>,
    rows: usize,
    metric: Metric,
    ops: Vec<String>,
    after: Vec<String>,
    files: Vec<(String, u64, String)>,
    exact: Vec<Search>,
    bound: Vec<Search>,
    dir: PathBuf,
    qseed: i64,
    dim: usize,
    sq8: bool,
    /// `graph.outsideDraws`; 0 when the case has no such line
    outside_draws: u32,
    /// `flatQuant`: the codes of a `flat` case
    flat_quant: Quant,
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
        merge_rows: 0,
        name: String::new(),
        row: String::new(),
        kind: String::new(),
        replay: String::new(),
        segments: None,
        rows: 0,
        metric: Metric::L2,
        ops: vec![],
        after: vec![],
        files: vec![],
        exact: vec![],
        bound: vec![],
        dir: dir.to_path_buf(),
        sq8: false,
        outside_draws: 0,
        flat_quant: Quant::None,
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
            ["rows", v] => case.rows = v.parse().expect("rows"),
            ["metric", v] => {
                case.metric = match *v {
                    "L2" => Metric::L2,
                    "COSINE" => Metric::Cosine,
                    "DOT" => Metric::Dot,
                    other => panic!("unknown metric {other}"),
                }
            }
            ["qseed", v] => case.qseed = v.parse().expect("qseed"),
            ["mergeMaxSegmentRows", v] => case.merge_rows = v.parse().expect("mergeMaxSegmentRows"),
            ["dim", v] => case.dim = v.parse().expect("dim"),
            ["sq8", v] => case.sq8 = *v == "true",
            ["outsideDraws", v] => case.outside_draws = v.parse().expect("outsideDraws"),
            ["flatQuant", v] => {
                case.flat_quant = match *v {
                    "NONE" => Quant::None,
                    "SQ8" => Quant::Sq8,
                    "BINARY" => Quant::Binary,
                    other => panic!("unknown flatQuant {other}"),
                }
            }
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

/// The settings of `Conformance.config` of the Java build that matter in memory: the beam is not split between segments, and the tail has
/// no codes. The limits that decide a seal are far away: a seal is an operation of the list (`seal_now`).
fn tier_config(case: &Case) -> Config {
    // `Conformance.config` of the Java build: M 8, efConstruction 48, one build thread
    let mut cfg = Config::defaults();
    cfg.split_beam = false;
    cfg.graph.m = 8;
    cfg.graph.ef_construction = 48;
    cfg.graph.sq8 = case.sq8;
    cfg.graph.outside_draws = case.outside_draws;
    cfg.build_threads = 1;
    cfg
}

fn number(word: Option<&&str>, what: &str) -> Result<i64, String> {
    word.ok_or_else(|| format!("no {what}"))?
        .parse::<i64>()
        .map_err(|e| format!("{what}: {e}"))
}

fn adds(w: &[&str], dim: usize) -> Result<Vec<IdVector>, String> {
    let (first, count, stride, seed) = (
        number(w.get(1), "first")?,
        number(w.get(2), "count")?,
        number(w.get(3), "stride")?,
        number(w.get(4), "seed")?,
    );
    Ok((0..count)
        .map(|i| {
            let id = first + i * stride;
            IdVector {
                id,
                v: vec(seed, id, dim),
            }
        })
        .collect())
}

/// The operations that Rust can run on a tier: the in-memory writes and the seal. `checkpoint` and `reopen` need a directory (`Rig`), and
/// `merge` waits for phase 5.
fn run_op(tier: &TieredIndex, op: &str, dim: usize) -> Outcome {
    let w: Vec<&str> = op.split(' ').collect();
    match w[0] {
        "add" => {
            for a in adds(&w, dim)? {
                tier.add(a.id, &a.v).map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        "delete" => {
            let (first, count, stride) = (
                number(w.get(1), "first")?,
                number(w.get(2), "count")?,
                number(w.get(3), "stride")?,
            );
            for i in 0..count {
                tier.delete(first + i * stride).map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        "apply" => {
            // apply <first> <count> <stride> <seed> | <first> <count> <stride>
            let (first, count, stride) = (
                number(w.get(6), "delete first")?,
                number(w.get(7), "delete count")?,
                number(w.get(8), "delete stride")?,
            );
            let batch = Batch::new(
                adds(&w, dim)?,
                (0..count).map(|i| first + i * stride).collect(),
            );
            tier.apply(&batch).map_err(|e| e.to_string())
        }
        "seal" => tier.seal_now().map(|_| ()).map_err(|e| e.to_string()),
        other => Err(format!("no `{other}` yet (operation `{op}`)")),
    }
}

/// A tier with the directory that its checkpoints write to: the operations `checkpoint` and `reopen` of a case.
struct Rig {
    tier: TieredIndex,
    dir: PathBuf,
    cfg: Config,
    merge_rows: u32,
}

impl Rig {
    fn new(case: &Case, dir: PathBuf) -> Result<Rig, String> {
        let _ = fs::remove_dir_all(&dir);
        let cfg = tier_config(case);
        let tier = TieredIndex::create_with(case.dim, case.metric, cfg.clone(), SumOrder::Scalar)
            .map_err(|e| format!("create: {e}"))?;
        Ok(Rig {
            tier,
            dir,
            cfg,
            merge_rows: case.merge_rows,
        })
    }

    fn op(&mut self, op: &str, dim: usize) -> Outcome {
        match op {
            "checkpoint" => self
                .tier
                .checkpoint(&self.dir)
                .map_err(|e| format!("checkpoint: {e}")),
            "reopen" => {
                self.tier.close(); // the lock of the directory
                self.tier = TieredIndex::open_with(&self.dir, self.cfg.clone(), SumOrder::Scalar)
                    .map_err(|e| format!("reopen: {e}"))?;
                Ok(())
            }
            // the `merge` of Java: checkpoint, close, open with the size limit of the case, `mergeNow`
            "merge" => {
                self.tier
                    .checkpoint(&self.dir)
                    .map_err(|e| format!("checkpoint: {e}"))?;
                self.tier.close();
                self.cfg.max_segment_rows = self.merge_rows;
                self.tier = TieredIndex::open_with(&self.dir, self.cfg.clone(), SumOrder::Scalar)
                    .map_err(|e| format!("reopen: {e}"))?;
                self.tier
                    .merge_now()
                    .map(|_| ())
                    .map_err(|e| format!("merge: {e}"))
            }
            other => run_op(&self.tier, other, dim),
        }
    }
}

/// Searches as Java did and compares every recorded answer with the ids and score bits.
fn check_exact(tier: &TieredIndex, case: &Case) -> Outcome {
    let (seed, dim) = (case.qseed, case.dim);
    let mut scratch = Scratch::new();
    for s in &case.exact {
        let q = vec(seed, s.qindex, dim);
        let allow = filter(&s.filter);
        let mut params = SearchParams::new(s.k, s.ef).scan_below(s.scan_below);
        if let Some(a) = &allow {
            params = params.filter(a.as_ref());
        }
        let found = tier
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

/// A `flat` case: the operations run on a `FlatIndex`, and every recorded answer must come back with the same ids and score bits. As in
/// Java, the index has no delete in the case: the deleted ids are filtered out of the searches, so the plan (codes or exact) is the same.
fn flat_check(case: &Case) -> Outcome {
    let flat = FlatIndex::with_options(
        case.dim,
        case.metric,
        case.flat_quant,
        0,
        Sq8Kernel::DEFAULT,
        SumOrder::Scalar,
    )
    .map_err(|e| format!("create: {e}"))?;
    let mut alive = HashSet::new();
    for op in &case.ops {
        let w: Vec<&str> = op.split(' ').collect();
        let (first, count, stride) = (
            number(w.get(1), "first")?,
            number(w.get(2), "count")?,
            number(w.get(3), "stride")?,
        );
        for i in 0..count {
            let id = first + i * stride;
            match w[0] {
                "add" => {
                    let seed = number(w.get(4), "seed")?;
                    flat.add(id, &vec(seed, id, case.dim))
                        .map_err(|e| format!("add: {e}"))?;
                    alive.insert(id);
                }
                "delete" => {
                    alive.remove(&id);
                }
                other => return Err(format!("flat case with operation {other}")),
            }
        }
    }
    if alive.len() != case.rows {
        return Err(format!("{} live rows, Java has {}", alive.len(), case.rows));
    }
    for s in &case.exact {
        let q = vec(case.qseed, s.qindex, case.dim);
        let extra = filter(&s.filter);
        let both = |id: i64| alive.contains(&id) && extra.as_ref().is_none_or(|f| f.allows(id));
        let hits = flat
            .search(&q, s.k, Some(&both))
            .map_err(|e| format!("search: {e}"))?;
        if shown(&hits) != s.answer {
            return Err(format!("query {} (k={}) differs from Java", s.qindex, s.k));
        }
    }
    Ok(())
}

/// Read: open the files of Java, apply what comes after, and answer as Java did.
fn read_check(case: &Case, work: &Path, order: SumOrder) -> Outcome {
    if case.kind == "flat" {
        return flat_check(case);
    }
    copy_dir(&case.dir.join("index"), work);
    let tier =
        TieredIndex::open_with(work, tier_config(case), order).map_err(|e| format!("open: {e}"))?;
    if let Some(n) = case.segments
        && tier.segment_count() != n
    {
        return Err(format!("{} segments, Java has {n}", tier.segment_count()));
    }
    for op in &case.after {
        run_op(&tier, op, case.dim)?;
    }
    if tier.len() != case.rows {
        return Err(format!("{} live rows, Java has {}", tier.len(), case.rows));
    }
    check_exact(&tier, case)
}

/// Replay: run the operation list from scratch. It ends at the first operation that Rust cannot run yet (seal, checkpoint, reopen, merge);
/// when it can run them all, the answers are compared here (the same bits for a replay marked `exact`, the recall bound for `bound`).
fn replay_check(case: &Case) -> Outcome {
    // a flat case has no files: `flat_check` already runs its operation list
    if case.replay == "none" || case.kind == "flat" {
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
    let rig = replayed(case)?;
    if rig.tier.len() != case.rows {
        return Err(format!(
            "{} live rows, Java has {}",
            rig.tier.len(),
            case.rows
        ));
    }
    if case.replay == "exact" {
        return check_exact(&rig.tier, case);
    }
    check_bound(&rig.tier, case)
}

/// The operation list run from scratch, `checkpoint` and `reopen` included (a `merge` waits for phase 5), in a directory of its own.
fn replayed(case: &Case) -> Result<Rig, String> {
    let work = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("replay")
        .join(&case.name);
    let mut rig = Rig::new(case, work)?;
    for op in &case.ops {
        rig.op(op, case.dim)?;
    }
    Ok(rig)
}

/// The files that the checkpoints of the replay left are the files of Java, byte for byte: the manifest, the tombstone file, the tail file and
/// the segment files (the lock file is not one of them).
fn files_check(case: &Case, rig: &Rig) -> Outcome {
    let mut on_disk: Vec<String> = fs::read_dir(&rig.dir)
        .map_err(|e| e.to_string())?
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n != "LOCK")
        .collect();
    on_disk.sort();
    let recorded: Vec<String> = case.files.iter().map(|f| f.0.clone()).collect();
    if on_disk != recorded {
        return Err(format!("files {on_disk:?}, Java has {recorded:?}"));
    }
    for (name, size, hash) in &case.files {
        let bytes = fs::read(rig.dir.join(name)).map_err(|e| e.to_string())?;
        if bytes.len() as u64 != *size || &sha256(&bytes) != hash {
            return Err(format!(
                "{name} differs from the file of Java: {} bytes, Java has {size}",
                bytes.len()
            ));
        }
    }
    Ok(())
}

/// Files: a case whose operations Rust can run, and that ends in a checkpoint, writes the directory of Java byte for byte.
fn replay_files_check(case: &Case) -> Outcome {
    let runs = |op: &String| {
        matches!(
            op.split(' ').next(),
            Some("add" | "delete" | "apply" | "seal" | "checkpoint" | "reopen" | "merge")
        )
    };
    if case.kind != "tier"
        || case.files.is_empty()
        || !case.ops.iter().all(runs)
        || case.ops.last().is_none_or(|op| op != "checkpoint")
    {
        return Ok(());
    }
    let rig = replayed(case)?;
    files_check(case, &rig)?;
    FILES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

static FILES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A graph that was built here need not equal the graph of Java, so its answer is checked by recall against the exact top k that Java recorded.
fn check_bound(tier: &TieredIndex, case: &Case) -> Outcome {
    let (seed, dim) = (case.qseed, case.dim);
    let mut scratch = Scratch::new();
    for s in &case.bound {
        let q = vec(seed, s.qindex, dim);
        let allow = filter(&s.filter);
        let mut params = SearchParams::new(s.k, s.ef).scan_below(s.scan_below);
        if let Some(a) = &allow {
            params = params.filter(a.as_ref());
        }
        let found = tier
            .search(&q, &params, &mut scratch)
            .map_err(|e| format!("search: {e}"))?;
        let truth: Vec<i64> = s
            .answer
            .split(',')
            .map(|t| t.parse().expect("an id"))
            .collect();
        let hit = found.iter().filter(|h| truth.contains(&h.id)).count();
        let recall = hit as f64 / truth.len() as f64;
        if recall < s.min_recall {
            return Err(format!(
                "query {} (k={} ef={} filter={}): recall {recall} is below {}",
                s.qindex, s.k, s.ef, s.filter, s.min_recall
            ));
        }
    }
    Ok(())
}

/// Build: the tier that runs the operation list itself (writes, seals) is the tier of Java. Every build of the set is one thread (the config of
/// `Conformance` says so), so the graphs are the graphs of Java: the answers are the recorded ones, bit for bit, and each segment of the tier
/// writes the file that Java wrote. A case with an operation that Rust cannot run (`reopen`, `merge`) has no such replay and is left to its own check.
static BUILT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn build_check(case: &Case) -> Outcome {
    let runs = |op: &String| {
        matches!(
            op.split(' ').next(),
            Some("add" | "delete" | "apply" | "seal" | "checkpoint")
        )
    };
    if case.kind != "tier" || !case.ops.iter().all(runs) || !case.ops.iter().any(|o| o == "seal") {
        return Ok(());
    }
    let tier = TieredIndex::create_with(case.dim, case.metric, tier_config(case), SumOrder::Scalar)
        .map_err(|e| format!("create: {e}"))?;
    // a checkpoint writes files and changes no answer; the files that it writes are the check of phase 4
    for op in case.ops.iter().filter(|op| *op != "checkpoint") {
        run_op(&tier, op, case.dim)?;
    }
    let segments = tier.view().map_err(|e| e.to_string())?.segments().len();
    for op in &case.after {
        run_op(&tier, op, case.dim)?;
    }
    if tier.len() != case.rows {
        return Err(format!("{} live rows, Java has {}", tier.len(), case.rows));
    }
    check_exact(&tier, case).map_err(|e| format!("build: {e}"))?;
    if Some(segments) != case.segments {
        return Err(format!("{segments} segments, Java has {:?}", case.segments));
    }
    let work = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("build")
        .join(&case.name);
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let view = tier.view().map_err(|e| e.to_string())?;
    for (i, seg) in view.segments().iter().enumerate() {
        // `after` operations change no segment: they hide rows in the marks and write the tail
        let name = format!("seg-{:06}.tvs", i + 1);
        let file = work.join(&name);
        seg.write(&file).map_err(|e| e.to_string())?;
        let (got, want) = (
            fs::read(&file).map_err(|e| e.to_string())?,
            fs::read(case.dir.join("index").join(&name)).map_err(|e| e.to_string())?,
        );
        if got != want {
            let first = got.iter().zip(&want).position(|(a, b)| a != b);
            return Err(format!(
                "{name} differs from the file of Java: {} and {} bytes, the first difference at {first:?}",
                got.len(),
                want.len()
            ));
        }
    }
    let _ = fs::remove_dir_all(&work);
    BUILT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

fn run_case(case: &Case, work: &Path) -> Outcome {
    verify_files(case)?;
    read_check(case, work, SumOrder::Scalar)?;
    build_check(case)?;
    replay_files_check(case)?;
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
    let built = BUILT.load(std::sync::atomic::Ordering::Relaxed);
    let files = FILES.load(std::sync::atomic::Ordering::Relaxed);
    println!(
        "conformance: {} cases, {pass} pass, {xfail} expected to fail, {built} rebuilt by the tier from their operations (same answers, same segment files), {files} written by its checkpoints (same files as Java); results in {}",
        dirs.len(),
        out.display()
    );
    assert!(files >= 6, "only {files} cases were written by checkpoints");
    assert!(built >= 15, "only {built} cases were rebuilt");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The graph build gives the graph of Java where Java is deterministic (one build thread, which is every build below 256 rows): the tier
/// that replays `replay-seal` makes two segments, and their files are the files of Java, byte for byte.
#[test]
fn the_segments_of_a_replayed_seal_are_the_files_of_java() {
    let case = read_case(&conformance_dir().join("cases/replay-seal"));
    let rig = replayed(&case).expect("the replay");
    let view = rig.tier.view().expect("a view");
    let segments = view.segments();
    assert_eq!(Some(segments.len()), case.segments);
    let work = Path::new(env!("CARGO_TARGET_TMPDIR")).join("replay-seal");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    for (i, seg) in segments.iter().enumerate() {
        let name = format!("seg-{:06}.tvs", i + 1);
        let file = work.join(&name);
        seg.write(&file).expect("write the segment");
        let (got, want) = (
            fs::read(&file).unwrap(),
            fs::read(case.dir.join("index").join(&name)).unwrap(),
        );
        let first = got.iter().zip(&want).position(|(a, b)| a != b);
        assert!(
            got == want,
            "{name} differs from the file of Java: {} and {} bytes, the first difference at {first:?}",
            got.len(),
            want.len()
        );
    }
}
