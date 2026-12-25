//! The slots of the in-place graph: codes, factors, stamps and link lists in blocks of `BLOCK` rows, a free list, and the reclaim of slots
//! that a delete left (epochs). The store grows by adding a block; no row ever moves.
//!
//! Who may read what:
//! - A slot carries one stamp, `died`: 0 while it is free or being written, `LIVE` while it holds a row, else the version at which the row
//!   was deleted, with the bit `WAITING` until the graph is repaired around it. That bit makes the stamp larger than every version, so a walk
//!   passes through the row for as long as lists still lead to it. A reader enters an epoch first ([`Store::enter`]) and reads the version `see` after that. It may read the code, the factors,
//!   the id and the links of a slot whose stamp is above `see`: such a slot was repaired after the reader entered, if at all, and it
//!   is given out again only when every reader that was inside at its repair has left.
//! - A slot is written only between [`Store::acquire`] and [`Store::publish`], by the thread that acquired it.
//! - A link list is changed under a lock bit in its first word, which also counts the changes. A reader copies the words and takes the copy
//!   only when that word did not change meanwhile, so it never uses a half-written list, and it writes nothing shared.
//!
//! The reclaim (two reader counters and an epoch number) and the state per slot follow `diskann-inmem` of DiskANN (Copyright (c) Microsoft
//! Corporation, MIT license) as `research/752-core-bakeoff/adapters/diskann3-store` read it; the stamp in place of the state, the growth, and
//! the lists are written here.

use std::cell::UnsafeCell;

use crate::sync::{
    Arc, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Mutex, Ordering, fence, lock,
};

/// the rows of a block, as a power of two; small in the tests, so that they cross blocks with few rows
const SHIFT: u32 = if cfg!(any(test, loom)) { 2 } else { 10 };
pub(crate) const BLOCK: usize = 1 << SHIFT;

/// the stamp of a slot that holds a row
pub(crate) const LIVE: u64 = u64::MAX;
/// the stamp of a slot that is free or being written: below every version that a reader can see
const FREE: u64 = 0;

/// set in the stamp of a deleted slot until its repair
pub(crate) const WAITING: u64 = 1 << 63;

/// no parent
pub(crate) const NONE: u32 = u32::MAX;

/// the first word of a link list: the length, the lock bit, and above them a count of the changes
const LEN: u32 = 0x7f;
const LOCK: u32 = 0x80;
const STEP: u32 = 0x100;
/// the longest list that the first word can say
pub(crate) const MAX_LINKS: usize = LEN as usize;

#[repr(align(64))]
struct Line(UnsafeCell<[i8; 64]>);
// SAFETY: who may read or write the bytes, and when, is the rule at the top of this file
unsafe impl Sync for Line {}
// SAFETY: bytes
unsafe impl Send for Line {}

#[cfg(loom)]
struct Seen(loom::cell::UnsafeCell<()>);
#[cfg(loom)]
// SAFETY: loom checks every access to it
unsafe impl Sync for Seen {}
#[cfg(loom)]
// SAFETY: as above
unsafe impl Send for Seen {}

/// What a distance reads beside the code, the parent of the slot in the tree (`graph.rs`), and the stamp that says whether it may be read: half a
/// cache line.
#[repr(align(32))]
struct Meta {
    factors: [AtomicU32; 5],
    parent: AtomicU32,
    died: AtomicU64,
}

/// The numbers of one coded row.
#[derive(Clone, Copy, Default)]
pub(crate) struct Factors {
    pub(crate) base: f32,
    pub(crate) delta: f32,
    /// the squared norm of the coded row (L2), or what a cosine multiplies its dot by (`sq8mean::unit_scale`)
    pub(crate) norm: f32,
    /// the dot of the decoded row with the mean, under cosine and dot
    pub(crate) shift: f32,
    /// the sum of the codes, exact below 2^24
    pub(crate) sum: f32,
}

pub(crate) struct Block {
    codes: Box<[Line]>,
    meta: Box<[Meta]>,
    ids: Box<[AtomicI64]>,
    versions: Box<[AtomicU64]>,
    links: Box<[AtomicU32]>,
    /// loom sees no plain memory: one tracked cell a slot stands for its code
    #[cfg(loom)]
    seen: Box<[Seen]>,
}

/// The blocks as one search or one write sees them. A slot past the last block was added later, so the reader has nothing to see in it.
pub(crate) struct Table {
    blocks: Vec<Arc<Block>>,
    dim: usize,
    lines: usize,
    width: usize,
}

