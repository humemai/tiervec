//! Issue #703: after a merge, also one that left the largest segment alone, the allocator must not keep what the build freed. The lists of a
//! graph are many small blocks; glibc keeps their pages until it is asked for them, so a load with many small merges held them on top of the
//! index. The test reads how much anonymous memory still falls when it asks for them itself after the merge.

#![cfg(all(target_os = "linux", target_env = "gnu", not(any(loom, shuttle))))]

use tiervec::{Config, Metric, SumOrder, TieredIndex, VectorStorage};

const DIM: usize = 64;
const LARGE_ROWS: usize = 30_000;
const SMALL_ROWS: usize = 10_000;

fn vector(id: usize) -> Vec<f32> {
    let mut z = id as u64;
    (0..DIM)
        .map(|_| {
            z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((x >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

fn anon_bytes() -> u64 {
    // counted from the page tables: `RssAnon` of `status` is off by some pages for each core
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap();
    let line = rollup
        .lines()
        .find(|l| l.starts_with("Anonymous:"))
        .unwrap();
    line.split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u64>()
        .unwrap()
        * 1024
}

#[test]
fn a_small_merge_leaves_no_freed_memory_with_the_allocator() {
    let mut cfg = Config::defaults();
    cfg.vector_storage = VectorStorage::Heap;
    cfg.build_threads = 1;
    cfg.small_limit = 0;
    cfg.tail_limit = LARGE_ROWS as u32 + 10;
    cfg.max_segments = 2;
    cfg.max_segment_rows = LARGE_ROWS as u32; // the large segment is full
    cfg.graph.m = 8;
    cfg.graph.ef_construction = 32;
    let t = TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap();
    let mut id = 0;
    for rows in [LARGE_ROWS, SMALL_ROWS, SMALL_ROWS, SMALL_ROWS] {
        for _ in 0..rows {
            t.add(id as i64, &vector(id)).unwrap();
            id += 1;
        }
        t.seal_now().unwrap();
    }
    assert!(
        t.merge_if_due().unwrap(),
        "three segments with room, two allowed"
    );
    let sizes = t.stats().segment_sizes;
    assert_eq!(
        sizes,
        [LARGE_ROWS, SMALL_ROWS, 2 * SMALL_ROWS],
        "the large segment was left alone"
    );
    let after = anon_bytes();
    // SAFETY: `malloc_trim` takes no pointer
    unsafe { libc::malloc_trim(0) };
    let kept = after.saturating_sub(anon_bytes());
    assert!(
        kept < 2 << 20,
        "the allocator still held {kept} bytes after the merge"
    );
}
