//! The memory copy of the graph: codes, links, slot states, and external ids in chunks of 65,536 slots. It grows by one chunk, with nothing
//! copied and nothing built again. Taken from `../../752-core-bakeoff/adapters/diskann3-store/src/store.rs` and changed: chunks, a `DEAD` state
//! (deleted in the database, not yet cleaned up: never returned, but part of the graph until its own repair), and a free set that another handle's changes can
//! edit.
//!
//! A slot's code is written only while the slot is `WRITING`, and a slot is handed out again only when no reader that could have seen its old
//! row is left ([`Epochs`]). Readers read a code only after they saw `LIVE`, `FROZEN`, or `DEAD` with an acquire load, inside a [`Guard`].

use parking_lot::{Mutex, RwLock};
use std::alloc::Layout;
use std::cell::UnsafeCell;
use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

pub const FREE: u8 = 0;
pub const LIVE: u8 = 1;
pub const RETIRED: u8 = 2;
pub const WRITING: u8 = 3;
pub const FROZEN: u8 = 4;
pub const DEAD: u8 = 5;

/// The start point's slot.
pub const START: u32 = 0;

const LOCK_GROUP: usize = 16;
const CHUNK_BITS: u32 = 16;
const CHUNK: usize = 1 << CHUNK_BITS;
/// 268 million slots
const CHUNKS: usize = 4096;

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
/// (above the allocator's own alignment it is an allocation and a `memset`). A chunk starts its codes at the first 64-byte boundary.
#[repr(C, align(16))]
struct Line(UnsafeCell<[u8; 64]>);
// SAFETY: bytes; who may write them and when is the module's rule above
unsafe impl Zeroed for Line {}
// SAFETY: as above
unsafe impl Sync for Line {}

/// Zeroed memory from the allocator: pages that are never written are never resident.
fn zeroed<T: Zeroed>(n: usize) -> Box<[T]> {
    let layout = Layout::array::<T>(n).expect("the size of a chunk");
    // SAFETY: a chunk has a non-zero size
    let p = unsafe { std::alloc::alloc_zeroed(layout) }.cast::<T>();
    if p.is_null() {
        std::alloc::handle_alloc_error(layout);
    }
    // SAFETY: n values of T, all zero (valid by `Zeroed`), allocated by the global allocator with the layout of [T; n]
    unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, n)) }
}

struct Chunk {
    /// one line more than the slots need: the codes start `lead` bytes in, at a 64-byte boundary
    codes: Box<[Line]>,
    lead: usize,
    state: Box<[AtomicU8]>,
    ids: Box<[AtomicU64]>,
    /// `max_degree + 1` words per slot: the length, then the neighbors
    links: Box<[AtomicU32]>,
    locks: Vec<RwLock<()>>,
}

/// Two reader counters and an epoch number. A reader counts itself in the current epoch's counter; the epoch advances only when the other
/// counter is empty, so an item retired in epoch `e` is unseen by everybody once the epoch is `e + 2`.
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
struct Free {
    ready: BTreeSet<u32>,
    /// retired in the current epoch and in the one before
    current: Vec<u32>,
    previous: Vec<u32>,
    /// the lowest slot that was never handed out
    minted: usize,
}

pub struct Store {
    pub code_bytes: usize,
    lines_per_slot: usize,
    pub max_degree: usize,
    chunks: Box<[OnceLock<Chunk>]>,
    pub epochs: Epochs,
    free: Mutex<Free>,
}

impl Store {
    pub fn new(code_bytes: usize, max_degree: usize) -> Self {
        let s = Self {
            code_bytes,
            lines_per_slot: code_bytes.div_ceil(64),
            max_degree,
            chunks: (0..CHUNKS).map(|_| OnceLock::new()).collect(),
            epochs: Epochs::default(),
            free: Mutex::new(Free {
                minted: START as usize + 1,
                ..Free::default()
            }),
        };
        s.grow(START);
        s
    }

    /// The chunk of a slot, made if it is not there.
    fn grow(&self, slot: u32) -> &Chunk {
        self.chunks[slot as usize >> CHUNK_BITS].get_or_init(|| {
            let codes: Box<[Line]> = zeroed(CHUNK * self.lines_per_slot + 1);
            Chunk {
                lead: codes.as_ptr().addr().wrapping_neg() % 64,
                codes,
                state: zeroed(CHUNK),
                ids: zeroed(CHUNK),
                links: zeroed(CHUNK * (self.max_degree + 1)),
                locks: (0..CHUNK / LOCK_GROUP).map(|_| RwLock::new(())).collect(),
            }
        })
    }

