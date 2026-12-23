//! The flat tail: the newest vectors, in slots that only grow, scanned exactly (`FlatIndex` as `TieredIndex` uses it for its tail).
//!
//! A slot is written once. The writer fills a slot and then publishes a view that says how many slots it holds; a search reads only the
//! slots below the count of its view, so it never looks at a slot that is being written. A replace or a delete does not touch the slot of
//! the old copy except for one number, its `retired` mark: the version at which it went, 0 while it lives. A search as of version `at`
//! looks at a slot unless its mark is not 0 and at most `at`. Everything is safe Rust but one read, of the vector of a published slot where it lies (`Chunk::in_place`): the numbers are atomics,
//! written with `Relaxed` before the publish (the swap of the view is the release) and the marks with `Release`, which a search reads with
//! `Acquire`.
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

/// the slots of the first chunk; chunk `i` holds `FIRST << i` until a chunk reaches `max_chunk`, and every chunk after it holds that many. A
/// test under loom or shuttle takes tiny chunks, to keep the model small.
const FIRST: usize = if cfg!(any(loom, shuttle)) { 2 } else { 8 };

/// the bytes of vectors that the largest chunk holds, about: a tail that doubled its chunks without a limit held up to twice its rows (a
/// 1M-row tail of 768 floats held 4.4 GiB for 2.9 GiB of rows, and its last chunk was one allocation and one zeroing of that size, issue #703)
const CHUNK_BYTES: usize = 16 << 20;

/// the rows of the largest chunk for vectors of `dim` floats: `FIRST` times a power of two, at most `CHUNK_BYTES` of vectors (at least `FIRST` rows)
fn max_chunk(dim: usize) -> usize {
    let rows = (CHUNK_BYTES / (4 * dim.max(1))).max(FIRST);
    FIRST << (usize::BITS - 1 - (rows / FIRST).leading_zeros())
}

/// the slots of the chunk `i` when the largest chunk holds `max`
fn cap_of(i: usize, max: usize) -> usize {
    (FIRST << i.min((max / FIRST).trailing_zeros() as usize)).min(max)
}

/// the candidates that an SQ8 search keeps for each hit that it returns (`FlatIndex.rerank`, the default of SQ8 in Java)
pub(crate) const RERANK: usize = 5;

