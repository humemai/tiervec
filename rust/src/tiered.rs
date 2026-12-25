//! The in-memory write path of a tier: `TieredIndex.add`, `delete` and `apply`, and the search of the view that they publish.
//!
//! The semantics are those of the Java `TieredIndex` (docs/DESIGN.md, "Batches" and "Atomic swap of the segment list"; docs/HOST-CONTRACT.md
//! items 6 and 7). One mutex serializes the writers. A write takes a version from one counter, changes the parts that views share (a new slot in
//! the tail, the marks of hidden rows) in a way that no search can see before the publish, and then stores one new [`View`]. A batch makes all
//! of its changes and stores one view: a search sees all of the batch or none of it. A search takes no lock and never waits for a writer.
//!
//! `seal_now` turns the tail into a segment (docs/DESIGN.md, "Sealed HNSW segments"): the tail is frozen under the write lock, the graph is
//! built off it while searches and writes go on (a search reads both tails), and one swap publishes the segment. A worker thread or a host task
//! also seals when the tail is full or old (see `tiered/maintain.rs`).
//!
//! `checkpoint` writes the tier to a directory as a generation (docs/SEGMENT-FORMAT.md, "Publish"), `open` reads one back, with its tail, and a
//! tier that has a directory holds its lock until it is closed or dropped (see `persist.rs`).

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::build::{GraphBuilder, Pace, Packed, packed_params};
use crate::config::{Config, GraphParams, VectorStorage};
use crate::effort::{Carried, measured_segment};
use crate::error::Error;
use crate::fs::{Fs, StdFs};
use crate::graph::{Hit, Scratch, SearchParams};
use crate::host::{BuildKind, HostEnv, Permit};
use crate::index::{self, Generation, Part};
use crate::kernel::{Kernel, SumOrder};
use crate::lock::DirectoryLock;
use crate::manifest::{self, Manifest, NONE, TailRows};
use crate::mapped::Mapping;
use crate::pending::{self, PendingFile};
use crate::segment::{Metric, Segment};
use crate::sync::{
    Arc, AtomicBool, AtomicU32, AtomicU64, Cell, Mutex, MutexGuard, Ordering, lock, try_lock,
};
use crate::tail::TailWriter;
use crate::view::{SealedPart, SearchStats, View, stored_form};
use layout::Layout;
pub use maintain::{Health, SegmentLayout, Stats, Work};
use maintain::{Maint, Turn};
use merge::MergeOutcome;
pub use rebuild::Snapshot;

/// One raw vector with its id (`TieredIndex.IdVector`).
#[derive(Clone, Debug, PartialEq)]
pub struct IdVector {
    pub id: i64,
    pub v: Vec<f32>,
}

/// The changes of one committed host transaction (`TieredIndex.Batch`): adds first, in list order (a later add of an id replaces an earlier
/// one), then deletes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Batch {
    pub adds: Vec<IdVector>,
    pub deletes: Vec<i64>,
}

impl Batch {
    pub fn new(adds: Vec<IdVector>, deletes: Vec<i64>) -> Batch {
        Batch { adds, deletes }
    }
}

/// What `start` takes over: the sealed parts and the tail of a generation that was read, and the directory that holds them.
#[derive(Default)]
struct Start {
    parts: Vec<SealedPart>,
    tail: TailRows,
    live: usize,
    counter: u64,
    epoch: i64,
    persist: Option<persist::Persist>,
    /// the host, or `None` for a tier that runs on its own
    env: Option<std::sync::Arc<dyn HostEnv>>,
    /// whether the codes of the directory that was read are centered, decided; `None` for a new tier
    centered: Option<bool>,
}

/// A tail row is the only visible copy of its id and the newest one: the tail holds an id once, every copy of that id in a segment is older and
/// marked in the tombstones, and inside an epoch no id is above the high-water id. A tail that says otherwise was not written by a tier and
/// is refused (`checkTail` of Java).
fn check_tail(parts: &[Part], tail: &TailRows, m: &Manifest) -> Result<(), Error> {
    let mut seen = HashSet::with_capacity(tail.len());
    for (r, &id) in tail.ids.iter().enumerate() {
        if !seen.insert(id) {
            return Err(Error::corrupt(
                "TAIL",
                format!("the tail holds id {id} twice"),
            ));
        }
        if m.epoch != NONE && id > m.hwm {
            return Err(Error::corrupt(
                "TAIL",
                format!("the tail holds id {id} above the high-water id {}", m.hwm),
            ));
        }
        for p in parts {
            let Some(row) = p.segment.row_of(id) else {
                continue;
            };
            let hidden = p.hidden[row >> 6] >> (row & 63) & 1 != 0;
            let ver = p.segment.versions.as_ref().map_or(0, |v| v[row]);
            if !hidden || ver >= tail.vers[r] {
                return Err(Error::corrupt(
                    "TAIL",
                    format!(
                        "a segment holds a visible or a newer copy of id {id}, which the tail holds"
                    ),
                ));
            }
        }
    }
    Ok(())
}

pub(crate) mod layout;
/// what a load maps under `cfg` when AUTO does not choose: `MAPPED` leaves fp32 and the fp16 copy in the file. A segment that AUTO spills or
/// reopens in the compact layout takes `Mapping::Fp32`
fn mapping_of(cfg: &Config) -> Mapping {
    match cfg.vector_storage {
        VectorStorage::Mapped => Mapping::Full,
        _ => Mapping::Fp32,
    }
}

mod grow;
#[cfg(all(test, not(any(loom, shuttle))))]
mod grow_tests;
#[cfg(all(test, not(any(loom, shuttle))))]
mod kept_mean_tests;
mod maintain;
pub(crate) mod merge;
mod onebit;
#[cfg(all(test, not(any(loom, shuttle))))]
mod onebit_tests;
#[cfg(all(test, not(any(loom, shuttle))))]
mod packed_tests;
mod persist;
mod rebuild;
#[cfg(all(test, not(any(loom, shuttle))))]
#[path = "tiered/shared_chunks_tests.rs"]
mod shared_chunks_tests;
#[cfg(not(any(loom, shuttle)))]
mod worker;
#[cfg(not(any(loom, shuttle)))]
pub use worker::MergeWorker;

/// a row that a build reads where it lies (the tail that a seal froze, or the segment that a merge takes): id, version, vector in stored form
type RowRef<'a> = (i64, u64, &'a [f32]);

/// the vector of a row of a build, in stored form
trait RowVector {
    fn vector(&self) -> Cow<'_, [f32]>;
    /// the segment and row that the row comes from, when it comes from one
    fn source(&self) -> Option<(&Segment, usize)> {
        None
    }
}

impl RowVector for &[f32] {
    fn vector(&self) -> Cow<'_, [f32]> {
        Cow::Borrowed(self)
    }
}

/// a row of a segment that a merge takes. A row of an fp16 (or codes-only) segment is widened each time the build asks for it and dropped once
/// the builder has taken it, so that the merge holds no fp32 copy of the rows beside the one of the builder (issue #752)
#[derive(Clone, Copy)]
struct SegmentRow<'a>(&'a Segment, usize);

impl RowVector for SegmentRow<'_> {
    fn vector(&self) -> Cow<'_, [f32]> {
        self.0.row_vector(self.1)
    }
    fn source(&self) -> Option<(&Segment, usize)> {
        Some((self.0, self.1))
    }
}

/// The layer 0 neighbors that each row of `others` has in its own segment, as ordinals of a builder that holds `first` rows and takes `others`
/// next (`GraphBuilder::set_warm`): the neighbors that are not among `others` (hidden rows) are left out.
fn old_neighbors<V: RowVector>(others: &[(i64, u64, V)], first: usize) -> (Vec<usize>, Vec<u32>) {
    // per source segment, the ordinal of each of its rows that is among `others`
    let mut at: Vec<(*const Segment, Vec<u32>)> = Vec::new();
    for (i, other) in others.iter().enumerate() {
        let Some((seg, row)) = other.2.source() else {
            continue;
        };
        let key = std::ptr::from_ref(seg);
        let j = at.iter().position(|a| a.0 == key).unwrap_or_else(|| {
            at.push((key, vec![u32::MAX; seg.info().n]));
            at.len() - 1
        });
        at[j].1[row] = (first + i) as u32;
    }
    let mut off = Vec::with_capacity(others.len() + 1);
    let mut rows = Vec::new();
    off.push(0);
    for other in others {
        if let Some((seg, row)) = other.2.source()
            && let Some((_, map)) = at.iter().find(|a| a.0 == std::ptr::from_ref(seg))
        {
            rows.extend(
                seg.links0(row)
                    .iter()
                    .filter_map(|&v| map.get(v as usize).copied())
                    .filter(|&v| v != u32::MAX),
            );
        }
        off.push(rows.len());
    }
    (off, rows)
}

/// the kind of a build, for the budget
#[derive(Clone, Copy)]
enum Build {
    Seal,
    /// `whole`: one graph holds all the rows (an INSERT merge), so the build is not cut into segments of `row_cap` rows
    Merge {
        force: bool,
        whole: bool,
    },
}
/// a segment that a build made, and the file that it wrote for it (a tier with a directory and mapped vectors)
type Built = (Segment, Option<crate::pending::PendingFile>);

/// what the write lock guards
/// what a seal found at its admission
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sealed {
    Ran,
    /// there was nothing to seal
    Idle,
    /// an automatic seal that is no longer due once the write lock is held
    NotDue,
    /// the wait of an inline caller was over
    Cut,
}

type FrozenParts = (crate::tail::FrozenRows, Config, Layout, Permit);

// a value returned once per seal, never stored: the size of the variant does not matter
#[allow(clippy::large_enum_variant)]
enum Frozen {
    Ready(Option<FrozenParts>),
    NotDue,
    Cut,
}

struct Writer {
    /// the version of the last write
    counter: u64,
    tail: TailWriter,
    segs: Arc<Vec<Arc<SealedPart>>>,
    /// the tail that a seal is building a segment from, and the writes that hid its rows since (id, version)
    frozen: Option<TailWriter>,
    late: Vec<(i64, u64)>,
    live: usize,
    cfg: Config,
    /// the epoch of the host that a manifest holds (`Manifest.NONE` for a tier that never had one); kept as read, written as it was
    epoch: i64,
    /// the directory of the tier: its lock and the generation that it last wrote or read (see `persist.rs`)
    persist: Option<persist::Persist>,
    /// the writes that arrive while a snapshot rebuild runs, in arrival order, or `None` when none runs (see `rebuild.rs`)
    capture: Vec<(u64, Vec<Change>)>,
    /// the token of the next recording
    capture_next: u64,
}

/// one write that arrived during a rebuild: the adds with their vectors in stored form, and the deletes
struct Change {
    adds: Vec<(i64, Vec<f32>)>,
    deletes: Vec<i64>,
}

impl Writer {
    /// remembers a write for every rebuild that is recording; true when one is
    fn record(&mut self, adds: Vec<(i64, Vec<f32>)>, deletes: Vec<i64>) -> bool {
        if let Some((_, last)) = self.capture.split_last_mut() {
            for (_, log) in last {
                log.push(Change {
                    adds: adds.clone(),
                    deletes: deletes.clone(),
                });
            }
            self.capture
                .last_mut()
                .expect("one at least")
                .1
                .push(Change { adds, deletes });
            return true;
        }
        false
    }

    /// the body of `add` (`stored` is the tier's own copy of the vector, in stored form); no search sees it before the caller publishes
    fn add(&mut self, id: i64, stored: &[f32]) {
        self.counter += 1;
        let ver = self.counter;
        let in_active = self.tail.contains(id);
        self.tail.put(id, stored, ver); // 1. the new version of the id, in a new slot
        let in_frozen = self.hide_in_frozen(id, ver);
        let in_segment = hide_in_segments(&self.segs, id, ver); // 2. an add hides every older copy in the segments
        if !(in_active || in_frozen || in_segment) {
            self.live += 1;
        }
    }

    /// hides the copy of the id that the frozen tail holds, and remembers it for the segment that its seal makes; true when there was one
    fn hide_in_frozen(&mut self, id: i64, ver: u64) -> bool {
        let hid = self.frozen.as_mut().is_some_and(|f| f.remove(id, ver));
        if hid {
            self.late.push((id, ver));
        }
        hid
    }

    /// the body of `delete`; no search sees it before the caller publishes. True when the id was live.
    fn delete(&mut self, id: i64) -> bool {
        let in_active = self.tail.contains(id);
        let in_frozen = self.frozen.as_ref().is_some_and(|f| f.contains(id));
        if !(in_active || in_frozen || self.segs.iter().any(|s| s.has_visible(id))) {
            return false;
        }
        self.counter += 1;
        let ver = self.counter;
        if in_active {
            self.tail.remove(id, ver);
        }
        self.hide_in_frozen(id, ver);
        hide_in_segments(&self.segs, id, ver); // a delete hides every copy in the segments
        self.live -= 1;
        true
    }
}

