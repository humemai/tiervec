//! The bytes of a segment file (docs/SEGMENT-FORMAT.md) and of a flat-index file: `SegmentInfo::inspect`, `Segment::load` and a search of what
//! loaded, and `FlatIndex::load`. Damaged input must be an `Err`, never a panic, an out-of-bounds read, or an allocation the file cannot back.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tiervec::{FlatIndex, Scratch, SearchParams, Segment, SegmentInfo};

fn scratch_file() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("tv-fuzz-segment-{}.tvs", std::process::id()))
}

fuzz_target!(|data: &[u8]| {
    let path = scratch_file();
    if std::fs::write(&path, data).is_ok() {
        let _ = SegmentInfo::inspect(&path);
        if let Ok(seg) = Segment::load(&path) {
            let dim = seg.info().dim;
            if dim > 0 && dim <= 4096 {
                let q: Vec<f32> = (0..dim).map(|i| (i % 7) as f32 - 3.0).collect();
                let _ = seg.search(&q, &SearchParams::new(5, 20), &mut Scratch::new());
            }
        }
    }
    if let Ok(f) = FlatIndex::load(data) {
        let dim = f.dim();
        if dim > 0 && dim <= 4096 {
            let q = vec![0.5f32; dim];
            let _ = f.search(&q, 3, None);
        }
    }
});
