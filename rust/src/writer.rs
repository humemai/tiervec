//! The writer of a segment file (`docs/SEGMENT-FORMAT.md`, "Segment file"): the bytes that Java's `SegmentWriter` wrote for the same graph.
//!
//! The bytes come in order, a chunk at a time: the header block, the sections each at a multiple of 4096, the footer with the checksum of
//! every section, and the locator last. A segment that a build made takes its arrays from the build as they are (`Segment::from_built`): no file
//! image is made to make it. A writer of the file (a host's database, a file of a directory) takes the bytes from the segment.

use crate::sync::Arc;
use std::path::Path;

use crate::build::Built;
use crate::config::GraphParams;
use crate::crc32c::{Crc32c, crc32c};
use crate::error::Error;
use crate::fs::{Fs, StdFs};
use crate::kernel::{Kernel, SumOrder};
use crate::mapped::{HalfWords, Vectors};
use crate::rabitq::records::OneBit;
use crate::rows::{Rows, Stored, UNMARKED_CHUNK_ROWS};
use crate::segment::{
    BYID, ENDIAN_PROBE, ENTRY_LEN, HEADER_BLOCK, HEADER_LEN, IDS, L0_EDGES, L0_OFF, LEVEL,
    LOCATOR_LEN, LOCATOR_MAGIC, MAGIC, MAJOR, MAJOR_CODES_ONLY, META_LEN, META_LEN_CHANGED, Metric,
    RABITQ_CENTROID, RABITQ_CODES, RABITQ_FACTORS, RabitqSeg, SQ8_CHUNK_ROWS, SQ8_CHUNKS,
    SQ8_CODES, SQ8_PARAMS, Segment, SegmentInfo, Sq8, UP_EDGES, UP_IDX, UP_OFF, VEC, VEC16, VERS,
    meta_len,
};
use crate::sq8mean::{MeanSum, quantize_about};
use crate::sync::Cell;

const ALIGN: u64 = 4096;

/// The most bytes that one segment file adds to its arrays: the header block, the padding before each of the 12 sections (below `ALIGN`
/// each), and the footer (its metadata, one entry per section) with the locator. A build that writes `n` files adds `n` of these.
pub(crate) const MAX_FILE_OVERHEAD: u64 =
    HEADER_BLOCK + 12 * ALIGN + META_LEN_CHANGED + 12 * ENTRY_LEN + LOCATOR_LEN;
const REQUIRED: u16 = 1;