    /// The chunk of a slot that exists, and the slot's place in it.
    #[inline]
    fn at(&self, slot: u32) -> Option<(&Chunk, usize)> {
        let c = self.chunks.get(slot as usize >> CHUNK_BITS)?.get()?;
        Some((c, slot as usize & (CHUNK - 1)))
    }

    pub fn exists(&self, slot: u32) -> bool {
        self.at(slot).is_some()
    }

    #[inline]
    pub fn state(&self, slot: u32) -> u8 {
        self.at(slot)
            .map_or(FREE, |(c, i)| c.state[i].load(Ordering::Acquire))
    }

    pub fn set_state(&self, slot: u32, s: u8) {
        self.grow(slot).state[slot as usize & (CHUNK - 1)].store(s, Ordering::Release);
    }

    /// Whether a list may point at this slot. A `DEAD` one too: the library's in-place delete repairs one node at a time and needs every
    /// other to be part of the graph, or the repair of one would cut the edges to those that wait.
    pub fn linkable(&self, slot: u32) -> bool {
        matches!(self.state(slot), LIVE | FROZEN | DEAD)
    }

    pub fn id(&self, slot: u32) -> u64 {
        self.at(slot)
            .map_or(0, |(c, i)| c.ids[i].load(Ordering::Relaxed))
    }

    pub fn set_id(&self, slot: u32, id: u64) {
        self.grow(slot).ids[slot as usize & (CHUNK - 1)].store(id, Ordering::Relaxed);
    }

    fn code_ptr(&self, c: &Chunk, i: usize) -> *mut u8 {
        let at = i * self.lines_per_slot;
        assert!(at + self.lines_per_slot < c.codes.len());
        let base = c.codes.as_ptr().cast::<UnsafeCell<u8>>();
        // SAFETY: `lead` is below one line, and the slice has one line more than the slots need
        UnsafeCell::raw_get(unsafe { base.add(c.lead + at * 64) })
    }

    /// The code of a slot that a search may walk over, `None` otherwise. The caller holds a [`Guard`] for as long as it uses the slice.
    #[inline]
    pub fn code(&self, slot: u32) -> Option<&[u8]> {
        let (c, i) = self.at(slot)?;
        if !matches!(c.state[i].load(Ordering::Acquire), LIVE | FROZEN | DEAD) {
            return None;
        }
        // SAFETY: in bounds (a slot's lines are consecutive and hold `code_bytes`); published, and not rewritten while the caller's guard lives
        Some(unsafe { std::slice::from_raw_parts(self.code_ptr(c, i), self.code_bytes) })
    }

