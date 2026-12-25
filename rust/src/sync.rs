//! The synchronization primitives of the write path, behind one name so that a test can swap them.
//!
//! Normally these are the types of `std` and the cell is an [`arc_swap::ArcSwap`]. With `RUSTFLAGS="--cfg loom"` they are the types of
//! `loom`, which runs a test under every interleaving of its threads allowed by the C11 memory model, and with `--cfg shuttle` those of
//! `shuttle`, which runs it under many random schedules. The internals of `arc-swap` use atomics that neither tool sees, so under both
//! the cell is a mutex around an `Arc`: the tests then check what this crate builds on top of a cell (the order of its stores, the marks, the
//! slot counts, the reclamation by the `Arc` count) and not `arc-swap` itself, which has tests of its own.

#[cfg(loom)]
mod imp {
    pub(crate) use super::NoWeak as Weak;
    pub(crate) use loom::sync::atomic::{
        AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering, fence,
    };
    pub(crate) use loom::sync::{Arc, Mutex, MutexGuard};
}

#[cfg(shuttle)]
mod imp {
    pub(crate) use super::NoWeak as Weak;
    pub(crate) use shuttle::sync::atomic::{
        AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering, fence,
    };
    pub(crate) use shuttle::sync::{Arc, Mutex, MutexGuard};
}

#[cfg(not(any(loom, shuttle)))]
mod imp {
    pub(crate) use std::sync::atomic::{
        AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering, fence,
    };
    pub(crate) use std::sync::{Arc, Mutex, MutexGuard, Weak};
}

/// `loom` and `shuttle` have no weak pointers: under them a tier is not hosted by an executor and this one never upgrades.
#[cfg(any(loom, shuttle))]
pub(crate) struct NoWeak<T>(std::marker::PhantomData<T>);

#[cfg(any(loom, shuttle))]
impl<T> Clone for NoWeak<T> {
    fn clone(&self) -> Self {
        NoWeak(std::marker::PhantomData)
    }
}

#[cfg(any(loom, shuttle))]
impl<T> NoWeak<T> {
    pub(crate) fn new() -> Self {
        NoWeak(std::marker::PhantomData)
    }

    pub(crate) fn upgrade(&self) -> Option<Arc<T>> {
        None
    }
}

pub(crate) use imp::*;

/// One turn of a short wait for another thread (`src/inplace/store.rs`).
#[inline]
pub(crate) fn pause() {
    #[cfg(loom)]
    loom::thread::yield_now();
    #[cfg(shuttle)]
    shuttle::thread::yield_now();
    #[cfg(not(any(loom, shuttle)))]
    std::hint::spin_loop();
}

/// Locks a mutex. A panic while it was held does not make the data wrong for the next holder: every write of this crate is made whole
/// before the lock is let go, or not made.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Locks a mutex if nobody holds it (`None` when another thread does); a poisoned mutex is taken, as in [`lock`].
pub(crate) fn try_lock<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    // loom reports with the error type of std
    #[cfg(shuttle)]
    use shuttle::sync::TryLockError;
    #[cfg(not(shuttle))]
    use std::sync::TryLockError;
    match m.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// The place where the current value is published: a writer stores a new `Arc`, a reader takes the one that is there. A value that no
/// cell and no reader holds any more is dropped by the last `Arc`.
pub(crate) struct Cell<T> {
    #[cfg(not(any(loom, shuttle)))]
    inner: arc_swap::ArcSwap<T>,
    #[cfg(any(loom, shuttle))]
    inner: Mutex<Arc<T>>,
}

#[cfg(not(any(loom, shuttle)))]
impl<T> Cell<T> {
    pub(crate) fn new(value: Arc<T>) -> Self {
        Cell {
            inner: arc_swap::ArcSwap::new(value),
        }
    }

    /// `load` for a short look, without a count of the reference
    pub(crate) fn guard(&self) -> arc_swap::Guard<Arc<T>> {
        self.inner.load()
    }

    pub(crate) fn load(&self) -> Arc<T> {
        self.inner.load_full()
    }

    pub(crate) fn store(&self, value: Arc<T>) {
        self.inner.store(value);
    }
}

#[cfg(any(loom, shuttle))]
impl<T> Cell<T> {
    pub(crate) fn new(value: Arc<T>) -> Self {
        Cell {
            inner: Mutex::new(value),
        }
    }

    pub(crate) fn guard(&self) -> Arc<T> {
        self.load()
    }

    pub(crate) fn load(&self) -> Arc<T> {
        Arc::clone(&lock(&self.inner))
    }

    pub(crate) fn store(&self, value: Arc<T>) {
        *lock(&self.inner) = value;
    }
}
