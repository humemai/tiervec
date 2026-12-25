//! `checkpoint`: a tier written to a directory as a generation, and the lock that the tier keeps on the directory.
//!
//! The steps are the eight of `docs/SEGMENT-FORMAT.md`, "Publish". A checkpoint with nothing to record does nothing (#226): a checkpoint of a
//! tier that has not changed since its last one writes no generation, flushes only what an `open` has not flushed yet, and runs the cleanup.
//! Every change of a directory goes through [`Fs`], and a hook is called after each step of a publish, so that a test can cut a publish short
//! at any step or record the order of the flushes.
//!
//! The tiers of one process do not share a directory. The lock is taken by `open` and by the first `checkpoint` into a directory and kept
//! until `close` or the drop of the tier, and a second tier of the same process that opens or checkpoints into that directory gets
//! [`Error::Locked`], as a second process does. The rule needs no process-wide guard, and no reader of a directory depends on the other.

use std::io;
use std::path::{Path, PathBuf};

use super::*;
use crate::fs::{Fs, Step};
use crate::manifest::{self, Entry, TailRows};

/// the directory of a tier: its lock, and the generation that it last wrote or read
pub(super) struct Persist {
    dir: PathBuf,
    /// held for as long as the tier uses the directory
    #[allow(dead_code)]
    lock: DirectoryLock,
    /// `None` for a tier that was built cold from the host's records in this directory (`open` with a record source): it holds the lock and
    /// no generation has been written or read yet
    manifest: Option<Manifest>,
    /// whether the tier may write segment files into the directory: false for a cold tier whose directory holds a newer format, which it
    /// owns (the lock) and does not write into
    spills: bool,
    /// whether the generation file (manifest, tombstones and tail rows) and the directory of `manifest` are known to be flushed: true after our own
    /// publish, false for a generation that `open` read (its writer may have been killed before its last flush)
    flushed: bool,
}

impl Persist {
    /// the directory of the tier and the first segment id that no manifest of it names
    pub(super) fn spill(&self) -> (PathBuf, i64) {
        (
            self.dir.clone(),
            self.manifest.as_ref().map_or(1, |m| m.next_seg),
        )
    }

    pub(super) fn opened(lock: DirectoryLock, manifest: Manifest) -> Persist {
        Persist {
            dir: lock.dir().to_path_buf(),
            lock,
            manifest: Some(manifest),
            spills: true,
            flushed: false,
        }
    }

    /// the directory of a tier that was built from the host's records and has written nothing there yet; `spills` false when the directory
    /// holds files of a newer format
    pub(super) fn cold(lock: DirectoryLock, spills: bool) -> Persist {
        Persist {
            dir: lock.dir().to_path_buf(),
            lock,
            manifest: None,
            spills,
            flushed: false,
        }
    }

    /// gives the lock of the directory back, for the open that goes cold after it read a generation
    pub(super) fn into_lock(self) -> DirectoryLock {
        self.lock
    }
}

/// what a checkpoint did
enum Outcome {
    /// a new generation, and the file id of each segment in it
    Published(Manifest, Vec<i64>),
    /// the live generation was the state of the tier; whether its files are flushed now
    Unchanged(bool),
}

fn io_error(path: &Path) -> impl Fn(io::Error) -> Error + '_ {
    move |source| Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

impl Writer {
    /// whether a build may write its segment into the directory of the tier (a tier without a directory, or one that must not write there,
    /// builds on the heap)
    pub(super) fn spills(&self) -> bool {
        self.persist.as_ref().is_some_and(|p| p.spills)
    }

    /// the rows of the tails (the frozen one that a failed seal left behind, and the active one) in the order of their versions
    pub(super) fn tail_rows(&self) -> TailRows {
        let mut parts = Vec::new();
        parts.extend(self.frozen.as_ref().map(TailWriter::live_rows));
        parts.push(self.tail.live_rows());
        // the order of the versions, over the frozen tail and the active one: (part, row) sorted by version
        let mut order: Vec<(u64, usize, usize)> = parts
            .iter()
            .enumerate()
            .flat_map(|(p, r)| r.vers.iter().enumerate().map(move |(i, &v)| (v, p, i)))
            .collect();
        order.sort_by_key(|o| o.0); // stable: a tie stays in the order of the tails
        let mut out = TailRows {
            held: true,
            ..TailRows::default()
        };
        for (ver, p, i) in order {
            let r = &parts[p];
            let dim = r.vecs.len() / r.ids.len();
            out.ids.push(r.ids[i]);
            out.vers.push(ver as i64);
            out.vecs.extend_from_slice(&r.vecs[i * dim..(i + 1) * dim]);
        }
        out
    }