impl Table {
    pub(crate) fn slots(&self) -> usize {
        self.blocks.len() << SHIFT
    }

    #[inline(always)]
    fn at(&self, slot: u32) -> (&Block, usize) {
        let slot = slot as usize;
        (&self.blocks[slot >> SHIFT], slot & (BLOCK - 1))
    }

    /// Whether a reader that sees the version `see` may read this slot (`LIVE - 1` for a writer, which wants the rows of now).
    #[inline(always)]
    pub(crate) fn readable(&self, slot: u32, see: u64) -> bool {
        match self.blocks.get(slot as usize >> SHIFT) {
            Some(b) => {
                b.meta[slot as usize & (BLOCK - 1)]
                    .died
                    .load(Ordering::Acquire)
                    > see
            }
            None => false,
        }
    }

    pub(crate) fn died(&self, slot: u32) -> u64 {
        let (b, i) = self.at(slot);
        b.meta[i].died.load(Ordering::Acquire)
    }

    /// Whether the row of a slot that the caller may read is there as of version `see`.
    pub(crate) fn answers(&self, slot: u32, see: u64) -> bool {
        let died = self.died(slot);
        self.version(slot) <= see && (died == LIVE || died & !WAITING > see)
    }

    /// The code of a slot.
    ///
    /// # Safety
    /// `readable` was true for the slot inside the epoch that the caller is still in, or the caller owns the slot.
    #[inline(always)]
    pub(crate) unsafe fn code(&self, slot: u32) -> &[i8] {
        let (b, i) = self.at(slot);
        #[cfg(loom)]
        b.seen[i].0.with(|_| ());
        let lines = &b.codes[i * self.lines..(i + 1) * self.lines];
        // SAFETY: `lines` are consecutive and hold `dim` bytes; nobody writes them while the caller may read (its promise)
        unsafe { std::slice::from_raw_parts(lines.as_ptr().cast::<i8>(), self.dim) }
    }

    #[inline(always)]
    pub(crate) fn factors(&self, slot: u32) -> Factors {
        let (b, i) = self.at(slot);
        let f = |j: usize| f32::from_bits(b.meta[i].factors[j].load(Ordering::Relaxed));
        Factors {
            base: f(0),
            delta: f(1),
            norm: f(2),
            shift: f(3),
            sum: f(4),
        }
    }

    /// The slot whose list holds the link that keeps this one within reach (`NONE`: the slot is not in the tree).
    #[inline]
    pub(crate) fn parent(&self, slot: u32) -> u32 {
        let (b, i) = self.at(slot);
        b.meta[i].parent.load(Ordering::Relaxed)
    }

    /// The caller holds the lock of the tree.
    pub(crate) fn set_parent(&self, slot: u32, parent: u32) {
        let (b, i) = self.at(slot);
        b.meta[i].parent.store(parent, Ordering::Relaxed);
    }

    pub(crate) fn id(&self, slot: u32) -> i64 {
        let (b, i) = self.at(slot);
        b.ids[i].load(Ordering::Relaxed)
    }

    pub(crate) fn version(&self, slot: u32) -> u64 {
        let (b, i) = self.at(slot);
        b.versions[i].load(Ordering::Relaxed)
    }

    /// Asks the cache for what a distance to the slot reads. A hint only.
    #[inline(always)]
    pub(crate) fn warm(&self, slot: u32) {
        if let Some(b) = self.blocks.get(slot as usize >> SHIFT) {
            let i = slot as usize & (BLOCK - 1);
            crate::prefetch::range(&b.meta, i, 1);
            crate::prefetch::range(&b.codes, i * self.lines, self.lines);
        }
    }

    #[inline(always)]
    pub(crate) fn warm_links(&self, slot: u32) {
        let (b, i) = self.at(slot);
        crate::prefetch::range(&b.links, i * self.width, self.width);
    }

    #[inline(always)]
    fn list(&self, slot: u32) -> &[AtomicU32] {
        let (b, i) = self.at(slot);
        &b.links[i * self.width..][..self.width]
    }

