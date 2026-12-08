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
use crate::sync::{AtomicU32, Mutex as SyncMutex, Weak};

/// failures in a row after which `health` says DEGRADED (`DEGRADED_AFTER`)
const DEGRADED_AFTER: u32 = 3;
/// the wait before the first retry of a refused or failed build, doubled each time up to the last (`FIRST_BACKOFF`, `MAX_BACKOFF`)
const FIRST_BACKOFF: Duration = Duration::from_millis(50);
const MAX_BACKOFF: Duration = Duration::from_secs(5);

/// How the background maintenance is doing (`TieredIndex.Health`). OK: the last seal and the last merge, if any, worked. DEGRADED: a seal, a
/// merge or a change of layout has failed 3 times in a row; it is retried, `last_error` holds the failure, and writes and searches go on (the
/// tail grows while seals fail). FAILED: the maintenance cannot run any more (the worker thread has ended, or the host's executor refuses the
/// task), so nothing is sealed or merged until the index is rebuilt in a new object.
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
}

thread_local! {
    /// While a thread waits with a deadline (`await_idle`, `await_capacity`), a task that the host runs on that thread (`HostEnv::spawn` may run
    /// it inline) starts no step after this moment, so that the wait is not stretched by the work it asked for.
    static INLINE_UNTIL: LocalCell<Option<Instant>> = const { LocalCell::new(None) };
}

/// sets `INLINE_UNTIL` for the thread until it is dropped
struct InlineLimit(Option<Instant>);

impl InlineLimit {
    fn set(until: Instant) -> InlineLimit {
        InlineLimit(INLINE_UNTIL.with(|c| c.replace(Some(until))))
    }
}

impl Drop for InlineLimit {
    fn drop(&mut self) {
        INLINE_UNTIL.with(|c| c.set(self.0));
    }
}

fn inline_limit_passed() -> bool {
    INLINE_UNTIL.with(|c| c.get().is_some_and(|until| Instant::now() >= until))
}

/// the kinds that wait before a retry
const SEAL: usize = 0;
const MERGE: usize = 1;
const RELAYOUT: usize = 2;

#[derive(Default, Clone, Copy)]
struct Backoff {
    wait: Duration,
    retry_at: Option<Instant>,
}

