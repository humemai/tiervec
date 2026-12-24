//! Loom on the publish core (docs/RUST-WRITE-PATH-DESIGN.md, "Test plan"): one writer and one or two readers over a `TieredIndex`, under every
//! interleaving of their steps that the C11 memory model allows (up to a bound of preemptions, to keep the number of runs small).
//!
//! ```text
//! RUSTFLAGS="--cfg loom" cargo test --release --test loom
//! ```
//!
//! Loom sees the atomics and the mutexes of `src/sync.rs`, which are loom's under this flag. The cell that holds the current view is then a
//! mutex around an `Arc` and not `arc-swap` (whose internals loom cannot see; it has tests of its own), so these tests check what this crate
//! builds on a cell: the order in which a write changes the shared parts and publishes, the marks, the slot counts, the version of a view, and
//! that the views are dropped by their last holder. They do not check `arc-swap`.

#![cfg(loom)]

use loom::sync::Arc;
use loom::thread;
use tiervec::{Batch, Config, IdVector, Metric, Scratch, SearchParams, SumOrder, TieredIndex};

fn model(preemptions: usize, f: impl Fn() + Sync + Send + 'static) {
    let mut b = loom::model::Builder::new();
    b.preemption_bound = Some(preemptions);
    b.check(f);
}

fn tier(dim: usize) -> TieredIndex {
    let mut cfg = Config::defaults();
    cfg.split_beam = false;
    TieredIndex::create_with(dim, Metric::L2, cfg, SumOrder::Scalar).unwrap()
}

fn ids(view: &tiervec::View, dim: usize) -> Vec<i64> {
    let mut scratch = Scratch::new();
    let hits = view
        .search(&vec![0.0; dim], &SearchParams::new(16, 16), &mut scratch)
        .unwrap();
    let mut ids: Vec<i64> = hits.iter().map(|h| h.id).collect();
    ids.sort_unstable();
    ids
}

fn pair(id: i64) -> Vec<IdVector> {
    vec![
        IdVector { id, v: vec![1.0] },
        IdVector {
            id: id + 1,
            v: vec![1.0],
        },
    ]
}

/// A batch adds 10 and 11 and a later batch deletes both: a view has both or neither, and its length says the same, in every interleaving.
/// The 1-bit records of the tail (research arm, #752): the writer fills the record of a slot and makes the quantizer before it publishes the
/// view, so a reader that sees the slot reads both whole. Under loom a list takes its centroid from two rows and has records from 16
/// dimensions on.
#[test]
fn a_reader_of_the_tail_records_sees_every_published_row() {
    model(2, || {
        let mut cfg = Config::defaults();
        cfg.graph.sq8 = true;
        let t = Arc::new(TieredIndex::create_with(16, Metric::L2, cfg, SumOrder::Scalar).unwrap());
        let row = |id: i64| vec![id as f32; 16];
        // two rows without a record, then rows with one: more than 5 per hit, so that a search for one hit reads the records
        for id in 0..6 {
            t.add(id, &row(id)).unwrap();
        }
        let writer = {
            let t = Arc::clone(&t);
            thread::spawn(move || t.add(6, &[0.25; 16]).unwrap())
        };
        let mut scratch = Scratch::new();
        let view = t.view().unwrap();
        let hits = view
            .search(&[0.25; 16], &SearchParams::new(1, 1), &mut scratch)
            .unwrap();
        // the row that the writer adds is the nearest: a view holds it whole or not at all
        assert!(hits[0].id == 6 || hits[0].id == 0, "{}", hits[0].id);
        writer.join().unwrap();
    });
}

