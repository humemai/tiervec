//! The model test of the write path (docs/RUST-WRITE-PATH-DESIGN.md, "Test plan"): random operation lists (add, delete, apply, search, and a
//! snapshot of the view) are run on a `TieredIndex` and on a plain reference model, a map from id to vector that searches by brute force.
//! A seal (`seal_now`) is one of the operations: it builds a graph from the tail, and no answer, version or kept view may change. After every operation the two must agree on the live ids, the version and the answer of a search; and every view that was kept must still
//! answer, at the end, as the model did when it was taken (search at a version).
//!
//! Two kinds of base: an empty tier, where the vectors are small whole numbers so that every score is exact whatever the order of the sums,
//! and the answers must be equal bit for bit; and the golden directories of `conformance/`, opened with their segments, hidden rows and
//! graphs, where the scores are not whole and the check is the score at each place of the answer within 1e-4, and that every hit is a live id
//! with its own score.

#![cfg(not(any(loom, shuttle)))]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use proptest::collection::vec as pvec;
use proptest::prelude::*;
use tiervec::{
    Batch, Config, Hit, IdVector, Metric, Scratch, SearchParams, SumOrder, TieredIndex, View,
};

use std::sync::Arc;

/// splitmix64, as in `Conformance.mix` of the Java build (the same function is in tests/conformance.rs)
fn mix(z: u64) -> u64 {
    let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn conformance_vec(seed: i64, id: i64, dim: usize) -> Vec<f32> {
    let mut state = ((seed as u64) << 32).wrapping_add(id as u64);
    (0..dim)
        .map(|_| {
            state = mix(state);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Numbers {
    /// small whole numbers: every sum is exact, so scores are equal bit for bit
    Whole,
    /// the vectors of the conformance generator
    Real,
}

#[derive(Clone, Debug)]
enum Op {
    Add {
        id: i64,
        seed: u64,
    },
    Delete {
        id: i64,
    },
    Apply {
        adds: Vec<(i64, u64)>,
        deletes: Vec<i64>,
    },
    Snapshot,
    /// `seal_now`: the tail becomes a segment, and no answer changes
    Seal,
    /// `merge_now` with the size limit of the run: no answer and no version changes, hidden rows are dropped from the segments that it takes
    Merge,
    Search {
        query: u64,
        k: usize,
        modulus: i64,
    },
    /// `checkpoint` into a folder of the run: no answer, no version changes, and a second one right after writes no generation
    Checkpoint,
    /// `checkpoint`, close, and `open` the folder: the same live rows, the same version, the same answers
    Reopen,
    Close,
}

fn ops(hi: i64) -> impl Strategy<Value = Vec<Op>> {
    let op = prop_oneof![
        5 => (0..hi, 0..1000u64).prop_map(|(id, seed)| Op::Add { id, seed }),
        3 => (0..hi).prop_map(|id| Op::Delete { id }),
        2 => (pvec((0..hi, 0..1000u64), 0..6), pvec(0..hi, 0..5))
            .prop_map(|(adds, deletes)| Op::Apply { adds, deletes }),
        2 => Just(Op::Snapshot),
        2 => Just(Op::Seal),
        2 => Just(Op::Merge),
        2 => Just(Op::Checkpoint),
        1 => Just(Op::Reopen),
        4 => (0..1000u64, 1..9usize, 0..4i64).prop_map(|(query, k, modulus)| Op::Search { query, k, modulus }),
        1 => Just(Op::Close),
    ];
    pvec(op, 1..70)
}

struct Base {
    dim: usize,
    metric: Metric,
    numbers: Numbers,
    /// the id and vector of every live row at the start, and the version counter
    rows: BTreeMap<i64, Vec<f32>>,
    /// a directory to open, or none for an empty tier
    dir: Option<PathBuf>,
    qseed: i64,
}

impl Base {
    fn vector(&self, seed: u64, id: i64) -> Vec<f32> {
        match self.numbers {
            Numbers::Whole => (0..self.dim)
                .map(|j| ((seed as i64 * 7 + id * 13 + j as i64 * 5).rem_euclid(9) - 4) as f32)
                .collect(),
            Numbers::Real => conformance_vec(seed as i64 + 100, id, self.dim),
        }
    }

    fn query(&self, seed: u64) -> Vec<f32> {
        match self.numbers {
            Numbers::Whole => (0..self.dim)
                .map(|j| ((seed as i64 * 3 + j as i64 * 11).rem_euclid(7) - 3) as f32)
                .collect(),
            Numbers::Real => conformance_vec(self.qseed, seed as i64, self.dim),
        }
    }
}

/// the score of the model: the higher the better under every metric
fn model_score(metric: Metric, q: &[f32], v: &[f32]) -> f64 {
    let dot = |a: &[f32], b: &[f32]| {
        a.iter()
            .zip(b)
            .map(|(x, y)| f64::from(*x) * f64::from(*y))
            .sum::<f64>()
    };
    match metric {
        Metric::L2 => -q
            .iter()
            .zip(v)
            .map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2))
            .sum::<f64>(),
        Metric::Dot => dot(q, v),
        Metric::Cosine => {
            let (nq, nv) = (dot(q, q).sqrt(), dot(v, v).sqrt());
            if nq == 0.0 || nv == 0.0 {
                0.0
            } else {
                dot(q, v) / (nq * nv)
            }
        }
    }
}

/// the brute-force answer: the best `k` by score, ties by the smaller id
fn model_search(
    base: &Base,
    rows: &BTreeMap<i64, Vec<f32>>,
    q: &[f32],
    k: usize,
    keep: &dyn Fn(i64) -> bool,
) -> Vec<(i64, f64)> {
    let mut all: Vec<(i64, f64)> = rows
        .iter()
        .filter(|(id, _)| keep(**id))
        .map(|(id, v)| (*id, model_score(base.metric, q, v)))
        .collect();
    all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    all.truncate(k);
    all
}

fn same_answer(
    base: &Base,
    rows: &BTreeMap<i64, Vec<f32>>,
    q: &[f32],
    expected: &[(i64, f64)],
    got: &[Hit],
) -> Result<(), String> {
    if got.len() != expected.len() {
        return Err(format!(
            "{} hits, the model has {}: {got:?} against {expected:?}",
            got.len(),
            expected.len()
        ));
    }
    let exact = base.numbers == Numbers::Whole && base.metric != Metric::Cosine;
    for (i, (h, (id, score))) in got.iter().zip(expected).enumerate() {
        if exact {
            // the score at each place is exact. Two ids with one score may come in either order, and a graph answers a tie of the last place with
            // either: the id must be live and own the score (a flat scan breaks the tie by the smaller id, a walk by the order of its visits)
            let own = rows.get(&h.id).map(|v| model_score(base.metric, q, v));
            if f64::from(h.score) != *score || own != Some(*score) {
                return Err(format!(
                    "place {i}: {h:?}, the model has id {id} score {score}"
                ));
            }
        } else {
            let Some(v) = rows.get(&h.id) else {
                return Err(format!("place {i}: id {} is not live in the model", h.id));
            };
            let own = model_score(base.metric, q, v);
            if (f64::from(h.score) - own).abs() > 1e-4 {
                return Err(format!(
                    "place {i}: id {} has score {}, its vector gives {own}",
                    h.id, h.score
                ));
            }
            if (f64::from(h.score) - score).abs() > 1e-4 {
                return Err(format!(
                    "place {i}: score {} where the model has {score}",
                    h.score
                ));
            }
        }
    }
    let mut ids: Vec<i64> = got.iter().map(|h| h.id).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.len() != got.len() {
        return Err(format!("an id twice in {got:?}"));
    }
    Ok(())
}

fn search(view: &View, q: &[f32], k: usize, modulus: i64) -> Vec<Hit> {
    let mut scratch = Scratch::new();
    let keep = move |id: i64| modulus == 0 || id.rem_euclid(modulus) != 0;
    view.search(q, &SearchParams::new(k, 200).filter(&keep), &mut scratch)
        .expect("search")
}

/// a view that was taken, the rows of the model at that time, and its version
type Kept = (Arc<View>, BTreeMap<i64, Vec<f32>>, u64);

fn run(base: &Base, ops: &[Op]) -> Result<(), String> {
    let order = SumOrder::Scalar;
    let mut cfg = Config::defaults();
    cfg.split_beam = false;
    static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    // the folder of the checkpoints of this run (never the folder of the base: a checkpoint changes its folder, and the next run needs it as it is)
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "model-run-{}-{}",
        std::process::id(),
        RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let result = run_in(base, ops, &scratch, order, cfg);
    let _ = fs::remove_dir_all(&scratch);
    result
}

fn run_in(
    base: &Base,
    ops: &[Op],
    scratch: &Path,
    order: SumOrder,
    cfg: Config,
) -> Result<(), String> {
    let mut tier = match &base.dir {
        Some(dir) => {
            TieredIndex::open_with(dir, cfg.clone(), order).map_err(|e| format!("open: {e}"))?
        }
        None => TieredIndex::create_with(base.dim, base.metric, cfg.clone(), order)
            .map_err(|e| format!("create: {e}"))?,
    };
    let mut model = base.rows.clone();
    if tier.len() != model.len() {
        return Err(format!(
            "opened with {} live rows, the model has {}",
            tier.len(),
            model.len()
        ));
    }
    let mut version = tier.version();
    let mut kept: Vec<Kept> = Vec::new();
    let mut closed = false;
    for (step, op) in ops.iter().enumerate() {
        let at = |why: String| format!("step {step} {op:?}: {why}");
        match op {
            _ if closed => {
                // a closed tier refuses every call, and answers from a view that was taken before
                let refused = match op {
                    Op::Add { id, seed } => tier.add(*id, &base.vector(*seed, *id)).is_err(),
                    Op::Delete { id } => tier.delete(*id).is_err(),
                    _ => true,
                };
                if !refused {
                    return Err(at("a closed tier took a write".into()));
                }
            }
            Op::Add { id, seed } => {
                let v = base.vector(*seed, *id);
                tier.add(*id, &v).map_err(|e| at(e.to_string()))?;
                model.insert(*id, v);
                version += 1;
            }
            Op::Delete { id } => {
                let was = tier.delete(*id).map_err(|e| at(e.to_string()))?;
                if was != model.remove(id).is_some() {
                    return Err(at(format!("delete returned {was}")));
                }
                version += u64::from(was);
            }
            Op::Apply { adds, deletes } => {
                let batch = Batch::new(
                    adds.iter()
                        .map(|(id, seed)| IdVector {
                            id: *id,
                            v: base.vector(*seed, *id),
                        })
                        .collect(),
                    deletes.clone(),
                );
                let before = tier.view().map_err(|e| at(e.to_string()))?;
                tier.apply(&batch).map_err(|e| at(e.to_string()))?;
                for (id, seed) in adds {
                    model.insert(*id, base.vector(*seed, *id));
                    version += 1;
                }
                for id in deletes {
                    version += u64::from(model.remove(id).is_some());
                }
                // one view for the whole batch: the view of before the call has none of it
                if before.version() > tier.version() {
                    return Err(at("the version went down".into()));
                }
            }
            Op::Seal => {
                let before = tier.version();
                tier.seal_now().map_err(|e| at(e.to_string()))?;
                if tier.version() != before || tier.pending_tail() != 0 {
                    return Err(at(
                        "a seal changed the version or left rows in the tail".into()
                    ));
                }
            }
            Op::Merge => {
                let before = tier.version();
                tier.merge_now().map_err(|e| at(e.to_string()))?;
                if tier.version() != before {
                    return Err(at("a merge changed the version".into()));
                }
            }
            Op::Checkpoint | Op::Reopen => {
                let before = tier.version();
                tier.checkpoint(scratch).map_err(|e| at(e.to_string()))?;
                let generation = tier.persisted_generation();
                tier.checkpoint(scratch).map_err(|e| at(e.to_string()))?;
                if tier.version() != before || tier.persisted_generation() != generation {
                    return Err(at(
                        "a checkpoint changed the version, or a second one wrote a generation"
                            .into(),
                    ));
                }
                if matches!(op, Op::Reopen) {
                    tier.close();
                    tier = TieredIndex::open_with(scratch, cfg.clone(), order)
                        .map_err(|e| at(format!("reopen: {e}")))?;
                    if tier.persisted_generation() != generation {
                        return Err(at("the reopened tier is at another generation".into()));
                    }
                }
            }
            Op::Snapshot => {
                let view = tier.view().map_err(|e| at(e.to_string()))?;
                kept.push((view, model.clone(), version));
            }
            Op::Search { query, k, modulus } => {
                let q = base.query(*query);
                let keep = |id: i64| *modulus == 0 || id.rem_euclid(*modulus) != 0;
                let expected = model_search(base, &model, &q, *k, &keep);
                let view = tier.view().map_err(|e| at(e.to_string()))?;
                same_answer(
                    base,
                    &model,
                    &q,
                    &expected,
                    &search(&view, &q, *k, *modulus),
                )
                .map_err(&at)?;
            }
            Op::Close => {
                tier.close();
                closed = true;
            }
        }
        if !closed {
            if tier.len() != model.len() {
                return Err(at(format!(
                    "{} live ids, the model has {}",
                    tier.len(),
                    model.len()
                )));
            }
            if tier.version() != version {
                return Err(at(format!(
                    "version {}, the model has {version}",
                    tier.version()
                )));
            }
        }
    }
    // search at a version: a view that was kept answers as the model did when it was taken, whatever was written after
    for (n, (view, rows, ver)) in kept.iter().enumerate() {
        if view.version() != *ver || view.len() != rows.len() {
            return Err(format!(
                "view {n}: version {} len {}, taken at {ver} with {}",
                view.version(),
                view.len(),
                rows.len()
            ));
        }
        for qs in 0..4 {
            let q = base.query(qs);
            let expected = model_search(base, rows, &q, 6, &|_| true);
            same_answer(base, rows, &q, &expected, &search(view, &q, 6, 0))
                .map_err(|e| format!("view {n} at version {ver}: {e}"))?;
        }
    }
    Ok(())
}

fn whole_base(metric: Metric) -> Base {
    Base {
        dim: 3,
        metric,
        numbers: Numbers::Whole,
        rows: BTreeMap::new(),
        dir: None,
        qseed: 0,
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn an_empty_tier_with_l2_equals_the_model(list in ops(24)) {
        run(&whole_base(Metric::L2), &list).map_err(TestCaseError::fail)?;
    }

    #[test]
    fn an_empty_tier_with_dot_equals_the_model(list in ops(24)) {
        run(&whole_base(Metric::Dot), &list).map_err(TestCaseError::fail)?;
    }

    #[test]
    fn an_empty_tier_with_cosine_equals_the_model(list in ops(24)) {
        run(&whole_base(Metric::Cosine), &list).map_err(TestCaseError::fail)?;
    }
}

// ---------------------------------------------------------------------------------------------------------------- opened directories

/// the base of a golden directory: the files are copied to a folder of this test, and the live rows are the replay of its operation list
fn golden_base(name: &str) -> Base {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../conformance/cases")
        .join(name);
    let text = fs::read_to_string(root.join("case.tsv")).expect("case.tsv");
    let (mut dim, mut metric, mut qseed) = (0, Metric::L2, 0);
    let mut rows: BTreeMap<i64, Vec<f32>> = BTreeMap::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["dim", v] => dim = v.parse().unwrap(),
            ["qseed", v] => qseed = v.parse().unwrap(),
            ["metric", v] => {
                metric = match *v {
                    "L2" => Metric::L2,
                    "COSINE" => Metric::Cosine,
                    _ => Metric::Dot,
                }
            }
            ["op", op] => {
                let w: Vec<&str> = op.split(' ').collect();
                let n = |i: usize| w[i].parse::<i64>().unwrap();
                match w[0] {
                    "add" => (0..n(2)).for_each(|i| {
                        rows.insert(n(1) + i * n(3), conformance_vec(n(4), n(1) + i * n(3), dim));
                    }),
                    "delete" => (0..n(2)).for_each(|i| {
                        rows.remove(&(n(1) + i * n(3)));
                    }),
                    _ => {} // seal, checkpoint: the content does not change
                }
            }
            _ => {}
        }
    }
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("model")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    for e in fs::read_dir(root.join("index")).unwrap() {
        let e = e.unwrap();
        fs::copy(e.path(), dir.join(e.file_name())).unwrap();
    }
    Base {
        dim,
        metric,
        numbers: Numbers::Real,
        rows,
        dir: Some(dir),
        qseed,
    }
}

fn golden(name: &str, hi: i64) {
    let base = golden_base(name);
    let mut runner = proptest::test_runner::TestRunner::new(ProptestConfig::with_cases(60));
    let result = runner.run(&ops(hi), |list| {
        run(&base, &list).map_err(TestCaseError::fail)
    });
    if let Err(e) = result {
        panic!("{name}: {e}");
    }
}

#[test]
fn an_opened_l2_segment_with_replaced_rows_equals_the_model() {
    golden("hidden-replaced", 220);
}

#[test]
fn an_opened_directory_with_a_segment_of_hidden_rows_equals_the_model() {
    golden("hidden-all", 220);
}

#[test]
fn four_opened_cosine_segments_equal_the_model() {
    golden("multi-segment", 420);
}

#[test]
fn an_opened_sq8_segment_equals_the_model() {
    golden("sealed-sq8-dot", 190);
}

#[test]
fn an_opened_cosine_segment_equals_the_model() {
    golden("sealed-fp32-cosine", 190);
}