/// the state of the maintenance, in the tier
pub(super) struct Maint {
    /// the tier as a shared pointer, for the tasks that it submits (set by `TieredIndex::shared`)
    me: OnceLock<Weak<TieredIndex>>,
    queued: AtomicBool,
    rejected: AtomicBool,
    worker_started: AtomicBool,
    worker_alive: AtomicBool,
    /// the number of the worker that registered last: only that worker may clear its registration (two workers on one tier are a mistake, the
    /// newest is the one that counts)
    #[cfg(not(any(loom, shuttle)))]
    worker_token: AtomicU64,
    /// wakes the standalone worker, when there is one
    pub(super) waker: SyncMutex<Option<Box<dyn Fn() + Send + Sync>>>,
    fails: [AtomicU32; 3],
    backoff: SyncMutex<[Backoff; 3]>,
    pub(super) last_error: SyncMutex<Option<String>>,
    activity: AtomicU32,
    /// when the active tail got its first row, in nanoseconds after `base`; `u64::MAX` while it is empty
    tail_first: AtomicU64,
    base: Instant,
    /// asked of the timer already for the tail whose first row came at this time
    age_asked: AtomicU64,
    pub(super) counters: Counters,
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

impl Maint {
    pub(super) fn new() -> Maint {
        Maint {
            me: OnceLock::new(),
            queued: AtomicBool::new(false),
            rejected: AtomicBool::new(false),
            worker_started: AtomicBool::new(false),
            worker_alive: AtomicBool::new(false),
            #[cfg(not(any(loom, shuttle)))]
            worker_token: AtomicU64::new(0),
            waker: SyncMutex::new(None),
            fails: Default::default(),
            backoff: SyncMutex::new([Backoff::default(); 3]),
            last_error: SyncMutex::new(None),
            activity: AtomicU32::new(0),
            tail_first: AtomicU64::new(u64::MAX),
            base: Instant::now(),
            age_asked: AtomicU64::new(u64::MAX),
            counters: Counters::default(),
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
    /// Makes the tier shareable: the tasks that a host's executor runs for it (and the wake-ups of its tail) need a shared pointer to it. A tier
    /// that is used through an `Arc` already (`spawn_merge_worker` takes one) gets nothing more from this call.
    pub fn shared(self) -> Arc<TieredIndex> {
        let me = Arc::new(self);
        #[cfg(not(any(loom, shuttle)))]
        let _ = me.maint.me.set(Arc::downgrade(&me));
        me
    }

    /// how the background maintenance is doing, see [`Health`]; a closed tier keeps the state it had apart from `Failed`
    pub fn health(&self) -> Health {
        let m = &self.maint;
        let closed = self.closed.load(Ordering::Acquire);
        let failed = if self.hosted {
            m.rejected.load(Ordering::Acquire)
        } else {
            m.worker_started.load(Ordering::Acquire) && !m.worker_alive.load(Ordering::Acquire)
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

    /// the failure of the last background step that failed, cleared when a step of that kind works again (`lastError` of Java)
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

    fn has_maintenance(&self) -> bool {
        if self.hosted {
            self.maint.me.get().is_some()
        } else {
            self.maint.worker_alive.load(Ordering::Acquire)
        }
    }

    fn note_failure(&self, kind: usize, e: &Error) {
        self.maint.fails[kind].fetch_add(1, Ordering::AcqRel);
        self.maint.counters.failures.fetch_add(1, Ordering::AcqRel);
        *lock(&self.maint.last_error) = Some(e.to_string());
    }

    fn note_success(&self, kind: usize) {
        self.maint.fails[kind].store(0, Ordering::Release);
        lock(&self.maint.backoff)[kind] = Backoff::default();
    }

    /// a background build of this kind may start now (it is not waiting for a retry)
    fn ready(&self, kind: usize) -> bool {
        lock(&self.maint.backoff)[kind]
            .retry_at
            .is_none_or(|at| Instant::now() >= at)
    }

    /// a build of this kind waits before its next try, twice as long as the last time, up to five seconds; a host with a timer is asked to look
    /// again then (a host without one: the next write or `maintain` looks)
    fn retry_later(&self, kind: usize) {
        let wait = {
            let mut b = lock(&self.maint.backoff);
            let wait = (b[kind].wait * 2).clamp(FIRST_BACKOFF, MAX_BACKOFF);
            b[kind] = Backoff {
                wait,
                retry_at: Some(Instant::now() + wait),
            };
            wait
        };
        self.ask_timer(wait);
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
        let n = v.tail.rows();
        let cfg = self.cfg_now();
        let age_ns = cfg.tail_age_ms.max(0) as u64 * 1_000_000;
        if n == 0 || v.live < cfg.small_limit as usize {
            return false;
        }
        if n >= self.effective_tail_limit() {
            return true;
        }
        let first = self.maint.tail_first.load(Ordering::Acquire);
        age_ns > 0
            && first != u64::MAX
            && (self.maint.base.elapsed().as_nanos() as u64).saturating_sub(first) > age_ns
    }

    /// whether a failed seal left a frozen tail
    fn frozen_waits(&self) -> bool {
        lock(&self.write).frozen.is_some()
    }

    fn cfg_now(&self) -> Config {
        lock(&self.write).cfg.clone()
    }

    /// whether a change of layout is due (`relayoutNext() != null`)
    fn relayout_due(&self) -> bool {
        let w = lock(&self.write);
        if !Self::automatic(&w.cfg) || w.persist.is_none() {
            return false;
        }
        let compact = self.layout_of(&w).mapped;
        w.segs.iter().any(|p| p.segment.is_mapped() != compact)
    }

    /// whether any background step is due and not waiting for a retry (`due`)
    pub fn due(&self) -> bool {
        (self.ready(SEAL) && self.seal_due())
            || (self.ready(RELAYOUT) && self.relayout_due())
            || (self.ready(MERGE) && self.merge_is_due())
    }

    /// For a tier on a host: submits a maintenance task to the host's executor when a seal, a change of layout or a merge is due (a seal by age
    /// included) and no refused or failed build is still waiting for its retry. The tier calls it after every write; a host calls it from its
    /// timer when [`HostEnv::schedule`] has none. A standalone tier ignores the call.
    pub fn maintain(&self) {
        if !self.hosted || self.closed.load(Ordering::Acquire) {
            return;
        }
        self.ask_for_age_seal();
        if self.due() {
            self.submit();
        }
    }

    /// asks the host's timer, once per tail, to look again when the active tail is older than `tail_age_ms`
    fn ask_for_age_seal(&self) {
        let age = self.cfg_now().tail_age_ms.max(0) as u64;
        let first = self.maint.tail_first.load(Ordering::Acquire);
        if age == 0
            || first == u64::MAX
            || self.maint.age_asked.swap(first, Ordering::AcqRel) == first
        {
            return;
        }
        let waited = (self.maint.base.elapsed().as_nanos() as u64).saturating_sub(first);
        let left = (age * 1_000_000).saturating_sub(waited);
        self.ask_timer(Duration::from_nanos(left + 1_000_000)); // a tail that is old already is due now
    }

    fn submit(&self) {
        let Some(me) = self.maint.me.get().and_then(Weak::upgrade) else {
            return; // a tier that is not shared cannot hand itself to a task
        };
        if self
            .maint
            .queued
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return; // the task that is queued or running looks again when it ends
        }
        let task = Box::new(move || me.maintenance_task());
        match self.env.try_spawn(task) {
            Ok(()) => self.maint.rejected.store(false, Ordering::Release),
            Err(_refused) => {
                self.maint.queued.store(false, Ordering::Release);
                self.maint.rejected.store(true, Ordering::Release);
                *lock(&self.maint.last_error) =
                    Some("the executor of the host refused a task".into());
                self.maint.counters.failures.fetch_add(1, Ordering::AcqRel);
            }
        }
    }

    fn maintenance_task(&self) {
        let mut cut = false;
        while !self.closed.load(Ordering::Acquire) {
            if inline_limit_passed() {
                cut = true; // run inline by a thread that waits with a deadline: the next write or the host's timer takes it up
                break;
            }
            match self.maintain_step() {
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
            }
        }
        self.maint.queued.store(false, Ordering::Release);
        if !cut && !self.closed.load(Ordering::Acquire) && self.due() {
            self.submit(); // what became due after the last look, while the task still held its place
        }
    }

    /// One background step, when one is due and not waiting for a retry (`runOne` of Java), in the order of Java: a seal, a change of layout
    /// (before a merge: a tier that turns compact frees the memory that a merge needs), a merge. `Ok(None)` when none ran. A failed step counts
    /// toward `health` and waits before its retry; a build that the memory budget or the host refused is a deferral, not a failure.
    pub fn maintain_step(&self) -> Result<Option<Work>, Error> {
        if self.closed.load(Ordering::Acquire) {
            return Ok(None);
        }
        if self.ready(SEAL) && self.seal_due() {
            return self.step(SEAL, Work::Seal, || Ok((self.seal_now()?, false)));
        }
        if self.ready(RELAYOUT) && self.relayout_due() {
            return self.step(RELAYOUT, Work::Relayout, || {
                let did = self.relayout_now()?;
                // still due after a call that did nothing: the host refused the permit, so it waits
                Ok((did, !did && self.relayout_due()))
            });
        }
        if self.ready(MERGE) && self.merge_is_due() {
            return self.step(MERGE, Work::Merge, || {
                Ok(match self.merge(false)? {
                    MergeOutcome::Ran => (true, false),
                    // due, and the budget or the host would not let it run: it waits
                    MergeOutcome::Waited => (false, true),
                    MergeOutcome::Idle => (false, false),
                })
            });
        }
        Ok(None)
    }

    /// `run` says whether it did the work and whether the work was deferred (due, and refused by the budget or the host without an error). A
    /// deferral waits with a longer backoff each time and does not count as a success, which would start the backoff over.
    fn step(
        &self,
        kind: usize,
        step: Work,
        run: impl FnOnce() -> Result<(bool, bool), Error>,
    ) -> Result<Option<Work>, Error> {
        match run() {
            Ok((_, true)) => {
                self.maint.counters.deferrals.fetch_add(1, Ordering::AcqRel);
                self.retry_later(kind);
                Ok(None)
            }
            Ok((did, false)) => {
                self.note_success(kind);
                Ok(did.then_some(step))
            }
            Err(Error::Closed) => Ok(None),
            Err(e @ Error::BuildRefused { .. }) => {
                // the budget or the host said no: a deferral, retried later
                self.maint.counters.deferrals.fetch_add(1, Ordering::AcqRel);
                *lock(&self.maint.last_error) = Some(e.to_string());
                self.retry_later(kind);
                Err(e)
            }
            Err(e) => {
                self.note_failure(kind, &e);
                self.retry_later(kind);
                Err(e)
            }
        }
    }

    /// Waits until nothing is due (no seal, no change of layout, no merge) or the timeout ends (`awaitIdle`); true when the tier is idle. A
    /// tier that is closed, or a standalone tier whose worker has ended, is not idle. The wait runs no maintenance on its own thread, even for a
    /// host that runs its tasks inline: the work comes from the writes, the host's timer or the worker, and the deadline stands.
    pub fn await_idle(&self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if !self.seal_due() && !self.relayout_due() && !self.merge_is_due() {
                // a build that runs holds `work` (a forced merge too, which can be slow): then the tier is not idle yet, and the deadline stands
                if let Some(_turn) = try_lock(&self.work)
                    && !self.seal_due()
                    && !self.relayout_due()
                    && !self.merge_is_due()
                {
                    return true;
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
                let _limit = InlineLimit::set(Instant::now());
                self.maintain(); // a standalone tier ignores it
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        false
    }

    /// the most rows that the active tail may hold before a writer waits (`hardTail`)
    fn hard_tail(&self) -> usize {
        let cfg = self.cfg_now();
        let most = self.effective_tail_limit().max(cfg.small_limit as usize);
        (u64::from(cfg.hard_tail_factor) * most as u64).min(i32::MAX as u64 / 2) as usize
    }

    /// Waits until the active tail has room, or the deadline passes (`awaitCapacity`). A writer that waits needs the seal to run, so a host does
    /// not call this from the only thread of its executor. False when the tier is closed, has no maintenance, or the deadline passed. A host
    /// that runs its tasks inline makes the room on this thread: no step starts after the deadline, but one that started finishes.
    pub fn await_capacity(&self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        while self.view.load().tail.rows() >= self.hard_tail() {
            if self.closed.load(Ordering::Acquire)
                || !self.has_maintenance()
                || Instant::now() >= end
            {
                return false;
            }
            self.maint
                .counters
                .backpressure
                .fetch_add(1, Ordering::AcqRel);
            {
                // a host may run the seal on this thread, and then nobody else makes the room: it runs, but no step starts after the deadline
                let _limit = InlineLimit::set(end);
                self.after_write(true);
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        true
    }

    /// back pressure on `add`: a tier that has a maintenance waits, up to ten seconds, for the seal to make room
    pub(super) fn await_backpressure(&self) {
        if self.has_maintenance() && self.view.load().tail.rows() >= self.hard_tail() {
            self.await_capacity(Duration::from_secs(10));
        }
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

    /// the work of a seal, counted at its swap
    pub(super) fn count_seal(&self, rows: u64, took: Duration) {
        let c = &self.maint.counters;
        c.seals.fetch_add(1, Ordering::AcqRel);
        c.sealed_vectors.fetch_add(rows, Ordering::AcqRel);
        let ns = took.as_nanos() as u64;
        c.seal_nanos.fetch_add(ns, Ordering::AcqRel);
        max_to(&c.max_seal_nanos, ns);
    }

    /// the work of a merge, counted at its swap; `big` when it rewrote the segment with the most live rows
    pub(super) fn count_merge(&self, rows: u64, big: bool, took: Duration) {
        let c = &self.maint.counters;
        c.merges.fetch_add(1, Ordering::AcqRel);
        c.merged_vectors.fetch_add(rows, Ordering::AcqRel);
        if big {
            c.big_merges.fetch_add(1, Ordering::AcqRel);
            c.big_merged_vectors.fetch_add(rows, Ordering::AcqRel);
        }
        let ns = took.as_nanos() as u64;
        c.merge_nanos.fetch_add(ns, Ordering::AcqRel);
        max_to(&c.max_merge_nanos, ns);
    }

    /// marks the tier busy with a seal (1) or a merge (2) until the guard is dropped
    pub(super) fn busy(&self, kind: u32) -> Busy<'_> {
        self.maint.activity.store(kind, Ordering::Release);
        Busy(&self.maint.activity)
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

    /// an env that grants every permit, runs its tasks on the calling thread, and has no timer
    struct Inline;

    impl crate::HostEnv for Inline {
        fn spawn(&self, task: crate::Task) {
            task();
        }
        fn acquire_build(&self, _: crate::BuildKind, _: u64) -> Option<crate::Permit> {
            Some(crate::Permit::granted())
        }
    }

    fn quick() -> Config {
        let mut c = Config::defaults();
        c.small_limit = 0;
        c.tail_limit = 100_000;
        c.build_threads = 1;
        c
    }

    #[test]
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
        assert!(!t.seal_due(), "the tail is young");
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
                t.step(MERGE, Work::Merge, || Ok((false, true))).unwrap(),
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
            t.step(MERGE, Work::Merge, || Ok((true, false))).unwrap(),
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
    fn a_timed_wait_does_not_run_the_maintenance_of_an_inline_host() {
        let mut cfg = quick();
        cfg.tail_age_ms = 10;
        let t = TieredIndex::create_in_with(2, Metric::L2, cfg, SumOrder::Scalar, Arc::new(Inline))
            .unwrap()
            .shared();
        for id in 0..5 {
            t.add(id, &[id as f32, 1.0]).unwrap();
        }
        std::thread::sleep(Duration::from_millis(40));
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
}
