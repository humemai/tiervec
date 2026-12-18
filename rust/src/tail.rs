//! The flat tail: the newest vectors, in slots that only grow, scanned exactly (`FlatIndex` as `TieredIndex` uses it for its tail).
//!
//! A slot is written once. The writer fills a slot and then publishes a view that says how many slots it holds; a search reads only the
//! slots below the count of its view, so it never looks at a slot that is being written. A replace or a delete does not touch the slot of
//! the old copy except for one number, its `retired` mark: the version at which it went, 0 while it lives. A search as of version `at`
//! looks at a slot unless its mark is not 0 and at most `at`. Everything is safe Rust: the numbers are atomics, written with `Relaxed` before
//! the publish (the swap of the view is the release) and the marks with `Release`, which a search reads with `Acquire`.
//!
//! With `tailQuant` SQ8 a slot also holds the SQ8 codes of its vector, their scale, and for L2 the squared norm (what `FlatIndex` of Java keeps
//! for a quantized scan). A search then scans the codes for `RERANK * k` candidates and rescores them in fp32, unless `RERANK * k` reaches the
//! live rows of its view, when it scans fp32 (`FlatIndex.search` of Java).

use std::collections::HashMap;

use crate::config::Quant;
use crate::flat::{dot_f8_scalar, encode_sq8};
use crate::graph::{Hit, IdFilter};
use crate::kernel::Kernel;
use crate::segment::Metric;
use crate::sync::{Arc, AtomicI64, AtomicU32, AtomicU64, Ordering};

/// the slots of the first chunk; chunk `i` holds `FIRST << i`. A test under loom or shuttle takes tiny chunks, to keep the model small.
const FIRST: usize = if cfg!(any(loom, shuttle)) { 2 } else { 8 };

/// the candidates that an SQ8 search keeps for each hit that it returns (`FlatIndex.rerank`, the default of SQ8 in Java)
pub(crate) const RERANK: usize = 5;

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
    /// SQ8: the codes of the stored vectors, four to a word, `dim.div_ceil(4)` words per slot (empty without SQ8)
    codes: Vec<AtomicU32>,
    /// SQ8: the scale of each slot, as bits
    scale: Vec<AtomicU32>,
    /// SQ8 with L2: the squared norm of each stored vector, as bits
    norm: Vec<AtomicU32>,
}

impl Chunk {
    fn new(index: usize, dim: usize, sq8: bool, l2: bool) -> Chunk {
        let cap = FIRST << index;
        Chunk {
            start: FIRST * ((1usize << index) - 1),
            cap,
            ids: (0..cap).map(|_| AtomicI64::new(0)).collect(),
            retired: (0..cap).map(|_| AtomicU64::new(0)).collect(),
            vecs: (0..cap * dim).map(|_| AtomicU32::new(0)).collect(),
            codes: (0..if sq8 { cap * dim.div_ceil(4) } else { 0 })
                .map(|_| AtomicU32::new(0))
                .collect(),
            scale: (0..if sq8 { cap } else { 0 })
                .map(|_| AtomicU32::new(0))
                .collect(),
            norm: (0..if sq8 && l2 { cap } else { 0 })
                .map(|_| AtomicU32::new(0))
                .collect(),
        }
    }

    /// the code of dimension `j` of a slot
    fn code(&self, off: usize, cw: usize, j: usize) -> i8 {
        let word = self.codes[off * cw + j / 4].load(Ordering::Relaxed);
        (word >> (8 * (j % 4))) as u8 as i8
    }
}

/// The live rows of a tail: ids, versions and the vectors in one flat array. One array, not a `Vec` per row: a million small buffers of a few
/// KiB that are freed after a seal stay in the arenas of the allocator (glibc gives only the top of an arena back), the one array is mapped
/// and goes back whole (issue #703).
pub(crate) struct LiveRows {
    dim: usize,
    pub(crate) ids: Vec<i64>,
    pub(crate) vers: Vec<u64>,
    pub(crate) vecs: Vec<f32>,
}

impl LiveRows {
    pub(crate) fn len(&self) -> usize {
        self.ids.len()
    }

    /// the rows as a build reads them: id, version, vector where it lies
    pub(crate) fn refs(&self) -> Vec<(i64, u64, &[f32])> {
        (0..self.ids.len())
            .map(|i| {
                (
                    self.ids[i],
                    self.vers[i],
                    &self.vecs[i * self.dim..(i + 1) * self.dim],
                )
            })
            .collect()
    }
}

