//! The manifest and the tombstone file of an index directory, read as the Java `Manifest` reads them.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::crc32c::crc32c;
use crate::error::Error;
use crate::segment::{Metric, SegmentInfo, le_u32, le_u64};

const MAGIC: &[u8; 8] = b"TVMAN001";
const TOMB_MAGIC: &[u8; 8] = b"TVTOMB01";
const MAJOR: u16 = 2;
const TOMB_MAJOR: u16 = 1;
const FIXED_BODY_1: usize = 100;
const FIXED_BODY_2: usize = 124;
const ENTRY_BYTES: usize = 48;
const MAX_MANIFEST: u64 = 64 << 20;

pub(crate) struct Entry {
    pub(crate) segment_id: i64,
    pub(crate) n: u64,
    pub(crate) file_length: u64,
    pub(crate) header_crc: u32,
    pub(crate) ver_min: i64,
    pub(crate) ver_max: i64,
}

pub(crate) struct Manifest {
    pub(crate) major: u16,
    pub(crate) generation: i64,
    pub(crate) version_counter: i64,
    pub(crate) dim: u32,
    pub(crate) metric: Metric,
    tomb_generation: i64,
    tomb_length: u64,
    tomb_crc: u32,
    pub(crate) tail_rows: u64,
    pub(crate) entries: Vec<Entry>,
}

pub(crate) fn segment_name(id: i64) -> String {
    format!("seg-{id:06}.tvs")
}

/// A reader of the little-endian fields of a body, in file order.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let (head, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or_else(|| Error::corrupt("MANIFEST", "manifest is shorter than its fields"))?;
        self.0 = rest;
        Ok(*head)
    }
    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take::<1>()?[0])
    }
    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.take()?))
    }
    fn i64(&mut self) -> Result<i64, Error> {
        Ok(i64::from_le_bytes(self.take()?))
    }
    /// a count or a length, which is not negative
    fn count(&mut self) -> Result<u64, Error> {
        u64::try_from(self.i64()?).map_err(|_| Error::corrupt("MANIFEST", "bad manifest field"))
    }
}

fn decode(raw: &[u8]) -> Result<Manifest, Error> {
    let bad = |message: &str| Error::corrupt("MANIFEST", message);
    if raw.len() < 20 {
        return Err(bad("manifest too short"));
    }
    if &raw[..8] != MAGIC {
        return Err(bad("bad manifest magic"));
    }
    // the length and the CRC are checked before the version is believed, as in a segment header
    let body = le_u32(raw, 12) as usize;
    if body < 16 || body.checked_add(4) != Some(raw.len()) {
        return Err(bad("bad manifest length"));
    }
    if crc32c(&raw[..body]) != le_u32(raw, body) {
        return Err(bad("CRC32C mismatch"));
    }
    let major = u16::from_le_bytes([raw[8], raw[9]]);
    if !(1..=MAJOR).contains(&major) {
        return Err(Error::Unsupported(format!(
            "manifest format major version {major} is not supported (this reader supports {MAJOR})"
        )));
    }
    let fixed = if major == 1 {
        FIXED_BODY_1
    } else {
        FIXED_BODY_2
    };
    if body < fixed {
        return Err(bad("bad manifest length"));
    }
    let mut f = Fields(&raw[16..body]);
    let generation = f.count()? as i64;
    f.i64()?; // epoch of the host
    f.i64()?; // high-water id
    let version_counter = f.i64()?;
    f.count()?; // next segment id
    let dim = f.u32()?;
    let metric_code = f.u8()?;
    let id_width = f.u8()?;
    let layout = f.u8()?;
    f.u8()?; // sq8 of the fingerprint
    f.u32()?; // M
    f.u32()?; // efConstruction
    let tomb_generation = f.count()? as i64;
    let tomb_length = f.count()?;
    let tomb_crc = f.u32()?;
    f.u32()?;
    let mut tail_rows = 0;
    if major != 1 {
        tail_rows = f.count()?;
        let tail_length = f.count()?;
        f.u32()?; // CRC of the tail rows
        f.u32()?;
        if (tail_rows == 0) != (tail_length == 0) {
            return Err(bad("bad tail fields in the manifest"));
        }
    }
    let count = f.u32()? as usize;
    if count > (body - fixed) / ENTRY_BYTES {
        return Err(bad("entry count does not fit the manifest"));
    }
    if dim < 1 || dim > i32::MAX as u32 {
        return Err(bad("bad manifest field"));
    }
    let metric = Metric::of_code(metric_code)?;
    if id_width != 8 {
        return Err(Error::Unsupported(format!(
            "id width {id_width} is not supported"
        )));
    }
    if layout != 0 {
        return Err(Error::Unsupported(format!(
            "layer 0 layout {layout} is not supported"
        )));
    }
    let mut entries: Vec<Entry> = Vec::with_capacity(count);
    for _ in 0..count {
        let segment_id = f.count()? as i64;
        let n = f.count()?;
        let file_length = f.count()?;
        let header_crc = f.u32()?;
        f.u32()?;
        let ver_min = f.i64()?;
        let ver_max = f.i64()?;
        if entries.iter().any(|e| e.segment_id == segment_id) {
            return Err(bad("segment listed twice"));
        }
        entries.push(Entry {
            segment_id,
            n,
            file_length,
            header_crc,
            ver_min,
            ver_max,
        });
    }
    Ok(Manifest {
        major,
        generation,
        version_counter,
        dim,
        metric,
        tomb_generation,
        tomb_length,
        tomb_crc,
        tail_rows,
        entries,
    })
}

