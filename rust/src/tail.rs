//! The flat tail: the newest vectors, in slots that only grow, scanned exactly (`FlatIndex` as `TieredIndex` uses it for its tail).
//!
//! A slot is written once. The writer fills a slot and then publishes a view that says how many slots it holds; a search reads only the
//! slots below the count of its view, so it never looks at a slot that is being written. A replace or a delete does not touch the slot of
//! the old copy except for one number, its `retired` mark: the version at which it went, 0 while it lives. A search as of version `at`
//! looks at a slot unless its mark is not 0 and at most `at`. Everything is safe Rust but the reads of a
//! published slot where it lies, of its vector (`Chunk::in_place`), of its codes (`Chunk::codes_in_place`), and of its record (`Chunk::record`): the numbers are atomics,
//! written with `Relaxed` before the publish (the swap of the view is the release) and the marks with `Release`, which a search reads with
//! `Acquire`.
//!
//! With `tailQuant` SQ8 a slot also holds the SQ8 codes of its vector, their scale, for L2 the squared norm, and two numbers of what the
//! codes lost (the residual `r = x - scale * code`): the sum `e` of `r`, and the norm `t` of `r` less its mean. A search scans the codes,
//! unless `RERANK * k` reaches the live rows of its view, when it scans fp32.
//!
//! The dot with a query `q` of mean `m` is `scale * q.code + m * e + (q - m).(r - mean r)`. The first two terms are the estimate: the part of
//! the error that all dimensions share (a large component sets the scale, and the small ones then all round the same way) is taken out
//! exactly. The last term is at most `|q - m| * t` (Cauchy and Schwarz), and that is the interval of a row to each side. Every row whose
//! upper end reaches the k-th best lower end is scored in fp32, so the hits are those of the fp32 scan, up to the rounding of fp32 sums. A
//! narrower interval of four standard deviations of an error in no particular direction was up to 15 % faster at 5,000 rows and missed a row
//! whose residual lies along the query. A fixed number of candidates lost far more: among rows that differ by little against their length,
//! recall@10 of 5 * k candidates was 0.29 at 5,000 rows.
//!
//! Research arm: with `graph.sq8`, an unset `tailQuant` and `MIN_RECORD_DIM` dimensions or more, a list keeps a 1-bit record a row and no
//! SQ8 codes. Its interval is `RECORD_BOUND` times the error of the estimate, which is statistical: unlike the SQ8 interval above, it can
//! leave out a row of the fp32 answer.
//!
//! An unset `tailQuant` leaves the choice to the tail (issue #722): an index with `graph.sq8` keeps codes and reads them from
//! `AUTO_CODED_VALUES / dim` rows on; below, fp32 is as fast and exact. A list that does not reach that size keeps no codes: its size is the
//! seal threshold in force with the codes (`seal_limit`), or `smallLimit`, below which no seal is due, when that is larger. `quant_of` decides
//! this when the list is made, and the codes stay as they are while it lives.

use std::collections::HashMap;

use crate::config::{Config, Quant};
use crate::flat::encode_sq8;
use crate::graph::{Hit, IdFilter};
use crate::kernel::Kernel;
use crate::rabitq::RabitqQuery;
use crate::rabitq::records::{OneBit, record_bytes};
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

/// A list that keeps 1-bit records (`records_wanted`) takes the mean of its first this many rows as their centroid; those rows have no
/// record and are scored in fp32.
const CENTROID_ROWS: usize = if cfg!(any(loom, shuttle)) { 2 } else { 64 };

/// below this dimension a 1-bit code orders the rows too poorly; a test under loom or shuttle takes small vectors, to keep the model small
const MIN_RECORD_DIM: usize = if cfg!(any(loom, shuttle)) { 16 } else { 512 };

/// the bound of an estimate is taken this many times, so that a row of the answer is not left out
const RECORD_BOUND: f32 = 1.5;

/// Whether a list of an index with `cfg` keeps 1-bit records instead of SQ8 codes: research arm, `graph.sq8` with an unset `tailQuant`.
fn records_wanted(cfg: &Config, dim: usize) -> bool {
    cfg.tail_quant.is_none() && cfg.graph.sq8 && dim >= MIN_RECORD_DIM
}

/// the words of one record
fn record_words(dim: usize) -> usize {
    record_bytes(dim).div_ceil(4)
}

/// the slots of the chunk `i` when the largest chunk holds `max`
fn cap_of(i: usize, max: usize) -> usize {
    (FIRST << i.min((max / FIRST).trailing_zeros() as usize)).min(max)
}

/// an SQ8 search reads the codes only from more than this many rows per hit on; up to there the fp32 scan is cheaper
pub(crate) const RERANK: usize = 5;

/// A coded scan that keeps more than half of the rows that it has scored, once it keeps this many and has scored `GIVE_UP_HITS` rows per
/// hit, drops the rows that the k-th best lower end has passed since they came. If it still keeps this many and more than half, it gives the
/// codes up and scans fp32: when nearly every row has to be scored in fp32 anyway, reading the codes first cost 1.5 to 1.6 times the fp32
/// scan. Without the drop, rows written in order of rising similarity to the query were all kept, though few of them had to be rescored.
const GIVE_UP_FROM: usize = 256;

/// a memory budget does not shrink the seal threshold below this (`MIN_TAIL`)
const MIN_TAIL: usize = 64;

/// The first rows of a scan are all kept until it has `k` of them, and after `m * k` rows about `k * (1 + ln m)` are: the share falls below a
/// half only near `m` = 5, so it is judged from 8 rows per hit on.
const GIVE_UP_HITS: usize = 8;

/// how `TailRef::scan` ended
#[derive(PartialEq)]
enum Scanned {
    Done,
    /// the context said stop
    Stopped,
    /// the codes cannot tell the rows apart (`GIVE_UP_FROM`): the caller scans fp32
    Undecided,
}

