//! The generation file of an index directory, read as the Java `Manifest` reads it: one file `manifest-<generation>.tvm` that holds the
//! manifest, then the tombstones, then the tail rows (format major 3; there is no reader for the older layout with a file for each).

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::fs::{Fs, read_exact_at};

use crate::crc32c::{Crc32c, crc32c};
use crate::error::Error;
use crate::segment::{Metric, SegmentInfo, le_u32, le_u64};

const MAGIC: &[u8; 8] = b"TVMAN001";
const TOMB_MAGIC: &[u8; 8] = b"TVTOMB01";
const MAJOR: u16 = 3;
const TOMB_MAJOR: u16 = 1;
const FIXED_BODY: usize = 124;
const ENTRY_BYTES: usize = 48;
/// the body of a manifest is read whole, so it is capped; the tombstones and the tail rows after it are not read whole and have no such cap
pub(crate) const MAX_BODY: usize = 64 << 20;
/// a tombstone section is read whole into one array
const MAX_TOMBSTONES: u64 = (i32::MAX - 8) as u64;
/// bytes of the buffer through which the tail rows are written and read: they are never one array (#612)
static BUFFER: AtomicUsize = AtomicUsize::new(1 << 20);

/// the size of the buffer of the tail rows, 8 bytes at least
pub(crate) fn buffer_size() -> usize {
    BUFFER.load(Ordering::Relaxed).max(8)
}

