//! The contract between a host and the library (`HostEnv`, `ContractVersion`, `Capability`, `MetricSink` of the Java build,
//! docs/PROVIDER-CONTRACT.md).
//!
//! A host that runs many tiers in one process gives each of them the threads, the permission to build, the memory budget and a place for the
//! numbers. The tier made with [`standalone`] keeps its own threads and is never refused; the one made with `TieredIndex::create_in` or
//! `TieredIndex::open_in` asks the host. Every method of [`HostEnv`] is called on the thread that needs the answer, sometimes while the tier
//! holds a lock of its own: a method must not block and must not call into the tier.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::tiered::IdVector;

/// A task that the tier hands to its host.
pub type Task = Box<dyn FnOnce() + Send + 'static>;

/// What a permit is asked for (`HostEnv.BuildKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuildKind {
    Seal,
    Merge,
    Rebuild,
}

/// The permission to run one build. The tier drops it when the build has ended, whether it worked or not, and the drop runs the release that
/// the host gave it.
pub struct Permit {
    release: Option<Box<dyn FnOnce() + Send>>,
}

impl Permit {
    /// A permit that releases nothing.
    pub fn granted() -> Permit {
        Permit { release: None }
    }

    /// A permit that runs `release` when the build ends.
    pub fn with_release(release: impl FnOnce() + Send + 'static) -> Permit {
        Permit {
            release: Some(Box::new(release)),
        }
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }
}

impl fmt::Debug for Permit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Permit")
    }
}

/// The push form of the numbers of a tier (`MetricSink`): the host forwards them to whatever metrics system it has. The names are the keys of
/// `TieredIndex::metrics` and start with `tiervec.`. A counter is called on the thread where the event happened and must be cheap and must not
/// block; a panic in it is caught and ignored.
pub trait MetricSink: Send + Sync {
    /// The counter of a name. The tier asks once per name and then passes each increment, a number above 0.
    fn counter(&self, name: &str) -> Box<dyn Fn(u64) + Send + Sync>;

    /// A value that the host reads when it wants it, from any thread.
    fn gauge(&self, name: &str, value: Box<dyn Fn() -> u64 + Send + Sync>);
}

/// What a host offers to the library so that it can reconcile its persisted state with the host's records after a restart (`RecordSource`,
/// docs/ID-EPOCH-AND-REPLAY.md, steps 2 to 7, and `TieredIndex::open_records`). The host's records are the truth. Every method is called on the
/// thread that calls `open_records`, after the host finished its own recovery.
pub trait RecordSource {
    /// The epoch of the host's current numbering of ids. The library compares epochs for equality only. `i64::MIN` stands for no epoch and is
    /// not a valid one (`open_records` refuses it with `Error::Argument`).
    fn epoch(&self) -> i64;

    /// The highest id the host itself found after its own recovery, or `None` when it holds no record. Held ids above it are dropped.
    fn recovered_max(&self) -> Option<i64>;

    /// Whether the host holds a live record with this id. Called once for every id that a persisted segment holds a visible copy of (an id
    /// whose copies were all hidden at the checkpoint is not asked about) and for every id of the persisted tail.
    fn is_live(&self, id: i64) -> bool;

    /// Every live record with an id above `id`, in increasing id order. Called with the high-water id of the persisted state; `i64::MIN` when
    /// that holds no row, which is every record.
    fn live_above(&self, id: i64) -> Box<dyn Iterator<Item = IdVector> + '_>;

    /// Every live record, for the cold build when the persisted state cannot be used.
    fn all_live(&self) -> Box<dyn Iterator<Item = IdVector> + '_>;
}

/// What a host gives each tier (`HostEnv`).
pub trait HostEnv: Send + Sync {
    /// Runs a task of the tier on a thread of the host. The task may run on the calling thread.
    ///
    /// An accepted task should run: it is the background maintenance (a seal, a merge) that the tier asked for. A host that must drop an accepted
    /// task (a shutdown with tasks still queued) may do so: dropping the task frees the tier's place for the next submission, but the work it
    /// carried waits for the next write, timer call or `maintain()`, and the tier reports no failure for it. A host that cannot run a task
    /// should refuse it through `try_spawn`, which `Health::Failed` shows.
    fn spawn(&self, task: Task);