/// hides every visible copy of the id in the segments at version `ver`; true when there was one
fn hide_in_segments(segs: &[Arc<SealedPart>], id: i64, ver: u64) -> bool {
    let mut was = false;
    for s in segs {
        was |= s.hide_id(id, ver);
    }
    was
}

/// A tier of vectors in memory: sealed segments from an opened directory, and a flat tail that takes the writes. `add`, `delete` and `apply`
/// change it; `search` and `view` read it. All take `&self`, so a tier is shared between threads by an `Arc`.
pub struct TieredIndex {
    dim: usize,
    metric: Metric,
    kernel: Kernel,
    order: SumOrder,
    view: Cell<View>,
    write: Mutex<Writer>,
    /// held by a seal from its freeze to its swap: one seal at a time, so there is one frozen tail at most (the work lock of Java)
    work: Mutex<()>,
    closed: AtomicBool,
    /// a budget that the caller set on the tier (`set_memory_budget`); the budget in force is the smaller of it and the budget of the host
    budget: AtomicU64,
    /// the host of the tier (`HostEnv`); the standalone environment for a tier that runs on its own
    env: std::sync::Arc<dyn HostEnv>,
    /// whether a host runs the tier (it creates no thread of its own); false for the standalone environment
    hosted: bool,
    /// the counters that the searches of this tier add to
    search_stats: std::sync::Arc<SearchStats>,
    /// what the segments and the tail rows hold, by the arithmetic of the segment limit (`heldBytesForLimit`), kept at each publish so that a
    /// reader of the limit takes no lock
    limit_held: AtomicU64,
    /// what this tier reports to `heap_share` (`HeapShare.Part`)
    share: crate::heap_share::Part,
    /// the bytes of its 1-bit records, reported apart
    records: crate::heap_share::Part,
    /// whether the segments are the ones that the last report counted (`sharedSegs` of Java), so that a change of segments is always reported
    shared_segs: Mutex<usize>,
    /// the settings that no call changes after the tier exists (`reconfigure` takes only search knobs): the tail, the age and the maintenance
    /// read them without the write lock, so a timed wait never waits for a writer that is busy with a batch
    fixed: Config,
    /// whether a frozen tail is held (a seal is building from it, or a failed seal left it), kept at each publish like `limit_held`
    frozen_held: AtomicBool,
    /// the background maintenance: its state, counters and retries (see `maintain.rs`)
    maint: Maint,
    /// why `open` with a record source built the tier from the records instead of reading files (see `rebuild.rs`)
    fallback: Option<Error>,
    /// the most rows per second that the graph build of a seal or a rebuild inserts, 0 for no cap (`sealRate` of Java)
    seal_rate: AtomicU32,
    /// a `close` that a callback of a build made left the lock of the directory to the end of that build (see `Turn`)
    release_at_turn_end: AtomicBool,
    /// the hooks of a seal (`setSealHooks`), see [`TieredIndex::set_seal_hooks`]
    seal_hooks: Mutex<(Option<SealHook>, Option<SealHook>)>,
    /// research: the graph that is edited in place holds every row, and the segments and the tail here stay empty (`graph.inPlace`)
    inplace: Option<crate::inplace::tier::Tier>,
}

/// a function that a test of a host runs at a step of a seal
pub type SealHook = std::sync::Arc<dyn Fn() + Send + Sync>;

impl TieredIndex {
    /// An empty tier with the summation order of a default JVM on this CPU.
    pub fn create(dim: usize, metric: Metric, cfg: Config) -> Result<TieredIndex, Error> {
        TieredIndex::create_with(dim, metric, cfg, SumOrder::jvm_default())
    }

    /// An empty tier whose scores add in the given order (`SumOrder::Scalar` for the scalar twins of Java).
    pub fn create_with(
        dim: usize,
        metric: Metric,
        cfg: Config,
        order: SumOrder,
    ) -> Result<TieredIndex, Error> {
        TieredIndex::create_env(dim, metric, cfg, order, None)
    }

    /// An empty tier that runs on a host (`new TieredIndex(dim, metric, cfg, env)`): the host's budget, its permits, and (with the host's
    /// executor) its threads. With [`crate::standalone`] it is the tier that `create` makes.
    pub fn create_in(
        dim: usize,
        metric: Metric,
        cfg: Config,
        env: std::sync::Arc<dyn HostEnv>,
    ) -> Result<TieredIndex, Error> {
        TieredIndex::create_env(dim, metric, cfg, SumOrder::jvm_default(), Some(env))
    }

    /// `create_in` with the summation order named.
    pub fn create_in_with(
        dim: usize,
        metric: Metric,
        cfg: Config,
        order: SumOrder,
        env: std::sync::Arc<dyn HostEnv>,
    ) -> Result<TieredIndex, Error> {
        TieredIndex::create_env(dim, metric, cfg, order, Some(env))
    }

    fn create_env(
        dim: usize,
        metric: Metric,
        cfg: Config,
        order: SumOrder,
        env: Option<std::sync::Arc<dyn HostEnv>>,
    ) -> Result<TieredIndex, Error> {
        if dim == 0 {
            return Err(Error::Argument("the dimension must be at least 1".into()));
        }
        TieredIndex::start(
            dim,
            metric,
            cfg,
            order,
            Start {
                epoch: NONE,
                env,
                ..Start::default()
            },
        )
    }

    /// Opens the newest valid generation of a directory (`TieredIndex.open`): it takes the lock of the directory first and keeps it until the
    /// tier is closed or dropped, so a second `open` or `checkpoint` of the directory, in this process or another, fails with
    /// [`Error::Locked`] and changes nothing. It reads every segment with every section checksummed, the tombstones and the tail rows of the generation file,
    /// deletes the files that the manifest does not name (the leftovers of a crashed publish), and goes on from the version counter, the
    /// hidden rows and the rows of the tail of the generation. A damaged generation is skipped for the next older one only when its manifest
    /// is damaged; a damaged segment or tail is [`Error::Corrupt`], a newer format [`Error::Unsupported`], another index definition
    /// [`Error::Mismatch`], a directory without a manifest [`Error::NoManifest`]. The dimension and the metric come from the manifest; the
    /// settings of the tail are the ones of `cfg`.
    pub fn open(dir: impl AsRef<Path>, cfg: Config) -> Result<TieredIndex, Error> {
        TieredIndex::open_with(dir, cfg, SumOrder::jvm_default())
    }

    /// `open` with the summation order named.
    pub fn open_with(
        dir: impl AsRef<Path>,
        cfg: Config,
        order: SumOrder,
    ) -> Result<TieredIndex, Error> {
        TieredIndex::open_env(dir.as_ref(), cfg, order, None)
    }

    /// `open` on a host (`TieredIndex.open(dir, cfg, env)`): under `vectorStorage AUTO` the layout of the segments is chosen by the budget
    /// of the host (see `docs/DESIGN.md`, "Memory budget and layout").
    pub fn open_in(
        dir: impl AsRef<Path>,
        cfg: Config,
        env: std::sync::Arc<dyn HostEnv>,
    ) -> Result<TieredIndex, Error> {
        TieredIndex::open_env(dir.as_ref(), cfg, SumOrder::jvm_default(), Some(env))
    }

    /// `open_in` with the summation order named.
    pub fn open_in_with(
        dir: impl AsRef<Path>,
        cfg: Config,
        order: SumOrder,
        env: std::sync::Arc<dyn HostEnv>,
    ) -> Result<TieredIndex, Error> {
        TieredIndex::open_env(dir.as_ref(), cfg, order, Some(env))
    }