/// The writer's side of a tail: under the write lock only.
pub(crate) struct TailWriter {
    dim: usize,
    metric: Metric,
    quant: Quant,
    /// the kernel that gives the squared norm of a stored vector, as `FlatIndex` of Java does for an SQ8 scan of L2
    kernel: Kernel,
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
    pub(crate) fn new(dim: usize, metric: Metric, quant: Quant, kernel: Kernel) -> TailWriter {
        debug_assert!(quant != Quant::Binary, "a tail is NONE or SQ8");
        TailWriter {
            dim,
            metric,
            quant,
            kernel,
            chunks: Vec::new(),
            list: Arc::new(Vec::new()),
            used: 0,
            slot_of: HashMap::new(),
            slot_ver: Vec::new(),
        }
    }

    /// The live rows in slot order, which is the order of their versions: id, version, vector in stored form (what `orderByVersion` and
    /// `FlatIndex.rows` give a seal in Java).
    pub(crate) fn live_rows(&self) -> LiveRows {
        let n = self.slot_of.len();
        let mut rows = LiveRows {
            dim: self.dim,
            ids: Vec::with_capacity(n),
            vers: Vec::with_capacity(n),
            vecs: Vec::with_capacity(n * self.dim),
        };
        for slot in 0..self.used {
            let (i, start) = locate(slot);
            let chunk = &self.chunks[i];
            let off = slot - start;
            if chunk.retired[off].load(Ordering::Acquire) != 0 {
                continue;
            }
            rows.ids.push(chunk.ids[off].load(Ordering::Relaxed));
            rows.vers.push(self.slot_ver[slot]);
            rows.vecs.extend(
                (0..self.dim).map(|j| {
                    f32::from_bits(chunk.vecs[off * self.dim + j].load(Ordering::Relaxed))
                }),
            );
        }
        rows
    }

    /// the bytes that this tail owns: its chunks (an id, a retire mark and `dim` floats per slot, with SQ8 the codes, a scale and for L2 a
    /// norm) and the version of each slot
    pub(crate) fn held_bytes(&self) -> usize {
        let coded = if self.quant == Quant::Sq8 {
            4 * self.dim.div_ceil(4) + 4 + if self.metric == Metric::L2 { 4 } else { 0 }
        } else {
            0
        };
        self.chunks
            .iter()
            .map(|c| c.cap * (16 + 4 * self.dim + coded))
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
            self.chunks.push(Arc::new(Chunk::new(
                i,
                self.dim,
                self.quant == Quant::Sq8,
                self.metric == Metric::L2,
            )));
            self.list = Arc::new(self.chunks.clone());
        }
        let chunk = &self.chunks[i];
        let off = slot - start;
        chunk.ids[off].store(id, Ordering::Relaxed);
        for (j, x) in stored.iter().enumerate() {
            chunk.vecs[off * self.dim + j].store(x.to_bits(), Ordering::Relaxed);
        }
        if self.quant == Quant::Sq8 {
            let mut codes = vec![0i8; self.dim];
            let scale = encode_sq8(stored, &mut codes, 1);
            let cw = self.dim.div_ceil(4);
            for (w, four) in codes.chunks(4).enumerate() {
                let word = four
                    .iter()
                    .enumerate()
                    .fold(0u32, |acc, (j, &c)| acc | u32::from(c as u8) << (8 * j));
                chunk.codes[off * cw + w].store(word, Ordering::Relaxed);
            }
            chunk.scale[off].store(scale.to_bits(), Ordering::Relaxed);
            if self.metric == Metric::L2 {
                let nn = (self.kernel.flat_dot)(stored, stored);
                chunk.norm[off].store(nn.to_bits(), Ordering::Relaxed);
            }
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
            quant: self.quant,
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
    quant: Quant,
    slots: usize,
    /// the live rows at the version of the view
    rows: usize,
}

impl TailRef {
    pub(crate) fn empty() -> TailRef {
        TailRef {
            chunks: Arc::new(Vec::new()),
            quant: Quant::None,
            slots: 0,
            rows: 0,
        }
    }

    pub(crate) fn rows(&self) -> usize {
        self.rows
    }

    /// `tailQuant` of the tier that wrote this tail
    pub(crate) fn quant(&self) -> Quant {
        self.quant
    }

    /// The top `k` of the slots that were live at version `scan.at`, best first (`FlatIndex.searchAt`). `query` is in stored form (normalized
    /// for cosine). With SQ8 and `RERANK * min(k, slots)` below the rows of this view, the scan reads the codes for that many candidates and
    /// rescores them in fp32, so the scores that come back are exact; otherwise it scans fp32 and equals brute force.
    pub(crate) fn search(
        &self,
        scan: &Scan<'_>,
        query: &[f32],
        k: usize,
        poll: &mut crate::graph::Scratch,
    ) -> Vec<Hit> {
        if self.slots == 0 || k == 0 {
            return Vec::new();
        }
        let want = k.min(self.slots);
        let cand = RERANK.saturating_mul(want);
        if self.quant == Quant::Sq8 && cand < self.rows {
            let mut cs = TopK::new(cand);
            if self.scan(scan, query, &mut cs, true, poll) {
                return Vec::new(); // the caller sees the stop in the scratch
            }
            let mut top = TopK::new(want);
            let mut row = vec![0.0f32; scan.dim];
            // the candidates in the order of the heap, as `rerankInto` of Java reads them
            for i in 0..cs.s.len() {
                if poll.poll_before(scan.context, 1) {
                    return Vec::new();
                }
                let slot = cs.slot[i];
                let (c, start) = locate(slot);
                let chunk = &self.chunks[c];
                let off = slot - start;
                chunk.load_row(off, &mut row);
                top.offer(scan.exact(query, &row), cs.id[i], slot);
            }
            top.drain_sorted()
        } else {
            let mut top = TopK::new(want);
            if self.scan(scan, query, &mut top, false, poll) {
                return Vec::new();
            }
            top.drain_sorted()
        }
    }

