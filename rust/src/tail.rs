//! The flat tail: the newest vectors, in slots that only grow, scanned exactly (`FlatIndex` as `TieredIndex` uses it for its tail).
//!
//! A slot is written once. The writer fills a slot and then publishes a view that says how many slots it holds; a search reads only the
//! slots below the count of its view, so it never looks at a slot that is being written. A replace or a delete does not touch the slot of
//! the old copy except for one number, its `retired` mark: the version at which it went, 0 while it lives. A search as of version `at`
//! looks at a slot unless its mark is not 0 and at most `at`. Everything is safe Rust: the numbers are atomics, written with `Relaxed` before
//! the publish (the swap of the view is the release) and the marks with `Release`, which a search reads with `Acquire`.

use std::collections::HashMap;

use crate::graph::{Hit, IdFilter};
use crate::kernel::Kernel;
use crate::segment::Metric;
use crate::sync::{Arc, AtomicI64, AtomicU32, AtomicU64, Ordering};

/// the slots of the first chunk; chunk `i` holds `FIRST << i`. A test under loom or shuttle takes tiny chunks, to keep the model small.
const FIRST: usize = if cfg!(any(loom, shuttle)) { 2 } else { 8 };

/// the number of the chunk of a slot, and the first slot of that chunk
fn locate(slot: usize) -> (usize, usize) {
    let i = (usize::BITS - 1 - (slot / FIRST + 1).leading_zeros()) as usize;
    (i, FIRST * ((1usize << i) - 1))
}

pub(crate) struct Chunk {
    start: usize,
    cap: usize,
    ids: Vec<AtomicI64>,
    /// the version at which the slot was retired by a replace or a delete, 0 while it lives
    retired: Vec<AtomicU64>,
    /// the stored vectors (normalized for cosine), `dim` floats per slot, as bits
    vecs: Vec<AtomicU32>,
}

impl Chunk {
    fn new(index: usize, dim: usize) -> Chunk {
        let cap = FIRST << index;
        Chunk {
            start: FIRST * ((1usize << index) - 1),
            cap,
            ids: (0..cap).map(|_| AtomicI64::new(0)).collect(),
            retired: (0..cap).map(|_| AtomicU64::new(0)).collect(),
            vecs: (0..cap * dim).map(|_| AtomicU32::new(0)).collect(),
        }
    }
}

/// The writer's side of a tail: under the write lock only.
pub(crate) struct TailWriter {
    dim: usize,
    chunks: Vec<Arc<Chunk>>,
    /// the chunks as the last snapshot took them; replaced when a chunk is added
    list: Arc<Vec<Arc<Chunk>>>,
    used: usize,
    /// the slot of every live id
    slot_of: HashMap<i64, usize>,
    /// the version at which each slot was written (writer only: a seal reads it)
    slot_ver: Vec<u64>,
}

impl TailWriter {
    pub(crate) fn new(dim: usize) -> TailWriter {
        TailWriter {
            dim,
            chunks: Vec::new(),
            list: Arc::new(Vec::new()),
            used: 0,
            slot_of: HashMap::new(),
            slot_ver: Vec::new(),
        }
    }

    /// The live rows in slot order, which is the order of their versions: id, version, vector in stored form (what `orderByVersion` and
    /// `FlatIndex.rows` give a seal in Java).
    pub(crate) fn live_rows(&self) -> Vec<(i64, u64, Vec<f32>)> {
        let mut rows = Vec::with_capacity(self.slot_of.len());
        for slot in 0..self.used {
            let (i, start) = locate(slot);
            let chunk = &self.chunks[i];
            let off = slot - start;
            if chunk.retired[off].load(Ordering::Acquire) != 0 {
                continue;
            }
            let v = (0..self.dim)
                .map(|j| f32::from_bits(chunk.vecs[off * self.dim + j].load(Ordering::Relaxed)))
                .collect();
            rows.push((
                chunk.ids[off].load(Ordering::Relaxed),
                self.slot_ver[slot],
                v,
            ));
        }
        rows
    }

    /// the bytes that this tail owns: its chunks (an id, a retire mark and `dim` floats per slot) and the version of each slot
    pub(crate) fn held_bytes(&self) -> usize {
        self.chunks
            .iter()
            .map(|c| c.cap * (16 + 4 * self.dim))
            .sum::<usize>()
            + 8 * self.used
    }

    /// the live rows
    pub(crate) fn live(&self) -> usize {
        self.slot_of.len()
    }

    pub(crate) fn contains(&self, id: i64) -> bool {
        self.slot_of.contains_key(&id)
    }

    fn retire(&self, slot: usize, ver: u64) {
        let (i, start) = locate(slot);
        self.chunks[i].retired[slot - start].store(ver, Ordering::Release);
    }