#[test]
fn a_batch_is_seen_whole_or_not_at_all() {
    model(3, || {
        let t = Arc::new(tier(1));
        let w = {
            let t = Arc::clone(&t);
            thread::spawn(move || {
                t.apply(&Batch::new(pair(10), vec![])).unwrap();
                t.apply(&Batch::new(vec![], vec![10, 11])).unwrap();
            })
        };
        let first = t.view().unwrap();
        let a = ids(&first, 1);
        assert!(
            a.is_empty() || a == [10, 11],
            "a half of a batch: {a:?} at version {}",
            first.version()
        );
        assert_eq!(first.len(), a.len());
        let second = t.view().unwrap();
        let b = ids(&second, 1);
        assert!(b.is_empty() || b == [10, 11], "a half of a batch: {b:?}");
        assert!(second.version() >= first.version(), "the version went down");
        assert_eq!(a, ids(&first, 1), "a view answers the same twice");
        w.join().unwrap();
        assert_eq!(ids(&t.view().unwrap(), 1), Vec::<i64>::new());
        assert_eq!(t.version(), 4);
    });
}

/// A reader holds a view while a writer replaces and deletes: the view answers as of its version, and is dropped by its last holder.
#[test]
fn a_held_view_does_not_change_and_is_released() {
    model(3, || {
        let t = Arc::new(tier(1));
        t.add(1, &[1.0]).unwrap();
        let held = t.view().unwrap();
        let w = {
            let t = Arc::clone(&t);
            thread::spawn(move || {
                t.add(1, &[5.0]).unwrap(); // a replace: the old slot is retired at version 2
                t.delete(1).unwrap();
            })
        };
        let mut scratch = Scratch::new();
        for _ in 0..2 {
            let hits = held
                .search(&[0.0], &SearchParams::new(4, 4), &mut scratch)
                .unwrap();
            assert_eq!(hits.len(), 1);
            assert_eq!(
                (hits[0].id, hits[0].score),
                (1, -1.0),
                "the vector of its version"
            );
        }
        w.join().unwrap();
        assert_eq!((held.version(), held.len()), (1, 1));
        let now = t.view().unwrap();
        assert_eq!((now.version(), now.len()), (3, 0));
        // the tier and this test hold the current view, and this test holds the first: no other copy of either is left behind
        assert_eq!(Arc::strong_count(&held), 1);
        assert_eq!(Arc::strong_count(&now), 2);
    });
}

/// Two readers and a writer on a tier that was opened with a sealed segment: a delete hides the row at its version for the readers that
/// load the view after the swap, and not for the one that loaded before.
#[test]
fn a_mark_is_seen_from_its_version_on() {
    use std::path::Path;
    let dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../conformance/cases/delete-after-open/index");
    let work = Path::new(env!("CARGO_TARGET_TMPDIR")).join("loom-delete-after-open");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();
    for e in std::fs::read_dir(&dir).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), work.join(e.file_name())).unwrap();
    }
    let hit = |view: &tiervec::View, q: &[f32]| {
        let mut scratch = Scratch::new();
        view.search(q, &SearchParams::new(1, 200), &mut scratch)
            .unwrap()[0]
            .id
    };
    // row 5 holds the vector of the generator for seed 51 (see conformance/cases/delete-after-open/case.tsv), so as a query it is its own
    // nearest neighbor, at distance 0
    let best = 5i64;
    model(2, move || {
        let q = Arc::new(conformance_vec(51, 5, 16));
        let mut cfg = Config::defaults();
        cfg.split_beam = false;
        let t = Arc::new(TieredIndex::open_with(&work, cfg, SumOrder::Scalar).unwrap());
        let before = t.view().unwrap();
        let w = {
            let t = Arc::clone(&t);
            thread::spawn(move || {
                assert!(t.delete(best).unwrap());
            })
        };
        let r = {
            let t = Arc::clone(&t);
            let q = Arc::clone(&q);
            thread::spawn(move || {
                let v = t.view().unwrap();
                let got = hit(&v, &q);
                if v.version() == before.version() {
                    assert_eq!(got, best, "the version before the delete still has the row");
                } else {
                    assert_ne!(got, best, "the version of the delete hides the row");
                }
                assert_eq!(
                    hit(&before, &q),
                    best,
                    "the view from before does not change"
                );
            })
        };
        w.join().unwrap();
        r.join().unwrap();
    });
}

