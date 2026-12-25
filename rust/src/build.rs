//! The graph build: rows go in one after another and come out as the arrays of a segment (`docs/GRAPH-BUILD.md`).
//!
//! This is the sequential build of the Java `GraphIndex` as the specification states it: the level of a row from the seed and the number of the
//! row, the beam search of the insert, the neighbor selection with the alpha prune, the reverse links with their prune, the repair of a row
//! that no list leads to. Every choice that the specification leaves to the order of events is made as the Java build made it, down to the order
//! of equal keys in the heap, so that one thread gives the graph that it gave with `buildThreads` 1, bit for bit. (With more threads, as
//! `add_many` uses above 256 rows when `build_threads` is above 1, the graph depends on thread scheduling and no build can
//! reproduce it, only its recall: `docs/CONFORMANCE.md`.)

use crate::config::{BuildPrecision, GraphParams};
use crate::error::Error;
use crate::graph::Heap;
use crate::kernel::Kernel;
use crate::links::{Links, MOST_SLOTS, Node};
use crate::mapped::{HalfWords, Vectors};
use crate::quantkernel::QuantKernel;
use crate::rows::{CHUNK_ROWS, Rows};
use crate::segment::{Metric, Segment, Sq8, f16_to_f32, f32_to_f16};
use crate::sq8mean::{MeanSum, mean_of, quantize_about};
use crate::writer::StoredVectors;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError, RwLockReadGuard, RwLockWriteGuard};

#[cfg(test)]
#[path = "sq8mean_tests.rs"]
mod sq8mean_tests;

/// the highest layer of a row
const MAX_LEVEL: usize = 15;

/// the layer 0 beam of an insert that starts from the row's old neighbors (`Warm`) is this many fifths of `efConstruction`: 120 at the
/// default of 200
const WARM_FIFTHS: usize = 3;
/// the fewest old neighbors that must be in the graph for the smaller beam; with fewer the insert takes the whole `efConstruction`
const WARM_MIN: usize = 4;

/// What a merge by insertion knows of the rows that it adds: the neighbors that each had in the graph of its own segment, as ordinals of this
/// builder. The layer 0 walk of such a row starts from them too, with a smaller beam: they lie near the row already.
struct Warm {
    /// the ordinal of the first row that has a list
    from: usize,
    off: Vec<usize>,
    rows: Vec<u32>,
}

/// What a build returns: the arrays of a segment, rows in the order in which they were added.
pub(crate) struct Built {
    pub(crate) ids: Vec<i64>,
    pub(crate) vectors: Vec<f32>,
    /// the fp16 copy that a build on fp16 rows (`add_many_half`) read, which holds the rows when `vectors` is empty (the measurement of
    /// `effort.rs` reads it); empty for every other build
    pub(crate) half: HalfWords,
    pub(crate) level: Vec<u8>,
    pub(crate) off0: Vec<u32>,
    pub(crate) edges0: Vec<u32>,
    pub(crate) up_idx: Vec<i32>,
    pub(crate) up_off: Vec<u32>,
    pub(crate) up_edges: Vec<u32>,
    pub(crate) sq8: Option<Sq8>,
    pub(crate) entry_row: usize,
    pub(crate) max_level: usize,
    /// set by a caller that wants the segment to have 1-bit records (issue #803); `finish` leaves it empty
    pub(crate) one_bit: Option<crate::rabitq::records::OneBitPlan>,
}

/// The pace of one range of inserts: when it began and how many rows it has inserted (`TieredIndex::batch_done` caps the rate by them).
pub(crate) struct Pace {
    pub(crate) started: std::time::Instant,
    pub(crate) inserted: u64,
}

impl Pace {
    pub(crate) fn new() -> Pace {
        Pace {
            started: std::time::Instant::now(),
            inserted: 0,
        }
    }
}

/// The rows of a build that holds no fp32 row (issue #642): the fp16 copy of each row's graph form and its SQ8 codes, made as the rows come in.
/// With `codes_only` (`graph.sq8Only`, issue #784) no fp16 copy is kept: the codes are all that a row holds.
/// With `centered` (`graph.sq8Centered`, issue #779) the codes are about the mean of all the rows, which is known only when the last one is in:
/// until then there is a 16-bit copy alone, and `code_about_mean` makes the codes from it in one pass. That copy is the fp16 one where the
/// index keeps it, and for `codes_only` 65,536 levels over the range of each row (`levels16`), which holds any finite value: fp16 does not.
#[derive(Default)]
pub(crate) struct Packed {
    half: Vec<u16>,
    /// the lowest value and the step of each row of `half`, when it holds levels and not fp16 (`codes_only` and `centered`)
    span: Vec<(f32, f32)>,
    codes: Vec<i8>,
    base: Vec<f32>,
    delta: Vec<f32>,
    norm: Vec<f32>,
    centered: bool,
    codes_only: bool,
}

impl Packed {
    pub(crate) fn new(centered: bool, codes_only: bool) -> Packed {
        Packed {
            centered,
            codes_only,
            ..Packed::default()
        }
    }

    /// the number of rows: there are fp16 rows, codes, or both
    fn rows(&self, dim: usize) -> usize {
        self.half.len().max(self.codes.len()) / dim
    }

    /// Sets row `at` from its fp32 graph form: a new row when `at` is the number of rows, else the newer vector of a row that is there.
    pub(crate) fn put(&mut self, at: usize, row: &[f32]) {
        let dim = row.len();
        // the fp16 copy: the segment's own, or what centered codes are made from once the mean is known
        let keeps_half = self.centered || !self.codes_only;
        if at == self.rows(dim) {
            if keeps_half {
                self.half.resize((at + 1) * dim, 0);
                if self.codes_only {
                    self.span.push((0.0, 0.0));
                }
            }
            if !self.centered {
                self.codes.resize((at + 1) * dim, 0);
                self.base.push(0.0);
                self.delta.push(0.0);
                self.norm.push(0.0);
            }
        }
        if keeps_half {
            let half = &mut self.half[at * dim..(at + 1) * dim];
            if self.codes_only {
                self.span[at] = levels16(row, half);
            } else {
                for (h, &x) in half.iter_mut().zip(row) {
                    *h = f32_to_f16(x);
                }
            }
        }
        if !self.centered {
            (self.base[at], self.delta[at], self.norm[at]) =
                quantize(row, &mut self.codes[at * dim..(at + 1) * dim]);
        }
    }

    /// Makes the codes of a `centered` set of rows, about the mean of its fp16 rows, and returns that mean. The sum is taken here and not as the
    /// rows come in: a row that was replaced is in it once, with its last vector, and a set that `into_parts` cut off has the mean of its own rows.
    fn code_about_mean(&mut self, dim: usize, metric: Metric) -> Vec<f32> {
        let mut row = vec![0.0f32; dim];
        let widen = |row: &mut [f32], half: &[u16], span: Option<&(f32, f32)>| {
            let values = row.iter_mut().zip(half);
            match span {
                Some(&(lo, step)) => values.for_each(|(x, &h)| *x = level_value(lo, step, h)),
                None => values.for_each(|(x, &h)| *x = f16_to_f32(h)),
            }
        };
        let mut sum = MeanSum::new(dim);
        for (r, half) in self.half.chunks_exact(dim).enumerate() {
            widen(&mut row, half, self.span.get(r));
            sum.add(&row);
        }
        let mean = sum.mean();
        let n = self.half.len() / dim;
        self.codes = vec![0; n * dim];
        self.base = vec![0.0; n];
        self.delta = vec![0.0; n];
        self.norm = vec![0.0; n];
        // From the last row to the first: with `codes_only` the 16-bit copy gives its memory back from its end as the codes take theirs, so that
        // they overlap by one block of `CHUNK_ROWS` rows at most (as in `Rows::from_vec`)
        for r in (0..n).rev() {
            let at = r * dim..(r + 1) * dim;
            widen(&mut row, &self.half[at.clone()], self.span.get(r));
            (self.base[r], self.delta[r], self.norm[r]) =
                quantize_about(&mean, metric, &row, &mut self.codes[at.clone()]);
            if self.codes_only && r.is_multiple_of(CHUNK_ROWS) {
                self.half.truncate(at.start);
                self.half.shrink_to_fit();
            }
        }
        if self.codes_only {
            self.span = Vec::new();
        }
        mean
    }

    /// Cuts the rows into sets of `rows` rows each (the last one may have fewer), in their order. The cut goes from the end, and the memory of
    /// a set that was cut off is given back before the next one: beside the rows, one set at most is held twice.
    pub(crate) fn into_parts(mut self, rows: usize, dim: usize) -> Vec<Packed> {
        fn cut<T>(values: &mut Vec<T>, at: usize) -> Vec<T> {
            if values.is_empty() {
                return Vec::new(); // a form that these rows do not have
            }
            let tail = values.split_off(at);
            values.shrink_to_fit();
            tail
        }
        let rows = rows.max(1);
        let n = self.rows(dim);
        let mut parts = Vec::with_capacity(n.div_ceil(rows));
        for k in (1..n.div_ceil(rows)).rev() {
            let at = k * rows;
            parts.push(Packed {
                half: cut(&mut self.half, at * dim),
                span: cut(&mut self.span, at),
                codes: cut(&mut self.codes, at * dim),
                base: cut(&mut self.base, at),
                delta: cut(&mut self.delta, at),
                norm: cut(&mut self.norm, at),
                ..Packed::new(self.centered, self.codes_only)
            });
        }
        parts.push(self);
        parts.reverse();
        parts
    }
}

/// appends the fp16 copy of a row
fn push_half(half: &mut Rows<u16>, row: &[f32]) {
    for (h, &x) in half.push_zeroed().iter_mut().zip(row) {
        *h = f32_to_f16(x);
    }
}

/// keeps the elements whose row `map` numbers (`u32::MAX` marks a removed one), moved to the front
fn compact<T>(values: &mut Vec<T>, map: &[u32]) {
    if values.is_empty() {
        return;
    }
    let mut at = 0;
    values.retain(|_| {
        at += 1;
        map[at - 1] != u32::MAX
    });
}

/// Writes `row` as 65,536 levels over its own range and returns the lowest value and the step: a value is then at most half a step off,
/// for any finite row (a temporary of a centered codes-only rebuild, issue #784)
pub(crate) fn levels16(row: &[f32], out: &mut [u16]) -> (f32, f32) {
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for &x in row {
        lo = lo.min(x);
        hi = hi.max(x);
    }
    // in f64: `hi - lo` of two finite fp32 values can exceed fp32
    let step = ((f64::from(hi) - f64::from(lo)) / 65_535.0) as f32;
    for (o, &x) in out.iter_mut().zip(row) {
        *o = if step > 0.0 {
            ((f64::from(x) - f64::from(lo)) / f64::from(step)).round() as u16 // saturates
        } else {
            0
        };
    }
    (lo, step)
}

/// The value of level `h` of a row that `levels16` wrote; in f64 as there, for a row whose range exceeds fp32
pub(crate) fn level_value(lo: f32, step: f32, h: u16) -> f32 {
    (f64::from(lo) + f64::from(step) * f64::from(h)) as f32
}

/// The parameters of a build that holds the codes and no fp32 row, for an index of `p` that keeps the fp16 copy and has codes (issue #642: the
/// build holds codes and fp16 rows), or that keeps the codes alone (`graph.sq8Only`, issue #784: codes only); `None` for every other index, and
/// for a `build_precision` other than `Sq8Sym`. The build walks 8-bit codes: those of the index, or temporary ones when its codes are RaBitQ
/// alone, which the caller drops from the result.
pub(crate) fn packed_params(p: &GraphParams) -> Option<GraphParams> {
    let codes = p.sq8 || p.rabitq_bits != 0;
    let chosen = matches!(p.build_precision, None | Some(BuildPrecision::Sq8Sym));
    let copy_and_codes = p.fp16 && !p.sq8_only && codes;
    let codes_only = p.sq8_only && p.sq8;
    ((copy_and_codes || codes_only) && chosen).then_some(GraphParams {
        sq8: true,
        // the temporary codes of a build for a RaBitQ-only index are of the rows themselves
        sq8_centered: Some(p.sq8 && p.centered()),
        build_precision: Some(BuildPrecision::Sq8Sym),
        ..*p
    })
}

/// the working memory of one thread
struct Work {
    stamp: Vec<u32>,
    generation: u32,
    cand: Heap,
    res: Heap,
    out_n: Vec<u32>,
    out_d: Vec<f32>,
    cn: Vec<u32>,
    cd: Vec<f32>,
    sel: Vec<u32>,
    taken: Vec<bool>,
    later: Vec<bool>,
    /// a copy of one list, taken under its lock
    nb: Vec<u32>,
    /// the rows that the last walk expanded, with their distances, kept when the rule of DiskANN asks for them (`pool`)
    expanded: Vec<(f32, u32)>,
    pool: bool,
    /// the rows of one list that a walk scores, and their distances (scored four at a time, accepted in list order; issue #722)
    pick: Vec<u32>,
    dd: Vec<f32>,
    /// the old neighbors that the walk of a row starts from (`Warm`)
    seeds: Vec<u32>,
}

impl Work {
    fn new() -> Work {
        Work {
            stamp: Vec::new(),
            generation: 0,
            cand: Heap::default(),
            res: Heap::default(),
            out_n: Vec::new(),
            out_d: Vec::new(),
            cn: Vec::new(),
            cd: Vec::new(),
            sel: Vec::new(),
            taken: Vec::new(),
            later: Vec::new(),
            nb: Vec::new(),
            expanded: Vec::new(),
            pool: false,
            pick: Vec::new(),
            dd: Vec::new(),
            seeds: Vec::new(),
        }
    }

    fn new_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.stamp.iter_mut().for_each(|s| *s = 0);
            self.generation = 1;
        }
    }

    /// true the first time a row is seen in this generation
    fn visit(&mut self, row: u32) -> bool {
        let at = row as usize;
        if at >= self.stamp.len() {
            self.stamp.resize((at + 1).max(self.stamp.len() * 2), 0);
        }
        if self.stamp[at] == self.generation {
            return false;
        }
        self.stamp[at] = self.generation;
        true
    }
}

