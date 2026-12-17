//! Replays every input that a fuzz target once crashed on (issue #670, docs/FUZZING.md). A crash found by `cargo fuzz` is minimized with
//! `cargo fuzz tmin`, saved under `tests/fuzz_regressions/<target>/`, and replayed here with the same steps as the target of `fuzz/fuzz_targets`,
//! so the fix cannot come back. The directories may be empty; a crash of `c_interface` gets a test of its own in `c/tests`.

use std::fs;
use std::path::PathBuf;

use tiervec::{
    Config, FlatIndex, Metric, Scratch, SearchParams, Segment, SegmentInfo, TieredIndex,
};

fn inputs(target: &str) -> Vec<(String, Vec<u8>)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fuzz_regressions")
        .join(target);
    let rd = match fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => panic!("cannot read fuzz corpus {}: {e}", dir.display()),
    };
    let mut v: Vec<_> = rd
        .map(|e| e.unwrap())
        .filter(|e| e.file_name() != ".gitkeep")
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                fs::read(e.path()).unwrap(),
            )
        })
        .collect();
    v.sort();
    v
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tv-fuzz-regress-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn segment_load() {
    let dir = tmp("segment");
    for (name, data) in inputs("segment_load") {
        let path = dir.join(&name);
        fs::write(&path, &data).unwrap();
        let _ = SegmentInfo::inspect(&path);
        if let Ok(seg) = Segment::load(&path) {
            let dim = seg.info().dim;
            if dim > 0 && dim <= 4096 {
                let q: Vec<f32> = (0..dim).map(|i| (i % 7) as f32 - 3.0).collect();
                let _ = seg.search(&q, &SearchParams::new(5, 20), &mut Scratch::new());
            }
        }
        if let Ok(f) = FlatIndex::load(&data[..]) {
            let dim = f.dim();
            if dim > 0 && dim <= 4096 {
                let _ = f.search(&vec![0.5f32; dim], 3, None);
            }
        }
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn config_map() {
    for (_, data) in inputs("config_map") {
        let Ok(text) = std::str::from_utf8(&data) else {
            continue;
        };
        let pairs: Vec<(String, String)> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        if let Ok(cfg) = Config::from_map(pairs.clone()) {
            let _ = cfg.validate();
            let _ = cfg.fingerprint(8, Metric::Cosine);
            assert!(Config::from_map(cfg.to_map()).is_ok());
        }
        let _ = Config::from_stored_map(pairs, |_| {});
    }
}

#[test]
fn manifest_open() {
    for (name, data) in inputs("manifest_open") {
        if data.len() < 4 {
            continue;
        }
        let cut =
            (u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize).min(data.len() - 4);
        let (manifest, segment) = data[4..].split_at(cut);
        let dir = tmp(&format!("manifest-{name}"));
        fs::write(dir.join("manifest-00000000000000000001.tvm"), manifest).unwrap();
        fs::write(dir.join("seg-000001.tvs"), segment).unwrap();
        if let Ok(t) = TieredIndex::open(&dir, Config::defaults()) {
            let dim = t.dim();
            if dim > 0 && dim <= 4096 {
                let _ = t.search(
                    &vec![0.25f32; dim],
                    &t.default_params(3),
                    &mut Scratch::new(),
                );
            }
            t.close();
        }
        let _ = fs::remove_dir_all(dir);
    }
}
