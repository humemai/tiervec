//! The arrays of a segment that hold one long row per row of the graph, the SQ8 codes and the fp16 copy, in chunks that two segments can share
//! (issue #796). A merge that keeps the graph of a segment (`MergeMode::Insert`) takes the chunks of that segment as they are and copies no row
//! of them; the rows that it adds go into chunks of its own. A chunk that is shared is never written.
//!
//! A row keeps its place in its chunk when the rows of a segment are numbered again without the removed ones, so a table (`slot`) says where
//! each row lies. A segment that was built from all its rows has no table: row `r` lies in slot `r`. A slot is the number of the chunk times
//! the rows of a full chunk of this array, plus the place in the chunk; a chunk can hold fewer rows than that.
//!
//! The rows of a full chunk are a property of the array, and of the image that a host keeps of it: `CHUNK_ROWS`, or `GROW_CHUNK_ROWS` for the
//! arrays of a graph that grows (`grow.rs`), where the rows that come back lie all over the array and a write to a shared chunk copies it, so
//! that with chunks of 16,384 rows one growth of 500 rows copied most of the codes of a million rows. An array that is in memory only is cut
//! smaller still, as the configuration says (`growLinkChunkRows`, `growCodeChunkRows`), so that a growth holds less beside the graph that
//! searches read.

use std::sync::{Arc, Mutex};

/// the rows of a full chunk, as a power of two so that a lookup is a shift and a mask; small in the tests of the crate, so that they cross
/// chunks with few rows
const SHIFT: u32 = if cfg!(test) { 6 } else { 14 };
pub(crate) const CHUNK_ROWS: usize = 1 << SHIFT;

/// the rows of a full chunk of an array of a graph that grows
const GROW_SHIFT: u32 = if cfg!(test) { 4 } else { 8 };
pub(crate) const GROW_CHUNK_ROWS: usize = 1 << GROW_SHIFT;

/// the shift of chunks of `rows` rows, a power of two, in an array of a graph that grows
fn grow_shift(rows: usize) -> u32 {
    rows.trailing_zeros().min(GROW_SHIFT)
}

/// `retain` copies shared chunks, the ones with the most removed rows first, until at most one row in this many of the rows that the shared
/// chunks stored (the copied ones counted without their removed rows) is a removed one, whatever that costs. So an array stores at most 4/3
/// of its rows, and when the removed rows are spread evenly only as many chunks are copied as it takes to stay there, not all of them.
const DEAD_SHARE: usize = 4;

/// Below that bound `retain` goes on to one removed row in this many, while the call stays within its allowance (`COPY_SHARE`). A copied
/// chunk is held twice until the old array is dropped, so the removed rows are not all copied out at once but a few chunks a merge.
const SPARE_DEAD_SHARE: usize = 16;

/// The allowance of a call: this share of the stored rows, and at least two chunks of `CHUNK_ROWS` rows, so that a chunk fits beside the added rows. The rows that
/// are not shared (those that the caller added before the call) count against it first, so that a merge which already holds many new rows
/// copies no chunk for the spare rule.
const COPY_SHARE: usize = 32;

/// Where a host keeps a copy of a chunk (the SQLite adapter, a row of `<name>_tv_chunk`). The host checks that the copy is still there
/// before it names it: a tag is a hint, and it stays after a rollback that took the copy away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChunkTag {
    pub(crate) id: i64,
    /// random: an id that a rollback gives out again does not pass for the old copy
    pub(crate) uid: i64,
}

/// A host's copy of a chunk. It can hold rows that the chunk in memory does not: an open leaves out the rows that no segment names.
#[derive(Clone, Debug)]
pub(crate) struct Stored {
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // the SQLite adapter
    pub(crate) tag: ChunkTag,
    /// the rows of the copy, and the CRC32C of its bytes
    pub(crate) rows: u32,
    pub(crate) crc: u32,
    /// bit `p` set: row `p` of the copy is in memory, in the order of the set bits; `None` when all are
    pub(crate) held: Option<Arc<[u64]>>,
}