/// the number of the chunk of a slot, and the first slot of that chunk, when the largest chunk holds `max`
fn locate(slot: usize, max: usize) -> (usize, usize) {
    let m = (max / FIRST).trailing_zeros() as usize; // the chunks 0 to m double: FIRST, 2 FIRST, ... max
    let doubling = FIRST * ((1usize << (m + 1)) - 1); // the slots of those chunks
    if slot < doubling {
        let i = (usize::BITS - 1 - (slot / FIRST + 1).leading_zeros()) as usize;
        (i, FIRST * ((1usize << i) - 1))
    } else {
        let k = (slot - doubling) / max;
        (m + 1 + k, doubling + k * max)
    }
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
    fn new(start: usize, cap: usize, dim: usize, sq8: bool, l2: bool) -> Chunk {
        Chunk {
            start,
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
    #[cfg_attr(not(any(loom, shuttle)), allow(dead_code))]
    dim: usize,
    pub(crate) ids: Vec<i64>,
    pub(crate) vers: Vec<u64>,
    pub(crate) vecs: Vec<f32>,
}

#[cfg_attr(not(any(loom, shuttle)), allow(dead_code))] // a seal reads a frozen tail in place, but under loom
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

/// The live rows of a frozen tail, read where they lie: a seal builds its graph from these, so the rows exist once in the tail and once in the
/// builder, not a third time as a copy of their own (issue #703: the copy of 1M rows of 768 floats was 2.9 GiB). A frozen tail takes no more
/// writes: its slots are final (a write goes to the active tail, and hides an old copy with the `retired` mark only), so the floats of a slot
/// do not change while these rows are read.
#[cfg(not(any(loom, shuttle)))]
pub(crate) struct FrozenRows {
    dim: usize,
    /// keeps the chunks that the rows lie in
    chunks: Vec<Arc<Chunk>>,
    /// the chunk and the slot in it of each row
    spots: Vec<(u32, u32)>,
    pub(crate) ids: Vec<i64>,
    pub(crate) vers: Vec<u64>,
}

#[cfg(not(any(loom, shuttle)))]
impl FrozenRows {
    pub(crate) fn len(&self) -> usize {
        self.ids.len()
    }

    /// the rows as a build reads them: id, version, vector where it lies
    pub(crate) fn refs(&self) -> Vec<(i64, u64, &[f32])> {
        (0..self.ids.len())
            .map(|i| {
                let (c, off) = self.spots[i];
                let chunk = &self.chunks[c as usize];
                // SAFETY: the slot was written before the tail was frozen, and a frozen tail takes no writes (see the type)
                let floats = unsafe { chunk.in_place(off as usize, self.dim) };
                (self.ids[i], self.vers[i], floats)
            })
            .collect()
    }
}

/// under loom and shuttle the atomics are the model's, not words: the rows are copied
#[cfg(any(loom, shuttle))]
pub(crate) struct FrozenRows(LiveRows);

#[cfg(any(loom, shuttle))]
impl FrozenRows {
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn refs(&self) -> Vec<(i64, u64, &[f32])> {
        self.0.refs()
    }
}

/// The writer's side of a tail: under the write lock only.
pub(crate) struct TailWriter {
    dim: usize,
    metric: Metric,
    quant: Quant,
    /// the kernel that gives the squared norm of a stored vector, as `FlatIndex` of Java does for an SQ8 scan of L2
    kernel: Kernel,
    /// the slots of the largest chunk (`max_chunk` of `dim`)
    max: usize,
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
            max: max_chunk(dim),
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
            let (i, start) = locate(slot, self.max);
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

    /// The live rows in slot order, to be read where they lie (`FrozenRows`); the tail must be frozen: no write may come after this.
    #[cfg(not(any(loom, shuttle)))]
    pub(crate) fn frozen_rows(&self) -> FrozenRows {
        let n = self.slot_of.len();
        let mut rows = FrozenRows {
            dim: self.dim,
            chunks: self.chunks.clone(),
            spots: Vec::with_capacity(n),
            ids: Vec::with_capacity(n),
            vers: Vec::with_capacity(n),
        };
        for slot in 0..self.used {
            let (i, start) = locate(slot, self.max);
            let chunk = &self.chunks[i];
            let off = slot - start;
            if chunk.retired[off].load(Ordering::Acquire) != 0 {
                continue;
            }
            rows.spots.push((i as u32, off as u32));
            rows.ids.push(chunk.ids[off].load(Ordering::Relaxed));
            rows.vers.push(self.slot_ver[slot]);
        }
        rows
    }

    #[cfg(any(loom, shuttle))]
    pub(crate) fn frozen_rows(&self) -> FrozenRows {
        FrozenRows(self.live_rows())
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
        let (i, start) = locate(slot, self.max);
        self.chunks[i].retired[slot - start].store(ver, Ordering::Release);
    }

    /// Puts a vector (in stored form) in a new slot; a copy of the id that this tail held goes at version `ver`. True when there was one.
    pub(crate) fn put(&mut self, id: i64, stored: &[f32], ver: u64) -> bool {
        debug_assert_eq!(stored.len(), self.dim);
        let slot = self.used;
        let (i, start) = locate(slot, self.max);
        if i == self.chunks.len() {
            self.chunks.push(Arc::new(Chunk::new(
                start,
                cap_of(i, self.max),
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
            max: self.max,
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
    /// the slots of the largest chunk
    max: usize,
    quant: Quant,
    slots: usize,
    /// the live rows at the version of the view
    rows: usize,
}

impl TailRef {
    pub(crate) fn empty() -> TailRef {
        TailRef {
            chunks: Arc::new(Vec::new()),
            max: FIRST,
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
            let mut buf = Vec::new();
            // the candidates in the order of the heap, as `rerankInto` of Java reads them
            for i in 0..cs.s.len() {
                if poll.poll_before(scan.context, 1) {
                    return Vec::new();
                }
                let slot = cs.slot[i];
                let (c, start) = locate(slot, self.max);
                let chunk = &self.chunks[c];
                let off = slot - start;
                let row = chunk.row(off, scan.dim, &mut buf);
                top.offer(scan.exact(query, row), cs.id[i], slot);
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
        let mut code = vec![0i8; if coded { dim } else { 0 }];
        // the fp32 slots wait here until four of them can be scored in one pass of the four-row kernel (issue #722): the offers keep slot order.
        // The buffers are used by the model-checked builds only, which cannot read a row where it lies
        let mut rows: [Vec<f32>; 4] = Default::default();
        let mut waiting: Vec<(usize, i64)> = Vec::with_capacity(4);
        for chunk in self.chunks.iter() {
            if chunk.start >= self.slots {
                break;
            }
            let lim = chunk.cap.min(self.slots - chunk.start);
            for off in 0..lim {
                // counted by the word of 64 slots, as `FlatIndex.scan` of Java does: the slots of the word that this version can see
                if off % 64 == 0 {
                    scan.offer_waiting(query, chunk, &mut waiting, &mut rows, top);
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
                if !coded {
                    waiting.push((off, id));
                    if waiting.len() == 4 {
                        scan.offer_waiting(query, chunk, &mut waiting, &mut rows, top);
                    }
                    continue;
                }
                let score = {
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
                };
                top.offer(score, id, chunk.start + off);
            }
            scan.offer_waiting(query, chunk, &mut waiting, &mut rows, top);
        }
        false
    }
}

impl Chunk {
    /// The stored vector of a slot, where it lies. A copy of it, one load a float, cost several times the kernel that scores it (issue #722).
    ///
    /// # Safety
    ///
    /// The slot must be written and published to the caller: a slot below the count of a view that the caller holds, or a slot of a frozen
    /// tail. A slot is written once, so nothing writes its words after that.
    #[cfg(not(any(loom, shuttle)))]
    unsafe fn in_place(&self, off: usize, dim: usize) -> &[f32] {
        let words = &self.vecs[off * dim..(off + 1) * dim];
        // SAFETY: `AtomicU32` has the layout of `u32` (and `f32::from_bits` is a bit cast), the slice is inside `vecs`, and by the contract
        // of this function nothing writes these words while the slice lives: the only accesses are reads, which are not a race.
        unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<f32>(), words.len()) }
    }

    /// the vector of a slot that the caller's view holds; `_buf` is for the model-checked builds
    #[cfg(not(any(loom, shuttle)))]
    fn row<'a>(&'a self, off: usize, dim: usize, _buf: &'a mut Vec<f32>) -> &'a [f32] {
        // SAFETY: every caller reads slots below the count of the view that it searches
        unsafe { self.in_place(off, dim) }
    }

    /// as above, copied into `buf`: the atomics of loom and shuttle have no plain layout
    #[cfg(any(loom, shuttle))]
    fn row<'a>(&'a self, off: usize, dim: usize, buf: &'a mut Vec<f32>) -> &'a [f32] {
        buf.clear();
        buf.extend(
            (0..dim).map(|j| f32::from_bits(self.vecs[off * dim + j].load(Ordering::Relaxed))),
        );
        buf
    }
}

impl Scan<'_> {
    /// scores the fp32 slots that wait (at most four, of `chunk`) and offers them to `top` in their order; four go through the four-row kernel
    fn offer_waiting(
        &self,
        query: &[f32],
        chunk: &Chunk,
        waiting: &mut Vec<(usize, i64)>,
        rows: &mut [Vec<f32>; 4],
        top: &mut TopK,
    ) {
        if waiting.len() == 4 {
            let [a, b, c, d] = rows;
            let scores = self.exact4(
                query,
                [
                    chunk.row(waiting[0].0, self.dim, a),
                    chunk.row(waiting[1].0, self.dim, b),
                    chunk.row(waiting[2].0, self.dim, c),
                    chunk.row(waiting[3].0, self.dim, d),
                ],
            );
            for (&(off, id), score) in waiting.iter().zip(scores) {
                top.offer(score, id, chunk.start + off);
            }
        } else {
            for &(off, id) in waiting.iter() {
                let row = chunk.row(off, self.dim, &mut rows[0]);
                top.offer(self.exact(query, row), id, chunk.start + off);
            }
        }
        waiting.clear();
    }

    /// `exact` for four rows, each with the bits of the one-row form
    fn exact4(&self, query: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
        match self.metric {
            Metric::L2 => (self.kernel.flat_l2_4)(query, rows).map(|d| -d),
            Metric::Cosine | Metric::Dot => (self.kernel.flat_dot4)(query, rows),
        }
    }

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
    fn chunks_hold_first_then_double_up_to_the_largest_and_stay_there() {
        for max in [FIRST, 4 * FIRST, 64 * FIRST] {
            let mut next = 0;
            for i in 0..12 {
                let cap = cap_of(i, max);
                assert_eq!(cap, (FIRST << i).min(max), "chunk {i} of max {max}");
                for s in next..next + cap {
                    assert_eq!(locate(s, max), (i, next), "slot {s}, max {max}");
                }
                next += cap;
            }
        }
    }

    #[test]
    fn the_largest_chunk_holds_about_the_bytes_that_the_limit_names() {
        for dim in [1, 2, 12, 128, 768, 1536, 100_000] {
            let max = max_chunk(dim);
            assert!(
                max >= FIRST && (max / FIRST).is_power_of_two(),
                "dim {dim}: {max}"
            );
            assert!(
                max == FIRST || max * 4 * dim <= CHUNK_BYTES,
                "dim {dim}: {max}"
            );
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

    /// issue #703: a tail with a large `dim` holds at most one largest chunk more than its rows (the chunks used to double without a limit)
    #[test]
    #[cfg_attr(
        miri,
        ignore = "millions of atomics, over 19 minutes under Miri; the unsafe read is in the next test"
    )]
    fn a_tail_wastes_at_most_one_largest_chunk() {
        let dim = 100_000; // the largest chunk is 32 rows of 400 KB
        let rows: i64 = 200;
        let (w, _) = filled(Quant::None, Metric::L2, rows, dim);
        let max = max_chunk(dim);
        assert_eq!(max, 32);
        assert!(
            w.chunks.iter().all(|c| c.cap <= max),
            "a chunk is above {max}"
        );
        let slots: usize = w.chunks.iter().map(|c| c.cap).sum();
        assert!(
            (rows as usize..rows as usize + max).contains(&slots),
            "{slots} slots for {rows} rows"
        );
        // the view reads every row through the chunks of that size
        let snap = w.snapshot();
        assert_eq!(snap.rows(), rows as usize);
    }

    /// issue #722: a search reads the rows of its snapshot where they lie while the writer fills later slots of the same chunk; the answer is
    /// that of the snapshot. Miri checks that the two do not race.
    #[cfg(not(any(loom, shuttle)))]
    #[test]
    fn a_search_reads_rows_in_place_beside_a_writer() {
        let dim = 8;
        for quant in [Quant::None, Quant::Sq8] {
            let (mut w, kernel) = filled(quant, Metric::L2, 41, dim);
            let snap = w.snapshot();
            let query = row(3, dim);
            let search = || {
                let scan = scan_of(&kernel, Metric::L2, dim, 41);
                snap.search(&scan, &query, 5, &mut crate::graph::Scratch::new())
            };
            let before = search();
            assert_eq!(before[0].id, 3);
            std::thread::scope(|scope| {
                let beside = scope.spawn(search);
                for id in 41..56 {
                    w.put(id, &row(id, dim), id as u64 + 1);
                }
                w.remove(3, 100); // after the version of the snapshot
                assert_eq!(beside.join().unwrap(), before);
            });
            assert_eq!(search(), before);
        }
    }

    /// issue #703: the rows of a frozen tail are read where they lie, in the chunks, and equal the copy of `live_rows`
    #[cfg(not(any(loom, shuttle)))]
    #[test]
    fn the_rows_of_a_frozen_tail_are_read_in_place() {
        let dim = 8;
        let (mut w, _) = filled(Quant::None, Metric::L2, 100, dim);
        w.remove(7, 500); // a retired slot is not a row
        let copy = w.live_rows();
        let rows = w.frozen_rows();
        assert_eq!(rows.len(), 99);
        for (i, (id, ver, v)) in rows.refs().into_iter().enumerate() {
            assert_eq!((id, ver), (copy.ids[i], copy.vers[i]));
            assert_eq!(v, &copy.vecs[i * dim..(i + 1) * dim]);
            let inside = w.chunks.iter().any(|c| {
                let r = c.vecs.as_ptr_range();
                (r.start as usize..r.end as usize).contains(&(v.as_ptr() as usize))
            });
            assert!(inside, "the row {i} is a copy");
        }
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