    /// the largest id that a segment (hidden copies included) or a tail holds; `NONE` when there is none, and always `NONE` outside an epoch
    pub(super) fn high_water(&self, tail: &TailRows) -> i64 {
        if self.epoch == NONE {
            return NONE;
        }
        let in_segments = self
            .segs
            .iter()
            .filter_map(|s| s.segment.ids.iter().copied().max())
            .max();
        in_segments
            .into_iter()
            .chain(tail.ids.iter().copied().max())
            .max()
            .unwrap_or(NONE)
    }
}

/// Makes the directory and the parents that it lacks, one level at a time, and flushes each new name into its parent. The name of the deepest
/// directory that was there already is flushed too, because a killed checkpoint may have made it (`SegmentFormat.createDirectoriesDurably`).
fn create_dirs_durably(fs: &dyn Fs, dir: &Path) -> Result<(), Error> {
    let parent_of = |p: &Path| match p.parent() {
        Some(q) if q.as_os_str().is_empty() => Some(PathBuf::from(".")),
        Some(q) => Some(q.to_path_buf()),
        None => None,
    };
    let mut missing = Vec::new();
    let mut deepest = dir.to_path_buf();
    while !deepest.is_dir() {
        missing.push(deepest.clone());
        match parent_of(&deepest) {
            Some(q) => deepest = q,
            None => break,
        }
    }
    for p in missing.iter().rev() {
        fs.create_dir(p).map_err(io_error(p))?;
        if let Some(q) = parent_of(p) {
            fs.sync_dir(&q).map_err(io_error(&q))?;
        }
    }
    if let Some(q) = parent_of(&deepest) {
        let _ = fs.sync_dir(&q); // a parent that may not be read: the name is left to whoever made the directory
    }
    Ok(())
}

impl TieredIndex {
    /// Checks what `open` does not read: the CRC32C of the vectors of every segment that is mapped (`open` reads no vector byte of a mapped
    /// segment, issue #716; a segment with its vectors on the heap checked them when it was read). Returns one line for each problem, and an
    /// empty list when there is none. It never fails for a damaged file. It reads every mapped vector once, so the cost follows the size of the
    /// vectors; a merge makes the same check of its inputs before it builds.
    pub fn verify(&self) -> Vec<String> {
        let segs = lock(&self.write).segs.clone();
        segs.iter()
            .filter_map(|p| {
                p.segment
                    .verify_vectors()
                    .err()
                    .map(|e| format!("segment of file {}: {e}", p.file_id()))
            })
            .collect()
    }

    /// Writes the tier to a directory as a generation (`TieredIndex.checkpoint`): one file per segment (a segment that the last checkpoint or
    /// `open` of this tier put in the directory is named again, not written again), and one generation file that holds the manifest, the
    /// tombstones (the rows that deletes and replaces hid) and the tail rows, written under a temporary name, flushed, renamed and followed by a
    /// flush of the directory: two flushes for a generation that reuses its segments (`docs/SEGMENT-FORMAT.md`, "Publish"). A process killed at any point leaves the
    /// generation before this call or the new one, and the next `open` removes the files that the new one does not name.
    ///
    /// The directory is made when it is missing, with its parents. The tier takes the lock of the directory (`Error::Locked`, nothing
    /// changed, when another process or tier holds it) and keeps it until `close`, or until a checkpoint into another directory succeeds.
    /// Writers wait while a checkpoint runs, and searches do not. When the directory is the one of the last checkpoint or `open` and the tier has
    /// not changed since, no generation is written ("A checkpoint with nothing to record").
    pub fn checkpoint(&self, dir: impl AsRef<Path>) -> Result<(), Error> {
        if let Some(t) = &self.inplace {
            self.check_open()?;
            return t.save(dir.as_ref());
        }
        self.checkpoint_with(dir, &StdFs, &|_| Ok(()))
    }