    /// Copies the link list of a slot into `out`, whole. Returns the word that `change_links` compares.
    #[inline]
    pub(crate) fn links(&self, slot: u32, out: &mut Vec<u32>) -> u32 {
        let list = self.list(slot);
        loop {
            let head = list[0].load(Ordering::Acquire);
            if head & LOCK == 0 {
                let n = ((head & LEN) as usize).min(self.width - 1);
                out.clear();
                out.extend(list[1..=n].iter().map(|w| w.load(Ordering::Relaxed)));
                // pairs with the fence of `change_links`: a word of a later change read above makes the load below see that change
                fence(Ordering::Acquire);
                if list[0].load(Ordering::Relaxed) == head {
                    return head;
                }
            }
            crate::sync::pause();
        }
    }

    /// Puts `new` in the place of the list, when nobody changed it since `links` gave `head`; else nothing changes and the caller reads again.
    pub(crate) fn change_links(&self, slot: u32, head: u32, new: &[u32]) -> bool {
        let list = self.list(slot);
        assert!(new.len() < self.width);
        if list[0]
            .compare_exchange(head, head | LOCK, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return false;
        }
        fence(Ordering::Release);
        for (w, &x) in list[1..].iter().zip(new) {
            w.store(x, Ordering::Relaxed);
        }
        let next = (head & !LEN).wrapping_add(STEP) | new.len() as u32;
        list[0].store(next, Ordering::Release);
        true
    }

    /// Puts `new` in the place of the list, whatever it holds: for the owner of a slot.
    pub(crate) fn set_links(&self, slot: u32, new: &[u32]) {
        let mut old = Vec::new();
        while !{
            let head = self.links(slot, &mut old);
            self.change_links(slot, head, new)
        } {}
    }

    /// One slot as it is saved: whether it holds a row, then its numbers, its list and its code. No write may run beside it.
    pub(crate) fn save(&self, slot: u32, out: &mut Vec<u8>) {
        let (b, i) = self.at(slot);
        let live = self.died(slot) == LIVE;
        out.push(u8::from(live));
        if !live {
            return;
        }
        let m = &b.meta[i];
        for w in m.factors.iter().chain([&m.parent]) {
            out.extend(w.load(Ordering::Relaxed).to_le_bytes());
        }
        out.extend(self.id(slot).to_le_bytes());
        out.extend(self.version(slot).to_le_bytes());
        let mut list = Vec::new();
        self.links(slot, &mut list);
        out.push(list.len() as u8);
        list.iter().for_each(|x| out.extend(x.to_le_bytes()));
        // SAFETY: the slot holds a row and no write runs
        out.extend(unsafe { self.code(slot) }.iter().map(|&c| c as u8));
    }

    /// The first word of the list, which every change of the list changes.
    pub(crate) fn mark(&self, slot: u32) -> u32 {
        self.list(slot)[0].load(Ordering::Relaxed)
    }

    /// The bytes that the blocks hold.
    pub(crate) fn bytes(&self) -> usize {
        self.blocks.len()
            * BLOCK
            * (self.lines * 64 + size_of::<Meta>() + 16 + self.width * size_of::<u32>())
    }
}

#[derive(Default)]
#[repr(align(128))]
struct Readers(AtomicUsize);

/// the slots that hold no row
#[derive(Default)]
struct Free {
    ready: Vec<u32>,
    /// deleted in this epoch, and in the one before
    current: Vec<u32>,
    previous: Vec<u32>,
    /// the lowest slot that was never given out
    minted: usize,
}

/// Inside an epoch: no slot that this thread may read is given out again until the guard goes.
pub(crate) struct Guard<'a>(&'a AtomicUsize);

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

pub(crate) struct Store {
    dim: usize,
    width: usize,
    epoch: AtomicUsize,
    readers: [Readers; 2],
    free: Mutex<Free>,
    /// deleted slots that wait for their repair
    waiting: AtomicUsize,
}

impl Store {
    pub(crate) fn new(dim: usize, max_links: usize) -> Store {
        assert!(dim > 0 && max_links > 0 && max_links <= MAX_LINKS);
        Store {
            dim,
            width: max_links + 1,
            epoch: AtomicUsize::new(0),
            readers: [Readers::default(), Readers::default()],
            free: Mutex::new(Free::default()),
            waiting: AtomicUsize::new(0),
        }
    }

    pub(crate) fn dim(&self) -> usize {
        self.dim
    }

    pub(crate) fn table(&self) -> Table {
        Table {
            blocks: Vec::new(),
            dim: self.dim,
            lines: self.dim.div_ceil(64),
            width: self.width,
        }
    }

