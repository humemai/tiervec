//! The memory budget and `BuildRefused` (phase 5b of docs/RUST-PARITY.md, issue #445). A tier owns bytes (the arrays of its segments, their
//! marks, the slots of its tails); a seal or a merge whose estimate takes it above the budget is refused with the numbers, and one that fits
//! leaves the tier at or below the budget. The definition is in docs/RUST-WRITE-PATH-DESIGN.md, "Memory budget".

#![cfg(not(any(loom, shuttle)))]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use tiervec::{Config, Error, MergeMode, Metric, VectorStorage};
use tiervec::{Scratch, SearchParams, SumOrder, TieredIndex};

const DIM: usize = 12;

thread_local! {
    /// the bytes that this thread has allocated so far (a counter per thread, so that tests that run side by side do not count each other)
    static ALLOCATED: Cell<u64> = const { Cell::new(0) };
}

struct Counting;

// SAFETY: every call goes to the system allocator; the counter is a plain thread-local cell.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = ALLOCATED.try_with(|c| c.set(c.get() + l.size() as u64));
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let _ = ALLOCATED.try_with(|c| c.set(c.get() + new as u64));
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

fn allocated() -> u64 {
    ALLOCATED.with(Cell::get)
}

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

fn config(sq8: bool) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.graph.sq8 = sq8;
    c.vector_storage = VectorStorage::Heap; // AUTO has its own rules: tests/layout.rs
    c.build_threads = 1;
    c.small_limit = 0;
    c
}

fn tier(cfg: Config) -> TieredIndex {
    TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap()
}

#[test]
fn a_build_that_does_not_fit_is_refused_with_the_numbers_and_changes_nothing() {
    let t = tier(config(false));
    for id in 0..200 {
        t.add(id, &vector(1, id)).unwrap();
    }
    let held = t.bytes_held();
    assert!(
        held > 200 * 4 * DIM as u64,
        "the tail holds its vectors: {held}"
    );
    let need = held + t.estimate_build_bytes(200, &t.config());
    t.set_memory_budget(need - 1);
    match t.seal_now() {
        Err(Error::BuildRefused { needed, room, .. }) => {
            assert_eq!((needed, room), (need, need - 1));
        }
        other => panic!("{other:?}"),
    }
    let text = t.seal_now().unwrap_err().to_string();
    assert!(
        text.contains(&format!("{need}")) && text.contains("set_memory_budget"),
        "{text}"
    );
    assert_eq!((t.segment_count(), t.len()), (0, 200), "nothing changed");
    // the rows are searchable, and a seal goes through once the budget allows it
    let mut s = Scratch::new();
    assert_eq!(
        t.search(&vector(1, 5), &SearchParams::new(1, 20), &mut s)
            .unwrap()[0]
            .id,
        5
    );
    t.set_memory_budget(need);
    assert!(t.seal_now().unwrap());
    assert!(t.bytes_held() <= need, "{} above {need}", t.bytes_held());
    t.set_memory_budget(u64::MAX);
    assert_eq!(t.memory_budget(), u64::MAX);
}

#[test]
fn a_merge_that_is_due_waits_and_a_forced_one_is_refused() {
    let t = tier(config(false));
    for round in 0..3 {
        for id in 0..60 {
            t.add(round * 100 + id, &vector(2, round * 100 + id))
                .unwrap();
        }
        t.seal_now().unwrap();
    }
    assert_eq!(t.segment_count(), 3);
    t.set_memory_budget(t.bytes_held() + 1000); // room for nothing
    assert!(matches!(t.merge_now(), Err(Error::BuildRefused { .. })));
    assert!(
        !t.merge_if_due().unwrap(),
        "a merge that is due and does not fit waits"
    );
    assert_eq!(t.segment_count(), 3);
    t.set_memory_budget(u64::MAX);
    assert!(t.merge_now().unwrap());
}

