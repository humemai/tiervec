//! The slot store: codes, links, slot states, external ids, the free list, and the reclaim of deleted slots.
//!
//! A slot's code is written only while the slot is `WRITING`, and a slot is handed out again only when no reader that could have seen its old row is
//! left ([`Epochs`]). Readers read a code only after they saw `LIVE` or `FROZEN` with an acquire load, inside a [`Guard`]. That is the whole safety
//! argument for the `UnsafeCell` below.

use parking_lot::{Mutex, RwLock};
use std::alloc::Layout;
use std::cell::UnsafeCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

pub const FREE: u8 = 0;
pub const LIVE: u8 = 1;
pub const RETIRED: u8 = 2;
pub const WRITING: u8 = 3;
pub const FROZEN: u8 = 4;

/// The start point's slot.
pub const START: u32 = 0;

const LOCK_GROUP: usize = 16;

/// A type for which all zero bytes are a valid value.
///
/// # Safety
/// Only for types of which that is true.
unsafe trait Zeroed {}
// SAFETY: atomics of integers and arrays of bytes
unsafe impl Zeroed for AtomicU8 {}
// SAFETY: as above
unsafe impl Zeroed for AtomicU32 {}
// SAFETY: as above
unsafe impl Zeroed for AtomicU64 {}

/// 64 bytes of codes. Aligned to 16 only, so that `alloc_zeroed` is the allocator's `calloc`: pages that are never written are never resident
/// (above the allocator's own alignment it is an allocation and a `memset`). The store starts its codes at the first 64-byte boundary.
#[repr(C, align(16))]
struct Line(UnsafeCell<[u8; 64]>);
// SAFETY: bytes; who may write them and when is the module's rule above
unsafe impl Zeroed for Line {}
// SAFETY: as above
unsafe impl Sync for Line {}

/// Zeroed memory from the allocator: pages that are never written are never resident, and a too large request is an error, not an abort.
fn zeroed<T: Zeroed>(n: usize) -> Result<Box<[T]>, String> {
    let layout = Layout::array::<T>(n).map_err(|e| e.to_string())?;
    if layout.size() == 0 {
        return Ok(Box::default());
    }
    // SAFETY: the layout has a non-zero size
    let p = unsafe { std::alloc::alloc_zeroed(layout) }.cast::<T>();
    if p.is_null() {
        return Err(format!("out of memory ({} bytes)", layout.size()));
    }
    // SAFETY: n values of T, all zero (valid by `Zeroed`), allocated by the global allocator with the layout of [T; n]
    Ok(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, n)) })
}

/// Two reader counters and an epoch number. A reader counts itself in the current epoch's counter; the epoch advances only when the other counter
/// is empty, so an item retired in epoch `e` is unseen by everybody once the epoch is `e + 2`.
#[derive(Default)]
pub struct Epochs {
    now: AtomicUsize,
    readers: [Padded; 2],
}

#[derive(Default)]
#[repr(align(128))]
struct Padded(AtomicUsize);