/// A tail that chose its codes itself scans them from this many values (rows times dimensions) on: 4 MiB of fp32. Measured with 10 hits,
/// codes against fp32 were the faster from about 800 rows of 768 dimensions and about level from 5,000 rows of 128 (issue #722).
pub(crate) const AUTO_CODED_VALUES: usize = 1 << 20;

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
    /// SQ8: the sum of the residual of each slot (module text), as bits
    lost_sum: Vec<AtomicU32>,
    /// SQ8: the norm of the residual of each slot less its mean, as bits
    lost_norm: Vec<AtomicU32>,
    /// the 1-bit record of each slot from `CENTROID_ROWS` on, `record_words` words per slot (empty without records)
    records: Vec<AtomicU32>,
}

impl Chunk {
    fn new(start: usize, cap: usize, dim: usize, sq8: bool, l2: bool, records: bool) -> Chunk {
        Chunk {
            records: (0..if records { cap * record_words(dim) } else { 0 })
                .map(|_| AtomicU32::new(0))
                .collect(),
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
            lost_sum: (0..if sq8 { cap } else { 0 })
                .map(|_| AtomicU32::new(0))
                .collect(),
            lost_norm: (0..if sq8 { cap } else { 0 })
                .map(|_| AtomicU32::new(0))
                .collect(),
        }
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

/// The sum of `term` over the residuals `x - scale * code` of a slot. In eight lanes: a single running sum of f64 has to be added in order,
/// which keeps the loop from using vector instructions, and an add spends much of its time here.
fn residual_sum(x: &[f32], codes: &[i8], scale: f32, term: impl Fn(f64) -> f64) -> f64 {
    let scale = f64::from(scale);
    let of = |x: f32, c: i8| term(f64::from(x) - scale * f64::from(c));
    let ((x8, x_rest), (c8, c_rest)) = (x.as_chunks::<8>(), codes.as_chunks::<8>());
    let mut lanes = [0.0f64; 8];
    for (x, c) in x8.iter().zip(c8) {
        for j in 0..8 {
            lanes[j] += of(x[j], c[j]);
        }
    }
    let rest = x_rest.iter().zip(c_rest).map(|(&x, &c)| of(x, c));
    lanes.into_iter().chain(rest).sum()
}

/// The writer's side of a tail: under the write lock only.
pub(crate) struct TailWriter {
    /// the list keeps 1-bit records (`records_wanted`)
    records: bool,
    /// their quantizer, made when slot `CENTROID_ROWS` is written
    one: Option<Arc<OneBit>>,
    dim: usize,
    metric: Metric,
    quant: Quant,
    /// SQ8: the rows from which a search reads the codes
    min_coded: usize,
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
            min_coded: 0,
            records: false,
            one: None,
            kernel,
            max: max_chunk(dim),
            chunks: Vec::new(),
            list: Arc::new(Vec::new()),
            used: 0,
            slot_of: HashMap::new(),
            slot_ver: Vec::new(),
        }
    }

