//! Mapped vectors and `PendingSegments` (phase 5b of docs/RUST-PARITY.md, issue #440): a tier with `vectorStorage MAPPED` and a directory writes
//! the file of a segment when it builds it and reads the fp32 vectors from the mapped file. The answers and the files are those of a tier
//! that keeps the vectors on the heap, and a file that no manifest names yet is neither deleted by a cleanup nor taken by another build.

#![cfg(not(any(loom, shuttle)))]

use std::fs;
use std::path::{Path, PathBuf};

use tiervec::{
    Config, Error, Metric, Scratch, SearchParams, SumOrder, TieredIndex, VectorStorage, View,
};

const DIM: usize = 9;

fn vector(seed: i64, id: i64) -> Vec<f32> {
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

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tiervec-mapped-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn config(storage: VectorStorage) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.build_threads = 1;
    c.small_limit = 0;
    c.vector_storage = storage;
    c
}

fn tier(storage: VectorStorage, metric: Metric) -> TieredIndex {
    TieredIndex::create_with(DIM, metric, config(storage), SumOrder::Scalar).unwrap()
}

/// the same writes: a checkpoint into `dir` first (so that a tier has a directory), two seals, deletes and replaces, and a merge
fn run(t: &TieredIndex, dir: &Path) {
    for id in 0..40 {
        t.add(id, &vector(1, id)).unwrap();
    }
    t.checkpoint(dir).unwrap();
    t.seal_now().unwrap();
    for id in 40..90 {
        t.add(id, &vector(1, id)).unwrap();
    }
    t.delete(3).unwrap();
    t.add(7, &vector(2, 7)).unwrap();
    t.seal_now().unwrap();
    for id in 90..100 {
        t.add(id, &vector(1, id)).unwrap();
    }
}

fn answers(v: &View) -> Vec<Vec<(i64, u32)>> {
    let mut scratch = Scratch::new();
    (0..12)
        .map(|q| {
            v.search(&vector(9, q), &SearchParams::new(10, 60), &mut scratch)
                .unwrap()
                .iter()
                .map(|h| (h.id, h.score.to_bits()))
                .collect()
        })
        .collect()
}

fn segment_files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            n.ends_with(".tvs")
                .then(|| (n, fs::read(e.path()).unwrap()))
        })
        .collect();
    v.sort();
    v
}

#[test]
fn a_mapped_tier_answers_and_writes_as_a_heap_tier() {
    for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
        let (dh, dm) = (temp("eq-heap"), temp("eq-mapped"));
        let heap = tier(VectorStorage::Heap, metric);
        let mapped = tier(VectorStorage::Mapped, metric);
        run(&heap, &dh);
        run(&mapped, &dm);
        assert_eq!(heap.segments_mapped(), [false, false]);
        assert_eq!(mapped.segments_mapped(), [true, true]);
        assert_eq!(
            answers(&heap.view().unwrap()),
            answers(&mapped.view().unwrap())
        );
        heap.merge_now().unwrap();
        mapped.merge_now().unwrap();
        assert_eq!(mapped.segments_mapped(), [true]);
        assert_eq!(
            answers(&heap.view().unwrap()),
            answers(&mapped.view().unwrap())
        );
        heap.checkpoint(&dh).unwrap();
        mapped.checkpoint(&dm).unwrap();
        // the file that the build wrote is the file of the checkpoint: the bytes are those of a heap tier
        let (fh, fm) = (segment_files(&dh), segment_files(&dm));
        assert_eq!(
            fh.len(),
            1,
            "the inputs of the merge are gone: {:?}",
            fh.iter().map(|f| &f.0).collect::<Vec<_>>()
        );
        assert_eq!(
            fm.len(),
            1,
            "{:?}",
            fm.iter().map(|f| &f.0).collect::<Vec<_>>()
        );
        assert!(fh[0].1 == fm[0].1, "{metric:?}: the segment files differ");
        // a reopen maps the segments that it reads
        mapped.close();
        let again =
            TieredIndex::open_with(&dm, config(VectorStorage::Mapped), SumOrder::Scalar).unwrap();
        assert_eq!(again.segments_mapped(), [true]);
        assert_eq!(
            answers(&heap.view().unwrap()),
            answers(&again.view().unwrap())
        );
        again.close();
        let heap_open =
            TieredIndex::open_with(&dm, config(VectorStorage::Heap), SumOrder::Scalar).unwrap();
        assert_eq!(heap_open.segments_mapped(), [false]);
        heap_open.close();
        heap.close();
        let _ = fs::remove_dir_all(&dh);
        let _ = fs::remove_dir_all(&dm);
    }
}

