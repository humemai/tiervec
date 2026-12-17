//! Writes the seed corpus of the fuzz targets (issue #670) into `fuzz/corpus/<target>/`, from files that the public API of the crate writes:
//! segments of several layouts (default, SQ8, fp16, codes only), generation files, a flat-index file, config maps, and a few C-interface
//! programs. Run from rust/: `cargo run --manifest-path fuzz/Cargo.toml --bin seeds`. The output is deterministic.

use std::fs;
use std::path::{Path, PathBuf};

use tiervec::{Config, FlatIndex, Metric, Quant, Sq8Kernel, SumOrder, TieredIndex};

const DIM: usize = 8;

fn rows(n: usize) -> Vec<(i64, Vec<f32>)> {
    (0..n as i64)
        .map(|i| {
            (
                i,
                (0..DIM)
                    .map(|d| (((i * 31 + d as i64 * 7) % 17) as f32 - 8.0) / 5.0)
                    .collect(),
            )
        })
        .collect()
}

fn out(target: &str) -> PathBuf {
    let p = Path::new("fuzz/corpus").join(target);
    fs::create_dir_all(&p).unwrap();
    p
}

/// a checkpoint of `n` rows sealed into one segment, with a few rows left in the tail; returns the generation file and the segment file
fn checkpoint(label: &str, pairs: &[(&str, &str)], n: usize) -> (Vec<u8>, Vec<u8>) {
    let cfg = Config::from_map(pairs.iter().copied()).unwrap();
    let t = TieredIndex::create(DIM, Metric::Cosine, cfg).unwrap();
    for (id, v) in rows(n) {
        t.add(id, &v).unwrap();
    }
    t.seal_now().unwrap();
    for (id, v) in rows(3) {
        t.add(1000 + id, &v).unwrap();
    }
    let dir = std::env::temp_dir().join(format!("tv-seeds-{}-{label}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    t.checkpoint(&dir).unwrap();
    t.close();
    let mut manifest = Vec::new();
    let mut segment = Vec::new();
    for e in fs::read_dir(&dir).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("manifest-") && name.ends_with(".tvm") {
            manifest = fs::read(e.path()).unwrap();
        } else if name.ends_with(".tvs") && segment.is_empty() {
            segment = fs::read(e.path()).unwrap();
        }
    }
    let _ = fs::remove_dir_all(&dir);
    assert!(
        !manifest.is_empty() && !segment.is_empty(),
        "{label}: no generation or segment written"
    );
    (manifest, segment)
}

fn main() {
    let layouts: [(&str, Vec<(&str, &str)>); 5] = [
        ("default", vec![]),
        ("sq8", vec![("graph.sq8", "true")]),
        ("fp16", vec![("graph.fp16", "true")]),
        (
            "sq8only",
            vec![("graph.sq8", "true"), ("graph.sq8Only", "true")],
        ),
        ("m4", vec![("graph.M", "4"), ("graph.efConstruction", "20")]),
    ];
    let (seg, man, cfgd) = (out("segment_load"), out("manifest_open"), out("config_map"));
    for (label, pairs) in &layouts {
        let (manifest, segment) = checkpoint(label, pairs, 40);
        fs::write(seg.join(format!("segment-{label}")), &segment).unwrap();
        let mut input = (manifest.len() as u32).to_le_bytes().to_vec();
        input.extend(&manifest);
        input.extend(&segment);
        fs::write(man.join(format!("generation-{label}")), input).unwrap();
        let text: String = pairs.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        fs::write(cfgd.join(format!("config-{label}")), text).unwrap();
    }
    // a generation with a tail only, no segment
    let t = TieredIndex::create(DIM, Metric::L2, Config::defaults()).unwrap();
    for (id, v) in rows(5) {
        t.add(id, &v).unwrap();
    }
    let dir = std::env::temp_dir().join(format!("tv-seeds-{}-tail", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    t.checkpoint(&dir).unwrap();
    t.close();
    for e in fs::read_dir(&dir).unwrap() {
        let e = e.unwrap();
        if e.file_name().to_string_lossy().ends_with(".tvm") {
            let m = fs::read(e.path()).unwrap();
            let mut input = (m.len() as u32).to_le_bytes().to_vec();
            input.extend(&m);
            fs::write(man.join("generation-tail-only"), input).unwrap();
        }
    }
    let _ = fs::remove_dir_all(&dir);

    // the full text form of a config, as to_map writes it
    let text: String = Config::defaults()
        .to_map()
        .iter()
        .map(|(k, v)| format!("{k}={v}\n"))
        .collect();
    fs::write(cfgd.join("config-all-keys"), text).unwrap();

    // flat-index files (FlatIndex.serialize)
    for (label, quant) in [
        ("none", Quant::None),
        ("sq8", Quant::Sq8),
        ("binary", Quant::Binary),
    ] {
        let f = FlatIndex::with_options(
            DIM,
            Metric::Dot,
            quant,
            0,
            Sq8Kernel::F8x4,
            SumOrder::jvm_default(),
        )
        .unwrap();
        for (id, v) in rows(20) {
            f.add(id, &v).unwrap();
        }
        let mut bytes = Vec::new();
        f.serialize(&mut bytes).unwrap();
        fs::write(seg.join(format!("flat-{label}")), bytes).unwrap();
    }

    // C-interface programs: deterministic pseudo-random bytes, one per index kind (the first byte picks the kind)
    let c = out("c_interface");
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for kind in 0u8..3 {
        let mut prog = vec![kind];
        for _ in 0..600 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            prog.push((x >> 24) as u8);
        }
        fs::write(c.join(format!("program-{kind}")), prog).unwrap();
    }
}
