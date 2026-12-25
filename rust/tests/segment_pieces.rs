//! A segment file that is longer than one piece of the writer (1 MiB) is written in several parts; it reads back as the segment that was written.

use std::path::PathBuf;
use tiervec::{Config, Metric, Scratch, SearchParams, TieredIndex};

#[test]
fn a_segment_written_in_several_pieces_reads_back() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("segment-pieces");
    let _ = std::fs::remove_dir_all(&dir);
    let (rows, dim) = (3000i64, 256usize);
    let vector = |id: i64| -> Vec<f32> {
        (0..dim)
            .map(|d| ((id * 31 + d as i64 * 17) % 101) as f32 - 50.0)
            .collect()
    };
    let t = TieredIndex::create(dim, Metric::L2, Config::defaults()).unwrap();
    for id in 0..rows {
        t.add(id, &vector(id)).unwrap();
    }
    t.seal_now().unwrap();
    let ask = |t: &TieredIndex| {
        let mut s = Scratch::new();
        (0..20)
            .map(|q| {
                t.search(&vector(q * 7), &SearchParams::new(10, 100), &mut s)
                    .unwrap()
            })
            .collect::<Vec<_>>()
    };
    let before = ask(&t);
    t.checkpoint(&dir).unwrap();
    t.close();
    let largest = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().metadata().unwrap().len())
        .max()
        .unwrap();
    assert!(largest > 2 << 20, "{largest} bytes: not several pieces");
    let t = TieredIndex::open(&dir, Config::defaults()).unwrap();
    assert_eq!(ask(&t), before);
    drop(t);
    std::fs::remove_dir_all(&dir).unwrap();
}