/// the full-precision vectors that a file is written from
#[derive(Clone, Copy)]
pub(crate) enum StoredVectors<'a> {
    F32(&'a [f32]),
    /// the half words of the fp16 copy, written as they are
    Half(&'a HalfWords),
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
    /// the host's copies of the chunks of codes: write `SQ8_CHUNKS`, which lists them, in place of the codes (`Segment::emit_image_chunked`)
    pub(crate) chunked: Option<&'a [Stored]>,
    /// the RaBitQ codes of the rows (footer flag bits 4 to 7, minor version 3)
    pub(crate) rabitq: Option<&'a RabitqSeg>,
    pub(crate) entry_row: usize,
    pub(crate) max_level: usize,
    /// the vectors are the host's: no `VEC` and no `VEC16` (`vectors` is not written), footer flag bit 2, minor version 2
    pub(crate) external: bool,
    /// the measured effort of the footer (offset 60), 0 for none (`effort.rs`)
    pub(crate) effort: u32,
    /// the rows changed since the effort was measured (offset 64), 0 for none
    pub(crate) changed: u32,
}

pub(crate) fn metric_code(m: Metric) -> u8 {
    match m {
        Metric::Cosine => 0,
        Metric::Dot => 1,
        Metric::L2 => 2,
    }
}

/// The fp16 copy of `rows`, which are given back as it is filled: from the last block to the first, so that the pages of the copy (zeroed
/// pages that are not there until written) come in as the pages of the rows go out, and the two arrays are not held whole together.
fn halves_of(mut rows: Vec<f32>) -> Vec<u16> {
    let mut half = vec![0u16; rows.len()];
    let block = (rows.len() / 16).max(1 << 20);
    while !rows.is_empty() {
        let from = rows.len().saturating_sub(block);
        for (h, &x) in half[from..].iter_mut().zip(&rows[from..]) {
            *h = crate::segment::f32_to_f16(x);
        }
        rows.truncate(from);
        rows.shrink_to_fit();
    }
    half
}

/// the rows in increasing id order; the ids of a graph are distinct
pub(crate) fn rows_by_id(ids: &[i64]) -> Vec<u32> {
    let mut rows: Vec<u32> = (0..ids.len() as u32).collect();
    rows.sort_unstable_by_key(|&r| ids[r as usize]);
    rows
}

/// the most bytes of a section that are converted before they are passed on
const CHUNK: usize = 64 << 10;

/// The bytes of a file on their way to `sink`: the offset, the table of the sections, and the first error of the sink, after which nothing
/// more is passed to it.
struct Out<F, E> {
    sink: F,
    error: Option<E>,
    at: u64,
    crc: Crc32c,
    /// the converted elements that are passed on together
    buf: Vec<u8>,
    sections: Vec<(u16, u16, u32, u64, u64, u64, u32)>,
}

impl<E, F: FnMut(&[u8]) -> Result<(), E>> Out<F, E> {
    fn put(&mut self, bytes: &[u8]) {
        self.at += bytes.len() as u64;
        if self.error.is_none() {
            self.error = (self.sink)(bytes).err();
        }
    }

    /// bytes of the section that is being filled, which its checksum covers
    fn data(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(CHUNK) {
            self.crc.update(chunk);
            self.put(chunk);
        }
    }

    /// `values` as their little-endian bytes, a chunk at a time
    fn le<T: Copy, const W: usize>(&mut self, values: &[T], bytes: fn(T) -> [u8; W]) {
        for chunk in values.chunks(CHUNK / W) {
            let mut buf = std::mem::take(&mut self.buf);
            buf.clear();
            for &v in chunk {
                buf.extend_from_slice(&bytes(v));
            }
            self.data(&buf);
            self.buf = buf;
        }
    }

    /// `le` of the elements of `rows`, one row after another, passed on in the pieces of the same length that one array would give
    fn le_rows<'a, T: Copy + 'a, const W: usize>(
        &mut self,
        rows: impl Iterator<Item = &'a [T]>,
        bytes: fn(T) -> [u8; W],
    ) {
        let mut buf = std::mem::take(&mut self.buf);
        buf.clear();
        for mut row in rows {
            while !row.is_empty() {
                let take = ((CHUNK - buf.len()) / W).min(row.len());
                for &v in &row[..take] {
                    buf.extend_from_slice(&bytes(v));
                }
                row = &row[take..];
                if buf.len() == CHUNK {
                    self.data(&buf);
                    buf.clear();
                }
            }
        }
        if !buf.is_empty() {
            self.data(&buf);
        }
        self.buf = buf;
    }

    /// pads to the next aligned offset with zeros, which no checksum covers; then runs `fill`, and records the section
    fn section(
        &mut self,
        id: u16,
        flags: u16,
        width: u32,
        count: u64,
        fill: impl FnOnce(&mut Self),
    ) {
        let pad = self.at.next_multiple_of(ALIGN) - self.at;
        self.put(&[0; ALIGN as usize][..pad as usize]);
        let start = self.at;
        self.crc = Crc32c::new();
        fill(self);
        self.sections.push((
            id,
            flags,
            width,
            count,
            start,
            self.at - start,
            self.crc.value(),
        ));
    }
}

/// an element of the fp16 copy: the little-endian bits of the nearest fp16
fn half_to_le(x: f32) -> [u8; 2] {
    crate::segment::f32_to_f16(x).to_le_bytes()
}

/// at least the length of the file of these parts, so that an image is allocated once
fn capacity(p: &Parts<'_>) -> usize {
    let (n, dim) = (p.ids.len(), p.dim);
    let vectors = match p.external || p.params.sq8_only {
        true => 0,
        false => n * dim * if p.params.fp16 { 2 } else { 4 },
    };
    let links = p.off0.len() + p.edges0.len() + p.up_idx.len() + p.up_off.len() + p.up_edges.len();
    let sq8 = p.sq8.map_or(0, |q| n * dim + 4 * (3 * n + q.mean.len()));
    let rabitq = p.rabitq.map_or(0, |r| {
        r.codes.code_bytes().len() + 4 * (5 * r.codes.len() + r.rq.centroid().len())
    });
    MAX_FILE_OVERHEAD as usize + 21 * n + vectors + 4 * links + sq8 + rabitq
}

/// The bytes of the segment file of these parts.
pub(crate) fn image(p: &Parts<'_>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(capacity(p));
    let Ok(_) = emit(p, |chunk| {
        bytes.extend_from_slice(chunk);
        Ok::<(), std::convert::Infallible>(())
    });
    bytes
}

/// What of a file says what is in it: the header block at its start, the footer with the locator at its end, and its length.
pub(crate) struct Frame {
    pub(crate) head: Vec<u8>,
    pub(crate) tail: Vec<u8>,
    pub(crate) len: u64,
}

/// the codes of a chunk as the bytes that a host stores and a checksum covers
#[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // the SQLite adapter
pub(crate) fn code_bytes(codes: &[i8]) -> &[u8] {
    // SAFETY: `i8` and `u8` have the same size and alignment, and every bit pattern is a value of both
    unsafe { std::slice::from_raw_parts(codes.as_ptr().cast(), codes.len()) }
}

/// The slot of each of the `n` rows in the host's copies of the chunks, from the slots in memory; empty when row `r` is in slot `r`.
fn places_in_copies(slot: &[u32], n: usize, copies: &[Stored], per: usize) -> Vec<u32> {
    let places: Vec<Option<Vec<u32>>> = copies.iter().map(Stored::places).collect();
    if slot.is_empty() && places.iter().all(Option::is_none) {
        return Vec::new();
    }
    let out: Vec<u32> = (0..n)
        .map(|r| {
            let s = slot.get(r).map_or(r, |&s| s as usize);
            let (chunk, at) = (s / per, s % per);
            let at = places[chunk].as_ref().map_or(at, |p| p[at] as usize);
            (chunk * per + at) as u32
        })
        .collect();
    if out.iter().enumerate().all(|(r, &s)| r == s as usize) {
        return Vec::new();
    }
    out
}

/// Passes the bytes of the segment file of these parts to `sink`, in order, in chunks of at most `CHUNK` bytes. The error is the first one of
/// the sink.
pub(crate) fn emit<E>(p: &Parts<'_>, sink: impl FnMut(&[u8]) -> Result<(), E>) -> Result<Frame, E> {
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

    let mut img = Out {
        sink,
        error: None,
        at: 0,
        crc: Crc32c::new(),
        buf: Vec::with_capacity(CHUNK),
        sections: Vec::new(),
    };
    img.put(&head);
    let (n64, dim64) = (n as u64, p.dim as u64);
    img.section(IDS, REQUIRED, 8, n64, |o| o.le(p.ids, i64::to_le_bytes));
    if let Some(v) = p.vers {
        img.section(VERS, 0, 8, n64, |o| o.le(v, i64::to_le_bytes));
    }
    img.section(BYID, REQUIRED, 4, n64, |o| o.le(p.by_id, u32::to_le_bytes));
    if p.external || p.params.sq8_only {
        // the host holds the vectors (external), or nobody does (codes only): this segment has links and codes only
    } else if p.params.fp16 {
        img.section(VEC16, REQUIRED, 2, n64 * dim64, |o| match p.vectors {
            StoredVectors::F32(v) => o.le(v, half_to_le),
            StoredVectors::Half(h) => o.le_rows(h.iter(p.dim), u16::to_le_bytes),
        });
    } else {
        img.section(VEC, REQUIRED, 4, n64 * dim64, |o| match p.vectors {
            StoredVectors::F32(v) => o.le(v, f32::to_le_bytes),
            StoredVectors::Half(h) => o.le_rows(h.iter(p.dim), |w| {
                crate::segment::f16_to_f32(w).to_le_bytes()
            }),
        });
    }
    img.section(LEVEL, REQUIRED, 1, n64, |o| o.data(p.level));
    img.section(L0_OFF, REQUIRED, 4, n64 + 1, |o| {
        o.le(p.off0, u32::to_le_bytes)
    });
    img.section(L0_EDGES, REQUIRED, 4, p.edges0.len() as u64, |o| {
        o.le(p.edges0, u32::to_le_bytes)
    });
    img.section(UP_IDX, REQUIRED, 4, n64, |o| {
        o.le(p.up_idx, i32::to_le_bytes)
    });
    img.section(UP_OFF, REQUIRED, 4, p.up_off.len() as u64, |o| {
        o.le(p.up_off, u32::to_le_bytes)
    });
    img.section(UP_EDGES, REQUIRED, 4, p.up_edges.len() as u64, |o| {
        o.le(p.up_edges, u32::to_le_bytes)
    });
    if let Some(q) = p.sq8 {
        if let Some(copies) = p.chunked {
            // the host keeps the chunks of codes: here are the rows and the checksum of each copy, and where each row lies in them
            let mut list = vec![copies.len() as u32];
            for c in copies {
                list.extend([c.rows, c.crc]);
            }
            let per = q.codes.chunk_rows();
            list.extend(places_in_copies(q.codes.slots(), n, copies, per));
            img.section(SQ8_CHUNKS, REQUIRED, 4, list.len() as u64, |o| {
                o.le(&list, u32::to_le_bytes)
            });
            // an image of chunks of 16,384 rows says nothing, so that it holds the bytes that it held before the size could differ
            if per != UNMARKED_CHUNK_ROWS {
                img.section(SQ8_CHUNK_ROWS, REQUIRED, 4, 1, |o| {
                    o.le(&[per as u32], u32::to_le_bytes)
                });
            }
        } else {
            img.section(SQ8_CODES, 0, 1, n64 * dim64, |o| {
                o.le_rows(q.codes.iter(), |c| [c as u8])
            });
        }
        img.section(SQ8_PARAMS, 0, 4, 3 * n64, |o| {
            o.le(&q.base, f32::to_le_bytes);
            o.le(&q.delta, f32::to_le_bytes);
            o.le(&q.norm, f32::to_le_bytes);
        });
        if !q.mean.is_empty() {
            img.section(crate::segment::SQ8_MEAN, REQUIRED, 4, dim64, |o| {
                o.le(&q.mean, f32::to_le_bytes)
            });
        }
    }

    if let Some(r) = p.rabitq {
        let codes = r.codes.code_bytes();
        img.section(RABITQ_CODES, REQUIRED, 1, codes.len() as u64, |o| {
            o.data(codes)
        });
        let factors = r.codes.factors();
        img.section(RABITQ_FACTORS, REQUIRED, 4, factors.len() as u64, |o| {
            o.le(&factors, f32::to_le_bytes)
        });
        let centroid = r.rq.centroid();
        img.section(RABITQ_CENTROID, REQUIRED, 4, centroid.len() as u64, |o| {
            o.le(centroid, f32::to_le_bytes)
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
    let meta = meta_len(p.changed);
    footer.extend_from_slice(&(meta as u32).to_le_bytes());
    footer.extend_from_slice(&p.effort.to_le_bytes());
    if p.changed != 0 {
        footer.extend_from_slice(&u64::from(p.changed).to_le_bytes());
    }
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
    let footer_off = img.at;
    let footer_crc = crc32c(&footer);
    let file_len = footer_off + footer.len() as u64 + LOCATOR_LEN;
    let footer_len = footer.len() as u32;
    let mut tail = footer;
    tail.extend_from_slice(LOCATOR_MAGIC);
    tail.extend_from_slice(&footer_off.to_le_bytes());
    tail.extend_from_slice(&footer_len.to_le_bytes());
    tail.extend_from_slice(&footer_crc.to_le_bytes());
    tail.extend_from_slice(&file_len.to_le_bytes());
    img.put(&tail);
    debug_assert_eq!(img.at, file_len);
    match img.error {
        Some(e) => Err(e),
        None => Ok(Frame {
            head,
            tail,
            len: file_len,
        }),
    }
}

/// the segment that a build made, with the version of each row, as the build of a tier makes it
#[cfg(test)]
pub(crate) fn segment_of(
    built: Built,
    dim: usize,
    metric: Metric,
    params: GraphParams,
    vers: &[i64],
    order: SumOrder,
) -> Result<Segment, Error> {
    Segment::from_built(built, dim, metric, params, vers, false, order)
}

/// The image made straight from the arrays of a build, with the vectors left out when `external` (they stay in the host, issue #577): the
/// reference that the tests compare the bytes of a `Segment::from_built` with.
#[cfg(test)]
pub(crate) fn built_image_with(
    mut built: Built,
    dim: usize,
    metric: Metric,
    params: GraphParams,
    vers: &[i64],
    external: bool,
) -> Vec<u8> {
    if external {
        built.vectors = Vec::new();
    }
    let by_id = rows_by_id(&built.ids);
    // a packed build (issue #642) holds its rows as the fp16 copy alone
    let packed = built.vectors.is_empty() && built.half.rows(dim) > 0;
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
        chunked: None,
        rabitq: rabitq.as_ref(),
        entry_row: built.entry_row,
        max_level: built.max_level,
        external,
        effort: 0,
        changed: 0,
    })
}

/// an fp16 copy of no row
fn no_halves(dim: usize) -> HalfWords {
    HalfWords::Heap(Rows::new(dim))
}

impl RabitqSeg {
    /// `make` for the rows of an fp16 copy, which gives the codes of the widened rows without an array of them
    fn make_half(
        half: &HalfWords,
        dim: usize,
        bits: u8,
        metric: Metric,
    ) -> Result<RabitqSeg, Error> {
        let (rq, codes) = crate::rabitq::Rabitq::encode_half_rows(
            half.iter(dim),
            dim,
            usize::from(bits),
            metric,
            crate::segment::RABITQ_SEED,
        )?;
        Ok(RabitqSeg { rq, codes })
    }
}

impl Segment {
    /// The segment of a build, with the version of each row: the arrays of the build are the arrays of the segment (only fp32 rows that are
    /// kept as fp16 are converted), and no file image is made. It is the segment that a reader of its file would make; `external` leaves the
    /// rows out (they stay in the host, issue #577).
    pub(crate) fn from_built(
        built: Built,
        dim: usize,
        metric: Metric,
        params: GraphParams,
        vers: &[i64],
        external: bool,
        order: SumOrder,
    ) -> Result<Segment, Error> {
        let Built {
            mut ids,
            mut vectors,
            mut half,
            mut level,
            mut off0,
            mut edges0,
            mut up_idx,
            mut up_off,
            mut up_edges,
            mut sq8,
            entry_row,
            max_level,
            one_bit,
        } = built;
        if external {
            vectors = Vec::new();
        }
        // a packed build (issue #642) holds its rows as the fp16 copy alone
        let packed = vectors.is_empty() && half.rows(dim) > 0;
        let rabitq = (params.rabitq_bits != 0 && !external)
            .then(|| {
                // a dimension of 1 has no RaBitQ code (the quantizer refuses it): the segment then walks on its vectors
                if packed {
                    RabitqSeg::make_half(&half, dim, params.rabitq_bits, metric).ok()
                } else {
                    RabitqSeg::make(&vectors, dim, params.rabitq_bits, metric).ok()
                }
            })
            .flatten();
        // the rows in the form that the segment holds them
        if external || params.sq8_only {
            vectors = Vec::new();
            half = no_halves(dim);
        } else if params.fp16 {
            if !packed {
                half =
                    HalfWords::Heap(Rows::from_vec(dim, halves_of(std::mem::take(&mut vectors))));
            }
            vectors = Vec::new();
        } else if packed {
            vectors = half
                .iter(dim)
                .flatten()
                .map(|&w| crate::segment::f16_to_f32(w))
                .collect();
            half = no_halves(dim);
        } else {
            half = no_halves(dim);
        }
        // the arrays of a build may have room to spare, which a segment would hold for its whole life
        ids.shrink_to_fit();
        vectors.shrink_to_fit();
        if let HalfWords::Heap(h) = &mut half {
            h.shrink_to_fit();
        }
        level.shrink_to_fit();
        off0.shrink_to_fit();
        edges0.shrink_to_fit();
        up_idx.shrink_to_fit();
        up_off.shrink_to_fit();
        up_edges.shrink_to_fit();
        if let Some(q) = &mut sq8 {
            q.codes.shrink_to_fit();
            q.base.shrink_to_fit();
            q.delta.shrink_to_fit();
            q.norm.shrink_to_fit();
        }
        let by_id = rows_by_id(&ids);
        // what the header and the footer of the file say is read by the reader of files, from those two alone
        let Ok(frame) = emit(
            &Parts {
                dim,
                metric,
                params,
                ids: &ids,
                vers: Some(vers),
                by_id: &by_id,
                vectors: if params.fp16 {
                    StoredVectors::Half(&half)
                } else {
                    StoredVectors::F32(&vectors)
                },
                level: &level,
                off0: &off0,
                edges0: &edges0,
                up_idx: &up_idx,
                up_off: &up_off,
                up_edges: &up_edges,
                sq8: sq8.as_ref(),
                chunked: None,
                rabitq: rabitq.as_ref(),
                entry_row,
                max_level,
                external,
                effort: 0,
                changed: 0,
            },
            |_| Ok::<(), std::convert::Infallible>(()),
        );
        let info = SegmentInfo::of_frame(frame, Path::new("<built segment>"))?;
        let vectors = if external {
            Vectors::External
        } else if params.sq8_only {
            Vectors::Codes
        } else if params.fp16 {
            Vectors::Half(half)
        } else {
            Vectors::Heap(vectors)
        };
        // the 1-bit records, when the caller asked for them (issue #803): before the segment is measured or published
        let one_bit = one_bit
            .zip(sq8.as_ref().filter(|_| params.sq8_only))
            .and_then(|(plan, q)| OneBit::make(q, dim, metric, plan, &|| false));
        Ok(Segment {
            info,
            kernel: Kernel::of(order),
            ids,
            versions: Some(vers.to_vec()),
            by_id,
            vectors,
            level,
            off0,
            edges0,
            up_idx,
            up_off,
            up_edges,
            sq8,
            rabitq,
            one_bit: Cell::new(Arc::new(one_bit.map(Arc::new))),
            dropped_code_bytes: 0,
        })
    }

    /// Passes the bytes of the file of this segment to `sink`, in order and a chunk at a time, so that a writer holds no image (`emit`).
    pub(crate) fn emit_image<E>(&self, sink: impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        emit(&self.parts(self.sq8.as_ref(), self.info.sq8), sink).map(|_| ())
    }

    /// Writes the file of this segment through `fs`, a piece of [`PIECE`] bytes at a time, so that no writer holds the image of a whole
    /// segment beside the segment (about as large as the segment itself). With `fresh` semantics: the name must be free, and a file that could
    /// not be written completely is removed. Not flushed.
    pub(crate) fn write_through(&self, fs: &dyn Fs, path: &Path) -> std::io::Result<()> {
        const PIECE: usize = 1 << 20;
        let mut piece = Vec::new();
        let mut at = 0u64; // the bytes of the file that are written; 0 until the file is there
        let mut flush = |piece: &mut Vec<u8>| -> std::io::Result<()> {
            if at == 0 {
                fs.write_file(path, piece, true)?;
            } else {
                fs.write_at(path, at, piece)?;
            }
            at += piece.len() as u64;
            piece.clear();
            Ok(())
        };
        let done = self
            .emit_image(|chunk| {
                piece.extend_from_slice(chunk);
                if piece.len() < PIECE {
                    return Ok(());
                }
                flush(&mut piece)
            })
            .and_then(|()| flush(&mut piece));
        if done.is_err() && at > 0 {
            let _ = fs.remove(path);
        }
        done
    }

    /// `emit_image` for a host that keeps the chunks of the SQ8 codes on their own (`Sq8::codes`): the image lists them and holds no code.
    /// `copies` are those of the chunks, in their order, with which the rows of the image are read back.
    /// A segment with no SQ8 codes gives the image of `emit_image`. Such an image is read by `from_hosted_image` alone.
    #[cfg(feature = "sqlite")]
    pub(crate) fn emit_image_chunked<E>(
        &self,
        copies: &[Stored],
        sink: impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut parts = self.parts(self.sq8.as_ref(), self.info.sq8);
        parts.chunked = Some(copies);
        emit(&parts, sink).map(|_| ())
    }

    /// The bytes of the file of this segment.
    #[cfg(test)]
    pub(crate) fn to_image(&self) -> Vec<u8> {
        self.to_image_with(self.sq8.as_ref(), self.info.sq8)
    }

    /// The SQ8 codes that a build with `graph.sq8` makes for the rows of this segment (`GraphIndex.quantize` over the stored vectors).
    /// `centered` takes them about the mean of the rows, as `graph.sq8Centered` does.
    pub(crate) fn quantized(&self, centered: bool) -> crate::segment::Sq8 {
        let (n, dim) = (self.info.n, self.info.dim);
        let mut q = crate::segment::Sq8 {
            codes: Rows::new(dim),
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
                q.codes.push_zeroed(),
            );
            q.base.push(b);
            q.delta.push(d);
            q.norm.push(nn);
        }
        q.codes.shrink_to_fit(); // the last chunk has room to spare, which `held_bytes` would not count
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
        image(&self.parts(sq8, flag))
    }

    /// what the file of this segment holds, with the codes `sq8`; `flag` is the footer's SQ8 flag
    fn parts<'a>(&'a self, sq8: Option<&'a crate::segment::Sq8>, flag: bool) -> Parts<'a> {
        let i = &self.info;
        Parts {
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
                sq8_centered: Some(sq8.is_some_and(|q| !q.mean.is_empty())),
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
            chunked: None,
            rabitq: self.rabitq.as_ref(),
            entry_row: i.entry_row,
            max_level: i.max_level,
            external: i.external,
            effort: i.measured_effort,
            changed: i.changed_since_measured,
        }
    }

    /// Writes this segment as a new file (`SegmentWriter.write`): the name must be free, the bytes are flushed to disk before the call returns,
    /// and a file that could not be written completely is removed. The bytes are those that Java writes for the same graph.
    pub fn write(&self, path: impl AsRef<Path>) -> Result<SegmentInfo, Error> {
        let path = path.as_ref();
        self.write_through(&StdFs, path).map_err(Error::io(path))?;
        if let Err(e) = StdFs.sync_file(path) {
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
    use crate::build::{GraphBuilder, Pace};
    use std::fs;
    use std::path::PathBuf;

    /// The segment that a build's arrays make (`from_built`) writes the bytes that the arrays themselves make (`built_image_with`, which is
    /// what a segment was read from before), and is the segment that a reader makes of those bytes: every layout, built on fp32 rows and, where
    /// the layout allows it, from the codes.
    #[test]
    fn a_segment_from_a_build_writes_the_bytes_of_the_build() {
        const DIM: usize = 24;
        const N: usize = 300;
        let base = {
            let mut p = crate::config::Config::defaults().graph;
            p.m = 8;
            p.ef_construction = 60;
            p
        };
        let layout = |fp16: bool, sq8: bool, only: bool, centered: bool, rabitq: u8| {
            let mut p = base;
            (p.fp16, p.sq8, p.sq8_only, p.sq8_centered, p.rabitq_bits) =
                (fp16, sq8, only, Some(centered), rabitq);
            p
        };
        let layouts = [
            ("fp32", layout(false, false, false, false, 0), false),
            ("fp16", layout(true, false, false, false, 0), false),
            ("sq8", layout(false, true, false, false, 0), false),
            ("sq8 fp16", layout(true, true, false, false, 0), false),
            (
                "sq8 fp16 centered",
                layout(true, true, false, true, 0),
                false,
            ),
            ("sq8Only", layout(false, true, true, false, 0), false),
            (
                "sq8Only centered",
                layout(false, true, true, true, 0),
                false,
            ),
            ("rabitq4", layout(false, false, false, false, 4), false),
            ("rabitq4 fp16", layout(true, false, false, false, 4), false),
            ("external", layout(false, true, false, false, 0), true),
        ];
        let ids: Vec<i64> = (0..N as i64).map(|i| (i * 7919) % 1009).collect();
        let vers: Vec<i64> = (0..N as i64).map(|i| 5 + i % 11).collect();
        let rows: Vec<f32> = (0..N * DIM)
            .map(|i| ((i * 2_654_435_761 % 1_000_003) as f32 / 1_000_003.0) - 0.5)
            .collect();
        for (name, p, external) in layouts {
            // on fp32 rows, and as the tier builds it from the codes, which keeps no fp32 row (where the layout allows that)
            let packed = crate::build::packed_params(&p).filter(|_| !external);
            for (k, build) in [Some(p), packed].into_iter().flatten().enumerate() {
                let built = || {
                    let kernel = Kernel::of(SumOrder::Scalar);
                    let mut b = if k == 0 {
                        GraphBuilder::new(DIM, Metric::Cosine, kernel, &build).unwrap()
                    } else {
                        GraphBuilder::new_packed(DIM, Metric::Cosine, kernel, &build).unwrap()
                    };
                    let row = |i: usize| (ids[i], &rows[i * DIM..(i + 1) * DIM]);
                    b.add_many(N, &row, false, 1, &mut Pace::new(), &|_, _| Ok(()))
                        .unwrap();
                    let mut built = b.finish();
                    assert!(k == 0 || built.vectors.is_empty());
                    // as a tier does: the temporary codes of a build for a RaBitQ index are dropped
                    if !p.sq8 {
                        built.sq8 = None;
                    }
                    built
                };
                let what = format!("{name}, build {k}");
                let want = built_image_with(built(), DIM, Metric::Cosine, p, &vers, external);
                let seg = Segment::from_built(
                    built(),
                    DIM,
                    Metric::Cosine,
                    p,
                    &vers,
                    external,
                    SumOrder::Scalar,
                )
                .unwrap();
                assert!(seg.to_image() == want, "{what}: the bytes differ");
                let mut chunks = Vec::new();
                seg.emit_image(|c| {
                    assert!(c.len() <= CHUNK, "{what}");
                    chunks.extend_from_slice(c);
                    Ok::<(), ()>(())
                })
                .unwrap();
                assert!(chunks == want, "{what}: the chunks differ");
                let read =
                    Segment::from_image_ref(&want, Path::new("<read>"), SumOrder::Scalar, external)
                        .unwrap();
                assert_eq!(
                    format!("{:?}", seg.info()),
                    format!("{:?}", read.info()),
                    "{what}"
                );
                assert_eq!(seg.heap_bytes(), read.heap_bytes(), "{what}");
                assert!(read.to_image() == want, "{what}: read back");
            }
        }
    }

    /// more than one block, and a last one that is not full
    #[test]
    fn halves_are_those_of_every_row() {
        let rows: Vec<f32> = (0..(1 << 20) * 2 + 77)
            .map(|i| (i % 4093) as f32 / 977.0 - 2.0)
            .collect();
        let want: Vec<u16> = rows
            .iter()
            .map(|&x| crate::segment::f32_to_f16(x))
            .collect();
        assert!(halves_of(rows) == want);
    }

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
                sq8_centered: Some(false),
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