    /// `old` and one more block. The caller publishes it, and tells the store with `minted_up_to` what it may give out.
    pub(crate) fn grown(&self, old: &Table) -> Table {
        let array = |n: usize| (0..n).map(|_| AtomicU64::new(0)).collect();
        let lines = self.dim.div_ceil(64);
        let block = Block {
            codes: (0..BLOCK * lines)
                .map(|_| Line(UnsafeCell::new([0; 64])))
                .collect(),
            meta: (0..BLOCK)
                .map(|_| Meta {
                    factors: std::array::from_fn(|_| AtomicU32::new(0)),
                    parent: AtomicU32::new(NONE),
                    died: AtomicU64::new(FREE),
                })
                .collect(),
            ids: (0..BLOCK).map(|_| AtomicI64::new(0)).collect(),
            versions: array(BLOCK),
            links: (0..BLOCK * self.width).map(|_| AtomicU32::new(0)).collect(),
            #[cfg(loom)]
            seen: (0..BLOCK)
                .map(|_| Seen(loom::cell::UnsafeCell::new(())))
                .collect(),
        };
        let mut blocks = Vec::with_capacity(old.blocks.len() + 1);
        blocks.extend(old.blocks.iter().cloned());
        blocks.push(Arc::new(block));
        Table {
            blocks,
            dim: self.dim,
            lines,
            width: self.width,
        }
    }