    /// The tail of an index with `cfg` under a memory budget of `budget` bytes (`u64::MAX`: none): an explicit `tailQuant` as named, an
    /// unset one as the module text says.
    pub(crate) fn configured(
        dim: usize,
        metric: Metric,
        cfg: &Config,
        budget: u64,
        kernel: Kernel,
    ) -> TailWriter {
        let records = records_wanted(cfg, dim);
        let quant = if records {
            Quant::None
        } else {
            quant_of(cfg, dim, metric, budget)
        };
        let min_coded = if cfg.tail_quant.is_none() && quant == Quant::Sq8 {
            AUTO_CODED_VALUES.div_ceil(dim.max(1))
        } else {
            0
        };
        TailWriter {
            min_coded,
            records,
            ..TailWriter::new(dim, metric, quant, kernel)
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

    /// the bytes that this tail owns: its chunks (an id, a retire mark and `dim` floats per slot, with SQ8 the codes, a scale, two numbers
    /// of the residual and for L2 a norm) and the version of each slot
    pub(crate) fn held_bytes(&self) -> usize {
        let coded = code_bytes(self.dim, self.metric, self.quant);
        self.chunks
            .iter()
            .map(|c| c.cap * (16 + 4 * self.dim + coded) + 4 * c.records.len())
            .sum::<usize>()
            + 8 * self.used
    }

    /// the live rows
    pub(crate) fn live(&self) -> usize {
        self.slot_of.len()
    }

    /// what the estimates count for one row of this list (`row_bytes`)
    pub(crate) fn row_bytes(&self) -> u64 {
        list_row_bytes(self.dim, self.metric, self.quant, self.records)
    }

    pub(crate) fn contains(&self, id: i64) -> bool {
        self.slot_of.contains_key(&id)
    }

    /// the slots written, the retired ones included
    #[cfg(feature = "sqlite")]
    pub(crate) fn slots(&self) -> usize {
        self.used
    }

    /// whether the live slot of `id` holds these floats, bit for bit
    #[cfg(feature = "sqlite")]
    pub(crate) fn holds(&self, id: i64, stored: &[f32]) -> bool {
        self.slot_of.get(&id).is_some_and(|&slot| {
            let (i, start) = locate(slot, self.max);
            let from = (slot - start) * self.dim;
            self.chunks[i].vecs[from..from + self.dim]
                .iter()
                .zip(stored)
                .all(|(a, x)| a.load(Ordering::Relaxed) == x.to_bits())
        })
    }

    /// A new list of the live rows alone, without the retired slots. What a `TailRef` of this list sees stays with it.
    #[cfg(feature = "sqlite")]
    pub(crate) fn compacted(&self) -> TailWriter {
        let mut out = TailWriter::new(self.dim, self.metric, self.quant, self.kernel);
        out.min_coded = self.min_coded;
        out.records = self.records;
        let mut row = vec![0.0f32; self.dim];
        for (&id, &slot) in &self.slot_of {
            let (i, start) = locate(slot, self.max);
            let from = (slot - start) * self.dim;
            for (x, a) in row
                .iter_mut()
                .zip(&self.chunks[i].vecs[from..from + self.dim])
            {
                *x = f32::from_bits(a.load(Ordering::Relaxed));
            }
            out.put(id, &row, 1);
        }
        out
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
                self.records,
            )));
            self.list = Arc::new(self.chunks.clone());
        }
        let chunk = &self.chunks[i];
        let off = slot - start;
        chunk.ids[off].store(id, Ordering::Relaxed);
        // the slot as a slice, so that the loop has no index to compute and check for each float
        for (to, x) in chunk.vecs[off * self.dim..][..self.dim].iter().zip(stored) {
            to.store(x.to_bits(), Ordering::Relaxed);
        }
        if self.quant == Quant::Sq8 {
            let mut codes = vec![0i8; self.dim];
            let scale = encode_sq8(stored, &mut codes, 1);
            let cw = self.dim.div_ceil(4);
            for (word, four) in chunk.codes[off * cw..][..cw].iter().zip(codes.chunks(4)) {
                let mut bytes = [0u8; 4];
                for (byte, &c) in bytes.iter_mut().zip(four) {
                    *byte = c as u8;
                }
                word.store(u32::from_le_bytes(bytes), Ordering::Relaxed);
            }
            chunk.scale[off].store(scale.to_bits(), Ordering::Relaxed);
            let sum = residual_sum(stored, &codes, scale, |r| r);
            let mean = sum / self.dim.max(1) as f64;
            let left = residual_sum(stored, &codes, scale, |r| (r - mean) * (r - mean)).sqrt();
            chunk.lost_sum[off].store((sum as f32).to_bits(), Ordering::Relaxed);
            chunk.lost_norm[off].store((left as f32).to_bits(), Ordering::Relaxed);
            if self.metric == Metric::L2 {
                let nn = (self.kernel.flat_dot)(stored, stored);
                chunk.norm[off].store(nn.to_bits(), Ordering::Relaxed);
            }
        }
        if self.records && slot >= CENTROID_ROWS {
            if slot == CENTROID_ROWS {
                self.one = self.quantizer();
            }
            if let Some(one) = &self.one {
                let chunk = &self.chunks[i];
                let w = record_words(self.dim);
                let mut bytes = vec![0u8; 4 * w];
                one.record_into(
                    stored,
                    &mut Vec::new(),
                    &mut bytes[..record_bytes(self.dim)],
                );
                for (word, four) in chunk.records[off * w..][..w]
                    .iter()
                    .zip(bytes.as_chunks::<4>().0)
                {
                    word.store(u32::from_le_bytes(*four), Ordering::Relaxed);
                }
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

    /// the quantizer of the records: about the mean of the first `CENTROID_ROWS` slots
    fn quantizer(&self) -> Option<Arc<OneBit>> {
        let mut sum = vec![0.0f64; self.dim];
        for slot in 0..CENTROID_ROWS {
            let (c, start) = locate(slot, self.max);
            let words = &self.chunks[c].vecs[(slot - start) * self.dim..][..self.dim];
            for (s, x) in sum.iter_mut().zip(words) {
                *s += f64::from(f32::from_bits(x.load(Ordering::Relaxed)));
            }
        }
        let mean: Vec<f32> = sum
            .iter()
            .map(|s| (s / CENTROID_ROWS as f64) as f32)
            .collect();
        OneBit::detached(self.dim, self.metric, &mean).map(Arc::new)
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
            min_coded: self.min_coded,
            records: self.records,
            one: self.one.clone(),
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
    min_coded: usize,
    /// the list keeps 1-bit records
    records: bool,
    /// the quantizer of the records, when the slots from `CENTROID_ROWS` on have one
    one: Option<Arc<OneBit>>,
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
            min_coded: 0,
            records: false,
            one: None,
            slots: 0,
            rows: 0,
        }
    }

    pub(crate) fn rows(&self) -> usize {
        self.rows
    }

    /// what one row of the list holds, as `TailWriter::row_bytes`
    pub(crate) fn row_bytes(&self, dim: usize, metric: Metric) -> u64 {
        list_row_bytes(dim, metric, self.quant, self.records)
    }

    /// whether a search for `k` hits reads the codes of this tail, and so may miss a row
    pub(crate) fn coded(&self, k: usize) -> bool {
        let codes = self.quant == Quant::Sq8 && self.rows >= self.min_coded;
        (codes || self.one.is_some()) && RERANK.saturating_mul(k.min(self.slots)) < self.rows
    }

    /// The top `k` of the slots that were live at version `scan.at`, best first (`FlatIndex.searchAt`). `query` is in stored form (normalized
    /// for cosine). When `coded(k)`, the scan reads the codes and
    /// every row that may be among the best is then scored in fp32 (the module text), so the scores that come back are exact; otherwise it
    /// scans fp32 and equals brute force.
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
        // codes first, where they pay and can tell the rows apart; else the fp32 scan below
        if self.coded(k) {
            // every row gets an interval that its score lies in (module text); `floor` keeps the k best lower ends
            let mut floor = TopK::new(want);
            let mut kept: Vec<Candidate> = Vec::new();
            match self.scan(scan, query, &mut floor, Some(&mut kept), poll) {
                Scanned::Done => return self.rescore(scan, query, floor, kept, poll),
                Scanned::Stopped => return Vec::new(), // the caller sees the stop in the scratch
                Scanned::Undecided => {}
            }
        }
        let mut top = TopK::new(want);
        if self.scan(scan, query, &mut top, None, poll) == Scanned::Stopped {
            return Vec::new();
        }
        top.drain_sorted()
    }

    /// the end of a coded scan: the fp32 top k of the slots of `kept` that `floor` still leaves among the best
    fn rescore(
        &self,
        scan: &Scan<'_>,
        query: &[f32],
        floor: TopK,
        mut kept: Vec<Candidate>,
        poll: &mut crate::graph::Scratch,
    ) -> Vec<Hit> {
        // a row whose upper end is below k lower ends is not among the k best; every other one is scored in fp32
        let least = floor.least().unwrap_or(f32::NEG_INFINITY);
        kept.retain(|&(upper, ..)| upper >= least);
        let mut top = TopK::new(floor.cap);
        let mut bufs: [Vec<f32>; 4] = Default::default();
        let at = |slot: usize| {
            let (c, start) = locate(slot, self.max);
            (&self.chunks[c], slot - start)
        };
        // with records the intervals are wide and statistical: first the rows of the best upper ends, which stay in `top` whatever their
        // intervals said, then of the other rows those that can still beat the k-th of them
        let first = (2 * floor.cap).min(kept.len());
        if self.one.is_some() && first < kept.len() {
            kept.select_nth_unstable_by(first, |a, b| b.0.total_cmp(&a.0));
            for group in kept[..first].chunks(4) {
                if poll.poll_before(scan.context, group.len()) {
                    return Vec::new();
                }
                for &(_, slot, id) in group {
                    let (chunk, off) = at(slot);
                    let row = chunk.row(off, scan.dim, &mut bufs[0]);
                    top.offer(scan.exact(query, row), id, slot);
                }
            }
            let kth = top.least().unwrap_or(f32::NEG_INFINITY);
            let mut rest = kept.split_off(first);
            rest.retain(|&(upper, ..)| upper >= kth);
            rest.sort_unstable_by_key(|c| c.1); // slot order: the order of the rows in memory
            kept = rest;
        }
        for group in kept.chunks(4) {
            if poll.poll_before(scan.context, group.len()) {
                return Vec::new();
            }
            if let [a, b, c, d] = group {
                let [w, x, y, z] = &mut bufs;
                let rows = [(a, w), (b, x), (c, y), (d, z)].map(|(&(_, slot, _), buf)| {
                    let (chunk, off) = at(slot);
                    chunk.row(off, scan.dim, buf)
                });
                for (&(_, slot, id), score) in group.iter().zip(scan.exact4(query, rows)) {
                    top.offer(score, id, slot);
                }
            } else {
                for &(_, slot, id) in group {
                    let (chunk, off) = at(slot);
                    let row = chunk.row(off, scan.dim, &mut bufs[0]);
                    top.offer(scan.exact(query, row), id, slot);
                }
            }
        }
        top.drain_sorted()
    }

    /// Offers every slot that this version can see and the filter allows to `top`, scored in fp32. With `kept` it scores on the codes: `top`
    /// gets the lower end of each slot's interval, and `kept` every slot whose upper end reached the k-th of them when it came.
    fn scan(
        &self,
        scan: &Scan<'_>,
        query: &[f32],
        top: &mut TopK,
        mut kept: Option<&mut Vec<Candidate>>,
        poll: &mut crate::graph::Scratch,
    ) -> Scanned {
        let Scan {
            kernel,
            filter,
            at,
            context,
            ..
        } = *scan;
        let qn2 = if kept.is_some() {
            (kernel.flat_dot)(query, query)
        } else {
            0.0
        };
        let one = match &self.one {
            Some(one) if kept.is_some() => Some((&**one, RabitqQuery::new(&one.rq, query))),
            _ => None,
        };
        let bound = if kept.is_some() && one.is_none() {
            CodedQuery::new(query, qn2, scan.metric)
        } else {
            CodedQuery::default()
        };
        // the rows that this scan has scored: the ones that pass the filter among those that the version sees
        let mut offered = 0usize;
        // the kept rows from which the codes are judged; after a judgement twice what it left, so that the drops cost as much as the keeps
        let mut judge_from = GIVE_UP_FROM;
        // the slots wait here until four of them can be scored in one pass of a four-row kernel (issue #722): the offers keep slot order.
        // The buffers are used by the builds that cannot read a slot where it lies (loom, shuttle, and for codes a big-endian target)
        let mut rows: [Vec<f32>; 4] = Default::default();
        let mut codes: [Vec<i8>; 4] = Default::default();
        let mut waiting: Vec<(usize, i64)> = Vec::with_capacity(4);
        for chunk in self.chunks.iter() {
            if chunk.start >= self.slots {
                break;
            }
            let lim = chunk.cap.min(self.slots - chunk.start);
            for off in 0..lim {
                // counted by the word of 64 slots, as `FlatIndex.scan` of Java does: the slots of the word that this version can see
                if off % 64 == 0 {
                    match kept.as_deref_mut() {
                        Some(kept) => match &one {
                            Some((one, q)) => {
                                scan.offer_recorded(query, one, q, chunk, &mut waiting, top, kept)
                            }
                            None => scan.offer_coded(
                                query,
                                bound,
                                chunk,
                                &mut waiting,
                                &mut codes,
                                top,
                                kept,
                            ),
                        },
                        None => scan.offer_waiting(query, chunk, &mut waiting, &mut rows, top),
                    }
                    let visible = (off..lim.min(off + 64))
                        .filter(|&o| {
                            let retired = chunk.retired[o].load(Ordering::Acquire);
                            retired == 0 || retired > at
                        })
                        .count();
                    if poll.poll_before(context, visible) {
                        return Scanned::Stopped;
                    }
                    if let Some(kept) = kept.as_deref_mut()
                        && one.is_none()
                        && kept.len() >= judge_from
                        && offered >= GIVE_UP_HITS.saturating_mul(top.cap)
                        && 2 * kept.len() > offered
                    {
                        // as `rescore` does at the end: `top` only rises, so these rows cannot be among the best
                        let least = top.least().unwrap_or(f32::NEG_INFINITY);
                        kept.retain(|&(upper, ..)| upper >= least);
                        if kept.len() >= GIVE_UP_FROM && 2 * kept.len() > offered {
                            return Scanned::Undecided;
                        }
                        judge_from = GIVE_UP_FROM.max(2 * kept.len());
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
                waiting.push((off, id));
                offered += 1;
                if waiting.len() == 4 {
                    match kept.as_deref_mut() {
                        Some(kept) => match &one {
                            Some((one, q)) => {
                                scan.offer_recorded(query, one, q, chunk, &mut waiting, top, kept)
                            }
                            None => scan.offer_coded(
                                query,
                                bound,
                                chunk,
                                &mut waiting,
                                &mut codes,
                                top,
                                kept,
                            ),
                        },
                        None => scan.offer_waiting(query, chunk, &mut waiting, &mut rows, top),
                    }
                }
            }
            match kept.as_deref_mut() {
                Some(kept) => match &one {
                    Some((one, q)) => {
                        scan.offer_recorded(query, one, q, chunk, &mut waiting, top, kept)
                    }
                    None => {
                        scan.offer_coded(query, bound, chunk, &mut waiting, &mut codes, top, kept)
                    }
                },
                None => scan.offer_waiting(query, chunk, &mut waiting, &mut rows, top),
            }
        }
        Scanned::Done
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

impl Chunk {
    /// The SQ8 codes of a slot, where they lie: `dim` bytes of its `dim.div_ceil(4)` words.
    ///
    /// # Safety
    ///
    /// As `in_place`: the slot must be written and published to the caller.
    #[cfg(all(not(any(loom, shuttle)), target_endian = "little"))]
    unsafe fn codes_in_place(&self, off: usize, dim: usize) -> &[i8] {
        let cw = dim.div_ceil(4);
        let words = &self.codes[off * cw..(off + 1) * cw];
        // SAFETY: `AtomicU32` has the layout of `u32`, `4 * cw >= dim` bytes of the slice are read and `i8` has alignment 1. On a
        // little-endian target byte `j % 4` of word `j / 4` is the code of dimension `j`, as `put` packs it. By the contract of this function
        // nothing writes these words while the slice lives.
        unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<i8>(), dim) }
    }

    /// the codes of a slot that the caller's view holds; `_buf` is for the builds that copy
    #[cfg(all(not(any(loom, shuttle)), target_endian = "little"))]
    fn codes<'a>(&'a self, off: usize, dim: usize, _buf: &'a mut Vec<i8>) -> &'a [i8] {
        // SAFETY: every caller reads slots below the count of the view that it searches
        unsafe { self.codes_in_place(off, dim) }
    }

    /// as above, copied into `buf`
    #[cfg(any(loom, shuttle, target_endian = "big"))]
    fn codes<'a>(&'a self, off: usize, dim: usize, buf: &'a mut Vec<i8>) -> &'a [i8] {
        let cw = dim.div_ceil(4);
        buf.clear();
        buf.extend((0..dim).map(|j| {
            let word = self.codes[off * cw + j / 4].load(Ordering::Relaxed);
            (word >> (8 * (j % 4))) as u8 as i8
        }));
        buf
    }
}

impl Chunk {
    /// The record of a slot that the caller's view holds, where it lies (as `codes_in_place`).
    #[cfg(all(not(any(loom, shuttle)), target_endian = "little"))]
    fn record<'a>(&'a self, off: usize, dim: usize, _buf: &'a mut Vec<u8>) -> &'a [u8] {
        let w = record_words(dim);
        let words = &self.records[off * w..(off + 1) * w];
        // SAFETY: `AtomicU32` has the layout of `u32`, `4 * w >= record_bytes(dim)` bytes of the slice are read, and every caller reads
        // slots below the count of its view, which are written once and before the view was published
        unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), record_bytes(dim)) }
    }

    /// as above, copied into `buf`
    #[cfg(any(loom, shuttle, target_endian = "big"))]
    fn record<'a>(&'a self, off: usize, dim: usize, buf: &'a mut Vec<u8>) -> &'a [u8] {
        let w = record_words(dim);
        buf.clear();
        buf.extend(
            self.records[off * w..(off + 1) * w]
                .iter()
                .flat_map(|x| x.load(Ordering::Relaxed).to_le_bytes()),
        );
        buf.truncate(record_bytes(dim));
        buf
    }
}

