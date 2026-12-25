//! tiervec, a tiered vector index over segment files (`docs/SEGMENT-FORMAT.md`).
//!
//! [`SealedIndex`] reads an index directory and does not change it. [`TieredIndex`] is the write path: `add`, `delete` and `apply` into a
//! flat tail, a search of the view as of a version, seals and merges into graph segments (`docs/DESIGN.md`), and `checkpoint` and `open` of a
//! directory. `TieredIndex` holds the directory lock; `SealedIndex` takes none, so see `rust/README.md` before you point it at a directory
//! that a running process may change. [`DirectoryLock`] takes the lock for a caller that needs it.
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
//!
//! The write path, in memory (the names are those of the Java `TieredIndex`):
//!
//! ```
//! use tiervec::{Batch, Config, IdVector, Metric, Scratch, SearchParams, TieredIndex};
//!
//! # fn main() -> Result<(), tiervec::Error> {
//! let tier = TieredIndex::create(3, Metric::L2, Config::defaults())?;
//! tier.add(7, &[1.0, 0.0, 0.0])?;
//! assert!(tier.delete(7)?);
//! tier.apply(&Batch::new(
//!     vec![IdVector { id: 8, v: vec![0.0, 1.0, 0.0] }],
//!     vec![7],
//! ))?;
//! let mut scratch = Scratch::new();
//! let hits = tier.search(&[0.0, 1.0, 0.0], &SearchParams::new(10, 200), &mut scratch)?;
//! assert_eq!(hits.len(), 1);
//! assert_eq!(hits[0].id, 8);
//! let view = tier.view()?; // answers as of its version, whatever is written after
//! tier.add(9, &[0.0, 1.0, 0.0])?;
//! assert_eq!(view.search(&[0.0, 1.0, 0.0], &SearchParams::new(10, 200), &mut scratch)?.len(), 1);
//! # Ok(())
//! # }
//! ```

mod build;
#[cfg(feature = "dist-count")]
#[doc(hidden)]
pub use build::distances;
mod config;
mod context;
mod crc32c;
mod effort;
mod error;
mod flat;
mod fs;
mod graph;
mod grow;
#[cfg(feature = "walk-count")]
pub use graph::walk_counts;
#[cfg(feature = "dist-count")]
pub use phase::take as take_parts;
mod heap_share;
mod host;
mod index;
mod intq8;
mod ivf;
mod kernel;
mod links;
mod lock;
mod manifest;
mod mapped;
mod pending;
#[cfg_attr(not(feature = "dist-count"), allow(dead_code))]
mod phase;
mod prefetch;
mod quantkernel;
mod rabitq;
mod rows;
mod segment;
mod source;
mod sq8mean;
#[cfg(feature = "sqlite")]
mod sqlite;
mod sync;
mod tail;
mod tiered;
mod trim;
mod view;
mod writer;

pub use config::{
    BuildPrecision, Config, DEFAULT_COMPACT_EF_SEARCH, Fingerprint, GraphParams, MergeMode, Quant,
    VectorStorage,
};
pub use context::{Freshness, POLL_INTERVAL, SearchContext, SearchResult};
pub use effort::{
    EFFORTS, MEASURE_MIN_ROWS, Measured, Probe, REMEASURE_SHARE, SAMPLE, TARGET, probe,
};
pub use error::Error;
pub use flat::{FlatIndex, Sq8Kernel};
pub use fs::{Fs, StdFs, Step};
pub use graph::{Hit, IdFilter, Scratch, SearchParams};
pub use heap_share::{process_limit, set_process_limit, total as heap_total};
pub use host::{
    BuildKind, CONTRACT_VERSION, Capability, ContractVersion, HostEnv, MetricSink, Permit,
    RecordSource, Task, capabilities, standalone,
};
pub use index::SealedIndex;
pub use ivf::{IvfIndex, IvfParams};
pub use kernel::SumOrder;
pub use lock::{DirectoryLock, LOCK_FILE};
pub use quantkernel::build_kernel_name;
pub use rabitq::{Rabitq, RabitqCodes, RabitqQuery, mean as rabitq_mean, rabitq_kernel_name};
pub use segment::{Metric, Section, Segment, SegmentInfo};
pub use source::VectorSource;
#[cfg(feature = "search-profile")]
pub use sqlite::profile;
#[cfg(feature = "sqlite")]
pub use sqlite::{
    DEFAULT_INSERT_LIMIT, HostPrecision, InsertStats, Maintained, MergePlan, SealPlan,
    SegmentStats, SqliteError, SqliteIndex, encode_fp16,
};
#[cfg(not(any(loom, shuttle)))]
pub use tiered::MergeWorker;
pub use tiered::{
    Batch, Health, IdVector, SealHook, SegmentLayout, Snapshot, Stats, TieredIndex, Work,
};
pub use view::View;