    /// Puts a vector (in stored form) in a new slot; a copy of the id that this tail held goes at version `ver`. True when there was one.
    pub(crate) fn put(&mut self, id: i64, stored: &[f32], ver: u64) -> bool {
        debug_assert_eq!(stored.len(), self.dim);
        let slot = self.used;
        let (i, start) = locate(slot);
        if i == self.chunks.len() {
            self.chunks.push(Arc::new(Chunk::new(i, self.dim)));
            self.list = Arc::new(self.chunks.clone());
        }
        let chunk = &self.chunks[i];
        let off = slot - start;
        chunk.ids[off].store(id, Ordering::Relaxed);
        for (j, x) in stored.iter().enumerate() {
            chunk.vecs[off * self.dim + j].store(x.to_bits(), Ordering::Relaxed);
        }
        self.used += 1;
        self.slot_ver.push(ver);
        match self.slot_of.insert(id, slot) {
            Some(old) => {
                self.retire(old, ver);
                true
            }
            None => false,
        }
    }

    /// Takes an id out at version `ver`; true when it was live.
    pub(crate) fn remove(&mut self, id: i64, ver: u64) -> bool {
        match self.slot_of.remove(&id) {
            Some(old) => {
                self.retire(old, ver);
                true
            }
            None => false,
        }
    }

    /// what a view holds of this tail: the slots written so far
    pub(crate) fn snapshot(&self) -> TailRef {
        TailRef {
            chunks: Arc::clone(&self.list),
            slots: self.used,
            rows: self.slot_of.len(),
        }
    }
}

/// How a search reads the tail: the shape of the index, the filter, and the version.
#[derive(Clone, Copy)]
pub(crate) struct Scan<'a> {
    pub(crate) dim: usize,
    pub(crate) metric: Metric,
    pub(crate) kernel: &'a Kernel,
    pub(crate) filter: Option<&'a dyn IdFilter>,
    pub(crate) at: u64,
    pub(crate) context: Option<&'a dyn crate::context::SearchContext>,
}

/// The tail as a view sees it: the first `slots` slots of the chunks. Cheap to clone.
#[derive(Clone)]
pub(crate) struct TailRef {
    chunks: Arc<Vec<Arc<Chunk>>>,
    slots: usize,
    /// the live rows at the version of the view
    rows: usize,
}

impl TailRef {
    pub(crate) fn empty() -> TailRef {
        TailRef {
            chunks: Arc::new(Vec::new()),
            slots: 0,
            rows: 0,
        }
    }

    pub(crate) fn rows(&self) -> usize {
        self.rows
    }

    /// The exact top `k` of the slots that were live at version `scan.at`, best first (`FlatIndex.searchAt` with no codes). `query` is in
    /// stored form (normalized for cosine).
    pub(crate) fn search(
        &self,
        scan: &Scan<'_>,
        query: &[f32],
        k: usize,
        poll: &mut crate::graph::Scratch,
    ) -> Vec<Hit> {
        let Scan {
            dim,
            metric,
            kernel,
            filter,
            at,
            context,
        } = *scan;
        if self.slots == 0 || k == 0 {
            return Vec::new();
        }
        let mut top = TopK::new(k.min(self.slots));
        let mut row = vec![0.0f32; dim];
        for chunk in self.chunks.iter() {
            if chunk.start >= self.slots {
                break;
            }
            let lim = chunk.cap.min(self.slots - chunk.start);
            for off in 0..lim {
                // counted by the word of 64 slots, as `FlatIndex.scan` of Java does: the slots of the word that this version can see
                if off % 64 == 0 {
                    let visible = (off..lim.min(off + 64))
                        .filter(|&o| {
                            let retired = chunk.retired[o].load(Ordering::Acquire);
                            retired == 0 || retired > at
                        })
                        .count();
                    if poll.poll_before(context, visible) {
                        return Vec::new(); // the caller sees the stop in the scratch
                    }
                }
                let retired = chunk.retired[off].load(Ordering::Acquire);
                if retired != 0 && retired <= at {
                    continue;
                }
                let id = chunk.ids[off].load(Ordering::Relaxed);
                if filter.is_some_and(|f| !f.allows(id)) {
                    continue;
                }
                for (j, x) in row.iter_mut().enumerate() {
                    *x = f32::from_bits(chunk.vecs[off * dim + j].load(Ordering::Relaxed));
                }
                let score = match metric {
                    Metric::L2 => -(kernel.flat_l2)(query, &row),
                    Metric::Cosine | Metric::Dot => (kernel.flat_dot)(query, &row),
                };
                top.offer(score, id);
            }
        }
        top.drain_sorted()
    }
}

