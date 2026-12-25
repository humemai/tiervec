//! The reader of a segment file (`docs/SEGMENT-FORMAT.md`). Every section is checksummed and copied to the heap, except the vectors that a load maps.
//!
//! The checks are those of the Java `SegmentReader`, and a few more on the row numbers inside the graph sections: the Java reader would throw
//! out of a search on a row number that is out of range, and this reader refuses the file instead, so that a search cannot panic.

use crate::sync::Arc;
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::OnceLock;

use crate::crc32c::{Crc32c, crc32c};
use crate::error::Error;
use crate::graph::{self, Hit, Scratch, SearchParams};
use crate::kernel::{Kernel, SumOrder};
use crate::mapped::{HalfWords, Map, Mapping, Vectors};
use crate::quantkernel::{QuantKernel, Widen};
use crate::rabitq::records::OneBit;
use crate::rows::{CHUNK_ROWS, ChunkTag, GROW_CHUNK_ROWS, Rows, Stored};
use crate::sync::Cell;

pub(crate) const MAGIC: &[u8; 8] = b"TVSEG001";
pub(crate) const LOCATOR_MAGIC: &[u8; 8] = b"TVSEGEND";
pub(crate) const MAJOR: u16 = 1;
/// the major version of a codes-only segment (footer flag bit 3, issue #562): a new major, so that a release that does not know the mode stops on
/// the file as unsupported and never falls back to an older generation
pub(crate) const MAJOR_CODES_ONLY: u16 = 2;
pub(crate) const HEADER_BLOCK: u64 = 4096;
pub(crate) const HEADER_LEN: u32 = 52;
pub(crate) const LOCATOR_LEN: u64 = 32;
pub(crate) const ENDIAN_PROBE: u32 = 0x0102_0304;
pub(crate) const META_LEN: u64 = 64;
/// The metadata of a footer that holds `changed_since_measured` (offset 64, then 4 bytes of zero): written only when that number is not 0.
pub(crate) const META_LEN_CHANGED: u64 = 72;

/// the length of the metadata of a footer whose count of changed rows is `changed`
pub(crate) fn meta_len(changed: u32) -> u64 {
    if changed == 0 {
        META_LEN
    } else {
        META_LEN_CHANGED
    }
}
pub(crate) const ENTRY_LEN: u64 = 40;
const MAX_FOOTER: u64 = 1 << 20;
const MAX_ELEMENTS: u64 = i32::MAX as u64 - 8;

pub(crate) const IDS: u16 = 1;
pub(crate) const VERS: u16 = 2;
pub(crate) const BYID: u16 = 3;
pub(crate) const VEC: u16 = 4;
pub(crate) const LEVEL: u16 = 5;
pub(crate) const L0_OFF: u16 = 6;
pub(crate) const L0_EDGES: u16 = 7;
pub(crate) const UP_IDX: u16 = 8;
pub(crate) const UP_OFF: u16 = 9;
pub(crate) const UP_EDGES: u16 = 10;
pub(crate) const SQ8_CODES: u16 = 11;
pub(crate) const SQ8_PARAMS: u16 = 12;
/// the fp16 copy of the vectors: instead of `VEC`, never beside it (docs/SEGMENT-FORMAT.md, "The fp16 copy")
pub(crate) const VEC16: u16 = 13;
/// the RaBitQ codes of the rows (`n * code_bytes` bytes), their factors (5 floats a row) and the centroid (`dim` floats): the three come
/// together, are required (an older reader refuses the file), and are described by footer flag bits 4 to 7 (docs/SEGMENT-FORMAT.md, "RaBitQ codes")
pub(crate) const RABITQ_CODES: u16 = 14;
pub(crate) const RABITQ_FACTORS: u16 = 15;
pub(crate) const RABITQ_CENTROID: u16 = 16;
/// the mean vector that the SQ8 codes are taken about (`dim` floats, `graph.sq8Centered`, issue #779): required, because a reader that ignored
/// it would decode other rows (docs/SEGMENT-FORMAT.md, "Centered SQ8 codes")
pub(crate) const SQ8_MEAN: u16 = 17;
/// instead of `SQ8_CODES`, in an image that a host keeps in its own storage (the SQLite adapter): the chunks of codes that the host holds beside
/// the image (docs/SEGMENT-FORMAT.md, "Codes in chunks"). Required, so that a reader that does not know it refuses the image.
pub(crate) const SQ8_CHUNKS: u16 = 18;
/// beside `SQ8_CHUNKS`, the rows of a full chunk (one value), written when they are not `CHUNK_ROWS`: the chunks of a graph that grows hold
/// `GROW_CHUNK_ROWS` (docs/SEGMENT-FORMAT.md, "Codes in chunks"). Required, so that a reader that does not know it refuses the image.
pub(crate) const SQ8_CHUNK_ROWS: u16 = 19;
/// the seed of the rotation of the RaBitQ codes of a segment; fixed, so a file need not record it
pub(crate) const RABITQ_SEED: u64 = 0x5242_5154_0001;
const REQUIRED: [u16; 9] = [
    IDS, BYID, VEC, LEVEL, L0_OFF, L0_EDGES, UP_IDX, UP_OFF, UP_EDGES,
];

fn section_name(id: u16) -> String {
    const NAMES: [&str; 19] = [
        "IDS",
        "VERS",
        "BYID",
        "VEC",
        "LEVEL",
        "L0_OFF",
        "L0_EDGES",
        "UP_IDX",
        "UP_OFF",
        "UP_EDGES",
        "SQ8_CODES",
        "SQ8_PARAMS",
        "VEC16",
        "RABITQ_CODES",
        "RABITQ_FACTORS",
        "RABITQ_CENTROID",
        "SQ8_MEAN",
        "SQ8_CHUNKS",
        "SQ8_CHUNK_ROWS",
    ];
    match NAMES.get(usize::from(id).wrapping_sub(1)) {
        Some(name) => (*name).to_string(),
        None => format!("UNKNOWN_{id}"),
    }
}

/// The element width of a known section.
fn width_of(id: u16) -> Option<u32> {
    match id {
        IDS | VERS => Some(8),
        BYID | VEC | L0_OFF | L0_EDGES | UP_IDX | UP_OFF | UP_EDGES | SQ8_PARAMS
        | RABITQ_FACTORS | RABITQ_CENTROID | SQ8_MEAN | SQ8_CHUNKS | SQ8_CHUNK_ROWS => Some(4),
        LEVEL | SQ8_CODES | RABITQ_CODES => Some(1),
        VEC16 => Some(2),
        _ => None,
    }
}

/// The fp16 value (the bits of an IEEE 754 binary16) nearest to `x`, ties to even: what `Float.floatToFloat16` of Java gives for a finite value
/// (a value of 65,520 or more in magnitude is infinite). A NaN keeps its sign and becomes a quiet NaN.
pub(crate) fn f32_to_f16(x: f32) -> u16 {
    let b = x.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let abs = b & 0x7fff_ffff;
    if abs > 0x7f80_0000 {
        return sign | 0x7e00;
    }
    if abs >= 0x477f_f000 {
        return sign | 0x7c00; // 65,504 and half of a unit in its last place is the first infinity
    }
    if abs <= 0x3300_0000 {
        return sign; // half of the smallest subnormal, and below
    }
    if abs < 0x3880_0000 {
        // a subnormal: the 24 bits of the significand, shifted to units of 2^-24, rounded to even
        let m = (abs & 0x007f_ffff) | 0x0080_0000;
        let shift = 126 - (abs >> 23);
        let rest = m & ((1u32 << shift) - 1);
        let half = 1u32 << (shift - 1);
        let mut v = m >> shift;
        if rest > half || (rest == half && v & 1 == 1) {
            v += 1; // 1024 is the smallest normal value
        }
        return sign | v as u16;
    }
    let man = abs & 0x007f_ffff;
    let base = (((abs >> 23) - 112) << 10) | (man >> 13);
    let rest = man & 0x1fff;
    let v = if rest > 0x1000 || (rest == 0x1000 && base & 1 == 1) {
        base + 1 // a carry out of the significand raises the exponent, as it should
    } else {
        base
    };
    sign | v as u16
}

