//! The maintenance of a tier: the automatic seal (`tailLimit`, `tailAgeMs`, `smallLimit`), the background steps in the order of Java's `runOne`
//! (a seal, a change of layout, a merge), their retries and failure counts, back pressure on writers, and the health of it all (`TieredIndex`
//! `maintain`, `awaitCapacity`, `awaitIdle`, `health`, `lastError`, `workerAlive`).
//!
//! A tier on a host ([`TieredIndex::create_in`] and a host that is not [`standalone`](crate::standalone)) creates no thread: after a write it
//! looks whether a seal, a change of layout or a merge is due and submits one task to the host's executor ([`HostEnv::try_spawn`]); what becomes due
//! without a write (a seal by age, a retry after a refusal) is asked of the host's timer ([`HostEnv::schedule`]), and a host without a timer
//! calls [`TieredIndex::maintain`]. The tier must be shared for that (`TieredIndex::shared`), because a task holds the tier. A standalone tier is
//! kept up by the thread of [`TieredIndex::spawn_merge_worker`], which runs the same steps.

use std::cell::Cell as LocalCell;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::*;
use crate::sync::{AtomicU32, Cell, Mutex as SyncMutex, Weak};

/// failures in a row after which `health` says DEGRADED (`DEGRADED_AFTER`)
const DEGRADED_AFTER: u32 = 3;
/// the wait before the first retry of a refused or failed build, doubled each time up to the last (`FIRST_BACKOFF`, `MAX_BACKOFF`)
const FIRST_BACKOFF: Duration = Duration::from_millis(50);
const MAX_BACKOFF: Duration = Duration::from_secs(5);

/// How the background maintenance is doing (`TieredIndex.Health`). OK: the last seal and the last merge, if any, worked. DEGRADED: a seal, a
/// merge or a change of layout has failed 3 times in a row; it is retried, `last_error` holds the failure, and writes and searches go on (the
/// tail grows while seals fail). FAILED: the maintenance cannot run (the worker thread has ended, or the host's executor refuses the task), so
/// nothing is sealed or merged. A worker that has ended is final: the index is rebuilt in a new object. An executor that refuses is not: the
/// next task that it accepts on the same tier clears FAILED, with no rebuild. `last_error` is never cleared, as in Java: it stays the last failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Health {
    Ok,
    Degraded,
    Failed,
}

/// what one background step did
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Seal,
    Relayout,
    Merge,
    /// the 1-bit records of one segment (issue #803)
    Records,
}

thread_local! {
    /// While a thread waits with a deadline (`await_idle`, `await_capacity`), a task that the host runs on that thread (`HostEnv::spawn` may run
    /// it inline) starts no step after this moment, so that the wait is not stretched by the work it asked for.
    static INLINE_UNTIL: LocalCell<Option<(Option<Instant>, bool)>> = const { LocalCell::new(None) };
}

/// sets `INLINE_UNTIL` for the thread until it is dropped; `for_room`: the wait is for room in the tail, so a task stops as soon as it is there
struct InlineLimit(Option<(Option<Instant>, bool)>);

impl InlineLimit {
    fn set(until: Option<Instant>, for_room: bool) -> InlineLimit {
        InlineLimit(INLINE_UNTIL.with(|c| c.replace(Some((until, for_room)))))
    }
}

impl Drop for InlineLimit {
    fn drop(&mut self) {
        INLINE_UNTIL.with(|c| c.set(self.0));
    }
}