impl Scan<'_> {
    /// `offer_coded` for a list with 1-bit records: the interval of a slot is its estimate and `RECORD_BOUND` times its error. A slot
    /// without a record (the first `CENTROID_ROWS`) is scored in fp32.
    #[allow(clippy::too_many_arguments)]
    fn offer_recorded(
        &self,
        query: &[f32],
        one: &OneBit,
        q: &RabitqQuery,
        chunk: &Chunk,
        waiting: &mut Vec<(usize, i64)>,
        top: &mut TopK,
        kept: &mut Vec<Candidate>,
    ) {
        if waiting.is_empty() {
            return;
        }
        let mut keep = |top: &mut TopK, slot: usize, id: i64, low: f32, high: f32| {
            if top.least().is_none_or(|least| high >= least) {
                kept.push((high, slot, id));
                top.offer(low, id, slot);
            }
        };
        let recorded = |off: usize| chunk.start + off >= CENTROID_ROWS;
        let last = waiting[waiting.len() - 1].0;
        let mut bufs: [Vec<u8>; 4] = Default::default();
        if recorded(waiting[0].0) {
            // fewer than four: the last one again
            let [a, b, c, d] = &mut bufs;
            let at = |i: usize| waiting.get(i).map_or(last, |w| w.0);
            let estimates = one.estimate4_of(
                q,
                [
                    chunk.record(at(0), self.dim, a),
                    chunk.record(at(1), self.dim, b),
                    chunk.record(at(2), self.dim, c),
                    chunk.record(at(3), self.dim, d),
                ],
            );
            for (&(off, id), (distance, error)) in waiting.iter().zip(estimates) {
                let score = if self.metric == Metric::Cosine {
                    1.0 - distance
                } else {
                    -distance
                };
                // and the rounding of the fp32 sums, as `keep` allows for it
                let half = RECORD_BOUND * error + 16.0 * f32::EPSILON * score.abs().max(1.0);
                let (mut low, mut high) = (score - half, score + half);
                if !(low.is_finite() && high.is_finite()) {
                    (low, high) = (f32::NEG_INFINITY, f32::INFINITY);
                }
                keep(top, chunk.start + off, id, low, high);
            }
        } else {
            let mut buf = Vec::new();
            for &(off, id) in waiting.iter() {
                let score = self.exact(query, chunk.row(off, self.dim, &mut buf));
                keep(top, chunk.start + off, id, score, score);
            }
        }
        waiting.clear();
    }

    /// `offer_waiting` for a scan on the codes (`TailRef::scan` with `kept`); `bound` is what it needs of the query
    #[allow(clippy::too_many_arguments)]
    fn offer_coded(
        &self,
        query: &[f32],
        bound: CodedQuery,
        chunk: &Chunk,
        waiting: &mut Vec<(usize, i64)>,
        codes: &mut [Vec<i8>; 4],
        top: &mut TopK,
        kept: &mut Vec<Candidate>,
    ) {
        if waiting.len() == 4 {
            let [a, b, c, d] = codes;
            let dots = (self.kernel.dot_q8_4)(
                query,
                [
                    chunk.codes(waiting[0].0, self.dim, a),
                    chunk.codes(waiting[1].0, self.dim, b),
                    chunk.codes(waiting[2].0, self.dim, c),
                    chunk.codes(waiting[3].0, self.dim, d),
                ],
            );
            for (&(off, id), dot) in waiting.iter().zip(dots) {
                self.keep(chunk, (off, id), bound, dot, top, kept);
            }
        } else {
            for &(off, id) in waiting.iter() {
                let dot = (self.kernel.dot_q8)(query, chunk.codes(off, self.dim, &mut codes[0]));
                self.keep(chunk, (off, id), bound, dot, top, kept);
            }
        }
        waiting.clear();
    }

    /// the interval of a slot's score from the dot of the query with its codes, and what the scan keeps of it
    fn keep(
        &self,
        chunk: &Chunk,
        (off, id): (usize, i64),
        query: CodedQuery,
        dot: f32,
        top: &mut TopK,
        kept: &mut Vec<Candidate>,
    ) {
        let scale = f32::from_bits(chunk.scale[off].load(Ordering::Relaxed));
        let lost_sum = f32::from_bits(chunk.lost_sum[off].load(Ordering::Relaxed));
        let lost_norm = f32::from_bits(chunk.lost_norm[off].load(Ordering::Relaxed));
        let a = dot * scale + query.mean * lost_sum;
        let (estimate, size) = if self.metric == Metric::L2 {
            let nn = f32::from_bits(chunk.norm[off].load(Ordering::Relaxed));
            (-((query.norm2 - 2.0 * a) + nn), query.norm2 + nn)
        } else {
            (a, a.abs())
        };
        // and the rounding of the fp32 sums, which is all that is left where the residual or the query has no spread
        let half = query.spread * lost_norm + 16.0 * f32::EPSILON * size;
        let slot = chunk.start + off;
        let (mut low, mut high) = (estimate - half, estimate + half);
        // a norm that overflows fp32 gives no interval: such a row is kept and scored in fp32
        if !(low.is_finite() && high.is_finite()) {
            (low, high) = (f32::NEG_INFINITY, f32::INFINITY);
        }
        // the k-th lower end only rises, so a slot below it now stays below
        if top.least().is_none_or(|least| high >= least) {
            kept.push((high, slot, id));
            top.offer(low, id, slot);
        }
    }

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

