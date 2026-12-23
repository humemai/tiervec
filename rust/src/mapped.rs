//! The full-precision vectors of a segment (fp32, or the fp16 copy), on the heap or mapped from the segment file (`SealedVectors.OnHeap` and
//! `SealedVectors.Mapped` of the Java build, `vectorStorage MAPPED`, docs/SEGMENT-FORMAT.md, "Mapped vectors").
//!
//! A mapped segment reads its rows straight from the pages of the file, so a distance reads the mapping with no copy (the Java build copied a
//! row into an array first). The section has the alignment of the format (4096), so the rows are aligned for `f32` and for `u16`. The mapping is
//! read-only and the file is never written again: a tier writes a segment file once, under a name that no other file has, and removes it only
//! after the last view that reads the segment is gone (the file belongs to a [`crate::pending::PendingFile`], which is dropped after the
//! mapping). Something else that changes the file while it is mapped is outside what the library can guard against, as in the Java build: the
//! directory lock keeps other tiers out, and the checksum is read once, at the map.

use std::fs::File;
use std::path::Path;

use memmap2::{Mmap, MmapOptions};

use crate::error::Error;
use crate::rows::Rows;

/// what a load maps from the segment file instead of reading it into memory
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mapping {
    /// nothing: every section is on the heap
    Heap,
    /// `VEC` only: the compact layout of `vectorStorage AUTO`, which keeps the fp16 copy on the heap
    Fp32,
    /// `VEC` or `VEC16`: `vectorStorage MAPPED`
    Full,
}

/// the full-precision vectors of a segment: `rows * dim` elements
pub(crate) enum Vectors {
    Heap(Vec<f32>),
    Mapped(Map),
    /// the fp16 copy (`VEC16`): the half words as they lie in the file (`SealedVectors.Half` of Java). A row is widened when a distance reads it
    Half(HalfWords),
    /// no vectors in the segment: the host holds them (`VectorSource`, issue #577)
    External,
    /// no vectors in the segment, none anywhere: a row is decoded from the SQ8 codes of the segment, `base + delta * code` (`SealedVectors.Codes` of Java,
    /// footer flag bit 3, `GraphParams::sq8_only`). The codes are the segment's own and are counted with them
    Codes,
}

/// the half words of the fp16 copy, on the heap (in chunks, `rows.rs`) or mapped from the file (under `Mapping::Full` only)
pub(crate) enum HalfWords {
    Heap(Rows<u16>),
    Mapped(Map),
}

impl HalfWords {
    /// the `dim` half words of a row
    #[inline(always)]
    pub(crate) fn row(&self, row: usize, dim: usize) -> &[u16] {
        match self {
            HalfWords::Heap(v) => v.row(row),
            HalfWords::Mapped(m) => &m.as_u16()[row * dim..(row + 1) * dim],
        }
    }

    /// the number of rows of `dim` half words
    pub(crate) fn rows(&self, dim: usize) -> usize {
        match self {
            HalfWords::Heap(v) => v.rows(),
            HalfWords::Mapped(m) => m.as_u16().len() / dim,
        }
    }

    /// every row in one array
    #[cfg(test)]
    pub(crate) fn to_vec(&self, dim: usize) -> Vec<u16> {
        self.iter(dim).flatten().copied().collect()
    }

    /// every row, in order
    pub(crate) fn iter(&self, dim: usize) -> impl ExactSizeIterator<Item = &[u16]> + Clone {
        (0..self.rows(dim)).map(move |r| self.row(r, dim))
    }
}

/// one mapped section
pub(crate) struct Map {
    map: Mmap,
    /// the first byte of the section in the mapping
    start: usize,
    /// the number of bytes of the section
    len: usize,
}

impl Vectors {
    /// the fp32 elements, or none for the fp16 copy
    pub(crate) fn as_f32(&self) -> Option<&[f32]> {
        match self {
            Vectors::Heap(v) => Some(v),
            Vectors::Mapped(m) => Some(m.as_slice()),
            Vectors::Half(_) | Vectors::External | Vectors::Codes => None,
        }
    }