thread_local! {
    /// the number of the last work turn that this thread took, per tier (by address; `Maint::turns` is per tier); `step` reads its own tier's
    /// entry to order the outcome of its step, so that a turn of another tier taken inside the step (a callback of the host) does not replace it
    static LAST_TURN: std::cell::RefCell<Vec<(usize, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
}

thread_local! {
    /// the tiers whose refusal by the executor this thread is reporting to a counter callback (by address): a callback that calls `maintain`
    /// would submit the same due work again, be refused again and call itself again, without end on a host that keeps refusing
    static REPORTING_REFUSAL: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// marks this thread as reporting a refusal of the tier `key` until it is dropped (an unwinding callback included)
struct ReportingRefusal(usize);

impl ReportingRefusal {
    fn mark(key: usize) -> ReportingRefusal {
        REPORTING_REFUSAL.with(|r| r.borrow_mut().push(key));
        ReportingRefusal(key)
    }
}

impl Drop for ReportingRefusal {
    fn drop(&mut self) {
        REPORTING_REFUSAL.with(|r| {
            let mut r = r.borrow_mut();
            if let Some(at) = r.iter().rposition(|&k| k == self.0) {
                r.swap_remove(at);
            }
        });
    }
}

thread_local! {
    /// the tiers whose `work` lock this thread holds (by address)
    static OWNED_WORK: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The `work` lock of a tier, held by this thread. The thread remembers it: a callback of the host that runs under a build (the release of a
/// permit, which can write to the tier) must not run maintenance inline on this thread, which would wait for the lock that it holds.
pub(crate) struct Turn<'a> {
    key: usize,
    tier: &'a TieredIndex,
    _guard: MutexGuard<'a, ()>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        // a `close` from a callback of the build that this turn ran left the directory locked, so that the files of the build (which the
        // build removes when it ends) go while the directory is still this tier's, as `close` of Java does (it discards the unnamed spills
        // before it closes the lock of the directory). The build's own values are dropped before this turn: they are locals of the function
        // that owns it. No caller holds the write lock when its turn ends.
        self.tier.release_directory_after_turn();
        OWNED_WORK.with(|o| {
            let mut o = o.borrow_mut();
            if let Some(at) = o.iter().rposition(|&k| k == self.key) {
                o.swap_remove(at);
            }
        });
    }
}

/// The work lock of a tier, lent to a thread of a running merge's build for a seal beside it: the thread counts as inside a build (`owns_work`)
/// until this is dropped, so that a callback of the host (the release of the permit) does not wait for the lock that the merge holds.
pub(crate) struct Lent {
    key: usize,
}

impl Drop for Lent {
    fn drop(&mut self) {
        OWNED_WORK.with(|o| {
            let mut o = o.borrow_mut();
            if let Some(at) = o.iter().rposition(|&k| k == self.key) {
                o.swap_remove(at);
            }
        });
    }
}

fn inline_limit_passed() -> bool {
    INLINE_UNTIL.with(|c| {
        c.get()
            .is_some_and(|(until, _)| until.is_some_and(|until| Instant::now() >= until))
    })
}

/// the deadline of the wait that this thread is in, if it has one
fn inline_deadline() -> Option<Instant> {
    INLINE_UNTIL.with(|c| c.get().and_then(|(until, _)| until))
}

/// whether this thread waits for room in the tail (`await_capacity`)
fn inline_waits_for_room() -> bool {
    INLINE_UNTIL.with(|c| c.get().is_some_and(|(_, room)| room))
}

#[cfg(all(test, not(any(loom, shuttle))))]
thread_local! {
    /// the kinds of maintenance step that this thread has started (a test checks which step reached its lock)
    static REACHED: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// what one maintenance step came to
pub(super) enum Done {
    /// nothing was to do
    Idle,
    /// the work was done
    Ran,
    /// due, and the budget or the host would not let it run: it waits for a retry
    Deferred,
    /// an inline wait ended before the work could start: nothing is recorded (no success, no failure, no wait), the next look tries again
    Cut,
}

/// the kinds that wait before a retry
pub(super) const SEAL: usize = 0;
const MERGE: usize = 1;
const RELAYOUT: usize = 2;
pub(super) const RECORDS: usize = 3;
/// the value of `queued` between the claim of the place and the number of the submission
const CLAIMING: u64 = u64::MAX;
/// what `last_error` says when the host's executor has refused a task
const EXECUTOR_REFUSED: &str = "the executor of the host refused a task";

#[derive(Default, Clone, Copy)]
struct Backoff {
    wait: Duration,
    retry_at: Option<Instant>,
}

/// What a task, a timer callback or a gauge that waits outside the tier holds of it. A `Weak<TieredIndex>` is not enough: a weak pointer keeps
/// the allocation of the whole tier struct (1.6 KB) until the last one is dropped, and a host's timer keeps a task for up to `tail_age_ms`, a
/// host's registry keeps a gauge for as long as it lives. The weak pointer is therefore in a cell that the tier owns and `close` empties: what
/// a waiting task holds afterwards is the cell (an `Arc` of a mutex around an empty weak pointer, a few dozen bytes), and the tier struct is
/// freed with its last strong pointer, whatever waits.
#[derive(Clone)]
pub(super) struct TierRef(Arc<SyncMutex<Weak<TieredIndex>>>);

impl TierRef {
    #[cfg(not(any(loom, shuttle)))]
    fn new(tier: Weak<TieredIndex>) -> TierRef {
        TierRef(Arc::new(SyncMutex::new(tier)))
    }

    /// the tier, if it is alive and not closed
    pub(super) fn upgrade(&self) -> Option<Arc<TieredIndex>> {
        lock(&self.0).upgrade()
    }

    /// lets go of the tier: from now on `upgrade` says `None`
    fn clear(&self) {
        // the lock is let go at the end of the statement, so the last weak pointer frees the allocation outside it
        let _old = std::mem::replace(&mut *lock(&self.0), Weak::new());
    }
}

/// the state of the maintenance, in the tier
pub(super) struct Maint {
    /// the tier as a shared pointer, for the tasks that it submits (set by `TieredIndex::shared`)
    me: OnceLock<TierRef>,
    /// the same for the gauges of a metric sink, which can be bound to a tier that is not shared
    gauge_ref: OnceLock<TierRef>,
    /// the place of the maintenance task: 0 when free, otherwise the number of the submission that holds it (only that submission frees it)
    queued: AtomicU64,
    /// a timer callback is asked for work that an inline wait or the commit path cut (at most one at a time)
    cut_timer: AtomicBool,
    rejected: AtomicBool,
    worker_started: AtomicBool,
    worker_alive: AtomicBool,
    /// the number of the worker that registered last: only that worker may clear its registration (two workers on one tier are a mistake, the
    /// newest is the one that counts)
    #[cfg(not(any(loom, shuttle)))]
    worker_token: AtomicU64,
    /// the number of the last submission that was handed to the executor, and the one whose outcome `rejected` shows (only a newer outcome
    /// replaces an older one: a call that returns late does not undo what a later call found)
    submit_gen: AtomicU64,
    outcome_gen: SyncMutex<u64>,
    /// test hook: a worker that ends has reached the lock of the registration
    #[cfg(all(test, not(any(loom, shuttle))))]
    pub(super) at_registration_lock: AtomicBool,
    /// test hook: the batches that builds have ended, and the number of the batch after which `batch_done` closes the tier (0: never)
    #[cfg(all(test, not(any(loom, shuttle))))]
    pub(super) batches: AtomicU64,
    #[cfg(all(test, not(any(loom, shuttle))))]
    pub(super) close_at_batch: AtomicU64,
    /// test hook: runs on the thread of the build right after `batch_done` has closed the tier (a test holds the build there)
    #[cfg(all(test, not(any(loom, shuttle))))]
    pub(super) after_test_close: SyncMutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// wakes the standalone worker, when there is one
    pub(super) waker: SyncMutex<Option<Box<dyn Fn() + Send + Sync>>>,
    /// the counters of the bound sink, in the order of `COUNTER_NAMES`; empty when none is bound
    sink: Cell<Vec<Increment>>,
    fails: [AtomicU32; 4],
    backoff: SyncMutex<[Backoff; 4]>,
    /// the diagnostic of the last build step that failed or was refused (the refusal of the executor is not in it: it is `rejected`)
    pub(super) last_error: SyncMutex<Option<String>>,
    /// the number of the newest work turn whose outcome was recorded, per kind: an outcome of an older turn that comes in late is dropped
    step_turn: SyncMutex<[u64; 4]>,
    /// the number of the work turns taken (under `work`, so it follows the order of the lock)
    turns: AtomicU64,
    activity: AtomicU32,
    /// the bytes that the permit of a running merge covers, while its build runs: a seal beside it counts them in the budget
    pub(super) merge_reserved: AtomicU64,
    /// when the active tail got its first row, in nanoseconds after `base`; `u64::MAX` while it is empty
    tail_first: AtomicU64,
    base: Instant,
    /// asked of the timer already for the tail whose first row came at this time
    age_asked: AtomicU64,
    pub(super) counters: Counters,
    /// the log of the finished seals and merges (`logTask` of Java)
    tasks: std::sync::Mutex<TaskLog>,
}

/// the slots of the task log, as in Java (`TASK_LOG_CAP`)
const TASK_LOG_CAP: usize = 4096;

#[derive(Default)]
struct TaskLog {
    kinds: Vec<i32>,
    start_ns: Vec<u64>,
    end_ns: Vec<u64>,
    rows: Vec<i32>,
    dropped: u64,
}

/// the nanoseconds since the first call in this process: the stamps of the task log, as `System.nanoTime()` is the origin of Java's
pub(super) fn clock_ns() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

/// the origin of `clock_ns`; `Maint::new` sets it, so that it is before the start of every task of a tier
static EPOCH: OnceLock<Instant> = OnceLock::new();

/// The statistics of a tier (`TieredIndex.Stats`, 26 fields in the order of Java's record). The task log holds one slot per finished seal or
/// merge, in the order they finished (`task_kinds`: 1 seal, 2 merge); its stamps are nanoseconds from an origin of this process and are not
/// comparable with Java's `System.nanoTime()`, the same as the millisecond fields.
#[derive(Clone, Debug, PartialEq)]
pub struct Stats {
    pub seals: u64,
    pub merges: u64,
    pub tail_size: usize,
    pub segments: usize,
    pub bytes_held: u64,
    pub seal_millis: u64,
    pub merge_millis: u64,
    pub floor_entries: usize,
    pub failures: u64,
    pub live: usize,
    pub backpressure_waits: u64,
    pub sealed_vectors: u64,
    pub merged_vectors: u64,
    pub segment_sizes: Vec<usize>,
    pub adds: u64,
    pub merge_write_amp: f64,
    pub total_write_amp: f64,
    pub max_seal_millis: u64,
    pub max_merge_millis: u64,
    pub task_kinds: Vec<i32>,
    pub task_start_ns: Vec<u64>,
    pub task_end_ns: Vec<u64>,
    pub task_rows: Vec<i32>,
    pub task_dropped: u64,
    pub big_merges: u64,
    pub big_merged_vectors: u64,
}

/// The layout of one segment (`TieredIndex.SegmentLayout`): its rows, the rows hidden by deletes and replaces, whether its fp32 vectors are
/// mapped from a file, and whether it has SQ8 codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentLayout {
    pub rows: usize,
    pub hidden: usize,
    pub mapped: bool,
    pub sq8: bool,
}

/// The counters of a tier (`COUNTERS` of Java, and the sums behind `Stats`).
#[derive(Default)]
pub(super) struct Counters {
    pub(super) seals: AtomicU64,
    pub(super) merges: AtomicU64,
    pub(super) failures: AtomicU64,
    pub(super) backpressure: AtomicU64,
    pub(super) sealed_vectors: AtomicU64,
    pub(super) merged_vectors: AtomicU64,
    pub(super) big_merges: AtomicU64,
    pub(super) big_merged_vectors: AtomicU64,
    pub(super) deferrals: AtomicU64,
    pub(super) seal_nanos: AtomicU64,
    pub(super) merge_nanos: AtomicU64,
    pub(super) max_seal_nanos: AtomicU64,
    pub(super) max_merge_nanos: AtomicU64,
    pub(super) adds: AtomicU64,
}

/// the counters of `metrics()` in their order, and their names (the keys of Java's `COUNTERS`)
const COUNTER_NAMES: [&str; 9] = [
    "tiervec.seals",
    "tiervec.merges",
    "tiervec.failures",
    "tiervec.backpressureWaits",
    "tiervec.sealedVectors",
    "tiervec.mergedVectors",
    "tiervec.bigMerges",
    "tiervec.bigMergedVectors",
    "tiervec.deferredBuilds",
];
const C_SEALS: usize = 0;
const C_MERGES: usize = 1;
pub(super) const C_FAILURES: usize = 2;
const C_BACKPRESSURE: usize = 3;
const C_SEALED: usize = 4;
const C_MERGED: usize = 5;
const C_BIG: usize = 6;
const C_BIG_MERGED: usize = 7;
const C_DEFERRALS: usize = 8;

type Increment = Box<dyn Fn(u64) + Send + Sync>;

impl Maint {
    /// the tier is closed: the tasks that wait outside it hold nothing of it any more (`TierRef`)
    pub(super) fn release_refs(&self) {
        std::sync::atomic::fence(Ordering::SeqCst); // pairs with the fence of `bind_metrics`
        for r in [self.me.get(), self.gauge_ref.get()].into_iter().flatten() {
            r.clear();
        }
    }

    pub(super) fn new() -> Maint {
        clock_ns(); // sets the origin of the task log before any task times itself
        Maint {
            me: OnceLock::new(),
            gauge_ref: OnceLock::new(),
            queued: AtomicU64::new(0),
            cut_timer: AtomicBool::new(false),
            rejected: AtomicBool::new(false),
            worker_started: AtomicBool::new(false),
            worker_alive: AtomicBool::new(false),
            #[cfg(not(any(loom, shuttle)))]
            worker_token: AtomicU64::new(0),
            submit_gen: AtomicU64::new(0),
            outcome_gen: SyncMutex::new(0),
            #[cfg(all(test, not(any(loom, shuttle))))]
            at_registration_lock: AtomicBool::new(false),
            #[cfg(all(test, not(any(loom, shuttle))))]
            batches: AtomicU64::new(0),
            #[cfg(all(test, not(any(loom, shuttle))))]
            close_at_batch: AtomicU64::new(0),
            #[cfg(all(test, not(any(loom, shuttle))))]
            after_test_close: SyncMutex::new(None),
            waker: SyncMutex::new(None),
            sink: Cell::new(Arc::new(Vec::new())),
            fails: Default::default(),
            backoff: SyncMutex::new([Backoff::default(); 4]),
            last_error: SyncMutex::new(None),
            step_turn: SyncMutex::new([0; 4]),
            turns: AtomicU64::new(0),
            activity: AtomicU32::new(0),
            merge_reserved: AtomicU64::new(0),
            tail_first: AtomicU64::new(u64::MAX),
            base: Instant::now(),
            age_asked: AtomicU64::new(u64::MAX),
            counters: Counters::default(),
            tasks: std::sync::Mutex::new(TaskLog::default()),
        }
    }

    /// a worker starts (call it with the lock of `waker` held, and set the waker under it): its number
    #[cfg(not(any(loom, shuttle)))]
    pub(super) fn worker_begin(&self) -> u64 {
        let token = self.worker_token.fetch_add(1, Ordering::AcqRel) + 1;
        self.worker_started.store(true, Ordering::Release);
        self.worker_alive.store(true, Ordering::Release);
        token
    }

    /// the thread of worker `token` ended by itself: a newer worker is not touched
    #[cfg(not(any(loom, shuttle)))]
    pub(super) fn worker_ended(&self, token: u64) {
        #[cfg(test)]
        self.at_registration_lock.store(true, Ordering::Release); // a test waits for this before it lets the registration go
        // under the lock that registration holds, so that a worker that registers between the check and the store is not marked dead
        let _registration = lock(&self.waker);
        if self.worker_token.load(Ordering::Acquire) == token {
            self.worker_alive.store(false, Ordering::Release);
        }
    }

    /// worker `token` was stopped on purpose: the tier has none, which is not a failure. False, and nothing changed, when a newer worker has
    /// registered since (call it with the lock of `waker` held).
    #[cfg(not(any(loom, shuttle)))]
    pub(super) fn worker_stopped(&self, token: u64) -> bool {
        if self.worker_token.load(Ordering::Acquire) != token {
            return false;
        }
        self.worker_started.store(false, Ordering::Release);
        self.worker_alive.store(false, Ordering::Release);
        true
    }

    /// the active tail got its first row (`true`) or was emptied
    pub(super) fn note_tail(&self, empty: bool) {
        let now = self.base.elapsed().as_nanos() as u64;
        let cur = self.tail_first.load(Ordering::Acquire);
        if empty {
            self.tail_first.store(u64::MAX, Ordering::Release);
        } else if cur == u64::MAX {
            self.tail_first.store(now, Ordering::Release);
        }
    }
}

fn max_to(a: &AtomicU64, v: u64) {
    a.fetch_max(v, Ordering::AcqRel);
}

impl TieredIndex {
    /// Makes the tier shareable: the tasks that a host's executor runs for it (and the wake-ups of its tail) need a shared pointer to it. A plain
    /// `Arc::new(tier)` is enough for [`TieredIndex::spawn_merge_worker`], but a tier on a host must be made with this call: without it the tier
    /// submits no task and asks for no age timer, and `Arc::new` does not install the pointer that they need.
    pub fn shared(self) -> Arc<TieredIndex> {
        let me = Arc::new(self);
        #[cfg(not(any(loom, shuttle)))]
        {
            let _ = me.maint.me.set(TierRef::new(Arc::downgrade(&me)));
            // a sink that panics while it registers is ignored, as one that panics in a counter: the tier is made and runs without it
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Some(sink) = me.env.metrics() {
                    me.bind_metrics(sink.as_ref());
                }
            }));
        }
        // rows that were restored at open may be due already, or need the timer for their age: nothing else looks until a write comes
        me.maintain();
        me
    }

    /// how the background maintenance is doing, see [`Health`]; a closed tier keeps the state it had apart from `Failed`
    pub fn health(&self) -> Health {
        let m = &self.maint;
        let closed = self.closed.load(Ordering::Acquire);
        let failed = if self.hosted {
            m.rejected.load(Ordering::Acquire)
        } else {
            self.worker_died()
        };
        if !closed && failed {
            return Health::Failed;
        }
        if m.fails
            .iter()
            .any(|f| f.load(Ordering::Acquire) >= DEGRADED_AFTER)
        {
            Health::Degraded
        } else {
            Health::Ok
        }
    }

    /// the last failure of a background step, or the last refusal of the host's executor (`lastError` of Java). A step that works again does not take
    /// it away: it stays beside `Health::Ok`, as in Java.
    pub fn last_error(&self) -> Option<String> {
        lock(&self.maint.last_error).clone()
    }

    /// 0 idle, 1 a seal is running, 2 a merge is running (`activity` of Java)
    pub fn activity(&self) -> u32 {
        self.maint.activity.load(Ordering::Acquire)
    }

    /// whether the worker thread of a standalone tier runs (`workerAlive` of Java); false for a tier on a host, which has none, and for a tier
    /// that has no worker yet
    pub fn worker_alive(&self) -> bool {
        self.maint.worker_alive.load(Ordering::Acquire)
    }

    /// whether a standalone worker was started and has ended by itself (`health` is FAILED): not a tier that never had a worker, and not one
    /// whose worker was stopped on purpose
    fn worker_died(&self) -> bool {
        !self.hosted
            && self.maint.worker_started.load(Ordering::Acquire)
            && !self.maint.worker_alive.load(Ordering::Acquire)
    }

    fn has_maintenance(&self) -> bool {
        if self.hosted {
            self.maint.me.get().is_some()
        } else {
            self.maint.worker_alive.load(Ordering::Acquire)
        }
    }

    /// the state of a failure; the caller bumps the failure counter after it lets its locks go (its callback may call the tier, which must see
    /// the failure already and must not wait for a lock that the caller holds)
    pub(super) fn note_failure(&self, kind: usize, e: &Error) {
        self.maint.fails[kind].fetch_add(1, Ordering::AcqRel);
        self.set_error(kind, e);
    }

    /// `last_error` is the last failure, and no success takes it away (`lastError` of Java)
    fn set_error(&self, _kind: usize, e: &Error) {
        *lock(&self.maint.last_error) = Some(e.to_string());
    }

    fn note_success(&self, kind: usize) {
        // `last_error` stays, as Java's `lastError` does: it is the last failure there was, also after a step of that kind works again
        self.maint.fails[kind].store(0, Ordering::Release);
        lock(&self.maint.backoff)[kind] = Backoff::default();
    }

    /// a background build of this kind may start now (it is not waiting for a retry)
    pub(super) fn ready(&self, kind: usize) -> bool {
        lock(&self.maint.backoff)[kind]
            .retry_at
            .is_none_or(|at| Instant::now() >= at)
    }

    /// a build of this kind waits before its next try, twice as long as the last time, up to five seconds; a host with a timer is asked to look
    /// again then (a host without one: the next write or `maintain` looks)
    #[cfg(all(test, not(any(loom, shuttle))))]
    fn retry_later(&self, kind: usize) {
        let wait = self.back_off(kind);
        self.ask_timer(wait);
    }

    /// the state of `retry_later`, without the call to the timer (a caller that holds a lock asks the timer after it lets go)
    fn back_off(&self, kind: usize) -> Duration {
        let mut b = lock(&self.maint.backoff);
        let wait = (b[kind].wait * 2).clamp(FIRST_BACKOFF, MAX_BACKOFF);
        b[kind] = Backoff {
            wait,
            retry_at: Some(Instant::now() + wait),
        };
        wait
    }

    fn ask_timer(&self, wait: Duration) {
        if let Some(me) = self.maint.me.get().cloned() {
            let _ = self.env.schedule(
                Box::new(move || {
                    if let Some(t) = me.upgrade() {
                        t.maintain();
                    }
                }),
                wait,
            );
        }
    }

    /// whether a seal is due (`sealDue`): a frozen tail that a failed seal left, or a tail that has reached `effective_tail_limit` or is older than
    /// `tail_age_ms`, unless the tier holds fewer than `small_limit` rows
    pub fn seal_due(&self) -> bool {
        let v = self.view.load();
        if v.frozen.rows() > 0 || self.frozen_waits() {
            return true; // a failed seal is retried
        }
        self.tail_due(&self.fixed, self.effective_tail_limit())
    }

    /// whether the active tail is due for a seal under `cfg` and the tail limit `limit` (no lock: the write lock may be held by the caller)
    pub(super) fn tail_due(&self, cfg: &Config, limit: usize) -> bool {
        let v = self.view.load();
        let n = v.tail.rows();
        let age = Duration::from_millis(cfg.tail_age_ms.max(0) as u64);
        if n == 0 || v.live < cfg.small_limit as usize {
            return false;
        }
        if n >= limit {
            return true;
        }
        let first = self.maint.tail_first.load(Ordering::Acquire);
        !age.is_zero()
            && first != u64::MAX
            && Duration::from_nanos(
                (self.maint.base.elapsed().as_nanos() as u64).saturating_sub(first),
            ) > age
    }

    /// whether a frozen tail is held, as of the last publish (no lock)
    fn frozen_waits(&self) -> bool {
        self.frozen_held.load(Ordering::Acquire)
    }

    /// whether a change of layout is due (`relayoutNext() != null`)
    fn relayout_due(&self) -> bool {
        self.relayout_due_in(&lock(&self.write))
    }

    /// `relayout_due` for a caller that holds the write lock
    fn relayout_due_in(&self, w: &Writer) -> bool {
        if !Self::automatic(&w.cfg) || !w.spills() {
            return false;
        }
        let compact = self.layout_of(w).mapped;
        w.segs
            .iter()
            .any(|p| super::layout::in_other_layout(&w.cfg, &p.segment, compact))
    }

    /// whether any background step is due and not waiting for a retry (`due`)
    pub fn due(&self) -> bool {
        (self.ready(SEAL) && self.seal_due())
            || (self.ready(RELAYOUT) && self.relayout_due())
            || (self.ready(MERGE) && self.merge_is_due())
    }

    /// whether a change of layout (`relayout`) or a merge (`merge`) is due, without waiting for a writer: `None` when a writer holds the write
    /// lock (a batch), which the caller reads as it needs. A writer looks again itself after its write (`after_write`).
    fn locked_due(&self, relayout: bool, merge: bool) -> Option<bool> {
        if !(relayout || merge) {
            return Some(false);
        }
        let w = try_lock(&self.write)?;
        Some((relayout && self.relayout_due_in(&w)) || (merge && self.merge_is_due_in(&w)))
    }

    /// For a tier on a host: submits a maintenance task to the host's executor when a seal, a change of layout or a merge is due (a seal by age
    /// included) and no refused or failed build is still waiting for its retry. The tier calls it after every write; a host calls it from its
    /// timer when [`HostEnv::schedule`] has none. A standalone tier ignores the call.
    pub fn maintain(&self) {
        if !self.hosted || self.closed.load(Ordering::Acquire) {
            return;
        }
        if self.owns_work() {
            // called from a callback under a build of this thread (a permit that is released by a host that writes): an inline task would wait
            // for the lock that this thread holds. The work goes to the host timer, which looks after the lock is free.
            self.ask_cut_timer();
            return;
        }
        self.ask_for_age_seal();
        if self.ready(SEAL) && self.seal_due() {
            self.submit();
            return;
        }
        // the holder of the write lock is not waited for (the commit hook runs here)
        match self.locked_due(self.ready(RELAYOUT), self.ready(MERGE)) {
            Some(true) => self.submit(),
            Some(false) if self.one_bit_due() => self.submit(),
            Some(false) => {}
            // a writer looks again after its batch, but a reader (`config`, `bytes_held`) calls no hook: the host timer looks again
            None => self.ask_cut_timer(),
        }
    }

    /// asks the host's timer, once per tail, to look again when the active tail is older than `tail_age_ms`
    fn ask_for_age_seal(&self) {
        let age = Duration::from_millis(self.fixed.tail_age_ms.max(0) as u64);
        let first = self.maint.tail_first.load(Ordering::Acquire);
        if age.is_zero()
            || self.maint.me.get().is_none() // not shared yet: the timer cannot be asked, so the tail is not marked as asked for
            || first == u64::MAX
            || self.maint.age_asked.swap(first, Ordering::AcqRel) == first
        {
            return;
        }
        let waited = Duration::from_nanos(
            (self.maint.base.elapsed().as_nanos() as u64).saturating_sub(first),
        );
        let left = age.saturating_sub(waited);
        self.ask_timer(left.saturating_add(Duration::from_millis(1))); // a tail that is old already is due now
    }

    /// the outcome of submission `generation` (`rejected`: the executor refused it), unless a later submission has recorded its own already: an
    /// inline task frees `queued` before `try_spawn` returns, so a later submission can be refused before an earlier call reports that it worked
    fn record_outcome(&self, generation: u64, rejected: bool) {
        let mut last = lock(&self.maint.outcome_gen);
        if generation > *last {
            *last = generation;
            self.maint.rejected.store(rejected, Ordering::Release);
            if rejected {
                *lock(&self.maint.last_error) = Some(EXECUTOR_REFUSED.into()); // as `lastError = refused` in `submit` of Java
            }
        }
    }

    fn submit(&self) {
        let Some(me) = self.maint.me.get().cloned() else {
            return; // a tier that is not shared cannot hand itself to a task
        };
        let key = self as *const Self as usize;
        if REPORTING_REFUSAL.with(|r| r.borrow().contains(&key)) {
            return; // called from the callback of this tier's last refusal: the next write or timer looks again, as after any refusal
        }
        if self
            .maint
            .queued
            .compare_exchange(0, CLAIMING, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return; // the task that is queued or running looks again when it ends
        }
        // the number is taken while the place is held, so the numbers follow the order of the claims, and so does the order of the outcomes
        let generation = self.maint.submit_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.maint.queued.store(generation, Ordering::Release);
        // the task holds the tier weakly, as the timer callback does: a host that keeps accepted tasks does not keep the tier (and the lock of
        // its directory) alive after its caller dropped it
        // the task owns a guard that frees the place when the task is dropped, run or not: a host that accepts a task and drops it without
        // running it (an executor that shuts down with tasks in its queue) does not leave the place claimed for good
        let place = TaskPlace(me.clone(), generation);
        let task = Box::new(move || {
            let _place = place;
            if let Some(tier) = me.upgrade() {
                tier.maintenance_task(generation);
            }
        });
        // a host that panics in `try_spawn` does not leave the place taken; the guard frees it only if this submission still holds it
        let mut slot = Slot(Some((&self.maint.queued, generation)));
        let spawned = self.env.try_spawn(task);
        if spawned.is_ok() {
            slot.0 = None; // the task has the place now (and frees it itself)
        }
        match spawned {
            Ok(()) => self.record_outcome(generation, false),
            Err(_refused) => {
                // the refusal is recorded before `queued` is let go: a submission that passes the CAS after that stores its outcome last
                self.record_outcome(generation, true);
                slot.release(); // here, not by the guard later: by then a newer submission may hold the place
                let _reporting = ReportingRefusal::mark(key);
                self.bump(C_FAILURES, 1); // after the release: the callback of a sink never holds the place
            }
        }
    }

    /// The work lock for a maintenance step. On a thread that waits with a deadline (a host that runs the task inline) it does not wait for the
    /// lock past the deadline, which a whole build can hold: it takes the lock if it is free, tries again until the deadline, and gives up then
    /// (`None`: the work is cut, and the host's timer takes it up). It looks at the end of the wait again once it has the lock. Without a
    /// deadline it waits, as the explicit calls do.
    fn turn_for_maintenance(&self) -> Option<Turn<'_>> {
        let Some(until) = inline_deadline() else {
            return Some(self.lock_work());
        };
        loop {
            if let Some(turn) = self.try_lock_work() {
                return (!self.inline_stop()).then_some(turn);
            }
            if Instant::now() >= until {
                return None;
            }
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    /// The seal of a maintenance step: with the lock of `turn_for_maintenance`, and only if a seal is still due once the lock is held (an explicit
    /// seal may have taken the tail meanwhile, and the new tail may be below `small_limit`; a frozen tail that a seal failed on stays due).
    fn seal_for_maintenance(&self) -> Result<Done, Error> {
        let Some(turn) = self.turn_for_maintenance() else {
            return Ok(Done::Cut);
        };
        // due-ness is decided again under the write lock, where the tail cannot change before it is frozen
        Ok(match self.seal_gated(turn, true)? {
            Sealed::Ran => Done::Ran,
            Sealed::Cut => Done::Cut,
            Sealed::Idle | Sealed::NotDue => Done::Idle,
        })
    }

    /// a task that the host runs on a thread that waits (`await_idle`, `await_capacity`) starts no step when the wait is over: its deadline has
    /// passed, or it waited for room and the tail has it
    /// the work lock, waiting for it
    pub(super) fn lock_work(&self) -> Turn<'_> {
        let key = self as *const Self as usize;
        let guard = lock(&self.work);
        self.note_turn(key);
        Turn {
            key,
            tier: self,
            _guard: guard,
        }
    }

    /// the work lock if it is free
    pub(super) fn try_lock_work(&self) -> Option<Turn<'_>> {
        let key = self as *const Self as usize;
        let guard = try_lock(&self.work)?;
        self.note_turn(key);
        Some(Turn {
            key,
            tier: self,
            _guard: guard,
        })
    }

    /// the thread has the work lock: it takes the next number of a turn (under the lock, so the numbers follow the order of the lock) and remembers it
    fn note_turn(&self, key: usize) {
        OWNED_WORK.with(|o| o.borrow_mut().push(key));
        let turn = self.maint.turns.fetch_add(1, Ordering::AcqRel) + 1;
        LAST_TURN.with(|c| {
            let mut c = c.borrow_mut();
            match c.iter_mut().find(|e| e.0 == key) {
                Some(e) => e.1 = turn,
                None => c.push((key, turn)),
            }
        });
    }

    /// the thread of a merge's build lends the merge's work lock to a seal beside it
    pub(super) fn lend_work(&self) -> Lent {
        let key = self as *const Self as usize;
        OWNED_WORK.with(|o| o.borrow_mut().push(key));
        Lent { key }
    }

    /// whether this thread holds the work lock of this tier (it is inside a build, in a callback of the host)
    pub(super) fn owns_work(&self) -> bool {
        let key = self as *const Self as usize;
        OWNED_WORK.with(|o| o.borrow().contains(&key))
    }

    fn inline_stop(&self) -> bool {
        inline_limit_passed()
            || (inline_waits_for_room() && self.view.load().tail.rows() < self.hard_tail())
    }

    /// `inline_stop` for a caller that holds the write lock (build admission): it reads the configuration it was given, and takes no lock
    pub(super) fn inline_stop_with(&self, cfg: &Config) -> bool {
        inline_limit_passed()
            || (inline_waits_for_room()
                && self.view.load().tail.rows()
                    < self.hard_tail_of(cfg, self.tail_limit_of(cfg.tail_limit as usize)))
    }

    fn maintenance_task(&self, generation: u64) {
        // the place of this task: freed when the task ends, also by an unwind (a host that panics in a permit and a caller that catches it); the
        // guard of `submit` frees it by the same number, so whichever comes second finds it gone or taken by a newer submission, and leaves it
        let mut slot = Slot(Some((&self.maint.queued, generation)));
        while !self.closed.load(Ordering::Acquire) {
            if self.inline_stop() {
                break; // run inline by a thread that waits: past its deadline, or it has its room: the rest is not its to do
            }
            match self.maintain_step() {
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
            }
        }
        slot.release(); // before the look for more work: a task that is submitted now has its own place
        if !self.closed.load(Ordering::Acquire) && self.due() {
            if self.inline_stop() {
                self.ask_cut_timer(); // work was cut on this thread: the host's timer takes it up, not this thread
            } else {
                self.submit(); // what became due after the last look, while the task still held its place
            }
        }
    }

    /// Asks the host's timer to look again soon (1 ms) for work that an inline wait or the commit path cut, once at a time. A host without a timer
    /// leaves it to the next write or `maintain()`.
    fn ask_cut_timer(&self) {
        let Some(me) = self.maint.me.get().cloned() else {
            return;
        };
        if self
            .maint
            .cut_timer
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return; // one is pending
        }
        let asked = self.env.schedule(
            Box::new(move || {
                if let Some(t) = me.upgrade() {
                    t.maint.cut_timer.store(false, Ordering::Release);
                    t.maintain();
                }
            }),
            Duration::from_millis(1),
        );
        if !asked {
            self.maint.cut_timer.store(false, Ordering::Release);
        }
    }

    /// One background step, when one is due and not waiting for a retry (`runOne` of Java), in the order of Java: a seal, a change of layout
    /// (before a merge: a tier that turns compact frees the memory that a merge needs), a merge. `Ok(None)` when none ran. A failed step counts
    /// toward `health` and waits before its retry; a build that the memory budget or the host refused is a deferral, not a failure.
    pub fn maintain_step(&self) -> Result<Option<Work>, Error> {
        if self.closed.load(Ordering::Acquire) {
            return Ok(None);
        }
        if let Some(t) = &self.inplace {
            return Ok(t.step(false).then_some(Work::Seal));
        }
        // a kind that was deferred or refused now waits for its retry: the kinds after it still get their turn in this call (a refused seal must
        // not keep an affordable merge from running)
        let mut refused: Option<Error> = None;
        for kind in [SEAL, RELAYOUT, MERGE] {
            if !self.ready(kind) {
                continue;
            }
            if self.inline_stop() {
                break; // on a wait that is over: not even a kind after a refusal (a refused seal has freed the tail already)
            }
            let out = match kind {
                SEAL if self.seal_due() => {
                    self.step(SEAL, Work::Seal, || self.seal_for_maintenance())
                }
                RELAYOUT if self.relayout_due() => self.step(RELAYOUT, Work::Relayout, || {
                    let Some(turn) = self.turn_for_maintenance() else {
                        return Ok(Done::Cut);
                    };
                    Ok(match self.relayout_locked(turn)? {
                        None => Done::Cut,
                        Some(true) => Done::Ran,
                        // still due after a call that did nothing: the host refused the permit, so it waits
                        Some(false) if self.relayout_due() => Done::Deferred,
                        Some(false) => Done::Idle,
                    })
                }),
                MERGE if self.merge_is_due() => self.step(MERGE, Work::Merge, || {
                    #[cfg(all(test, not(any(loom, shuttle))))]
                    REACHED.with(|r| r.borrow_mut().push(MERGE));
                    let Some(turn) = self.turn_for_maintenance() else {
                        return Ok(Done::Cut);
                    };
                    Ok(match self.merge_locked(false, turn)? {
                        MergeOutcome::Ran => Done::Ran,
                        MergeOutcome::Waited => Done::Deferred,
                        MergeOutcome::Idle => Done::Idle,
                        MergeOutcome::Cut => Done::Cut,
                    })
                }),
                _ => continue,
            };
            match out {
                Ok(Some(work)) => return Ok(Some(work)),
                Ok(None) if !self.ready(kind) => {} // deferred: the next kind
                Ok(None) => return Ok(None),
                Err(e @ Error::BuildRefused { .. }) => {
                    refused.get_or_insert(e);
                }
                Err(e) => return Err(e),
            }
        }
        // the 1-bit records that a segment lacks (a tier after `open`); not on a thread that waits with a deadline
        if inline_deadline().is_none() && refused.is_none() && self.one_bit_due() {
            // one segment: the caller's next step looks for a due seal or merge first
            return self.step(RECORDS, Work::Records, || Ok(self.tend_one_bit()));
        }
        refused.map_or(Ok(None), Err)
    }

    /// `run` says whether it did the work and whether the work was deferred (due, and refused by the budget or the host without an error). A
    /// deferral waits with a longer backoff each time and does not count as a success, which would start the backoff over. The error and the
    /// backoff are set before a counter goes up: its callback may call `maintain_step`, which must not retry at once (and recurse).
    fn step(
        &self,
        kind: usize,
        step: Work,
        run: impl FnOnce() -> Result<Done, Error>,
    ) -> Result<Option<Work>, Error> {
        let key = self as *const Self as usize;
        LAST_TURN.with(|c| c.borrow_mut().retain(|e| e.0 != key));
        let result = run();
        let turn = LAST_TURN.with(|c| c.borrow().iter().find(|e| e.0 == key).map_or(0, |e| e.1));
        // The outcome is recorded in the order of the work turns, not of the returns: a step that returns late (a refused seal has released
        // `work` before it gets here) must not undo what a later turn of the same kind has recorded. A step that took no turn (0) is not ordered.
        // The record is made under the lock of the turn numbers; the timer is asked after it.
        let mut seen = lock(&self.maint.step_turn);
        if turn != 0 && turn < seen[kind] {
            drop(seen);
            match &result {
                Ok(Done::Deferred) | Err(Error::BuildRefused { .. }) => self.bump(C_DEFERRALS, 1),
                Err(Error::Closed) => {}
                Err(_) => self.bump(C_FAILURES, 1),
                Ok(_) => {}
            }
            // the caller still gets what its own step found
            return match result {
                Ok(done) => Ok(matches!(done, Done::Ran).then_some(step)),
                Err(Error::Closed) => Ok(None),
                Err(e) => Err(e),
            };
        }
        // a cut step records nothing, so it does not hide the outcome of an older turn that is still on its way
        if !matches!(result, Ok(Done::Cut)) {
            seen[kind] = seen[kind].max(turn);
        }
        // the state (the error, the failures, the backoff) is set under the lock; a counter goes up only after it is let go, so that a callback
        // that calls `maintain_step` finds the retry pending and does not wait for the lock that this step holds
        let (out, wait, counter) = match result {
            Ok(Done::Deferred) => (Ok(None), Some(self.back_off(kind)), Some(C_DEFERRALS)),
            Ok(Done::Cut) => (Ok(None), None, None),
            Ok(done) => {
                self.note_success(kind);
                (Ok(matches!(done, Done::Ran).then_some(step)), None, None)
            }
            Err(Error::Closed) => (Ok(None), None, None),
            Err(e @ Error::BuildRefused { .. }) => {
                // the budget or the host said no: a deferral, retried later. Only the budget is kept as the last error: Java does not keep the
                // refusal of a permit (`permit`)
                if !e.refused_by_host() {
                    self.set_error(kind, &e);
                }
                (Err(e), Some(self.back_off(kind)), Some(C_DEFERRALS))
            }
            Err(e) => {
                self.note_failure(kind, &e);
                (Err(e), Some(self.back_off(kind)), Some(C_FAILURES))
            }
        };
        drop(seen);
        if let Some(wait) = wait {
            self.ask_timer(wait);
        }
        if let Some(counter) = counter {
            self.bump(counter, 1);
        }
        out
    }

    /// Waits until nothing is due (no seal, no change of layout, no merge) or the timeout ends (`awaitIdle`); true when the tier is idle. A
    /// standalone tier whose worker has ended by itself is not idle; a tier that is closed is idle when nothing is due, as in Java. The wait runs no maintenance on its own thread, even for a
    /// host that runs its tasks inline: the work comes from the writes, the host's timer or the worker, and the deadline stands.
    pub fn await_idle(&self, timeout: Duration) -> bool {
        let end = Instant::now().checked_add(timeout); // too far away to count: no deadline
        while end.is_none_or(|end| Instant::now() < end) {
            if !self.closed.load(Ordering::Acquire) && self.worker_died() {
                return false;
            }
            if self.idle_now() {
                // a build that runs holds `work` (a forced merge too, which can be slow): then the tier is not idle yet, and the deadline stands
                if let Some(_turn) = self.try_lock_work()
                    && self.idle_now()
                {
                    // the checks take no wait for a writer: the deadline stands after them
                    return end.is_none_or(|end| Instant::now() < end);
                }
            }
            let down = if self.hosted {
                self.closed.load(Ordering::Acquire)
            } else {
                !self.worker_alive()
            };
            if down {
                return false;
            }
            {
                // a host may run the task on this thread: not past the deadline, and not at all here, so a wait is for the work of others
                let _limit = InlineLimit::set(Some(Instant::now()), false);
                self.maintain(); // a standalone tier ignores it
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        false
    }

    /// whether nothing is due (a seal, a change of layout or a merge); a writer that holds the write lock for a batch does not make the wait block: the tier is not idle while it writes
    fn idle_now(&self) -> bool {
        !(self.seal_due() || self.locked_due(true, true).unwrap_or(true))
    }

    /// the most rows that the active tail may hold before a writer waits (`hardTail`)
    pub(super) fn hard_tail(&self) -> usize {
        self.hard_tail_of(&self.fixed, self.effective_tail_limit())
    }
    fn hard_tail_of(&self, cfg: &Config, limit: usize) -> usize {
        let most = limit.max(cfg.small_limit as usize);
        (u64::from(cfg.hard_tail_factor) * most as u64).min(i32::MAX as u64 / 2) as usize
    }

    /// Waits until the active tail has room, or the deadline passes (`awaitCapacity`). A writer that waits needs the seal to run, so a host does
    /// not call this from the only thread of its executor. False when the tier is closed or has no maintenance while the tail has no room, or the deadline passed; true at once when there is room, also in a closed tier, as in Java. A host
    /// that runs its tasks inline makes the room on this thread: no step starts after the deadline, but one that started finishes.
    pub fn await_capacity(&self, timeout: Duration) -> bool {
        let end = Instant::now().checked_add(timeout); // too far away to count: no deadline
        while self.view.load().tail.rows() >= self.hard_tail() {
            if self.closed.load(Ordering::Acquire)
                || !self.has_maintenance()
                || end.is_some_and(|end| Instant::now() >= end)
            {
                return false;
            }
            self.bump(C_BACKPRESSURE, 1);
            {
                // a host may run the seal on this thread, and then nobody else makes the room: it runs, but no step starts after the deadline
                let _limit = InlineLimit::set(end, true);
                self.after_write(true);
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        true
    }

    /// back pressure on `add`: a tier that has a maintenance waits, up to ten seconds, for the seal to make room
    pub(super) fn await_backpressure(&self) {
        if self.owns_work() {
            return; // inside a build of this thread: the room cannot come while it waits
        }
        if self.has_maintenance() && self.view.load().tail.rows() >= self.hard_tail() {
            self.await_capacity(Duration::from_secs(10));
        }
    }

    fn counter(&self, i: usize) -> &AtomicU64 {
        let c = &self.maint.counters;
        match i {
            C_SEALS => &c.seals,
            C_MERGES => &c.merges,
            C_FAILURES => &c.failures,
            C_BACKPRESSURE => &c.backpressure,
            C_SEALED => &c.sealed_vectors,
            C_MERGED => &c.merged_vectors,
            C_BIG => &c.big_merges,
            C_BIG_MERGED => &c.big_merged_vectors,
            _ => &c.deferrals,
        }
    }

    /// adds to a counter and passes the increment to the bound sink; a sink that panics does not disturb the tier
    pub(super) fn bump(&self, i: usize, n: u64) {
        self.counter(i).fetch_add(n, Ordering::AcqRel);
        if n > 0 {
            // the callback runs on no lock of the tier: a snapshot of the counters is taken and the cell is let go first
            let sink = self.maint.sink.load();
            if let Some(f) = sink.get(i) {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(n)));
            }
        }
    }

    fn thousandths(&self, rows: u64) -> u64 {
        let adds = self.maint.counters.adds.load(Ordering::Acquire);
        (rows * 1000).checked_div(adds).unwrap_or(0)
    }

    /// The numbers of the tier as names and values, in a fixed order (`metrics` of Java): the counters since the tier was made, then the gauges.
    /// A write amplification is in thousandths and `tiervec.health` is 0 for `Ok`, 1 for `Degraded` and 2 for `Failed`.
    pub fn metrics(&self) -> Vec<(&'static str, u64)> {
        let mut m: Vec<(&'static str, u64)> = (0..COUNTER_NAMES.len())
            .map(|i| (COUNTER_NAMES[i], self.counter(i).load(Ordering::Acquire)))
            .collect();
        m.extend(self.gauges().into_iter().map(|(n, f)| (n, f(self))));
        m
    }

    #[allow(clippy::type_complexity)]
    fn gauges(&self) -> Vec<(&'static str, fn(&TieredIndex) -> u64)> {
        fn ms(a: &AtomicU64) -> u64 {
            a.load(Ordering::Acquire) / 1_000_000
        }
        vec![
            ("tiervec.adds", |t| {
                t.maint.counters.adds.load(Ordering::Acquire)
            }),
            ("tiervec.live", |t| t.len() as u64),
            ("tiervec.tailSize", |t| t.pending_tail() as u64),
            ("tiervec.segments", |t| t.segment_count() as u64),
            ("tiervec.bytesHeld", |t| t.bytes_held()),
            ("tiervec.floorEntries", |t| {
                t.view.load().segs.iter().map(|p| p.dead() as u64).sum()
            }),
            ("tiervec.sealMillis", |t| ms(&t.maint.counters.seal_nanos)),
            ("tiervec.mergeMillis", |t| ms(&t.maint.counters.merge_nanos)),
            ("tiervec.maxSealMillis", |t| {
                ms(&t.maint.counters.max_seal_nanos)
            }),
            ("tiervec.maxMergeMillis", |t| {
                ms(&t.maint.counters.max_merge_nanos)
            }),
            ("tiervec.mergeWriteAmpThousandths", |t| {
                t.thousandths(t.maint.counters.merged_vectors.load(Ordering::Acquire))
            }),
            ("tiervec.totalWriteAmpThousandths", |t| {
                let c = &t.maint.counters;
                t.thousandths(
                    c.sealed_vectors.load(Ordering::Acquire)
                        + c.merged_vectors.load(Ordering::Acquire),
                )
            }),
            ("tiervec.health", |t| t.health() as u64),
            ("tiervec.segmentsMapped", |t| {
                t.view
                    .load()
                    .segs
                    .iter()
                    .filter(|p| p.segment.is_mapped())
                    .count() as u64
            }),
            ("tiervec.segmentsSq8", |t| {
                t.view
                    .load()
                    .segs
                    .iter()
                    .filter(|p| p.segment.sq8.is_some())
                    .count() as u64
            }),
            ("tiervec.segmentRowLimit", |t| t.segment_row_cap() as u64),
            ("tiervec.tailLimit", |t| t.effective_tail_limit() as u64),
            ("tiervec.fp32RowsRead", |t| {
                t.search_stats.fp32_rows.load(Ordering::Relaxed)
            }),
            // this build runs the exact scans of a search on the calling thread, so no scan runs on a helper
            ("tiervec.scanJobsOnHelpers", |_| 0),
            ("tiervec.searchesWithParallelScan", |t| {
                t.search_stats.parallel_scans.load(Ordering::Relaxed)
            }),
        ]
    }

    /// Pushes the numbers to a sink (`bindMetrics`): the sink gets every gauge once, to read when it wants, and from now on each increment of the
    /// counters. Increments from before the call are not repeated, and a second call replaces the sink for the counters. A tier made shared on a
    /// host whose `HostEnv::metrics` has a sink binds it by itself.
    ///
    /// A sink that panics while it registers a counter or a gauge is ignored: the call returns `false` and the tier keeps the counters it had
    /// (the counters of the new sink are installed only after every name is registered). The gauges that the sink got before the panic stay
    /// with it, the tier cannot take them back; they read the tier and are harmless.
    #[cfg(not(any(loom, shuttle)))]
    pub fn bind_metrics(self: &Arc<Self>, sink: &dyn crate::host::MetricSink) -> bool {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let counters: Vec<Increment> = COUNTER_NAMES.iter().map(|n| sink.counter(n)).collect();
            let me = self
                .maint
                .gauge_ref
                .get_or_init(|| TierRef::new(Arc::downgrade(self)))
                .clone();
            // a bind that runs after `close`, or beside it, must not leave a populated reference that nothing will empty: `close` stores `closed`
            // and then looks at the reference, this publishes the reference and then looks at `closed`, and the two fences order the pairs, so at
            // least one of them sees the other
            std::sync::atomic::fence(Ordering::SeqCst);
            if self.closed.load(Ordering::Acquire) {
                me.clear();
            }
            for (name, read) in self.gauges() {
                let me = me.clone();
                sink.gauge(name, Box::new(move || me.upgrade().map_or(0, |t| read(&t))));
            }
            self.maint.sink.store(Arc::new(counters));
        }))
        .is_ok()
    }

    /// after a write, outside any lock: wakes the worker when the tail is full, or lets a hosted tier look for work
    pub(super) fn after_write(&self, tail_full: bool) {
        if self.hosted {
            self.maintain();
        } else if (tail_full || self.seal_due())
            && let Some(wake) = lock(&self.maint.waker).as_ref()
        {
            wake();
        }
    }

    /// `after_write` for a call that must not wait for maintenance (`apply`): a task that the host runs on this thread starts no step
    pub(super) fn after_write_off_the_commit_path(&self) {
        let _limit = InlineLimit::set(Some(Instant::now()), false);
        self.after_write(false);
    }

    /// the work of a seal, counted at its swap
    pub(super) fn count_seal(&self, rows: u64, took: Duration) {
        // the end of the task is read before any callback of the sink: a slow sink does not move it
        self.count_seal_at(rows, took, clock_ns());
    }

    /// `count_seal` for a seal that ended at `end` (`clock_ns`): a seal beside a merge is counted when the merge is over
    pub(super) fn count_seal_at(&self, rows: u64, took: Duration, end: u64) {
        let c = &self.maint.counters;
        let ns = took.as_nanos() as u64;
        self.log_task(1, end, ns, rows);
        self.bump(C_SEALS, 1);
        self.bump(C_SEALED, rows);
        c.seal_nanos.fetch_add(ns, Ordering::AcqRel);
        max_to(&c.max_seal_nanos, ns);
    }

    /// the work of a merge, counted at its swap; `big` when it rewrote the segment with the most live rows
    pub(super) fn count_merge(&self, rows: u64, big: bool, took: Duration) {
        let c = &self.maint.counters;
        let end = clock_ns(); // before any callback of the sink, as in `count_seal`
        let ns = took.as_nanos() as u64;
        self.log_task(2, end, ns, rows);
        self.bump(C_MERGES, 1);
        self.bump(C_MERGED, rows);
        if big {
            self.bump(C_BIG, 1);
            self.bump(C_BIG_MERGED, rows);
        }
        c.merge_nanos.fetch_add(ns, Ordering::AcqRel);
        max_to(&c.max_merge_nanos, ns);
    }

    /// one finished task (kind 1 seal, 2 merge) into the log; the slots are 4096, and a task that does not fit is counted as dropped
    fn log_task(&self, kind: i32, end: u64, took_ns: u64, rows: u64) {
        let mut log = self.maint.tasks.lock().unwrap_or_else(|e| e.into_inner());
        if log.kinds.len() >= TASK_LOG_CAP {
            log.dropped += 1;
            return;
        }
        log.kinds.push(kind);
        log.start_ns.push(end.saturating_sub(took_ns));
        log.end_ns.push(end);
        log.rows.push(rows as i32);
    }

    /// The statistics as one record (`stats` of Java).
    pub fn stats(&self) -> Stats {
        let mut stats = self.stats_of_tier();
        if let Some(t) = &self.inplace {
            let (bytes, tail, slots, free) = t.numbers();
            stats.bytes_held = bytes as _;
            stats.tail_size = tail;
            stats.seals = t.seals();
            stats.segments = 1;
            stats.segment_sizes = vec![slots];
            stats.floor_entries = free;
        }
        stats
    }

    fn stats_of_tier(&self) -> Stats {
        let view = self.view.load();
        let c = &self.maint.counters;
        let adds = c.adds.load(Ordering::Acquire);
        let (sealed, merged) = (
            c.sealed_vectors.load(Ordering::Acquire),
            c.merged_vectors.load(Ordering::Acquire),
        );
        let ms = |a: &AtomicU64| a.load(Ordering::Acquire) / 1_000_000;
        let ratio = |rows: u64| {
            if adds > 0 {
                rows as f64 / adds as f64
            } else {
                0.0
            }
        };
        let log = self.maint.tasks.lock().unwrap_or_else(|e| e.into_inner());
        Stats {
            seals: c.seals.load(Ordering::Acquire),
            merges: c.merges.load(Ordering::Acquire),
            tail_size: self.pending_tail(),
            segments: view.segs.len(),
            bytes_held: self.bytes_held(),
            seal_millis: ms(&c.seal_nanos),
            merge_millis: ms(&c.merge_nanos),
            floor_entries: view.segs.iter().map(|p| p.dead()).sum(),
            failures: c.failures.load(Ordering::Acquire),
            live: self.len(),
            backpressure_waits: c.backpressure.load(Ordering::Acquire),
            sealed_vectors: sealed,
            merged_vectors: merged,
            segment_sizes: view.segs.iter().map(|p| p.rows()).collect(),
            adds,
            merge_write_amp: ratio(merged),
            total_write_amp: ratio(sealed + merged),
            max_seal_millis: ms(&c.max_seal_nanos),
            max_merge_millis: ms(&c.max_merge_nanos),
            task_kinds: log.kinds.clone(),
            task_start_ns: log.start_ns.clone(),
            task_end_ns: log.end_ns.clone(),
            task_rows: log.rows.clone(),
            task_dropped: log.dropped,
            big_merges: c.big_merges.load(Ordering::Acquire),
            big_merged_vectors: c.big_merged_vectors.load(Ordering::Acquire),
        }
    }

    /// The layout of each segment of the current view, oldest first (`segmentLayouts` of Java).
    pub fn segment_layouts(&self) -> Vec<SegmentLayout> {
        self.view
            .load()
            .segs
            .iter()
            .map(|p| SegmentLayout {
                rows: p.rows(),
                hidden: p.dead(),
                mapped: p.segment.is_mapped(),
                sq8: p.segment.sq8.is_some(),
            })
            .collect()
    }

    /// marks the tier busy with a seal (1) or a merge (2) until the guard is dropped
    pub(super) fn busy(&self, kind: u32) -> Busy<'_> {
        self.maint.activity.store(kind, Ordering::Release);
        Busy(&self.maint.activity)
    }
}