pub struct Guard<'a>(&'a AtomicUsize);

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Epochs {
    pub fn current(&self) -> usize {
        self.now.load(Ordering::SeqCst)
    }

    pub fn enter(&self) -> Guard<'_> {
        loop {
            let e = self.now.load(Ordering::SeqCst);
            let c = &self.readers[e & 1].0;
            c.fetch_add(1, Ordering::SeqCst);
            if self.now.load(Ordering::SeqCst) == e {
                return Guard(c);
            }
            c.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// The slots that are not in use.
#[derive(Default)]
pub struct Free {
    pub queue: VecDeque<u32>,
    /// retired in the current epoch and in the one before
    pub current: Vec<u32>,
    pub previous: Vec<u32>,
    /// the lowest slot that was never handed out
    pub minted: usize,
}

pub struct LinkWrite {
    pub changed: bool,
}

pub struct Store {
    pub slots: usize,
    pub code_bytes: usize,
    lines_per_slot: usize,
    /// one line more than the slots need: the codes start `lead` bytes in, at a 64-byte boundary
    codes: Box<[Line]>,
    lead: usize,
    state: Box<[AtomicU8]>,
    ids: Box<[AtomicU64]>,
    /// `max_degree + 1` words per slot: the length, then the neighbors
    links: Box<[AtomicU32]>,
    pub max_degree: usize,
    locks: Vec<RwLock<()>>,
    pub epochs: Epochs,
    pub free: Mutex<Free>,
}

impl Store {
    /// `slots` includes the start point's slot.
    pub fn new(slots: usize, code_bytes: usize, max_degree: usize) -> Result<Self, String> {
        if slots < 2 || slots >= u32::MAX as usize || code_bytes == 0 || max_degree == 0 {
            return Err("capacity, code size or degree out of range".into());
        }
        let lines_per_slot = code_bytes.div_ceil(64);
        let size = |per: usize| slots.checked_mul(per).ok_or("the index is too large");
        let lines = size(lines_per_slot)?
            .checked_add(1)
            .ok_or("the index is too large")?;
        let codes: Box<[Line]> = zeroed(lines)?;
        let lead = codes.as_ptr().addr().wrapping_neg() % 64;
        Ok(Self {
            slots,
            code_bytes,
            lines_per_slot,
            codes,
            lead,
            state: zeroed(slots)?,
            ids: zeroed(slots)?,
            links: zeroed(size(max_degree + 1)?)?,
            max_degree,
            locks: (0..slots.div_ceil(LOCK_GROUP))
                .map(|_| RwLock::new(()))
                .collect(),
            epochs: Epochs::default(),
            free: Mutex::new(Free {
                minted: START as usize + 1,
                ..Free::default()
            }),
        })
    }

    pub fn state(&self, slot: u32) -> u8 {
        self.state[slot as usize].load(Ordering::Acquire)
    }

    pub fn set_state(&self, slot: u32, s: u8) {
        self.state[slot as usize].store(s, Ordering::Release);
    }

    pub fn readable(&self, slot: u32) -> bool {
        (slot as usize) < self.slots && matches!(self.state(slot), LIVE | FROZEN)
    }

    pub fn id(&self, slot: u32) -> u64 {
        self.ids[slot as usize].load(Ordering::Relaxed)
    }

    pub fn set_id(&self, slot: u32, id: u64) {
        self.ids[slot as usize].store(id, Ordering::Relaxed);
    }

    fn code_ptr(&self, slot: usize) -> *mut u8 {
        let at = slot * self.lines_per_slot;
        assert!(at + self.lines_per_slot < self.codes.len());
        let base = self.codes.as_ptr().cast::<UnsafeCell<u8>>();
        // SAFETY: `lead` is below one line, and the slice has one line more than the slots need
        UnsafeCell::raw_get(unsafe { base.add(self.lead + at * 64) })
    }

    /// The code of a slot, `None` if it has none to read. The caller holds a [`Guard`] for as long as it uses the slice.
    pub fn code(&self, slot: u32) -> Option<&[u8]> {
        if !self.readable(slot) {
            return None;
        }
        // SAFETY: in bounds (a slot's lines are consecutive and hold `code_bytes`); published, and not rewritten while the caller's guard lives
        Some(unsafe { std::slice::from_raw_parts(self.code_ptr(slot as usize), self.code_bytes) })
    }

    /// # Safety
    /// The caller owns the slot: it is `WRITING` (from [`Store::acquire`]) or the store is not shared yet.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn code_mut(&self, slot: u32) -> &mut [u8] {
        let p = self.code_ptr(slot as usize);
        // SAFETY: in bounds by the index above; exclusive by the caller's contract
        unsafe { std::slice::from_raw_parts_mut(p, self.code_bytes) }
    }

    pub fn prefetch(&self, slot: u32) {
        let slot = slot as usize;
        if slot >= self.slots {
            return;
        }
        let p = self.code_ptr(slot);
        for line in 0..self.lines_per_slot {
            // SAFETY: inside this slot's lines; a prefetch hint reads nothing
            unsafe { diskann_vector::prefetch_cache_line(p.add(line * 64).cast::<i8>()) };
        }
    }

    pub fn links(&self, slot: u32, out: &mut Vec<u32>) {
        let row = self.row(slot);
        let _g = self.locks[slot as usize / LOCK_GROUP].read();
        let n = (row[0].load(Ordering::Relaxed) as usize).min(self.max_degree);
        out.clear();
        out.extend(row[1..=n].iter().map(|x| x.load(Ordering::Relaxed)));
    }

    fn row(&self, slot: u32) -> &[AtomicU32] {
        let w = self.max_degree + 1;
        &self.links[slot as usize * w..][..w]
    }

    /// Read, change and write one adjacency list under its write lock. `change` gets the stored list and returns what to append to it
    /// (`replace`: the list that takes its place). Returns the old and the new length, and whether a stored word changed.
    pub fn write_links(&self, slot: u32, new: &[u32], replace: bool) -> LinkWrite {
        let row = self.row(slot);
        let _g = self.locks[slot as usize / LOCK_GROUP].write();
        let old = (row[0].load(Ordering::Relaxed) as usize).min(self.max_degree);
        let mut n = if replace { 0 } else { old };
        let mut changed = false;
        // never a neighbor twice (an appended back edge can be there already, a stale link to a reused slot): a load refuses such a list
        for &v in new {
            if n == self.max_degree {
                break;
            }
            if row[1..=n].iter().any(|w| w.load(Ordering::Relaxed) == v) {
                continue;
            }
            changed |= row[1 + n].swap(v, Ordering::Relaxed) != v;
            n += 1;
        }
        changed |= n != old;
        row[0].store(n as u32, Ordering::Relaxed);
        LinkWrite { changed }
    }

    /// A slot to write into, in state `WRITING`: a reclaimed one first, else a new one. `None`: the index is full.
    pub fn acquire(&self) -> Option<u32> {
        loop {
            let mut free = self.free.lock();
            if let Some(s) = free.queue.pop_front() {
                self.set_state(s, WRITING);
                return Some(s);
            }
            if free.minted < self.slots {
                let s = free.minted as u32;
                free.minted += 1;
                self.set_state(s, WRITING);
                return Some(s);
            }
            if free.current.is_empty() && free.previous.is_empty() {
                return None;
            }
            // removed slots wait for the searches that began before the removal; those end, so wait for them
            if self.advance(&mut free) == 0 {
                drop(free);
                std::thread::yield_now();
            }
        }
    }

    /// A retired slot waits here until no reader can hold it.
    pub fn retire(&self, slot: u32) {
        self.free.lock().current.push(slot);
    }

    /// Advances the epoch if it can; returns the number of slots that became free.
    pub fn advance(&self, free: &mut Free) -> usize {
        let e = self.epochs.now.load(Ordering::SeqCst);
        if self.epochs.readers[(e + 1) & 1].0.load(Ordering::SeqCst) != 0 {
            return 0;
        }
        let ripe = std::mem::replace(&mut free.previous, std::mem::take(&mut free.current));
        for &s in &ripe {
            self.set_state(s, FREE);
            free.queue.push_back(s);
        }
        self.epochs.now.store(e + 1, Ordering::SeqCst);
        ripe.len()
    }

    /// The bytes of the slots that were handed out: codes, links, state and id.
    pub fn bytes_used(&self) -> usize {
        let n = self.free.lock().minted;
        n * (self.lines_per_slot * 64 + (self.max_degree + 1) * 4 + 1 + 8)
    }
}