/// the bytes that the codes of one row take in a list of `quant`: the codes, the scale, the two numbers of the residual, and for L2 the norm
pub(crate) fn code_bytes(dim: usize, metric: Metric, quant: Quant) -> usize {
    if quant == Quant::Sq8 {
        4 * dim.div_ceil(4) + 12 + if metric == Metric::L2 { 4 } else { 0 }
    } else {
        0
    }
}

/// `row_bytes` of a list, with its 1-bit record when it keeps one.
pub(crate) fn list_row_bytes(dim: usize, metric: Metric, quant: Quant, records: bool) -> u64 {
    let record = if records { 4 * record_words(dim) } else { 0 };
    row_bytes(dim, metric, quant) + record as u64
}

/// What one row of a list of `quant` holds: 4 * dim + 64 bytes, and its codes. Every estimate of a list uses this.
pub(crate) fn row_bytes(dim: usize, metric: Metric, quant: Quant) -> u64 {
    4 * dim as u64 + 64 + code_bytes(dim, metric, quant) as u64
}

/// The rows at which a list whose rows take `row_bytes` is sealed: `limit`, or less when the memory budget is small, about an eighth of it
/// for the list. `u64::MAX` is no budget.
pub(crate) fn seal_limit(limit: usize, budget: u64, row_bytes: u64) -> usize {
    if budget == u64::MAX {
        return limit;
    }
    let by_budget = (budget / 8 / row_bytes).min(limit as u64) as usize;
    by_budget.max(MIN_TAIL.min(limit))
}