/// A graph under construction. Rows are numbered in the order of `add`. `add` inserts on one thread; `add_many` can insert ranges of rows on
/// several (`buildThreads`), through `&self`: the vectors, the codes and the deleted marks do not change while rows are inserted, the lists
/// and the in-degrees do, under the locks and atomics above.
pub(crate) struct GraphBuilder {
    dim: usize,
    metric: Metric,
    kernel: Kernel,
    p: GraphParams,
    m: usize,
    max_deg0: usize,
    /// `1 / ln(max(2, M))`
    ml: f64,
    /// alpha, squared for L2 whose distances are squared
    alpha: f32,
    ids: Vec<i64>,
    vectors: Vec<f32>,
    codes: Rows<i8>,
    qbase: Vec<f32>,
    qdelta: Vec<f32>,
    qnorm: Vec<f32>,
    /// centered SQ8 codes (`graph.sq8Centered`, `sq8mean.rs`): the mean of the codes, empty for codes of the rows themselves
    mean: Vec<f32>,
    /// per row, the dot of the mean and the decoded centered row, what cosine and dot add to a code dot of two rows (empty without a mean and
    /// for L2); filled before rows are inserted (`fill_shift`)
    qshift: Vec<f64>,
    /// the squared norm of the mean
    mean_norm: f64,
    /// the precision that the distances of the insert read (`GraphParams::build_precision`)
    precision: BuildPrecision,
    qk: QuantKernel,
    /// the fp16 copy of every row, for `Fp16` and for a `packed` builder
    half: Rows<u16>,
    /// the builder holds no `vectors`: it walks the codes and holds `half` beside them, or nothing when the index keeps the codes alone
    /// (`new_packed`)
    packed: bool,
    /// the sum of the codes of every row, only for `Sq8Sym`
    qsum: Vec<i32>,
    /// per row, per layer, the neighbors in the order in which they were chosen
    links: Links,
    /// how many layer 0 lists hold a row
    indeg: Vec<AtomicI32>,
    /// the outside slot (`GraphIndex.Chunk.outside`): per row, the target of the outside entry of its layer 0 list, or `NO_ROW`; empty when
    /// `outside_draws` is 0. Written only while the lock of the row is held (Java: the stripe monitor; the insert of a row writes its own before
    /// the row is published), so it always agrees with the list
    outside: Vec<AtomicU32>,
    /// the number of draws of the outside slot made so far, every try counted (Java: `outsideSeq`, an `AtomicLong` with `getAndIncrement`)
    outside_seq: AtomicU64,
    /// per row, whether the insert has published it (Java: state `LIVE`; a row that is being inserted is `INIT` and is not drawn). Only read
    /// when `outside_draws` is above 0
    live: Vec<AtomicBool>,
    /// the highest ordinal whose insert has started, plus one, with the rows copied from a segment (Java: `nextOrd`, what `pickOutside` draws
    /// below). Not a count: a parallel range starts high while few inserts have started
    started: AtomicUsize,
    /// the entry point and its layer (Java: `entry`, set under `entryLock`)
    entry: Mutex<Option<(u32, usize)>>,
    /// the number of rows added, the counter of the level hash
    seq: u64,
    work: Work,
    /// the old neighbors of the rows that a merge adds (`set_warm`); `None` for every other build
    warm: Option<Warm>,
    /// per row, whether it is deleted (`GraphIndex.delete`: a deleted row still leads the walks, and is no hit, until `finish` repairs the lists)
    dead: Vec<bool>,
    n_dead: usize,
    /// set by `finish` once the deleted rows are removed: no walk goes through them any more (`REMOVED` of Java)
    removed: bool,
}

/// The distances that graph construction has computed in this process (measurements only, feature `dist-count`).
#[cfg(feature = "dist-count")]
pub mod distances {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TOTAL: AtomicU64 = AtomicU64::new(0);

    struct Local(Cell<u64>);

    impl Drop for Local {
        fn drop(&mut self) {
            TOTAL.fetch_add(self.0.get(), Ordering::Relaxed);
        }
    }

    thread_local! {
        static LOCAL: Local = const { Local(Cell::new(0)) };
    }

    pub(crate) fn add(n: u64) {
        LOCAL.with(|l| l.0.set(l.0.get() + n));
    }

    /// What growths changed: rows with a new vector, changed lists, links kept and new links.
    static GROWN: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

    pub(crate) fn add_grown(counts: [u64; 4]) {
        for (to, n) in GROWN.iter().zip(counts) {
            to.fetch_add(n, Ordering::Relaxed);
        }
    }

    /// the changes of the growths since the last call
    pub fn take_grown() -> [u64; 4] {
        std::array::from_fn(|i| GROWN[i].swap(0, Ordering::Relaxed))
    }

    /// The count of the threads that have ended and of the calling thread.
    pub fn total() -> u64 {
        TOTAL.load(Ordering::Relaxed) + LOCAL.with(|l| l.0.get())
    }
}

#[inline]
pub(crate) fn counted(_n: u64) {
    #[cfg(feature = "dist-count")]
    distances::add(_n);
}

/// no row: an empty outside slot
const NO_ROW: u32 = u32::MAX;

thread_local! {
    /// the decoded form of a row that a node-to-node distance of the fp16 and SQ8 builds reads (one buffer per thread, as Java's `decoded`)
    static DECODED: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
}

/// The row that is being inserted, as the distances of its insert read it (`Scratch.q` of Java): the fp32 vector (`Fp32`), the widened fp16
/// row (`Fp16`), the decoded SQ8 row with its sum and squared norm (`Sq8`), or its own codes (`Sq8Sym`).
struct Probe {
    f: Vec<f32>,
    sumq: f32,
    qq: f32,
    codes: Vec<i8>,
    base: f32,
    delta: f32,
    norm: f32,
    csum: i32,
    /// `qshift` of the row, 0 without centering
    shift: f64,
}

/// the sum of the codes of a row
fn code_sum(c: &[i8]) -> i32 {
    c.iter().map(|&x| i32::from(x)).sum()
}

fn contains(a: &[u32], v: u32) -> bool {
    a.contains(&v)
}

/// `Math.round(float)` of Java: the nearest integer, halves up
fn round_half_up(x: f32) -> i32 {
    let f = x.floor();
    (if x - f >= 0.5 { f + 1.0 } else { f }) as i32
}

/// The vector of a row in the form that the graph holds: normalized for cosine (`GraphIndex.writeNode`, which normalizes again a vector that
/// the tail normalized already).
pub(crate) fn graph_form(metric: Metric, v: &[f32]) -> Vec<f32> {
    let mut out = v.to_vec();
    graph_form_in_place(metric, &mut out);
    out
}

/// `graph_form` in place
pub(crate) fn graph_form_in_place(metric: Metric, v: &mut [f32]) {
    if metric == Metric::Cosine {
        let mut n = 0.0f64;
        for &x in v.iter() {
            n += f64::from(x) * f64::from(x);
        }
        if n > 0.0 {
            let inv = (1.0 / n.sqrt()) as f32;
            v.iter_mut().for_each(|x| *x *= inv);
        }
    }
}

/// The SQ8 codes of a vector and the three numbers of its row (`GraphIndex.quantize`).
pub(crate) fn quantize(v: &[f32], codes: &mut [i8]) -> (f32, f32, f32) {
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for &x in v {
        if x < lo {
            lo = x;
        }
        if x > hi {
            hi = x;
        }
    }
    let mut delta = (hi - lo) / 255.0;
    if delta.is_nan() || delta <= 0.0 {
        delta = 1.0;
    }
    let base = lo + 128.0 * delta;
    let mut nn = 0.0f64;
    for (i, &x) in v.iter().enumerate() {
        let code = round_half_up((x - lo) / delta).clamp(0, 255);
        codes[i] = (code - 128) as i8;
        let xr = base + delta * ((code - 128) as f32);
        nn += f64::from(xr) * f64::from(xr);
    }
    (base, delta, nn as f32)
}

/// a row held fixed while its distances to other rows are taken (`GraphBuilder::node_probe`)
struct NodeProbe {
    a: u32,
    /// the row widened, under `Fp16` only
    f: Vec<f32>,
}

impl GraphBuilder {
    pub(crate) fn new(
        dim: usize,
        metric: Metric,
        kernel: Kernel,
        p: &GraphParams,
    ) -> Result<GraphBuilder, Error> {
        if p.m < 1 {
            return Err(Error::Argument("graph.M must be at least 1".into()));
        }
        p.check_build_precision().map_err(Error::Argument)?;
        let m = p.m as usize;
        Ok(GraphBuilder {
            dim,
            metric,
            kernel,
            p: *p,
            m,
            max_deg0: 2 * m,
            ml: 1.0 / f64::from(p.m.max(2)).ln(),
            alpha: if metric == Metric::L2 {
                p.alpha * p.alpha
            } else {
                p.alpha
            },
            ids: Vec::new(),
            vectors: Vec::new(),
            codes: Rows::new(dim),
            qbase: Vec::new(),
            qdelta: Vec::new(),
            qnorm: Vec::new(),
            mean: Vec::new(),
            qshift: Vec::new(),
            mean_norm: 0.0,
            precision: p.build_precision.unwrap_or_default(),
            qk: QuantKernel::detect(),
            half: Rows::new(dim),
            packed: false,
            qsum: Vec::new(),
            links: Links::new(2 * m + usize::from(p.outside_draws > 0) + 1),
            indeg: Vec::new(),
            outside: Vec::new(),
            outside_seq: AtomicU64::new(0),
            live: Vec::new(),
            started: AtomicUsize::new(0),
            entry: Mutex::new(None),
            seq: 0,
            work: Work::new(),
            warm: None,
            dead: Vec::new(),
            n_dead: 0,
            removed: false,
        })
    }

    /// A builder that keeps each row as its fp16 copy and its SQ8 codes and never holds the fp32 rows (issue #642), or, under `graph.sq8Only`, as
    /// its codes alone (issue #784; `Built::half` is then empty too). `p` is from `packed_params`.
    /// Rows go in through `add_many` and `add_many_packed`; the graph is the one that `Sq8Sym` builds from the same rows, and `finish` gives the
    /// rows in `Built::half`, with `Built::vectors` empty.
    pub(crate) fn new_packed(
        dim: usize,
        metric: Metric,
        kernel: Kernel,
        p: &GraphParams,
    ) -> Result<GraphBuilder, Error> {
        if p.build_precision != Some(BuildPrecision::Sq8Sym) || !p.sq8 {
            return Err(Error::Argument(
                "a packed build is an Sq8Sym build with codes".into(),
            ));
        }
        let mut b = GraphBuilder::new(dim, metric, kernel, p)?;
        b.packed = true;
        Ok(b)
    }

    /// `GraphIndex.fromSealed`: a mutable graph with the rows, the lists and the entry point of a segment. `p.sq8` says whether the new graph keeps
    /// codes: the codes of the segment are copied when it has them, else they are made of its vectors (`SealedGraph.as`).
    pub(crate) fn from_segment(
        dim: usize,
        metric: Metric,
        kernel: Kernel,
        p: &GraphParams,
        seg: &Segment,
        more: usize,
    ) -> Result<GraphBuilder, Error> {
        let b = GraphBuilder::new(dim, metric, kernel, p)?;
        GraphBuilder::copy_segment(b, seg, more, true)
    }

    /// `from_segment` for a `new_packed` builder: links, levels and fp16 rows are copied, and the codes of the segment, or codes made of its
    /// rows when it has none (RaBitQ)
    pub(crate) fn from_segment_packed(
        dim: usize,
        metric: Metric,
        kernel: Kernel,
        p: &GraphParams,
        seg: &Segment,
        more: usize,
    ) -> Result<GraphBuilder, Error> {
        let b = GraphBuilder::new_packed(dim, metric, kernel, p)?;
        GraphBuilder::copy_segment(b, seg, more, false)
    }