    /// `spawn` for a host that can refuse a task (an executor that is shut down): the task comes back in the error. The default never refuses.
    /// A tier whose task is refused reports `Health::Failed` until a task is accepted again. A task that is accepted should run (see `spawn`).
    fn try_spawn(&self, task: Task) -> Result<(), Task> {
        self.spawn(task);
        Ok(())
    }

    /// Asks to run one build. The estimate is arithmetic over the number of rows, the dimension and the graph parameters (the same figures as
    /// Java's, so that one host serves both builds). `None` refuses: a background build is asked for again later, and a call that builds on its
    /// own thread (`seal_now`, `merge_now`) returns `Error::BuildRefused`.
    ///
    /// The tier calls this while it holds its write lock (a seal in `permit`, a merge or a change of layout in the merge step). So an
    /// implementation must answer at once and refuse with `None` instead of waiting for a free slot: a wait blocks every writer of the tier,
    /// and `close()`, for as long as it lasts. It must not call back into the same tier (for example `close()` or `add`): that deadlocks.
    /// Java's `acquireBuild` runs under the work lock, which writers do not take, except in `rebuildFrom(Iterable)`, which holds the work lock and
    /// `mu` (the lock of `add` and `delete`) at that call, so a wait there blocks writers in Java too. The Rust build has one lock, so the rule is
    /// stricter here.
    fn acquire_build(&self, kind: BuildKind, estimated_peak_bytes: u64) -> Option<Permit>;

    /// The bytes that the tier should stay below, read at each decision. Under `vectorStorage AUTO` the tier picks its layout and its segment
    /// size from it. `u64::MAX` (the default) means none.
    fn memory_budget_bytes(&self) -> u64 {
        u64::MAX
    }

    /// A sink that the tier binds when it is made, or `None` (the default).
    fn metrics(&self) -> Option<Arc<dyn MetricSink>> {
        None
    }

    /// Runs a task of the tier after a delay, for a retry or a seal by age; the task is short, it submits work to `spawn`. False (the default)
    /// when the host has no timer: the next write or `maintain` tries again. The task calls `maintain`, which submits to `spawn`: with a `spawn`
    /// that runs the task inline, the maintenance runs on the thread of the timer and can wait for a lock of the index or run a build, so a host whose
    /// timer thread is shared with callbacks that must not wait pairs it with a `spawn` that runs tasks on other threads.
    fn schedule(&self, _task: Task, _delay: Duration) -> bool {
        false
    }

    /// True for the environment of [`standalone`], whose tier runs its own worker thread. A host does not override it.
    fn is_standalone(&self) -> bool {
        false
    }
}

struct Standalone;

impl HostEnv for Standalone {
    fn spawn(&self, task: Task) {
        std::thread::Builder::new()
            .name("tiered-task".into())
            .spawn(task)
            .expect("a thread for a task of the tier");
    }

    fn acquire_build(&self, _kind: BuildKind, _estimated_peak_bytes: u64) -> Option<Permit> {
        Some(Permit::granted())
    }

    fn is_standalone(&self) -> bool {
        true
    }
}

/// The environment of a tier that runs on its own: its own threads, no refusal, no budget (`HostEnv.standalone()`).
pub fn standalone() -> Arc<dyn HostEnv> {
    Arc::new(Standalone)
}

/// The version of the contract between a host and this library (`ContractVersion`), which is not the version of the crate. The major part
/// changes when the contract changes in a way that an older host cannot follow; the minor part changes when something is added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContractVersion {
    pub major: u32,
    pub minor: u32,
}

impl ContractVersion {
    pub const fn new(major: u32, minor: u32) -> ContractVersion {
        ContractVersion { major, minor }
    }

    /// Whether a host that was built against this version can use a library of `library`: a larger major is refused, a larger minor accepted.
    pub fn accepts(&self, library: ContractVersion) -> bool {
        library.major <= self.major
    }
}

