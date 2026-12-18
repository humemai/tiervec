//! An index over a host column that holds fp16 (issue #692): `SqliteIndex::create_over_as` with `HostPrecision::F16`. This is the
//! precision of the host's own column, not `graph.fp16` (tiervec's copy inside a segment).
//!
//! Every comparison is against an index over the same values widened to fp32: the widening is exact and every later step is the same
//! code, so hits and score bits are equal, not close. Run with `--features sqlite-bundled`.
#![cfg(feature = "sqlite")]

use rusqlite::{Connection, params};
use tiervec::{
    Config, Hit, HostPrecision, Metric, Scratch, SearchParams, SqliteIndex, encode_fp16,
};

const DIM: usize = 16;

fn vector(i: u64) -> Vec<f32> {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    (0..DIM)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            ((x >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        })
        .collect()
}

/// fp16 bits as fp32, written here and not taken from the library, so that the test does not check the library against itself
fn widen_bits(h: u16) -> f32 {
    let (sign, exp, man) = (
        u32::from(h >> 15),
        i32::from((h >> 10) & 0x1f),
        u32::from(h & 0x3ff),
    );
    let magnitude = match exp {
        0 => man as f32 * 2f32.powi(-24),
        31 if man == 0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + man as f32 / 1024.0) * 2f32.powi(e - 15),
    };
    if sign == 1 { -magnitude } else { magnitude }
}

/// the fp16 blob of a vector and the fp32 blob of the values it holds
fn blobs(v: &[f32]) -> (Vec<u8>, Vec<u8>) {
    let half = encode_fp16(v).unwrap();
    let wide = half
        .chunks(2)
        .flat_map(|b| widen_bits(u16::from_le_bytes([b[0], b[1]])).to_le_bytes())
        .collect();
    (half, wide)
}

fn config() -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.graph.m = 12;
    cfg.graph.ef_construction = 100;
    cfg.build_threads = 1;
    cfg
}

/// an fp16 index and an fp32 index over the widened values, each in its own database, written through the same plain SQL
struct Pair {
    half: (Connection, SqliteIndex),
    wide: (Connection, SqliteIndex),
}

impl Pair {
    fn new(metric: Metric, cfg: Config) -> Pair {
        let make = |precision| {
            let c = Connection::open_in_memory().unwrap();
            c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
                .unwrap();
            let ix =
                SqliteIndex::create_over_as(&c, "x", "h", "v", precision, DIM, metric, cfg.clone())
                    .unwrap();
            (c, ix)
        };
        Pair {
            half: make(HostPrecision::F16),
            wide: make(HostPrecision::F32),
        }
    }

    fn put(&self, id: i64, v: &[f32]) {
        let (half, wide) = blobs(v);
        for (c, bytes) in [(&self.half.0, half), (&self.wide.0, wide)] {
            c.execute(
                "INSERT OR REPLACE INTO h (id, v) VALUES (?1, ?2)",
                params![id, bytes],
            )
            .unwrap();
        }
    }

    fn remove(&self, id: i64) {
        for c in [&self.half.0, &self.wide.0] {
            c.execute("DELETE FROM h WHERE id = ?1", [id]).unwrap();
        }
    }

    fn each(&self, f: impl Fn(&Connection, &SqliteIndex)) {
        f(&self.half.0, &self.half.1);
        f(&self.wide.0, &self.wide.1);
    }

    /// the same hits, ids and score bits, for many queries and both an exhaustive and a narrow `ef`; returns how many hits were compared
    fn same_answers(&self, what: &str) -> usize {
        let mut compared = 0;
        for q in 0..40u64 {
            let q = vector(50_000 + q);
            for ef in [10, 64] {
                let ask = |c: &Connection, ix: &SqliteIndex| -> Vec<(i64, u32)> {
                    ix.search(c, &q, &SearchParams::new(10, ef), &mut Scratch::new())
                        .unwrap()
                        .iter()
                        .map(|h: &Hit| (h.id, h.score.to_bits()))
                        .collect()
                };
                let a = ask(&self.half.0, &self.half.1);
                let b = ask(&self.wide.0, &self.wide.1);
                assert_eq!(a, b, "{what}: query {q:?} ef {ef}");
                compared += a.len();
            }
        }
        compared
    }
}

#[test]
fn the_round_trip_is_exact_for_what_fp16_holds() {
    let v = vec![
        0.0,
        -0.0,
        1.0,
        -2.5,
        65504.0,
        6.1035156e-5,
        5.9604645e-8,
        0.333,
    ];
    let (half, wide) = blobs(&v);
    assert_eq!(half.len(), 2 * v.len());
    assert_eq!(wide.len(), 4 * v.len());
    // 65504 and the subnormal 2^-24 are held as they are; 0.333 is rounded once
    let back: Vec<f32> = wide
        .chunks(4)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(&back[..7], &v[..7]);
    assert_eq!(back[1].to_bits(), (-0.0f32).to_bits());
    assert_eq!(back[7], 1364.0 / 4096.0);
}