    /// `from_segment` for a segment whose rows are not read: codes, links and levels are copied and the builder holds no fp32 row.
    /// The segment must have SQ8 codes and `p` must build on them alone (`Sq8Sym`).
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))]
    pub(crate) fn from_segment_codes(
        dim: usize,
        metric: Metric,
        kernel: Kernel,
        p: &GraphParams,
        seg: &Segment,
        more: usize,
    ) -> Result<GraphBuilder, Error> {
        if p.build_precision != Some(BuildPrecision::Sq8Sym) || !p.sq8 || seg.sq8.is_none() {
            return Err(Error::Argument(
                "from_segment_codes takes an Sq8Sym build and a segment with codes".into(),
            ));
        }
        let b = GraphBuilder::new(dim, metric, kernel, p)?;
        GraphBuilder::copy_segment(b, seg, more, false)
    }

    /// Fills the empty builder `b` from a segment; `rows` reads its fp32 rows into the builder. `more` is the number of rows that the caller
    /// adds next: the array of the links gets their room at once and does not move.
    fn copy_segment(
        mut b: GraphBuilder,
        seg: &Segment,
        more: usize,
        rows: bool,
    ) -> Result<GraphBuilder, Error> {
        let (dim, p) = (b.dim, b.p);
        let n = seg.info().n;
        // the codes and the fp16 rows of the segment are its chunks, shared and not copied (issue #796)
        if let Some(q) = seg.sq8.as_ref().filter(|_| p.sq8) {
            b.codes = q.codes.clone();
        }
        let half_shared = match &seg.vectors {
            Vectors::Half(HalfWords::Heap(h)) if b.packed && !p.sq8_only => {
                b.half = h.clone();
                true
            }
            _ => false,
        };
        if p.sq8 {
            match &seg.sq8 {
                // the codes are copied, so their mean comes with them, and the rows that are added later are coded about it
                Some(q) => b.set_mean(q.mean.clone()),
                None if p.centered() => {
                    let mut sum = MeanSum::new(dim);
                    (0..n).for_each(|r| sum.add(&seg.row_vector(r)));
                    b.set_mean(sum.mean());
                }
                None => {}
            }
        }
        b.links.reserve(n + more);
        for r in 0..n {
            b.ids.push(seg.ids[r]);
            let v = if rows || (b.packed && seg.sq8.is_none()) {
                seg.row_vector(r)
            } else {
                Default::default()
            };
            if b.packed && !p.sq8_only && !half_shared {
                match seg.stored_vectors() {
                    StoredVectors::Half(h) => b.half.push(h.row(r, dim)),
                    StoredVectors::F32(_) => push_half(&mut b.half, &seg.row_vector(r)),
                }
            }
            if !b.packed {
                b.vectors.extend_from_slice(&v);
            }
            if b.precision == BuildPrecision::Fp16 {
                push_half(&mut b.half, &v);
            }
            if p.sq8 {
                match &seg.sq8 {
                    Some(q) => {
                        b.qbase.push(q.base[r]);
                        b.qdelta.push(q.delta[r]);
                        b.qnorm.push(q.norm[r]);
                    }
                    None => {
                        let (base, delta, norm) =
                            quantize_about(&b.mean, b.metric, &v, b.codes.push_zeroed());
                        b.qbase.push(base);
                        b.qdelta.push(delta);
                        b.qnorm.push(norm);
                    }
                }
            }
            let level = seg.level[r] as usize;
            let bad = || Error::corrupt("UP_IDX", format!("row {r} has no valid upper layers"));
            // the loader checks each offset alone, so the span of this row is checked here
            let zero = match seg.grown {
                Some(_) => seg.links0(r),
                None => seg
                    .edges0
                    .get(seg.off0[r] as usize..seg.off0[r + 1] as usize)
                    .ok_or_else(|| {
                        Error::corrupt("L0_OFF", format!("row {r} has no valid span"))
                    })?,
            };
            b.links.push(level);
            let mut node = b.links.write(r as u32);
            b.links.set(r as u32, &mut node, 0, zero);
            if level >= 1 {
                // the reader checks each value of `up_idx` alone, so the span of this row is checked here
                let at = usize::try_from(seg.up_idx[r]).map_err(|_| bad())?;
                for l in 1..=level {
                    let (from, to) = match (seg.up_off.get(at + l - 1), seg.up_off.get(at + l)) {
                        (Some(&a), Some(&b)) if a <= b => (a as usize, b as usize),
                        _ => return Err(bad()),
                    };
                    let list = seg.up_edges.get(from..to).ok_or_else(bad)?;
                    b.links.set(r as u32, &mut node, l, list);
                }
            }
            drop(node);
            b.indeg.push(AtomicI32::new(0));
            if p.outside_draws > 0 {
                b.outside.push(AtomicU32::new(NO_ROW));
            }
            b.live.push(AtomicBool::new(true));
            b.dead.push(false);
        }
        if b.precision == BuildPrecision::Sq8Sym {
            b.qsum = b.codes.iter().map(code_sum).collect();
        }
        b.fill_shift();
        *b.started.get_mut() = n;
        for r in 0..n {
            for v in b.links.zero(r as u32, &b.links.read(r as u32)) {
                *b.indeg[v as usize].get_mut() += 1;
            }
        }
        if n > 0 {
            let e = seg.info().entry_row;
            *b.entry.get_mut().unwrap_or_else(PoisonError::into_inner) =
                Some((e as u32, seg.level[e] as usize));
        }
        Ok(b)
    }

    /// The mean that the codes are taken about, for a builder that is given codes (`add_many_codes`, `add_many_half`): set before the rows.
    pub(crate) fn set_mean(&mut self, mean: Vec<f32>) {
        self.mean_norm = mean.iter().map(|&m| f64::from(m) * f64::from(m)).sum();
        self.mean = mean;
    }

    /// `qshift` for the rows that have none yet
    fn fill_shift(&mut self) {
        if self.mean.is_empty() || self.metric == Metric::L2 {
            return;
        }
        for row in self.qshift.len()..self.codes.rows() {
            let (base, delta) = (f64::from(self.qbase[row]), f64::from(self.qdelta[row]));
            let codes = self.codes.row(row);
            let shift: f64 = codes
                .iter()
                .zip(&self.mean)
                .map(|(&c, &m)| (base + delta * f64::from(c)) * f64::from(m))
                .sum();
            self.qshift.push(shift);
        }
    }

    /// The code dot `dv` of two rows made the dot of the reconstructed rows: with a mean `m` and `x = x' + m`, under cosine and dot it is
    /// `x1'.x2' + m.x1' + m.x2' + m.m`. L2 does not change when both sides lose the same vector.
    #[inline]
    fn shifted(&self, dv: f64, shift: f64, x: usize) -> f64 {
        if self.qshift.is_empty() {
            dv
        } else {
            dv + shift + self.qshift[x] + self.mean_norm
        }
    }

    fn shift_of(&self, row: u32) -> f64 {
        self.qshift.get(row as usize).copied().unwrap_or(0.0)
    }

    /// Deletes the rows that `hidden` marks, one bit for each row: they lead walks as before, and are no hit and no neighbor after `finish`.
    /// For a merge by insertion, on a builder that a segment was just copied into. The builder keeps no map of its ids: the caller sees to it
    /// that no added row has the id of a row that stays.
    pub(crate) fn delete_rows(&mut self, hidden: &[u64]) {
        for o in 0..self.ids.len() {
            if hidden[o >> 6] >> (o & 63) & 1 != 0 {
                self.tombstone(o as u32);
            }
        }
    }

    fn tombstone(&mut self, o: u32) {
        if !self.dead[o as usize] {
            self.dead[o as usize] = true;
            self.n_dead += 1;
        }
    }

    fn vec(&self, row: u32) -> &[f32] {
        let at = row as usize * self.dim;
        &self.vectors[at..at + self.dim]
    }

    fn dist(&self, a: &[f32], b: &[f32]) -> f32 {
        counted(1);
        match self.metric {
            Metric::L2 => (self.kernel.l2)(a, b),
            Metric::Cosine => 1.0 - (self.kernel.dot)(a, b),
            Metric::Dot => -(self.kernel.dot)(a, b),
        }
    }

    fn dist_nodes(&self, a: u32, b: u32) -> f32 {
        match self.precision {
            BuildPrecision::Fp32 => self.dist(self.vec(a), self.vec(b)),
            BuildPrecision::Sq8Sym => self.sym(
                self.row_codes(a),
                (
                    self.qbase[a as usize],
                    self.qdelta[a as usize],
                    self.qnorm[a as usize],
                ),
                self.qsum[a as usize],
                self.shift_of(a),
                b,
            ),
            BuildPrecision::Fp16 | BuildPrecision::Sq8 => DECODED.with(|cell| {
                let mut buf = cell.borrow_mut();
                buf.clear();
                buf.resize(self.dim, 0.0);
                self.decode(a, &mut buf);
                // the fp16 distance reads neither the sum nor the norm of the decoded row
                let (sumq, qq) = if self.precision == BuildPrecision::Fp16 {
                    (0.0, 0.0)
                } else {
                    self.sum_and_norm(&buf)
                };
                self.dist_decoded(&buf, sumq, qq, self.shift_of(a), b)
            }),
        }
    }

    /// row `a` as the fixed side of many distances (`dist_from`): under `Fp16` it is widened once, the fp16 kernel then reads each other row
    /// as words and widens it in the register (issue #734); the other precisions read the rows themselves
    fn node_probe(&self, a: u32) -> NodeProbe {
        let mut f = Vec::new();
        if self.precision == BuildPrecision::Fp16 {
            f.resize(self.dim, 0.0);
            self.decode(a, &mut f);
        }
        NodeProbe { a, f }
    }

    /// `dist_nodes(p.a, b)`
    fn dist_from(&self, p: &NodeProbe, b: u32) -> f32 {
        if self.precision == BuildPrecision::Fp16 {
            self.dist_decoded(&p.f, 0.0, 0.0, 0.0, b)
        } else {
            self.dist_nodes(p.a, b)
        }
    }

    fn row_codes(&self, row: u32) -> &[i8] {
        self.codes.row(row as usize)
    }

    fn row_half(&self, row: u32) -> &[u16] {
        self.half.row(row as usize)
    }

    /// the row as construction reads it: the fp16 copy widened, or the SQ8 code decoded (`GraphIndex.decode`)
    fn decode(&self, row: u32, out: &mut [f32]) {
        if self.precision == BuildPrecision::Fp16 {
            (self.qk.widen_f16)(self.row_half(row), out);
        } else {
            let (base, delta) = (self.qbase[row as usize], self.qdelta[row as usize]);
            for (o, &c) in out.iter_mut().zip(self.row_codes(row)) {
                *o = base + delta * f32::from(c);
            }
        }
    }

    /// the sum and the squared norm of a decoded row, as `GraphIndex.insert` computes them
    fn sum_and_norm(&self, v: &[f32]) -> (f32, f32) {
        (crate::kernel::sum(v), (self.kernel.dot)(v, v))
    }

    /// the distance of a decoded vector to row `x`, from the fp16 copy or the SQ8 codes (`GraphIndex.distDecoded`)
    /// With centered codes `q` is the decoded row less the mean, and `shift` is its `qshift`.
    fn dist_decoded(&self, q: &[f32], sumq: f32, qq: f32, shift: f64, x: u32) -> f32 {
        counted(1);
        if self.precision == BuildPrecision::Sq8 {
            let mut dv = self.qbase[x as usize] * sumq
                + self.qdelta[x as usize] * (self.kernel.dot_q8)(q, self.row_codes(x));
            if !self.qshift.is_empty() {
                dv = self.shifted(f64::from(dv), shift, x as usize) as f32;
            }
            return match self.metric {
                Metric::L2 => qq - 2.0 * dv + self.qnorm[x as usize],
                Metric::Cosine => 1.0 - dv,
                Metric::Dot => -dv,
            };
        }
        let h = self.row_half(x);
        match self.metric {
            Metric::L2 => (self.qk.l2_f16)(q, h),
            Metric::Cosine => 1.0 - (self.qk.dot_f16)(q, h),
            Metric::Dot => -(self.qk.dot_f16)(q, h),
        }
    }

    /// The symmetric SQ8 distance of a row given by its codes and `(base, delta, norm)` and the sum of its codes to row `x`. A value is
    /// `base + delta * code`, so the dot of two rows is `dim * b1 * b2 + b1 * d2 * sum(c2) + b2 * d1 * sum(c1) + d1 * d2 * (c1 . c2)`; the
    /// last factor is the exact int8 dot, the rest is a few operations in `f64`.
    ///
    /// Under cosine the build takes the decoded rows as they are, while a search divides by their length (`sq8mean::unit_scale`, issue
    /// #752): doing so here too changed the recall of a 100,000-row graph by about 0.001 on one data set and not on another, so graphs are
    /// built as before.
    fn sym(
        &self,
        codes: &[i8],
        (base, delta, norm): (f32, f32, f32),
        csum: i32,
        shift: f64,
        x: u32,
    ) -> f32 {
        counted(1);
        let dot = (self.qk.dot_i8)(codes, self.row_codes(x));
        self.sym_of_dot(dot, (base, delta, norm), csum, shift, x as usize)
    }

    /// `sym` for four rows, from one pass of the four-row kernel
    fn sym4(
        &self,
        codes: &[i8],
        of: (f32, f32, f32),
        csum: i32,
        shift: f64,
        rows: [u32; 4],
    ) -> [f32; 4] {
        counted(4);
        let dots = (self.qk.dot_i8_4)(codes, rows.map(|r| self.row_codes(r)));
        std::array::from_fn(|i| self.sym_of_dot(dots[i], of, csum, shift, rows[i] as usize))
    }

    /// `dist_nodes(a, row)` for four rows under `Sq8Sym`
    fn sym4_of_row(&self, a: u32, rows: [u32; 4]) -> [f32; 4] {
        let ai = a as usize;
        let of = (self.qbase[ai], self.qdelta[ai], self.qnorm[ai]);
        self.sym4(self.row_codes(a), of, self.qsum[ai], self.shift_of(a), rows)
    }

    /// Asks for the codes of the rows before the first of them is scored, so that their loads overlap (a hint, it changes no value)
    fn prefetch_codes(&self, rows: &[u32]) {
        for &x in rows {
            let codes = self.row_codes(x);
            crate::prefetch::range(codes, 0, codes.len());
        }
    }

    /// the rest of `sym`, from the int8 dot of the two rows
    #[inline(always)]
    fn sym_of_dot(
        &self,
        dot: i32,
        (base, delta, norm): (f32, f32, f32),
        csum: i32,
        shift: f64,
        xi: usize,
    ) -> f32 {
        let dot = f64::from(dot);
        let (b2, d2) = (f64::from(self.qbase[xi]), f64::from(self.qdelta[xi]));
        let (b1, d1) = (f64::from(base), f64::from(delta));
        let dv = self.dim as f64 * b1 * b2
            + b1 * d2 * f64::from(self.qsum[xi])
            + b2 * d1 * f64::from(csum)
            + d1 * d2 * dot;
        let dv = self.shifted(dv, shift, xi) as f32;
        match self.metric {
            Metric::L2 => norm - 2.0 * dv + self.qnorm[xi],
            Metric::Cosine => 1.0 - dv,
            Metric::Dot => -dv,
        }
    }

    /// `dist(a, row)` for four rows through one pass of the four-row kernel: every score has the bits of the single-row form
    fn dist4(&self, a: &[f32], rows: [u32; 4]) -> [f32; 4] {
        counted(4);
        let v = rows.map(|r| self.vec(r));
        match self.metric {
            Metric::L2 => (self.kernel.l2_4)(a, v),
            Metric::Cosine => (self.kernel.dot4)(a, v).map(|d| 1.0 - d),
            Metric::Dot => (self.kernel.dot4)(a, v).map(|d| -d),
        }
    }

    /// `dist_decoded` on the SQ8 codes (precision `Sq8`) for four rows: the same terms in the same order, from one pass of the four-row kernel
    fn dist_decoded4(&self, q: &[f32], sumq: f32, qq: f32, shift: f64, rows: [u32; 4]) -> [f32; 4] {
        counted(4);
        let dots = (self.kernel.dot_q8_4)(q, rows.map(|r| self.row_codes(r)));
        let mut out = [0.0f32; 4];
        for (i, &x) in rows.iter().enumerate() {
            let mut dv = self.qbase[x as usize] * sumq + self.qdelta[x as usize] * dots[i];
            if !self.qshift.is_empty() {
                dv = self.shifted(f64::from(dv), shift, x as usize) as f32;
            }
            out[i] = match self.metric {
                Metric::L2 => qq - 2.0 * dv + self.qnorm[x as usize],
                Metric::Cosine => 1.0 - dv,
                Metric::Dot => -dv,
            };
        }
        out
    }

    /// `dist_probe(q, x)` for every row of `rows`, in order, into `out` (cleared first): every precision but `Fp16` scores four rows at a
    /// time, with the bits of the one-row form, so what the caller does with them in order is what it did with one call per row
    fn dist_probe_rows(&self, q: &Probe, rows: &[u32], out: &mut Vec<f32>) {
        out.clear();
        // `Fp16` has no four-row form here: every row goes one by one
        let grouped = self.precision != BuildPrecision::Fp16;
        if self.precision == BuildPrecision::Sq8Sym {
            self.prefetch_codes(rows);
        }
        let (quads, rest): (&[[u32; 4]], &[u32]) = if grouped {
            rows.as_chunks::<4>()
        } else {
            (&[], rows)
        };
        for &g in quads {
            match self.precision {
                BuildPrecision::Fp32 => out.extend(self.dist4(&q.f, g)),
                BuildPrecision::Sq8Sym => {
                    let of = (q.base, q.delta, q.norm);
                    out.extend(self.sym4(&q.codes, of, q.csum, q.shift, g));
                }
                _ => out.extend(self.dist_decoded4(&q.f, q.sumq, q.qq, q.shift, g)),
            }
        }
        out.extend(rest.iter().map(|&x| self.dist_probe(q, x)));
    }

    /// `dist_from(p, row)` for every row of `rows`, in order, into `out` (cleared first); the fp32 and `Sq8Sym` precisions score four rows
    /// at a time
    fn dist_from_rows(&self, p: &NodeProbe, rows: &[u32], out: &mut Vec<f32>) {
        out.clear();
        if self.precision == BuildPrecision::Sq8Sym {
            self.prefetch_codes(rows);
            let (quads, rest) = rows.as_chunks::<4>();
            for &g in quads {
                out.extend(self.sym4_of_row(p.a, g));
            }
            out.extend(rest.iter().map(|&x| self.dist_from(p, x)));
            return;
        }
        if self.precision != BuildPrecision::Fp32 {
            out.extend(rows.iter().map(|&x| self.dist_from(p, x)));
            return;
        }
        let a = self.vec(p.a);
        let (quads, rest) = rows.as_chunks::<4>();
        for &g in quads {
            out.extend(self.dist4(a, g));
        }
        out.extend(rest.iter().map(|&x| self.dist_from(p, x)));
    }

    /// the row `o` that is being inserted, in the form that its distances read
    fn probe(&self, o: u32) -> Probe {
        let oi = o as usize;
        let mut p = Probe {
            f: Vec::new(),
            sumq: 0.0,
            qq: 0.0,
            codes: Vec::new(),
            base: 0.0,
            delta: 0.0,
            norm: 0.0,
            csum: 0,
            shift: self.shift_of(o),
        };
        match self.precision {
            BuildPrecision::Fp32 => p.f = self.vec(o).to_vec(),
            BuildPrecision::Fp16 | BuildPrecision::Sq8 => {
                p.f = vec![0.0; self.dim];
                self.decode(o, &mut p.f);
                (p.sumq, p.qq) = self.sum_and_norm(&p.f);
            }
            BuildPrecision::Sq8Sym => {
                p.codes = self.row_codes(o).to_vec();
                (p.base, p.delta, p.norm, p.csum) = (
                    self.qbase[oi],
                    self.qdelta[oi],
                    self.qnorm[oi],
                    self.qsum[oi],
                );
            }
        }
        p
    }

    /// the distance of the probe to row `x`
    fn dist_probe(&self, p: &Probe, x: u32) -> f32 {
        match self.precision {
            BuildPrecision::Fp32 => self.dist(&p.f, self.vec(x)),
            BuildPrecision::Fp16 | BuildPrecision::Sq8 => {
                self.dist_decoded(&p.f, p.sumq, p.qq, p.shift, x)
            }
            BuildPrecision::Sq8Sym => {
                self.sym(&p.codes, (p.base, p.delta, p.norm), p.csum, p.shift, x)
            }
        }
    }

    fn read(&self, row: u32) -> RwLockReadGuard<'_, Node> {
        self.links.read(row)
    }

    fn write(&self, row: u32) -> RwLockWriteGuard<'_, Node> {
        self.links.write(row)
    }

    fn entry(&self) -> MutexGuard<'_, Option<(u32, usize)>> {
        self.entry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn indeg(&self, row: u32) -> i32 {
        self.indeg[row as usize].load(Ordering::Relaxed)
    }

    /// a copy of one list (empty above the layers of the row)
    fn list(&self, row: u32, layer: usize) -> Vec<u32> {
        let mut out = Vec::new();
        self.list_into(row, layer, &mut out);
        out
    }

    /// the list of a row copied into `out`, under the read lock of the row
    fn list_into(&self, row: u32, layer: usize, out: &mut Vec<u32>) {
        out.clear();
        self.links.extend(row, &self.read(row), layer, out);
    }

    /// the layer of the next row: a hash of the seed and the number of the row, then the usual exponential draw
    fn level_for(&mut self) -> usize {
        let level = level_with(self.p.seed, self.seq, self.ml);
        self.seq += 1;
        if self.p.flat {
            return 0;
        }
        level
    }

    /// The live row nearest (squared L2) to the mean of the live rows becomes the entry point of a flat graph; the first such row on a tie.
    /// Two passes over the rows, so the entry moves with the rows that merges add and drop.
    fn medoid_entry(&mut self) {
        let hi = self.ids.len();
        if hi == self.n_dead {
            return;
        }
        let mut row = vec![0f32; self.dim];
        let mut sum = vec![0f64; self.dim];
        for o in (0..hi).filter(|&o| !self.dead[o]) {
            self.row_form(o as u32, &mut row);
            sum.iter_mut()
                .zip(&row)
                .for_each(|(s, &x)| *s += f64::from(x));
        }
        let n = (hi - self.n_dead) as f64;
        let mean: Vec<f32> = sum.iter().map(|&s| (s / n) as f32).collect();
        let mut best = (f32::INFINITY, None);
        for o in (0..hi).filter(|&o| !self.dead[o]) {
            self.row_form(o as u32, &mut row);
            let d: f32 = row.iter().zip(&mean).map(|(a, b)| (a - b) * (a - b)).sum();
            if d < best.0 || best.1.is_none() {
                best = (d, Some(o as u32));
            }
        }
        if let Some(o) = best.1 {
            *self.entry() = Some((o, 0));
        }
    }

    /// a row as fp32 values, from what the builder holds of it
    fn row_form(&self, row: u32, out: &mut [f32]) {
        // an `Sq8Sym` build takes its codes also when it holds fp32 rows, so that every builder of the same rows picks the same entry
        if self.precision != BuildPrecision::Sq8Sym && !self.vectors.is_empty() {
            out.copy_from_slice(self.vec(row));
            return;
        }
        self.decode(row, out);
        if self.precision != BuildPrecision::Fp16 {
            out.iter_mut().zip(&self.mean).for_each(|(x, &m)| *x += m);
        }
    }

    /// Adds a row (`GraphIndex.add`), on this thread. The vector has the dimension of the graph.
    #[cfg(test)]
    pub(crate) fn add(&mut self, id: i64, v: &[f32]) -> Result<(), Error> {
        self.add_many(1, &|_| (id, v), false, 1, &mut Pace::new(), &|_, _| Ok(()))
    }

    /// a row whose vector is in the form of the graph already, inserted on this thread
    #[cfg(test)]
    pub(crate) fn push_row(&mut self, id: i64, stored: Vec<f32>) {
        let (o, level) = self.prepare_row(id, stored);
        let mut work = std::mem::replace(&mut self.work, Work::new());
        self.insert(&mut work, o, level);
        self.work = work;
    }

    /// Appends a row without linking it: its vector and codes, its layer, an empty list for each layer. Returns its number and its layer.
    fn prepare_row(&mut self, id: i64, stored: Vec<f32>) -> (u32, usize) {
        if self.packed {
            self.push_codes(&stored);
            if !self.p.sq8_only {
                push_half(&mut self.half, &stored);
            }
            self.ids.push(id);
            return self.register_row();
        }
        self.vectors.extend_from_slice(&stored);
        let at = self.ids.len();
        self.prepare_row_meta(id, at)
    }

    /// the registration of row `at` of `self.vectors` (already there, in graph form): its codes, level and lists
    fn prepare_row_meta(&mut self, id: i64, at_row: usize) -> (u32, usize) {
        self.ids.push(id);
        if self.p.sq8 {
            let vectors = std::mem::take(&mut self.vectors);
            self.push_codes(&vectors[at_row * self.dim..(at_row + 1) * self.dim]);
            self.vectors = vectors;
        }
        if self.precision == BuildPrecision::Fp16 {
            let row = &self.vectors[at_row * self.dim..(at_row + 1) * self.dim];
            push_half(&mut self.half, row);
        }
        self.register_row()
    }

    /// appends the SQ8 codes of a row in graph form, and their three numbers
    fn push_codes(&mut self, row: &[f32]) {
        let (b, d, n) = quantize_about(&self.mean, self.metric, row, self.codes.push_zeroed());
        self.qbase.push(b);
        self.qdelta.push(d);
        self.qnorm.push(n);
        if self.precision == BuildPrecision::Sq8Sym {
            self.qsum
                .push(code_sum(self.codes.row(self.codes.rows() - 1)));
        }
    }

    /// the part of a row's registration that does not read its vector: its layer, an empty list for each layer
    fn register_row(&mut self) -> (u32, usize) {
        let o = self.ids.len() as u32 - 1;
        let level = self.level_for();
        self.links.push(level);
        self.indeg.push(AtomicI32::new(0));
        if self.p.outside_draws > 0 {
            self.outside.push(AtomicU32::new(NO_ROW));
        }
        self.live.push(AtomicBool::new(false));
        self.dead.push(false);
        (o, level)
    }

    /// Adds `n` rows, `row(i)` giving the id and the vector of the i-th, and inserts them with up to `threads` threads, as Java's `insertAll`
    /// does: `min(threads, n / 256 + 1)` threads, each with one range of `ceil(n / th)` rows, in order. With one thread the rows go in one after
    /// another and the graph is the one that `add` makes; with more, the links that a row finds depend on the schedule of the threads, so
    /// two runs give two graphs (`docs/CONFORMANCE.md`, "Graphs that no build reproduces"). `tick` is called after every 32 inserts of a range
    /// and after its last partial batch, with the pace of the range and the number of threads; an error from it stops every range and is
    /// returned (the first one). `pace` is the pace of the one range of a single-threaded build, so that its count runs across calls.
    pub(crate) fn add_many<R: AsRef<[f32]>>(
        &mut self,
        n: usize,
        row: &(dyn Fn(usize) -> (i64, R) + Sync),
        stored: bool,
        threads: usize,
        pace: &mut Pace,
        tick: &(dyn Fn(&Pace, usize) -> Result<(), Error> + Sync),
    ) -> Result<(), Error> {
        self.links.reserve(n);
        let mut todo: Vec<(u32, usize)> = Vec::with_capacity(n);
        for i in 0..n {
            let (_, v) = row(i);
            let v = v.as_ref();
            if v.len() != self.dim {
                return Err(Error::Argument(format!("dim {} != {}", v.len(), self.dim)));
            }
        }
        // codes only reads its rows twice instead (below): the mean first, then the codes from the fp32 rows, one at a time
        if self.packed
            && !self.p.sq8_only
            && self.p.centered()
            && self.ids.is_empty()
            && self.mean.is_empty()
        {
            // the codes wait for the last row: the rows go into fp16 first
            let mut rows = Packed::new(true, false);
            rows.half.reserve_exact(n * self.dim);
            let mut ids = Vec::with_capacity(n);
            for i in 0..n {
                let (id, v) = row(i);
                if stored {
                    rows.put(i, v.as_ref());
                } else {
                    rows.put(i, &graph_form(self.metric, v.as_ref()));
                }
                ids.push(id);
            }
            return self.add_many_packed(&ids, rows, threads, pace, tick);
        }
        if self.packed {
            self.ids.reserve_exact(n);
            self.qbase.reserve_exact(n);
            self.qdelta.reserve_exact(n);
            self.qnorm.reserve_exact(n);
        }
        // the mean of a new segment is taken from all its rows before the first one is coded; a builder that has rows or a mean keeps it
        if self.p.centered() && self.ids.is_empty() && self.mean.is_empty() {
            let mut sum = MeanSum::new(self.dim);
            for i in 0..n {
                let (_, v) = row(i);
                if stored {
                    sum.add(v.as_ref());
                } else {
                    sum.add(&graph_form(self.metric, v.as_ref()));
                }
            }
            self.set_mean(sum.mean());
        }
        for i in 0..n {
            let (id, v) = row(i);
            let v = v.as_ref();
            let (o, level) = self.prepare_row(
                id,
                if stored {
                    v.to_vec() // unit length already: a second normalization can move the last bit of the fp16 copy
                } else {
                    graph_form(self.metric, v)
                },
            );
            todo.push((o, level));
        }
        self.insert_prepared(n, todo, threads, pace, tick)
    }

    /// `add_many` for a builder that is empty, taking the rows as one array that it keeps: `vectors` holds `ids.len()` rows of `dim` floats, in
    /// the stored form of the caller, and is made the graph form in place (what `add_many` does to a copy with `stored` false). No second
    /// copy of the rows is made, so a seal or a merge holds the rows once (issue #734). The graph is the one that `add_many` builds from the
    /// same rows, because the rows go in in the same order with the same levels.
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))]
    pub(crate) fn add_many_owned(
        &mut self,
        ids: &[i64],
        mut vectors: Vec<f32>,
        threads: usize,
        pace: &mut Pace,
        tick: &(dyn Fn(&Pace, usize) -> Result<(), Error> + Sync),
    ) -> Result<(), Error> {
        let n = ids.len();
        if self.packed || !self.ids.is_empty() || vectors.len() != n * self.dim {
            return Err(Error::Argument(
                "add_many_owned takes an empty builder and one array of dim floats a row".into(),
            ));
        }
        for row in vectors.chunks_exact_mut(self.dim.max(1)) {
            graph_form_in_place(self.metric, row);
        }
        if self.p.centered() {
            self.set_mean(mean_of(&vectors, self.dim));
        }
        self.vectors = vectors;
        self.ids.reserve_exact(n);
        if self.p.sq8 {
            self.qbase.reserve_exact(n);
            self.qdelta.reserve_exact(n);
            self.qnorm.reserve_exact(n);
        }
        self.links.reserve(n);
        let mut todo: Vec<(u32, usize)> = Vec::with_capacity(n);
        for (i, &id) in ids.iter().enumerate() {
            let (o, level) = self.prepare_row_meta(id, i);
            todo.push((o, level));
        }
        self.insert_prepared(n, todo, threads, pace, tick)
    }

    /// `add_many_owned` for a builder of `BuildPrecision::Fp16` over a segment with external vectors (issue #734): the rows come as the fp16
    /// copy that construction reads and the SQ8 codes of their fp32 graph form, both made by the caller while it read the rows, so no array of
    /// fp32 rows exists. The graph is the one that a build of `BuildPrecision::Fp16` makes from the same rows, in the same order with the
    /// same levels; the codes are those that `add_many_owned` makes.
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_many_half(
        &mut self,
        ids: &[i64],
        half: Vec<u16>,
        codes: Vec<i8>,
        base: Vec<f32>,
        delta: Vec<f32>,
        norm: Vec<f32>,
        threads: usize,
        pace: &mut Pace,
        tick: &(dyn Fn(&Pace, usize) -> Result<(), Error> + Sync),
    ) -> Result<(), Error> {
        let n = ids.len();
        let d = self.dim;
        if !self.ids.is_empty()
            || self.precision != BuildPrecision::Fp16
            || !self.p.sq8
            || half.len() != n * d
            || codes.len() != n * d
            || base.len() != n
            || delta.len() != n
            || norm.len() != n
        {
            return Err(Error::Argument(
                "add_many_half takes an empty fp16 builder with codes, and the rows of ids as fp16 and as codes".into(),
            ));
        }
        self.half = Rows::from_vec(d, half);
        self.codes = Rows::from_vec(d, codes);
        self.qbase = base;
        self.qdelta = delta;
        self.qnorm = norm;
        self.ids.reserve_exact(n);
        self.links.reserve(n);
        let mut todo: Vec<(u32, usize)> = Vec::with_capacity(n);
        for &id in ids {
            self.ids.push(id);
            let (o, level) = self.register_row();
            todo.push((o, level));
        }
        self.insert_prepared(n, todo, threads, pace, tick)
    }

    /// `add_many_owned` for a builder of `BuildPrecision::Sq8Sym` over a segment with external vectors (issue #747): the rows come as the SQ8
    /// codes of their fp32 graph form, made by the caller while it read the rows, so no array of fp32 rows (and no fp16 copy) exists. The graph
    /// is the one that `add_many_owned` builds on `Sq8Sym` from the same rows, in the same order with the same levels, and the codes are the
    /// ones it makes.
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_many_codes(
        &mut self,
        ids: &[i64],
        codes: Vec<i8>,
        base: Vec<f32>,
        delta: Vec<f32>,
        norm: Vec<f32>,
        threads: usize,
        pace: &mut Pace,
        tick: &(dyn Fn(&Pace, usize) -> Result<(), Error> + Sync),
    ) -> Result<(), Error> {
        let n = ids.len();
        let d = self.dim;
        if !self.vectors.is_empty()
            || (self.packed && !self.ids.is_empty())
            || self.precision != BuildPrecision::Sq8Sym
            || !self.p.sq8
            || codes.len() != n * d
            || base.len() != n
            || delta.len() != n
            || norm.len() != n
        {
            return Err(Error::Argument(
                "add_many_codes takes an Sq8Sym builder without fp32 rows and the rows of ids as codes"
                    .into(),
            ));
        }
        self.qsum.extend(codes.chunks_exact(d.max(1)).map(code_sum));
        if self.ids.is_empty() {
            self.codes = Rows::from_vec(d, codes);
            self.qbase = base;
            self.qdelta = delta;
            self.qnorm = norm;
        } else {
            codes
                .chunks_exact(d.max(1))
                .for_each(|c| self.codes.push(c));
            self.qbase.extend_from_slice(&base);
            self.qdelta.extend_from_slice(&delta);
            self.qnorm.extend_from_slice(&norm);
        }
        self.ids.reserve_exact(n);
        self.links.reserve(n);
        let mut todo: Vec<(u32, usize)> = Vec::with_capacity(n);
        for &id in ids {
            self.ids.push(id);
            let (o, level) = self.register_row();
            todo.push((o, level));
        }
        self.insert_prepared(n, todo, threads, pace, tick)
    }

    /// `add_many_codes` for a `new_packed` builder that is empty: the rows of `ids` as `rows` holds them, taken over, not copied
    pub(crate) fn add_many_packed(
        &mut self,
        ids: &[i64],
        rows: Packed,
        threads: usize,
        pace: &mut Pace,
        tick: &(dyn Fn(&Pace, usize) -> Result<(), Error> + Sync),
    ) -> Result<(), Error> {
        if !self.packed
            || !self.ids.is_empty()
            || rows.rows(self.dim) != ids.len()
            || rows.centered != self.p.centered()
            || rows.codes_only != self.p.sq8_only
        {
            return Err(Error::Argument(
                "add_many_packed takes an empty packed builder and the rows of ids".into(),
            ));
        }
        let mut rows = rows;
        if rows.centered {
            let mean = rows.code_about_mean(self.dim, self.metric);
            self.set_mean(mean);
        }
        self.half = Rows::from_vec(self.dim, rows.half);
        self.add_many_codes(
            ids, rows.codes, rows.base, rows.delta, rows.norm, threads, pace, tick,
        )
    }

    /// The old neighbors of the rows that the next `add_many` adds: the list of its i-th row is `rows[off[i]..off[i + 1]]`, as ordinals that
    /// the builder will have (the first added row gets the ordinal that the builder has rows now). A row not yet in the graph is skipped.
    pub(crate) fn set_warm(&mut self, off: Vec<usize>, rows: Vec<u32>) {
        self.warm = Some(Warm {
            from: self.ids.len(),
            off,
            rows,
        });
    }

    /// the old neighbors of row `o` that are in the graph, into `out`
    fn seeds_of(&self, o: u32, out: &mut Vec<u32>) {
        out.clear();
        let Some(w) = &self.warm else {
            return;
        };
        let Some(i) = (o as usize).checked_sub(w.from) else {
            return;
        };
        let (Some(&a), Some(&b)) = (w.off.get(i), w.off.get(i + 1)) else {
            return;
        };
        out.extend(w.rows[a..b].iter().copied().filter(|&x| {
            x != o && !self.dead[x as usize] && self.live[x as usize].load(Ordering::Acquire)
        }));
    }

    /// the inserts of rows that `prepare_row` has registered, with up to `threads` threads
    fn insert_prepared(
        &mut self,
        n: usize,
        todo: Vec<(u32, usize)>,
        threads: usize,
        pace: &mut Pace,
        tick: &(dyn Fn(&Pace, usize) -> Result<(), Error> + Sync),
    ) -> Result<(), Error> {
        self.fill_shift();
        let th = threads.clamp(1, n / 256 + 1);
        if th == 1 {
            let mut work = std::mem::replace(&mut self.work, Work::new());
            let r = self.insert_range(&mut work, &todo, pace, 1, tick, &AtomicBool::new(false));
            self.work = work;
            r
        } else {
            let per = n.div_ceil(th);
            let stop = AtomicBool::new(false);
            let me = &*self;
            let (first, rest) = todo.split_at(per.min(n));
            let ranges: Vec<&[(u32, usize)]> = rest.chunks(per).collect();
            let results: Vec<Result<(), Error>> = std::thread::scope(|s| {
                let stop = &stop;
                let handles: Vec<_> = ranges
                    .iter()
                    .map(|r| {
                        s.spawn(move || {
                            let mut work = Work::new();
                            me.insert_range(&mut work, r, &mut Pace::new(), th, tick, stop)
                        })
                    })
                    .collect();
                let mut out = vec![me.insert_range(
                    &mut Work::new(),
                    first,
                    &mut Pace::new(),
                    th,
                    tick,
                    stop,
                )];
                for h in handles {
                    out.push(h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)));
                }
                out
            });
            // the ranges paced themselves, each at its share of the rate from its own start; the caller's pace counts the rows too, so that
            // a later single-threaded call on the same pace (the last, smaller segment of a merge) waits for the whole of them, not only its own
            pace.inserted += n as u64;
            results.into_iter().collect()
        }
    }

    /// the inserts of one range of rows, on the calling thread; an error (or a stop that another range raised) ends it
    fn insert_range(
        &self,
        work: &mut Work,
        rows: &[(u32, usize)],
        pace: &mut Pace,
        threads: usize,
        tick: &(dyn Fn(&Pace, usize) -> Result<(), Error> + Sync),
        stop: &AtomicBool,
    ) -> Result<(), Error> {
        let fail = |e: Error| {
            stop.store(true, Ordering::Relaxed);
            Err(e)
        };
        for &(o, level) in rows {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            self.insert(work, o, level);
            pace.inserted += 1;
            if pace.inserted.is_multiple_of(32)
                && let Err(e) = tick(pace, threads)
            {
                return fail(e);
            }
        }
        if !pace.inserted.is_multiple_of(32)
            && let Err(e) = tick(pace, threads)
        {
            return fail(e);
        }
        Ok(())
    }

    /// `GraphIndex.insert`: the row `o` (its lists empty, its vector in place) is linked into the graph. With one thread nothing is deleted
    /// during the insert and the entry point never changes under it; with several, another thread can set the entry point while this walk runs,
    /// and the walks look at lists that other inserts are changing.
    fn insert(&self, work: &mut Work, o: u32, level: usize) {
        self.started.fetch_max(o as usize + 1, Ordering::Relaxed);
        let mut e = {
            let mut entry = self.entry();
            match *entry {
                Some(e) => e,
                None => {
                    *entry = Some((o, level));
                    self.live[o as usize].store(true, Ordering::Release);
                    return;
                }
            }
        };
        let q = self.probe(o);
        let mut fwd: Vec<Vec<u32>>;
        let mut first_cand0: Vec<u32>;
        loop {
            let (entry, entry_level) = e;
            let mut cur = entry;
            let cur_d = self.dist_probe(&q, cur);
            for l in (level + 1..=entry_level).rev() {
                cur = self.greedy(work, &q, cur, cur_d, l);
            }
            let top = level.min(entry_level);
            fwd = vec![Vec::new(); level + 1];
            first_cand0 = Vec::new();
            for l in (0..=top).rev() {
                let d0 = self.dist_probe(&q, cur);
                let mut ef = self.p.ef_construction as usize;
                let mut seeds = std::mem::take(&mut work.seeds);
                seeds.clear();
                if l == 0 {
                    self.seeds_of(o, &mut seeds);
                    if seeds.len() >= WARM_MIN {
                        ef = ef * WARM_FIFTHS / 5;
                    }
                }
                // the rule of DiskANN chooses from every row that the walk expanded, not only from the best `ef`: the rows on the way from the
                // entry give the long links
                work.pool = l == 0 && self.p.pruned() > 0;
                work.expanded.clear();
                self.beam_from(work, &q, cur, d0, &seeds, ef, l);
                work.pool = false;
                work.seeds = seeds;
                work.cn.clear();
                work.cd.clear();
                for i in 0..work.out_n.len() {
                    if work.out_n[i] != o {
                        work.cn.push(work.out_n[i]);
                        work.cd.push(work.out_d[i]);
                    }
                }
                if let Some(&first) = work.cn.first() {
                    cur = first;
                }
                if l == 0 && self.p.pruned() > 0 {
                    self.add_expanded(work, o);
                }
                let n = work.cn.len();
                let want = if l == 0 { self.forward_deg0() } else { self.m };
                let k = self.select(work, n, want, false);
                fwd[l] = work.sel[..k].to_vec();
                if l == 0 {
                    first_cand0 = work.cn[..n.min(8)].to_vec();
                }
            }
            if !first_cand0.is_empty() {
                break;
            }
            // the walk reached no live row (only after deletes): while the entry point that this walk began from is deleted, the new row takes its
            // place, as the first row of an empty graph does, and gets no link. An entry point that another insert has set meanwhile may lead to
            // live rows: walk from there; else go on without a candidate (the loop of `GraphIndex.insert`)
            let mut entry = self.entry();
            match *entry {
                None => {
                    *entry = Some((o, level));
                    self.live[o as usize].store(true, Ordering::Release);
                    return;
                }
                Some(cu) if cu == e && self.dead[e.0 as usize] => {
                    *entry = Some((o, level));
                    self.live[o as usize].store(true, Ordering::Release);
                    return;
                }
                Some(cu) if cu == e => break,
                Some(cu) => e = cu,
            }
        }
        // the outside entry is a link of the new row only: no reverse link goes to it. The draw takes no lock; the entry and the list are
        // written together under the lock of the new row, which is the only one held
        let y = if self.p.outside_draws > 0 {
            self.pick_outside(o, &fwd[0])
        } else {
            NO_ROW
        };
        {
            let mut own = self.write(o);
            for (l, list) in fwd.iter().enumerate() {
                let mut list = list.clone();
                if l == 0 && y != NO_ROW {
                    list.push(y);
                    self.outside[o as usize].store(y, Ordering::Relaxed);
                }
                self.set_list(o, &mut own, l, &list);
            }
        }
        self.live[o as usize].store(true, Ordering::Release);
        for (l, list) in fwd.iter().enumerate() {
            for &x in list {
                self.add_reverse(work, x, l, o);
            }
        }
        if self.indeg(o) <= 0
            && let Some(&x) = first_cand0.iter().find(|&&x| x != o)
        {
            self.force_into(x, o);
        }
        if level > e.1 {
            let mut entry = self.entry();
            if entry.is_none_or(|cu| level > cu.1) {
                *entry = Some((o, level));
            }
        }
    }

    /// the most links that a new row takes on layer 0, and that a pruned list keeps under the rule of DiskANN
    fn forward_deg0(&self) -> usize {
        match self.p.pruned() as usize {
            0 => self.m,
            r => r.min(self.max_deg0),
        }
    }

    /// merges the rows that the walk expanded and that fell out of its best `ef` into the candidates, which stay ascending
    fn add_expanded(&self, work: &mut Work, o: u32) {
        let mut expanded = std::mem::take(&mut work.expanded);
        work.new_generation();
        let candidates = std::mem::take(&mut work.cn);
        for &x in &candidates {
            work.visit(x);
        }
        work.cn = candidates;
        expanded.retain(|&(_, x)| x != o && work.visit(x));
        for &(d, x) in &expanded {
            let at = work.cd.partition_point(|&have| have <= d);
            work.cd.insert(at, d);
            work.cn.insert(at, x);
        }
        work.expanded = expanded;
    }

    /// replaces a list of row `x`, which the caller holds the lock of; layer 0 keeps the in-degree counts (`GraphIndex.setList`)
    fn set_list(&self, x: u32, node: &mut Node, layer: usize, new: &[u32]) {
        if layer == 0 {
            // a copy, because the compiler cannot compare several atomics at once
            let mut old = [0u32; MOST_SLOTS];
            let mut long = Vec::new();
            let old = self.links.zero_slice(x, node, &mut old, &mut long);
            for &v in old {
                if !contains(new, v) {
                    self.indeg[v as usize].fetch_sub(1, Ordering::Relaxed);
                }
            }
            for &v in new {
                if !contains(old, v) {
                    self.indeg[v as usize].fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        self.links.set(x, node, layer, new);
    }

    fn greedy(
        &self,
        work: &mut Work,
        q: &Probe,
        mut cur: u32,
        mut cur_d: f32,
        layer: usize,
    ) -> u32 {
        let mut moved = true;
        while moved {
            moved = false;
            // the list of the row where the pass began: a move inside the pass does not change what the pass walks over
            self.list_into(cur, layer, &mut work.nb);
            let mut next = cur;
            let mut pick = std::mem::take(&mut work.pick);
            pick.clear();
            pick.extend(
                work.nb
                    .iter()
                    .copied()
                    .filter(|&x| !(self.removed && self.dead[x as usize])),
            );
            self.dist_probe_rows(q, &pick, &mut work.dd);
            for (&x, &d) in pick.iter().zip(&work.dd) {
                if d < cur_d {
                    cur_d = d;
                    next = x;
                    moved = true;
                }
            }
            work.pick = pick;
            cur = next;
        }
        cur
    }

    /// the beam search of one layer; the best `ef` rows, ascending, in `work.out_n` and `work.out_d`
    fn beam(&self, work: &mut Work, q: &Probe, entry: u32, entry_d: f32, ef: usize, layer: usize) {
        self.beam_from(work, q, entry, entry_d, &[], ef, layer);
    }

    /// `beam` that starts from `seeds` (live rows that are in the graph) as well as from `entry`
    #[allow(clippy::too_many_arguments)]
    fn beam_from(
        &self,
        work: &mut Work,
        q: &Probe,
        entry: u32,
        entry_d: f32,
        seeds: &[u32],
        ef: usize,
        layer: usize,
    ) {
        work.new_generation();
        work.cand.clear();
        work.res.clear();
        work.visit(entry);
        work.cand.push(entry_d, entry);
        let mut nb = std::mem::take(&mut work.nb);
        if !self.dead[entry as usize] {
            work.res.push(-entry_d, entry);
        }
        if !seeds.is_empty() {
            let mut pick = std::mem::take(&mut work.pick);
            pick.clear();
            pick.extend(seeds.iter().copied().filter(|&x| work.visit(x)));
            self.dist_probe_rows(q, &pick, &mut work.dd);
            for (&x, &d) in pick.iter().zip(&work.dd) {
                work.cand.push(d, x);
                work.res.push(-d, x);
                if work.res.len() > ef {
                    work.res.pop();
                }
            }
            work.pick = pick;
        }
        while let Some((cdist, cn)) = work.cand.top() {
            work.cand.pop();
            if work.res.len() >= ef && cdist > -work.res.top().map_or(0.0, |t| t.0) {
                break;
            }
            if work.pool && !self.dead[cn as usize] {
                work.expanded.push((cdist, cn));
            }
            self.list_into(cn, layer, &mut nb);
            let mut pick = std::mem::take(&mut work.pick);
            pick.clear();
            for &x in &nb {
                if !work.visit(x) {
                    continue;
                }
                if self.dead[x as usize] && self.removed {
                    continue;
                }
                pick.push(x);
            }
            self.dist_probe_rows(q, &pick, &mut work.dd);
            for (&x, &d) in pick.iter().zip(&work.dd) {
                let gone = self.dead[x as usize];
                let worst = work.res.top().map_or(0.0, |t| -t.0);
                if work.res.len() < ef || d < worst {
                    work.cand.push(d, x);
                    // a deleted row leads the walk and is not a result
                    if !gone {
                        work.res.push(-d, x);
                        if work.res.len() > ef {
                            work.res.pop();
                        }
                    }
                }
            }
            work.pick = pick;
        }
        work.nb = nb;
        let n = work.res.len();
        work.out_n.clear();
        work.out_n.resize(n, 0);
        work.out_d.clear();
        work.out_d.resize(n, 0.0);
        for i in (0..n).rev() {
            let (key, row) = work.res.top().expect("the heap holds n entries");
            work.out_d[i] = -key;
            work.out_n[i] = row;
            work.res.pop();
        }
    }

    /// Gives `dist_from(p, row)` of the rows to `take`, in order, until it says no. Under `Sq8Sym` the rows after the first go four at a
    /// time where four are left: a candidate that fails often fails on the first, and a group that is cut short has scored up to three
    /// rows that nothing reads.
    fn dists_while(&self, p: &NodeProbe, rows: &[u32], mut take: impl FnMut(f32) -> bool) {
        let mut at = 0;
        while at < rows.len() {
            match rows[at..].first_chunk::<4>() {
                Some(&g) if at > 0 && self.precision == BuildPrecision::Sq8Sym => {
                    if !self.sym4_of_row(p.a, g).into_iter().all(&mut take) {
                        return;
                    }
                    at += 4;
                }
                _ => {
                    if !take(self.dist_from(p, rows[at])) {
                        return;
                    }
                    at += 1;
                }
            }
        }
    }

    /// The neighbor heuristic with the alpha prune over the first `n` candidates of `work.cn` (ascending by distance `work.cd`); the chosen rows
    /// go to `work.sel`. Returns how many. With alpha above 1 two passes, as `occlude_list` of DiskANN: the first keeps what alpha 1 keeps, the
    /// second fills what is left with candidates that pass at alpha. `fill` tops up with the nearest that were not chosen.
    fn select(&self, work: &mut Work, n: usize, max_m: usize, fill: bool) -> usize {
        let two = self.alpha > 1.0;
        work.sel.clear();
        work.taken.clear();
        work.taken.resize(n, false);
        work.later.clear();
        work.later.resize(n, false);
        let mut m = 0usize;
        let mut i = 0;
        while i < n && m < max_m {
            let c = work.cn[i];
            let mut ok = true;
            let mut later = two;
            let from_c = self.node_probe(c);
            let limit = work.cd[i];
            self.dists_while(&from_c, &work.sel[..m], |d| {
                if (if d >= 0.0 { d * self.alpha } else { d }) <= limit {
                    ok = false;
                    later = false;
                    return false;
                }
                if two && d <= limit {
                    ok = false;
                }
                true
            });
            if ok {
                work.sel.push(c);
                m += 1;
                work.taken[i] = true;
            } else {
                work.later[i] = later;
            }
            i += 1;
        }
        let first = m;
        let mut i = 0;
        while i < n && m < max_m {
            if work.later[i] {
                let c = work.cn[i];
                let mut ok = true;
                let from_c = self.node_probe(c);
                let limit = work.cd[i];
                self.dists_while(&from_c, &work.sel[first..m], |d| {
                    // written as `<=` and negated, so that a NaN keeps the candidate, as before
                    let occluded = (if d >= 0.0 { d * self.alpha } else { d }) <= limit;
                    ok = !occluded;
                    ok
                });
                if ok {
                    work.sel.push(c);
                    m += 1;
                    work.taken[i] = true;
                }
            }
            i += 1;
        }
        if fill {
            let mut i = 0;
            while i < n && m < max_m {
                if !work.taken[i] {
                    work.sel.push(work.cn[i]);
                    m += 1;
                }
                i += 1;
            }
        }
        m
    }

    /// the link from `x` to the new row `o` at one layer, with the prune of a full list (`GraphIndex.addReverse`)
    fn add_reverse(&self, work: &mut Work, x: u32, layer: usize, o: u32) {
        let max_deg = if layer == 0 { self.max_deg0 } else { self.m };
        // the lock of `x` is held from the read of its list to the write of the new one, and no other row's lock is taken meanwhile (Java: the
        // stripe monitor of `x`, never nested)
        let mut node = self.write(x);
        if layer >= node.layers() {
            return;
        }
        // room for the new row, so that the append below does not move the list
        let mut cur_all = Vec::with_capacity(node.list_len(layer) + 1);
        self.links.extend(x, &node, layer, &mut cur_all);
        if contains(&cur_all, o) {
            return;
        }
        // the outside entry is beyond the cap and the selection
        let out = if layer == 0 {
            self.outside_of(x)
        } else {
            NO_ROW
        };
        let cur: Vec<u32> = if out == NO_ROW {
            cur_all.clone()
        } else {
            cur_all.iter().copied().filter(|&v| v != out).collect()
        };
        if cur.len() < max_deg {
            let mut nu = cur_all;
            nu.push(o);
            self.set_list(x, &mut node, layer, &nu);
            return;
        }
        work.cn.clear();
        work.cd.clear();
        let from_x = self.node_probe(x);
        let mut rows = std::mem::take(&mut work.pick);
        rows.clear();
        rows.extend_from_slice(&cur);
        rows.push(o);
        self.dist_from_rows(&from_x, &rows, &mut work.dd);
        for i in 0..=cur.len() {
            let v = rows[i];
            let d = work.dd[i];
            // insertion sort, ascending, a new entry after the equal ones
            let mut j = work.cn.len();
            work.cn.push(v);
            work.cd.push(d);
            while j > 0 && work.cd[j - 1] > d {
                work.cd[j] = work.cd[j - 1];
                work.cn[j] = work.cn[j - 1];
                j -= 1;
            }
            work.cd[j] = d;
            work.cn[j] = v;
        }
        work.pick = rows;
        let n = work.cn.len();
        let m = if layer == 0 && self.p.pruned() > 0 {
            self.select(work, n, self.forward_deg0(), false)
        } else {
            self.select(work, n, max_deg, true)
        };
        if layer == 0 {
            self.protect(work, &cur, m);
        }
        let mut nu = work.sel[..m].to_vec();
        if out != NO_ROW {
            if self.removed && self.dead[out as usize] {
                self.outside[x as usize].store(NO_ROW, Ordering::Relaxed);
            } else {
                nu.push(out);
            }
        }
        self.set_list(x, &mut node, layer, &nu);
    }

    /// the target of the outside entry of a row, or `NO_ROW`; the caller holds the lock of the row, or no insert is running
    fn outside_of(&self, x: u32) -> u32 {
        self.outside
            .get(x as usize)
            .map_or(NO_ROW, |a| a.load(Ordering::Relaxed))
    }

    /// `GraphIndex.pickOutside`: of `outside_draws` distinct live rows other than `x`, drawn uniformly at random, the nearest to `x` that is not
    /// in `list`; `NO_ROW` when there is none. Takes no lock: it reads vectors and the marks of rows that are published
    fn pick_outside(&self, x: u32, list: &[u32]) -> u32 {
        let hi = self.started.load(Ordering::Relaxed) as i64;
        let want = self.p.outside_draws as usize;
        let mut drawn: Vec<u32> = Vec::with_capacity(want);
        let mut best = NO_ROW;
        let mut best_d = 0.0f32;
        let mut tries = 0;
        while drawn.len() < want && tries < 64 * want {
            tries += 1;
            let n = self.outside_seq.fetch_add(1, Ordering::Relaxed);
            let mut z = ((self.p.seed as u64) ^ 0x5851_F42D_4C95_7F2D)
                .wrapping_add(n.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            let v = (z as i64).rem_euclid(hi) as u32;
            if v == x
                || self.dead[v as usize]
                || !self.live[v as usize].load(Ordering::Acquire)
                || drawn.contains(&v)
            {
                continue;
            }
            drawn.push(v);
            if contains(list, v) {
                continue;
            }
            let d = self.dist_nodes(x, v);
            if best == NO_ROW || d < best_d {
                best = v;
                best_d = d;
            }
        }
        best
    }

    /// keeps an old neighbor that has no other in-edge, by swapping it for a selected neighbor with in-degree above 1
    fn protect(&self, work: &mut Work, old: &[u32], m: usize) {
        for &d in old {
            if work.sel[..m].contains(&d) || self.indeg(d) > 1 {
                continue;
            }
            for j in (0..m).rev() {
                if self.indeg(work.sel[j]) > 1 {
                    work.sel[j] = d;
                    break;
                }
            }
        }
    }

    /// makes `o` reachable through the layer 0 list of `x`: replaces an entry whose target has other in-edges, else exceeds the cap by one
    fn force_into(&self, x: u32, o: u32) {
        let mut node = self.write(x);
        let cur: Vec<u32> = self.links.zero(x, &node).collect();
        if contains(&cur, o) {
            return;
        }
        let out = self.outside_of(x);
        let nu = if cur.len().saturating_sub(usize::from(out != NO_ROW)) < self.max_deg0 {
            let mut nu = cur;
            nu.push(o);
            nu
        } else {
            match (0..cur.len())
                .rev()
                .find(|&j| cur[j] != out && self.indeg(cur[j]) > 1)
            {
                Some(r) => {
                    let mut nu = cur;
                    nu[r] = o;
                    nu
                }
                None => {
                    let mut nu = cur;
                    nu.push(o);
                    nu
                }
            }
        };
        self.set_list(x, &mut node, 0, &nu);
    }

    /// `GraphIndex.repairOrphans`: a row that no layer 0 list leads to, from the entry point, is linked from the nearest rows that are reached
    fn repair_orphans(&mut self, stop: &dyn Fn() -> bool) {
        let Some((entry, entry_level)) = *self.entry() else {
            return;
        };
        let hi = self.ids.len();
        let mut seen = vec![false; hi];
        let mut queue = vec![entry];
        seen[entry as usize] = true;
        let mut head = 0;
        while head < queue.len() {
            if head.is_multiple_of(1024) && stop() {
                return;
            }
            let u = queue[head];
            head += 1;
            if self.removed && self.dead[u as usize] {
                continue;
            }
            for v in self.list(u, 0) {
                if !seen[v as usize] {
                    seen[v as usize] = true;
                    queue.push(v);
                }
            }
        }
        let mut work = std::mem::replace(&mut self.work, Work::new());
        for o in 0..hi as u32 {
            if o.is_multiple_of(1024) && stop() {
                break;
            }
            if seen[o as usize] || self.dead[o as usize] {
                continue;
            }
            if stop() {
                break;
            }
            let q = self.probe(o);
            let d0 = self.dist_probe(&q, entry);
            let mut cur = entry;
            for l in (1..=entry_level).rev() {
                cur = self.greedy(&mut work, &q, cur, d0, l);
            }
            let d = self.dist_probe(&q, cur);
            self.beam(
                &mut work,
                &q,
                cur,
                d,
                (self.p.ef_construction as usize).min(64),
                0,
            );
            let mut linked = 0;
            let found = work.out_n.clone();
            for x in found {
                if linked >= 2 {
                    break;
                }
                if x != o && seen[x as usize] {
                    self.force_into(x, o);
                    linked += 1;
                }
            }
        }
        self.work = work;
    }

    /// `GraphIndex.consolidate` of a graph that has deleted rows: every live list that holds a deleted row is repaired from the live neighbors of
    /// the deleted ones, the entry point moves off a deleted row, and the deleted rows leave the walks.
    fn consolidate(&mut self, stop: &dyn Fn() -> bool) {
        let hi = self.ids.len();
        let mut work = std::mem::replace(&mut self.work, Work::new());
        for o in 0..hi {
            if o.is_multiple_of(128) && stop() {
                break;
            }
            if self.dead[o] {
                continue;
            }
            let layers = self.read(o as u32).layers();
            for layer in 0..layers {
                self.repair_node(&mut work, o as u32, layer);
            }
        }
        self.work = work;
        let entry = *self.entry();
        if let Some((e, _)) = entry
            && self.dead[e as usize]
        {
            // the live row of the highest layer, the first of them
            let mut best: Option<(u32, usize)> = None;
            for o in 0..hi {
                let lv = self.read(o as u32).layers() - 1;
                if !self.dead[o] && best.is_none_or(|(_, bl)| lv > bl) {
                    best = Some((o as u32, lv));
                }
            }
            *self.entry() = best;
        }
        self.removed = true;
        // the edges of the deleted rows no longer count on the rows they lead to, so that `force_into` of the orphan repair does not trust a row
        // whose only live link it is about to cut (#465; Java does this where it marks the rows removed)
        for o in 0..hi {
            if self.dead[o] {
                for v in self.list(o as u32, 0) {
                    self.indeg[v as usize].fetch_sub(1, Ordering::Relaxed);
                }
            }
        }
        self.repair_orphans(stop);
    }

    /// `GraphIndex.repairNode`: the list of `x` at one layer, when it holds a deleted row, is the live rows of the list and of the lists of its
    /// deleted rows, chosen again by the neighbor rule when they are more than the cap
    fn repair_node(&self, work: &mut Work, x: u32, layer: usize) {
        let max_deg = if layer == 0 { self.max_deg0 } else { self.m };
        let cur = self.list(x, layer);
        if !cur.iter().any(|&v| self.dead[v as usize]) {
            return;
        }
        let slot = layer == 0 && self.p.outside_draws > 0;
        let out = if slot { self.outside_of(x) } else { NO_ROW };
        let regular: Vec<u32> = if out == NO_ROW {
            cur.clone()
        } else {
            cur.iter().copied().filter(|&v| v != out).collect()
        };
        let keep = out != NO_ROW && !self.dead[out as usize];
        if slot && !keep && !regular.iter().any(|&v| self.dead[v as usize]) {
            // only the outside entry is deleted: the rest of the list stays as it is
            let y = self.pick_outside(x, &regular);
            let mut node = self.write(x);
            self.outside[x as usize].store(y, Ordering::Relaxed);
            let mut nu = regular;
            if y != NO_ROW {
                nu.push(y);
            }
            self.set_list(x, &mut node, layer, &nu);
            return;
        }
        work.new_generation();
        work.visit(x);
        if keep {
            work.visit(out);
        }
        work.cn.clear();
        work.cd.clear();
        let heal = crate::grow::repair_knobs().heal;
        if heal {
            self.shortcuts(work, x, layer, &regular);
        }
        for &v in regular.iter().filter(|_| !heal) {
            if !self.dead[v as usize] {
                if work.visit(v) {
                    work.cn.push(v);
                }
                continue;
            }
            for w in self.list(v, layer) {
                if !self.dead[w as usize] && work.visit(w) {
                    work.cn.push(w);
                }
            }
        }
        let n = work.cn.len();
        let from_x = self.node_probe(x);
        self.dist_from_rows(&from_x, &work.cn, &mut work.dd);
        work.cd.extend_from_slice(&work.dd);
        // insertion sort, ascending, stable
        for i in 1..n {
            let (d, v) = (work.cd[i], work.cn[i]);
            let mut j = i;
            while j > 0 && work.cd[j - 1] > d {
                work.cd[j] = work.cd[j - 1];
                work.cn[j] = work.cn[j - 1];
                j -= 1;
            }
            work.cd[j] = d;
            work.cn[j] = v;
        }
        let mut new = if n <= max_deg {
            work.cn[..n].to_vec()
        } else {
            let m = if layer == 0 && self.p.pruned() > 0 {
                self.select(work, n, self.forward_deg0(), false)
            } else {
                self.select(work, n, max_deg, true)
            };
            work.sel[..m].to_vec()
        };
        let mut node = self.write(x);
        if slot {
            let y = if keep {
                out
            } else {
                self.pick_outside(x, &new)
            };
            self.outside[x as usize].store(y, Ordering::Relaxed);
            if y != NO_ROW {
                new.push(y);
            }
        }
        self.set_list(x, &mut node, layer, &new);
    }

    /// Research (`TIERVEC_HEAL`): the live rows of `regular`, then the ones that a walk from its deleted rows through deleted rows alone
    /// reaches, the nearest to `x` first (Qdrant's healer, Apache-2.0, written anew). Into `work.cn`.
    fn shortcuts(&self, work: &mut Work, x: u32, layer: usize, regular: &[u32]) {
        use crate::grow::{EXPANDED, SHORTCUTS};
        let from_x = self.node_probe(x);
        let mut pending: Vec<(f32, u32)> = Vec::new();
        for &v in regular {
            if work.visit(v) {
                if self.dead[v as usize] {
                    pending.push((self.dist_from(&from_x, v), v));
                } else {
                    work.cn.push(v);
                }
            }
        }
        let mut found: Vec<(f32, u32)> = Vec::new();
        let mut expanded = 0;
        while expanded < EXPANDED {
            pending.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
            let Some((d, at)) = pending.pop() else { break };
            if found.len() >= SHORTCUTS && d > found[SHORTCUTS - 1].0 {
                break;
            }
            expanded += 1;
            for w in self.list(at, layer) {
                if !work.visit(w) {
                    continue;
                }
                let d = self.dist_from(&from_x, w);
                if self.dead[w as usize] {
                    pending.push((d, w));
                } else {
                    let i = found.partition_point(|f| f.0 <= d);
                    found.insert(i, (d, w));
                    found.truncate(SHORTCUTS);
                }
            }
        }
        work.cn.extend(found.into_iter().map(|f| f.1));
    }

    /// `GraphIndex.seal`: the arrays of a segment
    pub(crate) fn finish(self) -> Built {
        self.finish_until(&|| false)
    }

    /// `finish` with a tick in its repairs: once `stop` says true they are left out, and the caller drops what it gets.
    pub(crate) fn finish_until(mut self, stop: &dyn Fn() -> bool) -> Built {
        if self.p.flat {
            self.medoid_entry();
        }
        if self.n_dead > 0 {
            self.consolidate(stop);
        } else {
            self.repair_orphans(stop);
        }
        // the live rows, in the order in which they were added (`GraphIndex.seal`); a row that is deleted leaves, and the lists skip it
        let hi = self.ids.len();
        let gone = |o: usize| self.n_dead > 0 && self.dead[o];
        let mut map = vec![u32::MAX; hi];
        let mut n = 0usize;
        for (o, slot) in map.iter_mut().enumerate() {
            if !gone(o) {
                *slot = n as u32;
                n += 1;
            }
        }
        let mut level = vec![0u8; n];
        let mut off0 = vec![0u32; n + 1];
        // the layer 0 lists become `edges0` where they are (issue #773)
        let edges0 = self.links.take_zero(&map, &mut off0);
        let mut up_idx = vec![-1i32; n];
        let mut up_off: Vec<u32> = Vec::new();
        let mut up_edges: Vec<u32> = Vec::new();
        for o in 0..hi {
            let r = map[o];
            if r == u32::MAX {
                continue;
            }
            let r = r as usize;
            let upper = self.links.upper(o);
            level[r] = upper.len() as u8;
            if !upper.is_empty() {
                up_idx[r] = up_off.len() as i32;
                up_off.push(up_edges.len() as u32);
                for list in upper {
                    up_edges.extend(
                        list.iter()
                            .filter(|&&v| map[v as usize] != u32::MAX)
                            .map(|&v| map[v as usize]),
                    );
                    up_off.push(up_edges.len() as u32);
                }
            }
        }
        self.links = Links::new(0);
        let entry = *self.entry();
        let (entry_row, max_level) = match entry {
            Some((e, _)) if map[e as usize] != u32::MAX => (
                map[e as usize] as usize,
                level[map[e as usize] as usize] as usize,
            ),
            _ if n > 0 => {
                // no entry point: the first row of the highest layer
                let mut best = 0;
                for r in 1..n {
                    if level[r] > level[best] {
                        best = r;
                    }
                }
                (best, level[best] as usize)
            }
            _ => (0, 0),
        };
        // every array that has a row per row of the graph is compacted where it is, so no second one is made (issue #796)
        let mut half = std::mem::replace(&mut self.half, Rows::new(self.dim));
        if self.n_dead > 0 {
            if self.packed && !self.p.sq8_only {
                half.retain(|o| map[o] != u32::MAX);
            } else {
                half = Rows::new(self.dim);
            }
            let dim = self.dim;
            if !self.vectors.is_empty() {
                for o in (0..hi).filter(|&o| map[o] != u32::MAX) {
                    let to = map[o] as usize * dim;
                    self.vectors.copy_within(o * dim..(o + 1) * dim, to);
                }
                self.vectors.truncate(n * dim);
            }
            compact(&mut self.ids, &map);
            compact(&mut self.qbase, &map);
            compact(&mut self.qdelta, &map);
            compact(&mut self.qnorm, &map);
        } else if self.packed && !self.p.sq8_only {
            half.retain(|_| true); // folds the chunks that are less than half full
        }
        if self.p.sq8 {
            self.codes.retain(|o| map[o] != u32::MAX);
        }
        let (ids, vectors) = (self.ids, self.vectors);
        let sq8 = self.p.sq8.then_some(Sq8 {
            codes: self.codes,
            base: self.qbase,
            delta: self.qdelta,
            norm: self.qnorm,
            mean: self.mean,
        });
        let half = HalfWords::Heap(half);
        Built {
            one_bit: None,
            ids,
            vectors,
            half,
            level,
            off0,
            edges0,
            up_idx,
            up_off,
            up_edges,
            sq8,
            entry_row,
            max_level,
        }
    }
}

/// the layer of row number `seq`: a hash of the seed and the number, then the usual exponential draw
fn level_with(seed: i64, seq: u64, ml: f64) -> usize {
    let mut z = (seed as u64).wrapping_add(seq.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    let u = (((z >> 11) + 1) as f64) * (1.0 / 9_007_199_254_740_992.0); // (0, 1]
    ((-u.ln() * ml) as usize).min(MAX_LEVEL)
}

/// `level_with` for a graph of `m` links
pub(crate) fn level_of(seed: i64, row: u64, m: u32) -> usize {
    level_with(seed, row, 1.0 / f64::from(m.max(2)).ln())
}

#[cfg(test)]
mod tests {
    //! #465: the in-degree of a row that a deleted row links to must not count that edge when `consolidate` repairs the orphans.
    use super::*;
    use crate::kernel::SumOrder;
    use crate::quantkernel::QuantKernel;
    use crate::writer::segment_of;

    const DIM: usize = 8;

    fn vec_of(serial: u64) -> Vec<f32> {
        let mut z = serial.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x55;
        (0..DIM)
            .map(|_| {
                z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut x = z;
                x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                x ^= x >> 31;
                ((x >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
            })
            .collect()
    }

    /// the rows that a walk over the layer 0 lists reaches from the entry row
    fn reached(b: &Built) -> usize {
        let n = b.ids.len();
        let mut seen = vec![false; n];
        let mut queue = vec![b.entry_row];
        seen[b.entry_row] = true;
        let mut head = 0;
        while head < queue.len() {
            let u = queue[head];
            head += 1;
            for &v in &b.edges0[b.off0[u] as usize..b.off0[u + 1] as usize] {
                if !seen[v as usize] {
                    seen[v as usize] = true;
                    queue.push(v as usize);
                }
            }
        }
        seen.iter().filter(|s| **s).count()
    }

    #[test]
    fn a_parallel_add_many_counts_its_rows_in_the_callers_pace() {
        // a multi-threaded call leaves the caller's pace with every row it inserted, so that a later single-threaded call on the same pace
        // (a merge's last segment) is held to the rate of the whole build (CodeRabbit on #537)
        let kernel = Kernel::of(SumOrder::Scalar);
        let p = GraphParams::defaults();
        let mut b = GraphBuilder::new(DIM, Metric::L2, kernel, &p).unwrap();
        let rows: Vec<Vec<f32>> = (0..600).map(vec_of).collect();
        let mut pace = Pace::new();
        b.add_many(
            rows.len(),
            &|i| (i as i64, rows[i].as_slice()),
            false,
            3,
            &mut pace,
            &|_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(pace.inserted, 600);
        let more: Vec<Vec<f32>> = (600..700).map(vec_of).collect();
        b.add_many(
            more.len(),
            &|i| (600 + i as i64, more[i].as_slice()),
            false,
            3,
            &mut pace,
            &|_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(pace.inserted, 700);
    }

    #[test]
    fn the_outside_draw_reaches_rows_of_a_range_that_starts_high() {
        // the draw is bounded by the highest ordinal whose insert has started plus one, not by the number of started inserts: in a parallel
        // add_many the range of ordinals 750.. starts while only a few inserts have started, and a count would never draw its published rows
        // (CodeRabbit on #540). The inserts here go in the order that two ranges of a parallel build interleave them.
        let kernel = Kernel::of(SumOrder::Scalar);
        let mut p = GraphParams::defaults();
        p.m = 4;
        p.ef_construction = 24;
        p.outside_draws = 3;
        let mut b = GraphBuilder::new(DIM, Metric::L2, kernel, &p).unwrap();
        let n = 1600usize;
        let todo: Vec<(u32, usize)> = (0..n as u64)
            .map(|i| b.prepare_row(i as i64, graph_form(Metric::L2, &vec_of(i))))
            .collect();
        let mut work = Work::new();
        for k in 0..100 {
            b.insert(&mut work, todo[k].0, todo[k].1);
            b.insert(&mut work, todo[750 + k].0, todo[750 + k].1);
        }
        // 200 inserts have started, the highest ordinal is 849: a row of a later range draws from 0..850, and finds rows 750..850
        let mut high = 0;
        for _ in 0..200 {
            let y = b.pick_outside(1500, &[]);
            if y != NO_ROW && y >= 750 {
                high += 1;
            }
        }
        assert!(
            high > 0,
            "no draw reached the published rows of the high range"
        );
    }

    #[test]
    fn every_live_row_is_reachable_after_deletes_and_inserts_over_many_seeds() {
        let kernel = Kernel::of(SumOrder::Scalar);
        let mut unreached = 0;
        for seed in 0..40u64 {
            let mut p = GraphParams::defaults();
            p.m = 4;
            p.ef_construction = 24;
            p.seed = seed as i64;
            let mut b = GraphBuilder::new(DIM, Metric::L2, kernel, &p).unwrap();
            let n = 300usize;
            for id in 0..n {
                b.add(id as i64, &vec_of(seed * 10_000 + id as u64))
                    .unwrap();
            }
            let built = b.finish();
            let vers = vec![0i64; n];
            let seg = segment_of(built, DIM, Metric::L2, p, &vers, SumOrder::Scalar).unwrap();
            let mut g = GraphBuilder::from_segment(DIM, Metric::L2, kernel, &p, &seg, 0).unwrap();
            // delete about 40 percent of the rows, a different set per seed
            let mut z = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            for id in 0..n {
                z ^= z << 13;
                z ^= z >> 7;
                z ^= z << 17;
                if z % 10 < 4 {
                    g.tombstone(id as u32);
                }
            }
            for id in n..n + 20 {
                g.add(id as i64, &vec_of(seed * 10_000 + id as u64))
                    .unwrap();
            }
            let out = g.finish();
            unreached += out.ids.len() - reached(&out);
        }
        assert_eq!(unreached, 0, "rows that no walk from the entry row reaches");
    }

    #[test]
    fn the_outside_slot_gives_every_row_one_entry_beyond_the_cap_and_keeps_it_through_deletes() {
        let kernel = Kernel::of(SumOrder::Scalar);
        for seed in 0..6u64 {
            let mut p = GraphParams::defaults();
            p.m = 4;
            p.ef_construction = 24;
            p.seed = seed as i64;
            p.outside_draws = 3;
            let mut b = GraphBuilder::new(DIM, Metric::L2, kernel, &p).unwrap();
            let n = 200usize;
            for id in 0..n {
                b.add(id as i64, &vec_of(seed * 10_000 + id as u64))
                    .unwrap();
            }
            // nearly every row has an entry (not the first rows, which may find no row outside their list), and it is in its list
            let with = (0..n).filter(|&o| b.outside_of(o as u32) != NO_ROW).count();
            assert!(with >= n * 9 / 10, "seed {seed}: {with} entries");
            for o in (0..n).filter(|&o| b.outside_of(o as u32) != NO_ROW) {
                assert!(b.list(o as u32, 0).contains(&b.outside_of(o as u32)));
            }
            let built = b.finish();
            let seg =
                segment_of(built, DIM, Metric::L2, p, &vec![0i64; n], SumOrder::Scalar).unwrap();
            let mut g = GraphBuilder::from_segment(DIM, Metric::L2, kernel, &p, &seg, 0).unwrap();
            for id in (0..n).filter(|id| id % 3 == 0) {
                g.tombstone(id as u32);
            }
            for id in n..n + 20 {
                g.add(id as i64, &vec_of(seed * 10_000 + id as u64))
                    .unwrap();
            }
            let out = g.finish();
            assert_eq!(out.ids.len() - reached(&out), 0, "seed {seed}");
        }
    }

    #[test]
    fn the_in_degree_of_a_live_row_counts_only_the_edges_of_live_rows_after_consolidate() {
        let kernel = Kernel::of(SumOrder::Scalar);
        for seed in 0..10u64 {
            let mut p = GraphParams::defaults();
            p.m = 4;
            p.ef_construction = 24;
            p.seed = seed as i64;
            let mut b = GraphBuilder::new(DIM, Metric::L2, kernel, &p).unwrap();
            let n = 300usize;
            for id in 0..n {
                b.add(id as i64, &vec_of(seed * 10_000 + id as u64))
                    .unwrap();
            }
            let built = b.finish();
            let seg =
                segment_of(built, DIM, Metric::L2, p, &vec![0i64; n], SumOrder::Scalar).unwrap();
            let mut g = GraphBuilder::from_segment(DIM, Metric::L2, kernel, &p, &seg, 0).unwrap();
            for id in (0..n).filter(|id| id % 3 == 0) {
                g.tombstone(id as u32);
            }
            g.consolidate(&|| false);
            let mut count = vec![0i32; n];
            for o in 0..n {
                if !g.dead[o] {
                    for v in g.list(o as u32, 0) {
                        count[v as usize] += 1;
                    }
                }
            }
            for o in (0..n).filter(|o| !g.dead[*o]) {
                assert_eq!(g.indeg(o as u32), count[o], "seed {seed}, row {o}");
            }
        }
    }

    /// FNV-1a over the layer 0 lists, the entry row, and the codes of a build
    fn graph_hash(b: &Built) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut eat = |x: u64| {
            h ^= x;
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
        };
        for &x in &b.off0 {
            eat(u64::from(x));
        }
        for &x in &b.edges0 {
            eat(u64::from(x));
        }
        for &x in &b.up_edges {
            eat(u64::from(x));
        }
        eat(b.entry_row as u64);
        if let Some(q) = &b.sq8 {
            for &c in q.codes.iter().flatten() {
                eat(c as u8 as u64);
            }
        }
        h
    }

    fn built_with(metric: Metric, p: &GraphParams, n: usize) -> Built {
        let mut b = GraphBuilder::new(DIM, metric, Kernel::of(SumOrder::Lanes8), p).unwrap();
        for i in 0..n {
            b.add(i as i64, &vec_of(i as u64)).unwrap();
        }
        b.finish()
    }

    /// The graph of a default build (fp32 distances, SQ8 codes kept) of 400 rows in each metric. The three hashes were printed by the code
    /// of `main` before the build precision existed (issue #642), so a change in them is a change of the default build.
    #[test]
    fn the_default_build_is_the_build_of_before_the_option() {
        let mut p = GraphParams::defaults();
        p.sq8 = true;
        let got: Vec<u64> = [Metric::L2, Metric::Cosine, Metric::Dot]
            .into_iter()
            .map(|m| graph_hash(&built_with(m, &p, 400)))
            .collect();
        assert_eq!(got, DEFAULT_HASHES, "the default build changed");
    }

    const DEFAULT_HASHES: [u64; 3] = [
        3037534284707221479,
        3166369046318565926,
        10117485215852267778,
    ];

    /// The links of a merge by insertion (a copy of a segment's graph, a fifth of its rows deleted, new rows added), with the fp32 rows and
    /// packed, with and without the outside slot. The hashes were printed by the code of `main` at 5c532e78, so a change in one is a change of
    /// the links that a merge writes.
    #[test]
    fn a_merge_by_insertion_writes_the_links_of_before() {
        let mut got = Vec::new();
        for (packed, outside_draws) in [(false, 0), (false, 3), (true, 0), (true, 3)] {
            let mut p = GraphParams::defaults();
            p.m = 4; // short lists, so that they fill and are pruned
            p.sq8 = true;
            p.outside_draws = outside_draws;
            if packed {
                p.sq8_only = true;
                p.build_precision = Some(BuildPrecision::Sq8Sym);
            }
            let (metric, kernel) = (Metric::Cosine, Kernel::of(SumOrder::Lanes8));
            let new = || {
                if packed {
                    GraphBuilder::new_packed(DIM, metric, kernel, &p)
                } else {
                    GraphBuilder::new(DIM, metric, kernel, &p)
                }
            };
            let mut first = new().unwrap();
            for i in 0..600 {
                first.add(i, &vec_of(i as u64)).unwrap();
            }
            let seg =
                segment_of(first.finish(), DIM, metric, p, &[0; 600], SumOrder::Lanes8).unwrap();
            let mut b = if packed {
                GraphBuilder::from_segment_packed(DIM, metric, kernel, &p, &seg, 200)
            } else {
                GraphBuilder::from_segment(DIM, metric, kernel, &p, &seg, 200)
            }
            .unwrap();
            let mut hidden = vec![0u64; 10];
            for o in (0..600usize).step_by(5) {
                hidden[o >> 6] |= 1 << (o & 63);
            }
            b.delete_rows(&hidden);
            for i in 600..800 {
                b.add(i, &vec_of(i as u64)).unwrap();
            }
            got.push(links_hash(&b.finish()));
        }
        assert_eq!(got, MERGED_HASHES, "the links of a merge changed");
    }

    const MERGED_HASHES: [u64; 4] = [
        9763574210327351155,
        6052096482771186086,
        13317563222765412902,
        1147059283849110,
    ];

    /// `graph_hash` with the arrays of the upper layers that it leaves out
    fn links_hash(b: &Built) -> u64 {
        let mut h = graph_hash(b);
        let mut eat = |x: u64| {
            h ^= x;
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
        };
        b.level.iter().for_each(|&x| eat(u64::from(x)));
        b.up_idx.iter().for_each(|&x| eat(x as u64));
        b.up_off.iter().for_each(|&x| eat(u64::from(x)));
        h
    }

    /// every precision builds a graph that reaches every row, keeps the stored vectors and codes of the default build, and picks neighbours
    /// that mostly are the ones of the fp32 build (unit vectors of a few hundred rows: the lists agree to a large share)
    #[test]
    fn every_precision_builds_a_whole_graph_with_the_same_stored_rows() {
        let mut base = GraphParams::defaults();
        base.sq8 = true;
        for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
            let want = built_with(metric, &base, 400);
            for precision in [
                BuildPrecision::Fp16,
                BuildPrecision::Sq8,
                BuildPrecision::Sq8Sym,
            ] {
                let mut p = base;
                p.build_precision = Some(precision);
                let got = built_with(metric, &p, 400);
                assert_eq!(got.vectors, want.vectors, "{precision:?} {metric:?}");
                assert_eq!(
                    got.sq8.as_ref().unwrap().codes,
                    want.sq8.as_ref().unwrap().codes
                );
                assert_eq!(reached(&got), 400, "{precision:?} {metric:?}");
                let (mut same, mut all) = (0usize, 0usize);
                for r in 0..400 {
                    let a = &want.edges0[want.off0[r] as usize..want.off0[r + 1] as usize];
                    let b = &got.edges0[got.off0[r] as usize..got.off0[r + 1] as usize];
                    all += a.len();
                    same += a.iter().filter(|x| b.contains(x)).count();
                }
                assert!(
                    same * 10 >= all * 7,
                    "{precision:?} {metric:?}: {same} of {all} edges agree with fp32"
                );
            }
        }
    }

    /// `Sq8Sym` graphs with the two-pass rule, odd dimensions, and deleted rows. The hashes were printed by the code that scored one pair at
    /// a time (463bc22b), so the four-row kernel must give its graph, byte for byte, on every CPU.
    #[test]
    fn the_sq8_sym_build_is_the_build_of_one_pair_at_a_time() {
        let mut got = Vec::new();
        for (dim, alpha) in [(37usize, 1.0f32), (101, 1.2)] {
            for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
                let mut p = GraphParams::defaults();
                p.sq8 = true;
                p.alpha = alpha;
                p.build_precision = Some(BuildPrecision::Sq8Sym);
                let row = |i: u64| -> Vec<f32> {
                    (0..dim as u64)
                        .map(|d| vec_of(i * 131 + d / 8)[(d % 8) as usize])
                        .collect()
                };
                let mut b =
                    GraphBuilder::new(dim, metric, Kernel::of(SumOrder::Scalar), &p).unwrap();
                for i in 0..600u64 {
                    b.add(i as i64, &row(i)).unwrap();
                }
                for o in (0..600).step_by(7) {
                    b.tombstone(o);
                }
                for i in 600..900u64 {
                    b.add(i as i64, &row(i)).unwrap();
                }
                got.push(graph_hash(&b.finish()));
            }
        }
        assert_eq!(got, SYM_HASHES, "the Sq8Sym build changed");
    }

    const SYM_HASHES: [u64; 6] = [
        6298351108655688021,
        13323381826418451156,
        9337818923606993308,
        11124940541167361830,
        7692768902722790217,
        217688299831808748,
    ];

    /// the SQ8 precisions need the codes
    #[test]
    fn the_sq8_precisions_refuse_a_graph_without_codes() {
        for precision in [BuildPrecision::Sq8, BuildPrecision::Sq8Sym] {
            let mut p = GraphParams::defaults();
            p.build_precision = Some(precision);
            assert!(GraphBuilder::new(DIM, Metric::L2, Kernel::of(SumOrder::Scalar), &p).is_err());
        }
    }

    /// the symmetric distance is the distance of the decoded rows, to the rounding of the codes
    #[test]
    fn the_symmetric_distance_is_that_of_the_decoded_rows() {
        let mut p = GraphParams::defaults();
        p.sq8 = true;
        p.build_precision = Some(BuildPrecision::Sq8Sym);
        let mut b = GraphBuilder::new(DIM, Metric::L2, Kernel::of(SumOrder::Scalar), &p).unwrap();
        for i in 0..20 {
            b.add(i, &vec_of(i as u64)).unwrap();
        }
        for (x, y) in [(0u32, 1u32), (3, 7), (5, 5), (19, 2)] {
            let (vx, vy) = (b.vec(x).to_vec(), b.vec(y).to_vec());
            let exact: f32 = vx.iter().zip(&vy).map(|(a, c)| (a - c) * (a - c)).sum();
            let got = b.dist_nodes(x, y);
            assert!((got - exact).abs() < 0.02, "{x} {y}: {got} against {exact}");
        }
    }

    /// `add_many_half` builds the graph that `add_many_owned` builds on `BuildPrecision::Fp16` from the same rows, with the kernels that this CPU
    /// runs and with the portable ones (issue #734)
    #[test]
    fn the_fp16_rows_of_a_merge_build_the_graph_of_the_fp16_build() {
        for portable in [false, true] {
            for metric in [Metric::L2, Metric::Cosine] {
                let n = 600usize;
                let mut p = GraphParams::defaults();
                p.sq8 = true;
                p.build_precision = Some(BuildPrecision::Fp16);
                let ids: Vec<i64> = (0..n as i64).collect();
                let mut rows: Vec<f32> = (0..n as u64).flat_map(vec_of).collect();
                let make = || {
                    let mut b =
                        GraphBuilder::new(DIM, metric, Kernel::of(SumOrder::Scalar), &p).unwrap();
                    if portable {
                        b.qk = QuantKernel::portable();
                    }
                    b
                };
                let mut whole = make();
                whole
                    .add_many_owned(&ids, rows.clone(), 1, &mut Pace::new(), &|_, _| Ok(()))
                    .unwrap();
                // what the merge scan makes of each row: the graph form, its codes, its fp16 copy
                let (mut half, mut codes) = (Vec::new(), Vec::new());
                let (mut base, mut delta, mut norm) = (Vec::new(), Vec::new(), Vec::new());
                for row in rows.as_chunks_mut::<DIM>().0 {
                    graph_form_in_place(metric, row);
                    let at = codes.len();
                    codes.resize(at + DIM, 0);
                    let (b, d, nn) = quantize(row, &mut codes[at..]);
                    base.push(b);
                    delta.push(d);
                    norm.push(nn);
                    half.extend(row.iter().map(|&x| f32_to_f16(x)));
                }
                let mut by_half = make();
                by_half
                    .add_many_half(
                        &ids,
                        half,
                        codes,
                        base,
                        delta,
                        norm,
                        1,
                        &mut Pace::new(),
                        &|_, _| Ok(()),
                    )
                    .unwrap();
                let (a, b) = (whole.finish(), by_half.finish());
                assert_eq!(a.off0, b.off0, "portable {portable} {metric:?}");
                assert_eq!(a.edges0, b.edges0, "portable {portable} {metric:?}");
                assert_eq!(a.level, b.level);
                assert_eq!(a.entry_row, b.entry_row);
                assert!(a.sq8.as_ref().unwrap().codes == b.sq8.as_ref().unwrap().codes);
            }
        }
    }
}
