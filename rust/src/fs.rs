//! The file operations of a publish, behind one trait (`docs/RUST-WRITE-PATH-DESIGN.md`, "Checkpoint and crash recovery").
//!
//! A checkpoint changes a directory only through [`Fs`]: write a file, flush a file, rename, flush a directory, remove, make a directory.
//! [`StdFs`] does them with the standard library. A test that wants to cut a publish short, or to see which flushes a publish asks for and in
//! which order, passes its own [`Fs`] (a wrapper that fails at the n-th operation, or one that records every operation, as the file system
//! of `SimulatedFsCrashTest` does in the Java build). Reads are not behind the trait: they never change a directory.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

/// The writes of a publish. Each call is one operation of the file system; none of them flushes anything but the one that is named for it.
pub trait Fs: Send + Sync {
    /// Writes `bytes` to a file that is not flushed. With `fresh` the name must be free (`CREATE_NEW`, as `SegmentWriter` writes a segment);
    /// without it a file of that name is truncated and written again (the tombstone file, the tail file and the temporary manifest).
    fn write_file(&self, path: &Path, bytes: &[u8], fresh: bool) -> io::Result<()>;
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

    fn sync_file(&self, path: &Path) -> io::Result<()> {
        OpenOptions::new().write(true).open(path)?.sync_all()
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    #[cfg(unix)]
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        File::open(dir)?.sync_all()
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
    /// step 3a: the tombstone file, then the tail file, are written and flushed
    TailWritten,
    /// step 3b: the directory is flushed
    DirSyncedAfterSegments,
    /// step 4: the manifest is written under a temporary name
    ManifestTmpWritten,
    /// step 5: the temporary manifest is flushed
    ManifestTmpSynced,
    /// step 6: the manifest is renamed to its name: from here on the generation is the live one
    ManifestRenamed,
    /// step 7: the directory is flushed again
    DirSyncedAfterRename,
}

impl Step {
    /// every step, in the order of a publish
    pub const ALL: [Step; 7] = [
        Step::SegmentsWritten,
        Step::TailWritten,
        Step::DirSyncedAfterSegments,
        Step::ManifestTmpWritten,
        Step::ManifestTmpSynced,
        Step::ManifestRenamed,
        Step::DirSyncedAfterRename,
    ];
}