#[test]
fn the_helper_refuses_what_fp16_cannot_hold_and_never_writes_an_infinity() {
    for bad in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        65520.0,
        -70000.0,
        1e30,
    ] {
        let e = encode_fp16(&[1.0, bad]).unwrap_err();
        assert!(e.to_string().contains("component 1"), "{bad}: {e}");
    }
    // the largest value that rounds to a finite one, and a value too small to hold, which rounds to zero
    assert_eq!(encode_fp16(&[65519.0]).unwrap(), 0x7bffu16.to_le_bytes());
    assert_eq!(encode_fp16(&[1e-10]).unwrap(), 0u16.to_le_bytes());
}

#[test]
fn an_fp16_host_column_answers_as_the_widened_values_do() {
    for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
        for only in [false, true] {
            let mut cfg = config();
            cfg.graph.sq8_only = only;
            let p = Pair::new(metric, cfg);
            for i in 0..700 {
                p.put(i, &vector(i as u64));
            }
            p.each(|c, ix| assert!(ix.seal(c).unwrap()));
            // a tail beside the segment, and an all-zero row (the cosine of a zero vector is the stored zero, as for fp32)
            for i in 700..760 {
                p.put(i, &vector(i as u64));
            }
            p.put(900, &[0.0; DIM]);
            p.each(|c, ix| assert_eq!(ix.tail_rows(c).unwrap(), 61));
            let n = p.same_answers(&format!("{metric:?} sq8Only={only}"));
            assert!(n >= 40 * 2 * 10, "hits compared: {n}");
        }
    }
}

#[test]
fn updates_deletes_a_second_seal_and_merges_through_plain_sql_stay_equal() {
    for only in [false, true] {
        let mut cfg = config();
        cfg.graph.sq8_only = only;
        let p = Pair::new(Metric::L2, cfg);
        for round in 0..3 {
            for i in round * 300..(round + 1) * 300 {
                p.put(i, &vector(i as u64));
            }
            p.each(|c, ix| assert!(ix.seal(c).unwrap()));
        }
        // an update of sealed rows, deletes in two segments, a new row in the tail
        for id in [3, 303, 603] {
            p.put(id, &vector(9_000 + id as u64));
        }
        for id in [7, 8, 310, 650] {
            p.remove(id);
        }
        p.put(1000, &vector(1000));
        p.same_answers(&format!("before the merge, sq8Only={only}"));
        p.each(|c, ix| {
            assert_eq!(ix.segment_count(c).unwrap(), 3);
            while ix.merge_now(c).unwrap() {}
            assert_eq!(ix.segment_count(c).unwrap(), 1);
        });
        p.same_answers(&format!("after the merge, sq8Only={only}"));
        // a deleted id is gone and an updated one answers with its new value
        let (c, ix) = &p.half;
        let q = vector(9_003);
        let hits = ix
            .search(c, &q, &SearchParams::new(1, 64), &mut Scratch::new())
            .unwrap();
        assert_eq!(hits[0].id, 3, "sq8Only={only}");
        let all = ix
            .search(c, &q, &SearchParams::new(900, 900), &mut Scratch::new())
            .unwrap();
        assert!(all.iter().all(|h| ![7, 8, 310, 650].contains(&h.id)));
    }
}