/// A seal while a writer deletes a row of the frozen tail and adds another, and a reader that looks twice: every view is one of the three states
/// that the writes make, in every interleaving of the freeze, the writes, the swap and the reads; a view that was taken answers the same
/// after the swap; and at the end the segment holds the rows of the freeze, with the delete applied as a mark.
#[test]
fn a_seal_is_invisible_to_a_reader_in_every_interleaving() {
    model(3, || {
        let t = Arc::new(tier(1));
        for id in 1..=3i64 {
            t.add(id, &[id as f32]).unwrap();
        }
        let s = {
            let t = Arc::clone(&t);
            thread::spawn(move || {
                assert!(t.seal_now().unwrap());
            })
        };
        let w = {
            let t = Arc::clone(&t);
            thread::spawn(move || {
                assert!(t.delete(2).unwrap());
                t.add(7, &[7.0]).unwrap();
            })
        };
        let mut seen = Vec::new();
        let mut last = 0;
        for _ in 0..2 {
            let v = t.view().unwrap();
            assert!(v.version() >= last, "the version went down");
            last = v.version();
            let a = ids(&v, 1);
            let want: &[i64] = match v.version() {
                3 => &[1, 2, 3],
                4 => &[1, 3],
                _ => &[1, 3, 7],
            };
            assert_eq!(a, want, "version {}", v.version());
            assert_eq!(v.len(), a.len());
            seen.push((v, a));
        }
        s.join().unwrap();
        w.join().unwrap();
        for (v, a) in &seen {
            assert_eq!(&ids(v, 1), a, "a view changed under the swap");
        }
        let end = t.view().unwrap();
        assert_eq!(ids(&end, 1), [1, 3, 7]);
        // the add of 7 comes before the freeze (then 7 is sealed) or after it (then 7 is in the active tail)
        assert_eq!((end.segment_count(), end.len()), (1, 3));
        assert!(end.tail_rows() <= 1);
    });
}

/// A merge of two segments while a writer deletes a row of one of them and adds another, and a reader that looks twice: every view is one of the
/// states that the writes make, in every interleaving of the pick, the reading of the rows, the writes and the swap; a view that was taken answers
/// the same after the swap; and at the end one segment holds the live rows, with a delete that came after the reading carried over as a mark.
#[test]
fn a_merge_is_invisible_to_a_reader_and_carries_a_late_delete_in_every_interleaving() {
    model(3, || {
        let t = Arc::new(tier(1));
        for id in 1..=2i64 {
            t.add(id, &[id as f32]).unwrap();
        }
        t.seal_now().unwrap();
        for id in 3..=4i64 {
            t.add(id, &[id as f32]).unwrap();
        }
        t.seal_now().unwrap();
        let m = {
            let t = Arc::clone(&t);
            thread::spawn(move || {
                t.merge_now().unwrap();
            })
        };
        let w = {
            let t = Arc::clone(&t);
            thread::spawn(move || {
                assert!(t.delete(2).unwrap());
                t.add(7, &[7.0]).unwrap();
            })
        };
        let mut seen = Vec::new();
        let mut last = 0;
        for _ in 0..2 {
            let v = t.view().unwrap();
            assert!(v.version() >= last, "the version went down");
            last = v.version();
            let a = ids(&v, 1);
            let want: &[i64] = match v.version() {
                4 => &[1, 2, 3, 4],
                5 => &[1, 3, 4],
                _ => &[1, 3, 4, 7],
            };
            assert_eq!(a, want, "version {}", v.version());
            assert_eq!(v.len(), a.len());
            seen.push((v, a));
        }
        m.join().unwrap();
        w.join().unwrap();
        for (v, a) in &seen {
            assert_eq!(&ids(v, 1), a, "a view changed under the swap");
        }
        let end = t.view().unwrap();
        assert_eq!(ids(&end, 1), [1, 3, 4, 7]);
        // the merge ran before the writes (one segment of four rows, then a mark) or after the delete (three rows), and 7 is in the tail
        assert_eq!((end.segment_count(), end.len()), (1, 4));
    });
}

