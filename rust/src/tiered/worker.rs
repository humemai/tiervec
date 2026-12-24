//! The background merge worker: the Rust form of the Java build's merge worker (`TieredIndex` worker, "one worker" in `docs/DESIGN.md`).
//!
//! It wakes every `period`, or at once when the host calls [`MergeWorker::wake`] (after a seal), and runs [`TieredIndex::merge_if_due`], then
//! asks again while a merge ran, so a list that needs several merges gets them one after the other. A merge that is due and does not fit the
//! memory budget waits for the next round, as `merge_if_due` does. The worker holds a `Weak` pointer: it never keeps a tier alive, and it ends
//! by itself when the tier is dropped or closed. It also seals: when the tail reaches `tail_limit` (or `effective_tail_limit`), or is older than `tail_age_ms` at the next
//! round, and it runs the changes of layout and the merges, one step at a time (`TieredIndex::maintain_step`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::error::Error;
use crate::tiered::{TieredIndex, Work};

struct Shared {
    /// whether the worker is asked to stop, and whether a wake-up is pending
    state: Mutex<(bool, bool)>,
    signal: Condvar,
    merges: AtomicU64,
    last_error: Mutex<Option<String>>,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A running merge worker. Dropping it stops the thread and waits for it.
pub struct MergeWorker {
    shared: Arc<Shared>,
    tier: Weak<TieredIndex>,
    /// the number of this worker in its tier (`Maint::worker_begin`)
    token: u64,
    handle: Option<JoinHandle<()>>,
}

impl TieredIndex {
    /// Starts the thread that merges when a merge is due (see the module `worker`). The tier is not kept alive by it.
    pub fn spawn_merge_worker(self: &Arc<Self>, period: Duration) -> MergeWorker {
        self.spawn_worker_with(period, |name, task| {
            thread::Builder::new().name(name.into()).spawn(task)
        })
        .expect("a thread for the merge worker")
    }

    /// `spawn_merge_worker` with the way to start the thread given: the registration is undone when it cannot be started
    pub(super) fn spawn_worker_with(
        self: &Arc<Self>,
        period: Duration,
        start: impl FnOnce(&str, Box<dyn FnOnce() + Send>) -> std::io::Result<JoinHandle<()>>,
    ) -> std::io::Result<MergeWorker> {
        let shared = Arc::new(Shared {
            // a tier that was just opened gets its 1-bit records now, not after the first period
            state: Mutex::new((false, self.one_bit_due())),
            signal: Condvar::new(),
            merges: AtomicU64::new(0),
            last_error: Mutex::new(None),
        });
        let (tier, mine) = (Arc::downgrade(self), Arc::clone(&shared));
        // the tier wakes the worker when its tail is full or a seal is due, and says whether it lives
        let waking = Arc::clone(&shared);
        let token = {
            let mut waker = locked(&self.maint.waker);
            *waker = Some(Box::new(move || wake(&waking)));
            self.maint.worker_begin()
        };
        // the guard exists before the thread: a thread that cannot be started drops it with the task, and the tier does not claim a worker
        let guard = Alive(Arc::downgrade(self), token);
        let handle = start(
            "tiervec-merge",
            Box::new(move || {
                let _guard = guard;
                run(tier, mine, period)
            }),
        );
        let handle = match handle {
            Ok(h) => h,
            Err(e) => {
                // the thread was not started: the registration is undone, so the tier does not look like one whose worker died (a newer
                // worker's registration stays: `worker_stopped` checks the number)
                let mut waker = locked(&self.maint.waker);
                if self.maint.worker_stopped(token) {
                    *waker = None;
                }
                return Err(e);
            }
        };
        Ok(MergeWorker {
            tier: Arc::downgrade(self),
            token,
            shared,
            handle: Some(handle),
        })
    }
}

/// tells the tier, when its worker thread ends, that the worker is gone (`health` is then FAILED unless the tier was closed)
struct Alive(Weak<TieredIndex>, u64);

impl Drop for Alive {
    fn drop(&mut self) {
        if let Some(t) = self.0.upgrade() {
            t.maint.worker_ended(self.1);
        }
    }
}

fn wake(shared: &Shared) {
    locked(&shared.state).1 = true;
    shared.signal.notify_all();
}

fn run(tier: Weak<TieredIndex>, shared: Arc<Shared>, period: Duration) {
    loop {
        {
            let mut state = locked(&shared.state);
            if !state.1 && !state.0 {
                state = shared
                    .signal
                    .wait_timeout(state, period)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            if state.0 {
                return;
            }
            state.1 = false;
        }
        let Some(t) = tier.upgrade() else { return };
        if t.closed.load(Ordering::Acquire) {
            return; // a closed tier has nothing left to maintain
        }
        // the steps of Java's `runOne`, one after the other while one ran: a seal, a change of layout (a tier that turns compact frees the memory
        // that a merge needs), a merge. A step that failed or that the budget refused waits for its retry (see `maintain.rs`).
        loop {
            if locked(&shared.state).0 {
                return; // stopped: the step that ran is done, the rest waits for the next worker
            }
            match t.maintain_step() {
                Ok(Some(Work::Merge)) => {
                    shared.merges.fetch_add(1, Ordering::AcqRel);
                    *locked(&shared.last_error) = None;
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(Error::Closed) => return,
                Err(e) => {
                    *locked(&shared.last_error) = Some(e.to_string());
                    break;
                }
            }
        }
    }
}

impl MergeWorker {
    /// asks the worker to look now instead of at the end of its period
    pub fn wake(&self) {
        wake(&self.shared);
    }

    /// the merges that the worker has made
    pub fn merges(&self) -> u64 {
        self.shared.merges.load(Ordering::Acquire)
    }

    /// the text of the error of the last round that failed, cleared by the next merge (`lastError` of Java)
    pub fn last_error(&self) -> Option<String> {
        locked(&self.shared.last_error).clone()
    }

    /// whether the thread is running (`workerAlive` of Java): false after `stop`, and after the tier was dropped or closed
    pub fn alive(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| !h.is_finished())
    }

    /// stops the thread and waits for it; a merge that runs finishes first
    pub fn stop(mut self) {
        self.end();
    }

    fn end(&mut self) {
        locked(&self.shared.state).0 = true;
        self.shared.signal.notify_all();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        // a worker that was stopped on purpose is not a failure of the tier: `health` looks at a worker that ended by itself
        if let Some(t) = self.tier.upgrade() {
            let mut waker = locked(&t.maint.waker);
            if t.maint.worker_stopped(self.token) {
                *waker = None; // only the worker that registered the wake-up clears it
            }
        }
    }
}

impl Drop for MergeWorker {
    fn drop(&mut self) {
        self.end();
    }
}