#[test]
fn the_estimate_covers_what_a_build_adds_in_every_layout() {
    let mut heap_sq8 = None;
    for (sq8, storage) in [
        (false, VectorStorage::Heap),
        (true, VectorStorage::Heap),
        (true, VectorStorage::Mapped),
    ] {
        let mut cfg = config(sq8);
        cfg.vector_storage = storage;
        let t = tier(cfg.clone());
        let dir = std::env::temp_dir().join(format!(
            "tiervec-budget-{sq8}-{}-{storage:?}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        t.checkpoint(&dir).unwrap();
        let before = t.bytes_held();
        for id in 0..300 {
            t.add(id, &vector(3, id)).unwrap();
        }
        let tail = t.bytes_held() - before;
        t.seal_now().unwrap();
        let segment = t.bytes_held();
        let est = t.estimate_build_bytes(300, &cfg);
        assert!(
            segment <= est,
            "{sq8} {storage:?}: the segment holds {segment}, the estimate is {est}"
        );
        assert!(tail > 0 && segment < tail + est);
        if storage == VectorStorage::Mapped {
            assert_eq!(t.segments_mapped(), [true]);
            // the same graph, one thread: the mapped segment owns the heap one less its vectors
            assert_eq!(
                segment,
                heap_sq8.expect("the heap case ran first") - 300 * 4 * DIM as u64
            );
        } else if sq8 {
            heap_sq8 = Some(segment);
        }
        t.close();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_tier_with_a_budget_stays_within_it_over_a_random_list_of_operations() {
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    let mut next = move |n: u64| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) % n
    };
    let (mut refused, mut built) = (0, 0);
    for budget in [150_000u64, 300_000, 1_000_000] {
        let t = tier(config(false));
        t.set_memory_budget(budget);
        let mut ids = 0i64;
        for _ in 0..400 {
            match next(10) {
                0..=5 => {
                    for _ in 0..1 + next(40) {
                        t.add(ids, &vector(4, ids)).unwrap();
                        ids += 1;
                    }
                }
                6 => {
                    t.delete(next(ids.max(1) as u64) as i64).unwrap();
                }
                7 | 8 => match t.seal_now() {
                    Ok(_) => {
                        built += 1;
                        assert!(
                            t.bytes_held() <= budget,
                            "after a seal: {} above {budget}",
                            t.bytes_held()
                        );
                    }
                    Err(Error::BuildRefused { needed, room, .. }) => {
                        refused += 1;
                        assert!(needed > room && room == budget);
                    }
                    Err(e) => panic!("{e}"),
                },
                _ => match t.merge_now() {
                    Ok(true) => {
                        built += 1;
                        assert!(
                            t.bytes_held() <= budget,
                            "after a merge: {} above {budget}",
                            t.bytes_held()
                        );
                    }
                    Ok(false) => {}
                    Err(Error::BuildRefused { .. }) => refused += 1,
                    Err(e) => panic!("{e}"),
                },
            }
        }
    }
    assert!(refused > 0 && built > 0, "refused {refused}, built {built}");
}

#[test]
fn the_estimate_covers_the_header_and_the_padding_of_a_tiny_build() {
    // a one-row segment file is 4096 bytes of header and a block of 4096 for each section, far above the arrays; the estimate is the bound
    for rows in [1i64, 2, 5] {
        let mut cfg = config(true);
        cfg.vector_storage = VectorStorage::Mapped;
        let t = tier(cfg.clone());
        let dir =
            std::env::temp_dir().join(format!("tiervec-budget-tiny-{rows}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        t.checkpoint(&dir).unwrap();
        for id in 0..rows {
            t.add(id, &vector(6, id)).unwrap();
        }
        let est = t.estimate_build_bytes(rows as usize, &cfg);
        let need = t.bytes_held() + est;
        t.set_memory_budget(need);
        assert!(
            t.seal_now().unwrap(),
            "{rows} rows fit the budget they asked for"
        );
        let file = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tvs"))
            .map(|e| e.metadata().unwrap().len())
            .max()
            .expect("the sealed segment has a file");
        assert!(file > 4096, "{file}");
        assert!(
            est >= file,
            "{rows} rows: the estimate {est} is below the file of {file} bytes"
        );
        assert!(t.bytes_held() <= need, "{} above {need}", t.bytes_held());
        t.close();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_refused_seal_or_merge_copies_no_rows_and_a_refused_seal_keeps_its_tail() {
    let rows = 4000i64;
    let t = tier(config(false));
    for id in 0..rows {
        t.add(id, &vector(7, id)).unwrap();
    }
    t.set_memory_budget(t.bytes_held() + 1000);
    let copy = rows as u64 * 4 * DIM as u64; // what the rows alone take
    let before = allocated();
    assert!(matches!(t.seal_now(), Err(Error::BuildRefused { .. })));
    let spent = allocated() - before;
    assert!(
        spent < copy / 4,
        "a refused seal allocated {spent} bytes, the rows take {copy}"
    );
    assert_eq!((t.segment_count(), t.len()), (0, rows as usize));
    // the frozen tail stays: a retry under a larger budget seals the same rows
    t.set_memory_budget(u64::MAX);
    assert!(t.seal_now().unwrap());
    assert_eq!((t.segment_count(), t.len()), (1, rows as usize));
    // a merge: two segments of 2000 rows, refused before the rows are read
    let t = tier(config(false));
    for round in 0..3 {
        for id in 0..2000 {
            t.add(round * 10_000 + id, &vector(8, round * 10_000 + id))
                .unwrap();
        }
        t.seal_now().unwrap();
    }
    t.set_memory_budget(t.bytes_held() + 1000);
    let before = allocated();
    assert!(matches!(t.merge_now(), Err(Error::BuildRefused { .. })));
    let spent = allocated() - before;
    assert!(
        spent < copy / 4,
        "a refused merge allocated {spent} bytes, the rows take {copy}"
    );
    assert_eq!(t.segment_count(), 3);
}

#[test]
fn a_tiny_seal_holds_no_reader_buffer_beyond_its_estimate() {
    // the reader of a segment read a megabyte for every section; a one-row build is estimated at a few tens of kilobytes
    let t = tier(config(false));
    t.add(1, &vector(9, 1)).unwrap();
    let est = t.estimate_build_bytes(1, &t.config());
    let before = allocated();
    assert!(t.seal_now().unwrap());
    let spent = allocated() - before;
    assert!(
        spent < 1 << 20,
        "a one-row seal allocated {spent} bytes (estimate {est})"
    );
}

#[test]
fn an_insert_merge_is_charged_for_the_hidden_rows_it_copies_and_a_rebuild_runs_when_only_it_fits() {
    // a base of 2,000 rows of which 1,970 are hidden, and a second input of one row: the merge keeps 31 rows
    let mut cfg = config(false);
    cfg.merge_mode = MergeMode::Insert;
    cfg.dead_fraction = 0.99;
    cfg.max_segments = 8;
    cfg.merge_fan = 2;
    cfg.merge_trigger_ratio = 0.0;
    let make = || {
        let t = tier(cfg.clone());
        for id in 0..2000 {
            t.add(id, &vector(4, id)).unwrap();
        }
        t.seal_now().unwrap();
        for id in 0..1970 {
            assert!(t.delete(id).unwrap());
        }
        t.add(5000, &vector(4, 5000)).unwrap();
        t.seal_now().unwrap();
        assert_eq!(t.segment_count(), 2);
        t
    };
    // no budget: the merge inserts, and copies the 2,000 rows of its base
    let t = make();
    let before = allocated();
    assert!(t.merge_now().unwrap());
    let insert_bytes = allocated() - before;
    assert_eq!(t.len(), 31);
    // the estimate of the 31 visible rows fits, that of the 2,001 physical rows does not: the rebuild runs
    let t = make();
    let (visible, physical) = (
        t.estimate_build_bytes(31, &cfg),
        t.estimate_build_bytes(2001, &cfg),
    );
    t.set_memory_budget(t.bytes_held() + (visible + physical) / 2);
    let before = allocated();
    assert!(t.merge_now().unwrap());
    let rebuild_bytes = allocated() - before;
    assert_eq!(t.len(), 31);
    assert!(
        rebuild_bytes * 2 < insert_bytes,
        "the rebuild of 31 rows allocated {rebuild_bytes}, the insert merge {insert_bytes}"
    );
    // too small for both: refused, and nothing changed
    let t = make();
    t.set_memory_budget(t.bytes_held() + visible / 2);
    assert!(matches!(t.merge_now(), Err(Error::BuildRefused { .. })));
    assert_eq!(t.segment_count(), 2);
}

/// A directory of one segment that an fp16 tier wrote, with SQ8 codes beside its fp16 copy or without them (a file from before #592).
fn fp16_directory(name: &str, sq8: bool) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("tiervec-budget-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut cfg = config(sq8);
    cfg.graph.fp16 = true;
    cfg.vector_storage = VectorStorage::Auto;
    let t = tier(cfg);
    t.checkpoint(&dir).unwrap();
    for id in 0..3000 {
        t.add(id, &vector(1, id)).unwrap();
    }
    t.seal_now().unwrap();
    t.checkpoint(&dir).unwrap();
    t.close();
    dir
}

/// the bytes that one open of `dir` allocates, under a configuration with the fp16 copy and no codes
fn open_allocations(dir: &std::path::Path) -> (u64, Vec<bool>) {
    let mut cfg = config(false);
    cfg.graph.fp16 = true;
    cfg.vector_storage = VectorStorage::Auto;
    let before = allocated();
    let t = TieredIndex::open_with(dir, cfg, SumOrder::Scalar).unwrap();
    let spent = allocated() - before;
    let sq8 = t.segments_sq8();
    t.close();
    (spent, sq8)
}

/// #593: dropping the codes of an fp16 segment at open is done in place. A round trip through a serialized image (the segment, the image and
/// the decoded replacement) allocates about the whole segment twice more than an open that has nothing to drop.
#[test]
fn dropping_the_codes_of_an_fp16_segment_at_open_makes_no_image() {
    let with = fp16_directory("drop-with", true);
    let without = fp16_directory("drop-without", false);
    let (spent_with, sq8_with) = open_allocations(&with);
    let (spent_without, sq8_without) = open_allocations(&without);
    assert_eq!((sq8_with, sq8_without), (vec![false], vec![false]));
    eprintln!("with codes {spent_with}, without {spent_without}");
    assert!(
        spent_with * 2 < spent_without * 3,
        "the open that drops codes allocated {spent_with} bytes, the one that has none {spent_without}"
    );
    let _ = std::fs::remove_dir_all(&with);
    let _ = std::fs::remove_dir_all(&without);
}