    /// `checkpoint` through a given file system, with `hook` called after each step of a publish: a hook that
    /// returns an error ends the publish there, as a kill would, and the error is the result of the call. For tests of crash safety.
    pub fn checkpoint_with(
        &self,
        dir: impl AsRef<Path>,
        fs: &dyn Fs,
        hook: &dyn Fn(Step) -> io::Result<()>,
    ) -> Result<(), Error> {
        let dir = dir.as_ref();
        let _turn = self.lock_work();
        let mut w = lock(&self.write);
        self.check_open()?;
        if !manifest::has_manifest(dir) {
            create_dirs_durably(fs, dir)?; // a first generation is not lost with its directory
        }
        let real = dir.canonicalize().map_err(io_error(dir))?;
        let mut old = w.persist.take();
        let same = old.as_ref().is_some_and(|p| p.dir == real);
        let spills = old.as_ref().is_none_or(|p| p.spills || p.dir != real);
        let (claim, cur, flushed, other) = match old.take() {
            Some(p) if p.dir == real => (p.lock, p.manifest, p.flushed, None),
            kept => match DirectoryLock::try_acquire(&real) {
                Ok(claim) => (claim, None, false, kept),
                Err(e) => {
                    w.persist = kept;
                    return Err(e);
                }
            },
        };
        let shape = (self.dim, self.metric);
        let result = publish_generation(&w, shape, &real, cur.as_ref(), flushed, fs, hook);
        let (manifest, flushed, written) = match result {
            Ok(Outcome::Published(done, ids)) => (done, true, Some(ids)),
            Ok(Outcome::Unchanged(flushed)) => {
                (cur.expect("unchanged has a generation"), flushed, None)
            }
            Err(e) => {
                // a manifest that was renamed names the files that a build wrote ahead (a mapped segment): they stay, whatever fails after the rename
                if let Ok((named, _)) = manifest::read_latest(&real) {
                    for part in w.segs.iter() {
                        if part.pending_in(&real)
                            && named.entries.iter().any(|x| x.segment_id == part.file_id())
                        {
                            part.name_pending();
                        }
                    }
                }
                // the tier keeps what it knew: the old directory, or this one as it was. A failed publish or flush may have renamed or lost
                // anything, so nothing is known to be flushed any more: the next publish flushes the directory before its rename
                w.persist = if same {
                    Some(Persist {
                        dir: real,
                        lock: claim,
                        manifest: cur,
                        spills,
                        flushed: false,
                    })
                } else {
                    other
                };
                return Err(e);
            }
        };
        let published = written.is_some();
        if let Some(ids) = written {
            for (part, id) in w.segs.iter().zip(ids) {
                part.set_file_id(id);
                part.name_pending(); // a manifest names the file now (a no-op for a segment that has none)
            }
        }
        w.persist = Some(Persist {
            dir: real.clone(),
            lock: claim,
            manifest: Some(manifest),
            spills: true,
            flushed,
        });
        drop(other); // the lock of the directory that the tier leaves
        let live = w
            .persist
            .as_ref()
            .and_then(|p| p.manifest.as_ref())
            .expect("set above");
        manifest::gc(fs, &real, live, published)?;
        Ok(())
    }

    /// the generation that the tier last wrote or read in its directory, `None` before a checkpoint or an `open` and after `close`
    pub fn persisted_generation(&self) -> Option<i64> {
        lock(&self.write)
            .persist
            .as_ref()
            .and_then(|p| p.manifest.as_ref())
            .map(|m| m.generation)
    }
}