/// The quantization of a new list of an index of `dim` dimensions with `cfg` under `budget`: the one place that decides it. An unset
/// `tailQuant` codes the list of an index with `graph.sq8` if the list, with its codes, reaches the size from which they are read (module
/// text).
pub(crate) fn quant_of(cfg: &Config, dim: usize, metric: Metric, budget: u64) -> Quant {
    cfg.tail_quant.unwrap_or_else(|| {
        let coded = row_bytes(dim, metric, Quant::Sq8);
        let reached =
            seal_limit(cfg.tail_limit as usize, budget, coded).max(cfg.small_limit as usize);
        if cfg.graph.sq8 && reached >= AUTO_CODED_VALUES.div_ceil(dim.max(1)) {
            Quant::Sq8
        } else {
            Quant::None
        }
    })
}

/// what a coded scan needs of the query
#[derive(Clone, Copy, Default)]
struct CodedQuery {
    /// `|q|^2`
    norm2: f32,
    /// the mean of the components
    mean: f32,
    /// times the `lost_norm` of a row, half the width of its interval: `|q - mean q|`, twice that for a squared distance
    spread: f32,
}

impl CodedQuery {
    fn new(query: &[f32], norm2: f32, metric: Metric) -> CodedQuery {
        let dim = query.len().max(1) as f64;
        let mean = query.iter().map(|&x| f64::from(x)).sum::<f64>() / dim;
        let left = query
            .iter()
            .map(|&x| (f64::from(x) - mean) * (f64::from(x) - mean))
            .sum::<f64>()
            .sqrt();
        // a squared distance has twice the error of `q.x`
        let twice = if metric == Metric::L2 { 2.0 } else { 1.0 };
        CodedQuery {
            norm2,
            mean: mean as f32,
            spread: (twice * left) as f32,
        }
    }
}

