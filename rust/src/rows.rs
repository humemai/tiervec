//! The arrays of a segment that hold one long row per row of the graph, the SQ8 codes and the fp16 copy, in chunks that two segments can share
//! (issue #796). A merge that keeps the graph of a segment (`MergeMode::Insert`) takes the chunks of that segment as they are and copies no row
//! of them; the rows that it adds go into chunks of its own. A chunk that is shared is never written.
//!
//! A row keeps its place in its chunk when the rows of a segment are numbered again without the removed ones, so a table (`slot`) says where
//! each row lies. A segment that was built from all its rows has no table: row `r` lies in slot `r`. A slot is the number of the chunk times
//! `CHUNK_ROWS`, plus the place in the chunk; a chunk can hold fewer rows than that.
//!
//! A walk reads rows at random places, so a lookup has to be short: beside the chunks an array keeps the address and length of the data of
//! each (`View`), 16 bytes a chunk. A lookup then reads one entry of that table and not the `Arc` and the `Vec` header behind it, which are
//! one read after another at places of their own for every chunk (issue #752).

use std::sync::Arc;

/// the rows of a full chunk, as a power of two so that a lookup is a shift and a mask; small in the tests of the crate, so that they cross
/// chunks with few rows
const SHIFT: u32 = if cfg!(test) { 6 } else { 11 };
pub(crate) const CHUNK_ROWS: usize = 1 << SHIFT;

/// `retain` copies shared chunks, the ones with the most removed rows first, until at most one row in this many of the rows that the shared
/// chunks stored (the copied ones counted without their removed rows) is a removed one, whatever that costs. So an array stores at most 4/3
/// of its rows, and when the removed rows are spread evenly only as many chunks are copied as it takes to stay there, not all of them.
const DEAD_SHARE: usize = 4;

/// Below that bound `retain` goes on to one removed row in this many, while the call stays within its allowance (`COPY_SHARE`). A copied
/// chunk is held twice until the old array is dropped, so the removed rows are not all copied out at once but a few chunks a merge.
const SPARE_DEAD_SHARE: usize = 16;

/// The allowance of a call: this share of the stored rows, and at least two chunks, so that a chunk fits beside the added rows. The rows that
/// are not shared (those that the caller added before the call) count against it first, so that a merge which already holds many new rows
/// copies no chunk for the spare rule.
const COPY_SHARE: usize = 32;

/// The data of one chunk: its address and its length in elements, as `view_of` read them from the chunk after it last changed.
#[derive(Clone, Copy, Debug)]
struct View<T> {
    data: *const T,
    len: usize,
}

// SAFETY: a view is a shared borrow of the elements of a chunk that the same `Rows` keeps alive (`Rows::at`), and is only read through, as
// a `&[T]` would be
unsafe impl<T: Sync> Send for View<T> {}
// SAFETY: as above
unsafe impl<T: Sync> Sync for View<T> {}

fn view_of<T>(chunk: &[T]) -> View<T> {
    View {
        data: chunk.as_ptr(),
        len: chunk.len(),
    }
}

/// `len` rows of `width` elements each
#[derive(Clone, Debug)]
pub(crate) struct Rows<T> {
    width: usize,
    chunks: Vec<Arc<Vec<T>>>,
    /// `view_of` each chunk, in the same order. Every change of `chunks`, or of the elements of one, ends by setting its view again
    at: Vec<View<T>>,
    /// the slot of each row; empty when row `r` is in slot `r`
    slot: Vec<u32>,
    len: usize,
    /// the elements of all the chunks, kept here because a tier asks for `held_bytes` at every write
    elements: usize,
}

impl<T: Copy + Default> Rows<T> {
    pub(crate) fn new(width: usize) -> Rows<T> {
        Rows {
            width: width.max(1),
            chunks: Vec::new(),
            at: Vec::new(),
            slot: Vec::new(),
            len: 0,
            elements: 0,
        }
    }