/// under the work lock and the write lock: records the tier in the directory unless the directory already holds exactly that
fn publish_generation(
    w: &Writer,
    shape: (usize, Metric),
    dir: &Path,
    cur: Option<&Manifest>,
    flushed: bool,
    fs: &dyn Fs,
    hook: &dyn Fn(Step) -> io::Result<()>,
) -> Result<Outcome, Error> {
    let hidden: Vec<Vec<u64>> = w.segs.iter().map(|s| s.hidden_bits()).collect();
    let tail = w.tail_rows();
    let hwm = w.high_water(&tail);
    // the files of the last generation are the tier's own only while the newest manifest of the directory is byte for byte the one that it
    // wrote or read
    let cur = cur.filter(|c| manifest::is_newest(dir, &c.raw));
    if let Some(c) = cur
        && records(c, w, shape, hwm)
        && holds(dir, c, &hidden, &tail)
    {
        // nothing to record (#226): the live generation of the directory is the state of the tier
        if !flushed {
            manifest::flush(fs, dir, c)?; // an open read it: the process that wrote it may have been killed before its last flush
        }
        return Ok(Outcome::Unchanged(true));
    }
    if cur.is_none() {
        // a directory in a format that this version does not understand is not overwritten; damaged files are replaced by the new
        // generation and deleted by the cleanup after it
        if let Err(e @ (Error::Unsupported(_) | Error::Io { .. })) = manifest::read_latest(dir) {
            return Err(e);
        }
    }
    // before any segment file or generation file is written: a body that a reader refuses is never published
    manifest::check_body_cap(w.segs.len()).map_err(io_error(dir))?;
    let (high_gen, high_seg) = manifest::highest_on_disk(dir)?;
    let generation = high_gen.max(cur.map_or(0, |c| c.generation)) + 1;
    let mut next_seg = (high_seg + 1).max(cur.map_or(1, |c| c.next_seg));
    let mut entries: Vec<Entry> = Vec::with_capacity(w.segs.len());
    let mut ids = Vec::with_capacity(w.segs.len());
    for part in w.segs.iter() {
        let reuse = cur.and_then(|c| {
            let id = part.file_id();
            (id >= 0)
                .then(|| c.entries.iter().find(|e| e.segment_id == id).cloned())
                .flatten()
        });
        let entry = match reuse {
            Some(e) => e,
            None if part.pending_in(dir) => {
                // written when the segment was built, flushed and checked then (`PendingSegments`)
                let info = part.segment.info();
                Entry {
                    segment_id: part.file_id(),
                    n: info.n as u64,
                    file_length: info.file_length,
                    header_crc: info.header_crc,
                    ver_min: info.ver_min,
                    ver_max: info.ver_max,
                }
            }
            None => {
                let id = next_seg;
                let path = dir.join(manifest::segment_name(id));
                // a segment that was opened with mapped vectors did not check them (issue #716), and the new file gets a checksum of its own
                part.segment.verify_vectors()?;
                write_segment(fs, &path, &part.segment).map_err(io_error(&path))?;
                fs.sync_file(&path).map_err(io_error(&path))?;
                // the header of the file that was written: a segment whose codes were made in memory at open has an image that differs from the
                // file it was read from, and the manifest must name the length and the checksum of this one
                let info = crate::segment::SegmentInfo::inspect(&path)?;
                Entry {
                    segment_id: id,
                    n: info.n as u64,
                    file_length: info.file_length,
                    header_crc: info.header_crc,
                    ver_min: info.ver_min,
                    ver_max: info.ver_max,
                }
            }
        };
        next_seg = next_seg.max(entry.segment_id + 1);
        ids.push(entry.segment_id);
        entries.push(entry);
    }
    let g = &w.cfg.graph;
    let m = Manifest {
        generation,
        epoch: w.epoch,
        hwm,
        version_counter: w.counter as i64,
        next_seg,
        dim: shape.0 as u32,
        metric: shape.1,
        graph_m: g.m,
        ef_construction: g.ef_construction,
        sq8: g.sq8,
        sq8_only: g.sq8_only,
        tomb_generation: 0,
        tomb_length: 0,
        tomb_crc: 0,
        tail_rows: 0,
        tail_length: 0,
        tail_crc: 0,
        entries,
        raw: Vec::new(),
    };
    // the flush of the directory before the rename can be left out only when the generation that this one replaces is known to be durable: this
    // tier published or flushed it, it is still the newest, and nothing has failed since. Otherwise (the first generation of a directory, a
    // retry after a failed publish, the first checkpoint after an open) the names of the new segment files could be lost while the rename
    // survives, with no generation to fall back to
    let predecessor_durable = cur.is_some() && flushed;
    match publish(fs, dir, m, &hidden, &tail, predecessor_durable, hook) {
        Ok(done) => {
            manifest::clear_failed(dir); // every file of the new generation was written anew and flushed, segments that it reuses aside
            Ok(Outcome::Published(done, ids))
        }
        Err(e) => {
            manifest::mark_failed(dir);
            Err(e)
        }
    }
}