/// A checkpoint beside a writer and a seal: the directory holds one of the states that the writes make (it is taken under the write lock, so
/// a batch is in it whole or not at all), in every interleaving, and a reopen of it gives that state with the version that goes with it.
#[test]
fn a_checkpoint_is_a_state_of_the_tier_in_every_interleaving() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    model(2, || {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "loom-checkpoint-{}",
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let t = Arc::new(tier(1));
        for id in 1..=3i64 {
            t.add(id, &[id as f32]).unwrap();
        }
        let c = {
            let (t, dir) = (Arc::clone(&t), dir.clone());
            thread::spawn(move || t.checkpoint(&dir).unwrap())
        };
        let w = {
            let t = Arc::clone(&t);
            thread::spawn(move || {
                assert!(t.delete(2).unwrap());
                t.add(7, &[7.0]).unwrap();
            })
        };
        let s = {
            let t = Arc::clone(&t);
            thread::spawn(move || {
                t.seal_now().unwrap();
            })
        };
        c.join().unwrap();
        w.join().unwrap();
        s.join().unwrap();
        t.close();
        let again = TieredIndex::open_with(&dir, Config::defaults(), SumOrder::Scalar).unwrap();
        let v = again.view().unwrap();
        let want: &[i64] = match v.version() {
            3 => &[1, 2, 3],
            4 => &[1, 3],
            5 => &[1, 3, 7],
            other => panic!("version {other}"),
        };
        assert_eq!(ids(&v, 1), want);
        assert_eq!(v.len(), want.len());
        drop(v);
        again.close();
        std::fs::remove_dir_all(&dir).unwrap();
    });
}

#[test]
fn a_mapped_segment_is_read_until_its_last_view_is_gone_in_every_interleaving() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    model(2, || {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "loom-mapped-{}",
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cfg = Config::defaults();
        cfg.split_beam = false;
        cfg.vector_storage = tiervec::VectorStorage::Mapped;
        let t = Arc::new(TieredIndex::create_with(1, Metric::L2, cfg, SumOrder::Scalar).unwrap());
        t.checkpoint(&dir).unwrap(); // the tier has a directory: what it builds is written and mapped
        for id in 1..=3i64 {
            t.add(id, &[id as f32]).unwrap();
        }
        t.seal_now().unwrap();
        assert_eq!(t.segments_mapped(), [true]);
        // a reader holds the view with the mapped segment while a writer seals another one and merges both, and a checkpoint names what is there
        let r = {
            let t = Arc::clone(&t);
            thread::spawn(move || {
                let v = t.view().unwrap();
                let first = ids(&v, 1);
                assert!(first == [1, 2, 3] || first == [1, 2, 3, 7], "{first:?}");
                assert_eq!(
                    ids(&v, 1),
                    first,
                    "a held view does not change, whatever the merge does to the files"
                );
            })
        };
        let w = {
            let t = Arc::clone(&t);
            thread::spawn(move || {
                t.add(7, &[7.0]).unwrap();
                t.seal_now().unwrap();
                t.merge_now().unwrap();
            })
        };
        let c = {
            let t = Arc::clone(&t);
            let dir = dir.clone();
            thread::spawn(move || t.checkpoint(&dir).unwrap())
        };
        r.join().unwrap();
        w.join().unwrap();
        c.join().unwrap();
        t.checkpoint(&dir).unwrap();
        let named = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tvs"))
            .count();
        assert!(
            named <= 2,
            "files of segments that no view holds stay: {named}"
        );
        t.close();
        let again = TieredIndex::open_with(&dir, Config::defaults(), SumOrder::Scalar).unwrap();
        assert_eq!(ids(&again.view().unwrap(), 1), [1, 2, 3, 7]);
        again.close();
        std::fs::remove_dir_all(&dir).unwrap();
    });
}

/// splitmix64, as in `Conformance.mix` of the Java build (the same function is in tests/conformance.rs)
fn conformance_vec(seed: i64, id: i64, dim: usize) -> Vec<f32> {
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