#[test]
fn the_file_of_a_build_waits_for_a_checkpoint_and_goes_with_its_segment() {
    let dir = temp("pending");
    let t = tier(VectorStorage::Mapped, Metric::L2);
    run(&t, &dir);
    // the first checkpoint wrote no segment (the tail was all there was); the two seals wrote one file each, and no manifest names them
    let before: Vec<String> = segment_files(&dir).into_iter().map(|f| f.0).collect();
    assert_eq!(before.len(), 2, "{before:?}");
    // another process of the cleanup, an open of the directory, cannot run (the lock); the cleanup of a checkpoint keeps the files
    t.checkpoint(&dir).unwrap();
    let named: Vec<String> = segment_files(&dir).into_iter().map(|f| f.0).collect();
    assert_eq!(
        named, before,
        "the checkpoint names the files, it does not write them again"
    );
    let old = t.view().unwrap();
    let want = answers(&old);
    t.merge_now().unwrap();
    // the merge result has a file of its own, and the inputs keep theirs until the next checkpoint (a view may read them)
    let after: Vec<String> = segment_files(&dir).into_iter().map(|f| f.0).collect();
    assert_eq!(after.len(), 3, "{after:?}");
    assert_eq!(
        answers(&old),
        want,
        "a view from before the merge still reads its mapped files"
    );
    t.checkpoint(&dir).unwrap();
    assert_eq!(segment_files(&dir).len(), 1);
    assert_eq!(
        answers(&old),
        want,
        "an unlinked file stays readable while it is mapped"
    );
    // a segment that a merge replaces before any checkpoint names it loses its file with its last view
    t.add(500, &vector(3, 500)).unwrap();
    t.seal_now().unwrap();
    t.add(501, &vector(3, 501)).unwrap();
    t.seal_now().unwrap();
    assert_eq!(segment_files(&dir).len(), 3);
    t.merge_now().unwrap();
    assert_eq!(
        segment_files(&dir).len(),
        2,
        "the two inputs went with their last view: one named, one new"
    );
    drop(old);
    t.close();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_tier_without_a_directory_keeps_its_segments_on_the_heap_until_it_has_one() {
    let dir = temp("nodir");
    let t = tier(VectorStorage::Mapped, Metric::Cosine);
    for id in 0..30 {
        t.add(id, &vector(4, id)).unwrap();
    }
    t.seal_now().unwrap();
    assert_eq!(t.segments_mapped(), [false]);
    t.checkpoint(&dir).unwrap();
    assert_eq!(
        t.segments_mapped(),
        [false],
        "a segment built without a directory is on the heap, also after a checkpoint"
    );
    for id in 30..60 {
        t.add(id, &vector(4, id)).unwrap();
    }
    t.seal_now().unwrap();
    assert_eq!(t.segments_mapped(), [false, true]);
    t.checkpoint(&dir).unwrap();
    t.close();
    let again =
        TieredIndex::open_with(&dir, config(VectorStorage::Mapped), SumOrder::Scalar).unwrap();
    assert_eq!(
        again.segments_mapped(),
        [true, true],
        "an open maps every segment that it reads"
    );
    again.close();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_checkpoint_into_another_directory_writes_the_mapped_segments_there() {
    let (a, b) = (temp("move-a"), temp("move-b"));
    let t = tier(VectorStorage::Mapped, Metric::L2);
    run(&t, &a);
    let want = answers(&t.view().unwrap());
    t.checkpoint(&b).unwrap();
    assert_eq!(segment_files(&b).len(), 2);
    t.close();
    let back = TieredIndex::open_with(&b, config(VectorStorage::Mapped), SumOrder::Scalar).unwrap();
    assert_eq!(answers(&back.view().unwrap()), want);
    back.close();
    let _ = fs::remove_dir_all(&a);
    let _ = fs::remove_dir_all(&b);
}

#[test]
fn a_damaged_vector_is_found_by_verify_merge_and_copy_not_by_open() {
    let dir = temp("damage");
    let t = tier(VectorStorage::Mapped, Metric::L2);
    run(&t, &dir);
    t.checkpoint(&dir).unwrap();
    t.close();
    let (name, mut bytes) = segment_files(&dir).remove(0);
    let vec = *tiervec::SegmentInfo::inspect(dir.join(&name))
        .unwrap()
        .section(4)
        .expect("the VEC section");
    let at = vec.offset as usize + vec.length as usize / 2;
    bytes[at] ^= 0xFF;
    fs::write(dir.join(&name), &bytes).unwrap();
    // heap storage reads every byte of the vectors at open, so it checks them there
    match TieredIndex::open_with(&dir, config(VectorStorage::Heap), SumOrder::Scalar) {
        Err(Error::Corrupt { .. }) => {}
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("a damaged file was opened with the heap reader"),
    }
    // mapped storage reads no vector byte at open (#716): the open works, and the damage is found by `verify` ...
    let t = TieredIndex::open_with(&dir, config(VectorStorage::Mapped), SumOrder::Scalar).unwrap();
    assert_eq!(t.segments_mapped(), [true, true]);
    let problems = t.verify();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("VEC"), "{problems:?}");
    // ... by a merge, which refuses to copy it into a new segment with a checksum of its own ...
    match t.merge_now() {
        Err(Error::Corrupt { .. }) => {}
        other => panic!("the merge must refuse a damaged vector: {other:?}"),
    }
    assert_eq!(t.segments_mapped(), [true, true], "nothing was published");
    // ... and by a checkpoint into a new directory, which would write a new file around it
    let other_dir = temp("damage-copy");
    match t.checkpoint(&other_dir) {
        Err(Error::Corrupt { .. }) => {}
        other => panic!("the copy must refuse a damaged vector: {other:?}"),
    }
    t.close();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&other_dir);
}

