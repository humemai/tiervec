//! RaBitQ codes in a sealed graph segment (`graph.codes`, issue #74, docs/SEGMENT-FORMAT.md, "RaBitQ codes"): the walk runs on the RaBitQ
//! estimates and the answer is ranked on the full vectors, the default writes the file it always wrote, and a file reads back, reopens, merges
//! and refuses damage like the other sections. The crash tests of `tests/crash.rs` run again with the codes (`TIERVEC_CRASH_CODES`).

#![cfg(not(any(loom, shuttle)))]

use std::fs;
use std::path::PathBuf;

use tiervec::{Config, Metric, Scratch, SearchParams, Segment, SegmentInfo, SumOrder, TieredIndex};

const DIM: usize = 32;
const ROWS: i64 = 600;
const CODES: u16 = 14;
const FACTORS: u16 = 15;
const CENTROID: u16 = 16;

fn vector(seed: u64, id: i64) -> Vec<f32> {
    let mut state = seed
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(id as u64);
    (0..DIM)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 24) as f32
        })
        .collect()
}

fn config(bits: u8) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.graph.rabitq_bits = bits;
    c.build_threads = 1;
    c.small_limit = 0;
    c.max_segments = 2;
    c.merge_fan = 2;
    c
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tiervec-rabitq-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn tier(bits: u8, metric: Metric, rounds: i64) -> TieredIndex {
    let t = TieredIndex::create_with(DIM, metric, config(bits), SumOrder::Scalar).unwrap();
    for r in 0..rounds {
        for id in 0..ROWS {
            let id = r * 10_000 + id;
            t.add(id, &vector(7, id)).unwrap();
        }
        assert!(t.seal_now().unwrap());
    }
    t
}

fn bits_of(t: &TieredIndex) -> Vec<u8> {
    t.view()
        .unwrap()
        .segments()
        .iter()
        .map(|s| s.info().rabitq_bits)
        .collect()
}

fn answer(seg: &Segment, q: &[f32], k: usize) -> Vec<(i64, f32)> {
    seg.search(q, &SearchParams::new(k, 100), &mut Scratch::new())
        .unwrap()
        .iter()
        .map(|h| (h.id, h.score))
        .collect()
}

fn exact_top(metric: Metric, q: &[f32], k: usize) -> Vec<i64> {
    let mut all: Vec<(f64, i64)> = (0..ROWS)
        .map(|id| {
            let v = vector(7, id);
            let dot: f64 = q
                .iter()
                .zip(&v)
                .map(|(a, b)| f64::from(*a) * f64::from(*b))
                .sum();
            let d = match metric {
                Metric::L2 => q
                    .iter()
                    .zip(&v)
                    .map(|(a, b)| (f64::from(*a) - f64::from(*b)).powi(2))
                    .sum(),
                _ => -dot,
            };
            (d, id)
        })
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all.iter().take(k).map(|e| e.1).collect()
}

