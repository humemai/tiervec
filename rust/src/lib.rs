//! The sealed-segment read path of tiervec in Rust. This is a pilot (issue #71).
//!
//! It reads what the Java library writes (`docs/SEGMENT-FORMAT.md`): a segment file, or the sealed segments of an index directory with
//! the rows that its tombstone file hides. It searches them the way the Java library does, and its distance kernels add in the same
//! order as the Java kernels, so that ids and scores are equal bit for bit.
//!
//! It does not write, build, merge, or delete anything, it does not read a tail, and it takes no directory lock itself: see `rust/README.md`
//! before you point it at a directory that a running process may change. [`DirectoryLock`] takes the lock that the Java library takes, for a
//! caller that needs it.
//!
//! ```no_run
//! use tiervec::{Scratch, SealedIndex, SearchParams};
//!
//! # fn main() -> Result<(), tiervec::Error> {
//! let index = SealedIndex::open("index-directory")?;
//! let query = vec![0.0f32; index.dim()];
//! let mut scratch = Scratch::new();
//! let allow = |id: i64| id % 2 == 0;
//! let hits = index.search(&query, &SearchParams::new(10, 100).filter(&allow), &mut scratch)?;
//! # let _ = hits;
//! # Ok(())
//! # }
//! ```

mod crc32c;
mod error;
mod graph;
mod index;
mod kernel;
mod lock;
mod manifest;
mod segment;

pub use error::Error;
pub use graph::{Hit, IdFilter, Scratch, SearchParams};
pub use index::SealedIndex;
pub use kernel::SumOrder;
pub use lock::{DirectoryLock, LOCK_FILE};
pub use segment::{Metric, Section, Segment, SegmentInfo};
