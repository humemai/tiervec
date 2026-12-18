//! The fp32 vectors of a segment, on the heap or mapped from the segment file (`SealedVectors.OnHeap` and `SealedVectors.Mapped` of the Java
//! build, `vectorStorage MAPPED`, docs/SEGMENT-FORMAT.md, "Mapped vectors").
//!
//! A mapped segment reads its rows straight from the pages of the file, so a distance reads the mapping with no copy (Java copies a row into
//! an array first). The section has the alignment of the format (4096), so the rows are aligned for `f32`. The mapping is read-only and the
//! file is never written again: a tier writes a segment file once, under a name that no other file has, and removes it only after the last
//! view that reads the segment is gone (the file belongs to a [`crate::pending::PendingFile`], which is dropped after the mapping). Something else that
//! changes the file while it is mapped is outside what the library can guard against, as in Java: the directory lock keeps other tiers out, and
//! the checksum is read once, at the map.

use std::fs::File;
use std::path::Path;

use memmap2::{Mmap, MmapOptions};

use crate::error::Error;

/// the fp32 vectors of a segment: `rows * dim` floats
pub(crate) enum Vectors {
    Heap(Vec<f32>),
    Mapped(Map),
    /// the fp16 copy (`VEC16`): the half words as they lie in the file, on the heap, never mapped (`SealedVectors.Half` of Java). A row is
    /// widened when a distance reads it
    Half(Vec<u16>),
    /// no vectors in the segment: the host holds them (`VectorSource`, issue #577)
    External,
    /// no vectors in the segment, none anywhere: a row is decoded from the SQ8 codes of the segment, `base + delta * code` (`SealedVectors.Codes` of Java,
    /// footer flag bit 3, `GraphParams::sq8_only`). The codes are the segment's own and are counted with them
    Codes,
}

pub(crate) struct Map {
    map: Mmap,
    /// the first byte of the section in the mapping
    start: usize,
    /// the number of floats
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
        matches!(self, Vectors::Mapped(_))
    }

    /// the bytes of the array of a heap segment; a mapped segment owns none (its pages belong to the page cache)
    pub(crate) fn heap_bytes(&self) -> usize {
        match self {
            Vectors::Heap(v) => v.len() * 4,
            Vectors::Mapped(_) | Vectors::External | Vectors::Codes => 0,
            Vectors::Half(v) => v.len() * 2,
        }
    }
}

impl Map {
    /// Maps `count` floats at byte `offset` of an open file whose length is `file_length`. The caller has checked the CRC32C of the section.
    pub(crate) fn new(
        file: &File,
        path: &Path,
        offset: u64,
        count: usize,
        file_length: u64,
    ) -> Result<Map, Error> {
        if !cfg!(target_endian = "little") {
            return Err(Error::Unsupported(
                "mapped vectors need a little-endian host (the file holds little-endian floats)"
                    .into(),
            ));
        }
        let bytes = count * 4;
        let end = offset
            .checked_add(bytes as u64)
            .filter(|&e| e <= file_length)
            .ok_or_else(|| Error::corrupt("VEC", "the section is outside the file"))?;
        let on_disk = file.metadata().map_err(Error::io(path))?.len();
        if on_disk != file_length {
            return Err(Error::corrupt(
                "VEC",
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
        if !(map.as_ptr() as usize + start).is_multiple_of(std::mem::align_of::<f32>()) {
            return Err(Error::corrupt("VEC", "the section is not aligned for f32"));
        }
        Ok(Map {
            map,
            start,
            len: count,
        })
    }

    /// the bytes of the section as they lie in the file (for the CRC32C that a merge and `verify` compute)
    pub(crate) fn bytes(&self) -> &[u8] {
        // SAFETY: the same range as `as_slice`, read as bytes (a `u8` has no alignment and every bit pattern is valid)
        unsafe { std::slice::from_raw_parts(self.map.as_ptr().add(self.start), self.len * 4) }
    }

    fn as_slice(&self) -> &[f32] {
        // SAFETY: `new` checked the length and the alignment, and the file holds f32 in the order of this host (little-endian only); every
        // bit pattern is a valid f32
        unsafe {
            std::slice::from_raw_parts(self.map.as_ptr().add(self.start) as *const f32, self.len)
        }
    }
}