/// The `f32` of fp16 bits (`Float.float16ToFloat`), exact.
pub(crate) fn f16_to_f32(h: u16) -> f32 {
    let exp = u32::from((h >> 10) & 0x1f);
    let man = u32::from(h & 0x03ff);
    if exp == 0 {
        let magnitude = man as f32 / 16_777_216.0; // man * 2^-24
        return if h & 0x8000 != 0 {
            -magnitude
        } else {
            magnitude
        };
    }
    let sign = u32::from(h & 0x8000) << 16;
    let bits = if exp == 0x1f {
        sign | 0x7f80_0000 | (man << 13)
    } else {
        sign | ((exp + 112) << 23) | (man << 13)
    };
    f32::from_bits(bits)
}

/// The similarity of an index. A score is higher for a better match under every metric.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metric {
    /// the cosine of the angle between two vectors
    Cosine,
    /// the dot product
    Dot,
    /// the Euclidean distance; the score is the negative squared distance
    L2,
}

impl Metric {
    pub(crate) fn of_code(code: u8) -> Result<Metric, Error> {
        match code {
            0 => Ok(Metric::Cosine),
            1 => Ok(Metric::Dot),
            2 => Ok(Metric::L2),
            _ => Err(Error::Unsupported(format!("unknown metric code {code}"))),
        }
    }
}

/// One entry of the section table.
#[derive(Clone, Copy, Debug)]
pub struct Section {
    pub id: u16,
    pub flags: u16,
    pub width: u32,
    pub count: u64,
    pub offset: u64,
    pub length: u64,
    pub crc: u32,
}

/// What the header, the footer, and the locator of a segment file say.
#[derive(Clone, Debug)]
pub struct SegmentInfo {
    pub major: u16,
    pub minor: u16,
    pub dim: usize,
    pub metric: Metric,
    /// number of rows
    pub n: usize,
    pub file_length: u64,
    pub header_crc: u32,
    pub ver_min: i64,
    pub ver_max: i64,
    pub m: u32,
    pub ef_construction: u32,
    /// a default for searches that the writer recorded; the searches of this crate take `ef` from the caller
    pub ef_search: u32,
    /// the beam that the build measured for a search of this graph on its codes that names none (footer offset 60, which older files keep at
    /// 0), or 0 when none was measured: a segment under `MEASURE_MIN_ROWS` rows, a walk on fp32 or RaBitQ, or a file of an older version
    pub measured_effort: u32,
    /// the rows added to and removed from the segment since `measured_effort` was measured, by merges that copied its graph and kept the
    /// number (issue #810); 0 for a segment that was measured itself, and `u32::MAX` for one whose measurement could not be made
    pub changed_since_measured: u32,
    pub alpha: f32,
    pub seed: i64,
    /// the graph walks the SQ8 codes
    pub sq8: bool,
    /// the full-precision vectors are the fp16 copy (section `VEC16`)
    pub fp16: bool,
    /// the segment holds no full-precision vectors: its host does, and a search needs a `VectorSource` (docs/SEGMENT-FORMAT.md, "External vectors")
    pub external: bool,
    /// the segment holds no full-precision vector at all, only its SQ8 codes, and every score of it is a code score (footer flag bit 3,
    /// docs/SEGMENT-FORMAT.md, "Codes only")
    pub sq8_only: bool,
    /// the bits of the RaBitQ codes that the segment carries and that its walk runs on (footer flag bits 4 to 7), 0 for none
    pub rabitq_bits: u8,
    /// the graph has no upper layers and its entry is the row nearest to the mean (`graph.flat`, footer flag bit 8)
    pub flat: bool,
    pub entry_row: usize,
    pub max_level: usize,
    pub sections: Vec<Section>,
}

impl SegmentInfo {
    pub fn section(&self, id: u16) -> Option<&Section> {
        self.sections.iter().find(|s| s.id == id)
    }

    /// Reads the header block, the locator, and the footer only: the same work for a file of any size.
    pub fn inspect(path: impl AsRef<Path>) -> Result<SegmentInfo, Error> {
        let path = path.as_ref();
        let mut file = File::open(path).map_err(Error::io(path))?;
        inspect(&mut file, path)
    }
}

fn le_u16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

pub(crate) fn le_u32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

pub(crate) fn le_u64(b: &[u8], at: usize) -> u64 {
    u64::from(le_u32(b, at)) | u64::from(le_u32(b, at + 4)) << 32
}

/// a file of which the start and the end are held, and which reads as zeros between them: what `inspect` reads
struct Framed {
    frame: crate::writer::Frame,
    at: u64,
}

impl Read for Framed {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let f = &self.frame;
        let n = (out.len() as u64).min(f.len.saturating_sub(self.at)) as usize;
        let tail_at = f.len - f.tail.len() as u64;
        for (k, b) in out[..n].iter_mut().enumerate() {
            let at = self.at + k as u64;
            *b = if at >= tail_at {
                f.tail[(at - tail_at) as usize]
            } else {
                f.head.get(at as usize).copied().unwrap_or(0)
            };
        }
        self.at += n as u64;
        Ok(n)
    }
}

