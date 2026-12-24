//! Shuttle on whole schedules (docs/RUST-WRITE-PATH-DESIGN.md, "Test plan"): several writers, readers and a reconfigurer on one
//! `TieredIndex` that was opened with a sealed segment, under thousands of random schedules. A sealer is one of the tasks (phase 3): it freezes
//! the tail while the writers go on, builds a graph, and swaps the segment in, twice. Merge and checkpoint join as tasks in the phases that build
//! them.
//!
//! ```text
//! RUSTFLAGS="--cfg shuttle" cargo test --release --test shuttle
//! ```
//!
//! Shuttle replaces the primitives of `src/sync.rs` (the cell of the view is a mutex around an `Arc` here, as under loom) and picks the next
//! thread at random at each of their steps. It is not sound: a pass is evidence, not a proof, and loom is the check that is exhaustive on the
//! small cases. A schedule that fails prints its seed or schedule; run it again with `shuttle::replay` (see the crate's documentation) and the
//! same steps happen in the same order.

#![cfg(shuttle)]

use shuttle::sync::Arc;
use shuttle::thread;
use tiervec::{
    Batch, Config, IdVector, Scratch, SearchParams, SumOrder, TieredIndex, VectorStorage, View,
};

const DIM: usize = 16;

/// splitmix64, as in `Conformance.mix` of the Java build (the same function is in tests/conformance.rs)
fn conformance_vec(seed: i64, id: i64) -> Vec<f32> {
    fn mix(z: u64) -> u64 {
        let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    let mut state = ((seed as u64) << 32).wrapping_add(id as u64);
    (0..DIM)
        .map(|_| {
            state = mix(state);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

/// the tier, and its directory when it keeps one: with `mapped` the tier is opened with `vectorStorage MAPPED` and stays in its directory, so
/// that what the seals and merges build is written to a file when it is built and read through a map (#447); else it holds everything in memory
fn open(mapped: bool) -> (Arc<TieredIndex>, Option<std::path::PathBuf>) {
    // delete-after-open: 120 rows with ids 0..119 in one segment, version counter 1 or more
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../conformance/cases/delete-after-open/index");
    // one folder per schedule: the two tests run side by side
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let work = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("shuttle-open-{n}"));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();
    for e in std::fs::read_dir(&from).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), work.join(e.file_name())).unwrap();
    }
    let mut cfg = Config::defaults();
    cfg.split_beam = true;
    cfg.graph.sq8 = true; // the tail keeps 1-bit records (research arm, #752)
    if mapped {
        cfg.vector_storage = VectorStorage::Mapped;
    }
    let t = TieredIndex::open_with(&work, cfg, SumOrder::Scalar).unwrap();
    if mapped {
        return (Arc::new(t), Some(work));
    }
    std::fs::remove_dir_all(&work).unwrap(); // the tier holds everything in memory
    (Arc::new(t), None)
}

/// every live id of a view, sorted
fn listing(view: &View) -> Vec<i64> {
    let mut scratch = Scratch::new();
    let q = conformance_vec(9, 0);
    let hits = view
        .search(&q, &SearchParams::new(400, 400), &mut scratch)
        .unwrap();
    let mut ids: Vec<i64> = hits.iter().map(|h| h.id).collect();
    ids.sort_unstable();
    ids
}

fn pair(id: i64, seed: i64) -> Vec<IdVector> {
    vec![
        IdVector {
            id,
            v: conformance_vec(seed, id),
        },
        IdVector {
            id: id + 1,
            v: conformance_vec(seed, id + 1),
        },
    ]
}

fn schedule() {
    run(false);
}

/// the same schedule with mapped vectors: the files of the seals and merges are written, mapped and named by the checkpoints while the writers
/// and the readers go on; a segment file is removed only after nothing reads it
fn schedule_mapped() {
    run(true);
}