#[test]
fn the_codes_are_in_the_file_and_the_default_is_the_file_it_always_was() {
    let dir = temp("file");
    fs::create_dir_all(&dir).unwrap();
    for bits in [0u8, 1, 2, 4] {
        let t = tier(bits, Metric::L2, 1);
        let path = dir.join(format!("b{bits}.tvs"));
        t.view().unwrap().segments()[0].write(&path).unwrap();
        let info = SegmentInfo::inspect(&path).unwrap();
        assert_eq!(info.rabitq_bits, bits);
        assert_eq!(info.minor, if bits == 0 { 0 } else { 3 });
        for id in [CODES, FACTORS, CENTROID] {
            assert_eq!(info.section(id).is_some(), bits != 0, "section {id}");
        }
        if bits != 0 {
            let padded = DIM.div_ceil(64) * 64;
            let n = ROWS as u64;
            assert_eq!(
                info.section(CODES).unwrap().length,
                n * (padded * usize::from(bits) / 8) as u64
            );
            assert_eq!(info.section(FACTORS).unwrap().length, n * 20);
            assert_eq!(info.section(CENTROID).unwrap().length, DIM as u64 * 4);
        }
        // the file reads back as the segment that wrote it answers, and is written again byte for byte
        let loaded = Segment::load_with(&path, SumOrder::Scalar).unwrap();
        assert_eq!(loaded.info().rabitq_bits, bits);
        assert_eq!(fs::read(&path).unwrap().len() as u64, info.file_length);
        for i in 0..20 {
            let q = vector(99, i);
            assert_eq!(
                answer(&loaded, &q, 10),
                answer(t.view().unwrap().segments()[0], &q, 10)
            );
        }
        let again = dir.join(format!("again{bits}.tvs"));
        loaded.write(&again).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            fs::read(&again).unwrap(),
            "bits {bits}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_answer_is_ranked_on_the_full_vectors_and_the_recall_holds() {
    for (bits, floor) in [(1u8, 0.6), (2, 0.85), (4, 0.9)] {
        for metric in [Metric::L2, Metric::Dot, Metric::Cosine] {
            let t = tier(bits, metric, 1);
            let view = t.view().unwrap();
            let seg = view.segments()[0];
            let (mut found, mut total) = (0, 0);
            for i in 0..40 {
                let q = vector(123, i);
                let hits = answer(seg, &q, 10);
                // the scores are those of the full vectors: the codes only choose the rows
                if metric == Metric::L2 {
                    for (id, score) in &hits {
                        let v = vector(7, *id);
                        let d: f32 = q.iter().zip(&v).map(|(a, b)| (a - b) * (a - b)).sum();
                        assert!(
                            (score + d).abs() < 1e-4,
                            "bits {bits}: score {score} of {id}, distance {d}"
                        );
                    }
                    let want = exact_top(metric, &q, 10);
                    found += hits.iter().filter(|(id, _)| want.contains(id)).count();
                    total += 10;
                }
            }
            if metric == Metric::L2 {
                let recall = found as f64 / total as f64;
                assert!(recall >= floor, "bits {bits}: recall {recall}");
            }
        }
    }
}

/// the walk runs on the codes: it reads far fewer fp32 rows than the walk of the same graph without codes
#[test]
fn the_walk_runs_on_the_codes() {
    let reads = |bits: u8| {
        let t = tier(bits, Metric::L2, 1);
        let view = t.view().unwrap();
        let seg = view.segments()[0];
        let mut total = 0;
        for i in 0..20 {
            let mut s = Scratch::new();
            seg.search(&vector(77, i), &SearchParams::new(10, 100), &mut s)
                .unwrap();
            total += s.fp32_reads();
        }
        total
    };
    let (plain, coded) = (reads(0), reads(2));
    assert!(
        coded * 2 < plain,
        "{coded} fp32 reads with codes, {plain} without"
    );
}

#[test]
fn a_reopened_tier_reads_its_codes_and_a_changed_width_is_made_in_memory() {
    let dir = temp("reopen");
    let t = tier(2, Metric::L2, 2);
    t.checkpoint(&dir).unwrap();
    let q = vector(5, 3);
    let want = t
        .search(&q, &SearchParams::new(10, 100), &mut Scratch::new())
        .unwrap();
    t.close();
    for (bits, expect) in [(2u8, vec![2, 2]), (4, vec![4, 4]), (0, vec![0, 0])] {
        let r = TieredIndex::open_with(&dir, config(bits), SumOrder::Scalar).unwrap();
        assert_eq!(bits_of(&r), expect, "opened with {bits}");
        let got = r
            .search(&q, &SearchParams::new(10, 100), &mut Scratch::new())
            .unwrap();
        // the rerank is exact, so every width finds the nearest row of the codes of 2 bits and its score is the same
        assert_eq!(got[0].id, want[0].id);
        assert_eq!(got[0].score, want[0].score);
        r.close();
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_merge_writes_the_codes_of_the_configuration() {
    let t = tier(2, Metric::L2, 2);
    assert_eq!(bits_of(&t), vec![2, 2]);
    assert!(t.merge_now().unwrap());
    assert_eq!(bits_of(&t), vec![2]);
    let q = vector(5, 3);
    let hits = t
        .search(&q, &SearchParams::new(5, 100), &mut Scratch::new())
        .unwrap();
    assert_eq!(hits.len(), 5);
}

#[test]
fn damage_to_the_codes_is_refused_and_a_cut_file_never_loads() {
    let dir = temp("damage");
    fs::create_dir_all(&dir).unwrap();
    let t = tier(2, Metric::L2, 1);
    let path = dir.join("s.tvs");
    t.view().unwrap().segments()[0].write(&path).unwrap();
    let good = fs::read(&path).unwrap();
    let info = SegmentInfo::inspect(&path).unwrap();
    for id in [CODES, FACTORS, CENTROID] {
        let s = info.section(id).unwrap();
        let mut bad = good.clone();
        bad[(s.offset + s.length / 2) as usize] ^= 0x10;
        let broken = dir.join(format!("flip{id}.tvs"));
        fs::write(&broken, &bad).unwrap();
        let err = Segment::load_with(&broken, SumOrder::Scalar)
            .err()
            .expect("a flipped byte is refused");
        assert!(
            err.to_string().contains("RABITQ") || err.to_string().contains("CRC"),
            "{err}"
        );
    }
    // a file cut at any of these lengths is refused, never read, and a search never sees it
    for cut in [
        0,
        100,
        4096,
        good.len() / 2,
        good.len() - 33,
        good.len() - 1,
    ] {
        let cut_file = dir.join(format!("cut{cut}.tvs"));
        fs::write(&cut_file, &good[..cut]).unwrap();
        assert!(
            Segment::load_with(&cut_file, SumOrder::Scalar).is_err(),
            "cut at {cut}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_configuration_names_the_codes_and_only_a_non_default_value_enters_the_fingerprint() {
    let plain = Config::defaults().fingerprint(DIM, Metric::L2).unwrap();
    assert!(!plain.text.contains("graph.codes"));
    for (bits, name) in [(1u8, "rabitq1"), (2, "rabitq2"), (4, "rabitq4")] {
        let c = config(bits);
        let f = c.fingerprint(DIM, Metric::L2).unwrap();
        assert!(
            f.text.contains(&format!(";graph.codes={name}")),
            "{}",
            f.text
        );
        assert_ne!(f.sha256, plain.sha256);
        let again = Config::from_map([("graph.codes", name)]).unwrap();
        assert_eq!(again.graph.rabitq_bits, bits);
    }
    assert_eq!(
        Config::from_map([("graph.codes", "none")])
            .unwrap()
            .graph
            .rabitq_bits,
        0
    );
    assert!(Config::from_map([("graph.codes", "rabitq3")]).is_err());
    let mut both = config(2);
    both.graph.sq8 = true;
    both.graph.sq8_only = true;
    assert!(both.validate().is_err());
}