/// the place of the maintenance task (`queued`) as one submission holds it: freed by `release` or by the drop of the guard, and only if the
/// place still holds the number of that submission (a newer submission that took it after a first release keeps it)
struct Slot<'a>(Option<(&'a AtomicU64, u64)>);

impl Slot<'_> {
    fn release(&mut self) {
        if let Some((queued, generation)) = self.0.take() {
            let _ = queued.compare_exchange(generation, 0, Ordering::AcqRel, Ordering::Acquire);
        }
    }
}

/// The place of an accepted task, owned by the task (`submit`): dropping the task frees the place if the submission still holds it. A task that
/// ran has freed it already (`maintenance_task`), and then this finds it free or taken by a newer submission, and leaves it.
struct TaskPlace(TierRef, u64);

impl Drop for TaskPlace {
    fn drop(&mut self) {
        if let Some(tier) = self.0.upgrade() {
            let _ =
                tier.maint
                    .queued
                    .compare_exchange(self.1, 0, Ordering::AcqRel, Ordering::Acquire);
        }
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.release();
    }
}

pub(super) struct Busy<'a>(&'a AtomicU32);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(0, Ordering::Release);
    }
}

#[cfg(all(test, not(any(loom, shuttle))))]
mod tests {
    use super::*;
    use crate::{Metric, SumOrder};