/// The newest manifest of the directory that validates, with the hidden rows of each of its segments. A damaged candidate is skipped for
/// the next older one; a file in a newer format stops the search at once, because an older generation would be stale.
pub(crate) fn read_latest(dir: &Path) -> Result<(Manifest, Vec<Vec<u64>>), Error> {
    let mut generations = Vec::new();
    for entry in fs::read_dir(dir).map_err(Error::io(dir))? {
        let name = entry.map_err(Error::io(dir))?.file_name();
        let digits = name
            .to_str()
            .and_then(|n| n.strip_prefix("manifest-")?.strip_suffix(".tvm"));
        if let Some(digits) =
            digits.filter(|d| d.len() == 20 && d.bytes().all(|b| b.is_ascii_digit()))
        {
            generations.extend(digits.parse::<i64>().ok());
        }
    }
    generations.sort_unstable_by(|a, b| b.cmp(a));
    let mut first_failure = None;
    for generation in generations {
        match load(dir, generation) {
            Err(e @ Error::Corrupt { .. }) => {
                first_failure.get_or_insert(e);
            }
            other => return other,
        }
    }
    Err(first_failure.unwrap_or_else(|| Error::NoManifest(dir.to_path_buf())))
}

fn load(dir: &Path, generation: i64) -> Result<(Manifest, Vec<Vec<u64>>), Error> {
    let path = dir.join(format!("manifest-{generation:020}.tvm"));
    if fs::metadata(&path).map_err(Error::io(&path))?.len() > MAX_MANIFEST {
        return Err(Error::corrupt(
            "MANIFEST",
            "manifest file is implausibly large",
        ));
    }
    let m = decode(&fs::read(&path).map_err(Error::io(&path))?)?;
    if m.generation != generation {
        return Err(Error::corrupt(
            "MANIFEST",
            "the generation inside the manifest does not match its name",
        ));
    }
    for e in &m.entries {
        let segment = dir.join(segment_name(e.segment_id));
        let info = match SegmentInfo::inspect(&segment) {
            Err(Error::Io { source, .. }) if source.kind() == ErrorKind::NotFound => {
                return Err(Error::corrupt(
                    "MANIFEST",
                    format!("segment file {} is missing", segment.display()),
                ));
            }
            other => other?,
        };
        if info.file_length != e.file_length
            || info.header_crc != e.header_crc
            || info.n as u64 != e.n
            || info.ver_min != e.ver_min
            || info.ver_max != e.ver_max
            || info.dim != m.dim as usize
            || info.metric != m.metric
        {
            return Err(Error::corrupt(
                "MANIFEST",
                format!(
                    "segment file {} does not match its manifest entry",
                    segment.display()
                ),
            ));
        }
    }
    let hidden = read_tombstones(dir, &m)?;
    Ok((m, hidden))
}

/// One bitmap per manifest entry, in entry order: bit `r & 63` of word `r >> 6` is set when row `r` is hidden.
fn read_tombstones(dir: &Path, m: &Manifest) -> Result<Vec<Vec<u64>>, Error> {
    let path = dir.join(format!("tomb-{:020}.tvd", m.tomb_generation));
    let raw = match fs::read(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(Error::corrupt(
                "MANIFEST",
                format!("tombstone file {} is missing", path.display()),
            ));
        }
        other => other.map_err(Error::io(&path))?,
    };
    let bad = |message: &str| Error::corrupt("TOMBSTONES", message);
    // major 1 of the manifest took the checksum over the whole file, major 2 over the file without its own checksum
    let covered = if m.major == 1 {
        raw.len()
    } else {
        raw.len().saturating_sub(4)
    };
    if raw.len() as u64 != m.tomb_length || raw.len() < 4 || crc32c(&raw[..covered]) != m.tomb_crc {
        return Err(bad("the tombstone file does not match the manifest"));
    }
    if raw.len() < 28 || &raw[..8] != TOMB_MAGIC {
        return Err(bad("bad tombstone file"));
    }
    if u16::from_le_bytes([raw[8], raw[9]]) > TOMB_MAJOR {
        return Err(Error::Unsupported(
            "tombstone format major version is not supported".to_string(),
        ));
    }
    let end = raw.len() - 4;
    if crc32c(&raw[..end]) != le_u32(&raw, end) {
        return Err(bad("CRC32C mismatch"));
    }
    if le_u64(&raw, 12) != m.tomb_generation as u64 || le_u32(&raw, 20) as usize != m.entries.len()
    {
        return Err(bad("the tombstone file does not belong to this manifest"));
    }
    let mut at = 24usize;
    let mut hidden = Vec::with_capacity(m.entries.len());
    for e in &m.entries {
        let words = e.n.div_ceil(64) as usize;
        let fits = words
            .checked_mul(8)
            .and_then(|b| b.checked_add(at + 16))
            .is_some_and(|stop| stop <= end);
        if !fits || le_u64(&raw, at) != e.segment_id as u64 || le_u64(&raw, at + 8) != e.n {
            return Err(bad("the bitmap of a segment is missing or does not match"));
        }
        at += 16;
        let bits: Vec<u64> = (0..words).map(|w| le_u64(&raw, at + 8 * w)).collect();
        at += 8 * words;
        if e.n % 64 != 0 && bits.last().is_some_and(|&last| last >> (e.n % 64) != 0) {
            return Err(bad("a bitmap marks a row that its segment does not have"));
        }
        hidden.push(bits);
    }
    if at != end {
        return Err(bad("the tombstone file has trailing bytes"));
    }
    Ok(hidden)
}
