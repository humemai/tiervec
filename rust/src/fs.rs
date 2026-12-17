//! The file operations of a publish, behind one trait (`docs/RUST-WRITE-PATH-DESIGN.md`, "Checkpoint and crash recovery").
//!
//! A checkpoint changes a directory only through [`Fs`]: write a file, flush a file, rename, flush a directory, remove, make a directory.
//! [`StdFs`] does them with the standard library. A test that wants to cut a publish short, or to see which flushes a publish asks for and in
//! which order, passes its own [`Fs`] (a wrapper that fails at the n-th operation, or one that records every operation, as the file system
//! of `SimulatedFsCrashTest` does in the Java build). Reads are not behind the trait: they never change a directory.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

/// The writes of a publish. Each call is one operation of the file system; none of them flushes anything but the one that is named for it.
pub trait Fs: Send + Sync {
    /// Writes `bytes` to a file that is not flushed. With `fresh` the name must be free (`CREATE_NEW`, as `SegmentWriter` writes a segment);
    /// without it a file of that name is truncated and written again (the temporary generation file).
    fn write_file(&self, path: &Path, bytes: &[u8], fresh: bool) -> io::Result<()>;
    /// Writes `bytes` into a file that exists, at `offset`, which may be past its end (a hole reads as zeros until it is written). Not flushed. The
    /// generation file is written in parts (the tail rows through a buffer, then the head and the tombstones), never as one array.
    fn write_at(&self, path: &Path, offset: u64, bytes: &[u8]) -> io::Result<()>;
    /// Flushes the contents and the length of a file to disk (`FileChannel.force(true)`).
    fn sync_file(&self, path: &Path) -> io::Result<()>;
    /// Renames a file, replacing nothing that matters: a manifest is never overwritten (`ATOMIC_MOVE`).
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Flushes the names of a directory (`SegmentFormat.fsyncDir`). Nothing on Windows, where a directory cannot be opened for it.
    fn sync_dir(&self, dir: &Path) -> io::Result<()>;
    /// Removes a file; false when there was none.
    fn remove(&self, path: &Path) -> io::Result<bool>;
    /// Makes one directory, whose parent exists. An existing directory is not an error.
    fn create_dir(&self, path: &Path) -> io::Result<()>;
}

/// reads exactly `buf.len()` bytes at `offset`, whatever the platform
#[cfg(unix)]
pub(crate) fn read_exact_at(file: &fs::File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

/// reads exactly `buf.len()` bytes at `offset`, whatever the platform
#[cfg(windows)]
pub(crate) fn read_exact_at(
    file: &fs::File,
    mut buf: &mut [u8],
    mut offset: u64,
) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = file.seek_read(buf, offset)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buf = &mut buf[n..];
        offset += n as u64;
    }
    Ok(())
}

/// writes all of `buf` at `offset`, whatever the platform
#[cfg(unix)]
pub(crate) fn write_all_at(file: &fs::File, buf: &[u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, buf, offset)
}

/// writes all of `buf` at `offset`, whatever the platform
#[cfg(windows)]
pub(crate) fn write_all_at(file: &fs::File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = file.seek_write(buf, offset)?;
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

/// [`Fs`] on the file system of the operating system.
#[derive(Clone, Copy, Debug, Default)]
pub struct StdFs;

impl Fs for StdFs {
    fn write_file(&self, path: &Path, bytes: &[u8], fresh: bool) -> io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true);
        if fresh {
            options.create_new(true);
        } else {
            options.create(true).truncate(true);
        }
        let mut file = options.open(path)?;
        if let Err(e) = file.write_all(bytes) {
            // a segment that could not be written completely is removed, as `SegmentWriter` does; the other files are overwritten by the next try
            drop(file);
            if fresh {
                let _ = fs::remove_file(path);
            }
            return Err(e);
        }
        Ok(())
    }

    fn write_at(&self, path: &Path, offset: u64, bytes: &[u8]) -> io::Result<()> {
        write_all_at(&OpenOptions::new().write(true).open(path)?, bytes, offset)
    }

    fn sync_file(&self, path: &Path) -> io::Result<()> {
        OpenOptions::new().write(true).open(path)?.sync_all()
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    #[cfg(unix)]
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        fs::File::open(dir)?.sync_all()
    }

    #[cfg(not(unix))]
    fn sync_dir(&self, _dir: &Path) -> io::Result<()> {
        Ok(())
    }

    fn remove(&self, path: &Path) -> io::Result<bool> {
        match fs::remove_file(path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        match fs::create_dir(path) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
            _ => Ok(()),
        }
    }
}

/// The steps of a publish at which a hook is called, in order; the names are those of `FaultHook.Step` in the Java build
/// (`docs/SEGMENT-FORMAT.md`, "Publish").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Step {
    /// steps 1 and 2: the segment files that the generation names are written and flushed
    SegmentsWritten,
    /// step 3: the generation file (manifest, tombstones and tail rows) is written under a temporary name
    ManifestTmpWritten,
    /// step 4: the temporary file is flushed
    ManifestTmpSynced,
    /// step 5: the file is renamed to its name: from here on the generation is the live one
    ManifestRenamed,
    /// step 6: the directory is flushed
    DirSyncedAfterRename,
}

impl Step {
    /// every step, in the order of a publish
    pub const ALL: [Step; 5] = [
        Step::SegmentsWritten,
        Step::ManifestTmpWritten,
        Step::ManifestTmpSynced,
        Step::ManifestRenamed,
        Step::DirSyncedAfterRename,
    ];
}

/// Replaces the file at `path` with what `fill` writes, so that a failure or a crash at any point leaves the old file as it was.
///
/// `fill` writes into a temporary file in the same directory (same file system, so the rename is atomic). The temporary file is flushed, renamed
/// over `path` (which keeps the permissions of the file it replaces), and the directory is flushed. When `fill` or any step before the rename
/// fails, the temporary file is removed and `path` is untouched. An error from the final directory flush comes after the rename: `path` then
/// holds the new file, and the error says only that its name may not be durable yet.
pub(crate) fn atomic_write<F>(path: &Path, fill: F) -> io::Result<()>
where
    F: FnOnce(&mut io::BufWriter<fs::File>) -> io::Result<()>,
{
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the path has no file name"))?;
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let mut tmp_name = name.to_os_string();
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    tmp_name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let tmp = dir.join(tmp_name);
    let result = (|| {
        let old = fs::metadata(path).ok();
        let mut open = OpenOptions::new();
        open.write(true).create_new(true);
        // a replaced file keeps its permissions, from the first byte (no wider window than the file it replaces)
        #[cfg(unix)]
        if let Some(meta) = &old {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            open.mode(meta.permissions().mode());
        }
        let file = open.open(&tmp)?;
        let mut w = io::BufWriter::new(file);
        fill(&mut w)?;
        w.flush()?;
        if let Some(meta) = &old {
            w.get_ref().set_permissions(meta.permissions())?;
        }
        w.get_ref().sync_all()?;
        drop(w);
        fs::rename(&tmp, path)?;
        StdFs.sync_dir(dir)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
