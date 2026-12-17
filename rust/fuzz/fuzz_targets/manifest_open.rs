//! A directory that holds a generation file (`manifest-<20 digits>.tvm`, which carries the manifest, the tombstones and the tail rows) and
//! one segment file: `TieredIndex::open`. Input: a 4-byte little-endian length of the manifest, the manifest, then the segment file.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tiervec::{Config, TieredIndex};

fuzz_target!(|data: &[u8]| {
    if data.len() < 4 {
        return;
    }
    let cut =
        (u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize).min(data.len() - 4);
    let (manifest, segment) = data[4..].split_at(cut);
    let dir = std::env::temp_dir().join(format!("tv-fuzz-manifest-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let _ = std::fs::write(dir.join("manifest-00000000000000000001.tvm"), manifest);
    let _ = std::fs::write(dir.join("seg-000001.tvs"), segment);
    if let Ok(t) = TieredIndex::open(&dir, Config::defaults()) {
        let dim = t.dim();
        if dim > 0 && dim <= 4096 {
            let q = vec![0.25f32; dim];
            let _ = t.search(&q, &t.default_params(3), &mut tiervec::Scratch::new());
        }
        t.close();
    }
    let _ = std::fs::remove_dir_all(&dir);
});