    /// Offers every slot that this version can see and the filter allows to `top`, scored on the codes or in fp32. True when the context said
    /// stop.
    fn scan(
        &self,
        scan: &Scan<'_>,
        query: &[f32],
        top: &mut TopK,
        coded: bool,
        poll: &mut crate::graph::Scratch,
    ) -> bool {
        let Scan {
            dim,
            metric,
            kernel,
            filter,
            at,
            context,
        } = *scan;
        let cw = dim.div_ceil(4);
        let l2 = metric == Metric::L2;
        let qn2 = if coded {
            (kernel.flat_dot)(query, query)
        } else {
            0.0
        };
        let mut row = vec![0.0f32; dim];
        let mut code = vec![0i8; if coded { dim } else { 0 }];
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
                        return true;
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
                let score = if coded {
                    for (j, x) in code.iter_mut().enumerate() {
                        *x = chunk.code(off, cw, j);
                    }
                    let scale = f32::from_bits(chunk.scale[off].load(Ordering::Relaxed));
                    let a = dot_f8_scalar(query, &code) * scale;
                    if l2 {
                        let nn = f32::from_bits(chunk.norm[off].load(Ordering::Relaxed));
                        -((qn2 - 2.0 * a) + nn)
                    } else {
                        a
                    }
                } else {
                    chunk.load_row(off, &mut row);
                    scan.exact(query, &row)
                };
                top.offer(score, id, chunk.start + off);
            }
        }
        false
    }
}

impl Chunk {
    /// the stored vector of a slot
    fn load_row(&self, off: usize, row: &mut [f32]) {
        let dim = row.len();
        for (j, x) in row.iter_mut().enumerate() {
            *x = f32::from_bits(self.vecs[off * dim + j].load(Ordering::Relaxed));
        }
    }
}

impl Scan<'_> {
    /// the fp32 score of a stored vector, higher is better
    fn exact(&self, query: &[f32], row: &[f32]) -> f32 {
        match self.metric {
            Metric::L2 => -(self.kernel.flat_l2)(query, row),
            Metric::Cosine | Metric::Dot => (self.kernel.flat_dot)(query, row),
        }
    }
}

/// `TopK` of the Java build: the best `cap` entries, higher score first, ties by the smaller id; the root of the heap is the worst kept.
struct TopK {
    cap: usize,
    s: Vec<f32>,
    id: Vec<i64>,
    /// the slot of each entry, which a rescore reads back
    slot: Vec<usize>,
}

impl TopK {
    fn new(cap: usize) -> TopK {
        TopK {
            cap: cap.max(1),
            s: Vec::new(),
            id: Vec::new(),
            slot: Vec::new(),
        }
    }

    /// whether entry 1 is worse than entry 2
    fn worse(s1: f32, id1: i64, s2: f32, id2: i64) -> bool {
        s1 < s2 || (s1 == s2 && id1 > id2)
    }

    fn offer(&mut self, sc: f32, ident: i64, sl: usize) {
        if self.s.len() < self.cap {
            let mut i = self.s.len();
            self.s.push(sc);
            self.id.push(ident);
            self.slot.push(sl);
            while i > 0 {
                let p = (i - 1) >> 1;
                if Self::worse(sc, ident, self.s[p], self.id[p]) {
                    self.s[i] = self.s[p];
                    self.id[i] = self.id[p];
                    self.slot[i] = self.slot[p];
                    i = p;
                } else {
                    break;
                }
            }
            self.s[i] = sc;
            self.id[i] = ident;
            self.slot[i] = sl;
        } else if Self::worse(self.s[0], self.id[0], sc, ident) {
            let n = self.s.len();
            self.sift_down(0, sc, ident, sl, n);
        }
    }

