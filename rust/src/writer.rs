//! The writer of a segment file (`docs/SEGMENT-FORMAT.md`, "Segment file"): the bytes that Java's `SegmentWriter` writes for the same graph.
//!
//! The file is made in memory and written once: the header block, the sections each at a multiple of 4096, the footer with the checksum of
//! every section, and the locator last. A segment that a build made goes through the same bytes on its way into the view (`Segment::from_image`), so
//! what a search of the tier reads is what a reader of the file will read.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use crate::build::Built;
use crate::config::GraphParams;
use crate::crc32c::crc32c;
use crate::error::Error;
#[cfg(test)]
use crate::kernel::SumOrder;
use crate::segment::{
    BYID, ENDIAN_PROBE, ENTRY_LEN, HEADER_BLOCK, HEADER_LEN, IDS, L0_EDGES, L0_OFF, LEVEL,
    LOCATOR_LEN, LOCATOR_MAGIC, MAGIC, MAJOR, MAJOR_CODES_ONLY, META_LEN, Metric, RABITQ_CENTROID,
    RABITQ_CODES, RABITQ_FACTORS, RabitqSeg, SQ8_CODES, SQ8_PARAMS, Segment, SegmentInfo, Sq8,
    UP_EDGES, UP_IDX, UP_OFF, VEC, VEC16, VERS,
};
use crate::sq8mean::{MeanSum, quantize_about};

const ALIGN: u64 = 4096;

/// The most bytes that one segment file adds to its arrays: the header block, the padding before each of the 12 sections (below `ALIGN`
/// each), and the footer (its metadata, one entry per section) with the locator. A build that writes `n` files adds `n` of these.
pub(crate) const MAX_FILE_OVERHEAD: u64 =
    HEADER_BLOCK + 12 * ALIGN + META_LEN + 12 * ENTRY_LEN + LOCATOR_LEN;
const REQUIRED: u16 = 1;

/// the full-precision vectors that a file is written from
#[derive(Clone, Copy)]
pub(crate) enum StoredVectors<'a> {
    F32(&'a [f32]),
    /// the half words of the fp16 copy, written as they are
    Half(&'a [u16]),
}

/// What a file holds: borrowed arrays, so that a built graph and a loaded segment write through the same code.
pub(crate) struct Parts<'a> {
    pub(crate) dim: usize,
    pub(crate) metric: Metric,
    pub(crate) params: GraphParams,
    pub(crate) ids: &'a [i64],
    pub(crate) vers: Option<&'a [i64]>,
    pub(crate) by_id: &'a [u32],
    pub(crate) vectors: StoredVectors<'a>,
    pub(crate) level: &'a [u8],
    pub(crate) off0: &'a [u32],
    pub(crate) edges0: &'a [u32],
    pub(crate) up_idx: &'a [i32],
    pub(crate) up_off: &'a [u32],
    pub(crate) up_edges: &'a [u32],
    pub(crate) sq8: Option<&'a Sq8>,
    /// the RaBitQ codes of the rows (footer flag bits 4 to 7, minor version 3)
    pub(crate) rabitq: Option<&'a RabitqSeg>,
    pub(crate) entry_row: usize,
    pub(crate) max_level: usize,
    /// the vectors are the host's: no `VEC` and no `VEC16` (`vectors` is not written), footer flag bit 2, minor version 2
    pub(crate) external: bool,
    /// the measured effort of the footer (offset 60), 0 for none (`effort.rs`)
    pub(crate) effort: u32,
}

pub(crate) fn metric_code(m: Metric) -> u8 {
    match m {
        Metric::Cosine => 0,
        Metric::Dot => 1,
        Metric::L2 => 2,
    }
}

fn le<T: Copy, const W: usize>(out: &mut Vec<u8>, values: &[T], bytes: fn(T) -> [u8; W]) {
    out.reserve(values.len() * W);
    for &v in values {
        out.extend_from_slice(&bytes(v));
    }
}

/// the rows in increasing id order; the ids of a graph are distinct
pub(crate) fn rows_by_id(ids: &[i64]) -> Vec<u32> {
    let mut rows: Vec<u32> = (0..ids.len() as u32).collect();
    rows.sort_unstable_by_key(|&r| ids[r as usize]);
    rows
}