    #[test]
    fn three_failures_in_a_row_degrade_and_a_success_heals() {
        let t =
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap();
        let e = Error::Closed;
        for _ in 0..DEGRADED_AFTER - 1 {
            t.note_failure(MERGE, &e);
        }
        assert_eq!(t.health(), Health::Ok);
        t.note_failure(MERGE, &e);
        assert_eq!(t.health(), Health::Degraded);
        assert!(t.last_error().is_some());
        t.note_success(MERGE);
        assert_eq!(t.health(), Health::Ok);
    }

    #[test]
    fn the_backoff_doubles_from_50_ms_to_5_s() {
        let t =
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap();
        let waits: Vec<Duration> = (0..9)
            .map(|_| {
                t.retry_later(SEAL);
                lock(&t.maint.backoff)[SEAL].wait
            })
            .collect();
        assert_eq!(waits[0], Duration::from_millis(50));
        assert_eq!(waits[1], Duration::from_millis(100));
        assert_eq!(waits[2], Duration::from_millis(200));
        assert_eq!(*waits.last().unwrap(), MAX_BACKOFF);
        assert!(!t.ready(SEAL));
    }

    fn quick() -> Config {
        let mut c = Config::defaults();
        c.small_limit = 0;
        c.tail_limit = 100_000;
        c.build_threads = 1;
        c
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "files and sleeps: Miri's isolation refuses the file system; the age seal is not a memory-safety test"
    )]
    fn a_restored_tail_is_sealed_by_age() {
        let dir = std::env::temp_dir().join(format!("tiervec-age-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let t = TieredIndex::create_with(2, Metric::L2, quick(), SumOrder::Scalar).unwrap();
        for id in 0..5 {
            t.add(id, &[id as f32, 1.0]).unwrap();
        }
        t.checkpoint(&dir).unwrap();
        t.close();
        drop(t);
        let mut cfg = quick();
        cfg.tail_age_ms = 20;
        let t = TieredIndex::open_with(&dir, cfg, SumOrder::Scalar).unwrap();
        assert_eq!(t.pending_tail(), 5);
        assert_ne!(
            t.maint.tail_first.load(Ordering::Acquire),
            u64::MAX,
            "open started the age clock of the restored tail"
        );
        std::thread::sleep(Duration::from_millis(60));
        assert!(t.seal_due(), "the restored tail got its age at open");
        t.close();
        drop(t);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_deferral_waits_longer_each_time_and_is_not_a_success() {
        let t =
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap();
        let mut waits = Vec::new();
        for _ in 0..3 {
            lock(&t.maint.backoff)[MERGE].retry_at = None; // the retry time has come
            assert_eq!(
                t.step(MERGE, Work::Merge, || Ok(Done::Deferred)).unwrap(),
                None
            );
            waits.push(lock(&t.maint.backoff)[MERGE].wait);
        }
        assert_eq!(
            waits,
            [50, 100, 200].map(Duration::from_millis),
            "a refused merge backs off, it does not start over"
        );
        assert_eq!(t.maint.counters.deferrals.load(Ordering::Acquire), 3);
        lock(&t.maint.backoff)[MERGE].retry_at = None;
        assert_eq!(
            t.step(MERGE, Work::Merge, || Ok(Done::Ran)).unwrap(),
            Some(Work::Merge)
        );
        assert_eq!(
            lock(&t.maint.backoff)[MERGE].wait,
            Duration::ZERO,
            "work done starts it over"
        );
    }

    #[test]
    fn await_idle_ends_at_its_deadline_while_a_build_holds_the_work_lock() {
        let t = Arc::new(
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap(),
        );
        let held = t.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            let _turn = lock(&held.work); // a forced merge that is slow
            tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(400));
        });
        rx.recv().unwrap();
        let started = Instant::now();
        assert!(!t.await_idle(Duration::from_millis(20)));
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "{:?}",
            started.elapsed()
        );
        holder.join().unwrap();
        assert!(
            t.await_idle(Duration::from_millis(500)),
            "idle once the build is over"
        );
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn a_timed_wait_does_not_run_the_maintenance_of_an_inline_host() {
        // the host keeps its tasks while the tier is filled, so that a pause of the test thread cannot let the tail age and seal in the middle of
        // the setup; it runs them inline from the wait on
        let env = Switch::new();
        let mut cfg = quick();
        cfg.tail_age_ms = 10;
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        for id in 0..5 {
            t.add(id, &[id as f32, 1.0]).unwrap();
        }
        std::thread::sleep(Duration::from_millis(40));
        env.queued.lock().unwrap().clear();
        t.maint.queued.store(0, Ordering::Release);
        env.inline.store(true, Ordering::Release);
        assert!(t.seal_due());
        assert!(!t.await_idle(Duration::from_millis(10)));
        assert_eq!(t.segment_count(), 0, "the wait ran no seal on this thread");
        t.maintain(); // outside a timed wait the host's task does run
        assert_eq!(t.segment_count(), 1);
    }

    #[test]
    fn stopping_one_worker_leaves_the_registration_of_a_newer_one() {
        let t = Arc::new(
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap(),
        );
        let a = t.spawn_merge_worker(Duration::from_millis(50));
        let b = t.spawn_merge_worker(Duration::from_millis(50));
        a.stop();
        assert!(
            lock(&t.maint.waker).is_some(),
            "the wake-up of the newer worker stays"
        );
        assert!(t.worker_alive());
        assert_eq!(t.health(), Health::Ok);
        b.stop();
        assert!(lock(&t.maint.waker).is_none());
        assert!(!t.worker_alive());
    }

    /// grants every permit except a seal's when `refuse_seal` is set; runs tasks inline when `inline` is set, and keeps them for later otherwise
    struct Switch {
        refuse_seal: crate::sync::AtomicBool,
        inline: crate::sync::AtomicBool,
        queued: std::sync::Mutex<Vec<crate::Task>>,
        /// called when a seal asks for its permit
        on_seal_permit: std::sync::Mutex<Option<Box<dyn Fn() + Send>>>,
        /// run when the permit of a seal is released
        on_seal_release: std::sync::Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    }

    impl Switch {
        fn new() -> Arc<Switch> {
            Arc::new(Switch {
                refuse_seal: false.into(),
                inline: false.into(),
                queued: std::sync::Mutex::new(Vec::new()),
                on_seal_permit: std::sync::Mutex::new(None),
                on_seal_release: std::sync::Mutex::new(None),
            })
        }
        fn run_queued(&self) {
            let tasks: Vec<crate::Task> = std::mem::take(&mut *self.queued.lock().unwrap());
            for task in tasks {
                task();
            }
        }
    }

    impl crate::HostEnv for Switch {
        fn spawn(&self, task: crate::Task) {
            if self.inline.load(Ordering::Acquire) {
                task();
            } else {
                self.queued.lock().unwrap().push(task);
            }
        }
        fn acquire_build(&self, kind: crate::BuildKind, _: u64) -> Option<crate::Permit> {
            if kind == crate::BuildKind::Seal {
                if let Some(hook) = &*self.on_seal_permit.lock().unwrap() {
                    hook();
                }
                if self.refuse_seal.load(Ordering::Acquire) {
                    return None;
                }
                if let Some(release) = self.on_seal_release.lock().unwrap().clone() {
                    return Some(crate::Permit::with_release(move || release()));
                }
            }
            Some(crate::Permit::granted())
        }
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn a_refused_seal_does_not_keep_an_affordable_merge_from_running() {
        let env = Switch::new();
        let mut cfg = quick();
        cfg.tail_limit = 4;
        cfg.max_segments = 1;
        let t =
            TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone()).unwrap();
        for round in 0..2 {
            for id in 0..4 {
                t.add(round * 10 + id, &[id as f32, 1.0]).unwrap();
            }
            t.seal_now().unwrap();
        }
        assert_eq!(
            t.segment_count(),
            2,
            "two segments, one more than max_segments: a merge is due"
        );
        for id in 100..104 {
            t.add(id, &[id as f32, 1.0]).unwrap();
        }
        assert!(t.seal_due());
        env.refuse_seal.store(true, Ordering::Release);
        assert_eq!(t.maintain_step().unwrap(), Some(Work::Merge));
        assert_eq!(t.segment_count(), 1);
        assert!(t.seal_due(), "the refused seal still waits for its retry");
    }

    #[test]
    fn the_error_of_a_refused_seal_stays_when_the_seal_works() {
        let t =
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap();
        t.set_error(SEAL, &Error::Closed);
        t.note_success(MERGE);
        assert!(
            t.last_error().is_some(),
            "a merge that works does not clear the error of a seal"
        );
        t.note_success(SEAL);
        assert!(t.last_error().is_some(), "as in Java, it stays");
    }

    #[test]
    fn a_tier_that_is_not_shared_does_not_mark_its_tail_as_asked_for() {
        let mut cfg = quick();
        cfg.tail_age_ms = 60_000;
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, Switch::new())
            .unwrap();
        t.add(1, &[1.0, 1.0]).unwrap();
        t.maintain();
        assert_eq!(t.maint.age_asked.load(Ordering::Acquire), u64::MAX);
    }

    /// runs `f` on a tier while another thread holds the write lock for 400 ms (a writer that applies a long batch), and returns how long `f` took
    fn while_a_writer_holds_the_lock(f: impl FnOnce(&TieredIndex)) -> Duration {
        let t = Arc::new(
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap(),
        );
        let held = t.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            let _w = lock(&held.write);
            tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(400));
        });
        rx.recv().unwrap();
        let started = Instant::now();
        f(&t);
        let took = started.elapsed();
        holder.join().unwrap();
        assert!(
            t.await_idle(Duration::from_millis(500)),
            "idle once the writer is done"
        );
        took
    }

    #[test]
    fn a_check_that_finds_the_write_lock_held_asks_the_host_timer_to_look_again() {
        struct Timers(std::sync::Mutex<Vec<crate::Task>>);
        impl crate::HostEnv for Timers {
            fn spawn(&self, task: crate::Task) {
                task();
            }
            fn acquire_build(&self, _: crate::BuildKind, _: u64) -> Option<crate::Permit> {
                Some(crate::Permit::granted())
            }
            fn schedule(&self, task: crate::Task, _: Duration) -> bool {
                self.0.lock().unwrap().push(task);
                true
            }
        }
        let env = Arc::new(Timers(std::sync::Mutex::new(Vec::new())));
        let mut cfg = Config::defaults();
        cfg.tail_age_ms = 0;
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        {
            let _reader = lock(&t.write); // a reader such as `config`, which calls no hook after it
            t.maintain();
        }
        let due: Vec<_> = std::mem::take(&mut *env.0.lock().unwrap());
        assert_eq!(due.len(), 1, "the skipped check is asked of the host timer");
        for task in due {
            task(); // the lock is free: the check runs and finds nothing due
        }
        assert!(
            env.0.lock().unwrap().is_empty(),
            "nothing due once the lock is free: no further timer"
        );
    }

    #[test]
    fn await_idle_does_not_wait_for_a_writer_that_holds_the_write_lock() {
        let took = while_a_writer_holds_the_lock(|t| {
            // a writer at work: the tier is not idle, and the wait ends at its own deadline
            assert!(!t.await_idle(Duration::from_millis(20)));
        });
        assert!(took < Duration::from_millis(100), "{took:?}");
    }

    #[test]
    fn await_capacity_does_not_wait_for_a_writer_that_holds_the_write_lock() {
        let took = while_a_writer_holds_the_lock(|t| {
            assert!(
                t.await_capacity(Duration::from_millis(20)),
                "the tail is empty"
            );
        });
        assert!(took < Duration::from_millis(100), "{took:?}");
    }

    #[test]
    fn the_commit_hook_does_not_wait_for_a_writer_that_holds_the_write_lock() {
        let took = while_a_writer_holds_the_lock(|t| t.after_write_off_the_commit_path());
        assert!(took < Duration::from_millis(100), "{took:?}");
    }

    #[test]
    fn a_closed_tier_is_idle_with_room_and_not_idle_with_a_seal_due() {
        let t =
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap();
        assert!(t.await_idle(Duration::from_millis(50)));
        assert!(t.await_capacity(Duration::from_millis(50)));
        t.close();
        // as in Java: nothing due and room in the tail
        assert!(t.await_idle(Duration::from_millis(50)));
        assert!(t.await_capacity(Duration::from_millis(50)));
    }

    #[test]
    fn a_worker_that_ends_waits_for_a_registration_in_progress() {
        let t = Arc::new(
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap(),
        );
        let first = t.maint.worker_begin();
        let registering = lock(&t.maint.waker); // a worker B is registering
        let ender = {
            let t = t.clone();
            std::thread::spawn(move || t.maint.worker_ended(first))
        };
        while !t.maint.at_registration_lock.load(Ordering::Acquire) {
            std::thread::yield_now(); // A is at the lock: it cannot go on while B registers
        }
        assert!(
            !ender.is_finished(),
            "the end of A checks the token only under the registration lock"
        );
        t.maint.worker_begin(); // B registers, then lets go
        drop(registering);
        ender.join().unwrap();
        assert!(
            t.worker_alive(),
            "B is alive: the end of A did not mark it dead"
        );
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn a_writer_that_waits_for_room_runs_no_work_after_the_room_is_there() {
        let env = Switch::new();
        let mut cfg = quick();
        cfg.tail_limit = 4;
        cfg.hard_tail_factor = 2; // the hard limit is 8 rows
        cfg.max_segments = 1;
        cfg.merge_rate_per_sec = 1; // a merge of 12 rows takes about 12 s
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        for id in 0..4 {
            t.add(id, &[id as f32, 1.0]).unwrap();
        }
        env.run_queued(); // the first seal
        assert_eq!(t.segment_count(), 1);
        for id in 10..18 {
            t.add(id, &[id as f32, 1.0]).unwrap();
        }
        env.queued.lock().unwrap().clear();
        t.maint.queued.store(0, Ordering::Release);
        env.inline.store(true, Ordering::Release);
        let started = Instant::now();
        assert!(t.await_capacity(Duration::from_secs(5)));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the wait ended with the room, not after the paced merge: {:?}",
            started.elapsed()
        );
        assert_eq!(t.segment_count(), 2, "the seal ran, the merge did not");
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "files: Miri's isolation refuses the file system; the age seal is not a memory-safety test"
    )]
    fn sharing_a_tier_with_a_restored_tail_asks_for_its_age_seal_and_an_empty_one_does_nothing() {
        let dir = std::env::temp_dir().join(format!("tiervec-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let t = TieredIndex::create_with(2, Metric::L2, quick(), SumOrder::Scalar).unwrap();
        for id in 0..5 {
            t.add(id, &[id as f32, 1.0]).unwrap();
        }
        t.checkpoint(&dir).unwrap();
        t.close();
        drop(t);
        let mut cfg = quick();
        cfg.tail_age_ms = 60_000;
        let env = Switch::new();
        let t = TieredIndex::open_in_with(&dir, cfg.clone(), SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        assert_ne!(
            t.maint.age_asked.load(Ordering::Acquire),
            u64::MAX,
            "the restored tail got its timer without a write"
        );
        t.close();
        drop(t);
        let _ = std::fs::remove_dir_all(&dir);
        let empty = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        assert_eq!(empty.maint.age_asked.load(Ordering::Acquire), u64::MAX);
        assert!(
            env.queued.lock().unwrap().is_empty(),
            "an empty tier submits no build"
        );
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn apply_does_not_wait_for_the_maintenance_of_an_inline_host() {
        let env = Switch::new();
        let mut cfg = quick();
        cfg.tail_limit = 4;
        cfg.max_segments = 1;
        cfg.merge_rate_per_sec = 1; // a merge of 8 rows takes about 8 s
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        for round in 0..2 {
            for id in 0..4 {
                t.add(round * 10 + id, &[id as f32, 1.0]).unwrap();
            }
            t.seal_now().unwrap();
        }
        assert_eq!(t.segment_count(), 2, "a merge is due");
        env.queued.lock().unwrap().clear();
        t.maint.queued.store(0, Ordering::Release);
        env.inline.store(true, Ordering::Release);
        let started = Instant::now();
        t.apply(&crate::Batch::new(
            vec![crate::IdVector {
                id: 100,
                v: vec![1.0, 1.0],
            }],
            vec![],
        ))
        .unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "apply returned after the commit: {:?}",
            started.elapsed()
        );
        assert_eq!(
            t.segment_count(),
            2,
            "the merge did not run on the commit path"
        );
        assert_eq!(t.len(), 9);
    }

    #[test]
    fn the_largest_tail_age_does_not_overflow() {
        let mut cfg = quick();
        cfg.tail_age_ms = i64::MAX;
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, Switch::new())
            .unwrap()
            .shared();
        t.add(1, &[1.0, 1.0]).unwrap();
        assert!(!t.seal_due(), "about 292 million years");
        t.maintain();
        let standalone = TieredIndex::create_with(
            2,
            Metric::L2,
            {
                let mut c = quick();
                c.tail_age_ms = i64::MAX;
                c
            },
            SumOrder::Scalar,
        )
        .unwrap();
        standalone.add(1, &[1.0, 1.0]).unwrap();
        assert!(!standalone.seal_due());
    }

    #[test]
    fn a_refused_task_is_recorded_before_the_next_submission_can_start() {
        struct Refuses(crate::sync::AtomicBool);
        impl crate::HostEnv for Refuses {
            fn spawn(&self, _: crate::Task) {}
            fn try_spawn(&self, task: crate::Task) -> Result<(), crate::Task> {
                if self.0.load(Ordering::Acquire) {
                    Err(task)
                } else {
                    Ok(())
                }
            }
            fn acquire_build(&self, _: crate::BuildKind, _: u64) -> Option<crate::Permit> {
                Some(crate::Permit::granted())
            }
        }
        let env = Arc::new(Refuses(true.into()));
        let t = TieredIndex::create_in_with(2, Metric::L2, quick(), SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        t.add(1, &[1.0, 1.0]).unwrap();
        t.seal_now().unwrap();
        t.maint.queued.store(0, Ordering::Release);
        t.submit();
        assert!(t.maint.rejected.load(Ordering::Acquire));
        assert!(
            t.maint.queued.load(Ordering::Acquire) == 0,
            "the place is free for the next try"
        );
        assert_eq!(t.health(), Health::Failed);
        env.0.store(false, Ordering::Release);
        t.submit();
        assert!(
            !t.maint.rejected.load(Ordering::Acquire),
            "an accepted task clears it"
        );
        assert_eq!(t.health(), Health::Ok);
    }

    #[test]
    fn a_worker_thread_that_cannot_start_leaves_no_registration() {
        let t = Arc::new(
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap(),
        );
        let failed = t.spawn_worker_with(Duration::from_millis(50), |_, _task| {
            Err(std::io::Error::other("no thread"))
        });
        assert!(failed.is_err());
        assert!(!t.worker_alive(), "no worker is claimed");
        assert_eq!(
            t.health(),
            Health::Ok,
            "a thread that did not start is not a worker that died"
        );
        assert!(lock(&t.maint.waker).is_none(), "the wake-up is not kept");
        assert!(t.await_idle(Duration::from_millis(50)));
    }

    #[test]
    fn a_failed_start_keeps_the_registration_of_a_newer_worker() {
        let t = Arc::new(
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap(),
        );
        let newer = std::cell::RefCell::new(None);
        let failed = t.spawn_worker_with(Duration::from_millis(50), |_, task| {
            // a newer worker registers while this thread fails to start
            *newer.borrow_mut() = Some(t.spawn_merge_worker(Duration::from_millis(50)));
            drop(task);
            Err(std::io::Error::other("no thread"))
        });
        assert!(failed.is_err());
        assert!(
            t.worker_alive(),
            "the newer worker is still the tier's worker"
        );
        assert!(lock(&t.maint.waker).is_some());
        assert_eq!(t.health(), Health::Ok);
        // stopped and joined, so that no thread outlives the test (miri reports a detached thread as a leak)
        newer.take().unwrap().stop();
    }

    #[test]
    fn await_idle_is_false_when_a_worker_that_started_has_ended_by_itself() {
        let t = Arc::new(
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap(),
        );
        assert!(
            t.await_idle(Duration::from_millis(50)),
            "no worker was started"
        );
        let worker = t
            .spawn_worker_with(Duration::from_millis(50), |_, task| {
                drop(task); // the thread ends at once
                Ok(std::thread::spawn(|| {}))
            })
            .unwrap();
        assert_eq!(t.health(), Health::Failed);
        assert!(!t.await_idle(Duration::from_millis(50)));
        drop(worker);
        let t2 = Arc::new(
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap(),
        );
        t2.spawn_merge_worker(Duration::from_millis(50)).stop();
        assert!(
            t2.await_idle(Duration::from_millis(50)),
            "a worker that was stopped on purpose is not a failure"
        );
    }

    #[test]
    fn a_step_that_returns_late_does_not_undo_a_later_step_of_its_kind() {
        let t = Arc::new(
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap(),
        );
        let (took, took_rx) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel::<()>();
        let late = {
            let t = t.clone();
            std::thread::spawn(move || {
                t.step(SEAL, Work::Seal, || {
                    drop(t.lock_work()); // its turn: the lock is free again before the outcome is recorded
                    took.send(()).unwrap();
                    go_rx.recv().unwrap();
                    Err(Error::BuildRefused {
                        what: "a seal".into(),
                        needed: 2,
                        room: 1,
                    })
                })
            })
        };
        took_rx.recv().unwrap();
        // a later turn of the same kind seals, and its outcome is recorded first
        let later = t.step(SEAL, Work::Seal, || {
            drop(t.lock_work());
            Ok(Done::Ran)
        });
        assert_eq!(later.unwrap(), Some(Work::Seal));
        go.send(()).unwrap();
        assert!(matches!(
            late.join().unwrap(),
            Err(Error::BuildRefused { .. })
        ));
        assert!(
            t.last_error().is_none(),
            "the older refusal does not come back: {:?}",
            t.last_error()
        );
        assert!(t.ready(SEAL), "and it puts no backoff on the seal");
    }

    #[test]
    fn a_refusal_of_the_executor_stays_the_last_error_after_it_accepts_again() {
        struct Refuses(crate::sync::AtomicBool);
        impl crate::HostEnv for Refuses {
            fn spawn(&self, _: crate::Task) {}
            fn try_spawn(&self, task: crate::Task) -> Result<(), crate::Task> {
                if self.0.load(Ordering::Acquire) {
                    Err(task)
                } else {
                    Ok(())
                }
            }
            fn acquire_build(&self, _: crate::BuildKind, _: u64) -> Option<crate::Permit> {
                Some(crate::Permit::granted())
            }
        }
        let env = Arc::new(Refuses(true.into()));
        let t = TieredIndex::create_in_with(2, Metric::L2, quick(), SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        t.set_error(SEAL, &Error::Closed); // a seal that was refused and waits for its retry
        t.submit();
        assert_eq!(t.health(), Health::Failed);
        assert!(t.last_error().unwrap().contains("executor"));
        env.0.store(false, Ordering::Release);
        t.submit();
        assert_eq!(t.health(), Health::Ok);
        assert_eq!(
            t.last_error().as_deref(),
            Some(EXECUTOR_REFUSED),
            "as in Java the last error stays, beside Ok"
        );
        t.note_success(SEAL);
        assert!(t.last_error().is_some());
    }

    #[test]
    fn a_task_that_the_host_drops_without_running_frees_the_place() {
        let env = Switch::new();
        let t = TieredIndex::create_in_with(2, Metric::L2, quick(), SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        t.submit();
        assert_eq!(env.queued.lock().unwrap().len(), 1);
        assert_ne!(
            t.maint.queued.load(Ordering::Acquire),
            0,
            "the task holds it"
        );
        env.queued.lock().unwrap().clear(); // the host drops the accepted task
        assert_eq!(
            t.maint.queued.load(Ordering::Acquire),
            0,
            "the place is free again"
        );
        t.submit();
        assert_eq!(
            env.queued.lock().unwrap().len(),
            1,
            "a later submission reaches the host"
        );
        env.run_queued(); // a task that runs frees it too
        assert_eq!(t.maint.queued.load(Ordering::Acquire), 0);
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn a_wait_for_room_after_a_refused_seal_ends_at_its_deadline() {
        let env = Switch::new();
        let mut cfg = quick();
        cfg.tail_limit = 4;
        cfg.hard_tail_factor = 2;
        cfg.max_segments = 64; // no merge is due: the wait ends at its deadline and starts nothing else
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        for round in 0..2 {
            for id in 0..4 {
                t.add(round * 10 + id, &[id as f32, 1.0]).unwrap();
            }
            t.seal_now().unwrap();
        }
        for id in 100..108 {
            t.add(id, &[id as f32, 1.0]).unwrap(); // the tail is at its hard limit of 8
        }
        env.queued.lock().unwrap().clear();
        t.maint.queued.store(0, Ordering::Release);
        env.refuse_seal.store(true, Ordering::Release);
        env.inline.store(true, Ordering::Release);
        let started = Instant::now();
        // as in Java the tail is not frozen before the permit: a refused seal makes no room, and the wait ends at its deadline
        assert!(!t.await_capacity(Duration::from_millis(300)));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the wait ended at its deadline: {:?}",
            started.elapsed()
        );
        assert_eq!(
            t.view.load().tail.rows(),
            8,
            "the refused seal made no room"
        );
    }

    #[test]
    fn a_deadline_that_is_too_far_away_is_no_deadline() {
        let closed =
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap();
        closed.close();
        assert!(closed.await_idle(Duration::MAX), "nothing is due");
        assert!(closed.await_capacity(Duration::MAX), "the tail has room");
        let ready =
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap();
        assert!(ready.await_idle(Duration::MAX));
        assert!(ready.await_capacity(Duration::MAX));
    }

    #[test]
    fn a_late_success_does_not_undo_a_later_refusal() {
        /// runs the task of the first submission inline, and while that call has not returned a second submission is made and refused
        struct Reentrant {
            tier: std::sync::OnceLock<std::sync::Weak<TieredIndex>>,
            calls: crate::sync::AtomicU32,
        }
        impl crate::HostEnv for Reentrant {
            fn spawn(&self, _: crate::Task) {}
            fn try_spawn(&self, task: crate::Task) -> Result<(), crate::Task> {
                match self.calls.fetch_add(1, Ordering::AcqRel) {
                    0 => {
                        task(); // frees `queued`
                        let t = self.tier.get().unwrap().upgrade().unwrap();
                        t.submit(); // a later submission, refused, before this call returns
                        Ok(())
                    }
                    _ => Err(task),
                }
            }
            fn acquire_build(&self, _: crate::BuildKind, _: u64) -> Option<crate::Permit> {
                Some(crate::Permit::granted())
            }
        }
        let env = Arc::new(Reentrant {
            tier: std::sync::OnceLock::new(),
            calls: 0.into(),
        });
        let t = TieredIndex::create_in_with(2, Metric::L2, quick(), SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        env.tier.set(Arc::downgrade(&t)).unwrap();
        t.submit();
        assert_eq!(env.calls.load(Ordering::Acquire), 2);
        assert_eq!(
            t.health(),
            Health::Failed,
            "the refusal of the later submission stays: the older call that returned late did not clear it"
        );
    }

    #[test]
    fn a_host_that_panics_in_a_permit_does_not_keep_the_place_of_the_task() {
        struct Panics(crate::sync::AtomicBool);
        impl crate::HostEnv for Panics {
            fn spawn(&self, task: crate::Task) {
                task();
            }
            fn acquire_build(&self, _: crate::BuildKind, _: u64) -> Option<crate::Permit> {
                if self.0.load(Ordering::Acquire) {
                    panic!("the host failed in a permit");
                }
                Some(crate::Permit::granted())
            }
        }
        let env = Arc::new(Panics(true.into()));
        let mut cfg = quick();
        cfg.tail_limit = 4;
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for id in 0..4 {
                t.add(id, &[id as f32, 1.0]).unwrap(); // the fourth row makes a seal due, run inline
            }
        }));
        assert!(caught.is_err(), "the panic of the host came through");
        assert!(
            t.maint.queued.load(Ordering::Acquire) == 0,
            "the place of the task is free again"
        );
        env.0.store(false, Ordering::Release);
        t.maintain();
        assert_eq!(t.segment_count(), 1, "a later submission works");
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "files: Miri's isolation refuses the file system; the age seal is not a memory-safety test"
    )]
    fn a_host_that_keeps_its_tasks_does_not_keep_the_tier_or_its_directory() {
        let dir = std::env::temp_dir().join(format!("tiervec-weak-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let t = TieredIndex::create_with(2, Metric::L2, quick(), SumOrder::Scalar).unwrap();
        t.add(0, &[0.0, 1.0]).unwrap();
        t.checkpoint(&dir).unwrap();
        t.close();
        drop(t);
        let mut cfg = quick();
        cfg.tail_limit = 4;
        let env = Switch::new();
        let t = TieredIndex::open_in_with(&dir, cfg.clone(), SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        for id in 1..5 {
            t.add(id, &[id as f32, 1.0]).unwrap(); // a seal is due: a task is submitted and kept by the host
        }
        assert_eq!(env.queued.lock().unwrap().len(), 1);
        drop(t);
        let again = TieredIndex::open_with(&dir, cfg, SumOrder::Scalar);
        assert!(again.is_ok(), "the directory is free: {:?}", again.err());
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn a_newer_submission_keeps_its_place_when_an_older_one_unwinds() {
        /// runs the first task inline, and its permit panics; between the unwind of the task (which frees the place) and the unwind of the
        /// call of `submit` a newer submission takes the place and keeps its task
        struct Interleave {
            tier: std::sync::OnceLock<std::sync::Weak<TieredIndex>>,
            calls: crate::sync::AtomicU32,
            held: std::sync::Mutex<Vec<crate::Task>>,
        }
        impl crate::HostEnv for Interleave {
            fn spawn(&self, _: crate::Task) {}
            fn try_spawn(&self, task: crate::Task) -> Result<(), crate::Task> {
                if self.calls.fetch_add(1, Ordering::AcqRel) > 0 {
                    self.held.lock().unwrap().push(task);
                    return Ok(());
                }
                let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task));
                self.tier.get().unwrap().upgrade().unwrap().submit(); // takes the free place
                if let Err(panic) = unwound {
                    std::panic::resume_unwind(panic);
                }
                Ok(())
            }
            fn acquire_build(&self, _: crate::BuildKind, _: u64) -> Option<crate::Permit> {
                panic!("the host failed in a permit");
            }
        }
        let env = Arc::new(Interleave {
            tier: std::sync::OnceLock::new(),
            calls: 0.into(),
            held: std::sync::Mutex::new(Vec::new()),
        });
        let mut cfg = quick();
        cfg.tail_limit = 4;
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        env.tier.set(Arc::downgrade(&t)).unwrap();
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for id in 0..4 {
                t.add(id, &[id as f32, 1.0]).unwrap();
            }
        }));
        assert!(caught.is_err(), "the panic of the host came through");
        assert_eq!(env.calls.load(Ordering::Acquire), 2);
        assert_eq!(env.held.lock().unwrap().len(), 1);
        assert_ne!(
            t.maint.queued.load(Ordering::Acquire),
            0,
            "the newer submission still has the place: the unwind of the older call did not free it"
        );
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn work_that_the_commit_path_cut_is_asked_of_the_host_timer_once() {
        struct Timers {
            timers: std::sync::Mutex<Vec<(crate::Task, Duration)>>,
        }
        impl crate::HostEnv for Timers {
            fn spawn(&self, task: crate::Task) {
                task(); // inline
            }
            fn acquire_build(&self, _: crate::BuildKind, _: u64) -> Option<crate::Permit> {
                Some(crate::Permit::granted())
            }
            fn schedule(&self, task: crate::Task, delay: Duration) -> bool {
                self.timers.lock().unwrap().push((task, delay));
                true
            }
        }
        let env = Arc::new(Timers {
            timers: std::sync::Mutex::new(Vec::new()),
        });
        let mut cfg = quick();
        cfg.small_limit = 2;
        cfg.tail_limit = 40;
        cfg.tail_age_ms = 10;
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        t.add(1, &[1.0, 1.0]).unwrap(); // the age timer is asked for
        std::thread::sleep(Duration::from_millis(30));
        let run_timers = || {
            let due: Vec<_> = std::mem::take(&mut *env.timers.lock().unwrap());
            let n = due.len();
            for (task, _) in due {
                task();
            }
            n
        };
        assert_eq!(
            run_timers(),
            1,
            "the age timer fires below small_limit: nothing to seal"
        );
        assert_eq!(t.segment_count(), 0);
        t.apply(&crate::Batch::new(
            vec![crate::IdVector {
                id: 2,
                v: vec![2.0, 1.0],
            }],
            vec![],
        ))
        .unwrap();
        assert_eq!(
            t.segment_count(),
            0,
            "the commit thread did not run the seal"
        );
        assert_eq!(
            env.timers.lock().unwrap().len(),
            1,
            "the cut work is asked of the host timer"
        );
        t.apply(&crate::Batch::new(
            vec![crate::IdVector {
                id: 3,
                v: vec![3.0, 1.0],
            }],
            vec![],
        ))
        .unwrap();
        assert_eq!(env.timers.lock().unwrap().len(), 1, "one at a time");
        assert_eq!(run_timers(), 1);
        assert_eq!(
            t.segment_count(),
            1,
            "the timer callback sealed the aged tail"
        );
        assert_eq!(t.pending_tail(), 0);
    }

    #[test]
    fn a_claim_that_fails_takes_no_number() {
        let t =
            TieredIndex::create_in_with(2, Metric::L2, quick(), SumOrder::Scalar, Switch::new())
                .unwrap()
                .shared();
        t.submit();
        let held = t.maint.submit_gen.load(Ordering::Acquire);
        assert_eq!(
            t.maint.queued.load(Ordering::Acquire),
            held,
            "the place holds the number of the claim"
        );
        t.submit(); // the place is taken
        t.submit();
        assert_eq!(
            t.maint.submit_gen.load(Ordering::Acquire),
            held,
            "the numbers follow the claims: a submission that did not get the place has none"
        );
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn an_inline_seal_does_not_wait_behind_a_build_past_the_deadline() {
        let env = Switch::new();
        let mut cfg = quick();
        cfg.tail_limit = 4;
        cfg.hard_tail_factor = 2;
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        for id in 0..8 {
            t.add(id, &[id as f32, 1.0]).unwrap(); // the tail is at its hard limit
        }
        env.queued.lock().unwrap().clear();
        t.maint.queued.store(0, Ordering::Release);
        env.inline.store(true, Ordering::Release);
        let held = t.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let merge = std::thread::spawn(move || {
            let _turn = lock(&held.work); // a merge that holds the work lock for its whole run
            tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(500));
        });
        rx.recv().unwrap();
        let started = Instant::now();
        assert!(!t.await_capacity(Duration::from_millis(50)));
        assert!(
            started.elapsed() < Duration::from_millis(300),
            "the wait ended near its deadline: {:?}",
            started.elapsed()
        );
        assert_eq!(t.segment_count(), 0, "the seal was given up, not run late");
        merge.join().unwrap();
    }

    #[test]
    fn a_cut_step_keeps_the_failures_and_the_backoff() {
        let t =
            TieredIndex::create_with(4, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap();
        for _ in 0..DEGRADED_AFTER {
            t.note_failure(SEAL, &Error::Closed);
        }
        assert_eq!(t.health(), Health::Degraded);
        assert_eq!(t.step(SEAL, Work::Seal, || Ok(Done::Cut)).unwrap(), None);
        assert_eq!(
            t.health(),
            Health::Degraded,
            "a seal that was not tried did not work"
        );
        assert!(t.last_error().is_some());
        assert_eq!(
            t.step(SEAL, Work::Seal, || Ok(Done::Ran)).unwrap(),
            Some(Work::Seal)
        );
        assert_eq!(t.health(), Health::Ok);
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn a_seal_is_not_run_for_a_tail_that_is_not_due_once_the_lock_is_held() {
        let mut cfg = quick();
        cfg.small_limit = 100;
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, Switch::new())
            .unwrap();
        t.add(1, &[1.0, 1.0]).unwrap();
        assert!(!t.seal_due());
        assert!(matches!(t.seal_for_maintenance().unwrap(), Done::Idle));
        assert_eq!(
            t.segment_count(),
            0,
            "the tail below small_limit was not frozen"
        );
        assert_eq!(t.pending_tail(), 1);
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn an_inline_merge_does_not_wait_behind_a_build_past_the_deadline() {
        let env = Switch::new();
        let mut cfg = quick();
        cfg.tail_limit = 4;
        cfg.hard_tail_factor = 2;
        cfg.max_segments = 1;
        let t = Arc::new(
            TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env).unwrap(),
        );
        for round in 0..2 {
            for id in 0..4 {
                t.add(round * 10 + id, &[id as f32, 1.0]).unwrap();
            }
            t.seal_now().unwrap();
        }
        // the active tail is at its hard limit (8 rows), so a wait for room does not stop before the merge, and the seal is in its retry
        // backoff, so the merge is the step that reaches the lock
        for id in 100..108 {
            t.add(id, &[id as f32, 1.0]).unwrap();
        }
        assert!(t.merge_is_due());
        assert!(!t.inline_stop());
        let held = t.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let build = std::thread::spawn(move || {
            let _turn = lock(&held.work);
            tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(500));
        });
        rx.recv().unwrap();
        // the seal waits for its retry (50 ms) from here on, and the wait of the call below (30 ms) ends before that
        t.retry_later(SEAL);
        REACHED.with(|r| r.borrow_mut().clear());
        let started = Instant::now();
        let out = {
            let _limit = InlineLimit::set(Some(Instant::now() + Duration::from_millis(30)), true);
            t.maintain_step()
        };
        assert_eq!(out.unwrap(), None);
        assert!(
            started.elapsed() < Duration::from_millis(300),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(
            REACHED.with(|r| r.borrow().clone()),
            [MERGE],
            "the merge step is the one that waited for the lock"
        );
        assert_eq!(t.segment_count(), 2, "the merge did not run");
        build.join().unwrap();
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn a_seal_and_a_merge_are_cut_at_admission_when_the_wait_is_over() {
        let env = Switch::new();
        let mut cfg = quick();
        cfg.tail_limit = 4;
        cfg.hard_tail_factor = 2;
        cfg.max_segments = 1;
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env).unwrap();
        for round in 0..2 {
            for id in 0..4 {
                t.add(round * 10 + id, &[id as f32, 1.0]).unwrap();
            }
            t.seal_now().unwrap();
        }
        for id in 100..108 {
            t.add(id, &[id as f32, 1.0]).unwrap(); // a full tail, due for a seal
        }
        assert!(t.seal_due() && t.merge_is_due());
        {
            // the thread has the work lock and the wait is over: the check inside the admission (under the write lock) cuts it, whatever the
            // steps before it saw
            let _limit = InlineLimit::set(Some(Instant::now()), false);
            assert_eq!(t.seal_gated(t.lock_work(), true).unwrap(), Sealed::Cut);
            assert_eq!(
                t.merge_locked(false, t.lock_work()).unwrap(),
                MergeOutcome::Cut
            );
        }
        assert_eq!(t.view.load().tail.rows(), 8, "the tail was not frozen");
        assert_eq!(t.view.load().frozen.rows(), 0);
        assert_eq!(t.segment_count(), 2, "the merge did not start");
        // without the wait both go on
        assert_eq!(t.seal_gated(t.lock_work(), true).unwrap(), Sealed::Ran);
        assert_eq!(
            t.merge_locked(false, t.lock_work()).unwrap(),
            MergeOutcome::Ran
        );
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn a_permit_release_that_writes_does_not_run_maintenance_on_the_thread_that_holds_the_work_lock()
     {
        let env = Switch::new();
        let mut cfg = quick();
        cfg.tail_limit = 1;
        cfg.small_limit = 0;
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        t.add(1, &[1.0, 1.0]).unwrap(); // the host keeps its tasks for now
        env.queued.lock().unwrap().clear();
        t.maint.queued.store(0, Ordering::Release);
        let writer = Arc::downgrade(&t);
        let once = std::sync::atomic::AtomicBool::new(false);
        // the permit of the seal is released while the seal still holds `work`; the host writes from the release, and runs its tasks inline
        *env.on_seal_release.lock().unwrap() = Some(Arc::new(move || {
            if !once.swap(true, Ordering::SeqCst) {
                writer.upgrade().unwrap().add(2, &[2.0, 1.0]).unwrap();
            }
        }));
        env.inline.store(true, Ordering::Release);
        let (tx, rx) = std::sync::mpsc::channel();
        let sealing = t.clone();
        std::thread::spawn(move || {
            tx.send(sealing.seal_now()).ok();
        });
        let sealed = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the explicit seal waits for the lock that it holds itself");
        assert!(sealed.unwrap());
        assert_eq!(t.len(), 2);
        // the seal lets go of `work` before its permit is released (the counters of its sink are called there too), so the inline task of the host
        // may seal the row that the release wrote, on this thread, without waiting for a lock that the thread holds
        env.inline.store(false, Ordering::Release);
        assert!(!t.seal_due());
        assert_eq!(t.pending_tail(), 0); // sealed (and merged) by that task
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn a_turn_of_another_tier_inside_a_step_is_not_the_turn_of_the_step() {
        let env = Switch::new();
        let mut cfg = quick();
        cfg.tail_limit = 4;
        cfg.small_limit = 0;
        let a =
            TieredIndex::create_in_with(2, Metric::L2, cfg.clone(), SumOrder::Scalar, env.clone())
                .unwrap()
                .shared();
        let b = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        for _ in 0..10 {
            drop(b.lock_work()); // b is far ahead of a in turns
        }
        for id in 0..4 {
            a.add(id, &[id as f32, 1.0]).unwrap();
        }
        // the release of the permit of a's seal takes b's work lock, inside a's step
        let other = b.clone();
        *env.on_seal_release.lock().unwrap() = Some(Arc::new(move || drop(other.lock_work())));
        assert_eq!(a.maintain_step().unwrap(), Some(Work::Seal));
        let seen = lock(&a.maint.step_turn)[SEAL];
        assert!(
            seen > 0 && seen <= a.maint.turns.load(Ordering::Acquire),
            "a's seal was recorded with a turn number of a, not of b: {seen}"
        );
    }

    #[test]
    fn a_cut_step_does_not_hide_the_refusal_of_an_older_turn() {
        let t = TieredIndex::create_with(2, Metric::L2, quick(), SumOrder::Scalar).unwrap();
        let refused = t.step(SEAL, Work::Seal, || {
            drop(t.lock_work()); // the older turn
            // a later turn on another thread is cut after it took its turn, and returns first
            std::thread::scope(|s| {
                s.spawn(|| {
                    let cut = t.step(SEAL, Work::Seal, || {
                        drop(t.lock_work());
                        Ok(Done::Cut)
                    });
                    assert!(matches!(cut, Ok(None)));
                });
            });
            Err(Error::BuildRefused {
                what: "seal".into(),
                needed: 2,
                room: 1,
            })
        });
        assert!(refused.is_err());
        assert!(
            t.last_error().is_some(),
            "the refusal of the older turn was recorded"
        );
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn an_automatic_seal_is_checked_again_under_the_writer_lock() {
        let env = Switch::new();
        let mut cfg = quick();
        cfg.tail_limit = 4;
        cfg.small_limit = 4;
        let t =
            TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone()).unwrap();
        for id in 0..4 {
            t.add(id, &[id as f32, 1.0]).unwrap();
        }
        assert!(t.seal_due());
        // `apply` deletes rows between the check and the freeze
        t.delete(0).unwrap();
        assert_eq!(
            t.seal_gated(t.lock_work(), true).unwrap(),
            Sealed::NotDue,
            "the tail is below small_limit now"
        );
        assert_eq!(t.view.load().frozen.rows(), 0);
        assert_eq!(t.view.load().tail.rows(), 3);
        // a seal that failed on its frozen tail is retried whatever the size
        t.add(10, &[1.0, 1.0]).unwrap();
        t.delete(1).unwrap();
        {
            let _turn = t.lock_work();
            t.freeze().unwrap().expect("a tail"); // no swap: the build failed
        }
        assert!(t.frozen_waits());
        t.delete(2).unwrap();
        assert_eq!(t.seal_gated(t.lock_work(), true).unwrap(), Sealed::Ran);
        // the explicit seal takes a tail below small_limit
        t.add(20, &[1.0, 1.0]).unwrap();
        assert!(t.seal_now().unwrap());
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build and the checksums of a segment image are slow under Miri; loom, shuttle and the model test run the seal"
    )]
    fn a_tier_that_closes_during_an_inline_seal_has_the_room_that_the_seal_made() {
        let env = Switch::new();
        let mut cfg = quick();
        cfg.tail_limit = 4;
        cfg.hard_tail_factor = 2;
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, env.clone())
            .unwrap()
            .shared();
        for id in 0..8 {
            t.add(id, &[id as f32, 1.0]).unwrap(); // the tail is at its hard limit, and the host keeps its tasks
        }
        env.queued.lock().unwrap().clear();
        t.maint.queued.store(0, Ordering::Release);
        let closing = Arc::downgrade(&t);
        *env.on_seal_permit.lock().unwrap() = Some(Box::new(move || {
            // the tier is closed while its seal runs (the flag, as `close` would wait for this build)
            closing
                .upgrade()
                .unwrap()
                .closed
                .store(true, Ordering::Release);
        }));
        env.inline.store(true, Ordering::Release);
        assert!(
            t.await_capacity(Duration::from_secs(5)),
            "the seal made room: as in Java, the wait ends when the tail has room, closed or not"
        );
        assert!(t.view.load().tail.rows() < t.hard_tail());
    }

    /// the counters of `tiervec.seals` and `tiervec.merges` record the clock when they are entered, and take 30 ms
    #[derive(Default)]
    struct Stamps(Arc<std::sync::Mutex<Vec<(String, u64)>>>);

    impl crate::MetricSink for Stamps {
        fn counter(&self, name: &str) -> Box<dyn Fn(u64) + Send + Sync> {
            let name = name.to_string();
            let log = self.0.clone();
            Box::new(move |_| {
                log.lock().unwrap().push((name.clone(), clock_ns()));
                std::thread::sleep(Duration::from_millis(30));
            })
        }
        fn gauge(&self, _name: &str, _value: Box<dyn Fn() -> u64 + Send + Sync>) {}
    }

    struct SinkHost(Arc<Stamps>);

    impl crate::HostEnv for SinkHost {
        fn spawn(&self, task: crate::Task) {
            task();
        }
        fn acquire_build(&self, _kind: crate::BuildKind, _bytes: u64) -> Option<crate::Permit> {
            Some(crate::Permit::with_release(|| {}))
        }
        fn metrics(&self) -> Option<Arc<dyn crate::MetricSink>> {
            Some(self.0.clone())
        }
        fn schedule(&self, _task: crate::Task, _delay: Duration) -> bool {
            false
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "builds graphs and sleeps")]
    fn the_task_log_ends_before_the_first_callback_of_the_sink() {
        // A slow callback shifts both stamps of a task by the same amount when the end is read after it, so the length of the interval cannot
        // tell the orders apart (the interval test of tests/metrics.rs passes on both). The clock read when the sink is entered can: the logged
        // end is at or before it.
        let sink = Arc::new(Stamps::default());
        let t = TieredIndex::create_in_with(
            4,
            Metric::L2,
            quick(),
            SumOrder::Scalar,
            Arc::new(SinkHost(sink.clone())),
        )
        .unwrap()
        .shared();
        for round in 0..2 {
            for id in 0..50 {
                t.add(round * 1000 + id, &[id as f32, 1.0, 2.0, 3.0])
                    .unwrap();
            }
            assert!(t.seal_now().unwrap());
        }
        assert!(t.merge_now().unwrap());
        let s = t.stats();
        assert_eq!(s.task_kinds, vec![1, 1, 2], "two seals and a merge");
        let stamps = sink.0.lock().unwrap().clone();
        for (slot, name) in [
            (0, "tiervec.seals"),
            (1, "tiervec.seals"),
            (2, "tiervec.merges"),
        ] {
            let entered = stamps
                .iter()
                .filter(|(n, _)| n == name)
                .map(|(_, at)| *at)
                .nth(if slot == 1 { 1 } else { 0 })
                .expect("the sink was entered");
            assert!(
                s.task_end_ns[slot] <= entered,
                "task {slot} ends at {} ns, the sink was entered at {entered} ns",
                s.task_end_ns[slot]
            );
        }
    }
}
