//! The background merge worker: the thread that Java's worker is for merges (`TieredIndex` worker, "one worker" in `docs/DESIGN.md`).
//!
//! It wakes every `period`, or at once when the host calls [`MergeWorker::wake`] (after a seal), and runs [`TieredIndex::merge_if_due`], then
//! asks again while a merge ran, so a list that needs several merges gets them one after the other. A merge that is due and does not fit the
//! memory budget waits for the next round, as `merge_if_due` does. The worker holds a `Weak` pointer: it never keeps a tier alive, and it ends
//! by itself when the tier is dropped or closed. Nothing seals by itself yet (`seal-auto` is a row of the parity table), so a host that wants
//! the tail sealed calls `seal_now` and then `wake`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::error::Error;
use crate::tiered::TieredIndex;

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
    handle: Option<JoinHandle<()>>,
}

impl TieredIndex {
    /// Starts the thread that merges when a merge is due (see the module `worker`). The tier is not kept alive by it.
    pub fn spawn_merge_worker(self: &Arc<Self>, period: Duration) -> MergeWorker {
        let shared = Arc::new(Shared {
            state: Mutex::new((false, false)),
            signal: Condvar::new(),
            merges: AtomicU64::new(0),
            last_error: Mutex::new(None),
        });
        let (tier, mine) = (Arc::downgrade(self), Arc::clone(&shared));
        let handle = thread::Builder::new()
            .name("tiervec-merge".into())
            .spawn(move || run(tier, mine, period))
            .expect("a thread for the merge worker");
        MergeWorker {
            shared,
            handle: Some(handle),
        }
    }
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
        // before a merge: a tier that turns compact frees the memory that a merge needs (`MaintainTask` of Java)
        loop {
            if locked(&shared.state).0 {
                return; // stopped: the conversion that ran is done, the rest waits for the next worker
            }
            match t.relayout_now() {
                Ok(true) => {}
                Ok(false) => break,
                Err(Error::Closed) => return,
                Err(e) => {
                    *locked(&shared.last_error) = Some(e.to_string());
                    break;
                }
            }
        }
        if locked(&shared.state).0 {
            return;
        }
        loop {
            match t.merge_if_due() {
                Ok(true) => {
                    shared.merges.fetch_add(1, Ordering::AcqRel);
                    *locked(&shared.last_error) = None;
                    if locked(&shared.state).0 {
                        return;
                    }
                }
                Ok(false) => break,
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
        locked(&self.shared.state).1 = true;
        self.shared.signal.notify_all();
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
    }
}

impl Drop for MergeWorker {
    fn drop(&mut self) {
        self.end();
    }
}