/// The new file of a segment, written a piece at a time so that a checkpoint holds no image of it (which for a million rows of codes is near
/// 1 GB). The first piece makes the file, so a small segment is one write.
fn write_segment(fs: &dyn Fs, path: &Path, segment: &Segment) -> io::Result<()> {
    const PIECE: usize = 1 << 20;
    let mut piece = Vec::new();
    let mut at = 0u64;
    let put = |piece: &mut Vec<u8>, at: &mut u64| {
        match *at {
            0 => fs.write_file(path, piece, true)?,
            from => fs.write_at(path, from, piece)?,
        }
        *at += piece.len() as u64;
        piece.clear();
        Ok::<(), io::Error>(())
    };
    let done = segment
        .emit_image(|chunk| {
            piece.extend_from_slice(chunk);
            if piece.len() >= PIECE {
                put(&mut piece, &mut at)?;
            }
            Ok(())
        })
        .and_then(|()| match piece.is_empty() {
            true => Ok(()),
            false => put(&mut piece, &mut at),
        });
    // as a single write does, a segment that could not be written completely is removed
    if done.is_err() && at > 0 {
        let _ = fs.remove(path);
    }
    done
}

/// the steps of `Manifest.publish`; the segment files are written already
fn publish(
    fs: &dyn Fs,
    dir: &Path,
    m: Manifest,
    hidden: &[Vec<u64>],
    tail: &TailRows,
    predecessor_durable: bool,
    hook: &dyn Fn(Step) -> io::Result<()>,
) -> Result<Manifest, Error> {
    let at = |step: Step| hook(step).map_err(io_error(dir));
    manifest::check_body_cap(m.entries.len()).map_err(io_error(dir))?;
    let g = m.generation;
    let fin = dir.join(manifest::manifest_name(g));
    if fin.exists() {
        return Err(Error::Io {
            path: fin,
            source: io::Error::new(io::ErrorKind::AlreadyExists, "the manifest exists"),
        });
    }
    at(Step::SegmentsWritten)?;
    for e in &m.entries {
        let path = dir.join(manifest::segment_name(e.segment_id));
        let len = std::fs::metadata(&path).map_err(io_error(&path))?.len();
        if len != e.file_length {
            return Err(Error::corrupt(
                "MANIFEST",
                format!(
                    "segment file {} has {len} bytes, the manifest says {}",
                    path.display(),
                    e.file_length
                ),
            ));
        }
    }
    let tomb = manifest::encode_tombstones(g, &m.entries, hidden);
    // the generation file is written in parts, never as one array: it is made empty, the tail section goes in through a buffer at its place after
    // the head and the tombstones (its length and CRC are only known when it has been written), then the head, then the tombstones (#612)
    let tmp = dir.join(format!("{}.tmp", manifest::manifest_name(g)));
    fs.write_file(&tmp, &[], false).map_err(io_error(&tmp))?;
    let tail_at = m.head_len() + tomb.len() as u64;
    let (tail_length, tail_crc) = if tail.len() == 0 {
        (0, 0)
    } else {
        manifest::stream_tail(g, m.dim as usize, tail, &mut |off, bytes| {
            fs.write_at(&tmp, tail_at + off, bytes)
        })
        .map_err(io_error(&tmp))?
    };
    let mut done = Manifest {
        tomb_generation: g,
        tomb_length: tomb.len() as u64,
        tomb_crc: manifest::tomb_checksum(&tomb),
        tail_rows: tail.len() as u64,
        tail_length,
        tail_crc,
        ..m
    };
    // one file for the whole generation: one flush of it and one of the directory, which is all that a publish asks of the disk besides
    // the segments (#331)
    let body = done.encode();
    fs.write_at(&tmp, 0, &body).map_err(io_error(&tmp))?;
    fs.write_at(&tmp, body.len() as u64, &tomb)
        .map_err(io_error(&tmp))?;
    at(Step::ManifestTmpWritten)?;
    fs.sync_file(&tmp).map_err(io_error(&tmp))?;
    at(Step::ManifestTmpSynced)?;
    if !predecessor_durable {
        fs.sync_dir(dir).map_err(io_error(dir))?;
    }
    fs.rename(&tmp, &fin).map_err(io_error(&fin))?;
    at(Step::ManifestRenamed)?;
    fs.sync_dir(dir).map_err(io_error(dir))?;
    at(Step::DirSyncedAfterRename)?;
    done.raw = body;
    Ok(done)
}

