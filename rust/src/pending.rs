//! `PendingSegments` of the Java build: the segment ids of this process that are taken and that no manifest names yet, per directory.
//!
//! A tier with `vectorStorage MAPPED` writes the file of a segment when it builds it (the vectors are read from the file, so the file has to be
//! there), and no manifest names it until the next checkpoint. Until then the id is held here, so that the cleanup of a checkpoint or of an
//! `open` does not delete the file, and no other build of the process takes the id. A [`PendingFile`] is the hold: when the checkpoint has
//! named the file the hold is let go and the file stays; when the segment is dropped before that (a merge replaced it, or the tier was
//! dropped) the file is removed and the id is let go. Nothing is saved: after a crash the next `open` removes the files that no manifest names.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::error::Error;
use crate::manifest;

fn held() -> MutexGuard<'static, HashMap<PathBuf, BTreeSet<i64>>> {
    static HELD: OnceLock<Mutex<HashMap<PathBuf, BTreeSet<i64>>>> = OnceLock::new();
    HELD.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// the key of a directory: its real path, or the absolute path when it cannot be resolved
pub(crate) fn key(dir: &Path) -> PathBuf {
    dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf())
}

/// Takes a segment id of `dir`: at least `floor`, above every segment file in the directory and above every id taken there.
pub(crate) fn reserve(dir: &Path, floor: i64) -> Result<i64, Error> {
    let key = key(dir);
    let mut held = held();
    let mut id = floor.max(manifest::highest_on_disk(dir)?.1 + 1);
    if let Some(set) = held.get(&key)
        && let Some(&last) = set.last()
    {
        id = id.max(last + 1);
    }
    held.entry(key).or_default().insert(id);
    Ok(id)
}

pub(crate) fn release(key: &Path, id: i64) {
    let mut held = held();
    if let Some(set) = held.get_mut(key) {
        set.remove(&id);
        if set.is_empty() {
            held.remove(key);
        }
    }
}

pub(crate) fn holds(key: &Path, id: i64) -> bool {
    held().get(key).is_some_and(|s| s.contains(&id))
}

/// a segment file that this tier wrote and that no manifest names yet
pub(crate) struct PendingFile {
    key: PathBuf,
    path: PathBuf,
    id: i64,
    named: AtomicBool,
}

impl PendingFile {
    /// `id` has been reserved, and the file `path` is written
    pub(crate) fn new(dir: &Path, path: PathBuf, id: i64) -> PendingFile {
        PendingFile {
            key: key(dir),
            path,
            id,
            named: AtomicBool::new(false),
        }
    }

    pub(crate) fn id(&self) -> i64 {
        self.id
    }

    /// whether the file is in `dir` and no checkpoint has named it
    pub(crate) fn waits_in(&self, dir: &Path) -> bool {
        !self.named.load(Ordering::Acquire) && self.key == key(dir)
    }

    /// a manifest names the file now: it stays when the segment goes
    pub(crate) fn named(&self) {
        self.named.store(true, Ordering::Release);
        release(&self.key, self.id);
    }
}

impl Drop for PendingFile {
    fn drop(&mut self) {
        if !self.named.load(Ordering::Acquire) {
            // a segment that no manifest named: nothing else reads the file (the mapping is dropped first, a field before this one)
            let _ = std::fs::remove_file(&self.path);
        }
        release(&self.key, self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::StdFs;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tiervec-pending-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_id_is_above_the_floor_the_files_and_every_id_that_is_held() {
        let dir = temp("reserve");
        std::fs::write(dir.join(manifest::segment_name(5)), b"x").unwrap();
        let a = reserve(&dir, 1).unwrap();
        assert_eq!(a, 6, "above the file on disk");
        let b = reserve(&dir, 1).unwrap();
        assert_eq!(b, 7, "above the id that is held, though no file is there");
        let c = reserve(&dir, 40).unwrap();
        assert_eq!(c, 40, "the floor");
        assert!(holds(&key(&dir), 6) && holds(&key(&dir), 40));
        release(&key(&dir), 6);
        assert!(!holds(&key(&dir), 6) && holds(&key(&dir), 7));
        // another directory has its own ids
        let other = temp("reserve-other");
        assert_eq!(reserve(&other, 1).unwrap(), 1);
        release(&key(&dir), 7);
        release(&key(&dir), 40);
        release(&key(&other), 1);
        assert!(!holds(&key(&dir), 7));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[test]
    fn the_cleanup_keeps_a_held_file_and_removes_it_once_it_is_let_go() {
        let dir = temp("gc");
        let live = crate::manifest::Manifest::for_tests();
        let id = reserve(&dir, 1).unwrap();
        let path = dir.join(manifest::segment_name(id));
        std::fs::write(&path, b"segment").unwrap();
        let file = PendingFile::new(&dir, path.clone(), id);
        manifest::gc(&StdFs, &dir, &live, true).unwrap();
        assert!(path.exists(), "a held file is kept");
        assert!(file.waits_in(&dir));
        file.named(); // a manifest names it: the hold goes, and the file stays when the segment is dropped
        drop(file);
        assert!(path.exists());
        manifest::gc(&StdFs, &dir, &live, true).unwrap();
        assert!(
            !path.exists(),
            "a file that no manifest names and nobody holds is removed"
        );
        // an unnamed file goes with its segment
        let id = reserve(&dir, 1).unwrap();
        let path = dir.join(manifest::segment_name(id));
        std::fs::write(&path, b"segment").unwrap();
        drop(PendingFile::new(&dir, path.clone(), id));
        assert!(!path.exists() && !holds(&key(&dir), id));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