    fn open_env(
        dir: &Path,
        cfg: Config,
        order: SumOrder,
        env: Option<std::sync::Arc<dyn HostEnv>>,
    ) -> Result<TieredIndex, Error> {
        if !dir.is_dir() {
            return Err(Error::Io {
                path: dir.to_path_buf(),
                source: std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "no such index directory",
                ),
            });
        }
        if cfg.graph.in_place {
            let tier = crate::inplace::tier::Tier::open(dir, &cfg)?;
            let (dim, metric) = (tier.dim(), tier.metric());
            let mut index = TieredIndex::create_env(dim, metric, cfg, order, env)?;
            index.inplace = Some(tier);
            return Ok(index);
        }
        let lock = DirectoryLock::try_acquire(dir)?; // before anything is read; a failed open drops it
        let (mut from, m) = Self::read_start(dir, &cfg, order, env)?;
        let (dim, metric) = (m.dim as usize, m.metric);
        from.persist = Some(persist::Persist::opened(lock, m));
        TieredIndex::start(dim, metric, cfg, order, from)
    }

    /// reads the newest valid generation of a directory into what `start` takes over, the lock of the directory aside (the caller holds it):
    /// the rows and hidden rows of the segments, the tail, and the manifest that it read
    fn read_start(
        dir: &Path,
        cfg: &Config,
        order: SumOrder,
        env: Option<std::sync::Arc<dyn HostEnv>>,
    ) -> Result<(Start, Manifest), Error> {
        let dim_of = |m: &Manifest| m.dim as usize;
        let automatic = Self::automatic(cfg);
        let budget = crate::heap_share::room_beside(
            env.as_ref().map_or(u64::MAX, |e| e.memory_budget_bytes()),
            crate::heap_share::total(),
        );
        // AUTO: the layout that the rows of the directory need in the room that is free now (`restore` of Java): compact when they do not fit
        // in fp32 on the heap, which reads the fp32 vectors of every segment mapped
        let compact = std::cell::Cell::new(false);
        let Generation {
            manifest: m,
            mut parts,
        } = index::read_generation(dir, order, &|m| {
            if automatic {
                // each segment is priced by the precision of its file (`VEC` or `VEC16`); a file that cannot be read is priced by the
                // configuration, and the load that follows reports it
                let mut rows = [m.tail_rows, 0, 0];
                for e in &m.entries {
                    let stored = crate::segment::SegmentInfo::inspect(
                        dir.join(manifest::segment_name(e.segment_id)),
                    )
                    .map(|i| i.fp16);
                    let at = match stored {
                        Ok(false) => 1,
                        Ok(true) => 2,
                        Err(_) => 0,
                    };
                    rows[at] += e.n;
                }
                compact.set(layout::wants_compact_stored(
                    cfg,
                    dim_of(m),
                    rows,
                    budget,
                    false,
                ));
                if compact.get() {
                    Mapping::Fp32
                } else {
                    Mapping::Heap
                }
            } else if cfg.vector_storage == VectorStorage::Mapped {
                Mapping::Full
            } else {
                Mapping::Heap
            }
        })?;
        let compact = compact.get();
        // the fp32 copy cannot be brought back from the codes, and a codes-only index is made on purpose: the mode is set when the index is created.
        // The manifest records it, so a checkpoint with no sealed segment (only a tail) is refused too
        if m.sq8_only != cfg.graph.sq8_only {
            return Err(Error::Mismatch(format!(
                "the checkpoint was made with graph.sq8Only {}, and this configuration has {}; the mode is set when the index is created, so open it with the stored setting or rebuild the index",
                m.sq8_only, cfg.graph.sq8_only
            )));
        }
        if let Some(p) = parts
            .iter()
            .find(|p| p.segment.info().sq8_only != cfg.graph.sq8_only)
        {
            return Err(Error::Mismatch(format!(
                "a segment is {}, and graph.sq8Only is {} in this configuration; the mode is set when the index is created",
                if p.segment.info().sq8_only {
                    "codes-only"
                } else {
                    "not codes-only"
                },
                cfg.graph.sq8_only
            )));
        }
        // An open `graph.sq8Centered` keeps what the segments were built with (issue #779): centered when all that have codes have a mean.
        // A directory with no codes yet says nothing, and is decided as a new index
        let held = parts
            .iter()
            .filter_map(|p| p.segment.sq8.as_ref())
            .map(|q| !q.mean.is_empty())
            .reduce(|a, b| a && b);
        let centered = cfg.graph.decide_centered(m.metric, held);
        if automatic {
            for p in &mut parts {
                // as `inOtherLayout` and relayout: compact makes codes for an fp32 segment only, AUTO does not map an fp16 copy and codes beside it grow the heap
                let codes = (compact && !p.segment.info().fp16) || cfg.graph.sq8;
                if codes && p.segment.sq8.is_none() {
                    // the file lacks the codes: they are made in memory from its vectors, as `g.as(g.vectors, true)` of Java does
                    p.segment.sq8 = Some(p.segment.quantized(centered));
                    p.segment.info.sq8 = true; // the graph walks them, as `walks_on_codes` asks
                } else if !codes && p.segment.sq8.is_some() {
                    // the file of a segment that came back from the compact layout still holds its codes; the tier does not ask for them, so they
                    // are dropped, as the open of Java does (`g.as(g.vectors, compact || gp.sq8())`), and a later relayout makes them again.
                    // in place: no image is built, so no second or third copy exists. `file_length` and `header_crc` stay those of the file that
                    // the manifest names and that a checkpoint reuses (a restored part keeps its file id, and the next open reads that file and
                    // drops the codes again); nothing compares them with the in-memory segment, and a relayout that writes a new file takes
                    // them from the file it wrote. Only the section table forgets the two sections of the codes, and `held_image_len` sizes a relayout permit
                    // without them.
                    p.segment.dropped_code_bytes = p
                        .segment
                        .info
                        .sections
                        .iter()
                        .filter(|s| {
                            s.id == crate::segment::SQ8_CODES
                                || s.id == crate::segment::SQ8_PARAMS
                                || s.id == crate::segment::SQ8_MEAN
                        })
                        .map(|s| s.length)
                        .sum();
                    p.segment.sq8 = None;
                    p.segment.info.sq8 = false;
                    p.segment.info.sections.retain(|s| {
                        s.id != crate::segment::SQ8_CODES
                            && s.id != crate::segment::SQ8_PARAMS
                            && s.id != crate::segment::SQ8_MEAN
                    });
                }
            }
        }
        if automatic {
            // the RaBitQ codes of the configuration: a file that lacks them, or has another width, gets them made in memory from its vectors
            // (the file stays as it is, and the next seal or merge writes the width of the configuration); none when the configuration has none
            for p in &mut parts {
                let want = cfg.graph.rabitq_bits;
                if p.segment.info.rabitq_bits != want {
                    p.segment.rabitq = p.segment.quantized_rabitq(want);
                    p.segment.info.rabitq_bits = p.segment.rabitq.as_ref().map_or(0, |_| want);
                }
            }
        }
        // a mixed directory opens (a release without the flat form seals layered segments beside flat ones), and merges build the configured form
        if !parts.is_empty()
            && parts
                .iter()
                .all(|p| p.segment.info().flat != cfg.graph.flat)
        {
            return Err(Error::Mismatch(format!(
                "the segments were made with graph.flat {}, and this configuration has {}; open the index with the form that it was made with",
                !cfg.graph.flat, cfg.graph.flat
            )));
        }
        if cfg.grows() {
            parts.iter_mut().for_each(|p| p.segment.cut_to_grow());
        }
        let standard = crate::config::GraphParams::defaults();
        if (m.graph_m != cfg.graph.m && cfg.graph.m != standard.m)
            || (m.ef_construction != cfg.graph.ef_construction
                && cfg.graph.ef_construction != standard.ef_construction)
        {
            return Err(Error::Mismatch(format!(
                "the persisted segments were built with M {} and efConstruction {}, not with M {} and efConstruction {}",
                m.graph_m, m.ef_construction, cfg.graph.m, cfg.graph.ef_construction
            )));
        }
        let tail = if m.tail_rows == 0 {
            TailRows::default()
        } else {
            manifest::read_tail(dir, &m)?
        };
        check_tail(&parts, &tail, &m)?;
        manifest::gc(&StdFs, dir, &m, false)?; // orphans: files of a crashed publish, older generations
        let counter = u64::try_from(m.version_counter)
            .map_err(|_| Error::corrupt("MANIFEST", "a negative version counter"))?;
        let live: usize = parts
            .iter()
            .map(|p| {
                p.segment.info().n
                    - p.hidden
                        .iter()
                        .map(|w| w.count_ones() as usize)
                        .sum::<usize>()
            })
            .sum::<usize>()
            + tail.len();
        let epoch = m.epoch;
        Ok((
            Start {
                parts: parts.into_iter().map(SealedPart::restored).collect(),
                tail,
                live,
                counter,
                epoch,
                persist: None,
                env,
                centered: Some(centered),
            },
            m,
        ))
    }

    fn start(
        dim: usize,
        metric: Metric,
        cfg: Config,
        order: SumOrder,
        from: Start,
    ) -> Result<TieredIndex, Error> {
        let inplace = match cfg.graph.in_place {
            true => Some(crate::inplace::tier::Tier::new(dim, metric, &cfg)?),
            false => None,
        };
        let Start {
            parts,
            tail: rows,
            live,
            counter,
            epoch,
            persist,
            env,
            centered,
        } = from;
        let env = env.unwrap_or_else(crate::host::standalone);
        cfg.validate()?;
        // every build of this tier reads the decided value
        let mut cfg = cfg;
        cfg.graph.sq8_centered = Some(cfg.graph.decide_centered(metric, centered));
        let kernel = Kernel::of(order);
        // as `list_budget`: a tier on a host has no budget of the caller yet
        let budget = if env.is_standalone() {
            u64::MAX
        } else {
            env.memory_budget_bytes()
        };
        let mut tail = TailWriter::configured(dim, metric, &cfg, budget, kernel);
        for (r, (&id, &ver)) in rows.ids.iter().zip(&rows.vers).enumerate() {
            let v = &rows.vecs[r * dim..(r + 1) * dim];
            // a file of minor 0 holds the vector as the host passed it, and `open` normalizes it
            let stored = if rows.held {
                v.to_vec()
            } else {
                stored_form(&kernel, metric, v)
            };
            tail.put(id, &stored, ver as u64);
        }
        let fixed = cfg.clone();
        let writer = Writer {
            counter,
            tail,
            segs: Arc::new(parts.into_iter().map(Arc::new).collect()),
            frozen: None,
            late: Vec::new(),
            live,
            cfg,
            epoch,
            persist,
            capture: Vec::new(),
            capture_next: 0,
        };
        let hosted = !env.is_standalone();
        let search_stats = std::sync::Arc::new(SearchStats::default());
        let index = TieredIndex {
            dim,
            metric,
            kernel: Kernel::of(order),
            order,
            view: Cell::new(Arc::new(View {
                at: counter,
                segs: Arc::clone(&writer.segs),
                tail: writer.tail.snapshot(),
                frozen: crate::tail::TailRef::empty(),
                live,
                seg_live: crate::view::seg_live(&writer.segs),
                dim,
                metric,
                kernel: Kernel::of(order),
                split_beam: writer.cfg.split_beam,
                hosted,
                stats: std::sync::Arc::clone(&search_stats),
            })),
            write: Mutex::new(writer),
            work: Mutex::new(()),
            closed: AtomicBool::new(false),
            budget: AtomicU64::new(u64::MAX),
            hosted,
            search_stats,
            env,
            limit_held: AtomicU64::new(0),
            share: crate::heap_share::Part::new(),
            records: crate::heap_share::Part::records(),
            shared_segs: Mutex::new(0),
            fixed,
            frozen_held: AtomicBool::new(false),
            maint: Maint::new(),
            fallback: None,
            seal_rate: AtomicU32::new(0),
            release_at_turn_end: AtomicBool::new(false),
            seal_hooks: Mutex::new((None, None)),
            inplace,
        };
        index
            .limit_held
            .store(Self::limit_held_by(&lock(&index.write)), Ordering::Release);
        // what a directory restored is held from now on: the others must leave room for it before the first write
        index.report_held(&lock(&index.write));
        // rows that were restored are a tail with an age from now on (a seal by age must not wait for the next write); an empty one has none
        index.maint.note_tail(index.view.load().tail.rows() == 0);
        Ok(index)
    }

    #[cfg(test)]
    pub(crate) fn inplace_index(&self) -> Option<Arc<crate::inplace::InplaceIndex>> {
        self.inplace.as_ref().map(|t| t.index())
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn metric(&self) -> Metric {
        self.metric
    }

    /// the live ids as of the last write
    pub fn len(&self) -> usize {
        if let Some(t) = &self.inplace {
            return t.len();
        }
        self.view.load().live
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// the version of the last write (the version of the current view)
    pub fn version(&self) -> u64 {
        self.view.load().at
    }

    pub fn segment_count(&self) -> usize {
        self.view.load().segs.len()
    }

    /// Sets the memory budget: the most bytes that the tier should own (see `docs/RUST-WRITE-PATH-DESIGN.md`, "Memory budget"). A seal or a
    /// merge whose build would take the tier above it is refused with [`Error::BuildRefused`] (a merge that is only due waits instead), and
    /// writes are never refused. `u64::MAX` is no limit, the default. The budget of a host
    /// (`HostEnv::memory_budget_bytes`) applies too, and the smaller of the two counts.
    pub fn set_memory_budget(&self, bytes: u64) {
        self.budget.store(bytes, Ordering::Release);
    }

    /// the memory budget in force
    pub fn memory_budget(&self) -> u64 {
        self.budget
            .load(Ordering::Acquire)
            .min(self.env.memory_budget_bytes())
    }

    /// The bytes that the tier owns now: the arrays of its segments (the fp32 vectors of a mapped segment are not counted), the marks of their
    /// rows, and the slots of the active and of the frozen tail (`bytesHeld` of Java).
    pub fn bytes_held(&self) -> u64 {
        Self::held_by(&lock(&self.write))
    }

    /// The rows of the sealed graphs, their layer 0 links and the longest list (measurements only, feature `dist-count`).
    #[cfg(feature = "dist-count")]
    #[doc(hidden)]
    pub fn link_stats(&self) -> (u64, u64, u64) {
        let w = lock(&self.write);
        let (mut rows, mut links, mut most) = (0, 0, 0);
        for p in w.segs.iter() {
            for r in 0..p.segment.info().n {
                let len = p.segment.links0(r).len() as u64;
                (rows, links, most) = (rows + 1, links + len, most.max(len));
            }
        }
        (rows, links, most)
    }

    fn held_by(w: &Writer) -> u64 {
        let segs: usize = w.segs.iter().map(|p| p.heap_bytes()).sum();
        let tails = w.tail.held_bytes() + w.frozen.as_ref().map_or(0, TailWriter::held_bytes);
        (segs + tails) as u64
    }

    /// An upper bound of the bytes that a build of `rows` rows adds to what the tier owns while it runs: the rows that it reads, the copy of the
    /// vectors in the builder, the arrays that it makes (at most `2 * M` links per row at layer 0 (`2 * M + 1` with the outside slot), a slack for the upper layers, the codes when
    /// the graph has them, the vectors unless `MAPPED`), and the bytes of the file that it writes, which are held as long as the arrays are.
    /// The bound counts rows, not scratch: every build `Work` (the single build thread too, and each extra thread of a parallel build with
    /// `buildThreads` above 1) holds a visited-stamp array that grows to about twice the largest row index it visited (4 bytes per entry), so
    /// up to about 8 bytes per row per thread, and the estimate leaves all of them out, as Java's `estimatedBuildBytes` does (its `GraphIndex`
    /// scratch has an `int[] stamp` per thread, 1,024 entries at the start, doubled as it grows). At 768 dimensions and `M` 16 that is at most
    /// about 0.12 percent of the estimate per thread; it matters only at small dimensions (about 4 to 5 percent at 4 threads for 8 dimensions
    /// and `M` 4, and a small build is dominated by the starting size).
    pub fn estimate_build_bytes(&self, rows: usize, cfg: &Config) -> u64 {
        let how = Layout {
            sq8: cfg.graph.sq8,
            mapped: cfg.vector_storage == VectorStorage::Mapped && !cfg.graph.sq8_only,
            fp16: cfg.graph.fp16,
            half_mapped: cfg.vector_storage == VectorStorage::Mapped && !cfg.graph.sq8_only,
            codes_only: cfg.graph.sq8_only,
            from_codes: layout::builds_from_codes(&cfg.graph),
        };
        self.estimate_in(rows, cfg, how) + self.one_bit_estimate(cfg, rows)
    }

    /// the estimate of a build in the layout `how`
    fn estimate_in(&self, rows: usize, cfg: &Config, how: Layout) -> u64 {
        let (n, dim, m) = (rows as u64, self.dim as u64, u64::from(cfg.graph.m));
        // a build from the codes holds no fp32 row, neither in the builder nor in its arrays and file (issue #784)
        let full = if how.from_codes { 0 } else { 4 * dim };
        let vectors = if how.mapped { 0 } else { full };
        let codes = if how.sq8 { dim + 12 } else { 0 };
        let arrays = n * (8 + 8 + 4 + 1 + vectors + codes + 4 * 2 * m + 4 + 8 + 8) + 8 * (n + 1);
        // the file image, which only a mapped build makes (a heap build's arrays become the segment): the vectors and arrays, and the header,
        // padding and footer of each file that the build writes
        let parts = if rows == 0 {
            0
        } else {
            rows.div_ceil(self.row_cap(cfg, how)) as u64
        };
        let file = if how.mapped {
            Self::file_image_bytes(n * full, arrays, parts)
        } else {
            0
        };
        n * (4 * dim + 16) + n * full + arrays + file
    }

    /// the bytes of the file image of a build: the vectors and the arrays, and the header, padding and footer of each of its `parts` files
    fn file_image_bytes(vectors: u64, arrays: u64, parts: u64) -> u64 {
        vectors + arrays + parts * crate::writer::MAX_FILE_OVERHEAD
    }

    /// the file image that a mapped build of `rows` rows holds while it writes its file (the segment stays beside the bytes). Java streams the
    /// file, so this is counted in the Rust admission only (#466).
    fn image_bytes(&self, rows: usize, cfg: &Config, how: Layout) -> u64 {
        let (n, dim, m) = (rows as u64, self.dim as u64, u64::from(cfg.graph.m));
        let codes = if how.sq8 { dim + 12 } else { 0 };
        let arrays = n * (8 + 8 + 4 + 1 + 4 * dim + codes + 4 * 2 * m + 4 + 8 + 8) + 8 * (n + 1);
        let parts = if rows == 0 {
            0
        } else {
            rows.div_ceil(self.row_cap(cfg, how)) as u64
        };
        Self::file_image_bytes(n * 4 * dim, arrays, parts)
    }

    /// Refuses a build of `rows` rows that does not fit, before the rows are copied, so a refused build allocates nothing (`doSeal` and
    /// `doMerge` of Java ask for the permit before they copy a vector). `w` is the locked writer.
    ///
    /// Under `vectorStorage AUTO` the rule is that of Java: a seal is never refused (it frees memory), and a merge is refused when even the
    /// smallest layout does not fit (`smallestBytes`), which a forced merge reports and a due one waits on; a due merge also waits while the bytes
    /// held plus its permit are above the budget. With `HEAP` or `MAPPED` the tier has no layout to fall back to, and the budget stands for the
    /// permit of the host: a build whose estimate takes the tier above it is refused, a seal too.
    ///
    /// `cfg` is the configuration from `pinned`, taken once before this call: the estimate and the build then use the same segment cap, even if
    /// the host moves its budget while it grants the permit.
    /// the bytes that a build of `rows` rows adds to what the tier holds: what the host is asked for (`permitBytes`)
    fn build_extra(&self, rows: usize, cfg: &Config, how: Layout, whole: bool) -> u64 {
        if Self::automatic(cfg) {
            let (dim, m) = (self.dim as u64, u64::from(cfg.graph.m));
            let n = rows as u64;
            let part = if whole {
                n
            } else {
                n.min(self.row_cap(cfg, how) as u64)
            };
            if how.mapped && n > 0 {
                how.build_bytes(part, dim, m)
                    + self.image_bytes(part as usize, cfg, how)
                    + (n - part) * how.row_bytes(dim, m)
            } else {
                how.build_bytes(n, dim, m)
            }
        } else {
            self.estimate_in(rows, cfg, how)
        }
    }

    fn check_budget(
        &self,
        w: &Writer,
        rows: usize,
        cfg: &Config,
        how: Layout,
        what: &str,
        kind: Build,
    ) -> Result<(u64, u64), Error> {
        let whole = matches!(kind, Build::Merge { whole: true, .. });
        let extra = self.build_extra(rows, cfg, how, whole);
        // before any refusal, which the records therefore never cause
        let records = self.records_for(w, cfg, rows, extra);
        let (budget, room) = (self.memory_budget(), self.memory_room());
        if room == u64::MAX {
            return Ok((extra, records));
        }
        let refuse = |needed: u64, room: u64| Error::BuildRefused {
            what: format!("{what} of {rows} rows"),
            needed,
            room,
        };
        if Self::budgeted(cfg) {
            let Build::Merge { force, whole, .. } = kind else {
                return Ok((extra, records)); // a seal frees memory: it is never refused
            };
            // the room that the other tiers leave (`memoryRoom`): a merge that cannot fit in the smallest layout is refused
            let smallest = self.smallest_bytes(w, rows as u64, whole);
            if smallest > room {
                return Err(refuse(smallest, room));
            }
            if force {
                return Ok((extra, records));
            }
        }
        // the budget of the host stands for the permit (`env.memoryBudgetBytes` in `doMerge`)
        // a merge that builds (its permit is held) and a seal beside it are both in the budget
        let needed = Self::held_by(w) + extra + self.maint.merge_reserved.load(Ordering::Acquire);
        if needed > budget {
            return Err(refuse(needed, budget));
        }
        Ok((extra, records))
    }

    /// The permit of the host for a build that adds `extra` bytes (`permit` of Java), and `records` bytes for its 1-bit records on top: a host
    /// that refuses the sum is asked once more without them. Gives the records that the build may make, 0 for none. `Error::BuildRefused`
    /// when the host refuses the build; the caller of a due merge treats that as "wait".
    fn permit(
        &self,
        kind: BuildKind,
        (extra, records): (u64, u64),
        what: &str,
        rows: usize,
    ) -> Result<(Permit, u64), Error> {
        if records > 0
            && let Some(permit) = self.env.acquire_build(kind, extra + records)
        {
            return Ok((permit, records));
        }
        self.env
            .acquire_build(kind, extra)
            .ok_or_else(|| Error::BuildRefused {
                what: format!("{what} of {rows} rows{}", crate::error::HOST_REFUSED),
                needed: extra,
                room: self.memory_budget(),
            })
            .map(|permit| (permit, 0))
    }

    /// per segment, oldest first, whether its fp32 vectors are read from a mapped file (`TieredIndex.segmentsMapped`, a test hook in Java)
    pub fn segments_mapped(&self) -> Vec<bool> {
        lock(&self.write)
            .segs
            .iter()
            .map(|p| p.segment.is_mapped())
            .collect()
    }

    /// per segment, oldest first, the rows and the effort that its build measured, 0 for none (a test hook, as `segments_mapped`)
    #[doc(hidden)]
    pub fn segments_measured(&self) -> Vec<(usize, u32)> {
        lock(&self.write)
            .segs
            .iter()
            .map(|p| (p.segment.info().n, p.segment.info().measured_effort))
            .collect()
    }

    /// per segment, oldest first, whether it holds SQ8 codes (a test hook, as `segments_mapped`)
    pub fn segments_sq8(&self) -> Vec<bool> {
        lock(&self.write)
            .segs
            .iter()
            .map(|p| p.segment.sq8.is_some())
            .collect()
    }

    /// the live rows of the tail (`pendingTail` of Java)
    pub fn pending_tail(&self) -> usize {
        self.view.load().tail_rows()
    }

    /// The parameters of a search that names no beam: `k`, the beam `graph.efSearch`, and `compactEfSearch` for the segments that walk on SQ8 codes
    /// (the `search(q, k, allow)` of Java).
    pub fn default_params(&self, k: usize) -> SearchParams<'static> {
        let w = lock(&self.write);
        SearchParams::new(k, w.cfg.graph.ef_search as usize)
            .compact_floor(w.cfg.compact_ef_search as usize)
    }

    pub fn config(&self) -> Config {
        lock(&self.write).cfg.clone()
    }

    /// Changes search-time knobs while the tier runs (`reconfigure`): `graph.efSearch`, `compactEfSearch` and `splitBeam`, with the keys and
    /// values of [`Config::to_map`]. They take effect for the searches that start after the call. Every other key is refused: the tail and
    /// the maintenance are fixed for the life of the object. All changes are made or none; a key whose value does not change is accepted.
    pub fn reconfigure<K: AsRef<str>, V: AsRef<str>>(
        &self,
        changes: impl IntoIterator<Item = (K, V)>,
    ) -> Result<(), Error> {
        let mut w = lock(&self.write);
        self.check_open()?;
        let next = w.cfg.with_changes(changes)?;
        let split_changed = next.split_beam != w.cfg.split_beam;
        w.cfg = next; // one write, after every change was accepted
        if split_changed {
            self.publish(&w); // the flag is read from the view: a search that starts later reads the new one
        }
        Ok(())
    }

    fn check_open(&self) -> Result<(), Error> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Error::Closed);
        }
        Ok(())
    }

    fn check_dim(&self, v: &[f32]) -> Result<(), Error> {
        if v.len() != self.dim {
            return Err(Error::Argument(format!("dim {} != {}", v.len(), self.dim)));
        }
        Ok(())
    }

    /// under the write lock: the one place the current view is replaced. The new view holds every write up to the version counter, so the
    /// caller has finished the writes that took those versions.
    fn publish(&self, w: &Writer) {
        self.maint.note_tail(w.tail.live() == 0);
        self.limit_held
            .store(Self::limit_held_by(w), Ordering::Release);
        self.frozen_held
            .store(w.frozen.is_some(), Ordering::Release);
        self.report_held(w);
        self.view.store(Arc::new(View {
            at: w.counter,
            segs: Arc::clone(&w.segs),
            tail: w.tail.snapshot(),
            frozen: w
                .frozen
                .as_ref()
                .map_or_else(crate::tail::TailRef::empty, TailWriter::snapshot),
            live: w.live,
            seg_live: crate::view::seg_live(&w.segs),
            dim: self.dim,
            metric: self.metric,
            kernel: self.kernel,
            split_beam: w.cfg.split_beam,
            hosted: self.hosted,
            stats: std::sync::Arc::clone(&self.search_stats),
        }));
    }

    /// Tells `heap_share` what this tier holds, when its segments are others or its figure has moved by a step (`reportHeld` of Java). Called under
    /// the write lock.
    fn report_held(&self, w: &Writer) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let records = Self::one_bit_held(w);
        if records != self.records.bytes() {
            self.records.report(records);
        }
        let held = Self::limit_held_by(w);
        let segs = Arc::as_ptr(&w.segs) as usize;
        let mut seen = lock(&self.shared_segs);
        let changed = *seen != segs;
        *seen = segs;
        if changed || held.abs_diff(self.share.bytes()) >= crate::heap_share::SHARE_STEP {
            self.share.report(held);
        }
    }

    /// The room of this tier: the budget of its host, or what the limit of the process leaves beside the other tiers, the smaller (`memoryRoom` of
    /// Java). The same as `memory_budget` while no limit of the process is set.
    pub fn memory_room(&self) -> u64 {
        crate::heap_share::room_beside(
            self.memory_budget(),
            crate::heap_share::total().saturating_sub(self.share.bytes()),
        )
    }

    /// Adds a vector. An id that is live already is replaced: every visible copy of it is hidden at the version of this write, and a search
    /// that starts after the call sees the new vector only.
    pub fn add(&self, id: i64, v: &[f32]) -> Result<(), Error> {
        self.check_dim(v)?;
        if let Some(t) = &self.inplace {
            self.check_open()?;
            t.apply(&[(id, v)], &[]);
            return Ok(());
        }
        let stored = stored_form(&self.kernel, self.metric, v);
        self.await_backpressure(); // a writer waits, outside the lock, while the seal makes room
        let mut w = lock(&self.write);
        self.check_open()?;
        w.add(id, &stored);
        let recording = w.record(vec![(id, stored)], Vec::new());
        self.maint.counters.adds.fetch_add(1, Ordering::AcqRel);
        self.publish(&w);
        drop(w);
        if !recording {
            self.after_write(false); // a rebuild that records runs maintenance itself when it is done, and may be waiting for this thread
        }
        Ok(())
    }

    /// Deletes an id; true when it was live. A delete of an absent id changes nothing and publishes nothing.
    pub fn delete(&self, id: i64) -> Result<bool, Error> {
        if let Some(t) = &self.inplace {
            self.check_open()?;
            return Ok(t.apply(&[], &[id]) == 1);
        }
        let mut w = lock(&self.write);
        self.check_open()?;
        let was = w.delete(id);
        let recording = w.record(Vec::new(), vec![id]); // also when the id is absent: the snapshot may hold it
        if was {
            self.publish(&w);
        }
        drop(w);
        if !recording {
            self.after_write(false);
        }
        Ok(was)
    }

    /// Applies the changes of one committed transaction so that a search sees all of them or none of them: the adds first (in list order),
    /// then the deletes. After the call returns, a search that starts later sees the adds and not the deleted ids. Applying the same batch
    /// again changes nothing visible, because an add of a held id replaces it with the same vector and a delete of an absent id changes
    /// nothing (the host guarantees that an id denotes one vector).
    ///
    /// The call takes the write lock once for the whole batch and publishes one view after all of its changes, with one swap. A search that
    /// read an older view answers without the batch, and one that reads the new view sees all of it, so a batch never delays a search. A vector
    /// of a wrong dimension is an error before anything is applied.
    pub fn apply(&self, batch: &Batch) -> Result<(), Error> {
        let mut stored = Vec::with_capacity(batch.adds.len());
        for add in &batch.adds {
            self.check_dim(&add.v)?;
            if self.inplace.is_none() {
                stored.push(stored_form(&self.kernel, self.metric, &add.v));
            }
        }
        if let Some(t) = &self.inplace {
            self.check_open()?;
            let adds: Vec<_> = batch.adds.iter().map(|a| (a.id, &a.v[..])).collect();
            t.apply(&adds, &batch.deletes);
            return Ok(());
        }
        let mut w = lock(&self.write);
        self.check_open()?;
        for (add, v) in batch.adds.iter().zip(&stored) {
            w.add(add.id, v);
        }
        for &id in &batch.deletes {
            w.delete(id);
        }
        w.record(
            batch.adds.iter().map(|a| a.id).zip(stored).collect(),
            batch.deletes.clone(),
        );
        self.maint
            .counters
            .adds
            .fetch_add(batch.adds.len() as u64, Ordering::AcqRel);
        self.publish(&w); // one write after every change of the batch: from here on a search sees all of it
        drop(w);
        // a commit does not wait for maintenance (docs/HOST-CONTRACT.md): a host that runs its tasks inline gets its work from `maintain`, its
        // timer and the other writes
        self.after_write_off_the_commit_path();
        Ok(())
    }

    /// The view that is current: an immutable value that a search can read for as long as it is held, as of its version.
    pub fn view(&self) -> Result<Arc<View>, Error> {
        self.check_open()?;
        if self.inplace.is_some() {
            return Err(Error::Unsupported("graph.inPlace has no views".into()));
        }
        Ok(self.view.load())
    }

    /// Searches the view that is current when the call starts.
    pub fn search_result(
        &self,
        query: &[f32],
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
    ) -> Result<crate::SearchResult, Error> {
        self.view()?.search_result(query, params, scratch)
    }

    pub fn search(
        &self,
        query: &[f32],
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
    ) -> Result<Vec<Hit>, Error> {
        if let Some(t) = &self.inplace {
            self.check_open()?;
            self.check_dim(query)?;
            return Ok(t.search(query, params, scratch));
        }
        self.view()?.search(query, params, scratch)
    }

    /// The most rows per second that the graph build of a seal or of a rebuild inserts; 0, the default, is no cap (`sealRatePerSec`). A merge
    /// has its own cap, `merge_rate_per_sec`.
    pub fn seal_rate_per_sec(&self) -> u32 {
        self.seal_rate.load(Ordering::Acquire)
    }

    /// `setSealRatePerSec`: a rate of 0 or below is no cap. It applies to the builds that start after the call. Each build thread is paced at
    /// every 32nd insert, and the threads divide the rate between them, as in a merge.
    pub fn set_seal_rate_per_sec(&self, per_sec: i32) {
        self.seal_rate
            .store(per_sec.max(0) as u32, Ordering::Release);
    }

    /// `setSealHooks`: two functions that run on the thread of a seal, `before_publish` after the segments are built and before the swap, and
    /// `after_publish` right after it; `None` takes a hook away. They exist for tests of a host.
    pub fn set_seal_hooks(
        &self,
        before_publish: Option<SealHook>,
        after_publish: Option<SealHook>,
    ) {
        *lock(&self.seal_hooks) = (before_publish, after_publish);
    }

    fn seal_hook_pair(&self) -> (Option<SealHook>, Option<SealHook>) {
        lock(&self.seal_hooks).clone()
    }

    /// Seals the active tail now, on the calling thread, even below `small_limit` (`sealNow`): the live rows of the tail become a graph and a
    /// segment, and one swap publishes it. True when a tail was sealed; false when there was nothing to seal.
    ///
    /// The write lock is held to freeze the tail and again to publish, not while the graph is built: writers and searches go on meanwhile (a
    /// search reads the frozen tail too). A write that hides a row of the frozen tail meanwhile is applied to the segment at the swap. A tail
    /// of more rows than one segment may hold becomes several segments, published together. When the build fails the frozen tail stays and
    /// the next call seals it. The segment lives in memory: it is written to a file by `Segment::write` for now, and by `checkpoint` later.
    pub fn seal_now(&self) -> Result<bool, Error> {
        if let Some(t) = &self.inplace {
            return Ok(t.step(true));
        }
        let turn = self.lock_work();
        self.seal_locked(turn)
    }

    /// the seal, with the work lock held by the caller
    pub(super) fn seal_locked(&self, turn: Turn<'_>) -> Result<bool, Error> {
        Ok(self.seal_gated(turn, false)? == Sealed::Ran)
    }

    /// `seal_locked`; with `automatic` (a maintenance step) the seal is admitted only under the write lock, where the tail is the one that
    /// the step looks at: a seal that is no longer due, or that an inline caller's wait has passed, starts nothing. An explicit seal and the
    /// retry of a frozen tail are always admitted.
    pub(super) fn seal_gated(&self, turn: Turn<'_>, automatic: bool) -> Result<Sealed, Error> {
        let started = std::time::Instant::now();
        let (sealed, rows, permit) = self.seal_inner(automatic, false)?;
        drop(turn); // the counters go to a sink of the host, which may call the tier: not under the work lock
        if sealed == Sealed::Ran {
            self.count_seal(rows, started.elapsed());
        }
        drop(permit); // its release is a callback of the host: after the work lock, as it was before the seal was split in two
        Ok(sealed)
    }

    /// The seal itself, under the work lock of the caller (or of the merge that lends it, with `beside`: a seal on a thread of a running merge's
    /// build, on one build thread and without the `activity` of a seal, see `seal_beside`). Returns what happened, the rows sealed and the
    /// permit of the host: the caller counts the rows and releases the permit once it has let the lock go.
    pub(super) fn seal_inner(
        &self,
        automatic: bool,
        beside: bool,
    ) -> Result<(Sealed, u64, Option<Permit>), Error> {
        let (rows, mut cfg, how, permit) = match self.freeze_gated(automatic, beside)? {
            Frozen::Ready(Some(p)) => p,
            Frozen::Ready(None) => return Ok((Sealed::Idle, 0, None)),
            Frozen::NotDue => return Ok((Sealed::NotDue, 0, None)),
            Frozen::Cut => return Ok((Sealed::Cut, 0, None)),
        };
        let busy = (!beside).then(|| self.busy(1)); // beside a merge the activity stays that of the merge
        if beside {
            cfg.build_threads = 1; // the merge has the other cores
        }
        // one graph (`MergeMode::Grow`): the rows are linked into the large graph. Not beside a merge, which reads that graph
        if !beside && self.seal_grown(&rows.refs(), &cfg, how)? {
            drop(busy);
            return Ok((Sealed::Ran, rows.len() as u64, Some(permit)));
        }
        let parts = self.build_segments(
            &rows.refs(),
            &cfg,
            how,
            self.seal_rate_per_sec(),
            false,
            None,
            None,
            &[],
        )?; // off the lock
        // each hook is read when its step comes, as Java does (`TieredIndex.java:2339`, `:2357`): a hook that is taken away by the one before
        // it does not run for this seal
        if let Some(hook) = self.seal_hook_pair().0 {
            hook(); // the segments are built and not yet published
        }
        self.publish_sealed(parts)?;
        if let Some(hook) = self.seal_hook_pair().1 {
            hook(); // right after the swap, on no write lock
        }
        drop(busy); // before the work lock: once it is free another job may set `activity`, and this drop must not overwrite it
        Ok((Sealed::Ran, rows.len() as u64, Some(permit)))
    }

    /// under the work lock: freezes the active tail (or takes the one a failed seal left) and returns its live rows and the settings
    #[cfg(test)]
    fn freeze(&self) -> Result<Option<FrozenParts>, Error> {
        match self.freeze_gated(false, false)? {
            Frozen::Ready(parts) => Ok(parts),
            Frozen::NotDue | Frozen::Cut => Ok(None), // only an automatic call is gated
        }
    }

    /// `freeze`; with `automatic` the gate is checked under the write lock before the tail moves
    fn freeze_gated(&self, automatic: bool, beside: bool) -> Result<Frozen, Error> {
        let mut w = lock(&self.write);
        self.check_open()?;
        if automatic {
            if self.inline_stop_with(&w.cfg) {
                return Ok(Frozen::Cut);
            }
            if w.frozen.is_none()
                && !self.tail_due(&w.cfg, self.tail_limit_of(w.cfg.tail_limit as usize))
            {
                return Ok(Frozen::NotDue);
            }
        }
        // the rows that the build takes: those of the frozen tail that a failed seal left, or those of the active tail
        let rows = w
            .frozen
            .as_ref()
            .map_or_else(|| w.tail.live(), TailWriter::live);
        if w.frozen.is_none() && rows == 0 {
            return Ok(Frozen::Ready(None));
        }
        // The budget and the permit come before the tail is frozen, as in `doSeal` of Java: a seal that the host refuses leaves the tail as it
        // is, so that the retry seals every row that came meanwhile. The cap is read once, here: the estimate is sized from it and the build
        // gets the same configuration, so a budget that the host changes while it grants the permit cannot make the build larger than the
        // permit covered.
        let how = self.layout_of(&w);
        let mut pinned = self.pinned(&w.cfg, how);
        let asked = self.check_budget(&w, rows, &pinned, how, "a seal", Build::Seal)?;
        // a growth copies arrays of the large graph, and asks for that room too. A seal beside a merge grows nothing
        let mut grow = if beside {
            0
        } else {
            self.grow_extra(&w, &pinned, how, rows, true)
        };
        // the 1-bit records never cause a refusal: they go before a growth is given up for room, and are then not copied either
        if grow > 0 && self.memory_room() != u64::MAX {
            let held = Self::held_by(&w) + self.maint.merge_reserved.load(Ordering::Acquire);
            let bare = self.grow_extra(&w, &pinned, how, rows, false);
            let without = held - Self::one_bit_held(&w) + asked.0 + bare;
            if held + asked.0 + grow > self.memory_budget() && without <= self.memory_budget() {
                self.drop_one_bit(&w);
                grow = bare;
            }
        }
        let mut granted = None;
        let fits = || {
            let held = Self::held_by(&w) + self.maint.merge_reserved.load(Ordering::Acquire);
            self.memory_room() == u64::MAX || held + asked.0 + grow <= self.memory_budget()
        };
        if grow > 0 && fits() {
            match self.permit(BuildKind::Seal, (asked.0 + grow, asked.1), "a seal", rows) {
                Err(Error::BuildRefused { .. }) => {}
                permit => granted = Some(permit?),
            }
        }
        let (permit, records) = match granted {
            Some(granted) => granted,
            None => {
                if grow > 0 {
                    // no room to grow: this seal builds a segment of its own, which the next merge folds in
                    pinned.merge_mode = crate::config::MergeMode::Rebuild;
                }
                self.permit(BuildKind::Seal, asked, "a seal", rows)?
            }
        };
        pinned.one_bit_walk = records > 0; // carried through the build
        if w.frozen.is_none() {
            let fresh = TailWriter::configured(
                self.dim,
                self.metric,
                &w.cfg,
                self.list_budget(),
                self.kernel,
            );
            w.frozen = Some(std::mem::replace(&mut w.tail, fresh));
            self.publish(&w);
        }
        let frozen = w.frozen.as_ref().expect("frozen above");
        Ok(Frozen::Ready(Some((
            frozen.frozen_rows(),
            pinned,
            how,
            permit,
        ))))
    }

    /// under the work lock: the swap of a seal. The segments go after the older ones, the writes that hid rows of the frozen tail meanwhile are
    /// applied to them, and the frozen tail is dropped.
    fn publish_sealed(&self, mut parts: Vec<Built>) -> Result<(), Error> {
        self.cut_for_mode(&mut parts);
        let mut w = lock(&self.write);
        self.check_open()?;
        let mut segs: Vec<Arc<SealedPart>> = w.segs.iter().cloned().collect();
        for (segment, file) in parts {
            let part = SealedPart::fresh(segment, file);
            for &(id, ver) in &w.late {
                part.hide_id(id, ver); // the rows that were hidden while the build ran
            }
            segs.push(Arc::new(part));
        }
        w.segs = Arc::new(segs);
        w.frozen = None;
        w.late.clear();
        self.publish(&w); // the swap
        Ok(())
    }

    /// the size limit of a segment: `max_segment_rows`, or what an array of the build can hold (`segmentRowCap` of Java; the memory budget of
    /// the host is a later row of the parity table)
    fn row_cap(&self, cfg: &Config, how: Layout) -> usize {
        match cfg.max_segment_rows {
            0 => self.automatic_row_cap(
                self.memory_room(),
                self.limit_held.load(Ordering::Acquire),
                how,
                cfg,
            ),
            r => (r as usize).min(self.most_rows(cfg)).max(1),
        }
    }

    /// The configuration for a build whose permit is sized now: `max_segment_rows` is the cap of this moment, so that the build cuts its segments
    /// where the estimate assumed, even if the budget of the host changes while it runs. Call it under the write lock, where the permit was asked.
    fn pinned(&self, cfg: &Config, how: Layout) -> Config {
        let mut pinned = cfg.clone();
        if pinned.max_segment_rows == 0 {
            pinned.max_segment_rows = self.row_cap(cfg, how).min(i32::MAX as usize) as _;
        }
        pinned
    }

    /// the most rows that a sealed graph of this dimension and `M` can hold (`GraphIndex.maxSealedRows`: a row holds `2 * M` layer 0 links, one more with the outside slot on)
    fn most_rows(&self, cfg: &Config) -> usize {
        let links = 2 * cfg.graph.m as usize + usize::from(cfg.graph.outside_draws > 0);
        ((i32::MAX as usize - 8) / self.dim.max(links)).max(1)
    }

    /// the segments of rows (id, version, vector in stored form): one per `max_segment_rows` rows, in their order
    /// `rate` is the most rows per second that the graph build inserts, 0 for no cap (`mergeRatePerSec`: a merge is throttled, a seal is not)
    /// `ready` holds the rows of a packed build that were turned into codes and fp16 as they came in (a rebuild); `rows` then give only ids and
    /// versions. `kept_mean` is the mean that every segment of this build codes its rows about (`graph.sq8Centered`); empty, each takes the mean
    /// of its own rows
    #[allow(clippy::too_many_arguments)]
    fn build_segments<V: RowVector + Sync>(
        &self,
        rows: &[(i64, u64, V)],
        cfg: &Config,
        how: Layout,
        rate: u32,
        stored: bool,
        beside: Option<&merge::Beside>,
        ready: Option<Packed>,
        kept_mean: &[f32],
    ) -> Result<Vec<Built>, Error> {
        let graph = Self::graph_of(cfg, how);
        // an fp16 copy and codes: the build holds those, not the fp32 rows (issue #642)
        let packed = packed_params(&graph);
        let mut pace = Pace::new();
        let threads = cfg.build_threads as usize;
        // a tier with a directory and mapped vectors writes each segment to its file as soon as the graph is built, and maps it; a tier
        // without a directory keeps the segment on the heap (nothing can be mapped without a file)
        let spill = if how.mapped {
            {
                let w = lock(&self.write);
                w.persist.as_ref().filter(|_| w.spills()).map(|p| p.spill())
            }
        } else {
            None
        };
        let cap = self.row_cap(cfg, how);
        // the rows of a packed rebuild are cut into the sets of the segments before the first build (`Packed::into_parts`)
        let mut ready = ready.map(|all| all.into_parts(cap, self.dim).into_iter());
        let mut out = Vec::new();
        for part in rows.chunks(cap) {
            let mut builder = match &packed {
                Some(p) => GraphBuilder::new_packed(self.dim, self.metric, self.kernel, p)?,
                None => GraphBuilder::new(self.dim, self.metric, self.kernel, &graph)?,
            };
            builder.set_mean(kept_mean.to_vec());
            let tick = |p: &Pace, th: usize| {
                self.tick_of_build(beside, p.started, p.inserted, Self::share_of(rate, th))
            };
            // up to `build_threads` threads insert ranges of the rows (`GraphBuilder::add_many`); each is capped at its share of the rate, and
            // the last partial batch is looked at too, so that a small merge is capped
            match &mut ready {
                Some(all) => {
                    let ids: Vec<i64> = part.iter().map(|r| r.0).collect();
                    let these = all.next().expect("a set of packed rows per segment");
                    builder.add_many_packed(&ids, these, threads, &mut pace, &tick)?;
                }
                None => builder.add_many(
                    part.len(),
                    &|i| (part[i].0, part[i].2.vector()),
                    stored,
                    threads,
                    &mut pace,
                    &tick,
                )?,
            }
            let vers: Vec<i64> = part.iter().map(|r| r.1 as i64).collect();
            // the repairs at the end of a build look at the close flag too: the graph they cut short is dropped
            let mut built = builder.finish_until(&|| self.closed.load(Ordering::Acquire));
            self.check_open()?;
            if !graph.sq8 {
                built.sq8 = None; // the temporary codes of a build for a RaBitQ index
            }
            built.one_bit =
                self.one_bit_plan(cfg.one_bit_walk, &graph, built.ids.len(), threads, None);
            // a segment that walks on codes and has enough rows measures its own effort here, and the footer keeps it (`effort.rs`)
            let segment = measured_segment(
                built,
                self.dim,
                self.metric,
                graph,
                &vers,
                false,
                self.order,
                threads,
                None,
                &|| self.closed.load(Ordering::Acquire),
            )?;
            let Some(spill) = &spill else {
                out.push((segment, None));
                continue;
            };
            let bytes = segment.to_image();
            drop(segment);
            out.push(self.spill_image(spill, &bytes, mapping_of(cfg))?);
        }
        Ok(out)
    }

    /// The segment of a merge by insertion (`MergeMode.INSERT`): a copy of the graph of `base` without its hidden rows (`seen`: the rows hidden
    /// when the merge began), into which the rows of `others` (in the order of their versions) are inserted, then repaired and sealed.
    /// `params` are the parameters that the graph keeps (those of `base`, with the layout's `sq8`).
    #[allow(clippy::too_many_arguments)]
    fn build_inserted<V: RowVector + Sync>(
        &self,
        base: &SealedPart,
        seen: &[u64],
        others: &[(i64, u64, V)],
        params: GraphParams,
        how: Layout,
        rate: u32,
        threads: usize,
        beside: Option<&merge::Beside>,
        records: bool,
    ) -> Result<Built, Error> {
        let seg = &base.segment;
        let mut b = match packed_params(&params) {
            Some(p) => GraphBuilder::from_segment_packed(
                self.dim,
                self.metric,
                self.kernel,
                &p,
                seg,
                others.len(),
            )?,
            None => GraphBuilder::from_segment(
                self.dim,
                self.metric,
                self.kernel,
                &params,
                seg,
                others.len(),
            )?,
        };
        let removed = seen.iter().map(|b| b.count_ones() as usize).sum();
        let carried = Carried::over(seg.info(), removed, others.len());
        b.delete_rows(seen); // before the inserts: another input may hold the newer vector of the id
        // the versions of the result in the order of its rows, which is the one that `finish` keeps: the visible rows of the base, then the
        // others
        let visible = |row: usize| seen[row >> 6] >> (row & 63) & 1 == 0;
        let mut by_row = Vec::with_capacity(base.rows() + others.len());
        for row in (0..base.rows()).filter(|&row| visible(row)) {
            by_row.push(seg.versions.as_ref().map_or(0, |v| v[row]));
        }
        let mut added = HashSet::with_capacity(others.len());
        for &(id, ver, _) in others {
            if !added.insert(id) || seg.row_of(id).is_some_and(visible) {
                // ordinary writes hide the older copy of an id, so this is a directory that is not consistent: the rebuild would keep the newer one
                return Err(Error::corrupt(
                    "VERS",
                    format!("id {id} is visible in two inputs"),
                ));
            }
            by_row.push(ver as i64);
        }
        drop(added);
        let (off, old) = old_neighbors(others, base.rows());
        b.set_warm(off, old);
        b.add_many(
            others.len(),
            &|i| (others[i].0, others[i].2.vector()),
            true,
            threads,
            &mut Pace::new(),
            &|p, th| self.tick_of_build(beside, p.started, p.inserted, Self::share_of(rate, th)),
        )?;
        let mut built = b.finish_until(&|| self.closed.load(Ordering::Acquire));
        self.check_open()?;
        if !params.sq8 {
            built.sq8 = None; // the temporary codes of a build for a RaBitQ index
        }
        let base = seg.one_bit.load().as_ref().clone();
        built.one_bit = self.one_bit_plan(
            records,
            &params,
            built.ids.len(),
            threads,
            base.map(|b| (b, seen.to_vec())),
        );
        debug_assert_eq!(by_row.len(), built.ids.len());
        let spill = if how.mapped {
            {
                let w = lock(&self.write);
                w.persist.as_ref().filter(|_| w.spills()).map(|p| p.spill())
            }
        } else {
            None
        };
        let segment = measured_segment(
            built,
            self.dim,
            self.metric,
            params,
            &by_row,
            false,
            self.order,
            threads,
            Some(carried),
            &|| self.closed.load(Ordering::Acquire),
        )?;
        let Some(spill) = &spill else {
            return Ok((segment, None));
        };
        let bytes = segment.to_image();
        drop(segment);
        let mapping = mapping_of(&lock(&self.write).cfg);
        self.spill_image(spill, &bytes, mapping)
    }

    /// writes the bytes of a segment file to a new file of the directory, as the next id, and maps it; the file is removed again when the segment is
    /// dropped before a manifest names it
    fn spill_image(
        &self,
        spill: &(PathBuf, i64),
        bytes: &[u8],
        mapping: Mapping,
    ) -> Result<Built, Error> {
        let (dir, floor) = spill;
        self.check_open()?; // after a close the directory may belong to another process
        let id = pending::reserve(dir, *floor)?;
        let path = dir.join(manifest::segment_name(id));
        // the guard first: a file that fails below is removed and its id let go
        let file = PendingFile::new(dir, path.clone(), id);
        let io = |source| Error::Io {
            path: path.clone(),
            source,
        };
        StdFs.write_file(&path, bytes, true).map_err(io)?;
        StdFs.sync_file(&path).map_err(io)?;
        let segment = Segment::load_mapped(&path, self.order, mapping)?;
        Ok((segment, Some(file)))
    }

    /// Closes the tier: later calls return [`Error::Closed`]. A view that was taken before still answers.
    /// A build that is running sees the flag, stops with [`Error::Closed`] and removes its partial file; `close` waits for it (the work lock,
    /// not under the write lock, which the build takes for its swap) and only then releases the lock of the directory, so that no build can
    /// write into a directory that another process now owns. Called from a callback of a build (this thread holds the work lock) it does not
    /// wait: that build is the caller, and it stops at its next look at the flag; the directory stays locked until that build ends, so that no
    /// other process can name a segment of the number of a file that the build still removes.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.maint.release_refs();
        let in_build = self.owns_work();
        let _turn = (!in_build).then(|| self.lock_work());
        let mut w = lock(&self.write);
        // under the write lock: a writer that passed the check of `closed` has reported before this point, and none reports after it
        self.share.drop_part(); // a closed tier holds no room that the others must leave
        self.records.drop_part();
        if in_build {
            // the build that is the caller still holds files that no manifest names, and removes them when it stops: the directory stays
            // locked until its turn ends, or another process could name a segment of the same number and the build would remove that file
            self.release_at_turn_end.store(true, Ordering::Release);
        } else {
            w.persist = None;
        }
    }

    /// the end of a turn of the work lock: releases the directory that a `close` from inside the build left locked
    fn release_directory_after_turn(&self) {
        if self.release_at_turn_end.swap(false, Ordering::AcqRel) {
            lock(&self.write).persist = None;
        }
    }

    /// the rate that one of `threads` build threads keeps, a share of the cap of the build (`insertAll` of Java: `max(1, rate / th)`)
    fn share_of(rate: u32, threads: usize) -> u32 {
        if rate == 0 {
            0
        } else {
            (rate / threads as u32).max(1)
        }
    }

    /// the end of a batch of 32 inserts (or of the last, partial one): stops with [`Error::Closed`] after a `close`, paced or not, then keeps
    /// the cap. One look at the flag per batch, whatever the time, so that the steps of a build are the same in every run (loom replays them).
    /// the tick of a build (every 32 inserts of a range): a build that a merge runs first gives a seal its turn (`seal_beside`), then it is
    /// paced and looks at the close flag (`batch_done`)
    fn tick_of_build(
        &self,
        beside: Option<&merge::Beside>,
        started: std::time::Instant,
        inserted: u64,
        rate: u32,
    ) -> Result<(), Error> {
        if let Some(b) = beside {
            self.seal_beside(b);
        }
        self.batch_done(started, inserted, rate)
    }

    fn batch_done(
        &self,
        started: std::time::Instant,
        inserted: u64,
        rate: u32,
    ) -> Result<(), Error> {
        #[cfg(all(test, not(any(loom, shuttle))))]
        {
            // test hook: the close arrives at a batch boundary, from inside the build, which the next look at the flag must then see
            let n = self.maint.batches.fetch_add(1, Ordering::AcqRel) + 1;
            if n == self.maint.close_at_batch.load(Ordering::Acquire) {
                self.close();
                let hook = lock(&self.maint.after_test_close).clone();
                if let Some(hook) = hook {
                    hook();
                }
            }
        }
        self.check_open()?;
        if rate > 0 {
            self.pace(started, inserted, rate)?;
        }
        Ok(())
    }

    /// keeps the average at `rate` rows a second: sleeps when the build, `inserted` rows in, is ahead of its schedule, in slices of 10 ms with
    /// a look at the flag between two slices (not after the last: the next batch looks), so that a `close` cuts the sleep short
    /// (`Error::Closed`) and a wait of under one slice looks at nothing.
    fn pace(&self, started: std::time::Instant, inserted: u64, rate: u32) -> Result<(), Error> {
        const SLICE: std::time::Duration = std::time::Duration::from_millis(10);
        let due = std::time::Duration::from_secs_f64(inserted as f64 / f64::from(rate));
        while let Some(wait) = due.checked_sub(started.elapsed()) {
            std::thread::sleep(wait.min(SLICE));
            if wait > SLICE {
                self.check_open()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Quant;

    fn cfg() -> Config {
        Config::defaults()
    }

    /// issue #746: a segment of at least `MEASURE_MIN_ROWS` rows that walks on codes keeps the effort that its build measured, one below it
    /// keeps none, and after a merge the number is the one of the new segment (the measurement of its rows), not of an input
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn a_seal_and_a_merge_measure_their_own_segment() {
        let dim = 8usize;
        let mut c = cfg();
        c.graph.sq8 = true;
        c.build_threads = 2;
        c.tail_limit = 200_000;
        c.vector_storage = VectorStorage::Heap;
        let t = TieredIndex::create_with(dim, Metric::L2, c, SumOrder::Scalar).unwrap();
        let mut state = 5u64;
        let mut v = |id: i64| -> Vec<f32> {
            (0..dim)
                .map(|j| {
                    state = state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407 + id as u64 + j as u64);
                    (state >> 40) as f32 / (1u64 << 24) as f32
                })
                .collect()
        };
        for id in 0..30_000i64 {
            t.add(id, &v(id)).unwrap();
        }
        assert!(t.seal_now().unwrap());
        for id in 30_000..60_000i64 {
            t.add(id, &v(id)).unwrap();
        }
        assert!(t.seal_now().unwrap());
        assert_eq!(
            t.segments_measured(),
            [(30_000, 0), (30_000, 0)],
            "below the least rows nothing is measured"
        );
        assert!(t.merge_now().unwrap());
        let seen = t.segments_measured();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, 60_000);
        assert!(
            crate::effort::EFFORTS.contains(&(seen[0].1 as usize)),
            "{seen:?}"
        );
        let w = lock(&t.write);
        let mut copy = Segment::from_image(
            w.segs[0].segment.to_image(),
            Path::new("<copy>"),
            SumOrder::Scalar,
        )
        .unwrap();
        copy.set_measured(0, 0);
        assert_eq!(crate::effort::chosen_for(&copy, 2) as u32, seen[0].1);
    }

    /// issue #810: a merge that copies a graph keeps its effort over a small change and counts the changed rows, the count survives a
    /// checkpoint and an open, and past the share the segment is measured again
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn an_insert_merge_keeps_the_effort_until_enough_rows_changed() {
        let dim = 8usize;
        let mut c = cfg();
        c.graph.sq8 = true;
        c.build_threads = 2;
        c.tail_limit = 200_000;
        c.vector_storage = VectorStorage::Heap;
        c.merge_mode = crate::config::MergeMode::Insert;
        let t = TieredIndex::create_with(dim, Metric::L2, c.clone(), SumOrder::Scalar).unwrap();
        let v = |id: i64| -> Vec<f32> {
            let mut state = id as u64 + 5;
            (0..dim)
                .map(|_| {
                    state = state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    (state >> 40) as f32 / (1u64 << 24) as f32
                })
                .collect()
        };
        let add = |t: &TieredIndex, ids: std::ops::Range<i64>| {
            for id in ids {
                t.add(id, &v(id)).unwrap();
            }
            assert!(t.seal_now().unwrap());
        };
        // rows, effort, and changed rows of the one segment
        let one = |t: &TieredIndex| {
            let w = lock(&t.write);
            assert_eq!(w.segs.len(), 1);
            let i = w.segs[0].segment.info();
            (i.n, i.measured_effort, i.changed_since_measured)
        };
        add(&t, 0..60_000);
        let (_, effort, changed) = one(&t);
        assert!(crate::effort::EFFORTS.contains(&(effort as usize)));
        assert_eq!(changed, 0);

        for id in 0..500 {
            assert!(t.delete(id).unwrap());
        }
        add(&t, 60_000..62_000);
        assert!(t.merge_now().unwrap());
        assert_eq!(one(&t), (61_500, effort, 2_500));

        let dir = std::env::temp_dir().join(format!("tv810-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        t.checkpoint(&dir).unwrap();
        t.close();
        let t = TieredIndex::open_with(&dir, c, SumOrder::Scalar).unwrap();
        assert_eq!(one(&t), (61_500, effort, 2_500));
        add(&t, 62_000..63_000);
        assert!(t.merge_now().unwrap());
        assert_eq!(one(&t), (62_500, effort, 3_500));

        // the rows that take the changed share of the segment past `REMEASURE_SHARE`: 62,500 rows now, of which 3,500 changed
        let more = ((crate::effort::REMEASURE_SHARE * 62_500.0 - 3_500.0)
            / (1.0 - crate::effort::REMEASURE_SHARE)) as i64
            + 1_000;
        add(&t, 63_000..63_000 + more);
        assert!(t.merge_now().unwrap());
        let (rows, again, changed) = one(&t);
        assert_eq!((rows, changed), (62_500 + more as usize, 0));
        assert!(crate::effort::EFFORTS.contains(&(again as usize)));
        let mut scratch = Scratch::new();
        let mut found = 0;
        for q in 0..100 {
            let q: Vec<f32> = v(1_000 + q * 601).iter().map(|x| x + 0.01).collect();
            let mut near: Vec<(f32, i64)> = (500..63_000 + more)
                .map(|id| {
                    let d = v(id).iter().zip(&q).map(|(a, b)| (a - b) * (a - b)).sum();
                    (d, id)
                })
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let hits = t.search(&q, &t.default_params(10), &mut scratch).unwrap();
            found += hits
                .iter()
                .filter(|h| near[..10].iter().any(|n| n.1 == h.id))
                .count();
        }
        assert!(found >= 950, "{found} of 1,000");
        t.close();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// issue #542: with the outside slot on a layer 0 row holds `2 * M + 1` links, and the segment row cap counts that one
    #[test]
    fn the_row_cap_counts_the_outside_slot() {
        let mut c = cfg();
        let m = c.graph.m as usize;
        let t = TieredIndex::create_with(4, Metric::L2, c.clone(), SumOrder::Scalar).unwrap();
        assert_eq!(t.most_rows(&c), (i32::MAX as usize - 8) / (2 * m));
        c.graph.outside_draws = 1;
        assert_eq!(t.most_rows(&c), (i32::MAX as usize - 8) / (2 * m + 1));
        c.max_segment_rows = i32::MAX as _;
        let how = t.layout_of(&lock(&t.write));
        assert_eq!(t.row_cap(&c, how), (i32::MAX as usize - 8) / (2 * m + 1));
        let wide = TieredIndex::create_with(4096, Metric::L2, c.clone(), SumOrder::Scalar).unwrap();
        assert_eq!(
            wide.most_rows(&c),
            (i32::MAX as usize - 8) / 4096,
            "the vectors set it above 2 * M + 1 dimensions"
        );
    }

    /// issue #542: a real seal with the outside slot on, a dimension below `2 * M`, and a small limit splits into several segments
    #[test]
    fn a_seal_with_the_outside_slot_splits_at_the_limit() {
        let mut c = cfg();
        c.graph.outside_draws = 1;
        c.max_segment_rows = 100;
        let t = TieredIndex::create_with(4, Metric::L2, c, SumOrder::Scalar).unwrap();
        for id in 0..350i64 {
            let f = id as f32;
            t.add(id, &[f, (f * 0.37).sin(), (f * 0.11).cos(), 1.0])
                .unwrap();
        }
        assert!(t.seal_now().unwrap());
        assert_eq!((t.segment_count(), t.pending_tail(), t.len()), (4, 0, 350));
    }

    #[test]
    fn a_new_tier_is_empty_and_takes_writes() {
        let t = TieredIndex::create_with(2, Metric::L2, cfg(), SumOrder::Scalar).unwrap();
        assert!(t.is_empty());
        assert_eq!(t.version(), 0);
        t.add(7, &[1.0, 0.0]).unwrap();
        t.add(8, &[0.0, 3.0]).unwrap();
        assert_eq!((t.len(), t.version()), (2, 2));
        let mut s = Scratch::new();
        let hits = t
            .search(&[0.0, 0.0], &SearchParams::new(5, 50), &mut s)
            .unwrap();
        assert_eq!(
            hits,
            [Hit { id: 7, score: -1.0 }, Hit { id: 8, score: -9.0 }]
        );
        assert!(t.delete(7).unwrap());
        assert!(!t.delete(7).unwrap(), "a second delete finds nothing");
        assert_eq!(
            (t.len(), t.version()),
            (1, 3),
            "a delete of an absent id takes no version"
        );
    }

    /// issue #501: a close that arrives at a batch boundary stops an unpaced build (`rate = 0`) at that boundary, not at the swap at its end
    #[cfg(not(any(loom, shuttle)))] // the hook counters it reads do not exist under loom and shuttle
    #[test]
    fn a_close_at_a_batch_boundary_stops_an_unpaced_seal_and_merge() {
        let mut c = cfg();
        c.max_segments = 1;
        c.small_limit = 0;
        c.merge_rate_per_sec = 0; // unpaced: the default is 50,000 rows a second, which `batch_done` paces
        // one thread: the test hook closes the tier from inside the build, which only the thread that owns the turn can do (a merge of 400 rows
        // would use two threads, and the batches are counted by thread)
        c.build_threads = 1;
        // Miri runs the builds a hundred times slower: 100 rows still make four batches, and the close comes at the second
        let rows = if cfg!(miri) { 100 } else { 200 };
        for merge in [false, true] {
            let t = TieredIndex::create_with(2, Metric::L2, c.clone(), SumOrder::Scalar).unwrap();
            let row = |id: i64| [id as f32, 1.0];
            let mut next = 0;
            let mut fill = |t: &TieredIndex, n: i64| {
                for _ in 0..n {
                    t.add(next, &row(next)).unwrap();
                    next += 1;
                }
            };
            if merge {
                for _ in 0..2 {
                    fill(&t, rows);
                    t.seal_now().unwrap(); // two segments: a merge is due
                }
            } else {
                fill(&t, rows); // seven batches of 32 inserts (the last partial) if the build runs to its end
            }
            let before = t.maint.batches.load(Ordering::Acquire);
            t.maint.close_at_batch.store(before + 2, Ordering::Release);
            let stopped = if merge {
                t.merge_now().map(|_| ())
            } else {
                t.seal_now().map(|_| ())
            };
            assert!(
                matches!(stopped, Err(Error::Closed)),
                "merge {merge}: {stopped:?}"
            );
            assert_eq!(
                t.maint.batches.load(Ordering::Acquire),
                before + 2,
                "merge {merge}: the build went on after the close"
            );
        }
    }

    /// issue #535 (the seal path is `a_close_inside_a_hook_keeps_the_directory_locked_until_the_seal_ends`, tests/seal_options.rs): a `close`
    /// from inside a merge or a rebuild leaves the directory locked until the build's turn ends. The close arrives at a batch boundary, on the
    /// thread of the build, which the test then holds there; another handle must find the directory locked, and free once the build has ended.
    #[cfg(not(any(loom, shuttle)))]
    fn close_inside_a_build_keeps_the_directory_locked(merge: bool) {
        use std::sync::mpsc::channel;
        let mut c = cfg();
        c.max_segments = 1;
        c.small_limit = 0;
        c.merge_rate_per_sec = 0;
        c.tail_limit = 1000;
        {
            let dir = std::env::temp_dir().join(format!(
                "tiervec-close-in-build-{merge}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let t = Arc::new(
                TieredIndex::create_with(2, Metric::L2, c.clone(), SumOrder::Scalar).unwrap(),
            );
            let row = |id: i64| [id as f32, 1.0];
            for part in 0..2 {
                for id in part * 100..part * 100 + 64 {
                    t.add(id, &row(id)).unwrap();
                }
                assert!(t.seal_now().unwrap()); // two segments: a merge is due
            }
            assert_eq!(t.segment_count(), 2);
            t.checkpoint(&dir).unwrap(); // the tier holds the lock of the directory from here
            let (closed_tx, closed_rx) = channel::<()>();
            let (go_tx, go_rx) = channel::<()>();
            let (closed_tx, go_rx) = (Mutex::new(closed_tx), Mutex::new(go_rx));
            *lock(&t.maint.after_test_close) = Some(Arc::new(move || {
                closed_tx.lock().unwrap().send(()).unwrap();
                go_rx.lock().unwrap().recv().unwrap(); // the build waits here, closed, with its files
            }));
            let before = t.maint.batches.load(Ordering::Acquire);
            t.maint.close_at_batch.store(before + 1, Ordering::Release);
            let builder = {
                let t = Arc::clone(&t);
                std::thread::spawn(move || {
                    if merge {
                        t.merge_now().map(|_| ())
                    } else {
                        t.rebuild_from((500..564).map(|id| IdVector {
                            id,
                            v: row(id).to_vec(),
                        }))
                    }
                })
            };
            closed_rx.recv().unwrap();
            let during = TieredIndex::open_with(&dir, c.clone(), SumOrder::Scalar);
            assert!(
                matches!(during, Err(Error::Locked(_))),
                "merge {merge}: the directory is still locked while the build ends"
            );
            drop(during);
            go_tx.send(()).unwrap();
            let ended = builder.join().unwrap();
            assert!(
                matches!(ended, Err(Error::Closed)),
                "merge {merge}: {ended:?}"
            );
            let after = TieredIndex::open_with(&dir, c.clone(), SumOrder::Scalar)
                .expect("the directory is free when the build has ended");
            assert_eq!(after.len(), 128, "merge {merge}: the checkpointed rows");
            drop(after);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[cfg(not(any(loom, shuttle)))]
    #[cfg_attr(
        miri,
        ignore = "files and threads: Miri's isolation refuses the file system; the lock is not a memory-safety test"
    )]
    #[test]
    fn a_close_inside_a_merge_keeps_the_directory_locked_until_the_merge_ends() {
        close_inside_a_build_keeps_the_directory_locked(true);
    }

    #[cfg(not(any(loom, shuttle)))]
    #[cfg_attr(
        miri,
        ignore = "files and threads: Miri's isolation refuses the file system; the lock is not a memory-safety test"
    )]
    #[test]
    fn a_close_inside_a_rebuild_keeps_the_directory_locked_until_the_rebuild_ends() {
        close_inside_a_build_keeps_the_directory_locked(false);
    }

    #[test]
    fn an_old_view_answers_as_of_its_version() {
        let t = TieredIndex::create_with(1, Metric::Dot, cfg(), SumOrder::Scalar).unwrap();
        t.add(1, &[1.0]).unwrap();
        let before = t.view().unwrap();
        t.add(1, &[5.0]).unwrap(); // replace
        t.add(2, &[2.0]).unwrap();
        t.delete(1).unwrap();
        let mut s = Scratch::new();
        let p = SearchParams::new(5, 50);
        let old = before.search(&[1.0], &p, &mut s).unwrap();
        assert_eq!(
            old,
            [Hit { id: 1, score: 1.0 }],
            "the old view still has the old vector"
        );
        let now = t.search(&[1.0], &p, &mut s).unwrap();
        assert_eq!(now, [Hit { id: 2, score: 2.0 }]);
        assert_eq!((before.version(), before.len()), (1, 1));
    }

    #[test]
    fn a_batch_is_one_version_step_per_change_and_one_view() {
        let t = TieredIndex::create_with(1, Metric::L2, cfg(), SumOrder::Scalar).unwrap();
        t.add(1, &[1.0]).unwrap();
        let before = t.view().unwrap();
        let batch = Batch::new(
            vec![
                IdVector {
                    id: 2,
                    v: vec![2.0],
                },
                IdVector {
                    id: 2,
                    v: vec![3.0],
                },
                IdVector {
                    id: 4,
                    v: vec![4.0],
                },
            ],
            vec![1, 9],
        );
        t.apply(&batch).unwrap();
        let mut s = Scratch::new();
        let p = SearchParams::new(10, 50);
        assert_eq!(
            before.search(&[0.0], &p, &mut s).unwrap().len(),
            1,
            "an earlier view sees none of the batch"
        );
        let ids: Vec<i64> = t
            .search(&[0.0], &p, &mut s)
            .unwrap()
            .iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(ids, [2, 4]);
        assert_eq!(
            t.version(),
            5,
            "three adds and one live delete; the delete of 9 takes none"
        );
        let again = t.version();
        t.apply(&batch).unwrap();
        let ids: Vec<i64> = t
            .search(&[0.0], &p, &mut s)
            .unwrap()
            .iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(ids, [2, 4], "the same batch again changes nothing visible");
        assert!(t.version() > again);
    }

    #[test]
    fn errors_name_the_problem() {
        let t = TieredIndex::create_with(2, Metric::L2, cfg(), SumOrder::Scalar).unwrap();
        assert!(
            t.add(1, &[1.0])
                .unwrap_err()
                .to_string()
                .contains("dim 1 != 2")
        );
        let bad = Batch::new(
            vec![
                IdVector {
                    id: 1,
                    v: vec![0.0, 0.0],
                },
                IdVector {
                    id: 2,
                    v: vec![0.0],
                },
            ],
            vec![],
        );
        assert!(t.apply(&bad).is_err());
        assert!(t.is_empty(), "a batch with a bad vector applies nothing");
        let mut s = Scratch::new();
        assert!(t.search(&[1.0], &SearchParams::new(1, 1), &mut s).is_err());
        assert!(TieredIndex::create(0, Metric::L2, cfg()).is_err());
        let mut bin = cfg();
        bin.tail_quant = Some(Quant::Binary);
        assert!(matches!(
            TieredIndex::create(2, Metric::L2, bin),
            Err(Error::Argument(_))
        ));
        t.close();
        assert!(matches!(t.add(1, &[0.0, 0.0]), Err(Error::Closed)));
        assert!(matches!(
            t.search(&[0.0, 0.0], &SearchParams::new(1, 1), &mut s),
            Err(Error::Closed)
        ));
    }

    #[test]
    fn reconfigure_changes_the_flag_that_a_search_reads() {
        let t = TieredIndex::create_with(1, Metric::L2, cfg(), SumOrder::Scalar).unwrap();
        t.reconfigure([("splitBeam", "false"), ("graph.efSearch", "33")])
            .unwrap();
        assert!(!t.config().split_beam);
        assert_eq!(t.config().graph.ef_search, 33);
        assert!(!t.view().unwrap().split_beam);
        assert!(t.reconfigure([("tailLimit", "9")]).is_err());
        assert_eq!(t.config().tail_limit, 2000);
    }

    /// Real threads: a writer replaces a pair of ids over and over while readers search. Every view has both ids or none, with the vectors of
    /// one round. Miri runs this one too, and checks the atomics for data races.
    #[test]
    fn readers_see_whole_batches_while_a_writer_replaces_them() {
        let t = Arc::new(TieredIndex::create_with(1, Metric::L2, cfg(), SumOrder::Scalar).unwrap());
        let rounds: u32 = if cfg!(miri) { 12 } else { 400 };
        let writer = {
            let t = Arc::clone(&t);
            std::thread::spawn(move || {
                for round in 1..=rounds {
                    let v = vec![round as f32];
                    let batch = Batch::new(
                        vec![
                            IdVector {
                                id: 1,
                                v: v.clone(),
                            },
                            IdVector { id: 2, v },
                        ],
                        vec![],
                    );
                    t.apply(&batch).unwrap();
                }
            })
        };
        let readers: Vec<_> = (0..2)
            .map(|_| {
                let t = Arc::clone(&t);
                std::thread::spawn(move || {
                    let mut s = Scratch::new();
                    let mut last = 0;
                    for _ in 0..rounds {
                        let view = t.view().unwrap();
                        assert!(view.version() >= last);
                        last = view.version();
                        let hits = view
                            .search(&[0.0], &SearchParams::new(4, 4), &mut s)
                            .unwrap();
                        assert!(hits.is_empty() || hits.len() == 2, "{hits:?}");
                        if let [a, b] = hits.as_slice() {
                            assert_eq!(
                                a.score, b.score,
                                "the two ids of one batch have one vector"
                            );
                        }
                    }
                })
            })
            .collect();
        writer.join().unwrap();
        for r in readers {
            r.join().unwrap();
        }
        assert_eq!(t.version(), u64::from(rounds) * 2);
        assert_eq!(t.len(), 2);
    }

    fn ids(t: &TieredIndex, q: &[f32]) -> Vec<i64> {
        let mut s = Scratch::new();
        let mut v: Vec<i64> = t
            .search(q, &SearchParams::new(50, 200), &mut s)
            .unwrap()
            .iter()
            .map(|h| h.id)
            .collect();
        v.sort_unstable();
        v
    }

    /// The window of a seal: the tail is frozen, the build is not done. Writes that hide rows of the frozen tail go on, and searches read both
    /// tails; at the swap the segment gets the marks of those writes.
    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn a_write_in_the_window_of_a_seal_hides_its_row_in_the_segment() {
        let t = TieredIndex::create_with(2, Metric::L2, cfg(), SumOrder::Scalar).unwrap();
        for id in 0..10i64 {
            t.add(id, &[id as f32, 0.0]).unwrap();
        }
        let _turn = lock(&t.work);
        let (rows, cfg, _, _) = t.freeze().unwrap().expect("a tail to seal");
        assert_eq!(
            (rows.len(), t.pending_tail(), t.segment_count()),
            (10, 10, 0)
        );
        let before = t.view().unwrap(); // sees the frozen rows
        t.delete(3).unwrap(); // a row of the frozen tail goes
        t.add(4, &[40.0, 0.0]).unwrap(); // a row of the frozen tail is replaced, in the active one
        t.add(20, &[20.0, 0.0]).unwrap();
        assert_eq!(t.len(), 10);
        let parts = t
            .build_segments(
                &rows.refs(),
                &cfg,
                Layout::on_heap(&cfg),
                0,
                false,
                None,
                None,
                &[],
            )
            .unwrap(); // the build sees the rows as frozen, with 3 and 4 in it
        assert_eq!(parts[0].0.info().n, 10);
        t.publish_sealed(parts).unwrap();
        assert_eq!((t.segment_count(), t.pending_tail()), (1, 2));
        let all = [0, 1, 2, 4, 5, 6, 7, 8, 9, 20];
        assert_eq!(ids(&t, &[0.0, 0.0]), all);
        let mut s = Scratch::new();
        let top = t
            .search(&[40.0, 0.0], &SearchParams::new(1, 200), &mut s)
            .unwrap();
        assert_eq!((top[0].id, top[0].score), (4, 0.0), "the new vector of 4");
        // the view of before the writes still answers as of its version, from the frozen rows
        assert_eq!(ids_view(&before), (0..10).collect::<Vec<_>>());
    }

    fn ids_view(v: &View) -> Vec<i64> {
        let mut s = Scratch::new();
        let mut r: Vec<i64> = v
            .search(&[0.0, 0.0], &SearchParams::new(50, 200), &mut s)
            .unwrap()
            .iter()
            .map(|h| h.id)
            .collect();
        r.sort_unstable();
        r
    }

    // std types: the loom and shuttle builds swap the crate's primitives (src/sync.rs), so this test runs in the plain build only
    #[cfg(not(any(loom, shuttle)))]
    /// A host that raises its budget while it grants the permit. The permit is sized from the cap read before it, and the build must cut its
    /// segments at that cap, not at the one that the raised budget gives.
    struct RaisesOnGrant {
        budget: std::sync::atomic::AtomicU64,
        asked: std::sync::Mutex<Vec<u64>>,
    }

    #[cfg(not(any(loom, shuttle)))]
    impl HostEnv for RaisesOnGrant {
        fn spawn(&self, task: crate::host::Task) {
            task();
        }
        fn acquire_build(&self, _: BuildKind, estimated: u64) -> Option<Permit> {
            lock(&self.asked).push(estimated);
            self.budget.store(64 << 30, Ordering::Release); // the host changes its budget while it grants
            Some(Permit::granted())
        }
        fn memory_budget_bytes(&self) -> u64 {
            self.budget.load(Ordering::Acquire)
        }
    }

    #[test]
    #[cfg(not(any(loom, shuttle)))]
    fn a_seal_builds_with_the_cap_that_its_permit_was_sized_with() {
        let env = Arc::new(RaisesOnGrant {
            budget: AtomicU64::new(1 << 30),
            asked: std::sync::Mutex::new(Vec::new()),
        });
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg(), SumOrder::Scalar, env.clone())
            .unwrap();
        for id in 0..10i64 {
            t.add(id, &[id as f32, 0.0]).unwrap();
        }
        let before = t.segment_row_cap(); // the cap at the budget of the estimate
        let _turn = lock(&t.work);
        let (_, pinned, _, _permit) = t.freeze().unwrap().expect("a tail to seal");
        assert_eq!(lock(&env.asked).len(), 1, "the permit was asked once");
        assert!(
            t.segment_row_cap() > before,
            "the raised budget gives a larger cap ({before} before)"
        );
        assert_eq!(
            pinned.max_segment_rows as usize, before,
            "the build gets the cap of the estimate, not the one read after the grant"
        );
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn a_failed_build_leaves_the_frozen_tail_for_the_next_seal() {
        let t = TieredIndex::create_with(2, Metric::L2, cfg(), SumOrder::Scalar).unwrap();
        for id in 0..5i64 {
            t.add(id, &[id as f32, 1.0]).unwrap();
        }
        {
            let _turn = lock(&t.work);
            t.freeze().unwrap().expect("a tail");
            // no swap: the build "failed"
        }
        t.add(9, &[9.0, 1.0]).unwrap();
        assert_eq!(ids(&t, &[0.0, 0.0]), [0, 1, 2, 3, 4, 9]);
        assert!(t.seal_now().unwrap(), "the frozen tail is sealed");
        assert_eq!((t.segment_count(), t.pending_tail()), (1, 1));
        assert!(t.seal_now().unwrap(), "then the rest of the tail");
        assert!(!t.seal_now().unwrap(), "nothing left");
        assert_eq!(ids(&t, &[0.0, 0.0]), [0, 1, 2, 3, 4, 9]);
    }
}