/// `TopK` of the Java build: the best `cap` entries, higher score first, ties by the smaller id; the root of the heap is the worst kept.
struct TopK {
    cap: usize,
    s: Vec<f32>,
    id: Vec<i64>,
}

impl TopK {
    fn new(cap: usize) -> TopK {
        TopK {
            cap: cap.max(1),
            s: Vec::new(),
            id: Vec::new(),
        }
    }

    /// whether entry 1 is worse than entry 2
    fn worse(s1: f32, id1: i64, s2: f32, id2: i64) -> bool {
        s1 < s2 || (s1 == s2 && id1 > id2)
    }

    fn offer(&mut self, sc: f32, ident: i64) {
        if self.s.len() < self.cap {
            let mut i = self.s.len();
            self.s.push(sc);
            self.id.push(ident);
            while i > 0 {
                let p = (i - 1) >> 1;
                if Self::worse(sc, ident, self.s[p], self.id[p]) {
                    self.s[i] = self.s[p];
                    self.id[i] = self.id[p];
                    i = p;
                } else {
                    break;
                }
            }
            self.s[i] = sc;
            self.id[i] = ident;
        } else if Self::worse(self.s[0], self.id[0], sc, ident) {
            let n = self.s.len();
            self.sift_down(0, sc, ident, n);
        }
    }

    fn sift_down(&mut self, mut i: usize, sc: f32, ident: i64, size: usize) {
        let half = size >> 1;
        while i < half {
            let mut c = 2 * i + 1;
            let r = c + 1;
            if r < size && Self::worse(self.s[r], self.id[r], self.s[c], self.id[c]) {
                c = r;
            }
            if Self::worse(self.s[c], self.id[c], sc, ident) {
                self.s[i] = self.s[c];
                self.id[i] = self.id[c];
                i = c;
            } else {
                break;
            }
        }
        self.s[i] = sc;
        self.id[i] = ident;
    }

    /// empties the heap; the entries best first
    fn drain_sorted(&mut self) -> Vec<Hit> {
        let m = self.s.len();
        let mut out = vec![Hit { id: 0, score: 0.0 }; m];
        for i in (0..m).rev() {
            out[i] = Hit {
                id: self.id[0],
                score: self.s[0],
            };
            let n = i;
            if n > 0 {
                let (ls, li) = (self.s[n], self.id[n]);
                self.sift_down(0, ls, li, n);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::SumOrder;

    #[test]
    fn chunks_hold_first_then_double() {
        let mut next = 0;
        for i in 0..6 {
            let cap = FIRST << i;
            for s in next..next + cap {
                assert_eq!(locate(s), (i, next), "slot {s}");
            }
            next += cap;
        }
    }

    #[test]
    fn top_k_orders_by_score_then_by_smaller_id() {
        let mut t = TopK::new(3);
        for (s, id) in [(1.0, 5), (3.0, 9), (3.0, 2), (2.0, 7), (0.5, 1), (3.0, 4)] {
            t.offer(s, id);
        }
        let got: Vec<(i64, f32)> = t.drain_sorted().iter().map(|h| (h.id, h.score)).collect();
        assert_eq!(got, [(2, 3.0), (4, 3.0), (9, 3.0)]);
    }

    #[test]
    fn a_search_at_a_version_ignores_what_came_later() {
        let kernel = Kernel::of(SumOrder::Scalar);
        let mut w = TailWriter::new(2);
        let mut seen = Vec::new();
        for id in 0..20i64 {
            w.put(id, &[id as f32, 0.0], id as u64 + 1);
            seen.push(w.snapshot());
        }
        w.remove(3, 100); // a delete after every snapshot above
        w.put(5, &[50.0, 0.0], 101); // a replace after every snapshot
        for (n, snap) in seen.iter().enumerate() {
            let scan = Scan {
                dim: 2,
                metric: Metric::L2,
                kernel: &kernel,
                filter: None,
                at: n as u64 + 1,
                context: None,
            };
            let hits = snap.search(&scan, &[0.0, 0.0], 100, &mut crate::graph::Scratch::new());
            assert_eq!(hits.len(), n + 1);
            assert!(hits.iter().any(|h| h.id == 3 || n < 3));
            assert!(hits.iter().filter(|h| h.id == 5).all(|h| h.score == -25.0));
        }
        let scan = Scan {
            dim: 2,
            metric: Metric::L2,
            kernel: &kernel,
            filter: None,
            at: 101,
            context: None,
        };
        let now = w
            .snapshot()
            .search(&scan, &[0.0, 0.0], 100, &mut crate::graph::Scratch::new());
        assert_eq!(now.len(), 19, "20 rows, one deleted, one replaced");
        assert!(now.iter().all(|h| h.id != 3));
        assert_eq!(now.iter().find(|h| h.id == 5).unwrap().score, -2500.0);
    }
}