    /// # Safety
    /// The caller owns the slot: it is `WRITING` and no reader of its old content is left.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn code_mut(&self, slot: u32) -> &mut [u8] {
        let c = self.grow(slot);
        let p = self.code_ptr(c, slot as usize & (CHUNK - 1));
        // SAFETY: in bounds; exclusive by the caller's contract
        unsafe { std::slice::from_raw_parts_mut(p, self.code_bytes) }
    }

    pub fn prefetch(&self, slot: u32) {
        let Some((c, i)) = self.at(slot) else {
            return;
        };
        let p = self.code_ptr(c, i);
        for line in 0..self.lines_per_slot {
            // SAFETY: inside this slot's lines; a prefetch hint reads nothing
            unsafe { diskann_vector::prefetch_cache_line(p.add(line * 64).cast::<i8>()) };
        }
    }

    pub fn links(&self, slot: u32, out: &mut Vec<u32>) {
        out.clear();
        let Some((c, i)) = self.at(slot) else {
            return;
        };
        let w = self.max_degree + 1;
        let row = &c.links[i * w..][..w];
        let _g = c.locks[i / LOCK_GROUP].read();
        let n = (row[0].load(Ordering::Relaxed) as usize).min(self.max_degree);
        out.extend(row[1..=n].iter().map(|x| x.load(Ordering::Relaxed)));
    }

    /// Replaces (or appends to) one adjacency list under its write lock. Returns whether a stored word changed.
    pub fn write_links(&self, slot: u32, new: &[u32], replace: bool) -> bool {
        let c = self.grow(slot);
        let i = slot as usize & (CHUNK - 1);
        let w = self.max_degree + 1;
        let row = &c.links[i * w..][..w];
        let _g = c.locks[i / LOCK_GROUP].write();
        let old = (row[0].load(Ordering::Relaxed) as usize).min(self.max_degree);
        let mut n = if replace { 0 } else { old };
        let mut changed = false;
        // never a neighbor twice (an appended back edge can be there already, a stale link to a reused slot)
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
        changed
    }

    /// A slot to write into, in state `WRITING`: the lowest reclaimed one, else a new one. `None`: all 268 million are used.
    pub fn acquire(&self) -> Option<u32> {
        loop {
            let mut free = self.free.lock();
            if let Some(s) = free.ready.pop_first() {
                self.set_state(s, WRITING);
                return Some(s);
            }
            if free.minted < CHUNKS * CHUNK {
                let s = free.minted as u32;
                free.minted += 1;
                self.set_state(s, WRITING);
                return Some(s);
            }
            if free.current.is_empty() && free.previous.is_empty() {
                return None;
            }
            if self.advance_locked(&mut free) == 0 {
                drop(free);
                std::thread::yield_now();
            }
        }
    }

    /// A retired slot waits here until no reader can hold it.
    pub fn retire(&self, slot: u32) {
        self.free.lock().current.push(slot);
    }

    /// The database has a row in this slot (another handle put it there, or the graph is being loaded).
    pub fn taken(&self, slot: u32) {
        let mut free = self.free.lock();
        let s = slot as usize;
        if s >= free.minted {
            let gap = free.minted as u32..slot;
            free.ready.extend(gap);
            free.minted = s + 1;
        }
        free.ready.remove(&slot);
        free.current.retain(|x| *x != slot);
        free.previous.retain(|x| *x != slot);
    }

    /// The database has no row in this slot. The caller keeps every search out while it does this.
    pub fn emptied(&self, slot: u32) {
        let mut free = self.free.lock();
        if (slot as usize) < free.minted {
            self.set_state(slot, FREE);
            free.ready.insert(slot);
            // retired here and emptied by another's writes: a later epoch must not free it a second time
            free.current.retain(|x| *x != slot);
            free.previous.retain(|x| *x != slot);
        }
    }

    /// Advances the epoch if it can; returns the number of slots that became free.
    pub fn advance(&self) -> usize {
        self.advance_locked(&mut self.free.lock())
    }

    fn advance_locked(&self, free: &mut Free) -> usize {
        let e = self.epochs.now.load(Ordering::SeqCst);
        if self.epochs.readers[(e + 1) & 1].0.load(Ordering::SeqCst) != 0 {
            return 0;
        }
        let ripe = std::mem::replace(&mut free.previous, std::mem::take(&mut free.current));
        for &s in &ripe {
            self.set_state(s, FREE);
            free.ready.insert(s);
        }
        self.epochs.now.store(e + 1, Ordering::SeqCst);
        ripe.len()
    }

    /// The slots ever handed out, the start point's included.
    pub fn minted(&self) -> usize {
        self.free.lock().minted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grows_past_a_chunk_and_keeps_what_it_had() {
        let s = Store::new(8, 4);
        for n in 1..(CHUNK + 100) as u32 {
            assert_eq!(s.acquire(), Some(n));
            // SAFETY: just acquired
            unsafe { s.code_mut(n) }.copy_from_slice(&u64::from(n).to_le_bytes());
            s.write_links(n, &[n - 1], true);
            s.set_state(n, LIVE);
        }
        let mut l = Vec::new();
        for n in [1, CHUNK as u32 - 1, CHUNK as u32, CHUNK as u32 + 99] {
            assert_eq!(s.code(n), Some(&u64::from(n).to_le_bytes()[..]));
            s.links(n, &mut l);
            assert_eq!(l, [n - 1]);
        }
    }

    #[test]
    fn a_slot_that_was_emptied_is_not_freed_a_second_time() {
        let s = Store::new(8, 4);
        let a = s.acquire().unwrap();
        s.set_state(a, RETIRED);
        s.retire(a);
        s.emptied(a);
        assert_eq!(s.acquire(), Some(a));
        s.set_state(a, LIVE);
        s.advance();
        assert_eq!(s.advance(), 0);
        assert_eq!(s.state(a), LIVE);
    }

    #[test]
    fn a_retired_slot_comes_back_after_two_epochs() {
        let s = Store::new(8, 4);
        let a = s.acquire().unwrap();
        s.set_state(a, RETIRED);
        s.retire(a);
        assert_eq!(s.advance(), 0);
        assert_eq!(s.advance(), 1);
        assert_eq!(s.acquire(), Some(a));
    }
}
