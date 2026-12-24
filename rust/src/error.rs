use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

/// Why a file or a directory could not be read, or a search could not run.
#[derive(Debug)]
pub enum Error {
    /// The operating system refused to read a file or to list a directory.
    Io { path: PathBuf, source: io::Error },
    /// An integrity failure: a checksum, a length, a magic number, or a structure check failed. `section` names the part of the file.
    Corrupt { section: String, message: String },
    /// The files are intact as far as is known, but this reader does not understand them (a newer format, a tail file).
    Unsupported(String),
    /// The directory has no manifest file.
    NoManifest(PathBuf),
    /// An argument of a search does not fit the index.
    Argument(String),
    /// Another process holds the lock of the index directory, or this process already does (`DirectoryLock`).
    Locked(PathBuf),
    /// The tier is closed (`ClosedException` of Java).
    Closed,
    /// The files belong to another index definition than the one asked for (`MismatchException` of Java): another dimension, metric, `M` or
    /// `efConstruction`.
    Mismatch(String),
    /// A build was refused because the memory budget cannot hold it (`BuildRefusedException` of Java): the held bytes of the tier and the
    /// estimate of the build come to `needed`, and `room` is the budget. Nothing changed: the rows are still in the tail or in the segments.
    BuildRefused {
        what: String,
        needed: u64,
        room: u64,
    },
    /// A search stopped because its `SearchContext` said so (`SearchCancelledException`). The search has no result and changed nothing. A
    /// context that asked for it (`partial_wanted`) finds in `partial` the best hits, at most `k`, of the sources that were read to the end (over a host column of the SQLite adapter the sealed segments are one source)
    /// (empty otherwise); a vector of a source that was not read to the end can be better than every hit there.
    SearchCancelled { partial: Vec<crate::graph::Hit> },
}

impl Error {
    pub(crate) fn corrupt(section: &str, message: impl Into<String>) -> Self {
        Error::Corrupt {
            section: section.to_string(),
            message: message.into(),
        }
    }

    pub(crate) fn io(path: &Path) -> impl Fn(io::Error) -> Error + '_ {
        move |source| Error::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

/// the end of the `what` of a `BuildRefused` that the host's permit caused (the budget did not): such a refusal is a deferral with no `last_error`,
/// as in Java (`permit`)
pub(crate) const HOST_REFUSED: &str = " (the host refused the permit)";

impl Error {
    /// whether this is a refusal by the host's permit
    pub(crate) fn refused_by_host(&self) -> bool {
        matches!(self, Error::BuildRefused { what, .. } if what.ends_with(HOST_REFUSED))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Error::Corrupt { section, message } => write!(f, "{message} (section {section})"),
            Error::Unsupported(message) => write!(f, "{message}"),
            Error::NoManifest(dir) => write!(f, "no manifest in the directory {}", dir.display()),
            Error::Argument(message) => write!(f, "{message}"),
            Error::Closed => write!(f, "the index is closed"),
            Error::Mismatch(message) => write!(f, "{message}"),
            Error::BuildRefused { what, needed, room } => write!(
                f,
                "the memory budget is too small for {what}: the tier holds some bytes already and the build needs about {needed} bytes in all, and the budget is {room} bytes. Raise the budget (set_memory_budget), or merge or delete first"
            ),
            Error::SearchCancelled { .. } => write!(f, "the search context expired"),
            Error::Locked(dir) => write!(
                f,
                "the index directory {} is in use: its LOCK file is locked",
                dir.display()
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