impl Seek for Framed {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(d) => self.frame.len.checked_add_signed(d),
            SeekFrom::Current(d) => self.at.checked_add_signed(d),
        };
        self.at = at.ok_or(std::io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

impl SegmentInfo {
    /// what `inspect` says of the file that `frame` is the start and the end of
    pub(crate) fn of_frame(frame: crate::writer::Frame, path: &Path) -> Result<SegmentInfo, Error> {
        inspect(&mut Framed { frame, at: 0 }, path)
    }
}

fn read_at<R: Read + Seek>(
    file: &mut R,
    path: &Path,
    at: u64,
    len: usize,
) -> Result<Vec<u8>, Error> {
    let mut buf = vec![0; len];
    file.seek(SeekFrom::Start(at)).map_err(Error::io(path))?;
    file.read_exact(&mut buf).map_err(Error::io(path))?;
    Ok(buf)
}

fn inspect<R: Read + Seek>(file: &mut R, path: &Path) -> Result<SegmentInfo, Error> {
    let size = file.seek(SeekFrom::End(0)).map_err(Error::io(path))?;
    let short = || {
        Error::corrupt(
            "HEADER",
            format!("file too short for a segment ({size} bytes)"),
        )
    };
    if size < 8 {
        return Err(short());
    }
    let h = read_at(file, path, 0, size.min(HEADER_BLOCK) as usize)?;
    if &h[..8] != MAGIC {
        return Err(Error::corrupt(
            "HEADER",
            format!("bad magic in {}", path.display()),
        ));
    }
    if size < HEADER_BLOCK + LOCATOR_LEN {
        return Err(short());
    }

    // the CRC of the header is checked before its version is believed: a damaged version field is damage, not a newer format
    let major = le_u16(&h, 8);
    let minor = le_u16(&h, 10);
    if le_u32(&h, 16) == ENDIAN_PROBE.swap_bytes() {
        return Err(Error::Unsupported(format!(
            "segment format major version {major} is not supported: the header is big-endian"
        )));
    }
    let header_len = le_u32(&h, 12);
    if header_len < HEADER_LEN || u64::from(header_len) > HEADER_BLOCK {
        return Err(Error::corrupt(
            "HEADER",
            format!("bad header length {header_len}"),
        ));
    }
    let hl = header_len as usize;
    let header_crc = le_u32(&h, hl - 4);
    if crc32c(&h[..hl - 4]) != header_crc {
        return Err(Error::corrupt("HEADER", "CRC32C mismatch"));
    }
    if !(1..=MAJOR_CODES_ONLY).contains(&major) {
        return Err(Error::Unsupported(format!(
            "segment format major version {major} is not supported (this reader supports {MAJOR_CODES_ONLY})"
        )));
    }
    if le_u32(&h, 16) != ENDIAN_PROBE {
        return Err(Error::Unsupported(
            "the byte-order probe does not read back as little-endian".to_string(),
        ));
    }
    let dim = u64::from(le_u32(&h, 24));
    let stride = u64::from(le_u32(&h, 28));
    let n = le_u64(&h, 32);
    if !(1..=1 << 20).contains(&dim) {
        return Err(Error::corrupt("HEADER", format!("bad dimension {dim}")));
    }
    if stride != dim {
        return Err(Error::Unsupported(format!(
            "row stride {stride} differs from the dimension {dim}"
        )));
    }
    if n.checked_mul(dim).is_none_or(|v| v > MAX_ELEMENTS) {
        return Err(Error::Unsupported(format!("row count {n} is too large")));
    }
    let metric = Metric::of_code(h[40])?;
    if h[41] != 8 {
        return Err(Error::Unsupported(format!(
            "id width {} is not supported",
            h[41]
        )));
    }
    if h[42] != 0 {
        return Err(Error::Unsupported(format!(
            "layer 0 layout {} is not supported",
            h[42]
        )));
    }
    let align = u64::from(le_u32(&h, 44));
    if !(8..=1 << 30).contains(&align) || !align.is_power_of_two() {
        return Err(Error::corrupt(
            "HEADER",
            format!("bad section alignment {align}"),
        ));
    }

    let l = read_at(file, path, size - LOCATOR_LEN, LOCATOR_LEN as usize)?;
    if &l[..8] != LOCATOR_MAGIC {
        return Err(Error::corrupt(
            "LOCATOR",
            "locator not found at the end of the file (truncated, or bytes appended)",
        ));
    }
    let footer_off = le_u64(&l, 8);
    let footer_len = u64::from(le_u32(&l, 16));
    let footer_crc = le_u32(&l, 20);
    let file_len = le_u64(&l, 24);
    if file_len != size {
        return Err(Error::corrupt(
            "LOCATOR",
            format!("the locator says {file_len} bytes, the file has {size}"),
        ));
    }
    if footer_off < HEADER_BLOCK
        || !(META_LEN..=MAX_FOOTER).contains(&footer_len)
        || footer_off.checked_add(footer_len + LOCATOR_LEN) != Some(size)
    {
        return Err(Error::corrupt(
            "LOCATOR",
            "the footer position does not fit the file",
        ));
    }

    let f = read_at(file, path, footer_off, footer_len as usize)?;
    if crc32c(&f) != footer_crc {
        return Err(Error::corrupt("FOOTER", "CRC32C mismatch"));
    }
    let entry_row = le_u32(&f, 0) as i32;
    let max_level = le_u32(&f, 4) as i32;
    let count = u64::from(le_u32(&f, 52));
    let entries_off = u64::from(le_u32(&f, 56));
    if entries_off < META_LEN || count > 4096 || entries_off + count * ENTRY_LEN > footer_len {
        return Err(Error::corrupt("FOOTER", "bad section table"));
    }
    if n > 0 && (entry_row < 0 || entry_row as u64 >= n || !(0..=127).contains(&max_level)) {
        return Err(Error::corrupt("FOOTER", "bad entry row or top level"));
    }

    let mut sections: Vec<Section> = Vec::new();
    let mut previous_end = HEADER_BLOCK;
    for i in 0..count {
        let at = (entries_off + i * ENTRY_LEN) as usize;
        let s = Section {
            id: le_u16(&f, at),
            flags: le_u16(&f, at + 2),
            width: le_u32(&f, at + 4),
            count: le_u64(&f, at + 8),
            offset: le_u64(&f, at + 16),
            length: le_u64(&f, at + 24),
            crc: le_u32(&f, at + 32),
        };
        let name = section_name(s.id);
        let fits = s.offset >= previous_end
            && s.offset.is_multiple_of(align)
            && s.offset
                .checked_add(s.length)
                .is_some_and(|end| end <= footer_off)
            && (1..=8).contains(&s.width)
            && s.count.checked_mul(u64::from(s.width)) == Some(s.length);
        if !fits {
            return Err(Error::corrupt(
                &name,
                format!(
                    "bad section table entry (offset {}, length {})",
                    s.offset, s.length
                ),
            ));
        }
        previous_end = s.offset + s.length;
        match width_of(s.id) {
            // a section this reader does not know: ignored unless the writer marked it required
            None if s.flags & 1 != 0 => {
                return Err(Error::Unsupported(format!(
                    "the file has a required section {name} that this reader does not know"
                )));
            }
            None => {}
            Some(width) => {
                if s.width != width {
                    return Err(Error::corrupt(
                        &name,
                        format!("element width {}, expected {width}", s.width),
                    ));
                }
                let expected = match s.id {
                    IDS | VERS | BYID | LEVEL | UP_IDX => Some(n),
                    VEC | VEC16 | SQ8_CODES => Some(n * dim),
                    L0_OFF => Some(n + 1),
                    SQ8_PARAMS => Some(3 * n),
                    RABITQ_FACTORS => Some(5 * n),
                    RABITQ_CENTROID | SQ8_MEAN => Some(dim),
                    SQ8_CHUNK_ROWS => Some(1),
                    _ => None,
                };
                if expected.is_some_and(|e| e != s.count) {
                    return Err(Error::corrupt(&name, format!("element count {}", s.count)));
                }
                if s.count > MAX_ELEMENTS {
                    return Err(Error::Unsupported(format!("section {name} is too large")));
                }
            }
        }
        if sections.iter().any(|o| o.id == s.id) {
            return Err(Error::corrupt(&name, "section listed twice"));
        }
        sections.push(s);
    }
    let has = |id: u16| sections.iter().any(|s| s.id == id);
    // the vectors are in exactly one form: `VEC`, or `VEC16` (the fp16 copy), or none when the host holds them (footer flag bit 2) or when the
    // segment keeps only its codes (flag bit 3)
    let external = le_u32(&f, 48) & 4 != 0;
    let sq8_only = le_u32(&f, 48) & 8 != 0;
    // checked before the layout of the vectors: a file of the wrong major for its flags is a newer or foreign format (Unsupported, no fallback),
    // whatever sections it holds
    if major == MAJOR_CODES_ONLY && !sq8_only {
        return Err(Error::Unsupported(format!(
            "segment format major version {major} is the codes-only format, and the footer does not say codes only"
        )));
    }
    if major < MAJOR_CODES_ONLY && sq8_only {
        return Err(Error::corrupt(
            "FOOTER",
            format!("the codes-only flag is set in a file of major version {major}"),
        ));
    }
    if let Some(&missing) = REQUIRED
        .iter()
        .find(|&&id| !has(id) && !(id == VEC && (has(VEC16) || external || sq8_only)))
    {
        return Err(Error::corrupt(
            &section_name(missing),
            "required section is missing",
        ));
    }
    if has(VEC) && has(VEC16) {
        return Err(Error::corrupt("VEC16", "VEC and VEC16 are both present"));
    }
    let fp16 = le_u32(&f, 48) & 2 != 0;
    if fp16 != has(VEC16) {
        return Err(Error::corrupt("VEC16", "the fp16 flag and VEC16 disagree"));
    }
    if external && (has(VEC) || has(VEC16)) {
        return Err(Error::corrupt(
            "VEC",
            "the segment says its vectors are external and has some",
        ));
    }
    let has_codes = has(SQ8_CODES) || has(SQ8_CHUNKS);
    if has(SQ8_CODES) && has(SQ8_CHUNKS) {
        return Err(Error::corrupt(
            "SQ8_CHUNKS",
            "SQ8_CODES and SQ8_CHUNKS are both present",
        ));
    }
    if external && !(le_u32(&f, 48) & 1 != 0 && has_codes) {
        return Err(Error::corrupt(
            "SQ8_CODES",
            "a segment with external vectors must carry SQ8 codes",
        ));
    }
    if sq8_only {
        if has(VEC) || has(VEC16) || external {
            return Err(Error::corrupt(
                "VEC",
                "a codes-only segment holds no vector and has no external vectors",
            ));
        }
        if !(le_u32(&f, 48) & 1 != 0 && has_codes) || fp16 {
            return Err(Error::corrupt(
                "SQ8_CODES",
                "a codes-only segment must carry SQ8 codes and no fp16 flag",
            ));
        }
    }
    // the RaBitQ block: three sections and the bits of the flags, all or nothing, beside the vectors of the segment
    let rabitq_bits = ((le_u32(&f, 48) >> 4) & 15) as u8;
    let block = [RABITQ_CODES, RABITQ_FACTORS, RABITQ_CENTROID];
    if block.iter().any(|&id| has(id)) != (rabitq_bits != 0)
        || block.iter().any(|&id| !has(id)) && rabitq_bits != 0
    {
        return Err(Error::corrupt(
            "RABITQ_CODES",
            "the RaBitQ flag bits and the three RaBitQ sections disagree",
        ));
    }
    if rabitq_bits != 0 {
        if !matches!(rabitq_bits, 1 | 2 | 4) || dim < 2 || external || sq8_only {
            return Err(Error::corrupt(
                "RABITQ_CODES",
                format!("RaBitQ codes of {rabitq_bits} bits in this segment"),
            ));
        }
        let code_bytes =
            crate::rabitq::code_bytes_of(dim as usize, usize::from(rabitq_bits)) as u64;
        let codes = sections.iter().find(|s| s.id == RABITQ_CODES).expect("has");
        if n.checked_mul(code_bytes) != Some(codes.count) {
            return Err(Error::corrupt(
                "RABITQ_CODES",
                format!("element count {}", codes.count),
            ));
        }
    }
    if has_codes != has(SQ8_PARAMS) {
        return Err(Error::corrupt(
            "SQ8_PARAMS",
            "SQ8 codes and SQ8 parameters must both be present or both absent",
        ));
    }
    if has(SQ8_CHUNK_ROWS) && !has(SQ8_CHUNKS) {
        return Err(Error::corrupt(
            "SQ8_CHUNK_ROWS",
            "a size of chunk without chunks",
        ));
    }
    if has(SQ8_MEAN) && !has_codes {
        return Err(Error::corrupt(
            "SQ8_MEAN",
            "a mean of SQ8 codes without the codes",
        ));
    }
    if le_u32(&f, 48) & (1 << 8) != 0 && n > 0 && max_level != 0 {
        return Err(Error::corrupt(
            "FOOTER",
            "a flat graph with a top level above 0",
        ));
    }
    Ok(SegmentInfo {
        major,
        minor,
        dim: dim as usize,
        metric,
        n: n as usize,
        file_length: size,
        header_crc,
        m: le_u32(&f, 8),
        ef_construction: le_u32(&f, 12),
        ef_search: le_u32(&f, 16),
        measured_effort: le_u32(&f, 60),
        // the metadata is longer than `META_LEN` when it holds this: the section entries start where offset 56 says
        changed_since_measured: if entries_off >= META_LEN_CHANGED {
            le_u32(&f, 64)
        } else {
            0
        },
        alpha: f32::from_bits(le_u32(&f, 20)),
        seed: le_u64(&f, 24) as i64,
        ver_min: le_u64(&f, 32) as i64,
        ver_max: le_u64(&f, 40) as i64,
        sq8: le_u32(&f, 48) & 1 != 0,
        fp16,
        external,
        sq8_only,
        rabitq_bits,
        flat: le_u32(&f, 48) & (1 << 8) != 0,
        entry_row: entry_row.max(0) as usize,
        max_level: max_level.max(0) as usize,
        sections,
    })
}

/// Reads a section into a typed array, a chunk at a time, and compares its CRC32C.
fn read_array<R: Read + Seek, T, const W: usize>(
    file: &mut R,
    path: &Path,
    s: &Section,
    from: fn([u8; W]) -> T,
) -> Result<Vec<T>, Error> {
    let mut out = Vec::with_capacity(s.count as usize);
    let mut crc = Crc32c::new();
    // a chunk is never larger than the section, so that a build of a few rows does not hold a megabyte that its estimate does not count
    let mut chunk = vec![0u8; (s.length as usize).min(1 << 20)];
    let mut left = s.length as usize;
    file.seek(SeekFrom::Start(s.offset))
        .map_err(Error::io(path))?;
    while left > 0 {
        let len = left.min(chunk.len());
        file.read_exact(&mut chunk[..len])
            .map_err(Error::io(path))?;
        crc.update(&chunk[..len]);
        out.extend(chunk[..len].as_chunks::<W>().0.iter().map(|&b| from(b)));
        left -= len;
    }
    if crc.value() != s.crc {
        return Err(Error::corrupt(&section_name(s.id), "CRC32C mismatch"));
    }
    Ok(out)
}

pub(crate) struct Sq8 {
    /// `dim` codes a row, in chunks that a merge by insertion shares with the segment that it copied (`rows.rs`)
    pub(crate) codes: Rows<i8>,
    pub(crate) base: Vec<f32>,
    pub(crate) delta: Vec<f32>,
    pub(crate) norm: Vec<f32>,
    /// the mean that the codes are taken about (`sq8mean.rs`), empty when they are of the rows themselves
    pub(crate) mean: Vec<f32>,
}

/// The RaBitQ codes of the rows of a segment and the quantizer that made them.
pub(crate) struct RabitqSeg {
    pub(crate) rq: crate::rabitq::Rabitq,
    pub(crate) codes: crate::rabitq::RabitqCodes,
}

impl RabitqSeg {
    /// the codes of `vectors` (`n * dim` floats) at `bits` per dimension
    pub(crate) fn make(
        vectors: &[f32],
        dim: usize,
        bits: u8,
        metric: Metric,
    ) -> Result<RabitqSeg, Error> {
        let (rq, codes) = crate::rabitq::Rabitq::encode_rows(
            vectors,
            dim,
            usize::from(bits),
            metric,
            RABITQ_SEED,
        )?;
        Ok(RabitqSeg { rq, codes })
    }
}

/// One sealed graph, read from a segment file. Immutable.
pub struct Segment {
    pub(crate) info: SegmentInfo,
    pub(crate) kernel: Kernel,
    pub(crate) ids: Vec<i64>,
    /// the version of each row; a graph that was written alone has none
    pub(crate) versions: Option<Vec<i64>>,
    /// the rows in increasing id order
    pub(crate) by_id: Vec<u32>,
    pub(crate) vectors: Vectors,
    /// the top layer of each row
    pub(crate) level: Vec<u8>,
    pub(crate) off0: Vec<u32>,
    pub(crate) edges0: Vec<u32>,
    pub(crate) up_idx: Vec<i32>,
    pub(crate) up_off: Vec<u32>,
    pub(crate) up_edges: Vec<u32>,
    pub(crate) sq8: Option<Sq8>,
    /// the RaBitQ codes, when the segment has them (`info.rabitq_bits`): the walk runs on them instead of on the SQ8 codes
    pub(crate) rabitq: Option<RabitqSeg>,
    /// the 1-bit records that the walk of a codes-only segment runs on (issue #803): derived from the SQ8 codes, in memory only, and set
    /// and dropped while searches run
    pub(crate) one_bit: Cell<Option<Arc<OneBit>>>,
    /// the bytes of the SQ8 sections that an open dropped from the file's segment in place: the file still holds them, the segment does not
    pub(crate) dropped_code_bytes: u64,
    /// layer 0 of a segment that was grown (`grow.rs`): fixed slots, the length of a list and then its links; `off0` and `edges0` are empty
    pub(crate) grown: Option<crate::rows::Rows<u32>>,
    /// what keeps every row of a grown segment reached from its entry (`grow/tree.rs`). It is in no file: the first growth of a segment
    /// without it makes it
    pub(crate) tree: Option<Box<crate::grow::tree::Tree>>,
}

/// The codes of `n` rows from the chunks that a host kept and the list of `SQ8_CHUNKS`: the number of chunks, the rows and the CRC32C of
/// each, and the slot of each row when the rows do not lie in order. A chunk that is not the one that the image was written with is refused.
fn chunked_codes(
    list: &[u32],
    stored: Vec<(Vec<u8>, ChunkTag)>,
    n: usize,
    dim: usize,
    per: usize,
) -> Result<Rows<i8>, Error> {
    if per != CHUNK_ROWS && per != GROW_CHUNK_ROWS {
        return Err(Error::Unsupported(format!(
            "the codes are kept in chunks of {per} rows, which this build does not know"
        )));
    }
    let wrong = |what: &str| Error::corrupt("SQ8_CHUNKS", what);
    let count = list.first().map_or(0, |&c| c as usize);
    if list.is_empty() || count != stored.len() || list.len() < 1 + 2 * count {
        return Err(wrong("the chunks of codes are not those of the image"));
    }
    let (each, slot) = list[1..].split_at(2 * count);
    let mut chunks = Vec::with_capacity(count);
    for (of, (bytes, tag)) in each.chunks(2).zip(stored) {
        let (rows, crc) = (of[0], of[1]);
        if bytes.len() != rows as usize * dim || crc32c(&bytes) != crc {
            return Err(wrong("a chunk of codes is not the one of the image"));
        }
        let copy = Stored {
            tag,
            rows,
            crc,
            held: None,
        };
        chunks.push((bytes.into_iter().map(|b| b as i8).collect(), copy));
    }
    Rows::from_chunks(dim, chunks, slot.to_vec(), n, per)
        .ok_or_else(|| wrong("a row lies outside the chunks"))
}

/// Row numbers or offsets as unsigned values, refused when one is not below `limit` (a negative number is above any limit).
fn below(values: Vec<u32>, limit: usize, name: &str) -> Result<Vec<u32>, Error> {
    match values.iter().find(|&&v| v as usize >= limit) {
        Some(&v) => Err(Error::corrupt(
            name,
            format!("value {} out of range", v as i32),
        )),
        None => Ok(values),
    }
}

impl Segment {
    /// The length of the image that this segment would serialize to, which the permit of a change of layout is sized from: the file length
    /// less the codes that were dropped in place (the file keeps its length, which the manifest names).
    pub(crate) fn held_image_len(&self) -> u64 {
        self.info
            .file_length
            .saturating_sub(self.dropped_code_bytes)
    }

    /// Loads a segment file with the summation order of a default JVM on this CPU.
    pub fn load(path: impl AsRef<Path>) -> Result<Segment, Error> {
        Segment::load_with(path, SumOrder::jvm_default())
    }

    /// Loads a segment file whose searches add in the given order.
    pub fn load_with(path: impl AsRef<Path>, order: SumOrder) -> Result<Segment, Error> {
        let path = path.as_ref();
        let mut file = File::open(path).map_err(Error::io(path))?;
        Segment::read_from(&mut file, path, order, Mapping::Heap, false, false, None)
    }

    /// Loads a segment file with its full-precision vectors mapped from the file, not read into memory, as far as `mapping` says. Every
    /// other section is checked first, and the vectors are mapped only after every check has passed. Read the module `mapped` for what the
    /// caller may not do to the file while the segment lives.
    pub(crate) fn load_mapped(
        path: impl AsRef<Path>,
        order: SumOrder,
        mapping: Mapping,
    ) -> Result<Segment, Error> {
        let path = path.as_ref();
        let mut file = File::open(path).map_err(Error::io(path))?;
        Segment::read_from(&mut file, path, order, mapping, false, false, None)
    }

    /// The bytes that this segment owns: the length of every array that it holds (the vectors only when they are on the heap). With the
    /// vectors on the heap this is the sum of the lengths of the sections of its file, and in a graph that grows also what its small chunks take.
    pub(crate) fn heap_bytes(&self) -> usize {
        let grown = (self.grown.as_ref()).map_or(0, |g| g.held_bytes() + g.chunk_bytes());
        let sq8 = self.sq8.as_ref().map_or(0, |q| {
            // the codes of a segment that will grow are cut before its first growth
            let small = q.codes.chunk_rows() < crate::rows::CHUNK_ROWS;
            let chunks = if small { q.codes.chunk_bytes() } else { 0 };
            chunks
                + q.codes.held_bytes()
                + 4 * (q.base.len() + q.delta.len() + q.norm.len() + q.mean.len())
        });
        8 * self.ids.len()
            + 8 * self.versions.as_ref().map_or(0, Vec::len)
            + 4 * self.by_id.len()
            + self.vectors.heap_bytes()
            + self.level.len()
            + 4 * (self.off0.len() + self.edges0.len())
            + grown
            + self.tree.as_ref().map_or(0, |t| t.held_bytes())
            + 4 * (self.up_idx.len() + self.up_off.len() + self.up_edges.len())
            + sq8
            + self.rabitq.as_ref().map_or(0, |r| {
                r.codes.code_bytes().len() + 4 * (5 * r.codes.len() + r.rq.centroid().len())
            })
            + self.one_bit_bytes()
    }

    /// the bytes of the 1-bit records, 0 when the segment has none
    pub(crate) fn one_bit_bytes(&self) -> usize {
        self.one_bit
            .load()
            .as_ref()
            .as_ref()
            .map_or(0, |r| r.held_bytes())
    }

    /// Checks the CRC32C of the mapped vectors (`VEC` or `VEC16`) against the file's section table. A segment whose vectors are on the heap checked it when it was
    /// read; a mapped one did not (`open` reads no vector byte, issue #716), so this reads the mapping once. A damaged page is an
    /// `Error::Corrupt` naming the section.
    pub(crate) fn verify_vectors(&self) -> Result<(), Error> {
        let (m, id) = match &self.vectors {
            Vectors::Mapped(m) => (m, VEC),
            Vectors::Half(HalfWords::Mapped(m)) => (m, VEC16),
            _ => return Ok(()),
        };
        let Some(s) = self.info.section(id) else {
            return Ok(());
        };
        let mut crc = Crc32c::new();
        for chunk in m.bytes().chunks(1 << 20) {
            crc.update(chunk);
        }
        if crc.value() != s.crc {
            return Err(Error::corrupt(&section_name(id), "CRC32C mismatch"));
        }
        Ok(())
    }

    /// whether the full-precision vectors (fp32, or the fp16 copy) are read from a mapped file
    pub fn is_mapped(&self) -> bool {
        self.vectors.is_mapped()
    }

    /// Reads a segment from the bytes of a file, as `load_with` reads a file (`path` names it in an error).
    pub(crate) fn from_image(
        image: Vec<u8>,
        path: &Path,
        order: SumOrder,
    ) -> Result<Segment, Error> {
        Segment::read_from(
            &mut Cursor::new(image),
            path,
            order,
            Mapping::Heap,
            false,
            false,
            None,
        )
    }

    /// `from_image_ref` without reading the rows: the segment is as one with external vectors, and a search of it needs a `VectorSource`
    /// (`effort::measure_relayout` rescores from the segment that the image was made of, and holds no second copy of the rows)
    pub(crate) fn from_image_without_rows(
        image: &[u8],
        path: &Path,
        order: SumOrder,
    ) -> Result<Segment, Error> {
        Segment::read_from(
            &mut Cursor::new(image),
            path,
            order,
            Mapping::Heap,
            false,
            true,
            None,
        )
    }

    /// `from_image` over borrowed bytes (the tests read a segment from bytes that they keep), with external vectors when `hosted`
    #[cfg(test)]
    pub(crate) fn from_image_ref(
        image: &[u8],
        path: &Path,
        order: SumOrder,
        hosted: bool,
    ) -> Result<Segment, Error> {
        Segment::read_from(
            &mut Cursor::new(image),
            path,
            order,
            Mapping::Heap,
            hosted,
            false,
            None,
        )
    }

    /// Like `from_image`, and accepts a segment with external vectors (issue #577): a host that keeps the image in its own storage and the
    /// vectors in its own column. A file of a directory never holds one (`load` refuses it), because nothing there could supply the vectors.
    /// `chunks` are the chunks of codes that the host keeps beside an image of `emit_image_chunked`, in their order (empty for another image).
    #[cfg(feature = "sqlite")]
    pub(crate) fn from_hosted_image(
        image: Vec<u8>,
        path: &Path,
        order: SumOrder,
        chunks: Vec<(Vec<u8>, ChunkTag)>,
    ) -> Result<Segment, Error> {
        Segment::read_from(
            &mut Cursor::new(image),
            path,
            order,
            Mapping::Heap,
            true,
            false,
            Some(chunks),
        )
    }

    fn read_from<R: Read + Seek>(
        file: &mut R,
        path: &Path,
        order: SumOrder,
        mapping: Mapping,
        hosted: bool,
        skip_vectors: bool,
        stored: Option<Vec<(Vec<u8>, ChunkTag)>>,
    ) -> Result<Segment, Error> {
        let mut info = inspect(file, path)?;
        if info.external && !hosted {
            return Err(Error::Unsupported(format!(
                "{} holds a segment with external vectors (the host keeps them), which only a host that supplies a VectorSource can read",
                path.display()
            )));
        }
        let (n, dim) = (info.n, info.dim);
        let table = info.sections.clone();
        let section = |id: u16| table.iter().find(|s| s.id == id);
        // `inspect` has checked that every required section is there
        let need = |id: u16| {
            section(id)
                .ok_or_else(|| Error::corrupt(&section_name(id), "required section is missing"))
        };
        let f = file;
        let ids = read_array(f, path, need(IDS)?, i64::from_le_bytes)?;
        let versions = section(VERS)
            .map(|s| read_array(f, path, s, i64::from_le_bytes))
            .transpose()?;
        let by_id = read_array(f, path, need(BYID)?, u32::from_le_bytes)?;
        // the fp16 copy (`VEC16`) stays as half words (2 * dim bytes a row, as `SealedVectors.Half` of Java), on the heap or mapped
        // (`Mapping::Full`); a row is widened when a distance reads it
        let vec_section = section(VEC).copied();
        let vec_offset = vec_section.map_or(0, |s| s.offset);
        let mapped = mapping != Mapping::Heap && vec_section.is_some();
        // `skip_vectors`: the rows are not read, and the segment is as one with external vectors (a caller that supplies them)
        info.external |= skip_vectors;
        let (vec_section, vec16_section) = if skip_vectors {
            (None, None)
        } else {
            (vec_section, section(VEC16).copied())
        };
        let half_section = vec16_section.filter(|_| mapping == Mapping::Full);
        let mut half: Vec<u16> = Vec::new();
        let vectors = match (&vec_section, vec16_section.as_ref()) {
            (Some(s), _) if mapped => {
                // Only the bounds and the length: the CRC32C of a mapped `VEC` section is not read at open (that would read every vector byte,
                // issue #716). A merge and `verify` check it (`Segment::verify_vectors`), as Lucene checks the whole checksum of a flat vector
                // file when it merges and when the user asks. `inspect` has checked that the section lies inside the file and that its length is
                // its count times its width; the footer and the file length are checked there too.
                if Some(s.length) != (n as u64 * dim as u64).checked_mul(4) {
                    return Err(Error::corrupt(
                        "VEC",
                        "the length of the section is not rows * dimensions * 4",
                    ));
                }
                Vec::new()
            }
            (Some(s), _) => read_array(f, path, s, f32::from_le_bytes)?,
            (None, Some(s)) if half_section.is_some() => {
                // as for `VEC`: the bounds and the length only, the CRC32C is checked by `verify_vectors`
                if Some(s.length) != (n as u64 * dim as u64).checked_mul(2) {
                    return Err(Error::corrupt(
                        "VEC16",
                        "the length of the section is not rows * dimensions * 2",
                    ));
                }
                Vec::new()
            }
            (None, Some(s)) => {
                half = read_array(f, path, s, u16::from_le_bytes)?;
                Vec::new()
            }
            (None, None) if info.external || info.sq8_only || skip_vectors => Vec::new(),
            (None, None) => return Err(Error::corrupt("VEC", "required section is missing")),
        };
        let level = read_array(f, path, need(LEVEL)?, |b: [u8; 1]| b[0])?;
        let off0 = read_array(f, path, need(L0_OFF)?, u32::from_le_bytes)?;
        let edges0 = read_array(f, path, need(L0_EDGES)?, u32::from_le_bytes)?;
        let up_idx = read_array(f, path, need(UP_IDX)?, i32::from_le_bytes)?;
        let up_off = read_array(f, path, need(UP_OFF)?, u32::from_le_bytes)?;
        let up_edges = read_array(f, path, need(UP_EDGES)?, u32::from_le_bytes)?;
        let codes = section(SQ8_CODES).or_else(|| section(SQ8_CHUNKS));
        let sq8 = match (codes, section(SQ8_PARAMS)) {
            (Some(codes), Some(params)) => {
                let codes = if codes.id == SQ8_CHUNKS {
                    let list = read_array(f, path, codes, u32::from_le_bytes)?;
                    let stored = stored.ok_or_else(|| {
                        Error::Unsupported(format!(
                            "{} holds a segment whose codes are kept beside it by the host",
                            path.display()
                        ))
                    })?;
                    let per = match section(SQ8_CHUNK_ROWS) {
                        Some(s) => read_array(f, path, s, u32::from_le_bytes)?
                            .first()
                            .map_or(0, |&v| v as usize),
                        None => CHUNK_ROWS,
                    };
                    chunked_codes(&list, stored, n, dim, per)?
                } else {
                    Rows::from_vec(dim, read_array(f, path, codes, i8::from_le_bytes)?)
                };
                let mut base = read_array(f, path, params, f32::from_le_bytes)?;
                let mut delta = base.split_off(n);
                let norm = delta.split_off(n);
                let mean = match section(SQ8_MEAN) {
                    Some(s) => read_array(f, path, s, f32::from_le_bytes)?,
                    None => Vec::new(),
                };
                Some(Sq8 {
                    mean,
                    codes,
                    base,
                    delta,
                    norm,
                })
            }
            _ => None,
        };

        let rabitq = if info.rabitq_bits != 0 {
            let bytes = read_array(f, path, need(RABITQ_CODES)?, |b: [u8; 1]| b[0])?;
            let factors = read_array(f, path, need(RABITQ_FACTORS)?, f32::from_le_bytes)?;
            let centroid = read_array(f, path, need(RABITQ_CENTROID)?, f32::from_le_bytes)?;
            let rq = crate::rabitq::Rabitq::new(
                dim,
                usize::from(info.rabitq_bits),
                info.metric,
                Some(&centroid),
                RABITQ_SEED,
            )?;
            Some(RabitqSeg {
                rq,
                codes: crate::rabitq::RabitqCodes::from_parts(bytes, &factors),
            })
        } else {
            None
        };

        if off0[0] != 0 || off0[n] as usize != edges0.len() {
            return Err(Error::corrupt(
                "L0_OFF",
                "layer 0 offsets disagree with the edge count",
            ));
        }
        let off0 = below(off0, edges0.len() + 1, "L0_OFF")?;
        let by_id = below(by_id, n, "BYID")?;
        if by_id
            .windows(2)
            .any(|w| ids[w[1] as usize] <= ids[w[0] as usize])
        {
            return Err(Error::corrupt(
                "BYID",
                "rows are not in strictly increasing id order",
            ));
        }
        let edges0 = below(edges0, n, "L0_EDGES")?;
        if up_idx.iter().any(|&b| b >= 0 && b as usize >= up_off.len()) {
            return Err(Error::corrupt("UP_IDX", "index out of range"));
        }
        let up_off = below(up_off, up_edges.len() + 1, "UP_OFF")?;
        let up_edges = below(up_edges, n, "UP_EDGES")?;
        let vectors = if let Some(s) = half_section.filter(|_| n * dim > 0) {
            let again = File::open(path).map_err(Error::io(path))?;
            Vectors::Half(HalfWords::Mapped(Map::new(
                &again,
                path,
                s.offset,
                n * dim,
                2,
                info.file_length,
            )?))
        } else if mapped && n * dim > 0 {
            // after every check: a segment that is refused is not mapped
            let again = File::open(path).map_err(Error::io(path))?;
            Vectors::Mapped(Map::new(
                &again,
                path,
                vec_offset,
                n * dim,
                4,
                info.file_length,
            )?)
        } else if info.external || skip_vectors {
            Vectors::External
        } else if info.sq8_only {
            Vectors::Codes
        } else if info.fp16 {
            Vectors::Half(HalfWords::Heap(Rows::from_vec(dim, half)))
        } else {
            Vectors::Heap(vectors)
        };
        debug_assert!(match &vectors {
            Vectors::Half(h) => h.rows(dim) == n,
            Vectors::External | Vectors::Codes => true,
            v => mapped || v.as_f32().is_some_and(|s| s.len() == n * dim),
        });
        Ok(Segment {
            info,
            kernel: Kernel::of(order),
            ids,
            versions,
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
            one_bit: Cell::new(Arc::new(None)),
            dropped_code_bytes: 0,
            grown: None,
            tree: None,
        })
    }

    /// Sets the measured effort of the footer and the rows changed since it was measured (issue #810), with the `file_length` that goes with
    /// them: the count lengthens the footer. The only way to set them.
    pub(crate) fn set_measured(&mut self, effort: u32, changed: u32) {
        let info = &mut self.info;
        info.file_length =
            info.file_length - meta_len(info.changed_since_measured) + meta_len(changed);
        info.measured_effort = effort;
        info.changed_since_measured = changed;
    }

    pub fn info(&self) -> &SegmentInfo {
        &self.info
    }

    /// the fp32 row, in `buf` when it is widened from the fp16 copy (a widened element is exact, so a distance is the one of the widened path)
    pub(crate) fn row_into<'a>(&'a self, row: usize, buf: &'a mut Vec<f32>) -> &'a [f32] {
        let dim = self.info.dim;
        match &self.vectors {
            Vectors::Half(h) => {
                // exact, with the same bits on every CPU (F16C where it is there)
                static WIDEN: OnceLock<Widen> = OnceLock::new();
                let widen = *WIDEN.get_or_init(|| QuantKernel::detect().widen_f16);
                buf.resize(dim, 0.0);
                widen(h.row(row, dim), buf);
                buf
            }
            Vectors::External => {
                unreachable!("a segment with external vectors reads its rows from a VectorSource")
            }
            Vectors::Codes => {
                // a row is `base + delta * code`, as `SealedVectors.Codes` of Java reads it
                let q = self.sq8.as_ref().expect("a codes-only segment has codes");
                let (b, d) = (q.base[row], q.delta[row]);
                buf.clear();
                buf.extend(q.codes.row(row).iter().map(|&c| b + d * f32::from(c)));
                for (x, &m) in buf.iter_mut().zip(&q.mean) {
                    *x += m;
                }
                buf
            }
            v => &v.as_f32().unwrap_or_default()[row * dim..(row + 1) * dim],
        }
    }

    /// the fp32 row, borrowed, or widened into an owned one for the fp16 copy
    pub(crate) fn row_vector(&self, row: usize) -> std::borrow::Cow<'_, [f32]> {
        let mut buf = Vec::new();
        match &self.vectors {
            Vectors::Half(_) | Vectors::External | Vectors::Codes => {
                self.row_into(row, &mut buf);
                std::borrow::Cow::Owned(buf)
            }
            v => {
                let dim = self.info.dim;
                std::borrow::Cow::Borrowed(
                    &v.as_f32().unwrap_or_default()[row * dim..(row + 1) * dim],
                )
            }
        }
    }

    /// the whole array, as a writer takes it
    pub(crate) fn stored_vectors(&self) -> crate::writer::StoredVectors<'_> {
        match &self.vectors {
            Vectors::Half(h) => crate::writer::StoredVectors::Half(h),
            v => crate::writer::StoredVectors::F32(v.as_f32().unwrap_or_default()),
        }
    }

    /// the row of an id
    pub(crate) fn row_of(&self, id: i64) -> Option<usize> {
        let at = self
            .by_id
            .binary_search_by_key(&id, |&row| self.ids[row as usize])
            .ok()?;
        Some(self.by_id[at] as usize)
    }

    /// Searches this graph alone, as `SealedGraph.search` of Java does. Best hit first.
    pub fn search(
        &self,
        query: &[f32],
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
    ) -> Result<Vec<Hit>, Error> {
        params.check(query, self.info.dim)?;
        if self.info.external && params.vectors.is_none() {
            return Err(Error::Argument(
                "this segment has external vectors: name the host's VectorSource in the search parameters".into(),
            ));
        }
        // a segment that walks on codes takes the compact beam when the call names one
        let ef = if graph::walks_on_codes(self) {
            params.beam_of(self)
        } else {
            params.ef
        };
        Ok(graph::search(
            self,
            query,
            params,
            ef.max(params.k),
            None,
            scratch,
        ))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_size_of_chunk_that_is_not_known_is_refused() {
        use super::{CHUNK_ROWS, Error, GROW_CHUNK_ROWS};

        for per in [0, 1, CHUNK_ROWS + 1, usize::MAX] {
            assert!(
                matches!(
                    super::chunked_codes(&[0], Vec::new(), 0, 4, per),
                    Err(Error::Unsupported(_))
                ),
                "{per}"
            );
        }
        for per in [CHUNK_ROWS, GROW_CHUNK_ROWS] {
            assert!(super::chunked_codes(&[0], Vec::new(), 0, 4, per).is_ok());
        }
    }

    use super::{Metric, Segment, SumOrder, VEC16, f16_to_f32, f32_to_f16};

    /// every fp16 value widens exactly and rounds back to its own bits (a NaN stays a NaN)
    #[test]
    fn every_fp16_value_survives_the_round_trip() {
        for h in 0..=u16::MAX {
            let x = f16_to_f32(h);
            if x.is_nan() {
                assert!(f32_to_f16(x) & 0x7c00 == 0x7c00 && f32_to_f16(x) & 0x03ff != 0);
            } else {
                assert_eq!(f32_to_f16(x), h, "bits {h:#06x} widen to {x}");
            }
        }
    }

    /// the values that `Float.floatToFloat16` gives (IEEE 754 binary16, ties to even)
    #[test]
    fn rounding_is_to_nearest_even() {
        let cases: [(f32, u16); 14] = [
            (0.0, 0x0000),
            (-0.0, 0x8000),
            (1.0, 0x3c00),
            (-2.0, 0xc000),
            (0.1, 0x2e66),
            (1.0 / 3.0, 0x3555),
            (65504.0, 0x7bff),
            (65519.0, 0x7bff),
            (65520.0, 0x7c00),
            (f32::INFINITY, 0x7c00),
            (5.960_464_5e-8, 0x0001),
            (2.980_232_2e-8, 0x0000),
            (1.0 + 1.0 / 2048.0, 0x3c00),
            (1.0 + 3.0 / 2048.0, 0x3c02),
        ];
        for (x, bits) in cases {
            assert_eq!(f32_to_f16(x), bits, "{x}");
        }
    }
    use crate::config::Config;
    use crate::mapped::Vectors;
    use crate::tiered::TieredIndex;

    const DIM: usize = 16;
    const ROWS: i64 = 300;

    fn vector(id: i64) -> Vec<f32> {
        let mut state = (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..DIM)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 24) as f32
            })
            .collect()
    }

    /// the file of a tier of one sealed fp16 segment
    fn fp16_file(name: &str) -> std::path::PathBuf {
        let mut cfg = Config::defaults();
        cfg.graph.m = 8;
        cfg.graph.ef_construction = 48;
        cfg.graph.sq8 = true;
        cfg.graph.fp16 = true;
        cfg.build_threads = 1;
        let tier = TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap();
        for id in 0..ROWS {
            tier.add(id, &vector(id)).unwrap();
        }
        assert!(tier.seal_now().unwrap());
        let path = std::env::temp_dir().join(format!("tiervec-572-{}-{name}", std::process::id()));
        tier.view().unwrap().segments()[0].write(&path).unwrap();
        path
    }

    /// the fp16 copy stays as the half words of the file: the bytes are the ones that were written, a write of the loaded segment gives the
    /// same file bit for bit, and the heap is 2 * dim bytes a row (the estimate of `Layout.sealed_vector_bytes`)
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn the_fp16_copy_stays_resident_as_half_words() {
        let path = fp16_file("resident.tvs");
        let seg = Segment::load_with(&path, SumOrder::Scalar).unwrap();
        let Vectors::Half(words) = &seg.vectors else {
            panic!("the fp16 copy is not held as half words");
        };
        let (n, dim) = (seg.info().n, seg.info().dim);
        assert_eq!(words.rows(dim), n);
        assert_eq!(seg.vectors.heap_bytes(), 2 * n * dim);
        let layout = crate::tiered::layout::Layout::compact(true, true);
        assert_eq!(
            seg.vectors.heap_bytes() as u64,
            n as u64 * layout.sealed_vector_bytes(dim as u64)
        );
        // the words are the section of the file, unchanged
        let file = std::fs::read(&path).unwrap();
        let s = seg.info().section(VEC16).unwrap();
        let section = &file[s.offset as usize..(s.offset + s.length) as usize];
        let on_disk: Vec<u16> = section
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .collect();
        assert_eq!(on_disk, words.to_vec(dim));
        // a row widens exactly
        for row in [0, 17, n - 1] {
            let wide = seg.row_vector(row);
            for (x, w) in wide.iter().zip(words.row(row, dim)) {
                assert_eq!(x.to_bits(), f16_to_f32(*w).to_bits());
            }
        }
        // a write of the loaded segment is the same file
        let again = path.with_extension("again");
        seg.write(&again).unwrap();
        assert_eq!(std::fs::read(&again).unwrap(), file);
        let _ = std::fs::remove_file(&again);
        let _ = std::fs::remove_file(&path);
    }

    /// a search on the resident half words answers as one on the same values widened to fp32 on load, the path of before (#572): the same
    /// ids and the same scores to the last bit, as the Java tests compare the two copies
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn a_search_on_half_words_equals_the_widened_path() {
        let path = fp16_file("widened.tvs");
        let half = Segment::load_with(&path, SumOrder::Scalar).unwrap();
        let mut wide = Segment::load_with(&path, SumOrder::Scalar).unwrap();
        let Vectors::Half(words) = &half.vectors else {
            panic!("the fp16 copy is not held as half words");
        };
        let dim = half.info().dim;
        wide.vectors = Vectors::Heap(words.to_vec(dim).iter().map(|&w| f16_to_f32(w)).collect());
        let mut checked = 0;
        for qid in 1000..1040 {
            let q = vector(qid);
            let params = crate::SearchParams::new(10, 100);
            let a = half
                .search(&q, &params, &mut crate::Scratch::new())
                .unwrap();
            let b = wide
                .search(&q, &params, &mut crate::Scratch::new())
                .unwrap();
            assert_eq!(a.len(), 10);
            assert_eq!(a.len(), b.len());
            for (x, y) in a.iter().zip(&b) {
                assert_eq!((x.id, x.score.to_bits()), (y.id, y.score.to_bits()));
                checked += 1;
            }
        }
        assert_eq!(checked, 400);
        let _ = std::fs::remove_file(&path);
    }
}