/// whether everything that a manifest of this tier would say, generation numbers aside, is what `m` says: the version counter, the epoch, the
/// same segment files in the same order, the fingerprint and the high-water id (`TieredIndex.records`)
fn records(m: &Manifest, w: &Writer, shape: (usize, Metric), hwm: i64) -> bool {
    let g = &w.cfg.graph;
    m.version_counter == w.counter as i64
        && m.epoch == w.epoch
        && m.entries.len() == w.segs.len()
        && w.segs
            .iter()
            .zip(&m.entries)
            .all(|(part, e)| part.file_id() == e.segment_id)
        && m.dim as usize == shape.0
        && m.metric == shape.1
        && (m.graph_m, m.ef_construction, m.sq8, m.sq8_only)
            == (g.m, g.ef_construction, g.sq8, g.sq8_only)
        && m.hwm == hwm
}

/// Whether the newest generation of the directory is `m`, its manifest is byte for byte what this version writes for it, every file it names
/// is there as it describes it, and the tombstones and the tail rows inside it are exactly `hidden` and `tail`: writing
/// it again would record nothing new. False for anything else, a file that cannot be read included, and a directory in which a publish or a
/// flush has failed (`Manifest.holds`). Nothing is written.
fn holds(dir: &Path, m: &Manifest, hidden: &[Vec<u64>], tail: &TailRows) -> bool {
    let g = m.generation;
    if m.tail_rows != tail.len() as u64 || manifest::has_failed(dir) {
        return false;
    }
    let same = || -> Result<bool, Error> {
        if manifest::highest_on_disk(dir)?.0 != g {
            return Ok(false); // another tier has published here, or a publish was cut off
        }
        let path = dir.join(manifest::manifest_name(g));
        if !manifest::file_is(dir, m, hidden, tail).map_err(io_error(&path))? {
            return Ok(false);
        }
        manifest::load(dir, g)?;
        Ok(true)
    };
    same().unwrap_or(false)
}

#[cfg(test)]
mod stream_tests {
    //! The tail section of a generation file is never held as one array (#612, review round 2). The buffer is made tiny, so that every kind of value
    //! crosses a buffer boundary, and the file must be the same bytes whatever the buffer. A tail section above 2^31 bytes is accepted by length
    //! arithmetic (a sparse file) and only the body is capped.

    use std::sync::Mutex;

    use super::*;
    use crate::fs::StdFs;

    const DIM: usize = 5;
    /// the buffer is one setting of the process: the tests that change it take turns
    static TURN: Mutex<()> = Mutex::new(());