    pub(crate) fn is_mapped(&self) -> bool {
        matches!(
            self,
            Vectors::Mapped(_) | Vectors::Half(HalfWords::Mapped(_))
        )
    }

    /// the bytes of the array of a heap segment; a mapped segment owns none (its pages belong to the page cache)
    pub(crate) fn heap_bytes(&self) -> usize {
        match self {
            Vectors::Heap(v) => v.len() * 4,
            Vectors::Mapped(_)
            | Vectors::Half(HalfWords::Mapped(_))
            | Vectors::External
            | Vectors::Codes => 0,
            Vectors::Half(HalfWords::Heap(v)) => v.held_bytes(),
        }
    }
}

impl Map {
    /// Maps `count` elements of `width` bytes (4: the floats of `VEC`, 2: the half words of `VEC16`) at byte `offset` of an open file whose
    /// length is `file_length`. The caller has checked the section table of the file.
    pub(crate) fn new(
        file: &File,
        path: &Path,
        offset: u64,
        count: usize,
        width: usize,
        file_length: u64,
    ) -> Result<Map, Error> {
        debug_assert!(width == 2 || width == 4);
        let name = if width == 2 { "VEC16" } else { "VEC" };
        if !cfg!(target_endian = "little") {
            return Err(Error::Unsupported(
                "mapped vectors need a little-endian host (the file holds little-endian elements)"
                    .into(),
            ));
        }
        let bytes = count * width;
        let end = offset
            .checked_add(bytes as u64)
            .filter(|&e| e <= file_length)
            .ok_or_else(|| Error::corrupt(name, "the section is outside the file"))?;
        let on_disk = file.metadata().map_err(Error::io(path))?.len();
        if on_disk != file_length {
            return Err(Error::corrupt(
                name,
                format!("the file has {on_disk} bytes, was {file_length} when it was checked"),
            ));
        }
        // the mapping starts at a page: the offset of the section is a multiple of 4096 in the format, which is a multiple of the page of
        // every host that this crate targets, but a page of 16 KiB or more is handled by mapping from the page below
        let page = 16384u64;
        let from = offset / page * page;
        let start = (offset - from) as usize;
        let map = unsafe {
            // SAFETY: the file is only read through this mapping, a read-only map of a file that no code of this crate writes again (see the
            // module comment); the length is inside the file
            MmapOptions::new()
                .offset(from)
                .len(start + bytes)
                .map(file)
                .map_err(Error::io(path))?
        };
        debug_assert!(end - from <= map.len() as u64);
        // the alignment of an element of `width` bytes (f32 or u16)
        if !(map.as_ptr() as usize + start).is_multiple_of(width) {
            return Err(Error::corrupt(name, "the section is not aligned"));
        }
        Ok(Map {
            map,
            start,
            len: bytes,
        })
    }

    /// the bytes of the section as they lie in the file (for the CRC32C that a merge and `verify` compute)
    pub(crate) fn bytes(&self) -> &[u8] {
        // SAFETY: the same range as `as_slice`, read as bytes (a `u8` has no alignment and every bit pattern is valid)
        unsafe { std::slice::from_raw_parts(self.map.as_ptr().add(self.start), self.len) }
    }

    fn as_slice(&self) -> &[f32] {
        // SAFETY: `new` checked the length and the alignment (only a map of width 4 is a `Vectors::Mapped`), and the file holds f32 in the
        // order of this host (little-endian only); every bit pattern is a valid f32
        unsafe {
            std::slice::from_raw_parts(
                self.map.as_ptr().add(self.start) as *const f32,
                self.len / 4,
            )
        }
    }

    fn as_u16(&self) -> &[u16] {
        // SAFETY: as `as_slice`, for the half words of a map of width 2; every bit pattern is a valid u16
        unsafe {
            std::slice::from_raw_parts(
                self.map.as_ptr().add(self.start) as *const u16,
                self.len / 2,
            )
        }
    }
}
