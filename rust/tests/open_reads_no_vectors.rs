//! Opening a mapped tier reads no vector byte (issue #716). One test in the binary: the figure is the bytes that the process has read with
//! `read` calls (`rchar` of `/proc/self/io`, which counts what the file cache serves too, so it does not depend on what the cache held), and
//! another test reading beside it would move it. A mapped file's pages are not `read` calls: the first searches fault them in.

#![cfg(target_os = "linux")]

use std::fs;

use tiervec::{Config, Metric, SumOrder, TieredIndex, VectorStorage};

const DIM: usize = 256;
const ROWS: i64 = 2000;

fn rchar() -> u64 {
    fs::read_to_string("/proc/self/io")
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("rchar: "))
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

fn config(storage: VectorStorage) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 32;
    c.build_threads = 1;
    c.small_limit = 0;
    c.vector_storage = storage;
    c
}

#[test]
fn opening_a_mapped_tier_reads_no_vector_byte_and_a_heap_tier_reads_them_all() {
    let dir = std::env::temp_dir().join(format!("tiervec-open-reads-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let t = TieredIndex::create_with(
        DIM,
        Metric::L2,
        config(VectorStorage::Mapped),
        SumOrder::Scalar,
    )
    .unwrap();
    for id in 0..ROWS {
        let v: Vec<f32> = (0..DIM)
            .map(|d| ((id * 31 + d as i64) % 97) as f32)
            .collect();
        t.add(id, &v).unwrap();
    }
    t.checkpoint(&dir).unwrap();
    t.seal_now().unwrap();
    t.checkpoint(&dir).unwrap();
    t.close();
    drop(t);
    let vectors = (ROWS as u64) * (DIM as u64) * 4;
    let read_at_open = |storage| {
        let before = rchar();
        let t = TieredIndex::open_with(&dir, config(storage), SumOrder::Scalar).unwrap();
        let after = rchar();
        t.close();
        after - before
    };
    let mapped = read_at_open(VectorStorage::Mapped);
    let heap = read_at_open(VectorStorage::Heap);
    assert!(
        heap >= vectors,
        "a heap open reads the vectors: {heap} bytes read, {vectors} bytes of vectors"
    );
    assert!(
        mapped < vectors / 4,
        "a mapped open must not read the vectors: {mapped} bytes read, {vectors} bytes of vectors"
    );
    let _ = fs::remove_dir_all(&dir);
}