fn run(mapped: bool) {
    let (t, own) = open(mapped);
    let initial = t.view().unwrap();
    let initial_listing = listing(&initial);
    assert_eq!(initial_listing.len(), 120);
    let mut tasks = Vec::new();
    // two writers of pairs: both ids of a pair appear and go in one batch
    for w in 0..2i64 {
        let t = Arc::clone(&t);
        tasks.push(thread::spawn(move || {
            let base = 1000 + 100 * w;
            for round in 0..3 {
                t.apply(&Batch::new(pair(base + 2 * round, w * 10 + round), vec![]))
                    .unwrap();
            }
            // a replace of a pair, then a delete of both
            t.apply(&Batch::new(pair(base, 77), vec![])).unwrap();
            t.apply(&Batch::new(vec![], vec![base, base + 1])).unwrap();
        }));
    }
    // a writer on the segment: replaces row 5, deletes row 6 and 7, and deletes an absent id
    {
        let t = Arc::clone(&t);
        tasks.push(thread::spawn(move || {
            t.add(5, &conformance_vec(88, 5)).unwrap();
            t.apply(&Batch::new(vec![], vec![6, 7, 5000])).unwrap();
            assert!(!t.delete(6).unwrap());
        }));
    }
    // a sealer: the tail that the writers fill becomes segments, while they and the readers go on
    {
        let t = Arc::clone(&t);
        tasks.push(thread::spawn(move || {
            t.seal_now().unwrap();
            t.seal_now().unwrap();
        }));
    }
    // a merger: segments are rebuilt without their hidden rows while the writers hide rows of them and the readers look; no answer changes
    {
        let t = Arc::clone(&t);
        tasks.push(thread::spawn(move || {
            t.merge_now().unwrap();
            t.merge_now().unwrap();
        }));
    }
    // a checkpointer: the directory is written while the writers, the sealer and the readers go on
    static NEXT_DIR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let ck = own.clone().unwrap_or_else(|| {
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "shuttle-checkpoint-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ))
    });
    {
        let (t, ck) = (Arc::clone(&t), ck.clone());
        tasks.push(thread::spawn(move || {
            t.checkpoint(&ck).unwrap();
        }));
    }
    // a reconfigurer
    {
        let t = Arc::clone(&t);
        tasks.push(thread::spawn(move || {
            t.reconfigure([("splitBeam", "false")]).unwrap();
            t.reconfigure([("graph.efSearch", "40"), ("splitBeam", "true")])
                .unwrap();
        }));
    }
    // readers
    for _ in 0..2 {
        let t = Arc::clone(&t);
        tasks.push(thread::spawn(move || {
            let (mut last_version, mut gone_seen) = (0u64, false);
            for _ in 0..3 {
                let v = t.view().unwrap();
                assert!(v.version() >= last_version, "the version went down");
                last_version = v.version();
                let ids = listing(&v);
                assert_eq!(
                    ids.len(),
                    v.len(),
                    "length and listing of one view differ at version {}",
                    v.version()
                );
                for p in (1000..1008).chain(1100..1108).step_by(2) {
                    assert_eq!(
                        ids.contains(&p),
                        ids.contains(&(p + 1)),
                        "a half pair at {p}: {ids:?}"
                    );
                }
                // a mark is set once and never cleared: once row 7 is gone it stays gone
                let gone = !ids.contains(&7);
                assert!(gone || !gone_seen, "row 7 came back");
                gone_seen |= gone;
                // the same view answers the same again
                assert_eq!(listing(&v), ids);
            }
        }));
    }
    for task in tasks {
        task.join().unwrap();
    }
    // the first view is as it was
    assert_eq!(listing(&initial), initial_listing);
    let end = listing(&t.view().unwrap());
    assert!(!end.contains(&6) && !end.contains(&7));
    assert!(end.contains(&5), "row 5 was replaced, not deleted");
    assert_eq!(end.len(), t.len());
    // a merge moves rows and changes no answer either, and a row hidden while a merge built carries over
    t.merge_now().unwrap();
    assert_eq!(listing(&t.view().unwrap()), end);
    // a seal moves rows and changes no answer: what is left of the tail seals now, and the listing is the same
    t.seal_now().unwrap();
    assert_eq!(t.view().unwrap().tail_rows(), 0);
    assert_eq!(listing(&t.view().unwrap()), end);
    assert_eq!(t.config().graph.ef_search, 40);
    // the directory holds a generation that is a state of the tier: a checkpoint now, a reopen, and the same rows
    t.checkpoint(&ck).unwrap();
    t.close();
    let mut reopen = Config::defaults();
    if mapped {
        reopen.vector_storage = VectorStorage::Mapped;
    }
    let again = TieredIndex::open_with(&ck, reopen, SumOrder::Scalar).unwrap();
    assert_eq!(listing(&again.view().unwrap()), end);
    again.close();
    std::fs::remove_dir_all(&ck).unwrap();
    assert!(t.add(1, &conformance_vec(1, 1)).is_err());
}

#[test]
fn random_schedules_of_writers_readers_and_a_reconfigurer() {
    shuttle::check_random(schedule, 600);
}

#[test]
fn schedules_that_favor_few_preemptions() {
    shuttle::check_pct(schedule, 600, 3);
}

#[test]
fn random_schedules_with_mapped_vectors() {
    shuttle::check_random(schedule_mapped, 300);
}

#[test]
fn mapped_schedules_that_favor_few_preemptions() {
    shuttle::check_pct(schedule_mapped, 300, 3);
}