    fn scratch(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/tmp/unit-stream")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// rows with random ids and random float bits, NaN payloads included
    fn rows(n: usize, seed: u64) -> TailRows {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        TailRows {
            ids: (0..n).map(|_| next() as i64).collect(),
            vers: (1..=n as i64).collect(),
            vecs: (0..n * DIM)
                .map(|_| f32::from_bits(next() as u32))
                .collect(),
            held: true,
        }
    }

    fn publish_rows(dir: &Path, tail: &TailRows) -> Manifest {
        let mut m = Manifest::for_tests();
        m.dim = DIM as u32;
        m.version_counter = tail.len() as i64;
        super::publish(&StdFs, dir, m, &[], tail, false, &|_| Ok(())).unwrap()
    }

    fn same(a: &TailRows, b: &TailRows) -> bool {
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        a.ids == b.ids && a.vers == b.vers && bits(&a.vecs) == bits(&b.vecs)
    }

    #[test]
    #[cfg_attr(miri, ignore = "files: Miri's isolation refuses the file system")]
    fn the_file_is_the_same_for_every_buffer_and_reads_back_across_the_boundaries() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let tail = rows(333, 7);
        let mut reference: Option<Vec<u8>> = None;
        for buf in [1 << 20, 8, 9, 12, 13, 40, 41, 64, 1000] {
            manifest::set_buffer_size(buf);
            let dir = scratch(&format!("buf{buf}"));
            let m = publish_rows(&dir, &tail);
            let file = std::fs::read(dir.join(manifest::manifest_name(1))).unwrap();
            assert_eq!(
                reference.get_or_insert_with(|| file.clone()),
                &file,
                "buffer {buf}"
            );
            assert_eq!(m.tail_length, manifest::tail_length(DIM, tail.len()));
            for read_buf in [8, 11, 4096, 1 << 20] {
                manifest::set_buffer_size(read_buf);
                let back = manifest::read_tail(&dir, &m).unwrap();
                assert!(
                    same(&tail, &back),
                    "written with {buf}, read with {read_buf}"
                );
                let (latest, _) = manifest::read_latest(&dir).unwrap();
                assert_eq!(
                    (latest.tail_rows, latest.tail_crc),
                    (m.tail_rows, m.tail_crc)
                );
            }
            manifest::set_buffer_size(buf);
            assert!(holds(&dir, &m, &[], &tail), "holds with buffer {buf}");
            assert!(!holds(&dir, &m, &[], &rows(333, 8)), "other rows");
        }
        manifest::set_buffer_size(1 << 20);
    }

    #[test]
    #[cfg_attr(miri, ignore = "files: Miri's isolation refuses the file system")]
    fn a_damaged_byte_is_found_whatever_the_buffer() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        manifest::set_buffer_size(13);
        let dir = scratch("damaged");
        let m = publish_rows(&dir, &rows(50, 3));
        let path = dir.join(manifest::manifest_name(1));
        let mut file = std::fs::read(&path).unwrap();
        let at = (m.raw.len() as u64 + m.tomb_length) as usize + 40 + 21;
        file[at] ^= 0x10;
        std::fs::write(&path, file).unwrap();
        let outcome = manifest::read_tail(&dir, &m);
        manifest::set_buffer_size(1 << 20);
        assert!(matches!(outcome, Err(Error::Corrupt { .. })));
    }

    #[cfg(unix)]
    #[test]
    #[cfg_attr(miri, ignore = "files: Miri's isolation refuses the file system")]
    fn a_tail_above_2_to_31_bytes_is_accepted_and_only_the_body_is_capped() {
        use crate::fs::write_all_at;
        let dir = scratch("big");
        let m = publish_rows(&dir, &rows(4, 1));
        let path = dir.join(manifest::manifest_name(1));
        let small = std::fs::read(&path).unwrap();
        let n: u64 = 60_000_000; // 60 M rows of dimension 5: 1.44 G bytes of vectors and 960 M bytes of ids and versions
        let len = manifest::tail_length(DIM, n as usize);
        assert!(len > 1 << 31, "the section is above 2^31 bytes: {len}");
        let big = Manifest {
            tail_rows: n,
            tail_length: len,
            tail_crc: 0,
            ..m.clone()
        };
        let head = big.encode();
        let tomb = &small[m.raw.len()..m.raw.len() + m.tomb_length as usize];
        std::fs::remove_file(&path).unwrap();
        let file = std::fs::File::create(&path).unwrap();
        write_all_at(&file, &head, 0).unwrap();
        write_all_at(&file, tomb, head.len() as u64).unwrap();
        write_all_at(
            &file,
            &manifest::tail_header_bytes(1, n, DIM),
            (head.len() + tomb.len()) as u64,
        )
        .unwrap();
        file.set_len((head.len() + tomb.len()) as u64 + len)
            .unwrap();
        // the header and the lengths only: no row is read
        let (loaded, _) = manifest::read_latest(&dir).unwrap();
        assert_eq!((loaded.tail_rows, loaded.tail_length), (n, len));
        // a body above the cap is refused before anything of it is read
        let capped = scratch("capped");
        let file = std::fs::File::create(capped.join(manifest::manifest_name(1))).unwrap();
        let mut frame = b"TVMAN001".to_vec();
        frame.extend_from_slice(&3u16.to_le_bytes());
        frame.extend_from_slice(&0u16.to_le_bytes());
        frame.extend_from_slice(&(65u32 << 20).to_le_bytes());
        write_all_at(&file, &frame, 0).unwrap();
        file.set_len(70 << 20).unwrap();
        match manifest::read_latest(&capped) {
            Err(Error::Corrupt { .. }) => {}
            other => panic!("expected a corrupt generation, got {:?}", other.map(|_| ())),
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "files: Miri's isolation refuses the file system")]
    fn a_manifest_above_the_body_cap_is_refused_before_anything_is_written() {
        let dir = scratch("cap");
        let old = publish_rows(&dir, &rows(4, 1));
        let before: Vec<String> = names(&dir);
        let mut m = Manifest::for_tests();
        m.dim = DIM as u32;
        m.generation = 2;
        // the cap is checked first: the entries name no segment file
        m.entries = (0..1_400_000)
            .map(|i| Entry {
                segment_id: i,
                n: 0,
                file_length: 0,
                header_crc: 0,
                ver_min: 0,
                ver_max: 0,
            })
            .collect();
        match super::publish(&StdFs, &dir, m, &[], &TailRows::default(), false, &|_| {
            Ok(())
        }) {
            Err(Error::Io { source, .. }) => {
                assert_eq!(source.kind(), io::ErrorKind::InvalidInput);
                assert!(
                    source.to_string().contains("above the 67108864 bytes"),
                    "{source}"
                );
            }
            other => panic!("expected a refusal, got {:?}", other.map(|_| ())),
        }
        assert_eq!(names(&dir), before, "nothing was created");
        let (open, _) = manifest::read_latest(&dir).unwrap();
        assert_eq!(open.generation, old.generation);
        // one entry fewer than the cap allows is not refused by the check
        assert!(manifest::check_body_cap(1_398_098).is_ok());
        assert!(manifest::check_body_cap(1_398_099).is_err());
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }
}