impl fmt::Display for ContractVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// What this library can do (`Capability`), so that a host refuses a feature that does not exist when an index definition is created and not
/// at query time. A later minor version of the contract may add constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Capability {
    /// `apply` makes the adds and deletes of one batch visible to searches as a unit
    AtomicBatch,
    /// the host applies a batch when the changes of its transaction stand; the library has no retract and needs none then
    DeferredApply,
    /// a search stops at a deadline or a cancel flag that the host supplies
    SearchContext,
    /// `checkpoint` and `open`: segments and their hidden rows
    Persistence,
    /// a rebuild from a snapshot of the records while writes go on (`TieredIndex::rebuild_from_snapshot`, and `open_records`, which builds from
    /// the host's records when the persisted state cannot be used)
    SnapshotRebuild,
    /// the host gives the threads, the build permits and the memory budget (`HostEnv`)
    HostEnvironment,
    /// a filter that says how many ids it allows is scanned exactly, without a graph walk, when it allows few
    SelectivePlan,
    /// the fp32 vectors of the segments can stay in their mapped files
    MappedVectors,
    /// `checkpoint` accepts a tail that is not empty and `open` brings it back: no seal is needed first
    PersistedTail,
    /// an index can be created that keeps only the SQ8 codes of its sealed rows (`graph.sq8Only`, issue #562)
    Sq8Only,
}

impl Capability {
    /// The name of the constant in the Java build.
    pub fn java_name(self) -> &'static str {
        match self {
            Capability::AtomicBatch => "ATOMIC_BATCH",
            Capability::DeferredApply => "DEFERRED_APPLY",
            Capability::SearchContext => "SEARCH_CONTEXT",
            Capability::Persistence => "PERSISTENCE",
            Capability::SnapshotRebuild => "SNAPSHOT_REBUILD",
            Capability::HostEnvironment => "HOST_ENVIRONMENT",
            Capability::SelectivePlan => "SELECTIVE_PLAN",
            Capability::MappedVectors => "MAPPED_VECTORS",
            Capability::PersistedTail => "PERSISTED_TAIL",
            Capability::Sq8Only => "SQ8_ONLY",
        }
    }
}

/// The version of the contract that this library implements (`TieredIndex.contractVersion`).
pub const CONTRACT_VERSION: ContractVersion = ContractVersion::new(1, 0);

/// What this library can do now (`TieredIndex.capabilities`), in the order of the enum.
pub fn capabilities() -> Vec<Capability> {
    vec![
        Capability::AtomicBatch,
        Capability::DeferredApply,
        Capability::SearchContext,
        Capability::Persistence,
        Capability::SnapshotRebuild,
        Capability::HostEnvironment,
        Capability::SelectivePlan,
        Capability::MappedVectors,
        Capability::PersistedTail,
        Capability::Sq8Only,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_accepts_an_equal_or_a_newer_minor_and_refuses_a_newer_major() {
        let host = ContractVersion::new(1, 0);
        assert!(host.accepts(ContractVersion::new(1, 0)));
        assert!(host.accepts(ContractVersion::new(1, 7)));
        assert!(!host.accepts(ContractVersion::new(2, 0)));
        assert_eq!(CONTRACT_VERSION.to_string(), "1.0");
    }

    #[test]
    fn a_permit_runs_its_release_once_when_it_is_dropped() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let n = Arc::new(AtomicU32::new(0));
        let m = Arc::clone(&n);
        let p = Permit::with_release(move || {
            m.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(n.load(Ordering::SeqCst), 0);
        drop(p);
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_standalone_environment_grants_everything_and_has_no_budget() {
        let env = standalone();
        assert!(env.is_standalone());
        assert!(env.acquire_build(BuildKind::Merge, u64::MAX).is_some());
        assert_eq!(env.memory_budget_bytes(), u64::MAX);
        assert!(env.metrics().is_none());
        assert!(!env.schedule(Box::new(|| {}), Duration::from_secs(1)));
    }
}