impl Stored {
    /// for each row of the chunk in memory, its place in the copy; `None` when they are the same places
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))]
    pub(crate) fn places(&self) -> Option<Vec<u32>> {
        self.held.as_ref().map(|h| {
            (0..self.rows)
                .filter(|&p| h[p as usize / 64] >> (p % 64) & 1 != 0)
                .collect()
        })
    }
}

/// the elements of one chunk, and a host's copy of them; a change of the elements forgets the copy (`Chunk::change`)
#[derive(Debug)]
pub(crate) struct Chunk<T> {
    data: Vec<T>,
    stored: Mutex<Option<Stored>>,
}

impl<T> Chunk<T> {
    fn new(data: Vec<T>) -> Arc<Chunk<T>> {
        Arc::new(Chunk {
            data,
            stored: Mutex::new(None),
        })
    }

    fn change(&mut self) -> &mut Vec<T> {
        *self.stored.get_mut().unwrap_or_else(|p| p.into_inner()) = None;
        &mut self.data
    }

    fn stored(&self) -> Option<Stored> {
        self.stored
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

/// a copy of the elements alone: it is made to be written
impl<T: Clone> Clone for Chunk<T> {
    fn clone(&self) -> Chunk<T> {
        Chunk {
            data: self.data.clone(),
            stored: Mutex::new(None),
        }
    }
}

/// `len` rows of `width` elements each
#[derive(Clone, Debug)]
pub(crate) struct Rows<T> {
    width: usize,
    chunks: Vec<Arc<Chunk<T>>>,
    /// the slot of each row; empty when row `r` is in slot `r`
    slot: Vec<u32>,
    len: usize,
    /// a full chunk holds `1 << shift` rows
    shift: u32,
    /// the elements of all the chunks, kept here because a tier asks for `held_bytes` at every write
    elements: usize,
}

impl<T: Copy + Default> Rows<T> {
    pub(crate) fn new(width: usize) -> Rows<T> {
        Rows {
            width: width.max(1),
            chunks: Vec::new(),
            slot: Vec::new(),
            len: 0,
            shift: SHIFT,
            elements: 0,
        }
    }

    /// The rows of one array, cut into chunks from its end, so that beside it at most one chunk is held twice.
    pub(crate) fn from_vec(width: usize, all: Vec<T>) -> Rows<T> {
        Rows::cut(width, all, SHIFT)
    }

    /// `from_vec` for an array of a graph that grows, in chunks of `rows` rows (`chunk_to_grow`)
    pub(crate) fn from_vec_to_grow(width: usize, all: Vec<T>, rows: usize) -> Rows<T> {
        Rows::cut(width, all, grow_shift(rows))
    }

    fn cut(width: usize, mut all: Vec<T>, shift: u32) -> Rows<T> {
        let width = width.max(1);
        debug_assert!(all.len().is_multiple_of(width));
        let len = all.len() / width;
        let per = 1usize << shift;
        let mut chunks = Vec::with_capacity(len.div_ceil(per));
        // saturates on a 32-bit target with rows so wide that a full chunk is beyond its address space
        let full = per.saturating_mul(width);
        while all.len() > full {
            let at = (all.len() - 1) / full * full;
            chunks.push(Chunk::new(all.split_off(at)));
            all.shrink_to_fit();
        }
        if !all.is_empty() {
            all.shrink_to_fit();
            chunks.push(Chunk::new(all));
        }
        chunks.reverse();
        Rows {
            width,
            chunks,
            slot: Vec::new(),
            len,
            shift,
            elements: len * width,
        }
    }

    /// Rows from the chunks that a host kept, each with its copy (`held` is `None`), and the slot in those copies of each of the `len` rows
    /// (empty: row `r` is in slot `r`). `per` is the rows of a full chunk, as the host's image says it. The rows of a copy that no slot names are left out of memory, and each chunk remembers which, so
    /// that the copy can be named again. `None` when `per` is neither `CHUNK_ROWS` nor `GROW_CHUNK_ROWS`, when a slot lies outside its chunk, or
    /// when a chunk is larger than `per` or not of the rows that its copy says.
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // the SQLite adapter
    pub(crate) fn from_chunks(
        width: usize,
        chunks: Vec<(Vec<T>, Stored)>,
        mut slot: Vec<u32>,
        len: usize,
        per: usize,
    ) -> Option<Rows<T>> {
        let shift = match per {
            CHUNK_ROWS => SHIFT,
            GROW_CHUNK_ROWS => GROW_SHIFT,
            _ => return None,
        };
        let width = width.max(1);
        if chunks.iter().any(|(c, s)| {
            s.rows as usize > per || Some(c.len()) != (s.rows as usize).checked_mul(width)
        }) || !(slot.is_empty() || slot.len() == len)
        {
            return None;
        }
        let identity = slot.is_empty();
        let slot_at = |r: usize, slot: &[u32]| if identity { r } else { slot[r] as usize };
        let mut named: Vec<Vec<bool>> = chunks
            .iter()
            .map(|(_, s)| vec![false; s.rows as usize])
            .collect();
        for r in 0..len {
            let s = slot_at(r, &slot);
            *named.get_mut(s >> shift)?.get_mut(s & (per - 1))? = true;
        }
        // for each chunk that loses rows, the new place of each old one
        let mut moved: Vec<Option<Vec<u32>>> = Vec::with_capacity(chunks.len());
        let chunks = chunks
            .into_iter()
            .zip(&named)
            .map(|((mut data, mut stored), named)| {
                let mut to = None;
                if named.contains(&false) {
                    let mut held = vec![0u64; named.len().div_ceil(64)];
                    let mut places = vec![0u32; named.len()];
                    let mut at = 0;
                    for (p, _) in named.iter().enumerate().filter(|(_, n)| **n) {
                        held[p / 64] |= 1 << (p % 64);
                        data.copy_within(p * width..(p + 1) * width, at * width);
                        places[p] = at as u32;
                        at += 1;
                    }
                    data.truncate(at * width);
                    data.shrink_to_fit();
                    stored.held = Some(held.into());
                    to = Some(places);
                }
                moved.push(to);
                Arc::new(Chunk {
                    data,
                    stored: Mutex::new(Some(stored)),
                })
            })
            .collect();
        if moved.iter().any(Option::is_some) {
            slot = (0..len)
                .map(|r| {
                    let s = slot_at(r, &slot);
                    match &moved[s >> shift] {
                        Some(places) => ((s & !(per - 1)) as u32) + places[s & (per - 1)],
                        None => s as u32,
                    }
                })
                .collect();
            if slot.iter().enumerate().all(|(r, &s)| r == s as usize) {
                slot = Vec::new();
            }
        }
        let mut rows = Rows {
            width,
            chunks,
            slot,
            len,
            shift,
            elements: 0,
        };
        rows.elements = rows.count_elements();
        Some(rows)
    }

    /// the elements of each chunk, in the order that the slots count them, with the rows that were removed from this array
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // the SQLite adapter
    pub(crate) fn chunks(&self) -> impl ExactSizeIterator<Item = &[T]> {
        self.chunks.iter().map(|c| c.data.as_slice())
    }

    /// the slot of each row, empty when row `r` is in slot `r`
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // the SQLite adapter
    pub(crate) fn slots(&self) -> &[u32] {
        &self.slot
    }

    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // the SQLite adapter
    pub(crate) fn stored(&self, k: usize) -> Option<Stored> {
        self.chunks[k].stored()
    }

    /// Records that a host has a copy of chunk `k`, for every array that shares the chunk.
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // the SQLite adapter
    pub(crate) fn set_stored(&self, k: usize, stored: Stored) {
        *self.chunks[k]
            .stored
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(stored);
    }

    /// the elements of one row
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // the SQLite adapter
    pub(crate) fn width(&self) -> usize {
        self.width
    }

    /// the rows of a full chunk
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // the SQLite adapter
    pub(crate) fn chunk_rows(&self) -> usize {
        1 << self.shift
    }

    /// Cuts the rows into the chunks of an array of a graph that grows, `rows` rows each (a power of two) and never more than
    /// `GROW_CHUNK_ROWS`, in their order, without the removed ones. An array with chunks that small stays as it is. A chunk that this array
    /// alone holds is let go as soon as its rows are copied.
    pub(crate) fn chunk_to_grow(&mut self, rows: usize) {
        let shift = grow_shift(rows);
        if self.shift <= shift {
            return;
        }
        let mut out = Rows::new(self.width);
        out.shift = shift;
        if self.slot.is_empty() {
            let mut left = self.len;
            for chunk in std::mem::take(&mut self.chunks) {
                for row in chunk.data.chunks_exact(self.width).take(left) {
                    out.push(row);
                    left -= 1;
                }
            }
        } else {
            for r in 0..self.len {
                out.push(self.row(r));
            }
        }
        out.shrink_to_fit();
        *self = out;
    }

    /// whether `row` lies in one chunk that the two arrays share, so that it holds the same in both
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // the SQLite adapter
    pub(crate) fn shares_row(&self, other: &Rows<T>, row: usize) -> bool {
        let (a, b) = (self.slot_of(row), other.slot_of(row));
        a == b
            && self.shift == other.shift
            && Arc::ptr_eq(
                &self.chunks[a >> self.shift],
                &other.chunks[b >> other.shift],
            )
    }

    /// the number of rows (not called `len`, so that code that means the number of elements cannot take it for that)
    pub(crate) fn rows(&self) -> usize {
        self.len
    }

    #[inline(always)]
    fn slot_of(&self, row: usize) -> usize {
        if self.slot.is_empty() {
            row
        } else {
            self.slot[row] as usize
        }
    }

    #[inline(always)]
    pub(crate) fn row(&self, row: usize) -> &[T] {
        let s = self.slot_of(row);
        let shift = self.shift;
        let at = (s & ((1 << shift) - 1)) * self.width;
        &self.chunks[s >> shift].data[at..at + self.width]
    }

    /// the rows in their order
    pub(crate) fn iter(&self) -> impl ExactSizeIterator<Item = &[T]> + Clone {
        (0..self.len).map(|r| self.row(r))
    }

    /// the bytes that the array holds: its chunks, with the removed rows that they still store, and the table of the slots
    pub(crate) fn held_bytes(&self) -> usize {
        debug_assert_eq!(self.elements, self.count_elements());
        self.elements * size_of::<T>() + self.slot.len() * 4
    }

    /// what the chunks take beside their elements, which counts when they are small: each is two allocations (`Arc`, `Vec`) of 16 bytes for
    /// the allocator, with two counts and the pointer to it
    pub(crate) fn chunk_bytes(&self) -> usize {
        self.chunks.len() * (size_of::<Chunk<T>>() + 3 * size_of::<usize>() + 32)
    }

    fn count_elements(&self) -> usize {
        self.chunks.iter().map(|c| c.data.len()).sum()
    }

    /// appends a row of zeros and returns it, to be filled: in the last chunk when that one is not shared and has room, else in a new one
    pub(crate) fn push_zeroed(&mut self) -> &mut [T] {
        let per = 1usize << self.shift;
        let full = per.saturating_mul(self.width);
        let room = self
            .chunks
            .last_mut()
            .and_then(Arc::get_mut)
            .is_some_and(|c| c.data.len() < full);
        if !room {
            self.chunks.push(Chunk::new(Vec::new()));
        }
        let at = self.chunks.len() - 1;
        let chunk = Arc::get_mut(&mut self.chunks[at])
            .expect("a chunk of this array alone")
            .change();
        let from = chunk.len();
        if chunk.capacity() < from + self.width {
            // doubles, and never beyond a chunk
            chunk.reserve_exact(from.max(16 * self.width).min(full - from));
        }
        chunk.resize(from + self.width, T::default());
        self.elements += self.width;
        let slot = at * per + from / self.width;
        if !self.slot.is_empty() || slot != self.len {
            if self.slot.is_empty() {
                self.slot = (0..self.len as u32).collect();
            }
            self.slot.push(slot as u32);
        }
        self.len += 1;
        &mut chunk[from..]
    }

    /// Makes the last chunk, when it has room, one of this array alone, so that the rows added next go into it and no table of slots is
    /// needed.
    pub(crate) fn own_last(&mut self) {
        let full = (1usize << self.shift).saturating_mul(self.width);
        if let Some(c) = self.chunks.last_mut().filter(|c| c.data.len() < full) {
            Arc::make_mut(c);
        }
    }

    /// a row to write: its chunk is copied first when it is shared, and a host's copy of it is forgotten
    pub(crate) fn row_mut(&mut self, row: usize) -> &mut [T] {
        let s = self.slot_of(row);
        let at = (s & ((1 << self.shift) - 1)) * self.width;
        let width = self.width;
        &mut Arc::make_mut(&mut self.chunks[s >> self.shift]).change()[at..at + width]
    }

    pub(crate) fn push(&mut self, row: &[T]) {
        self.push_zeroed().copy_from_slice(row);
    }

    /// Keeps the rows that `keep` names, in their order; they are numbered again from 0. A chunk that this array alone holds is compacted in
    /// place. A shared chunk stays as it is, its removed rows included, unless too many rows of the shared chunks are removed ones
    /// (`DEAD_SHARE`, `SPARE_DEAD_SHARE`) or it is less than half full: then its live rows are copied to a chunk of this array, and it is
    /// let go.
    pub(crate) fn retain(&mut self, keep: impl Fn(usize) -> bool) {
        let (shift, per) = (self.shift, 1usize << self.shift);
        let slots: Vec<usize> = (0..self.len)
            .filter(|&r| keep(r))
            .map(|r| self.slot_of(r))
            .collect();
        let mut used: Vec<Vec<bool>> = self
            .chunks
            .iter()
            .map(|c| vec![false; c.data.len() / self.width])
            .collect();
        for &s in &slots {
            used[s >> shift][s & (per - 1)] = true;
        }
        let live: Vec<usize> = used
            .iter()
            .map(|u| u.iter().filter(|&&x| x).count())
            .collect();
        // the rows that each chunk stores, those that only a host's copy still has included: a merge copies the same chunks after an open
        // as before it
        let rows: Vec<usize> = self
            .chunks
            .iter()
            .zip(&used)
            .map(|(c, u)| c.stored().map_or(u.len(), |s| s.rows as usize))
            .collect();
        let mut copy = vec![false; self.chunks.len()];
        let mut shared = Vec::new();
        let allowance = (rows.iter().sum::<usize>() / COPY_SHARE).max(2 * CHUNK_ROWS);
        let mut spent = 0; // the rows that this array holds beside the one that it was cloned from
        for (c, chunk) in self.chunks.iter_mut().enumerate() {
            if Arc::get_mut(chunk).is_some() {
                spent += used[c].len();
            } else if live[c] == 0 {
                continue;
            } else if rows[c] < per / 2 {
                copy[c] = true; // so that the number of chunks stays small over many merges
                spent += live[c];
            } else {
                shared.push(c);
            }
        }
        // of the rows that the shared chunks store now; a chunk that is copied takes its removed rows out of both numbers
        let mut stored: usize = shared.iter().map(|&c| rows[c]).sum();
        let mut dead: usize = shared.iter().map(|&c| rows[c] - live[c]).sum();
        shared.sort_by_key(|&c| live[c] * per / rows[c]); // most removed rows first
        for c in shared {
            let due = dead * DEAD_SHARE > stored;
            let spare = dead * SPARE_DEAD_SHARE > stored && spent + live[c] <= allowance;
            if !due && !spare {
                break;
            }
            spent += live[c];
            copy[c] = true;
            dead -= rows[c] - live[c];
            stored -= rows[c] - live[c];
        }
        // the chunks that stay, and for each old slot of one of them its new slot
        let mut moved: Vec<Vec<u32>> = used.iter().map(|u| vec![u32::MAX; u.len()]).collect();
        let old = std::mem::take(&mut self.chunks);
        let mut left = Vec::new();
        for (c, mut chunk) in old.into_iter().enumerate() {
            if live[c] == 0 {
                continue;
            }
            if copy[c] {
                left.push((c, chunk));
                continue;
            }
            let base = self.chunks.len() * per;
            // a chunk of this array alone that loses no row stays as it is, and so does a host's copy of it
            if let Some(v) = Arc::get_mut(&mut chunk).filter(|_| live[c] < used[c].len()) {
                let v = v.change();
                let mut to = 0;
                for (at, &u) in used[c].iter().enumerate() {
                    if u {
                        v.copy_within(at * self.width..(at + 1) * self.width, to * self.width);
                        moved[c][at] = (base + to) as u32;
                        to += 1;
                    }
                }
                v.truncate(to * self.width);
                v.shrink_to_fit();
            } else {
                if let Some(v) = Arc::get_mut(&mut chunk) {
                    v.data.shrink_to_fit();
                }
                for (at, m) in moved[c].iter_mut().enumerate() {
                    *m = (base + at) as u32;
                }
            }
            self.chunks.push(chunk);
        }
        // the rows of the chunks that are copied, appended
        self.len = 0;
        self.slot = Vec::new();
        for (c, chunk) in left {
            for (at, &u) in used[c].iter().enumerate() {
                if u {
                    self.push(&chunk.data[at * self.width..(at + 1) * self.width]);
                    moved[c][at] = self.slot_of(self.len - 1) as u32;
                }
            }
        }
        self.len = slots.len();
        self.slot = slots
            .iter()
            .map(|&s| moved[s >> shift][s & (per - 1)])
            .collect();
        if self.slot.iter().enumerate().all(|(r, &s)| r == s as usize) {
            self.slot = Vec::new();
        }
        self.elements = self.count_elements();
    }

    /// gives back the room that the chunks of this array alone have to spare
    pub(crate) fn shrink_to_fit(&mut self) {
        for c in self.chunks.iter_mut().filter_map(Arc::get_mut) {
            c.data.shrink_to_fit();
        }
        self.slot.shrink_to_fit();
    }

    /// how many chunks of this array are chunks of `other` too: the same memory, not equal bytes
    #[cfg(test)]
    pub(crate) fn shared_with(&self, other: &Rows<T>) -> usize {
        self.chunks
            .iter()
            .filter(|c| other.chunks.iter().any(|o| Arc::ptr_eq(c, o)))
            .count()
    }

    #[cfg(all(test, not(any(loom, shuttle))))]
    pub(crate) fn weak_chunks(&self) -> Vec<std::sync::Weak<Chunk<T>>> {
        self.chunks.iter().map(Arc::downgrade).collect()
    }
}

impl<T: Copy + Default + PartialEq> PartialEq for Rows<T> {
    /// the same rows, however they lie in chunks
    fn eq(&self, other: &Rows<T>) -> bool {
        self.len == other.len && self.iter().eq(other.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 3;

    fn row(x: usize) -> [u16; W] {
        [x as u16, (x >> 16) as u16, 7]
    }

    fn holds(rows: &Rows<u16>, want: &[usize]) {
        assert_eq!(rows.rows(), want.len());
        for (r, &x) in want.iter().enumerate() {
            assert_eq!(rows.row(r), row(x), "row {r}");
        }
    }

    fn of(n: usize) -> Rows<u16> {
        Rows::from_vec(W, (0..n).flat_map(row).collect())
    }

    #[test]
    fn a_copy_shares_every_chunk_and_new_rows_go_into_a_chunk_of_its_own() {
        for n in [0, 1, CHUNK_ROWS, 3 * CHUNK_ROWS + 5] {
            let old = of(n);
            let mut new = old.clone();
            for x in n..n + 2 * CHUNK_ROWS + 1 {
                new.push(&row(x));
            }
            holds(&old, &(0..n).collect::<Vec<_>>());
            holds(&new, &(0..n + 2 * CHUNK_ROWS + 1).collect::<Vec<_>>());
            assert_eq!(new.shared_with(&old), n.div_ceil(CHUNK_ROWS));
        }
    }

    #[test]
    fn a_merge_copies_no_chunk_for_few_removed_rows_and_as_many_as_needed_for_many() {
        let n = 8 * CHUNK_ROWS;
        let old = of(n);
        // one row in 20: within the spare share, nothing is copied
        let mut new = old.clone();
        new.retain(|r| r % 20 != 0);
        assert_eq!(new.shared_with(&old), 8);
        holds(&new, &(0..n).filter(|r| r % 20 != 0).collect::<Vec<_>>());
        // one row in 10: above it, and the allowance of this array is two chunks
        let mut new = old.clone();
        new.retain(|r| r % 10 != 0);
        assert_eq!(new.shared_with(&old), 6);
        holds(&new, &(0..n).filter(|r| r % 10 != 0).collect::<Vec<_>>());
        // a larger array: the allowance is one stored row in 32, here 4 chunks, and a copied chunk counts with its live rows
        let large = of(128 * CHUNK_ROWS);
        let mut new = large.clone();
        new.retain(|r| r % 10 != 0);
        assert_eq!(new.shared_with(&large), 124);
        // the rows that were added before the call use the allowance up
        let mut new = old.clone();
        for x in n..n + 2 * CHUNK_ROWS {
            new.push(&row(x));
        }
        new.retain(|r| r >= n || r % 10 != 0);
        assert_eq!(new.shared_with(&old), 8);
        // 3 of 10 rows of every chunk: more than a quarter, so some chunks are copied, and not all
        let mut new = old.clone();
        new.retain(|r| r % 10 > 2);
        let shared = new.shared_with(&old);
        assert!((5..8).contains(&shared), "{shared}");
        assert!(new.held_bytes() - 4 * new.rows() <= new.rows() * W * 2 * 4 / 3);
        holds(&new, &(0..n).filter(|r| r % 10 > 2).collect::<Vec<_>>());
        holds(&old, &(0..n).collect::<Vec<_>>());
    }

    #[test]
    fn a_chunk_that_one_array_holds_is_compacted_in_place() {
        let mut rows = of(2 * CHUNK_ROWS + 9);
        rows.retain(|r| r % 2 == 0);
        holds(
            &rows,
            &(0..2 * CHUNK_ROWS + 9).step_by(2).collect::<Vec<_>>(),
        );
        assert_eq!(rows.chunks.len(), 3);
        rows.retain(|r| r >= CHUNK_ROWS / 2);
        assert_eq!(rows.chunks.len(), 2, "an empty chunk is let go");
    }

    /// every generation removes a tenth and adds a tenth, as merges do: the array never stores more than 4/3 of its rows and a chunk
    #[test]
    fn many_generations_do_not_grow() {
        let n = 16 * CHUNK_ROWS;
        let mut ids: Vec<usize> = (0..n).collect();
        let mut rows = of(n);
        let mut next = n;
        for generation in 0..50 {
            let old = rows.clone();
            let before = ids.clone();
            let gone = |r: usize| (r * 7 + generation).is_multiple_of(10);
            for _ in 0..n / 10 {
                rows.push(&row(next));
                ids.push(next);
                next += 1;
            }
            rows.retain(|r| r >= before.len() || !gone(r));
            let mut at = 0;
            ids.retain(|_| {
                at += 1;
                at > before.len() || !gone(at - 1)
            });
            holds(&rows, &ids);
            holds(&old, &before);
            let stored = (rows.held_bytes() - 4 * rows.slot.len()) / (2 * W);
            assert!(stored <= rows.rows() * 4 / 3 + 2 * CHUNK_ROWS, "{stored}");
            assert!(rows.chunks.len() <= 2 * rows.rows() / CHUNK_ROWS + 2);
        }
    }

    #[test]
    fn an_array_is_cut_to_grow_with_its_rows_as_they_are() {
        let n = 2 * CHUNK_ROWS + 9;
        let mut dense = of(n);
        let old = dense.clone();
        dense.chunk_to_grow(GROW_CHUNK_ROWS);
        assert_eq!(dense.chunk_rows(), GROW_CHUNK_ROWS);
        holds(&dense, &(0..n).collect::<Vec<_>>());
        holds(&old, &(0..n).collect::<Vec<_>>());
        let mut sparse = old.clone();
        sparse.retain(|r| r % 20 != 0);
        sparse.chunk_to_grow(GROW_CHUNK_ROWS);
        holds(&sparse, &(0..n).filter(|r| r % 20 != 0).collect::<Vec<_>>());
        // one write copies one small chunk
        let mut written = dense.clone();
        written.row_mut(3).copy_from_slice(&row(9));
        assert_eq!(written.shared_with(&dense), n.div_ceil(GROW_CHUNK_ROWS) - 1);
        assert!(!written.shares_row(&dense, 3));
        assert!(written.shares_row(&dense, GROW_CHUNK_ROWS));
        // smaller chunks, and none larger again
        let mut small = dense.clone();
        small.chunk_to_grow(8);
        small.chunk_to_grow(GROW_CHUNK_ROWS);
        assert_eq!(small.chunk_rows(), 8);
        holds(&small, &(0..n).collect::<Vec<_>>());
        let all = (0..n).flat_map(row).collect();
        let cut = Rows::from_vec_to_grow(W, all, 8);
        assert_eq!((cut.chunk_rows(), cut.chunks.len()), (8, n.div_ceil(8)));
        holds(&cut, &(0..n).collect::<Vec<_>>());
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn rows_that_no_slot_names_are_left_out_and_the_copy_is_remembered() {
        let copy = |rows: usize| {
            let tag = ChunkTag { id: 1, uid: 2 };
            let data: Vec<u16> = (0..rows).flat_map(row).collect();
            let stored = Stored {
                tag,
                rows: rows as u32,
                crc: 0,
                held: None,
            };
            (data, stored)
        };
        let slot: Vec<u32> = (0..CHUNK_ROWS as u32).filter(|s| s % 3 != 0).collect();
        let want: Vec<usize> = slot.iter().map(|&s| s as usize).collect();
        let n = slot.len();
        let rows = Rows::from_chunks(W, vec![copy(CHUNK_ROWS)], slot, n, CHUNK_ROWS).unwrap();
        holds(&rows, &want);
        assert_eq!(rows.held_bytes(), n * W * 2);
        let stored = rows.stored(0).unwrap();
        assert_eq!(stored.rows as usize, CHUNK_ROWS);
        let places = stored.places().unwrap();
        assert_eq!(places.len(), n);
        assert!(places.iter().zip(&want).all(|(&p, &w)| p as usize == w));
        // a slot outside its chunk is refused
        assert!(Rows::from_chunks(W, vec![copy(4)], vec![4], 1, CHUNK_ROWS).is_none());
        assert!(Rows::from_chunks(W, vec![copy(4)], Vec::new(), 5, CHUNK_ROWS).is_none());
        // a size of chunk that is not known, and a chunk larger than the size
        assert!(Rows::from_chunks(W, vec![copy(4)], Vec::new(), 4, 0).is_none());
        assert!(Rows::from_chunks(W, vec![copy(4)], Vec::new(), 4, 4).is_none());
        let large = GROW_CHUNK_ROWS + 1;
        assert!(
            Rows::from_chunks(W, vec![copy(large)], Vec::new(), large, GROW_CHUNK_ROWS).is_none()
        );
    }
}