#[cfg(test)]
mod cap_tests {
    //! A checkpoint that the body cap refuses writes no segment file, and the generation before it still opens (#618).

    use crate::manifest::BODY_CAP_FOR_TESTS;
    use crate::{Config, Metric, SumOrder, TieredIndex};

    const DIM: usize = 4;

    fn files(dir: &std::path::Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    #[test]
    #[cfg_attr(miri, ignore = "files: Miri's isolation refuses the file system")]
    fn a_refused_checkpoint_writes_no_segment_file() {
        let root = std::env::temp_dir().join(format!("tiervec-cap618-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (other, fresh) = (root.join("other"), root.join("fresh"));
        let mut cfg = Config::defaults();
        cfg.build_threads = 1;
        cfg.small_limit = 0;
        let t = TieredIndex::create_with(DIM, Metric::L2, cfg.clone(), SumOrder::Scalar).unwrap();
        for id in 0..30 {
            t.add(id, &[id as f32, 1.0, 0.0, 0.0]).unwrap();
        }
        t.seal_now().unwrap();
        t.checkpoint(&other).unwrap();
        let before = files(&other);
        assert!(before.iter().any(|n| n.starts_with("seg-")), "{before:?}");
        for id in 30..60 {
            t.add(id, &[id as f32, 1.0, 0.0, 0.0]).unwrap();
        }
        t.seal_now().unwrap(); // a new segment: the refused checkpoint would write its file
        BODY_CAP_FOR_TESTS.with(|c| c.set(Some(0)));
        let refused = [
            t.checkpoint(&other),
            t.checkpoint(&other),
            t.checkpoint(&fresh),
        ];
        BODY_CAP_FOR_TESTS.with(|c| c.set(None));
        for r in refused {
            assert!(r.is_err(), "the cap refuses every checkpoint");
        }
        assert_eq!(
            files(&other),
            before,
            "no file of a refused checkpoint is left"
        );
        let fresh_files = files(&fresh);
        assert!(
            fresh_files
                .iter()
                .all(|n| !n.starts_with("seg-") && !n.starts_with("manifest-")),
            "{fresh_files:?}"
        );
        t.close();
        let back = TieredIndex::open_with(&other, cfg, SumOrder::Scalar).unwrap();
        assert_eq!(back.len(), 30);
        back.close();
        let _ = std::fs::remove_dir_all(&root);
    }
}