    /// The rows of one array, cut into chunks from its end, so that beside it at most one chunk is held twice.
    pub(crate) fn from_vec(width: usize, mut all: Vec<T>) -> Rows<T> {
        let width = width.max(1);
        debug_assert!(all.len().is_multiple_of(width));
        let len = all.len() / width;
        let mut chunks = Vec::with_capacity(len.div_ceil(CHUNK_ROWS));
        // saturates on a 32-bit target with rows so wide that a full chunk is beyond its address space
        let full = CHUNK_ROWS.saturating_mul(width);
        while all.len() > full {
            let at = (all.len() - 1) / full * full;
            chunks.push(Arc::new(all.split_off(at)));
            all.shrink_to_fit();
        }
        if !all.is_empty() {
            all.shrink_to_fit();
            chunks.push(Arc::new(all));
        }
        chunks.reverse();
        let views = chunks.iter().map(|c| view_of(c)).collect();
        Rows {
            width,
            chunks,
            at: views,
            slot: Vec::new(),
            len,
            elements: len * width,
        }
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
        let at = (s & (CHUNK_ROWS - 1)) * self.width;
        let chunk = self.at[s >> SHIFT];
        assert!(at + self.width <= chunk.len, "a row of its chunk");
        // SAFETY: `chunk` is the view of a chunk that `self` holds, set after the last change of it (`at`), so `data` points at its `len`
        // elements, which live and are not written while `self` is borrowed; the range is checked above
        unsafe { std::slice::from_raw_parts(chunk.data.add(at), self.width) }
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

    fn count_elements(&self) -> usize {
        self.chunks.iter().map(|c| c.len()).sum()
    }

    /// appends a row of zeros and returns it, to be filled: in the last chunk when that one is not shared and has room, else in a new one
    pub(crate) fn push_zeroed(&mut self) -> &mut [T] {
        let full = CHUNK_ROWS.saturating_mul(self.width);
        let room = self
            .chunks
            .last_mut()
            .and_then(Arc::get_mut)
            .is_some_and(|c| c.len() < full);
        if !room {
            self.chunks.push(Arc::new(Vec::new()));
            self.at.push(view_of(&[]));
        }
        let at = self.chunks.len() - 1;
        let chunk = Arc::get_mut(&mut self.chunks[at]).expect("a chunk of this array alone");
        let from = chunk.len();
        if chunk.capacity() < from + self.width {
            // doubles, and never beyond a chunk
            chunk.reserve_exact(from.max(16 * self.width).min(full - from));
        }
        chunk.resize(from + self.width, T::default());
        self.elements += self.width;
        let slot = at * CHUNK_ROWS + from / self.width;
        if !self.slot.is_empty() || slot != self.len {
            if self.slot.is_empty() {
                self.slot = (0..self.len as u32).collect();
            }
            self.slot.push(slot as u32);
        }
        self.len += 1;
        // the view and the row that is returned come from one pointer, so that filling the row leaves the view good
        let data = chunk.as_mut_ptr();
        self.at[at] = View {
            data,
            len: chunk.len(),
        };
        // SAFETY: the chunk holds `from + width` elements, is this array's alone, and is borrowed mutably through `self`
        unsafe { std::slice::from_raw_parts_mut(data.add(from), self.width) }
    }

    pub(crate) fn push(&mut self, row: &[T]) {
        self.push_zeroed().copy_from_slice(row);
    }

    /// Keeps the rows that `keep` names, in their order; they are numbered again from 0. A chunk that this array alone holds is compacted in
    /// place. A shared chunk stays as it is, its removed rows included, unless too many rows of the shared chunks are removed ones
    /// (`DEAD_SHARE`, `SPARE_DEAD_SHARE`) or it is less than half full: then its live rows are copied to a chunk of this array, and it is
    /// let go.
    pub(crate) fn retain(&mut self, keep: impl Fn(usize) -> bool) {
        // a plain build: every row stays and every chunk is this array's own, so no row would move
        if self.slot.is_empty()
            && (0..self.len).all(&keep)
            && self.chunks.iter_mut().all(|c| Arc::get_mut(c).is_some())
        {
            return;
        }
        let slots: Vec<usize> = (0..self.len)
            .filter(|&r| keep(r))
            .map(|r| self.slot_of(r))
            .collect();
        let mut used: Vec<Vec<bool>> = self
            .chunks
            .iter()
            .map(|c| vec![false; c.len() / self.width])
            .collect();
        for &s in &slots {
            used[s >> SHIFT][s & (CHUNK_ROWS - 1)] = true;
        }
        let live: Vec<usize> = used
            .iter()
            .map(|u| u.iter().filter(|&&x| x).count())
            .collect();
        let mut copy = vec![false; self.chunks.len()];
        let mut shared = Vec::new();
        let allowance = (used.iter().map(Vec::len).sum::<usize>() / COPY_SHARE).max(2 * CHUNK_ROWS);
        let mut spent = 0; // the rows that this array holds beside the one that it was cloned from
        for (c, chunk) in self.chunks.iter_mut().enumerate() {
            if Arc::get_mut(chunk).is_some() {
                spent += used[c].len();
            } else if live[c] == 0 {
                continue;
            } else if used[c].len() < CHUNK_ROWS / 2 {
                copy[c] = true; // so that the number of chunks stays small over many merges
                spent += live[c];
            } else {
                shared.push(c);
            }
        }
        // of the rows that the shared chunks store now; a chunk that is copied takes its removed rows out of both numbers
        let mut stored: usize = shared.iter().map(|&c| used[c].len()).sum();
        let mut dead: usize = shared.iter().map(|&c| used[c].len() - live[c]).sum();
        shared.sort_by_key(|&c| live[c] * CHUNK_ROWS / used[c].len()); // most removed rows first
        for c in shared {
            let due = dead * DEAD_SHARE > stored;
            let spare = dead * SPARE_DEAD_SHARE > stored && spent + live[c] <= allowance;
            if !due && !spare {
                break;
            }
            spent += live[c];
            copy[c] = true;
            dead -= used[c].len() - live[c];
            stored -= used[c].len() - live[c];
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
            let base = self.chunks.len() * CHUNK_ROWS;
            if let Some(v) = Arc::get_mut(&mut chunk) {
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
                for (at, m) in moved[c].iter_mut().enumerate() {
                    *m = (base + at) as u32;
                }
            }
            self.chunks.push(chunk);
        }
        self.at = self.chunks.iter().map(|c| view_of(c)).collect();
        // the rows of the chunks that are copied, appended
        self.len = 0;
        self.slot = Vec::new();
        for (c, chunk) in left {
            for (at, &u) in used[c].iter().enumerate() {
                if u {
                    self.push(&chunk[at * self.width..(at + 1) * self.width]);
                    moved[c][at] = self.slot_of(self.len - 1) as u32;
                }
            }
        }
        self.len = slots.len();
        self.slot = slots
            .iter()
            .map(|&s| moved[s >> SHIFT][s & (CHUNK_ROWS - 1)])
            .collect();
        if self.slot.iter().enumerate().all(|(r, &s)| r == s as usize) {
            self.slot = Vec::new();
        }
        self.elements = self.count_elements();
    }

    /// gives back the room that the chunks of this array alone have to spare
    pub(crate) fn shrink_to_fit(&mut self) {
        for c in self.chunks.iter_mut().filter_map(Arc::get_mut) {
            c.shrink_to_fit();
        }
        // a chunk that gave room back may have moved
        self.at = self.chunks.iter().map(|c| view_of(c)).collect();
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
    pub(crate) fn weak_chunks(&self) -> Vec<std::sync::Weak<Vec<T>>> {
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
}