/// Refuses a manifest of `entries` segments whose body would be above [`MAX_BODY`]: a reader refuses such a body, so a generation like that must
/// never be published (a generation that the next open rejects loses the tier). Checked before anything is created or renamed.
pub(crate) fn check_body_cap(entries: usize) -> io::Result<()> {
    let body = FIXED_BODY as u64 + ENTRY_BYTES as u64 * entries as u64;
    #[cfg(test)]
    let cap = BODY_CAP_FOR_TESTS.with(|c| c.get()).unwrap_or(MAX_BODY);
    #[cfg(not(test))]
    let cap = MAX_BODY;
    if body > cap as u64 {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!(
                "the manifest of {entries} segments would have a body of {body} bytes, above the {cap} bytes that a reader accepts: nothing was published"
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// a lower cap for the calling thread, so that a test refuses a checkpoint without building `MAX_BODY / 48` segments (#618)
    pub(crate) static BODY_CAP_FOR_TESTS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// sets the buffer of the tail rows (tests make it tiny, so that every value crosses a buffer boundary)
#[cfg(test)]
pub(crate) fn set_buffer_size(n: usize) {
    BUFFER.store(n, Ordering::Relaxed);
}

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
    /// the bytes of the manifest part of the file that this was decoded from (not the tombstones and the tail after it); empty for a manifest that
    /// was built here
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

/// `raw` is the head of the generation file: the manifest body and its CRC, exactly; `file_len` is the length of the whole file
fn decode(raw: &[u8], file_len: u64) -> Result<Manifest, Error> {
    let bad = |message: &str| Error::corrupt("MANIFEST", message);
    if raw.len() < 20 {
        return Err(bad("manifest too short"));
    }
    if &raw[..8] != MAGIC {
        return Err(bad("bad manifest magic"));
    }
    // the body length and the CRC are checked before the version is believed, as in a segment header; the length of the whole file is
    // checked once the body has said how long the tombstones and the tail inside it are
    let body = le_u32(raw, 12) as usize;
    if !(16..=MAX_BODY).contains(&body) || body.checked_add(4) != Some(raw.len()) {
        return Err(bad("bad manifest length"));
    }
    if crc32c(&raw[..body]) != le_u32(raw, body) {
        return Err(bad("CRC32C mismatch"));
    }
    let major = u16::from_le_bytes([raw[8], raw[9]]);
    if major != MAJOR {
        return Err(Error::Unsupported(format!(
            "manifest format major version {major} is not supported (this reader supports only {MAJOR})"
        )));
    }
    let fixed = FIXED_BODY;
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
    let tail_rows = f.count()?;
    let tail_length = f.count()?;
    let tail_crc = f.u32()?;
    f.u32()?;
    if (tail_rows == 0) != (tail_length == 0) {
        return Err(bad("bad tail fields in the manifest"));
    }
    if tomb_generation != generation {
        return Err(bad(
            "the tombstones inside the file are those of another generation",
        ));
    }
    if tomb_length > MAX_TOMBSTONES
        || (body as u64 + 4)
            .checked_add(tomb_length)
            .and_then(|n| n.checked_add(tail_length))
            != Some(file_len)
    {
        return Err(bad("bad manifest length"));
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

/// The head of a generation file (the manifest body and its CRC, by the body length at offset 12, which is capped) and the length of the file.
fn read_head(file: &File, path: &Path) -> Result<(Vec<u8>, u64), Error> {
    let len = file.metadata().map_err(Error::io(path))?.len();
    if len < 20 {
        return Err(Error::corrupt("MANIFEST", "manifest too short"));
    }
    let mut frame = [0u8; 16];
    read_exact_at(file, &mut frame, 0).map_err(Error::io(path))?;
    let body = le_u32(&frame, 12) as usize;
    if !(16..=MAX_BODY).contains(&body) || (body as u64 + 4) > len {
        return Err(Error::corrupt("MANIFEST", "bad manifest length"));
    }
    let mut head = vec![0u8; body + 4];
    read_exact_at(file, &mut head, 0).map_err(Error::io(path))?;
    Ok((head, len))
}

pub(crate) fn load(dir: &Path, generation: i64) -> Result<(Manifest, Vec<Vec<u64>>), Error> {
    let path = dir.join(format!("manifest-{generation:020}.tvm"));
    let file = File::open(&path).map_err(Error::io(&path))?;
    let (head, len) = read_head(&file, &path)?;
    let m = decode(&head, len)?;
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
    let mut tomb = vec![0u8; m.tomb_length as usize];
    read_exact_at(&file, &mut tomb, m.raw.len() as u64).map_err(Error::io(&path))?;
    let hidden = parse_tombstones(&tomb, &m)?;
    if m.tail_rows > 0 {
        tail_header(&file, &path, &m)?; // the header and the lengths only: no row is read
    }
    Ok((m, hidden))
}

/// One bitmap per manifest entry, in entry order: bit `r & 63` of word `r >> 6` is set when row `r` is hidden. `raw` is the tombstone bytes
/// inside the generation file.
fn parse_tombstones(raw: &[u8], m: &Manifest) -> Result<Vec<Vec<u64>>, Error> {
    let bad = |message: &str| Error::corrupt("TOMBSTONES", message);
    if raw.len() as u64 != m.tomb_length
        || raw.len() < 4
        || crc32c(&raw[..raw.len() - 4]) != m.tomb_crc
    {
        return Err(bad("the tombstones do not match the manifest"));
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
    if crc32c(&raw[..end]) != le_u32(raw, end) {
        return Err(bad("CRC32C mismatch"));
    }
    if le_u64(raw, 12) != m.tomb_generation as u64 || le_u32(raw, 20) as usize != m.entries.len() {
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
        if !fits || le_u64(raw, at) != e.segment_id as u64 || le_u64(raw, at + 8) != e.n {
            return Err(bad("the bitmap of a segment is missing or does not match"));
        }
        at += 16;
        let bits: Vec<u64> = (0..words).map(|w| le_u64(raw, at + 8 * w)).collect();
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

/// `(manifest|tomb|tail)-<20 digits>.(tvm|tvd|tvt)` with an optional `.tmp` (the tomb and tail names are those of the old layout, which is
/// still deleted when found); the number, when it fits an `i64` (`Manifest.GEN_FILE`)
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

/// whether the newest generation file of the directory, valid or not, starts with exactly these bytes, the manifest part (`Manifest.isNewest`);
/// the tombstones and the tail rows after them are compared by `holds`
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
    newest.is_some_and(|g| {
        File::open(dir.join(manifest_name(g))).is_ok_and(|f| {
            let mut head = vec![0u8; bytes.len()];
            read_exact_at(&f, &mut head, 0).is_ok() && head == bytes
        })
    })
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

    /// the bytes of the head of a generation file: the manifest body and its CRC
    pub(crate) fn head_len(&self) -> u64 {
        (FIXED_BODY + ENTRY_BYTES * self.entries.len() + 4) as u64
    }

    /// The bytes of the manifest part of a generation file as this version writes them: major 3, minor 0 (`Manifest.encode`). The tombstones
    /// and the tail rows follow them in the file.
    pub(crate) fn encode(&self) -> Vec<u8> {
        let body = FIXED_BODY + ENTRY_BYTES * self.entries.len();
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

/// The tombstones of a generation, inside its file: one bitmap per entry, `hidden[i]` in `(n + 63) / 64` words (`Manifest.encodeTombstones`).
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

/// what the manifest holds as the checksum of the tombstones: every byte before its own CRC32C
pub(crate) fn tomb_checksum(tomb: &[u8]) -> u32 {
    crc32c(&tomb[..tomb.len() - 4])
}

// ---- the tail rows ----

const TAIL_MAGIC: &[u8; 8] = b"TVTAIL01";
const TAIL_MAJOR: u16 = 1;
const TAIL_MINOR: u16 = 1;
const TAIL_HELD_FROM_MINOR: u16 = 1;
const TAIL_HEADER: usize = 40;
const TAIL_MAX_HEADER: usize = 4096;

/// The rows of the tail, in the order of their versions. `vecs` holds `dim` floats per row.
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

/// the bytes of the tail section of `n` rows of `dim` floats: its header, then the ids, the versions and the vectors (`TailFile.length`)
pub(crate) fn tail_length(dim: usize, n: usize) -> u64 {
    TAIL_HEADER as u64 + n as u64 * (16 + 4 * dim as u64)
}

/// bytes that reach a sink through a buffer of fixed size, whatever the size of the values put in: the sections of the tail are never one array
struct Chunker<'a> {
    buf: Vec<u8>,
    cap: usize,
    at: u64,
    crc: Crc32c,
    sink: &'a mut dyn FnMut(u64, &[u8]) -> io::Result<()>,
}

impl Chunker<'_> {
    fn put(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let k = (self.cap - self.buf.len()).min(bytes.len());
            self.buf.extend_from_slice(&bytes[..k]);
            bytes = &bytes[k..];
            if self.buf.len() == self.cap {
                self.flush()?;
            }
        }
        Ok(())
    }
    fn flush(&mut self) -> io::Result<()> {
        if !self.buf.is_empty() {
            self.crc.update(&self.buf);
            (self.sink)(self.at, &self.buf)?;
            self.at += self.buf.len() as u64;
            self.buf.clear();
        }
        Ok(())
    }
}

/// the header of a tail section of `n` rows: its magic, version, length, generation, row count and dimension, and its own CRC32C
pub(crate) fn tail_header_bytes(generation: i64, n: u64, dim: usize) -> Vec<u8> {
    let mut h = Vec::with_capacity(TAIL_HEADER);
    h.extend_from_slice(TAIL_MAGIC);
    h.extend_from_slice(&TAIL_MAJOR.to_le_bytes());
    h.extend_from_slice(&TAIL_MINOR.to_le_bytes());
    h.extend_from_slice(&(TAIL_HEADER as u32).to_le_bytes());
    h.extend_from_slice(&generation.to_le_bytes());
    h.extend_from_slice(&n.to_le_bytes());
    h.extend_from_slice(&(dim as u32).to_le_bytes());
    let header_crc = crc32c(&h);
    h.extend_from_slice(&header_crc.to_le_bytes());
    h
}

/// Streams the tail section of a generation (the header, then the rows through a buffer) to `sink(offset in the section, bytes)` and returns its
/// length and the CRC32C of every byte after its header, which the manifest holds (`TailFile.write`). The bytes do not depend on the buffer.
pub(crate) fn stream_tail(
    generation: i64,
    dim: usize,
    rows: &TailRows,
    sink: &mut dyn FnMut(u64, &[u8]) -> io::Result<()>,
) -> io::Result<(u64, u32)> {
    let n = rows.len();
    assert!(n > 0 && rows.vecs.len() == n * dim, "a tail has rows");
    sink(0, &tail_header_bytes(generation, n as u64, dim))?;
    let cap = buffer_size();
    let mut c = Chunker {
        buf: Vec::with_capacity(cap),
        cap,
        at: TAIL_HEADER as u64,
        crc: Crc32c::new(),
        sink,
    };
    for id in &rows.ids {
        c.put(&id.to_le_bytes())?;
    }
    for v in &rows.vers {
        c.put(&v.to_le_bytes())?;
    }
    for x in &rows.vecs {
        c.put(&x.to_bits().to_le_bytes())?;
    }
    c.flush()?;
    Ok((c.at, c.crc.value()))
}

/// What the header of the tail section of `m` says, after the checks of its place and its header (the rows are not read): its length of header
/// and its minor version.
fn tail_header(file: &File, path: &Path, m: &Manifest) -> Result<(usize, u16), Error> {
    let name = manifest_name(m.generation);
    let from = m.raw.len() as u64 + m.tomb_length;
    let bad = |message: String| Error::corrupt("TAIL", message);
    if file.metadata().map_err(Error::io(path))?.len() != from + m.tail_length {
        return Err(bad(format!(
            "the tail of {name} is not where the manifest says"
        )));
    }
    if m.tail_length < TAIL_HEADER as u64 {
        return Err(bad(format!("the tail of {name} is too short")));
    }
    let mut raw = vec![0u8; TAIL_MAX_HEADER.min(m.tail_length as usize)];
    read_exact_at(file, &mut raw, from).map_err(Error::io(path))?;
    if &raw[..8] != TAIL_MAGIC {
        return Err(bad(format!("bad tail magic in {name}")));
    }
    let header = le_u32(&raw, 12) as usize;
    if header < TAIL_HEADER || header > raw.len() {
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
            "the tail of {name} does not belong to this manifest: generation {generation}, {rows} rows of dimension {dim}"
        )));
    }
    let per_row = 16 + 4 * dim;
    let body = m.tail_length - header as u64;
    if rows < 1
        || rows > (i32::MAX - 8) as u64
        || !body.is_multiple_of(per_row)
        || body / per_row != rows
    {
        return Err(bad(format!(
            "the tail of {name} has {body} bytes of rows, which are not {rows} rows"
        )));
    }
    Ok((header, minor))
}

/// reads `count` values of `width` bytes (at most 8) from `at` through `buf`, in order, feeding the CRC and `take`
fn read_values(
    file: &File,
    mut at: u64,
    count: usize,
    width: usize,
    buf: &mut [u8],
    crc: &mut Crc32c,
    mut take: impl FnMut(&[u8]),
) -> io::Result<u64> {
    let per = (buf.len() / width).max(1);
    let mut left = count;
    while left > 0 {
        let k = left.min(per);
        let chunk = &mut buf[..k * width];
        read_exact_at(file, chunk, at)?;
        crc.update(chunk);
        chunk.chunks_exact(width).for_each(&mut take);
        at += (k * width) as u64;
        left -= k;
    }
    Ok(at)
}

/// The rows of the tail that the generation file `m` names, after the checks of its header and its length; their CRC32C is compared with the
/// manifest's before anything is returned, and the versions must increase strictly from at least 1 to at most the version counter
/// (`TailFile.read`). The rows are read through a buffer, never as one array.
pub(crate) fn read_tail(dir: &Path, m: &Manifest) -> Result<TailRows, Error> {
    let name = manifest_name(m.generation);
    let path = dir.join(&name);
    let file = File::open(&path).map_err(Error::io(&path))?;
    let (header, minor) = tail_header(&file, &path, m)?;
    let bad = |message: String| Error::corrupt("TAIL", message);
    let (n, dim) = (m.tail_rows as usize, m.dim as usize);
    let mut buf = vec![0u8; buffer_size()];
    let mut crc = Crc32c::new();
    let io = Error::io(&path);
    let mut at = m.raw.len() as u64 + m.tomb_length + header as u64;
    let mut ids: Vec<i64> = Vec::with_capacity(n);
    at = read_values(&file, at, n, 8, &mut buf, &mut crc, |b| {
        ids.push(i64::from_le_bytes(b.try_into().expect("8 bytes")));
    })
    .map_err(&io)?;
    let mut vers: Vec<i64> = Vec::with_capacity(n);
    at = read_values(&file, at, n, 8, &mut buf, &mut crc, |b| {
        vers.push(i64::from_le_bytes(b.try_into().expect("8 bytes")));
    })
    .map_err(&io)?;
    let mut vecs: Vec<f32> = Vec::with_capacity(n * dim);
    read_values(&file, at, n * dim, 4, &mut buf, &mut crc, |b| {
        vecs.push(f32::from_bits(u32::from_le_bytes(
            b.try_into().expect("4 bytes"),
        )));
    })
    .map_err(&io)?;
    if crc.value() != m.tail_crc {
        return Err(bad(format!("CRC32C mismatch in {name}")));
    }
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

/// Whether the generation file of `m` in `dir` is, byte for byte, the file that this code writes for `m`'s manifest part, `hidden` and `tail`:
/// the head and the tombstones are compared by position, and the tail is written again through the buffer and compared by position as it goes
/// (`Manifest.holds`). Nothing is held whole, and nothing is written.
pub(crate) fn file_is(
    dir: &Path,
    m: &Manifest,
    hidden: &[Vec<u64>],
    tail: &TailRows,
) -> io::Result<bool> {
    let g = m.generation;
    let file = File::open(dir.join(manifest_name(g)))?;
    let head = m.encode();
    let tomb = encode_tombstones(g, &m.entries, hidden);
    let tail_len = if tail.len() == 0 {
        0
    } else {
        tail_length(m.dim as usize, tail.len())
    };
    if file.metadata()?.len() != head.len() as u64 + tomb.len() as u64 + tail_len {
        return Ok(false);
    }
    let same = |at: u64, want: &[u8]| -> io::Result<bool> {
        let mut got = vec![0u8; want.len()];
        read_exact_at(&file, &mut got, at)?;
        Ok(got == want)
    };
    if !same(0, &head)? || !same(head.len() as u64, &tomb)? {
        return Ok(false);
    }
    if tail.len() == 0 {
        return Ok(m.tail_rows == 0);
    }
    let base = (head.len() + tomb.len()) as u64;
    let mut differs = false;
    let mut sink = |off: u64, bytes: &[u8]| -> io::Result<()> {
        if !differs && !same(base + off, bytes)? {
            differs = true;
        }
        Ok(())
    };
    let (_, crc) = stream_tail(g, m.dim as usize, tail, &mut sink)?;
    Ok(!differs && crc == m.tail_crc)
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

/// Flushes the generation file of `m`, then the directory: for a generation that this process did not publish itself, whose writer may have
/// been killed after the rename (`Manifest.flush`). The segment files are not flushed again.
pub(crate) fn flush(fs: &dyn Fs, dir: &Path, m: &Manifest) -> Result<(), Error> {
    let path = dir.join(manifest_name(m.generation));
    fs.sync_file(&path).map_err(|e| {
        mark_failed(dir);
        Error::Io { path, source: e }
    })?;
    flush_dir(fs, dir)
}

/// Deletes every file of this format in the directory that `live` does not name: older and newer manifests, retired segment files, files of
/// the old layout (tombstones and tail) and temporary files. Files of other names stay. Before the first delete the directory is flushed, unless the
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
