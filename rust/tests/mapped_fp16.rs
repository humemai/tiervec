//! The mapped fp16 copy (`graph.fp16` with `vectorStorage MAPPED`, issue #646): the segment reads `VEC16` from its file and holds only the
//! codes and the graph, and its answers, its score bits, and its files are those of a tier that keeps the copy on the heap.

#![cfg(not(any(loom, shuttle)))]

use std::fs;
use std::path::{Path, PathBuf};

use tiervec::{
    Config, Error, Metric, Scratch, SearchParams, SegmentInfo, SumOrder, TieredIndex,
    VectorStorage, View,
};

const DIM: usize = 19;
const VEC16: u16 = 13;
const ROWS: i64 = 900;

/// the code kinds that walk a segment of an fp16 tier
#[derive(Clone, Copy, Debug)]
enum Codes {
    Sq8,
    Rabitq(u8),
}

const CODES: [Codes; 4] = [
    Codes::Sq8,
    Codes::Rabitq(4),
    Codes::Rabitq(2),
    Codes::Rabitq(1),
];

fn vector(seed: i64, id: i64) -> Vec<f32> {
    let mut state = ((seed as u64) << 32).wrapping_add(id as u64) | 1;
    (0..DIM)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("tiervec-mapped-fp16-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn config(storage: VectorStorage, codes: Codes) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.graph.fp16 = true;
    match codes {
        Codes::Sq8 => c.graph.sq8 = true,
        Codes::Rabitq(bits) => c.graph.rabitq_bits = bits,
    }
    c.build_threads = 1;
    c.small_limit = 0;
    c.vector_storage = storage;
    c
}

fn open(dir: &Path, storage: VectorStorage, codes: Codes) -> Result<TieredIndex, Error> {
    TieredIndex::open_with(dir, config(storage, codes), SumOrder::Scalar)
}

/// a tier with a directory from the start, two seals, deletes, and replaces, and rows left in the tail
fn filled(dir: &Path, storage: VectorStorage, metric: Metric, codes: Codes) -> TieredIndex {
    let t =
        TieredIndex::create_with(DIM, metric, config(storage, codes), SumOrder::Scalar).unwrap();
    t.checkpoint(dir).unwrap();
    for id in 0..ROWS / 2 {
        t.add(id, &vector(1, id)).unwrap();
    }
    t.seal_now().unwrap();
    for id in ROWS / 2..ROWS {
        t.add(id, &vector(1, id)).unwrap();
    }
    t.delete(3).unwrap();
    t.add(7, &vector(2, 7)).unwrap();
    t.seal_now().unwrap();
    for id in ROWS..ROWS + 10 {
        t.add(id, &vector(1, id)).unwrap();
    }
    t
}

fn answers(v: &View) -> Vec<Vec<(i64, u32)>> {
    let mut scratch = Scratch::new();
    (0..30)
        .map(|q| {
            v.search(&vector(9, q), &SearchParams::new(10, 60), &mut scratch)
                .unwrap()
                .iter()
                .map(|h| (h.id, h.score.to_bits()))
                .collect()
        })
        .collect()
}

fn answers_of(t: &TieredIndex) -> Vec<Vec<(i64, u32)>> {
    answers(&t.view().unwrap())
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

/// the rows that the segments of a tier hold, hidden ones included
fn segment_rows(dir: &Path) -> u64 {
    segment_files(dir)
        .iter()
        .map(|(n, _)| SegmentInfo::inspect(dir.join(n)).unwrap().n as u64)
        .sum()
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_mapped_fp16_tier_answers_and_writes_as_a_heap_tier() {
    for codes in CODES {
        for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
            let what = format!("{codes:?} {metric:?}");
            let (dh, dm) = (temp("eq-heap"), temp("eq-mapped"));
            let heap = filled(&dh, VectorStorage::Heap, metric, codes);
            let mapped = filled(&dm, VectorStorage::Mapped, metric, codes);
            // the seals: both segments serve from their files, and the copy is not held
            assert_eq!(heap.segments_mapped(), [false, false], "{what}");
            assert_eq!(mapped.segments_mapped(), [true, true], "{what}");
            assert_eq!(
                heap.bytes_held() - mapped.bytes_held(),
                segment_rows(&dm) * 2 * DIM as u64,
                "{what}"
            );
            let want = answers_of(&heap);
            assert!(want.iter().all(|a| a.len() == 10), "{what}");
            assert_eq!(answers_of(&mapped), want, "{what}");
            // the merge
            heap.merge_now().unwrap();
            mapped.merge_now().unwrap();
            assert_eq!(mapped.segments_mapped(), [true], "{what}");
            let merged = answers_of(&heap);
            assert_eq!(answers_of(&mapped), merged, "{what}");
            assert!(mapped.verify().is_empty(), "{what}");
            heap.checkpoint(&dh).unwrap();
            mapped.checkpoint(&dm).unwrap();
            let (fh, fm) = (segment_files(&dh), segment_files(&dm));
            assert_eq!((fh.len(), fm.len()), (1, 1), "{what}");
            assert!(fh[0].1 == fm[0].1, "{what}: the segment files differ");
            // a reopen, in either storage
            mapped.close();
            let again = open(&dm, VectorStorage::Mapped, codes).unwrap();
            assert_eq!(again.segments_mapped(), [true], "{what}");
            assert_eq!(answers_of(&again), merged, "{what}");
            // a checkpoint into another directory copies the mapped copy
            let other = temp("eq-copy");
            again.checkpoint(&other).unwrap();
            assert!(segment_files(&other)[0].1 == fm[0].1, "{what}");
            again.close();
            let heap_open = open(&dm, VectorStorage::Heap, codes).unwrap();
            assert_eq!(heap_open.segments_mapped(), [false], "{what}");
            assert_eq!(answers_of(&heap_open), merged, "{what}");
            heap_open.close();
            heap.close();
            for d in [&dh, &dm, &other] {
                let _ = fs::remove_dir_all(d);
            }
        }
    }
}

/// `AUTO` is as before: with room it keeps everything on the heap, and in the compact layout it leaves the fp16 copy on the heap
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn auto_does_not_map_the_fp16_copy() {
    let dir = temp("auto");
    let t = filled(&dir, VectorStorage::Auto, Metric::L2, Codes::Sq8);
    assert_eq!(t.segments_mapped(), [false, false]);
    t.checkpoint(&dir).unwrap();
    t.close();
    let again = open(&dir, VectorStorage::Auto, Codes::Sq8).unwrap();
    assert_eq!(again.segments_mapped(), [false, false]);
    again.close();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_damaged_vec16_is_found_as_a_damaged_vec_is() {
    let codes = Codes::Rabitq(4);
    let dir = temp("damage");
    let t = filled(&dir, VectorStorage::Mapped, Metric::L2, codes);
    t.checkpoint(&dir).unwrap();
    t.close();
    drop(t); // Windows does not rewrite a file that is mapped
    let (name, good) = segment_files(&dir).remove(0);
    let section = *SegmentInfo::inspect(dir.join(&name))
        .unwrap()
        .section(VEC16)
        .expect("the VEC16 section");
    let mut bytes = good.clone();
    bytes[section.offset as usize + section.length as usize / 2] ^= 0xFF;
    fs::write(dir.join(&name), &bytes).unwrap();
    // heap storage reads every byte at open
    match open(&dir, VectorStorage::Heap, codes) {
        Err(Error::Corrupt { .. }) => {}
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("a damaged file was opened with the heap reader"),
    }
    // mapped storage reads no vector byte at open: `verify`, a merge, and a copy find the damage
    let t = open(&dir, VectorStorage::Mapped, codes).unwrap();
    assert_eq!(t.segments_mapped(), [true, true]);
    let problems = t.verify();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("VEC16"), "{problems:?}");
    match t.merge_now() {
        Err(Error::Corrupt { .. }) => {}
        other => panic!("the merge must refuse a damaged vector: {other:?}"),
    }
    assert_eq!(t.segments_mapped(), [true, true], "nothing was published");
    let other_dir = temp("damage-copy");
    match t.checkpoint(&other_dir) {
        Err(Error::Corrupt { .. }) => {}
        other => panic!("the copy must refuse a damaged vector: {other:?}"),
    }
    t.close();
    drop(t); // Windows does not rewrite a file that is mapped
    // a file cut inside the section, or short of its last byte, is refused at open by both
    for cut in [
        section.offset as usize + section.length as usize / 2,
        good.len() - 1,
    ] {
        fs::write(dir.join(&name), &good[..cut]).unwrap();
        for storage in [VectorStorage::Heap, VectorStorage::Mapped] {
            match open(&dir, storage, codes) {
                Err(Error::Corrupt { .. }) => {}
                Err(other) => panic!("cut at {cut}, {storage:?}: {other}"),
                Ok(_) => panic!("a file cut at {cut} was opened, {storage:?}"),
            }
        }
    }
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&other_dir);
}