/// a slot that a coded scan keeps: the upper end of its score's interval, the slot, and the id
type Candidate = (f32, usize, i64);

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

    /// the worst score that is kept, once `cap` entries are
    fn least(&self) -> Option<f32> {
        (self.s.len() == self.cap).then(|| self.s[0])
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

    /// issue #722: rows that differ by little against their length. Their codes cannot order them, and a fixed number of candidates lost
    /// most of the best ones; every row whose interval reaches the k-th best is scored in fp32, so the hits are those of the fp32 scan.
    #[test]
    fn a_coded_tail_answers_as_fp32_for_rows_that_differ_by_little() {
        let (rows, queries): (i64, i64) = if cfg!(miri) { (60, 1) } else { (2_000, 20) };
        let dim = 32;
        let near = |id: i64, centres: i64| -> Vec<f32> {
            let centre = row(id % centres, dim);
            let small = row(100 + id, dim);
            (0..dim)
                .map(|j| 4.0 + centre[j] + 0.002 * small[j])
                .collect()
        };
        // four groups, where the codes leave a quarter of the rows to fp32, and one group, where they give up
        for (centres, metric) in [4, 1]
            .into_iter()
            .flat_map(|c| [Metric::L2, Metric::Cosine, Metric::Dot].map(|m| (c, m)))
        {
            let kernel = Kernel::of(SumOrder::jvm_default());
            let [coded, plain] = [Quant::Sq8, Quant::None].map(|quant| {
                let mut w = TailWriter::new(dim, metric, quant, kernel);
                for id in 0..rows {
                    let v = crate::view::stored_form(&kernel, metric, &near(id, centres));
                    w.put(id, &v, id as u64 + 1);
                }
                w.snapshot()
            });
            assert!(coded.coded(5) && !plain.coded(5));
            let scan = scan_of(&kernel, metric, dim, rows as u64);
            let mut s = crate::graph::Scratch::new();
            for qi in 0..queries {
                let q = crate::view::stored_form(&kernel, metric, &near(10_000 + qi, centres));
                for k in [1, 5] {
                    assert_eq!(
                        coded.search(&scan, &q, k, &mut s),
                        plain.search(&scan, &q, k, &mut s),
                        "{centres} {metric:?} query {qi} k {k}"
                    );
                }
            }
        }
    }

    /// The rounding errors of a code need not cancel: when one large component sets the scale and the others are all 0.4 of a step, every
    /// error has the same sign, and row A, the best by 207 steps, looked 100 steps behind row C. In the last case the errors alternate and
    /// the query alternates with them, which an interval narrower than the bound of Cauchy and Schwarz drops
    #[test]
    #[cfg_attr(
        miri,
        ignore = "millions of interpreted floats; it reads no slot that other tests do not"
    )]
    fn a_row_whose_rounding_errors_share_a_sign_is_found() {
        let dim = 768;
        let step = 1.0f32 / 127.0;
        let large = |rest: &dyn Fn(usize) -> f32| -> Vec<f32> {
            (0..dim)
                .map(|j| if j == 0 { 1.0 } else { rest(j) })
                .collect()
        };
        let c = large(&|j| if j <= 100 { step } else { 0.0 });
        let filler = large(&|_| 0.0);
        let flat = large(&|_| 0.4 * step);
        let wavy = large(&|j| if j % 2 == 0 { 0.4 } else { -0.4 } * step);
        // a query of equal values, one that is positive but not constant, and one along the residual of its row
        let cases = [
            (vec![1.0f32; dim], &flat),
            (
                (0..dim).map(|j| 1.0 + 0.5 * (j % 3) as f32).collect(),
                &flat,
            ),
            (large(&|j| if j % 2 == 0 { 2.0 } else { 0.0 }), &wavy),
        ];
        for (case, (q, a)) in cases.iter().enumerate() {
            for metric in [Metric::Dot, Metric::L2, Metric::Cosine] {
                let kernel = Kernel::of(SumOrder::Scalar);
                let mut w = TailWriter::new(dim, metric, Quant::Sq8, kernel);
                for id in 0..40 {
                    let v = match id {
                        7 => &c,
                        23 => *a,
                        _ => &filler,
                    };
                    let v = crate::view::stored_form(&kernel, metric, v);
                    w.put(id, &v, id as u64 + 1);
                }
                let snap = w.snapshot();
                assert!(snap.coded(1));
                let q = crate::view::stored_form(&kernel, metric, q);
                let scan = scan_of(&kernel, metric, dim, 40);
                let hits = snap.search(&scan, &q, 1, &mut crate::graph::Scratch::new());
                assert_eq!(hits[0].id, 23, "case {case} {metric:?}");
            }
        }
    }

    /// the lanes and the rest add up to the plain sum, at lengths around a multiple of eight
    #[test]
    fn the_residual_sum_takes_every_component_once() {
        for dim in [1, 7, 8, 9, 16, 29] {
            // the residual of component `j` is `j + 1`: every value is exact
            let x: Vec<f32> = (0..dim).map(|j| (j + 1) as f32 + 0.5).collect();
            let sum = residual_sum(&x, &vec![1i8; dim], 0.5, |r| r);
            assert_eq!(sum, (dim * (dim + 1) / 2) as f64, "{dim}");
        }
    }

    /// issue #722: an unset `tailQuant` codes the list of an index with `graph.sq8`, and reads the codes from a size on
    #[test]
    #[cfg_attr(miri, ignore = "millions of atomics; it reads no slot")]
    fn an_unset_tail_quant_follows_the_index() {
        let dim = 4096; // codes are read from 256 rows on
        let from = AUTO_CODED_VALUES.div_ceil(dim);
        let kernel = Kernel::of(SumOrder::jvm_default());
        let cases = [
            (false, None, Quant::None, false, false),
            // research arm: 1-bit records take the place of the codes, and are read from 65 rows on
            (true, None, Quant::None, true, true),
            (true, Some(Quant::None), Quant::None, false, false),
            (false, Some(Quant::Sq8), Quant::Sq8, true, true),
        ];
        for (sq8, set, quant, short, long) in cases {
            let mut cfg = Config::defaults();
            cfg.graph.sq8 = sq8;
            cfg.tail_quant = set;
            let mut w = TailWriter::configured(dim, Metric::Dot, &cfg, u64::MAX, kernel);
            assert_eq!(w.quant, quant);
            let v = row(1, dim);
            for id in 0..from as i64 {
                if id == from as i64 - 1 {
                    assert_eq!(w.snapshot().coded(5), short, "{sq8} {set:?}");
                }
                w.put(id, &v, id as u64 + 1);
            }
            assert_eq!(w.snapshot().coded(5), long, "{sq8} {set:?}");
        }
        // 128 dimensions would read codes from 8,192 rows on, past the size that the list reaches: no codes are kept
        let mut cfg = Config::defaults();
        cfg.graph.sq8 = true;
        let of = |cfg: &Config, dim, budget| quant_of(cfg, dim, Metric::Dot, budget);
        assert_eq!(of(&cfg, 128, u64::MAX), Quant::None);
        assert_eq!(of(&cfg, 768, u64::MAX), Quant::Sq8);
        cfg.tail_limit = 10_000;
        assert_eq!(of(&cfg, 128, u64::MAX), Quant::Sq8);
        // a budget that seals the list below that size, and `smallLimit`, below which no seal is due
        assert_eq!(of(&cfg, 768, 16 << 20), Quant::None);
        cfg.small_limit = 1366;
        assert_eq!(of(&cfg, 768, 16 << 20), Quant::Sq8);
        cfg.tail_limit = 1000;
        assert_eq!(of(&cfg, 768, u64::MAX), Quant::Sq8);
        cfg.small_limit = 1365;
        assert_eq!(of(&cfg, 768, u64::MAX), Quant::None);
    }

    /// whether a coded scan of `n` rows gives the codes up
    #[cfg(not(any(loom, shuttle, miri)))]
    fn gives_up(
        n: i64,
        k: usize,
        filter: Option<&dyn IdFilter>,
        vector: &dyn Fn(i64) -> Vec<f32>,
        query: &[f32],
    ) -> bool {
        let dim = query.len();
        let kernel = Kernel::of(SumOrder::Scalar);
        let mut w = TailWriter::new(dim, Metric::Dot, Quant::Sq8, kernel);
        for id in 0..n {
            w.put(id, &vector(id), id as u64 + 1);
        }
        let mut scan = scan_of(&kernel, Metric::Dot, dim, n as u64);
        scan.filter = filter;
        let mut top = TopK::new(k);
        let mut kept = Vec::new();
        let poll = &mut crate::graph::Scratch::new();
        w.snapshot()
            .scan(&scan, query, &mut top, Some(&mut kept), poll)
            == Scanned::Undecided
    }

    /// The share of the rows that a coded scan keeps is of the rows that it scores, not of the slots that it passes: a filter that leaves
    /// 40 % of near-equal rows never reached half of the slots
    #[cfg(not(any(loom, shuttle, miri)))]
    #[test]
    fn a_coded_scan_gives_up_under_a_filter_too() {
        struct TwoOfFive;
        impl IdFilter for TwoOfFive {
            fn allows(&self, id: i64) -> bool {
                id % 5 < 2
            }
        }
        let dim = 32;
        let near = |id: i64| -> Vec<f32> {
            let small = row(100 + id, dim);
            (0..dim).map(|j| 4.0 + 0.0001 * small[j]).collect()
        };
        let q = row(7, dim);
        assert!(gives_up(4_000, 5, None, &near, &q));
        assert!(gives_up(4_000, 5, Some(&TwoOfFive), &near, &q));
    }

    /// With many hits a scan keeps all of its first rows: it is not judged before it has scored several times as many
    #[cfg(not(any(loom, shuttle, miri)))]
    #[test]
    fn a_coded_scan_for_many_hits_does_not_give_up_on_rows_that_differ() {
        let dim = 32;
        let far = |id: i64| -> Vec<f32> { row(id, dim) };
        assert!(!gives_up(6_000, 300, None, &far, &row(10_007, dim)));
    }

    /// Rows written in order of rising similarity to the query: each passes the k-th lower end when it comes, and few of them still do at the
    /// end. The scan prunes what it keeps before it judges the codes, so it does not give them up, and its hits are those of fp32
    #[cfg(not(any(loom, shuttle, miri)))]
    #[test]
    fn a_coded_scan_of_rows_in_rising_order_keeps_the_codes() {
        let (dim, n) = (32, 4_000i64);
        let rising = |id: i64| -> Vec<f32> {
            let small = row(100 + id, dim);
            let mut v: Vec<f32> = (0..dim).map(|j| 0.001 * small[j]).collect();
            v[0] = id as f32 / n as f32;
            v[1] = 1.0;
            v
        };
        let mut q = vec![0.0f32; dim];
        q[0] = 1.0;
        for k in [1, 5, 40] {
            assert!(!gives_up(n, k, None, &rising, &q), "k {k}");
        }
        let kernel = Kernel::of(SumOrder::Scalar);
        let [coded, plain] = [Quant::Sq8, Quant::None].map(|quant| {
            let mut w = TailWriter::new(dim, Metric::Dot, quant, kernel);
            for id in 0..n {
                w.put(id, &rising(id), id as u64 + 1);
            }
            w.snapshot()
        });
        let scan = scan_of(&kernel, Metric::Dot, dim, n as u64);
        let mut s = crate::graph::Scratch::new();
        for k in [1, 5, 40] {
            assert_eq!(
                coded.search(&scan, &q, k, &mut s),
                plain.search(&scan, &q, k, &mut s),
                "k {k}"
            );
        }
    }

    #[test]
    fn a_norm_that_overflows_leaves_the_rows_to_fp32() {
        let dim = 8;
        let v = vec![1e20f32; dim];
        let kernel = Kernel::of(SumOrder::Scalar);
        let mut w = TailWriter::new(dim, Metric::L2, Quant::Sq8, kernel);
        for id in 0..20 {
            w.put(id, &v, id as u64 + 1);
        }
        let scan = scan_of(&kernel, Metric::L2, dim, 20);
        let hits = w
            .snapshot()
            .search(&scan, &v, 3, &mut crate::graph::Scratch::new());
        assert_eq!(hits.iter().map(|h| h.id).collect::<Vec<_>>(), [0, 1, 2]);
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