#[test]
fn the_precision_is_stored_checked_on_reopen_and_not_in_the_fingerprint() {
    let make = |precision| {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
            .unwrap();
        let ix =
            SqliteIndex::create_over_as(&c, "x", "h", "v", precision, DIM, Metric::L2, config())
                .unwrap();
        (c, ix)
    };
    let (half_c, half) = make(HostPrecision::F16);
    let (wide_c, wide) = make(HostPrecision::F32);
    assert_eq!(half.host_precision(), HostPrecision::F16);
    assert_eq!(wide.host_precision(), HostPrecision::F32);
    // the default of `create_over` is fp32, and the fingerprint is the same text for both
    let fingerprint = |c: &Connection| -> String {
        c.query_row("SELECT fingerprint FROM x_tv_manifest", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(fingerprint(&half_c), fingerprint(&wide_c));
    assert!(!fingerprint(&half_c).contains("f16") && !fingerprint(&half_c).contains("fp16"));
    // `open` reads the stored precision, `open_as` refuses another one
    assert_eq!(
        SqliteIndex::open(&half_c, "x", config())
            .unwrap()
            .host_precision(),
        HostPrecision::F16
    );
    let e = SqliteIndex::open_as(&half_c, "x", config(), HostPrecision::F32)
        .err()
        .unwrap();
    assert!(
        e.to_string().contains("F16") && e.to_string().contains("F32"),
        "{e}"
    );
    assert!(SqliteIndex::open_as(&half_c, "x", config(), HostPrecision::F16).is_ok());
    let e = SqliteIndex::open_as(&wide_c, "x", config(), HostPrecision::F16)
        .err()
        .unwrap();
    assert!(e.to_string().contains("F32"), "{e}");
    // an index made before the setting has no such manifest column, and reads as fp32
    wide_c
        .execute_batch("ALTER TABLE x_tv_manifest DROP COLUMN host_prec")
        .unwrap();
    assert_eq!(
        SqliteIndex::open(&wide_c, "x", config())
            .unwrap()
            .host_precision(),
        HostPrecision::F32
    );
    // a manifest that says something else is corrupt, not guessed
    half_c
        .execute("UPDATE x_tv_manifest SET host_prec = 'bf16'", [])
        .unwrap();
    assert!(SqliteIndex::open(&half_c, "x", config()).is_err());
}

#[test]
fn a_reopened_connection_searches_the_same_and_a_blob_of_the_wrong_length_is_refused() {
    let dir = std::env::temp_dir().join(format!("tiervec-fp16-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("db.sqlite");
    let before = {
        let c = Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
            .unwrap();
        let ix = SqliteIndex::create_over_as(
            &c,
            "x",
            "h",
            "v",
            HostPrecision::F16,
            DIM,
            Metric::L2,
            config(),
        )
        .unwrap();
        for i in 0..400 {
            c.execute(
                "INSERT INTO h VALUES (?1, ?2)",
                params![i, encode_fp16(&vector(i as u64)).unwrap()],
            )
            .unwrap();
        }
        assert!(ix.seal(&c).unwrap());
        let q = vector(77);
        let hits = ix
            .search(&c, &q, &SearchParams::new(10, 64), &mut Scratch::new())
            .unwrap();
        hits.iter()
            .map(|h| (h.id, h.score.to_bits()))
            .collect::<Vec<_>>()
    };
    let c = Connection::open(&path).unwrap();
    let ix = SqliteIndex::open(&c, "x", config()).unwrap();
    assert_eq!(ix.host_precision(), HostPrecision::F16);
    let hits = ix
        .search(
            &c,
            &vector(77),
            &SearchParams::new(10, 64),
            &mut Scratch::new(),
        )
        .unwrap();
    assert_eq!(
        hits.iter()
            .map(|h| (h.id, h.score.to_bits()))
            .collect::<Vec<_>>(),
        before
    );
    // a blob of the other precision, and a short one, in the tail: the seal refuses, as for fp32, and nothing is published
    for bad in [vec![0u8; DIM * 4], vec![0u8; DIM * 2 - 2]] {
        c.execute("INSERT INTO h VALUES (1000, ?1)", [bad]).unwrap();
        let e = ix.seal(&c).err().unwrap();
        assert!(e.to_string().contains("bytes, not 32"), "{e}");
        assert_eq!(ix.segment_count(&c).unwrap(), 1);
        c.execute("DELETE FROM h WHERE id = 1000", []).unwrap();
    }
    // a merge refuses an unmarked row of the wrong length in a sealed segment, so that the segment that holds it is kept
    for i in 400..800 {
        c.execute(
            "INSERT INTO h VALUES (?1, ?2)",
            params![i, encode_fp16(&vector(i as u64)).unwrap()],
        )
        .unwrap();
    }
    assert!(ix.seal(&c).unwrap());
    c.execute_batch("DROP TRIGGER x_tv_upd").unwrap();
    c.execute("UPDATE h SET v = zeroblob(64) WHERE id = 5", [])
        .unwrap();
    let e = ix.merge_now(&c).err().unwrap();
    assert!(e.to_string().contains("no readable vector of 16"), "{e}");
    assert_eq!(ix.segment_count(&c).unwrap(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// a stored NaN or infinity is handled as the same value in an fp32 column is: tiervec adds no check on read (the host writes the blob; the
/// helper refuses them), so the outcome of a search over a column with one is equal for both precisions. An all-zero vector is covered above.
#[test]
fn a_stored_infinity_or_nan_does_what_it_does_in_an_fp32_column() {
    for special in [0x7c00u16, 0xfc00, 0x7e00] {
        let p = Pair::new(Metric::L2, config());
        for i in 0..300 {
            p.put(i, &vector(i as u64));
        }
        // written as raw bytes, as a host that skips the helper would
        let mut half = vec![0u8; DIM * 2];
        half[..2].copy_from_slice(&special.to_le_bytes());
        let wide: Vec<u8> = (0..DIM)
            .flat_map(|d| (if d == 0 { widen_bits(special) } else { 0.0 }).to_le_bytes())
            .collect();
        for (c, bytes) in [(&p.half.0, half), (&p.wide.0, wide)] {
            c.execute("INSERT INTO h VALUES (999, ?1)", [bytes])
                .unwrap();
        }
        let outcome = |c: &Connection, ix: &SqliteIndex| {
            let sealed = ix.seal(c).map(|_| ()).map_err(|e| e.to_string());
            let found = ix
                .search(
                    c,
                    &vector(1),
                    &SearchParams::new(5, 32),
                    &mut Scratch::new(),
                )
                .map(|h| {
                    h.iter()
                        .map(|h| (h.id, h.score.to_bits()))
                        .collect::<Vec<_>>()
                })
                .map_err(|e| e.to_string());
            (sealed, found)
        };
        let a = outcome(&p.half.0, &p.half.1);
        let b = outcome(&p.wide.0, &p.wide.1);
        assert_eq!(format!("{a:?}"), format!("{b:?}"), "bits {special:#06x}");
    }
}