    /// Two readers of one parity block the epoch from passing them by, see `advance`.
    pub(crate) fn enter(&self) -> Guard<'_> {
        loop {
            let e = self.epoch.load(Ordering::Acquire);
            let c = &self.readers[e & 1].0;
            c.fetch_add(1, Ordering::AcqRel);
            // either `advance` sees this reader, or this reader sees everything that was done before `advance` looked
            fence(Ordering::SeqCst);
            if self.epoch.load(Ordering::Acquire) == e {
                return Guard(c);
            }
            c.fetch_sub(1, Ordering::Release);
        }
    }

    /// A slot to write into, below `slots`; `None` when the caller has to add a block.
    pub(crate) fn acquire(&self, table: &Table) -> Option<u32> {
        let mut free = lock(&self.free);
        if free.ready.is_empty() && !(free.current.is_empty() && free.previous.is_empty()) {
            // twice: a slot is ready after two steps, and with no reader inside both go through
            self.advance(&mut free, table);
            self.advance(&mut free, table);
        }
        // one given back by another thread can lie in a block that the caller does not have yet
        if let Some(i) = free
            .ready
            .iter()
            .rposition(|&s| (s as usize) < table.slots())
        {
            return Some(free.ready.swap_remove(i));
        }
        (free.minted < table.slots()).then(|| {
            free.minted += 1;
            free.minted as u32 - 1
        })
    }

    /// Lets the epoch move on by two when no reader holds it up, and clears the slots that no reader is left for. `table` gives the blocks of now.
    pub(crate) fn settle(&self, table: impl FnOnce() -> Arc<Table>) {
        let mut free = lock(&self.free);
        let table = table();
        self.advance(&mut free, &table);
        self.advance(&mut free, &table);
    }

    /// For something that a reader can find until now and not from now on: once `is_past` says so of this number, no reader is left that found it.
    pub(crate) fn now(&self) -> usize {
        let _free = lock(&self.free);
        fence(Ordering::SeqCst);
        self.epoch.load(Ordering::Relaxed)
    }

    /// The readers that were inside at `then` had entered in that epoch or the one before, as in `advance`.
    pub(crate) fn is_past(&self, then: usize) -> bool {
        self.epoch.load(Ordering::Acquire) >= then + 2
    }

    /// The epoch moves on when no reader of the epoch before is left. What was deleted in epoch `e` is ready when the epoch is `e + 2`: a
    /// reader that was inside at the delete had entered in `e - 1` or `e`, and holds up the step to `e + 1` or the one to `e + 2`.
    fn advance(&self, free: &mut Free, table: &Table) {
        let e = self.epoch.load(Ordering::Relaxed);
        fence(Ordering::SeqCst);
        if self.readers[(e + 1) & 1].0.load(Ordering::Acquire) != 0 {
            return;
        }
        let ripe = std::mem::replace(&mut free.previous, std::mem::take(&mut free.current));
        for &s in &ripe {
            let (b, i) = table.at(s);
            b.meta[i].died.store(FREE, Ordering::Release);
            // nothing of a deleted row waits in memory for the next one
            #[cfg(loom)]
            b.seen[i].0.with_mut(|_| ());
            for line in &b.codes[i * table.lines..(i + 1) * table.lines] {
                // SAFETY: no reader is left that may read the slot, and nobody owns it before `ready` holds it
                unsafe { *line.0.get() = [0; 64] };
            }
            b.meta[i]
                .factors
                .iter()
                .for_each(|f| f.store(0, Ordering::Relaxed));
            b.ids[i].store(0, Ordering::Relaxed);
            // a walk can still come by here over a stale link: it gets the old list or an empty one, and then every word is cleared
            table.set_links(s, &[]);
            table.list(s)[1..]
                .iter()
                .for_each(|w| w.store(0, Ordering::Relaxed));
        }
        free.ready.extend(ripe);
        self.epoch.store(e + 1, Ordering::Release);
    }

    /// Writes the row of an acquired slot; nobody reads it before `publish`.
    ///
    /// # Safety
    /// The slot came from `acquire` and is not published.
    pub(crate) unsafe fn write(
        &self,
        table: &Table,
        slot: u32,
        code: &[i8],
        f: Factors,
        id: i64,
        version: u64,
    ) {
        assert_eq!(code.len(), self.dim);
        let (b, i) = table.at(slot);
        #[cfg(loom)]
        b.seen[i].0.with_mut(|_| ());
        let lines = &b.codes[i * table.lines..(i + 1) * table.lines];
        for (line, part) in lines.iter().zip(code.chunks(64)) {
            // SAFETY: the caller owns the slot, and no reader is left that may read it (the rule at the top)
            unsafe { (&mut *line.0.get())[..part.len()].copy_from_slice(part) };
        }
        for (to, x) in b.meta[i]
            .factors
            .iter()
            .zip([f.base, f.delta, f.norm, f.shift, f.sum])
        {
            to.store(x.to_bits(), Ordering::Relaxed);
        }
        b.ids[i].store(id, Ordering::Relaxed);
        b.versions[i].store(version, Ordering::Relaxed);
    }

    /// The row of the slot can be read from here on.
    pub(crate) fn publish(&self, table: &Table, slot: u32) {
        let (b, i) = table.at(slot);
        b.meta[i].died.store(LIVE, Ordering::Release);
    }

    /// The row is deleted as of `version`: readers of an earlier version still see it, and a walk still passes through it. `retire` follows once
    /// that version is published and the graph is repaired.
    pub(crate) fn kill(&self, table: &Table, slot: u32, version: u64) {
        let (b, i) = table.at(slot);
        self.waiting.fetch_add(1, Ordering::Relaxed);
        b.meta[i].died.store(version | WAITING, Ordering::Release);
    }

    pub(crate) fn any_waits(&self) -> bool {
        self.waiting.load(Ordering::Relaxed) > 0
    }

    /// A killed slot waits here for its readers. Not before the version of the delete is published: a reader that enters later must see it.
    pub(crate) fn retire(&self, table: &Table, slot: u32) {
        let (b, i) = table.at(slot);
        let died = b.meta[i].died.load(Ordering::Relaxed);
        b.meta[i].died.store(died & !WAITING, Ordering::Release);
        self.waiting.fetch_sub(1, Ordering::Relaxed);
        lock(&self.free).current.push(slot);
    }

    /// An acquired slot that was never published can be given out again at once.
    pub(crate) fn give_back(&self, slot: u32) {
        lock(&self.free).ready.push(slot);
    }

    /// The state of a store that was read back: `minted` slots, those of `free` without a row.
    pub(crate) fn restore(&self, minted: usize, free: Vec<u32>) {
        let mut f = lock(&self.free);
        (f.minted, f.ready) = (minted, free);
    }

    /// about how many slots hold a row
    pub(crate) fn live(&self) -> usize {
        let (minted, free) = self.counts();
        minted.saturating_sub(free + self.waiting.load(Ordering::Relaxed))
    }

    /// slots that were ever given out, and those of them that hold no row
    pub(crate) fn counts(&self) -> (usize, usize) {
        let f = lock(&self.free);
        (f.minted, f.ready.len() + f.current.len() + f.previous.len())
    }

    pub(crate) fn bytes(&self) -> usize {
        let f = lock(&self.free);
        (f.ready.capacity() + f.current.capacity() + f.previous.capacity()) * 4
    }
}