#[test]
fn searches_and_writes_go_on_while_a_mapped_tier_seals_and_merges() {
    let dir = temp("threads");
    let t = std::sync::Arc::new(tier(VectorStorage::Mapped, Metric::L2));
    for id in 0..30 {
        t.add(id, &vector(5, id)).unwrap();
    }
    t.checkpoint(&dir).unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let readers: Vec<_> = (0..2)
        .map(|n| {
            let (t, stop) = (t.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut scratch = Scratch::new();
                let mut searches = 0u32;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    let hits = t
                        .search(
                            &vector(6, n + searches as i64),
                            &SearchParams::new(5, 40),
                            &mut scratch,
                        )
                        .unwrap();
                    assert!(!hits.is_empty());
                    searches += 1;
                }
                searches
            })
        })
        .collect();
    for round in 0..6i64 {
        for id in 0..20 {
            t.add(100 + round * 20 + id, &vector(5, round * 20 + id))
                .unwrap();
        }
        t.seal_now().unwrap();
        if round % 2 == 1 {
            t.merge_now().unwrap();
        }
        if round % 3 == 2 {
            t.checkpoint(&dir).unwrap();
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    for r in readers {
        assert!(r.join().unwrap() > 0);
    }
    assert!(t.segments_mapped().iter().all(|&m| m));
    t.close();
    let _ = fs::remove_dir_all(&dir);
}

/// the `.tvs` files of `dir`, by name only (a file may be removed while this runs, so none is read)
fn segment_file_count(dir: &Path) -> usize {
    fs::read_dir(dir)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tvs")
        })
        .count()
}

/// the mappings of this process that are of a deleted file of `dir` (Linux: `/proc/self/maps` marks them `(deleted)`)
fn deleted_mappings(dir: &Path) -> usize {
    let Ok(maps) = fs::read_to_string("/proc/self/maps") else {
        return 0;
    };
    let dir = dir.canonicalize().unwrap();
    maps.lines()
        .filter(|l| {
            l.ends_with("(deleted)") && l.contains(dir.to_str().unwrap()) && l.contains(".tvs")
        })
        .count()
}

/// #683: a merge that the worker ran has removed the files of its inputs, and unmapped them, by the time the tier says it is idle (no reader
/// holds a view). Before, the inputs were dropped after the tier was marked idle, so a caller that waited for an idle tier counted the files of
/// a big merge that were still being removed one by one.
#[test]
fn the_files_of_a_merge_are_gone_when_the_tier_is_idle_again() {
    let dir = temp("idle-merge");
    let mut c = config(VectorStorage::Mapped);
    c.max_segment_rows = 1000;
    let t = std::sync::Arc::new(
        TieredIndex::create_with(DIM, Metric::L2, c, SumOrder::Scalar).unwrap(),
    );
    t.checkpoint(&dir).unwrap();
    // a long period: nothing merges until the wake
    let w = t.spawn_merge_worker(std::time::Duration::from_secs(3600));
    let mut id = 0;
    for round in 0..4 {
        for _ in 0..100 {
            for _ in 0..8 {
                t.add(id, &vector(1, id)).unwrap();
                id += 1;
            }
            t.seal_now().unwrap();
        }
        assert!(segment_file_count(&dir) >= 100, "round {round}");
        w.wake();
        assert!(t.await_idle(std::time::Duration::from_secs(60)));
        assert_eq!(
            segment_file_count(&dir),
            t.segment_count(),
            "round {round}: a file of a merged-away segment is still there when the tier is idle"
        );
        assert_eq!(deleted_mappings(&dir), 0, "round {round}");
    }
    t.close();
    let _ = fs::remove_dir_all(&dir);
}
