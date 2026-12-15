//! The manifest and the tombstone file of an index directory, read as the Java `Manifest` reads them.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::fs::Fs;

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

#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) segment_id: i64,
    pub(crate) n: u64,
    pub(crate) file_length: u64,
    pub(crate) header_crc: u32,
    pub(crate) ver_min: i64,
    pub(crate) ver_max: i64,
}

/// no epoch, and no high-water id (`Manifest.NONE`)
pub(crate) const NONE: i64 = i64::MIN;

#[derive(Clone)]
pub(crate) struct Manifest {
    pub(crate) major: u16,
    pub(crate) generation: i64,
    pub(crate) epoch: i64,
    pub(crate) hwm: i64,
    pub(crate) version_counter: i64,
    pub(crate) next_seg: i64,
    pub(crate) dim: u32,
    pub(crate) metric: Metric,
    pub(crate) graph_m: u32,
    pub(crate) ef_construction: u32,
    pub(crate) sq8: bool,
    /// the index keeps only SQ8 codes (`graph.sq8Only`): bit 1 of the SQ8 byte, so that a tail-only checkpoint, which has no segment to say it, still does
    pub(crate) sq8_only: bool,
    pub(crate) tomb_generation: i64,
    pub(crate) tomb_length: u64,
    pub(crate) tomb_crc: u32,
    pub(crate) tail_rows: u64,
    pub(crate) tail_length: u64,
    pub(crate) tail_crc: u32,
    pub(crate) entries: Vec<Entry>,
    /// the bytes of the file that this was decoded from; empty for a manifest that was built here
    pub(crate) raw: Vec<u8>,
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
    let epoch = f.i64()?;
    let hwm = f.i64()?;
    let version_counter = f.i64()?;
    let next_seg = f.count()? as i64;
    let dim = f.u32()?;
    let metric_code = f.u8()?;
    let id_width = f.u8()?;
    let layout = f.u8()?;
    let sq8_byte = f.u8()?;
    if sq8_byte > 3 || (sq8_byte & 2 != 0 && sq8_byte & 1 == 0) {
        return Err(bad("bad SQ8 flags"));
    }
    let (sq8, sq8_only) = (sq8_byte & 1 != 0, sq8_byte & 2 != 0);
    let graph_m = f.u32()?;
    let ef_construction = f.u32()?;
    let tomb_generation = f.count()? as i64;
    let tomb_length = f.count()?;
    let tomb_crc = f.u32()?;
    f.u32()?;
    let (mut tail_rows, mut tail_length, mut tail_crc) = (0, 0, 0);
    if major != 1 {
        tail_rows = f.count()?;
        tail_length = f.count()?;
        tail_crc = f.u32()?;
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
        epoch,
        hwm,
        version_counter,
        next_seg,
        dim,
        metric,
        graph_m,
        ef_construction,
        sq8,
        sq8_only,
        tomb_generation,
        tomb_length,
        tomb_crc,
        tail_rows,
        tail_length,
        tail_crc,
        entries,
        raw: raw.to_vec(),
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

pub(crate) fn load(dir: &Path, generation: i64) -> Result<(Manifest, Vec<Vec<u64>>), Error> {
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
pub(crate) fn read_tombstones(dir: &Path, m: &Manifest) -> Result<Vec<Vec<u64>>, Error> {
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

// ---- names ----

pub(crate) fn manifest_name(generation: i64) -> String {
    format!("manifest-{generation:020}.tvm")
}

pub(crate) fn tomb_name(generation: i64) -> String {
    format!("tomb-{generation:020}.tvd")
}

pub(crate) fn tail_name(generation: i64) -> String {
    format!("tail-{generation:020}.tvt")
}

/// `(manifest|tomb|tail)-<20 digits>.(tvm|tvd|tvt)` with an optional `.tmp`; the number, when it fits an `i64` (`Manifest.GEN_FILE`)
fn generation_file(name: &str) -> Option<Option<i64>> {
    let name = name.strip_suffix(".tmp").unwrap_or(name);
    let rest = ["manifest-", "tomb-", "tail-"]
        .iter()
        .find_map(|p| name.strip_prefix(p))?;
    let (digits, ext) = rest.split_at_checked(20)?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) || !matches!(ext, ".tvm" | ".tvd" | ".tvt") {
        return None;
    }
    Some(digits.parse().ok())
}

/// `seg-<6 to 19 digits>.tvs` with an optional `.tmp` (`Manifest.SEG_FILE`)
fn segment_file(name: &str) -> Option<Option<i64>> {
    let name = name.strip_suffix(".tmp").unwrap_or(name);
    let digits = name.strip_prefix("seg-")?.strip_suffix(".tvs")?;
    if !(6..=19).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(digits.parse().ok())
}

/// The highest generation and the highest segment id of the files of this format in the directory, those of a crashed publish included.
pub(crate) fn highest_on_disk(dir: &Path) -> Result<(i64, i64), Error> {
    let (mut generation, mut segment) = (0, 0);
    for entry in fs::read_dir(dir).map_err(Error::io(dir))? {
        let name = entry.map_err(Error::io(dir))?.file_name();
        let Some(name) = name.to_str() else { continue };
        if let Some(n) = generation_file(name) {
            generation = generation.max(n.unwrap_or(0));
        } else if let Some(n) = segment_file(name) {
            segment = segment.max(n.unwrap_or(0));
        }
    }
    Ok((generation, segment))
}

/// whether the directory holds a file named like a manifest, valid or not
pub(crate) fn has_manifest(dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    rd.flatten().any(|e| {
        e.file_name().to_str().is_some_and(|n| {
            n.strip_prefix("manifest-")
                .and_then(|r| r.strip_suffix(".tvm"))
                .is_some_and(|d| d.len() == 20 && d.bytes().all(|b| b.is_ascii_digit()))
        })
    })
}

/// whether the newest manifest file of the directory, valid or not, holds exactly these bytes (`Manifest.isNewest`)
pub(crate) fn is_newest(dir: &Path, bytes: &[u8]) -> bool {
    let newest = (|| {
        let mut best: Option<i64> = None;
        for entry in fs::read_dir(dir).ok()? {
            let name = entry.ok()?.file_name();
            let digits = name
                .to_str()
                .and_then(|n| n.strip_prefix("manifest-")?.strip_suffix(".tvm"));
            if let Some(d) =
                digits.filter(|d| d.len() == 20 && d.bytes().all(|b| b.is_ascii_digit()))
            {
                best = best.max(d.parse().ok());
            }
        }
        best
    })();
    newest.is_some_and(|g| fs::read(dir.join(manifest_name(g))).is_ok_and(|raw| raw == bytes))
}

// ---- directories where a publish or a flush has failed ----

/// The directories of this process in which a publish or a flush has failed and no publish has succeeded since (`Manifest.FAILED`): a system
/// may drop what a failed flush could not write and report success for the next one, so a checkpoint there writes a generation again.
static FAILED: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

fn key(dir: &Path) -> PathBuf {
    dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf())
}

fn failed_set<R>(f: impl FnOnce(&mut HashSet<PathBuf>) -> R) -> R {
    let mut guard = FAILED.lock().unwrap_or_else(|p| p.into_inner());
    f(guard.get_or_insert_with(HashSet::new))
}

pub(crate) fn mark_failed(dir: &Path) {
    failed_set(|s| s.insert(key(dir)));
}

pub(crate) fn clear_failed(dir: &Path) {
    failed_set(|s| s.remove(&key(dir)));
}

pub(crate) fn has_failed(dir: &Path) -> bool {
    failed_set(|s| s.contains(&key(dir)))
}

// ---- bytes ----

impl Manifest {
    /// a generation that names no segment (tests of the cleanup)
    #[cfg(test)]
    pub(crate) fn for_tests() -> Manifest {
        Manifest {
            major: 2,
            generation: 1,
            epoch: NONE,
            hwm: NONE,
            version_counter: 0,
            next_seg: 1,
            dim: 3,
            metric: Metric::L2,
            graph_m: 16,
            ef_construction: 100,
            sq8: false,
            sq8_only: false,
            tomb_generation: 0,
            tomb_length: 0,
            tomb_crc: 0,
            tail_rows: 0,
            tail_length: 0,
            tail_crc: 0,
            entries: Vec::new(),
            raw: Vec::new(),
        }
    }

    /// The bytes of this manifest as this version writes them: major 2, minor 0 (`Manifest.encode`).
    pub(crate) fn encode(&self) -> Vec<u8> {
        let body = FIXED_BODY_2 + ENTRY_BYTES * self.entries.len();
        let mut b = Vec::with_capacity(body + 4);
        b.extend_from_slice(MAGIC);
        b.extend_from_slice(&MAJOR.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        b.extend_from_slice(&(body as u32).to_le_bytes());
        for v in [
            self.generation,
            self.epoch,
            self.hwm,
            self.version_counter,
            self.next_seg,
        ] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&self.dim.to_le_bytes());
        b.push(crate::writer::metric_code(self.metric));
        b.push(8); // id width
        b.push(0); // layer 0 layout: CSR
        b.push(u8::from(self.sq8) | (u8::from(self.sq8_only) << 1));
        b.extend_from_slice(&self.graph_m.to_le_bytes());
        b.extend_from_slice(&self.ef_construction.to_le_bytes());
        b.extend_from_slice(&self.tomb_generation.to_le_bytes());
        b.extend_from_slice(&self.tomb_length.to_le_bytes());
        b.extend_from_slice(&self.tomb_crc.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&self.tail_rows.to_le_bytes());
        b.extend_from_slice(&self.tail_length.to_le_bytes());
        b.extend_from_slice(&self.tail_crc.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for e in &self.entries {
            b.extend_from_slice(&e.segment_id.to_le_bytes());
            b.extend_from_slice(&e.n.to_le_bytes());
            b.extend_from_slice(&e.file_length.to_le_bytes());
            b.extend_from_slice(&e.header_crc.to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes());
            b.extend_from_slice(&e.ver_min.to_le_bytes());
            b.extend_from_slice(&e.ver_max.to_le_bytes());
        }
        debug_assert_eq!(b.len(), body);
        let crc = crc32c(&b);
        b.extend_from_slice(&crc.to_le_bytes());
        b
    }
}

/// The tombstone file of a generation: one bitmap per entry, `hidden[i]` in `(n + 63) / 64` words (`Manifest.encodeTombstones`).
pub(crate) fn encode_tombstones(
    generation: i64,
    entries: &[Entry],
    hidden: &[Vec<u64>],
) -> Vec<u8> {
    assert_eq!(hidden.len(), entries.len(), "one bitmap per segment");
    let mut b = Vec::new();
    b.extend_from_slice(TOMB_MAGIC);
    b.extend_from_slice(&TOMB_MAJOR.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    b.extend_from_slice(&generation.to_le_bytes());
    b.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (e, bits) in entries.iter().zip(hidden) {
        assert_eq!(
            bits.len() as u64,
            e.n.div_ceil(64),
            "bitmap of segment {}",
            e.segment_id
        );
        b.extend_from_slice(&e.segment_id.to_le_bytes());
        b.extend_from_slice(&e.n.to_le_bytes());
        for w in bits {
            b.extend_from_slice(&w.to_le_bytes());
        }
    }
    let crc = crc32c(&b);
    b.extend_from_slice(&crc.to_le_bytes());
    b
}

/// what a manifest of major 2 holds as the checksum of a tombstone file: every byte before its own CRC32C
pub(crate) fn tomb_checksum(tomb: &[u8]) -> u32 {
    crc32c(&tomb[..tomb.len() - 4])
}

// ---- the tail file ----

const TAIL_MAGIC: &[u8; 8] = b"TVTAIL01";
const TAIL_MAJOR: u16 = 1;
const TAIL_MINOR: u16 = 1;
const TAIL_HELD_FROM_MINOR: u16 = 1;
const TAIL_HEADER: usize = 40;
const TAIL_MAX_HEADER: usize = 4096;

/// The rows of a tail file, in the order of their versions. `vecs` holds `dim` floats per row.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TailRows {
    pub(crate) ids: Vec<i64>,
    pub(crate) vers: Vec<i64>,
    pub(crate) vecs: Vec<f32>,
    /// the vectors are in stored form already (a file of minor 1 or later); a file of minor 0 holds them as the host passed them
    pub(crate) held: bool,
}

impl TailRows {
    pub(crate) fn len(&self) -> usize {
        self.ids.len()
    }
}

/// The bytes of a tail file, and the CRC32C of every byte after its header, which the manifest holds (`TailFile.write`).
pub(crate) fn encode_tail(generation: i64, dim: usize, rows: &TailRows) -> (Vec<u8>, u32) {
    let n = rows.len();
    assert!(n > 0 && rows.vecs.len() == n * dim, "a tail file has rows");
    let mut b = Vec::with_capacity(TAIL_HEADER + n * (16 + 4 * dim));
    b.extend_from_slice(TAIL_MAGIC);
    b.extend_from_slice(&TAIL_MAJOR.to_le_bytes());
    b.extend_from_slice(&TAIL_MINOR.to_le_bytes());
    b.extend_from_slice(&(TAIL_HEADER as u32).to_le_bytes());
    b.extend_from_slice(&generation.to_le_bytes());
    b.extend_from_slice(&(n as u64).to_le_bytes());
    b.extend_from_slice(&(dim as u32).to_le_bytes());
    let header_crc = crc32c(&b);
    b.extend_from_slice(&header_crc.to_le_bytes());
    for id in &rows.ids {
        b.extend_from_slice(&id.to_le_bytes());
    }
    for v in &rows.vers {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for x in &rows.vecs {
        b.extend_from_slice(&x.to_bits().to_le_bytes());
    }
    let crc = crc32c(&b[TAIL_HEADER..]);
    (b, crc)
}

/// The rows of the tail file that `m` names, after the checks of its header and its length; their CRC32C is compared with the manifest's
/// before anything is returned, and the versions must increase strictly from at least 1 to at most the version counter (`TailFile.read`).
pub(crate) fn read_tail(dir: &Path, m: &Manifest) -> Result<TailRows, Error> {
    let name = tail_name(m.generation);
    let path = dir.join(&name);
    let raw = match fs::read(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(Error::corrupt(
                "MANIFEST",
                format!("tail file {name} is missing"),
            ));
        }
        other => other.map_err(Error::io(&path))?,
    };
    let bad = |message: String| Error::corrupt("TAIL", message);
    if raw.len() as u64 != m.tail_length {
        return Err(bad(format!(
            "tail file {name} has {} bytes, the manifest says {}",
            raw.len(),
            m.tail_length
        )));
    }
    if raw.len() < TAIL_HEADER {
        return Err(bad(format!("tail file {name} is too short")));
    }
    if &raw[..8] != TAIL_MAGIC {
        return Err(bad(format!("bad tail magic in {name}")));
    }
    let header = le_u32(&raw, 12) as usize;
    if header < TAIL_HEADER || header > TAIL_MAX_HEADER.min(raw.len()) {
        return Err(bad(format!("bad tail header length {header}")));
    }
    if crc32c(&raw[..header - 4]) != le_u32(&raw, header - 4) {
        return Err(bad("CRC32C mismatch in the tail header".to_string()));
    }
    let major = u16::from_le_bytes([raw[8], raw[9]]);
    let minor = u16::from_le_bytes([raw[10], raw[11]]);
    if !(1..=TAIL_MAJOR).contains(&major) {
        return Err(Error::Unsupported(format!(
            "tail format major version {major} is not supported (this reader supports {TAIL_MAJOR})"
        )));
    }
    let (generation, rows, dim) = (
        le_u64(&raw, 16),
        le_u64(&raw, 24),
        u64::from(le_u32(&raw, 32)),
    );
    if generation != m.generation as u64 || rows != m.tail_rows || dim != u64::from(m.dim) {
        return Err(bad(format!(
            "tail file {name} does not belong to this manifest: generation {generation}, {rows} rows of dimension {dim}"
        )));
    }
    let per_row = 16 + 4 * dim;
    let body = (raw.len() - header) as u64;
    if rows < 1
        || rows > (i32::MAX - 8) as u64
        || !body.is_multiple_of(per_row)
        || body / per_row != rows
    {
        return Err(bad(format!(
            "tail file {name} has {body} bytes of rows, which are not {rows} rows"
        )));
    }
    if crc32c(&raw[header..]) != m.tail_crc {
        return Err(bad(format!("CRC32C mismatch in {name}")));
    }
    let (n, dim) = (rows as usize, dim as usize);
    let at = |i: usize| header + 8 * i;
    let ids: Vec<i64> = (0..n).map(|i| le_u64(&raw, at(i)) as i64).collect();
    let vers: Vec<i64> = (0..n).map(|i| le_u64(&raw, at(n + i)) as i64).collect();
    let base = header + 16 * n;
    let vecs: Vec<f32> = (0..n * dim)
        .map(|i| f32::from_bits(le_u32(&raw, base + 4 * i)))
        .collect();
    let mut last = 0;
    for &v in &vers {
        if v <= last || v > m.version_counter {
            return Err(bad(format!(
                "tail version {v} after {last} does not fit the version counter {}",
                m.version_counter
            )));
        }
        last = v;
    }
    Ok(TailRows {
        ids,
        vers,
        vecs,
        held: minor >= TAIL_HELD_FROM_MINOR,
    })
}

// ---- flush and cleanup ----

/// flushes the directory; a failure is remembered (`Manifest.flushDir`)
pub(crate) fn flush_dir(fs: &dyn Fs, dir: &Path) -> Result<(), Error> {
    fs.sync_dir(dir).map_err(|e| {
        mark_failed(dir);
        Error::Io {
            path: dir.to_path_buf(),
            source: e,
        }
    })
}

/// Flushes the manifest, the tombstone file and the tail file of `m`, then the directory: for a generation that this process did not publish
/// itself, whose writer may have been killed after the rename (`Manifest.flush`). The segment files are not flushed again.
pub(crate) fn flush(fs: &dyn Fs, dir: &Path, m: &Manifest) -> Result<(), Error> {
    let mut names = vec![manifest_name(m.generation), tomb_name(m.tomb_generation)];
    if m.tail_rows > 0 {
        names.push(tail_name(m.generation));
    }
    for name in names {
        let path = dir.join(name);
        fs.sync_file(&path).map_err(|e| {
            mark_failed(dir);
            Error::Io { path, source: e }
        })?;
    }
    flush_dir(fs, dir)
}

/// Deletes every file of this format in the directory that `live` does not name: older and newer manifests, retired segment files, old
/// tombstone and tail files and temporary files. Files of other names stay. Before the first delete the directory is flushed, unless the
/// caller has just published `live` (`published`): that publish flushed it after its rename (`Manifest.gc`, #226). Returns how many files
/// were deleted.
pub(crate) fn gc(
    fs: &dyn Fs,
    dir: &Path,
    live: &Manifest,
    published: bool,
) -> Result<usize, Error> {
    let mut keep: HashSet<String> = HashSet::new();
    keep.insert(manifest_name(live.generation));
    keep.insert(tomb_name(live.tomb_generation));
    if live.tail_rows > 0 {
        keep.insert(tail_name(live.generation));
    }
    for e in &live.entries {
        keep.insert(segment_name(e.segment_id));
    }
    let mut deleted = 0;
    for entry in fs::read_dir(dir).map_err(Error::io(dir))? {
        let entry = entry.map_err(Error::io(dir))?;
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if keep.contains(name) || (generation_file(name).is_none() && segment_file(name).is_none())
        {
            continue;
        }
        // a segment file that this process wrote and that waits for a checkpoint to name it (`PendingSegments`)
        if let Some(Some(id)) = segment_file(name)
            && crate::pending::holds(&crate::pending::key(dir), id)
        {
            continue;
        }
        let path = entry.path();
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            continue;
        }
        if deleted == 0 && !published {
            flush_dir(fs, dir)?;
        }
        match fs.remove(&path) {
            Ok(true) => deleted += 1,
            Ok(false) => {}
            // Windows refuses to delete a file that is mapped, as Java's gc finds; the file stays for a later checkpoint or open
            Err(_) if cfg!(windows) && segment_file(name).is_some() => {}
            Err(e) => return Err(Error::io(&path)(e)),
        }
    }
    Ok(deleted)
}
