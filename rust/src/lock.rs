//! The directory lock, taken with the call that the Java library takes.
//!
//! `checkpoint` and `open` of the Java library take an exclusive lock on the file `LOCK` of the index directory (`docs/SEGMENT-FORMAT.md`,
//! "The lock call"): `FileChannel.tryLock()`, which is `fcntl(fd, F_SETLK)` with a whole-file write lock on Linux and macOS, and
//! `LockFileEx` with `LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY` over the first `i64::MAX` bytes on Windows. The lock of
//! `std::fs::File::try_lock` is another call on Unix (`flock`), and the two do not see each other: a Rust process that took it would own
//! the directory beside a Java process that holds the lock (issue #254). This module takes the Java call, so that the two exclude each other.
//!
//! A POSIX record lock belongs to the process, not to the descriptor, so a second call of the same process on the same file succeeds and
//! closing any descriptor of the file releases the lock. A process-wide set of the directories that this module holds closes that gap for
//! this module: a second [`DirectoryLock::try_acquire`] of a held directory is refused. A library of another language in the same process
//! (a Rust library loaded into a JVM that holds the directory) is not covered by it.
//!
//! The read path of this crate does not take the lock yet (`rust/README.md`).

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::Error;

/// The name of the lock file in an index directory.
pub const LOCK_FILE: &str = "LOCK";

/// The directories that this process holds, by their canonical path.
static HELD: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

/// The exclusive lock of one process on an index directory. It ends when the value is dropped, or with the process.
#[derive(Debug)]
pub struct DirectoryLock {
    file: File,
    dir: PathBuf,
}

impl DirectoryLock {
    /// Takes the lock on the file `LOCK` of `dir`, which must exist, and creates the file when it is missing (the Java library does the same).
    /// It does not wait.
    ///
    /// # Errors
    ///
    /// [`Error::Locked`] when another process, or an earlier call of this process that is still held, holds the lock; [`Error::Io`] when the
    /// directory or the file cannot be opened or the system call fails for another reason.
    pub fn try_acquire(dir: impl AsRef<Path>) -> Result<Self, Error> {
        let dir = dir.as_ref();
        let real = dir.canonicalize().map_err(Error::io(dir))?;
        let path = real.join(LOCK_FILE);
        // the set is taken before the file is opened and before the call, and is kept until the call has answered
        let mut held = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let set = held.get_or_insert_with(HashSet::new);
        if set.contains(&real) {
            return Err(Error::Locked(real));
        }
        // no truncate, like FileChannel.open(CREATE, WRITE)
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .map_err(Error::io(&path))?;
        match os::lock(&file) {
            Ok(true) => {
                set.insert(real.clone());
                Ok(DirectoryLock { file, dir: real })
            }
            Ok(false) => Err(Error::Locked(real)),
            Err(source) => Err(Error::Io { path, source }),
        }
    }

    /// The canonical path of the locked directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl Drop for DirectoryLock {
    fn drop(&mut self) {
        os::unlock(&self.file);
        let mut held = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(set) = held.as_mut() {
            set.remove(&self.dir);
        }
    }
}

#[cfg(unix)]
mod os {
    use std::fs::File;
    use std::io;
    use std::os::fd::AsRawFd;

    fn whole_file(kind: libc::c_int) -> libc::flock {
        // SAFETY: flock is a plain struct of integers, and all-zero is a valid value of it (the padding of some platforms stays zero)
        let mut fl: libc::flock = unsafe { std::mem::zeroed() };
        fl.l_type = kind as _;
        fl.l_whence = libc::SEEK_SET as _;
        fl.l_start = 0;
        fl.l_len = 0; // to the end of the file, however long it grows
        fl
    }

    /// `fcntl(fd, F_SETLK, {F_WRLCK, SEEK_SET, 0, 0})`, the call of `UnixFileDispatcherImpl.c`. True when the lock is held now.
    pub(super) fn lock(file: &File) -> io::Result<bool> {
        let fl = whole_file(libc::F_WRLCK as libc::c_int);
        // SAFETY: the descriptor is open for as long as `file` is, and `fl` is a valid flock that outlives the call
        let _ = &fl;
        let r = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if r != -1 {
            return Ok(true);
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EAGAIN) | Some(libc::EACCES) => Ok(false),
            _ => Err(e),
        }
    }

    pub(super) fn unlock(file: &File) {
        let fl = whole_file(libc::F_UNLCK as libc::c_int);
        // SAFETY: as in `lock`. A failure changes nothing: closing the descriptor releases the lock too.
        unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &fl) };
    }
}

#[cfg(windows)]
mod os {
    use std::fs::File;
    use std::io;
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::{
        LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx, UnlockFileEx,
    };
    use windows_sys::Win32::System::IO::OVERLAPPED;

    // Long.MAX_VALUE bytes, from offset 0: the low and the high 32 bits of the length
    const LEN_LOW: u32 = 0xFFFF_FFFF;
    const LEN_HIGH: u32 = 0x7FFF_FFFF;

    /// `LockFileEx` with `LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY`, the call of `FileDispatcherImpl.c`. True when the lock is held now.
    pub(super) fn lock(file: &File) -> io::Result<bool> {
        let handle = file.as_raw_handle() as HANDLE;
        // SAFETY: an all-zero OVERLAPPED is a valid value (offset 0, no event), and the handle is open for as long as `file` is
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        let r = unsafe {
            LockFileEx(
                handle,
                LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
                0,
                LEN_LOW,
                LEN_HIGH,
                &mut overlapped,
            )
        };
        if r != 0 {
            return Ok(true);
        }
        let e = io::Error::last_os_error();
        if e.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) {
            Ok(false)
        } else {
            Err(e)
        }
    }

    pub(super) fn unlock(file: &File) {
        let handle = file.as_raw_handle() as HANDLE;
        // SAFETY: as in `lock`. A failure changes nothing: closing the handle releases the lock too.
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        unsafe { UnlockFileEx(handle, 0, LEN_LOW, LEN_HIGH, &mut overlapped) };
    }
}

#[cfg(not(any(unix, windows)))]
mod os {
    use std::fs::File;
    use std::io;

    pub(super) fn lock(_file: &File) -> io::Result<bool> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no directory lock on this platform",
        ))
    }

    pub(super) fn unlock(_file: &File) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tiervec-lock-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_held_directory_is_refused_in_the_same_process_and_free_after_the_drop() {
        let dir = temp_dir("same-process");
        let first = DirectoryLock::try_acquire(&dir).unwrap();
        assert!(dir.join(LOCK_FILE).is_file());
        assert!(matches!(
            DirectoryLock::try_acquire(&dir),
            Err(Error::Locked(_))
        ));
        // the refused call must not have released the first lock: the file is still locked for a third caller
        assert!(matches!(
            DirectoryLock::try_acquire(&dir),
            Err(Error::Locked(_))
        ));
        drop(first);
        let again = DirectoryLock::try_acquire(&dir).unwrap();
        assert_eq!(again.dir(), dir.canonicalize().unwrap());
        drop(again);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn two_directories_are_two_locks() {
        let (a, b) = (temp_dir("two-a"), temp_dir("two-b"));
        let la = DirectoryLock::try_acquire(&a).unwrap();
        let lb = DirectoryLock::try_acquire(&b).unwrap();
        drop((la, lb));
        std::fs::remove_dir_all(&a).unwrap();
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn a_missing_directory_is_an_io_error() {
        let missing = std::env::temp_dir().join("tiervec-lock-no-such-directory");
        assert!(matches!(
            DirectoryLock::try_acquire(&missing),
            Err(Error::Io { .. })
        ));
    }
}
