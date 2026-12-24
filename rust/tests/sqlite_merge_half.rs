//! A merge over a host column holds its rows as fp16 (issue #734) and answers as before; rows that fp16 cannot hold send the merge to the
//! fp32 array. Run with `--features sqlite-bundled`. One test, because the count of fp16 merges is per process.
#![cfg(feature = "sqlite")]

use rusqlite::Connection;
use tiervec::{BuildPrecision, Config, Metric, Scratch, SearchParams, SqliteIndex};

const DIM: usize = 64;

fn vector(i: u64, scale: f32) -> Vec<f32> {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    (0..DIM)
        .map(|k| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let v = ((x >> 40) as f32 / (1u64 << 24) as f32) - 0.5;
            let _ = k;
            v * scale
        })
        .collect()
}

/// three segments of 400 rows over a host column, merged; returns the recall of "a row finds itself" and the number of fp16 merge reads
fn run(metric: Metric, scale: f32) -> (usize, u64) {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    // the merge on fp16 rows is the one that names `Fp16` (the default reads the 8-bit codes, issue #747)
    cfg.graph.build_precision = Some(BuildPrecision::Fp16);
    cfg.build_threads = 1;
    let ix = SqliteIndex::create_over(&c, "v", "h", "v", DIM, metric, cfg).unwrap();
    for b in 0..3i64 {
        for i in b * 400..b * 400 + 400 {
            let bytes: Vec<u8> = vector(i as u64, scale)
                .iter()
                .flat_map(|x| x.to_le_bytes())
                .collect();
            c.execute(
                "INSERT INTO h (id, v) VALUES (?1, ?2)",
                rusqlite::params![i, bytes],
            )
            .unwrap();
        }
        assert!(ix.seal(&c).unwrap());
    }
    let before = SqliteIndex::half_merge_reads();
    assert!(ix.merge_now(&c).unwrap());
    let halves = SqliteIndex::half_merge_reads() - before;
    assert_eq!(ix.segment_count(&c).unwrap(), 1);
    let mut found = 0;
    for i in (0..1200).step_by(7) {
        let hits = ix
            .search(
                &c,
                &vector(i as u64, scale),
                &SearchParams::new(1, 100).compact_ef(100),
                &mut Scratch::new(),
            )
            .unwrap();
        found += usize::from(hits[0].id == i);
    }
    (found, halves)
}

#[test]
fn a_merge_reads_fp16_when_the_rows_fit_and_fp32_when_they_do_not() {
    let total = (0..1200).step_by(7).count();
    for metric in [Metric::L2, Metric::Cosine] {
        // in range: fp16 rows, and every row finds itself
        let (found, halves) = run(metric, 1.0);
        assert_eq!(halves, 1, "{metric:?}: the merge read its rows as fp16");
        assert!(found * 100 >= total * 99, "{metric:?}: {found} of {total}");
        // a value over 65,504 (L2 keeps the scale; cosine is scaled to unit length first, so only L2 has rows out of range)
        let (found, halves) = run(metric, 1.0e6);
        assert_eq!(
            halves,
            u64::from(metric == Metric::Cosine),
            "{metric:?} at 1e6"
        );
        assert!(
            found * 100 >= total * 99,
            "{metric:?} at 1e6: {found} of {total}"
        );
        // rows whose values are mostly under the fp16 range: the norm would not survive, so fp32 (L2; cosine is scaled up to unit length)
        // values near 1e-23: their squares vanish in fp32, but the norm is not kept by fp16 all the same
        if metric == Metric::L2 {
            assert_eq!(run(metric, 1.0e-23).1, 0, "L2 at 1e-23");
        }
        let (found, halves) = run(metric, 1.0e-7);
        assert_eq!(
            halves,
            u64::from(metric == Metric::Cosine),
            "{metric:?} at 1e-7"
        );
        assert!(
            found * 100 >= total * 99,
            "{metric:?} at 1e-7: {found} of {total}"
        );
    }
}
