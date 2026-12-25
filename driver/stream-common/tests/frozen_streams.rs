//! The streams `read` and `write` are frozen: the #723 harness and every bake-off result use them. These tests pin the exact operations of
//! both mixes, the exact answers (`exact`), and the bytes of a truth file (`write_truth`) to hashes taken before the `aging` workload was
//! added. A change that moves one bit of any of them fails here.
use bakeoff_stream::data::{Bin, NCK, TruthSpec, Workload, exact, write_truth};
use std::io::Write;

fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h = (*h ^ *b as u64).wrapping_mul(0x100000001b3);
    }
}

fn stream_hash(seed: u64, n: usize, mix: &str, ops: usize) -> u64 {
    let mut w = Workload::new(seed, n, 5000, mix);
    let mut h = 0xcbf29ce484222325u64;
    for (id, pi) in w.initial() {
        fnv(&mut h, format!("i{id},{pi};").as_bytes());
    }
    for _ in 0..ops {
        fnv(&mut h, format!("{:?};", w.next_op()).as_bytes());
    }
    let mut live: Vec<_> = w.map.iter().map(|(a, b)| (*a, *b)).collect();
    live.sort();
    fnv(&mut h, format!("{live:?}").as_bytes());
    h
}

/// A small pool of 8-dimensional rows from a fixed generator, written as a big-ann style file.
fn synthetic_pool(path: &std::path::Path, rows: usize) {
    let mut s = 12345u64;
    let mut f = std::fs::File::create(path).unwrap();
    f.write_all(&(rows as u32).to_le_bytes()).unwrap();
    f.write_all(&8u32.to_le_bytes()).unwrap();
    for _ in 0..rows * 8 {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let v = ((s >> 33) as u32 % 2001) as f32 / 1000.0 - 1.0;
        f.write_all(&v.to_le_bytes()).unwrap();
    }
}

fn file_hash(p: &std::path::Path) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    fnv(&mut h, &std::fs::read(p).unwrap());
    h
}

#[test]
fn read_and_write_streams_are_bit_for_bit_the_frozen_ones() {
    let got = [
        stream_hash(1, 1000, "read", 50_000),
        stream_hash(1, 1000, "write", 50_000),
        stream_hash(7, 300, "write", 20_000),
        stream_hash(7, 300, "read", 20_000),
        stream_hash(3, 500, "even", 10_000),
    ];
    eprintln!("STREAMS {got:?}");
    assert_eq!(got, FROZEN_STREAMS);
}

#[test]
fn exact_answers_and_truth_files_are_bit_for_bit_the_frozen_ones() {
    let dir = std::env::temp_dir().join(format!("frozen-streams-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pool = dir.join("pool.bin");
    synthetic_pool(&pool, 3000);
    let bin = Bin::open(pool.to_str().unwrap()).unwrap();
    let w = Workload::new(1, 1500, 5000, "write");
    let qs: Vec<Vec<f32>> = (2000..2000 + NCK).map(|i| bin.row(i)).collect();
    let mut h = 0xcbf29ce484222325u64;
    for l2 in [false, true] {
        for q in exact(&bin, &qs, &w.map, l2) {
            for id in q {
                fnv(&mut h, &id.to_le_bytes());
            }
        }
    }
    // the truth file needs 5000 query rows: the first 5000 of a pool of that size
    let big = dir.join("big.bin");
    synthetic_pool(&big, 5200);
    let mut hashes = vec![h];
    for mix in ["write", "read"] {
        let out = dir.join(format!("truth-{mix}.bin"));
        write_truth(
            &TruthSpec {
                pool: pool.to_str().unwrap(),
                queries: big.to_str().unwrap(),
                n: 1000,
                ops: 2000,
                seed: 1,
                mix,
                l2: false,
            },
            out.to_str().unwrap(),
        )
        .unwrap();
        hashes.push(file_hash(&out));
    }
    let _ = std::fs::remove_dir_all(&dir);
    eprintln!("EXACT {hashes:?}");
    assert_eq!(hashes, FROZEN_EXACT);
}

const FROZEN_STREAMS: [u64; 5] = [
    12656361332856148685,
    614886281531212960,
    7985629311226924772,
    15650558669346993415,
    2192211079981063312,
];
const FROZEN_EXACT: [u64; 3] = [
    11493485050182251524,
    13001068604417033704,
    13806892226595431948,
];