    fn sift_down(&mut self, mut i: usize, sc: f32, ident: i64, sl: usize, size: usize) {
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
                self.slot[i] = self.slot[c];
                i = c;
            } else {
                break;
            }
        }
        self.s[i] = sc;
        self.id[i] = ident;
        self.slot[i] = sl;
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
                let (ls, li, lsl) = (self.s[n], self.id[n], self.slot[n]);
                self.sift_down(0, ls, li, lsl, n);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Quant;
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
            t.offer(s, id, 0);
        }
        let got: Vec<(i64, f32)> = t.drain_sorted().iter().map(|h| (h.id, h.score)).collect();
        assert_eq!(got, [(2, 3.0), (4, 3.0), (9, 3.0)]);
    }

    #[test]
    fn a_search_at_a_version_ignores_what_came_later() {
        let kernel = Kernel::of(SumOrder::Scalar);
        let mut w = TailWriter::new(2, Metric::L2, Quant::None, kernel);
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

    fn row(id: i64, dim: usize) -> Vec<f32> {
        let mut x = (id as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        (0..dim)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                ((x >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
            })
            .collect()
    }

    fn filled(quant: Quant, metric: Metric, n: i64, dim: usize) -> (TailWriter, Kernel) {
        let kernel = Kernel::of(SumOrder::Scalar);
        let mut w = TailWriter::new(dim, metric, quant, kernel);
        for id in 0..n {
            w.put(id, &row(id, dim), id as u64 + 1);
        }
        (w, kernel)
    }

    fn scan_of<'a>(kernel: &'a Kernel, metric: Metric, dim: usize, at: u64) -> Scan<'a> {
        Scan {
            dim,
            metric,
            kernel,
            filter: None,
            at,
            context: None,
        }
    }

    #[test]
    fn an_sq8_tail_returns_fp32_scores_and_finds_the_best_rows() {
        // miri runs about a thousand times slower: fewer rows and queries keep the job inside its time limit
        let (rows, queries): (i64, i64) = if cfg!(miri) { (100, 2) } else { (500, 20) };
        for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
            let dim = 16;
            let (coded, kernel) = filled(Quant::Sq8, metric, rows, dim);
            let (plain, _) = filled(Quant::None, metric, rows, dim);
            let scan = scan_of(&kernel, metric, dim, 1000);
            let mut hit = 0;
            for qi in 0..queries {
                let q = crate::view::stored_form(&kernel, metric, &row(10_000 + qi, dim));
                let got = coded
                    .snapshot()
                    .search(&scan, &q, 10, &mut crate::graph::Scratch::new());
                let want =
                    plain
                        .snapshot()
                        .search(&scan, &q, 10, &mut crate::graph::Scratch::new());
                assert_eq!(got.len(), 10);
                // a score is the fp32 score of its row, whatever the codes said
                let exact = plain.snapshot().search(
                    &scan,
                    &q,
                    rows as usize,
                    &mut crate::graph::Scratch::new(),
                );
                for h in &got {
                    let e = exact.iter().find(|x| x.id == h.id).unwrap();
                    assert_eq!(h.score.to_bits(), e.score.to_bits());
                }
                hit += got
                    .iter()
                    .filter(|h| want.iter().any(|w| w.id == h.id))
                    .count();
            }
            assert!(
                hit as i64 >= queries * 19 / 2,
                "{metric:?}: recall {hit}/{}",
                queries * 10
            );
        }
    }

    #[test]
    fn an_sq8_tail_scans_fp32_when_the_candidates_reach_the_rows() {
        let dim = 8;
        let (coded, kernel) = filled(Quant::Sq8, Metric::L2, 49, dim);
        let (plain, _) = filled(Quant::None, Metric::L2, 49, dim);
        let scan = scan_of(&kernel, Metric::L2, dim, 100);
        let q = row(777, dim);
        let mut s = crate::graph::Scratch::new();
        // 5 * 10 = 50 candidates for 49 rows: brute force
        let got = coded.snapshot().search(&scan, &q, 10, &mut s);
        let want = plain.snapshot().search(&scan, &q, 10, &mut s);
        assert_eq!(got.len(), 10);
        for (g, w) in got.iter().zip(&want) {
            assert_eq!((g.id, g.score.to_bits()), (w.id, w.score.to_bits()));
        }
    }

    #[test]
    fn an_sq8_search_at_a_version_ignores_what_came_later() {
        let dim = 8;
        let (mut w, kernel) = filled(Quant::Sq8, Metric::L2, 200, dim);
        let seen = w.snapshot();
        w.remove(3, 500);
        w.put(5, &row(9_999, dim), 501);
        let q = row(3, dim);
        let mut s = crate::graph::Scratch::new();
        let old = seen.search(&scan_of(&kernel, Metric::L2, dim, 200), &q, 5, &mut s);
        assert_eq!(
            old[0].id, 3,
            "the row itself is its nearest, as of version 200"
        );
        let later = w
            .snapshot()
            .search(&scan_of(&kernel, Metric::L2, dim, 501), &q, 5, &mut s);
        assert!(later.iter().all(|h| h.id != 3));
    }
}