struct Image {
    bytes: Vec<u8>,
    sections: Vec<(u16, u16, u32, u64, u64, u64, u32)>,
}

impl Image {
    /// pads to the next aligned offset with zeros, which no checksum covers; then runs `fill`, and records the section
    fn section(
        &mut self,
        id: u16,
        flags: u16,
        width: u32,
        count: u64,
        fill: impl FnOnce(&mut Vec<u8>),
    ) {
        let aligned = (self.bytes.len() as u64).next_multiple_of(ALIGN);
        self.bytes.resize(aligned as usize, 0);
        let start = self.bytes.len();
        fill(&mut self.bytes);
        let crc = crc32c(&self.bytes[start..]);
        self.sections.push((
            id,
            flags,
            width,
            count,
            start as u64,
            (self.bytes.len() - start) as u64,
            crc,
        ));
    }
}

/// an element of the fp16 copy: the little-endian bits of the nearest fp16
fn half_to_le(x: f32) -> [u8; 2] {
    crate::segment::f32_to_f16(x).to_le_bytes()
}

/// The bytes of the segment file of these parts.
pub(crate) fn image(p: &Parts<'_>) -> Vec<u8> {
    let n = p.ids.len();
    let mut head = vec![0u8; HEADER_BLOCK as usize];
    head[..8].copy_from_slice(MAGIC);
    head[8..10].copy_from_slice(
        &(if p.params.sq8_only {
            MAJOR_CODES_ONLY
        } else {
            MAJOR
        })
        .to_le_bytes(),
    );
    // minor 0, 1 for the fp16 copy (`VEC16`), 2 for external vectors; codes only (no vector at all) is major 2, minor 0
    let minor = if p.sq8.is_some_and(|q| !q.mean.is_empty()) {
        4
    } else if p.rabitq.is_some() {
        3
    } else if p.external {
        2
    } else {
        u16::from(p.params.fp16)
    };
    head[10..12].copy_from_slice(&minor.to_le_bytes());
    head[12..16].copy_from_slice(&HEADER_LEN.to_le_bytes());
    head[16..20].copy_from_slice(&ENDIAN_PROBE.to_le_bytes());
    // flags: none defined
    head[24..28].copy_from_slice(&(p.dim as u32).to_le_bytes());
    head[28..32].copy_from_slice(&(p.dim as u32).to_le_bytes());
    head[32..40].copy_from_slice(&(n as u64).to_le_bytes());
    head[40] = metric_code(p.metric);
    head[41] = 8; // id width
    head[42] = 0; // layer 0 layout: CSR
    head[44..48].copy_from_slice(&(ALIGN as u32).to_le_bytes());
    let crc = crc32c(&head[..HEADER_LEN as usize - 4]);
    head[HEADER_LEN as usize - 4..HEADER_LEN as usize].copy_from_slice(&crc.to_le_bytes());

    let mut img = Image {
        bytes: head,
        sections: Vec::new(),
    };
    let (n64, dim64) = (n as u64, p.dim as u64);
    img.section(IDS, REQUIRED, 8, n64, |o| le(o, p.ids, i64::to_le_bytes));
    if let Some(v) = p.vers {
        img.section(VERS, 0, 8, n64, |o| le(o, v, i64::to_le_bytes));
    }
    img.section(BYID, REQUIRED, 4, n64, |o| le(o, p.by_id, u32::to_le_bytes));
    if p.external || p.params.sq8_only {
        // the host holds the vectors (external), or nobody does (codes only): this segment has links and codes only
    } else if p.params.fp16 {
        img.section(VEC16, REQUIRED, 2, n64 * dim64, |o| match p.vectors {
            StoredVectors::F32(v) => le(o, v, half_to_le),
            StoredVectors::Half(h) => le(o, h, u16::to_le_bytes),
        });
    } else {
        img.section(VEC, REQUIRED, 4, n64 * dim64, |o| match p.vectors {
            StoredVectors::F32(v) => le(o, v, f32::to_le_bytes),
            StoredVectors::Half(h) => le(o, h, |w| crate::segment::f16_to_f32(w).to_le_bytes()),
        });
    }
    img.section(LEVEL, REQUIRED, 1, n64, |o| o.extend_from_slice(p.level));
    img.section(L0_OFF, REQUIRED, 4, n64 + 1, |o| {
        le(o, p.off0, u32::to_le_bytes)
    });
    img.section(L0_EDGES, REQUIRED, 4, p.edges0.len() as u64, |o| {
        le(o, p.edges0, u32::to_le_bytes)
    });
    img.section(UP_IDX, REQUIRED, 4, n64, |o| {
        le(o, p.up_idx, i32::to_le_bytes)
    });
    img.section(UP_OFF, REQUIRED, 4, p.up_off.len() as u64, |o| {
        le(o, p.up_off, u32::to_le_bytes)
    });
    img.section(UP_EDGES, REQUIRED, 4, p.up_edges.len() as u64, |o| {
        le(o, p.up_edges, u32::to_le_bytes)
    });
    if let Some(q) = p.sq8 {
        img.section(SQ8_CODES, 0, 1, n64 * dim64, |o| {
            o.extend(q.codes.iter().map(|&c| c as u8))
        });
        img.section(SQ8_PARAMS, 0, 4, 3 * n64, |o| {
            le(o, &q.base, f32::to_le_bytes);
            le(o, &q.delta, f32::to_le_bytes);
            le(o, &q.norm, f32::to_le_bytes);
        });
        if !q.mean.is_empty() {
            img.section(crate::segment::SQ8_MEAN, REQUIRED, 4, dim64, |o| {
                le(o, &q.mean, f32::to_le_bytes)
            });
        }
    }

    if let Some(r) = p.rabitq {
        let codes = r.codes.code_bytes();
        img.section(RABITQ_CODES, REQUIRED, 1, codes.len() as u64, |o| {
            o.extend_from_slice(codes)
        });
        let factors = r.codes.factors();
        img.section(RABITQ_FACTORS, REQUIRED, 4, factors.len() as u64, |o| {
            le(o, &factors, f32::to_le_bytes)
        });
        let centroid = r.rq.centroid();
        img.section(RABITQ_CENTROID, REQUIRED, 4, centroid.len() as u64, |o| {
            le(o, centroid, f32::to_le_bytes)
        });
    }

    let (mut ver_min, mut ver_max) = (0i64, 0i64);
    if let Some(v) = p.vers.filter(|v| !v.is_empty()) {
        ver_min = *v.iter().min().expect("not empty");
        ver_max = *v.iter().max().expect("not empty");
    }
    let mut footer =
        Vec::with_capacity(META_LEN as usize + ENTRY_LEN as usize * img.sections.len());
    footer.extend_from_slice(&(p.entry_row as u32).to_le_bytes());
    footer.extend_from_slice(&(p.max_level as u32).to_le_bytes());
    footer.extend_from_slice(&p.params.m.to_le_bytes());
    footer.extend_from_slice(&p.params.ef_construction.to_le_bytes());
    footer.extend_from_slice(&p.params.ef_search.to_le_bytes());
    footer.extend_from_slice(&p.params.alpha.to_bits().to_le_bytes());
    footer.extend_from_slice(&p.params.seed.to_le_bytes());
    footer.extend_from_slice(&ver_min.to_le_bytes());
    footer.extend_from_slice(&ver_max.to_le_bytes());
    let flags = u32::from(p.params.sq8)
        | (u32::from(p.params.fp16) << 1)
        | (u32::from(p.external) << 2)
        | (u32::from(p.params.sq8_only) << 3)
        | (p.rabitq.map_or(0, |r| r.rq.bits() as u32) << 4);
    footer.extend_from_slice(&flags.to_le_bytes());
    footer.extend_from_slice(&(img.sections.len() as u32).to_le_bytes());
    footer.extend_from_slice(&(META_LEN as u32).to_le_bytes());
    footer.extend_from_slice(&p.effort.to_le_bytes());
    for &(id, flags, width, count, offset, length, crc) in &img.sections {
        footer.extend_from_slice(&id.to_le_bytes());
        footer.extend_from_slice(&flags.to_le_bytes());
        footer.extend_from_slice(&width.to_le_bytes());
        footer.extend_from_slice(&count.to_le_bytes());
        footer.extend_from_slice(&offset.to_le_bytes());
        footer.extend_from_slice(&length.to_le_bytes());
        footer.extend_from_slice(&crc.to_le_bytes());
        footer.extend_from_slice(&0u32.to_le_bytes());
    }
    let footer_off = img.bytes.len() as u64;
    let footer_crc = crc32c(&footer);
    let file_len = footer_off + footer.len() as u64 + LOCATOR_LEN;
    let mut bytes = img.bytes;
    bytes.extend_from_slice(&footer);
    bytes.extend_from_slice(LOCATOR_MAGIC);
    bytes.extend_from_slice(&footer_off.to_le_bytes());
    bytes.extend_from_slice(&(footer.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&footer_crc.to_le_bytes());
    bytes.extend_from_slice(&file_len.to_le_bytes());
    debug_assert_eq!(bytes.len() as u64, file_len);
    bytes
}

/// the segment that a build made, with the version of each row: the bytes of its file, read back by the reader that reads files
#[cfg(test)]
pub(crate) fn segment_of(
    built: Built,
    dim: usize,
    metric: Metric,
    params: GraphParams,
    vers: &[i64],
    order: SumOrder,
) -> Result<Segment, Error> {
    let bytes = built_image(built, dim, metric, params, vers);
    Segment::from_image(bytes, Path::new("<built segment>"), order)
}

/// the bytes of the file of a segment that a build made
#[cfg(test)]
pub(crate) fn built_image(
    built: Built,
    dim: usize,
    metric: Metric,
    params: GraphParams,
    vers: &[i64],
) -> Vec<u8> {
    built_image_with(built, dim, metric, params, vers, false)
}

/// the bytes of the file of a segment that a build made, with the vectors left out when `external` (they stay in the host, issue #577)
pub(crate) fn built_image_with(
    mut built: Built,
    dim: usize,
    metric: Metric,
    params: GraphParams,
    vers: &[i64],
    external: bool,
) -> Vec<u8> {
    // a segment with external vectors holds links and codes only: the rows of the build are let go before the image is made, so the build
    // arrays and the image are not held together (issue #734)
    if external {
        built.vectors = Vec::new();
    }
    let by_id = rows_by_id(&built.ids);
    // a packed build (issue #642) holds its rows as the fp16 copy alone
    let packed = built.vectors.is_empty() && !built.half.is_empty();
    let rabitq = (params.rabitq_bits != 0 && !external)
        .then(|| {
            // a dimension of 1 has no RaBitQ code (the quantizer refuses it): the segment then walks on its vectors
            if packed {
                RabitqSeg::make_half(&built.half, dim, params.rabitq_bits, metric).ok()
            } else {
                RabitqSeg::make(&built.vectors, dim, params.rabitq_bits, metric).ok()
            }
        })
        .flatten();
    image(&Parts {
        dim,
        metric,
        params,
        ids: &built.ids,
        vers: Some(vers),
        by_id: &by_id,
        vectors: if packed {
            StoredVectors::Half(&built.half)
        } else {
            StoredVectors::F32(&built.vectors)
        },
        level: &built.level,
        off0: &built.off0,
        edges0: &built.edges0,
        up_idx: &built.up_idx,
        up_off: &built.up_off,
        up_edges: &built.up_edges,
        sq8: built.sq8.as_ref(),
        rabitq: rabitq.as_ref(),
        entry_row: built.entry_row,
        max_level: built.max_level,
        external,
        effort: 0,
    })
}

impl RabitqSeg {
    /// `make` for the rows of an fp16 copy, which gives the codes of the widened rows without an array of them
    fn make_half(half: &[u16], dim: usize, bits: u8, metric: Metric) -> Result<RabitqSeg, Error> {
        let (rq, codes) = crate::rabitq::Rabitq::encode_half_rows(
            half,
            dim,
            usize::from(bits),
            metric,
            crate::segment::RABITQ_SEED,
        )?;
        Ok(RabitqSeg { rq, codes })
    }
}

impl Segment {
    /// The bytes of the file of this segment.
    pub(crate) fn to_image(&self) -> Vec<u8> {
        self.to_image_with(self.sq8.as_ref(), self.info.sq8)
    }

    /// The SQ8 codes that a build with `graph.sq8` makes for the rows of this segment (`GraphIndex.quantize` over the stored vectors).
    /// `centered` takes them about the mean of the rows, as `graph.sq8Centered` does.
    pub(crate) fn quantized(&self, centered: bool) -> crate::segment::Sq8 {
        let (n, dim) = (self.info.n, self.info.dim);
        let mut q = crate::segment::Sq8 {
            codes: vec![0; n * dim],
            base: Vec::with_capacity(n),
            delta: Vec::with_capacity(n),
            norm: Vec::with_capacity(n),
            mean: Vec::new(),
        };
        if centered {
            let mut sum = MeanSum::new(dim);
            (0..n).for_each(|row| sum.add(&self.row_vector(row)));
            q.mean = sum.mean();
        }
        for row in 0..n {
            let (b, d, nn) = quantize_about(
                &q.mean,
                self.info.metric,
                &self.row_vector(row),
                &mut q.codes[row * dim..(row + 1) * dim],
            );
            q.base.push(b);
            q.delta.push(d);
            q.norm.push(nn);
        }
        q
    }

    /// The RaBitQ codes at `bits` per dimension that a build with `graph.codes` makes for the rows of this segment, made from its stored vectors
    /// (a file that lacks them, or has another width, is opened with the codes of the configuration, as for SQ8). `None` for `bits` 0, for a
    /// dimension below 2, and for a segment that holds no vector of its own.
    pub(crate) fn quantized_rabitq(&self, bits: u8) -> Option<RabitqSeg> {
        if bits == 0 || self.info.external || self.info.sq8_only {
            return None;
        }
        let mut all = Vec::with_capacity(self.info.n * self.info.dim);
        for row in 0..self.info.n {
            all.extend_from_slice(&self.row_vector(row));
        }
        RabitqSeg::make(&all, self.info.dim, bits, self.info.metric).ok()
    }

    /// The bytes of this graph with other codes (or none): the same links and vectors, so a change of layout builds no graph.
    pub(crate) fn to_image_with(&self, sq8: Option<&crate::segment::Sq8>, flag: bool) -> Vec<u8> {
        let i = &self.info;
        image(&Parts {
            dim: i.dim,
            metric: i.metric,
            params: GraphParams {
                m: i.m,
                ef_construction: i.ef_construction,
                ef_search: i.ef_search,
                alpha: i.alpha,
                sq8: flag,
                seed: i.seed,
                outside_draws: 0,
                fp16: i.fp16,
                sq8_only: i.sq8_only,
                rabitq_bits: i.rabitq_bits,
                sq8_centered: sq8.is_some_and(|q| !q.mean.is_empty()),
                build_precision: None,
            },
            ids: &self.ids,
            vers: self.versions.as_deref(),
            by_id: &self.by_id,
            vectors: self.stored_vectors(),
            level: &self.level,
            off0: &self.off0,
            edges0: &self.edges0,
            up_idx: &self.up_idx,
            up_off: &self.up_off,
            up_edges: &self.up_edges,
            sq8,
            rabitq: self.rabitq.as_ref(),
            entry_row: i.entry_row,
            max_level: i.max_level,
            external: i.external,
            effort: i.measured_effort,
        })
    }

    /// Writes this segment as a new file (`SegmentWriter.write`): the name must be free, the bytes are flushed to disk before the call returns,
    /// and a file that could not be written completely is removed. The bytes are those that Java writes for the same graph.
    pub fn write(&self, path: impl AsRef<Path>) -> Result<SegmentInfo, Error> {
        let path = path.as_ref();
        let bytes = self.to_image();
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(Error::io(path))?;
        let done = file.write_all(&bytes).and_then(|()| file.sync_all());
        if let Err(e) = done {
            drop(file);
            let _ = std::fs::remove_file(path);
            return Err(Error::Io {
                path: path.to_path_buf(),
                source: e,
            });
        }
        SegmentInfo::inspect(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::GraphBuilder;
    use crate::kernel::Kernel;
    use std::fs;
    use std::path::PathBuf;

    /// every segment file of the conformance set (written by Java in the scalar twin execution)
    fn golden() -> Vec<PathBuf> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../conformance/cases");
        let mut out = Vec::new();
        for case in fs::read_dir(&root).expect("conformance/cases") {
            let index = case.unwrap().path().join("index");
            let Ok(files) = fs::read_dir(&index) else {
                continue;
            };
            for f in files {
                let f = f.unwrap().path();
                if f.extension().is_some_and(|e| e == "tvs") {
                    out.push(f);
                }
            }
        }
        out.sort();
        out
    }

    /// the bytes that a segment reports as its own are the sum of the lengths of the sections of its file (the format says so, "Sections"),
    /// less the vectors when they are mapped
    #[test]
    fn the_held_bytes_of_a_segment_are_the_lengths_of_its_sections() {
        let files = golden();
        assert!(files.len() >= 5);
        for f in files {
            let sum: u64 = SegmentInfo::inspect(&f)
                .unwrap()
                .sections
                .iter()
                .filter(|s| s.id != crate::segment::VEC)
                .map(|s| s.length)
                .sum();
            let vec: u64 = SegmentInfo::inspect(&f)
                .unwrap()
                .section(crate::segment::VEC)
                .unwrap()
                .length;
            let heap = Segment::load_with(&f, SumOrder::Scalar).unwrap();
            assert_eq!(heap.heap_bytes() as u64, sum + vec, "{}", f.display());
            let mapped =
                Segment::load_mapped(&f, SumOrder::Scalar, crate::mapped::Mapping::Full).unwrap();
            assert_eq!(mapped.heap_bytes() as u64, sum, "{}", f.display());
        }
    }

    #[test]
    fn a_loaded_segment_writes_the_bytes_that_it_was_read_from() {
        let files = golden();
        assert!(files.len() >= 5, "found {} golden segments", files.len());
        for f in files {
            let seg = Segment::load_with(&f, SumOrder::Scalar).unwrap();
            assert_eq!(
                seg.to_image(),
                fs::read(&f).unwrap(),
                "{} is not written back as it was read",
                f.display()
            );
        }
    }

    /// The graph build gives the graph of Java: the rows of each golden segment go into a new builder in row order, with the parameters of the
    /// footer, and the file that comes out is the golden file, byte for byte. (Every case has under 256 rows, so Java built it with one thread.)
    #[test]
    fn the_build_writes_the_golden_segments_byte_for_byte() {
        let mut compared = 0;
        let mut skipped = Vec::new();
        for f in golden() {
            let seg = Segment::load_with(&f, SumOrder::Scalar).unwrap();
            let i = &seg.info;
            if i.n == 0 {
                continue;
            }
            let params = GraphParams {
                m: i.m,
                ef_construction: i.ef_construction,
                ef_search: i.ef_search,
                alpha: i.alpha,
                sq8: i.sq8,
                seed: i.seed,
                // the segment file does not record the outside slot: the case says it (`outsideDraws`, only when it is set)
                outside_draws: f
                    .parent()
                    .and_then(|d| d.parent())
                    .and_then(|d| fs::read_to_string(d.join("case.tsv")).ok())
                    .and_then(|t| {
                        t.lines()
                            .find_map(|l| l.strip_prefix("outsideDraws\t"))
                            .and_then(|v| v.parse().ok())
                    })
                    .unwrap_or(0),
                fp16: i.fp16,
                sq8_only: i.sq8_only,
                rabitq_bits: i.rabitq_bits,
                sq8_centered: false,
                build_precision: None,
            };
            let mut b =
                GraphBuilder::new(i.dim, i.metric, Kernel::of(SumOrder::Scalar), &params).unwrap();
            for r in 0..i.n {
                b.push_row(seg.ids[r], seg.row_vector(r).into_owned()); // the golden vector is in graph form already
            }
            let vers = seg.versions.clone().unwrap();
            let built =
                segment_of(b.finish(), i.dim, i.metric, params, &vers, SumOrder::Scalar).unwrap();
            let want = fs::read(&f).unwrap();
            if built.to_image() == want {
                compared += 1;
            } else {
                let got = built.to_image();
                let first = got.iter().zip(&want).position(|(a, b)| a != b);
                let sec = first.and_then(|at| {
                    built
                        .info
                        .sections
                        .iter()
                        .find(|s| (s.offset..s.offset + s.length).contains(&(at as u64)))
                        .map(|s| s.id)
                });
                skipped.push(format!(
                    "{} metric {:?} n {} sq8 {} first diff {:?} section {:?}",
                    f.display(),
                    i.metric,
                    i.n,
                    i.sq8,
                    first,
                    sec
                ));
            }
        }
        assert!(compared >= 5, "compared {compared}");
        assert!(
            skipped.is_empty(),
            "not equal: {skipped:#?} (equal: {compared})"
        );
    }
}
