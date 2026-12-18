//! Issue #703: after a seal, the allocator must not keep the bytes that the seal read the tail into. The seal copies the live rows of the
//! tail; one small buffer for each row (a few KiB, below the mapping threshold) leaves a free region in the arenas of glibc that only the top
//! of an arena gives back, so the process kept about as many bytes as the rows hold (3 GiB of anonymous memory at 1M rows of 768 floats).
//! The rows are one array now, which is mapped and goes back whole. The test reads the free bytes that the allocator keeps (`mallinfo2`).

#![cfg(all(target_os = "linux", target_env = "gnu", not(any(loom, shuttle))))]

use tiervec::{Config, Metric, SumOrder, TieredIndex, VectorStorage};

const DIM: usize = 256;
const ROWS: usize = 20_000;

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

#[test]
fn a_seal_does_not_leave_the_rows_that_it_read_as_free_bytes_in_the_allocator() {
    let mut cfg = Config::defaults();
    cfg.graph.m = 8;
    cfg.graph.ef_construction = 32;
    cfg.vector_storage = VectorStorage::Heap;
    cfg.build_threads = 1;
    cfg.small_limit = 0;
    cfg.tail_limit = ROWS as u32 + 10;
    let t = TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap();
    for id in 0..ROWS {
        t.add(id as i64, &vector(id)).unwrap();
    }
    let before = unsafe { libc::mallinfo2() }.fordblks as u64;
    t.seal_now().unwrap();
    let kept = (unsafe { libc::mallinfo2() }.fordblks as u64).saturating_sub(before);
    let rows_bytes = (ROWS * DIM * 4) as u64; // 20 MB
    // before the fix the free bytes grew by about the size of the rows (one buffer a row); now only the small leftovers of the build stay
    assert!(
        kept < rows_bytes / 4,
        "the allocator keeps {kept} free bytes after a seal of {rows_bytes} bytes of rows"
    );
}
