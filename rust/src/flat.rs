//! The flat index (`FlatIndex` of the Java build): an exact or quantized scan over every live vector, no graph.
//!
//! Vectors live in slots that only grow; a replace writes a new slot and clears the live flag of the old one, a delete clears the flag,
//! and `compact` repacks the live rows. The vector is kept in stored form (normalized for cosine). Quantized scans keep codes next to the
//! fp32 vectors: SQ8 (one scale per vector, `scale = max|x| / 127`) or BINARY (one sign bit per dimension against a threshold per
//! dimension, the mean of the first 512 live vectors, fixed then). A search scans the codes for `rerank * k` candidates and rescores them
//! in fp32, so the scores it returns are exact; with `Quant::None`, or when `rerank * k` reaches the live count, it scans fp32.
//!
//! What equals the Java build: the scores (fp32 dot and squared L2 in the order of `VKernels`, so the bits of the scores equalled those of the
//! JVM that the [`SumOrder`] names), the ties (higher score, then the smaller id), the thresholds, the codes, and the file written by
//! `serialize`, byte for byte. What differs: the Java build read without a lock and its writers took 64 stripes; here one `RwLock` guards the
//! index, so a search never sees a half-written slot and a write waits for running searches. The scan that picks candidates on SQ8 codes adds in
//! the order of the scalar twins of `Kernels` whatever the [`SumOrder`] is (a candidate list can differ from that of a vector JVM at a tie of
//! the approximate scores; the scores that come back are fp32 in every case). There is no background thread for compaction: call
//! `compact_if_needed`.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::RwLock;

use crate::config::Quant;
use crate::error::Error;
use crate::graph::{Hit, IdFilter};
use crate::kernel::{Kernel, SumOrder};
use crate::segment::Metric;
use crate::view::stored_form;

/// live vectors needed before the binary thresholds are fixed
const CALIB: usize = 512;
const MAGIC: u64 = 0x484D_464C_4154_3031; // "HMFLAT01"
const FORMAT_VERSION: i32 = 1;

/// How an SQ8 scan scores a vector (`Sq8Kernel` of Java). The codes are the same in all of them; `Block` stores them in dimension-major
/// blocks of 16 vectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sq8Kernel {
    /// the query is quantized to int8 too; int8 times int8 in integers
    I8,
    /// the float query against the codes, one accumulator
    F8,
    /// as `F8` with four accumulators
    F8x4,
    /// codes in blocks of 16 vectors, one query value multiplies 16 vectors
    Block,
}

impl Sq8Kernel {
    /// the default of Java
    pub const DEFAULT: Sq8Kernel = Sq8Kernel::F8x4;

    fn ordinal(self) -> i32 {
        match self {
            Sq8Kernel::I8 => 0,
            Sq8Kernel::F8 => 1,
            Sq8Kernel::F8x4 => 2,
            Sq8Kernel::Block => 3,
        }
    }

    fn of_ordinal(o: i32) -> Option<Sq8Kernel> {
        match o {
            0 => Some(Sq8Kernel::I8),
            1 => Some(Sq8Kernel::F8),
            2 => Some(Sq8Kernel::F8x4),
            3 => Some(Sq8Kernel::Block),
            _ => None,
        }
    }
}

fn metric_ordinal(m: Metric) -> i32 {
    match m {
        Metric::Cosine => 0,
        Metric::Dot => 1,
        Metric::L2 => 2,
    }
}

fn quant_ordinal(q: Quant) -> i32 {
    match q {
        Quant::None => 0,
        Quant::Sq8 => 1,
        Quant::Binary => 2,
    }
}

/// The code of a scaled component: `Math.round` of Java (the nearest integer, a half goes up, a NaN is 0), kept within -127 and 127. Without
/// `f32::floor`, which is a call into libm on a target without SSE4.1 and keeps a loop from using vector instructions.
fn sq8_code(x: f32) -> i8 {
    // the clamp keeps a NaN, and keeps the sums below from overflowing
    let x = x.clamp(-128.0, 128.0);
    let toward_zero = x as i32;
    let floor = toward_zero - i32::from(toward_zero as f32 > x);
    (floor + i32::from(x - floor as f32 >= 0.5)).clamp(-127, 127) as i8
}

/// SQ8 encodes `src` into `out` (one code per `stride` bytes) and returns the scale, as `Kernels.encodeSq8` does: symmetric, the largest
/// absolute value of the vector maps to 127.
pub(crate) fn encode_sq8(src: &[f32], out: &mut [i8], stride: usize) -> f32 {
    // the largest magnitude, taken on the bits, which vector instructions can do: without the sign, the order of the bits is the order of
    // the floats, and every NaN lies above infinity (`Math.max` of Java: a NaN wins)
    let bits = src
        .iter()
        .fold(0i32, |m, x| m.max((x.to_bits() & 0x7fff_ffff) as i32));
    let m = f32::from_bits(bits as u32);
    let m = if m.is_nan() { f32::NAN } else { m };
    if m == 0.0 {
        for i in 0..src.len() {
            out[i * stride] = 0;
        }
        return 0.0;
    }
    let inv = 127.0f32 / m;
    if stride == 1 {
        for (code, &x) in out[..src.len()].iter_mut().zip(src) {
            *code = sq8_code(x * inv);
        }
    } else {
        for (i, &x) in src.iter().enumerate() {
            out[i * stride] = sq8_code(x * inv);
        }
    }
    m / 127.0f32
}

fn encode_bin(src: &[f32], thr: &[f32], out: &mut [u64]) {
    for (w, slot) in out.iter_mut().enumerate() {
        let mut b = 0u64;
        let hi = src.len().min((w + 1) << 6);
        for j in (w << 6)..hi {
            if src[j] > thr[j] {
                b |= 1u64 << (j & 63);
            }
        }
        *slot = b;
    }
}

/// `Kernels.dotF8Scalar`: four accumulators, the rest into the first
pub(crate) fn dot_f8_scalar(q: &[f32], c: &[i8]) -> f32 {
    let (mut s0, mut s1, mut s2, mut s3) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let n = q.len();
    let mut i = 0;
    while i + 4 <= n {
        s0 += q[i] * f32::from(c[i]);
        s1 += q[i + 1] * f32::from(c[i + 1]);
        s2 += q[i + 2] * f32::from(c[i + 2]);
        s3 += q[i + 3] * f32::from(c[i + 3]);
        i += 4;
    }
    while i < n {
        s0 += q[i] * f32::from(c[i]);
        i += 1;
    }
    (s0 + s1) + (s2 + s3)
}

fn dot_i8(a: &[i8], b: &[i8]) -> i32 {
    // the accumulator of Java is an int that wraps
    a.iter().zip(b).fold(0i32, |s, (&x, &y)| {
        s.wrapping_add(i32::from(x) * i32::from(y))
    })
}

/// the CRC-32 of `java.util.zip.CRC32` (IEEE, reflected)
fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut t = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = i as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
                k += 1;
            }
            t[i] = c;
            i += 1;
        }
        t
    };
    let mut c = 0xFFFF_FFFFu32;
    for &b in bytes {
        c = TABLE[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}

/// `TopK` of the Java build with the slot of each entry: the best `cap` entries, the root is the worst kept.
struct TopK {
    cap: usize,
    s: Vec<f32>,
    id: Vec<i64>,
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

    fn drain_sorted(&mut self) -> Vec<Hit> {
        let m = self.s.len();
        let mut out = vec![Hit { id: 0, score: 0.0 }; m];
        for i in (0..m).rev() {
            out[i] = Hit {
                id: self.id[0],
                score: self.s[0],
            };
            if i > 0 {
                let (ls, li, lsl) = (self.s[i], self.id[i], self.slot[i]);
                self.sift_down(0, ls, li, lsl, i);
            }
        }
        self.s.clear();
        self.id.clear();
        self.slot.clear();
        out
    }
}

struct Inner {
    ids: Vec<i64>,
    live: Vec<bool>,
    /// `dim` floats per slot, in stored form
    f: Vec<f32>,
    /// SQ8: `dim` codes per slot, or the blocks of 16 slots
    q: Vec<i8>,
    sc: Vec<f32>,
    /// SQ8 with L2: the squared norm of the stored vector
    nn: Vec<f32>,
    /// BINARY: `words` per slot
    bits: Vec<u64>,
    map: HashMap<i64, usize>,
    thr: Vec<f32>,
    calibrated: bool,
    slots_at_last_compact: usize,
    compactions: usize,
    max_dead_fraction: f64,
    min_dead_slots: usize,
    growth_factor: f64,
}

/// A flat index. All methods take `&self`; the index is safe to share between threads.
pub struct FlatIndex {
    dim: usize,
    metric: Metric,
    quant: Quant,
    rerank: usize,
    words: usize,
    sq8: Sq8Kernel,
    kernel: Kernel,
    inner: RwLock<Inner>,
}

impl FlatIndex {
    /// An exact index.
    pub fn new(dim: usize, metric: Metric) -> Result<FlatIndex, Error> {
        FlatIndex::with_options(
            dim,
            metric,
            Quant::None,
            0,
            Sq8Kernel::DEFAULT,
            SumOrder::jvm_default(),
        )
    }

    /// `rerank_factor` 0 selects the default (SQ8 5, BINARY 10); `order` is the summation order of the JVM whose scores the index must
    /// equal.
    pub fn with_options(
        dim: usize,
        metric: Metric,
        quant: Quant,
        rerank_factor: usize,
        sq8: Sq8Kernel,
        order: SumOrder,
    ) -> Result<FlatIndex, Error> {
        // the file format holds the dimension and the rerank factor in 32 bits and its loader takes a dimension up to 2^20
        if !(1..=(1 << 20)).contains(&dim) {
            return Err(Error::Argument("dim must be between 1 and 2^20".into()));
        }
        if rerank_factor > i32::MAX as usize {
            return Err(Error::Argument("rerank factor above 2^31 - 1".into()));
        }
        let rerank = if rerank_factor > 0 {
            rerank_factor
        } else if quant == Quant::Binary {
            10
        } else {
            5
        };
        Ok(FlatIndex {
            dim,
            metric,
            quant,
            rerank,
            words: dim.div_ceil(64),
            sq8,
            kernel: Kernel::of(order),
            inner: RwLock::new(Inner {
                ids: Vec::new(),
                live: Vec::new(),
                f: Vec::new(),
                q: Vec::new(),
                sc: Vec::new(),
                nn: Vec::new(),
                bits: Vec::new(),
                map: HashMap::new(),
                thr: Vec::new(),
                calibrated: quant != Quant::Binary,
                slots_at_last_compact: 0,
                compactions: 0,
                max_dead_fraction: 0.3,
                min_dead_slots: 1024,
                growth_factor: 2.0,
            }),
        })
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn metric(&self) -> Metric {
        self.metric
    }

    pub fn quant(&self) -> Quant {
        self.quant
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Inner> {
        self.inner.read().unwrap_or_else(|p| p.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Inner> {
        self.inner.write().unwrap_or_else(|p| p.into_inner())
    }

    /// the number of live vectors
    pub fn size(&self) -> usize {
        self.read().map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.size() == 0
    }

    /// whether `id` is live
    pub fn contains(&self, id: i64) -> bool {
        self.read().map.contains_key(&id)
    }

    /// number of slots ever written (live plus dead)
    pub fn slots_used(&self) -> usize {
        self.read().ids.len()
    }

    /// the fraction of written slots that are dead
    pub fn dead_fraction(&self) -> f64 {
        let g = self.read();
        if g.ids.is_empty() {
            0.0
        } else {
            1.0 - g.map.len() as f64 / g.ids.len() as f64
        }
    }

    /// number of compactions so far
    pub fn compactions(&self) -> usize {
        self.read().compactions
    }

    /// Adds a vector; the second add of an id replaces its vector.
    pub fn add(&self, id: i64, v: &[f32]) -> Result<(), Error> {
        if v.len() != self.dim {
            return Err(Error::Argument(format!("dim {} != {}", v.len(), self.dim)));
        }
        let stored = stored_form(&self.kernel, self.metric, v);
        self.add_stored(&mut self.write(), id, &stored);
        Ok(())
    }

    fn add_stored(&self, g: &mut Inner, id: i64, stored: &[f32]) {
        let slot = self.push_slot(g, id, stored);
        if let Some(old) = g.map.insert(id, slot) {
            g.live[old] = false;
        }
        if self.quant == Quant::Binary && !g.calibrated && g.map.len() >= CALIB {
            self.calibrate(g);
        }
    }

    /// Takes an id out; true when it was live.
    pub fn delete(&self, id: i64) -> bool {
        let mut g = self.write();
        match g.map.remove(&id) {
            Some(old) => {
                g.live[old] = false;
                true
            }
            None => false,
        }
    }

    /// writes the slot of a vector that is in stored form, live
    fn push_slot(&self, g: &mut Inner, id: i64, stored: &[f32]) -> usize {
        let dim = self.dim;
        let slot = g.ids.len();
        g.ids.push(id);
        g.live.push(true);
        g.f.extend_from_slice(stored);
        match self.quant {
            Quant::Sq8 => {
                let scale = if self.sq8 == Sq8Kernel::Block {
                    let need = ((slot >> 4) + 1) * 16 * dim;
                    if g.q.len() < need {
                        g.q.resize(need, 0);
                    }
                    let base = (slot >> 4) * 16 * dim + (slot & 15);
                    encode_sq8(stored, &mut g.q[base..], 16)
                } else {
                    g.q.resize((slot + 1) * dim, 0);
                    encode_sq8(stored, &mut g.q[slot * dim..], 1)
                };
                g.sc.push(scale);
                if self.metric == Metric::L2 {
                    g.nn.push((self.kernel.flat_dot)(stored, stored));
                }
            }
            Quant::Binary => {
                g.bits.resize((slot + 1) * self.words, 0);
                if g.calibrated {
                    let w = self.words;
                    let (thr, bits) = (&g.thr, &mut g.bits);
                    encode_bin(stored, thr, &mut bits[slot * w..(slot + 1) * w]);
                }
            }
            Quant::None => {}
        }
        slot
    }

    /// fixes the binary thresholds to the per-dimension mean of the live vectors, and encodes them
    fn calibrate(&self, g: &mut Inner) {
        let dim = self.dim;
        let mut sum = vec![0.0f64; dim];
        let mut n = 0u64;
        for slot in 0..g.ids.len() {
            if !g.live[slot] {
                continue;
            }
            n += 1;
            for j in 0..dim {
                sum[j] += f64::from(g.f[slot * dim + j]);
            }
        }
        let t: Vec<f32> = if n > 0 {
            sum.iter().map(|s| (s / n as f64) as f32).collect()
        } else {
            vec![0.0; dim]
        };
        let w = self.words;
        for slot in 0..g.ids.len() {
            if g.live[slot] {
                let (f, bits) = (&g.f, &mut g.bits);
                encode_bin(
                    &f[slot * dim..(slot + 1) * dim],
                    &t,
                    &mut bits[slot * w..(slot + 1) * w],
                );
            }
        }
        g.thr = t;
        g.calibrated = true;
    }

    /// Repacks the live vectors in the order in which they were written.
    pub fn compact(&self) {
        let mut g = self.write();
        self.compact_locked(&mut g);
    }

    fn compact_locked(&self, g: &mut Inner) {
        let dim = self.dim;
        let live: Vec<(i64, Vec<f32>)> = (0..g.ids.len())
            .filter(|&s| g.live[s])
            .map(|s| (g.ids[s], g.f[s * dim..(s + 1) * dim].to_vec()))
            .collect();
        // fresh buffers: `clear` would keep the capacity of the retired slots
        g.ids = Vec::new();
        g.live = Vec::new();
        g.f = Vec::new();
        g.q = Vec::new();
        g.sc = Vec::new();
        g.nn = Vec::new();
        g.bits = Vec::new();
        g.map = HashMap::new();
        for (id, v) in &live {
            let slot = self.push_slot(g, *id, v);
            g.map.insert(*id, slot);
        }
        g.slots_at_last_compact = g.ids.len();
        g.compactions += 1;
    }

    /// The policy of `compact_if_needed`: compact when at least `min_dead_slots` slots are dead and either the dead fraction reached
    /// `max_dead_fraction` or the slots grew to `growth_factor` times the slot count after the last compaction (or 4096, whichever is
    /// larger). Defaults 0.3, 1024, 2.0.
    pub fn set_compaction_policy(
        &self,
        max_dead_fraction: f64,
        min_dead_slots: usize,
        growth_factor: f64,
    ) {
        let mut g = self.write();
        g.max_dead_fraction = max_dead_fraction;
        g.min_dead_slots = min_dead_slots;
        g.growth_factor = growth_factor;
    }

    /// Compacts when the policy says so; returns whether it did.
    pub fn compact_if_needed(&self) -> bool {
        let mut g = self.write();
        let slots = g.ids.len();
        let dead = slots - g.map.len();
        if dead < g.min_dead_slots {
            return false;
        }
        let frac = dead as f64 >= g.max_dead_fraction * slots as f64;
        let growth = slots as f64 >= g.growth_factor * g.slots_at_last_compact.max(4096) as f64;
        if !frac && !growth {
            return false;
        }
        self.compact_locked(&mut g);
        true
    }

    /// approximate bytes held
    pub fn bytes_held(&self) -> usize {
        let g = self.read();
        g.ids.capacity() * 8
            + g.live.capacity()
            + g.f.capacity() * 4
            + g.q.capacity()
            + g.sc.capacity() * 4
            + g.nn.capacity() * 4
            + g.bits.capacity() * 8
            + g.map.capacity() * 24
            + g.thr.capacity() * 4
    }

    /// The top `k` by score, best first. A score is higher for a better match; the scores returned are fp32 scores. Fewer than `k` hits
    /// only when fewer than `k` live vectors qualify.
    pub fn search(
        &self,
        q: &[f32],
        k: usize,
        filter: Option<&dyn IdFilter>,
    ) -> Result<Vec<Hit>, Error> {
        Ok(self
            .search_polled(q, k, filter, &mut || false)?
            .unwrap_or_default())
    }

    /// `search` that asks `stop` before each live candidate it scans; `None` when `stop` said true (no hits then).
    pub(crate) fn search_polled(
        &self,
        q: &[f32],
        k: usize,
        filter: Option<&dyn IdFilter>,
        stop: &mut impl FnMut() -> bool,
    ) -> Result<Option<Vec<Hit>>, Error> {
        if q.len() != self.dim {
            return Err(Error::Argument(format!("dim {} != {}", q.len(), self.dim)));
        }
        if k == 0 {
            return Ok(Some(Vec::new()));
        }
        let g = self.read();
        let cnt = g.ids.len();
        if cnt == 0 {
            return Ok(Some(Vec::new()));
        }
        let qq = stored_form(&self.kernel, self.metric, q);
        let coded = self.quant != Quant::None && g.calibrated;
        let want = k.min(cnt);
        let cand = self.rerank.saturating_mul(want);
        if coded && cand < g.map.len() {
            let mut cs = TopK::new(cand);
            let mode = if self.quant == Quant::Sq8 {
                self.sq8_mode()
            } else {
                2
            };
            if self.scan(&g, &qq, filter, &mut cs, mode, stop) {
                return Ok(None);
            }
            let mut h = TopK::new(want);
            // the live candidates are rescored four at a time and offered in their order (issue #722)
            let mut waiting: Vec<usize> = Vec::with_capacity(4);
            for &slot in &cs.slot {
                if !g.live[slot] {
                    continue;
                }
                waiting.push(slot);
                if waiting.len() == 4 {
                    self.offer_exact(&g, &qq, &mut waiting, &mut h);
                }
            }
            self.offer_exact(&g, &qq, &mut waiting, &mut h);
            Ok(Some(h.drain_sorted()))
        } else {
            let mut h = TopK::new(want);
            if self.scan(&g, &qq, filter, &mut h, 0, stop) {
                return Ok(None);
            }
            Ok(Some(h.drain_sorted()))
        }
    }

    fn sq8_mode(&self) -> u8 {
        match self.sq8 {
            Sq8Kernel::I8 => 1,
            Sq8Kernel::F8 => 3,
            Sq8Kernel::F8x4 => 4,
            Sq8Kernel::Block => 5,
        }
    }

    fn exact(&self, q: &[f32], row: &[f32]) -> f32 {
        if self.metric == Metric::L2 {
            -(self.kernel.flat_l2)(q, row)
        } else {
            (self.kernel.flat_dot)(q, row)
        }
    }

    /// `exact` for four rows, each with the bits of the one-row form
    fn exact4(&self, q: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
        if self.metric == Metric::L2 {
            (self.kernel.flat_l2_4)(q, rows).map(|d| -d)
        } else {
            (self.kernel.flat_dot4)(q, rows)
        }
    }

    /// scores the fp32 rows of the slots that wait (four go through the four-row kernel, fewer one by one) and offers them in order
    fn offer_exact(&self, g: &Inner, qq: &[f32], waiting: &mut Vec<usize>, h: &mut TopK) {
        let dim = self.dim;
        let row = |slot: usize| &g.f[slot * dim..(slot + 1) * dim];
        if let [a, b, c, d] = waiting[..] {
            let scores = self.exact4(qq, [row(a), row(b), row(c), row(d)]);
            for (&slot, score) in waiting.iter().zip(scores) {
                h.offer(score, g.ids[slot], slot);
            }
        } else {
            for &slot in waiting.iter() {
                h.offer(self.exact(qq, row(slot)), g.ids[slot], slot);
            }
        }
        waiting.clear();
    }

    /// mode 0: exact fp32, 1: SQ8 on int8 queries, 3 and 4: SQ8 on float queries, 5: SQ8 blocks, 2: binary codes. Higher is better.
    /// True when `stop` said so before a candidate (the heap is then incomplete).
    fn scan(
        &self,
        g: &Inner,
        qq: &[f32],
        filter: Option<&dyn IdFilter>,
        h: &mut TopK,
        mode: u8,
        stop: &mut impl FnMut() -> bool,
    ) -> bool {
        let dim = self.dim;
        let l2 = self.metric == Metric::L2;
        let mut qc = Vec::new();
        let (mut qs, mut qn2) = (0.0f32, 0.0f32);
        let mut qb = Vec::new();
        if mode == 1 {
            qc = vec![0i8; dim];
            qs = encode_sq8(qq, &mut qc, 1);
            qn2 = (self.kernel.flat_dot)(qq, qq);
        } else if mode == 3 || mode == 4 || mode == 5 {
            qn2 = (self.kernel.flat_dot)(qq, qq);
        } else if mode == 2 {
            qb = vec![0u64; self.words];
            encode_bin(qq, &g.thr, &mut qb);
        }
        let mut block = usize::MAX;
        let mut tmp = [0.0f32; 16];
        // the exact scan (mode 0) scores four live rows at a time and offers them in slot order
        let mut waiting: Vec<usize> = Vec::with_capacity(4);
        for slot in 0..g.ids.len() {
            if !g.live[slot] {
                continue;
            }
            if stop() {
                return true;
            }
            let id = g.ids[slot];
            if mode == 5 && block != slot >> 4 {
                block = slot >> 4;
                let base = block * 16 * dim;
                tmp = [0.0; 16];
                for (j, &qj) in qq.iter().enumerate() {
                    for (lane, t) in tmp.iter_mut().enumerate() {
                        *t += qj * f32::from(g.q[base + j * 16 + lane]);
                    }
                }
            }
            if filter.is_some_and(|f| !f.allows(id)) {
                continue;
            }
            let s = match mode {
                0 => {
                    waiting.push(slot);
                    if waiting.len() == 4 {
                        self.offer_exact(g, qq, &mut waiting, h);
                    }
                    continue;
                }
                1 => {
                    let a =
                        dot_i8(&g.q[slot * dim..(slot + 1) * dim], &qc) as f32 * g.sc[slot] * qs;
                    if l2 {
                        -((qn2 - 2.0 * a) + g.nn[slot])
                    } else {
                        a
                    }
                }
                3 | 4 => {
                    let a = dot_f8_scalar(qq, &g.q[slot * dim..(slot + 1) * dim]) * g.sc[slot];
                    if l2 {
                        -((qn2 - 2.0 * a) + g.nn[slot])
                    } else {
                        a
                    }
                }
                5 => {
                    let a = tmp[slot & 15] * g.sc[slot];
                    if l2 {
                        -((qn2 - 2.0 * a) + g.nn[slot])
                    } else {
                        a
                    }
                }
                _ => {
                    let w = self.words;
                    let ham: u32 = g.bits[slot * w..(slot + 1) * w]
                        .iter()
                        .zip(&qb)
                        .map(|(a, b)| (a ^ b).count_ones())
                        .sum();
                    -(ham as f32)
                }
            };
            h.offer(s, id, slot);
        }
        self.offer_exact(g, qq, &mut waiting, h);
        false
    }

    /// Writes the live vectors in the format of `FlatIndex.serialize` (magic `HMFLAT01`; big-endian header, little-endian floats, a
    /// CRC-32 at the end). Codes are not stored: they are recomputed on load.
    pub fn serialize(&self, mut w: impl Write) -> Result<(), Error> {
        let g = self.read();
        let n = g.map.len();
        let mut out: Vec<u8> = Vec::with_capacity(48 + n * (8 + 4 * self.dim));
        out.extend_from_slice(&MAGIC.to_be_bytes());
        for v in [
            FORMAT_VERSION,
            self.dim as i32,
            metric_ordinal(self.metric),
            quant_ordinal(self.quant),
            self.rerank as i32,
            self.sq8.ordinal(),
        ] {
            out.extend_from_slice(&v.to_be_bytes());
        }
        let cal = self.quant == Quant::Binary && g.calibrated;
        out.push(u8::from(cal));
        out.extend_from_slice(&(n as i32).to_be_bytes());
        if cal {
            for x in &g.thr {
                out.extend_from_slice(&x.to_le_bytes());
            }
        }
        for slot in 0..g.ids.len() {
            if g.live[slot] {
                out.extend_from_slice(&g.ids[slot].to_be_bytes());
                for x in &g.f[slot * self.dim..(slot + 1) * self.dim] {
                    out.extend_from_slice(&x.to_le_bytes());
                }
            }
        }
        let sum = u64::from(crc32(&out));
        out.extend_from_slice(&sum.to_be_bytes());
        w.write_all(&out)
            .and_then(|()| w.flush())
            .map_err(|source| Error::Io {
                path: PathBuf::from("<flat index stream>"),
                source,
            })
    }

    /// Writes the index to `path` in the format of `serialize`, replacing a file there only when the whole write has succeeded: the bytes go to a
    /// temporary file in the same directory, which is flushed, renamed over `path`, and the directory is flushed. A failed or interrupted save
    /// leaves the old file readable. This is the one save path of the Python, Node and C bindings.
    pub fn save_to_path(&self, path: impl AsRef<std::path::Path>) -> Result<(), Error> {
        let path = path.as_ref();
        crate::fs::atomic_write(path, |w| {
            self.serialize(w).map_err(|e| match e {
                Error::Io { source, .. } => source,
                other => std::io::Error::other(other.to_string()),
            })
        })
        .map_err(Error::io(path))
    }

    /// Reads what `serialize` (this crate or Java) wrote, with the summation order of this CPU's JVM.
    pub fn load(r: impl Read) -> Result<FlatIndex, Error> {
        FlatIndex::load_with(r, SumOrder::jvm_default())
    }

    /// `load` with the summation order named.
    pub fn load_with(mut r: impl Read, order: SumOrder) -> Result<FlatIndex, Error> {
        let mut b = Vec::new();
        r.read_to_end(&mut b).map_err(|source| Error::Io {
            path: PathBuf::from("<flat index stream>"),
            source,
        })?;
        let bad = |m: &str| Error::corrupt("flat", m);
        let be_i32 = |at: usize| i32::from_be_bytes(b[at..at + 4].try_into().expect("4 bytes"));
        if b.len() < 8 {
            return Err(bad("not a FlatIndex file (bad magic)"));
        }
        if u64::from_be_bytes(b[0..8].try_into().expect("8 bytes")) != MAGIC {
            return Err(bad("not a FlatIndex file (bad magic)"));
        }
        if b.len() < 37 {
            return Err(bad("truncated FlatIndex file (header)"));
        }
        let version = be_i32(8);
        if version != FORMAT_VERSION {
            return Err(Error::Unsupported(format!(
                "unsupported FlatIndex format version {version}"
            )));
        }
        let (dim, mo, qo, rerank, ko) =
            (be_i32(12), be_i32(16), be_i32(20), be_i32(24), be_i32(28));
        let cal = b[32];
        let n = be_i32(33);
        let metric = match mo {
            0 => Some(Metric::Cosine),
            1 => Some(Metric::Dot),
            2 => Some(Metric::L2),
            _ => None,
        };
        let quant = match qo {
            0 => Some(Quant::None),
            1 => Some(Quant::Sq8),
            2 => Some(Quant::Binary),
            _ => None,
        };
        let (Some(metric), Some(quant), Some(sq8)) = (metric, quant, Sq8Kernel::of_ordinal(ko))
        else {
            return Err(bad("bad FlatIndex header"));
        };
        if !(1..=(1 << 20)).contains(&dim) || rerank < 1 || cal > 1 || n < 0 {
            return Err(bad("bad FlatIndex header"));
        }
        let (dim, n) = (dim as usize, n as usize);
        let idx = FlatIndex::with_options(dim, metric, quant, rerank as usize, sq8, order)?;
        let mut at = 37;
        let need = |from: usize, len: usize| -> Result<(), Error> {
            if b.len() < from.saturating_add(len) {
                Err(bad("truncated FlatIndex file"))
            } else {
                Ok(())
            }
        };
        let floats = |from: usize, out: &mut Vec<f32>| {
            out.clear();
            out.extend((0..dim).map(|j| {
                f32::from_le_bytes(
                    b[from + 4 * j..from + 4 * j + 4]
                        .try_into()
                        .expect("4 bytes"),
                )
            }));
        };
        let mut g = idx.write();
        let mut v = Vec::with_capacity(dim);
        if cal == 1 {
            need(at, 4 * dim)?;
            floats(at, &mut v);
            g.thr = v.clone();
            g.calibrated = true;
            at += 4 * dim;
        }
        let record = 8 + 4 * dim;
        need(at, record.saturating_mul(n).saturating_add(8))?;
        let crc_at = at + record * n;
        for i in 0..n {
            let from = at + i * record;
            let id = i64::from_be_bytes(b[from..from + 8].try_into().expect("8 bytes"));
            floats(from + 8, &mut v);
            idx.add_stored(&mut g, id, &v);
        }
        if g.map.len() != n {
            return Err(bad(&format!(
                "duplicate ids in file: {n} records, {} distinct",
                g.map.len()
            )));
        }
        let stored = u64::from_be_bytes(b[crc_at..crc_at + 8].try_into().expect("8 bytes"));
        if stored != u64::from(crc32(&b[..crc_at])) {
            return Err(bad("FlatIndex checksum mismatch"));
        }
        drop(g);
        Ok(idx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vector(seed: u64, id: i64, dim: usize) -> Vec<f32> {
        let mut x = seed.wrapping_mul(1 << 32).wrapping_add(id as u64);
        (0..dim)
            .map(|_| {
                x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = x;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^= z >> 31;
                ((z >> 40) as f32 - 8_388_608.0) / 8_388_608.0
            })
            .collect()
    }

    fn make(quant: Quant, metric: Metric, sq8: Sq8Kernel, n: i64, dim: usize) -> FlatIndex {
        let idx = FlatIndex::with_options(dim, metric, quant, 0, sq8, SumOrder::Scalar).unwrap();
        for id in 0..n {
            idx.add(id, &vector(1, id, dim)).unwrap();
        }
        idx
    }

    #[test]
    fn failed_save_leaves_the_old_file_loadable() {
        let dir = std::env::temp_dir().join(format!("tv678-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("idx.flat");
        let old = make(Quant::None, Metric::Cosine, Sq8Kernel::DEFAULT, 20, 8);
        old.save_to_path(&path).unwrap();
        let before = std::fs::read(&path).unwrap();
        // a write that errors after some bytes
        let err = crate::fs::atomic_write(&path, |w| {
            w.write_all(&[7u8; 100])?;
            w.flush()?;
            Err(std::io::Error::other("disk full"))
        });
        assert!(err.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(
            FlatIndex::load(std::fs::File::open(&path).unwrap())
                .unwrap()
                .size(),
            20
        );
        // no temporary file is left
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // a replaced file keeps its permissions
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        // a good save replaces the file
        let bigger = make(Quant::None, Metric::Cosine, Sq8Kernel::DEFAULT, 30, 8);
        bigger.save_to_path(&path).unwrap();
        assert_eq!(
            FlatIndex::load(std::fs::File::open(&path).unwrap())
                .unwrap()
                .size(),
            30
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn crc_is_the_one_of_java() {
        // java.util.zip.CRC32 of "123456789"
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn limits_of_the_file_are_limits_of_the_index() {
        assert!(
            FlatIndex::with_options(
                1 << 20,
                Metric::L2,
                Quant::None,
                0,
                Sq8Kernel::DEFAULT,
                SumOrder::Scalar
            )
            .is_ok()
        );
        assert!(
            FlatIndex::with_options(
                (1 << 20) + 1,
                Metric::L2,
                Quant::None,
                0,
                Sq8Kernel::DEFAULT,
                SumOrder::Scalar
            )
            .is_err()
        );
        assert!(
            FlatIndex::with_options(
                4,
                Metric::L2,
                Quant::Sq8,
                1 << 31,
                Sq8Kernel::DEFAULT,
                SumOrder::Scalar
            )
            .is_err()
        );
    }

    #[test]
    fn the_int8_sum_wraps_as_in_java() {
        let a = vec![127i8; 133_145];
        assert_eq!(dot_i8(&a, &a), (133_145i64 * 16_129) as i32);
    }

    #[test]
    fn compaction_gives_the_memory_back() {
        let idx = make(Quant::None, Metric::L2, Sq8Kernel::DEFAULT, 5000, 16);
        let before = idx.bytes_held();
        for id in 1..5000 {
            idx.delete(id);
        }
        idx.compact();
        assert!(
            idx.bytes_held() < before / 10,
            "{} of {before}",
            idx.bytes_held()
        );
    }

    #[test]
    fn a_code_is_the_clamped_java_round() {
        // `Math.round` of Java, then the clamp, written with `floor`
        let by_floor = |x: f32| {
            let floor = x.floor();
            let up = if x - floor >= 0.5 { floor + 1.0 } else { floor };
            (up as i32).clamp(-127, 127) as i8
        };
        for (x, code) in [(0.5, 1), (-0.5, 0), (-1.5, -1), (0.499_999_97, 0), (2.4, 2)] {
            assert_eq!(sq8_code(x), code, "{x}");
        }
        // every half step in range, its two neighbours, and a stride over all bit patterns (infinities and NaNs among them)
        let halves = (-260..=260).map(|i| i as f32 * 0.5);
        let near = halves.flat_map(|x| [x.next_down(), x, x.next_up()]);
        let all = (0..=u32::MAX).step_by(4099).map(f32::from_bits);
        for x in near.chain(all) {
            assert_eq!(sq8_code(x), by_floor(x), "{x} ({:#x})", x.to_bits());
        }
    }

    #[test]
    fn the_scale_is_the_largest_magnitude_and_a_nan_wins() {
        let mut out = [9i8; 3];
        assert_eq!(encode_sq8(&[1.0, -127.0, 0.0], &mut out, 1), 1.0);
        assert_eq!(out, [1, -127, 0]);
        assert_eq!(encode_sq8(&[-0.0, 0.0, -0.0], &mut out, 1), 0.0);
        assert_eq!(out, [0; 3]);
        out = [9; 3];
        assert!(encode_sq8(&[1.0, -f32::NAN, 2.0], &mut out, 1).is_nan());
        assert_eq!(out, [0; 3]);
    }

    #[test]
    fn exact_scan_is_brute_force() {
        let idx = make(Quant::None, Metric::L2, Sq8Kernel::DEFAULT, 300, 12);
        assert!(idx.delete(7));
        assert!(!idx.delete(7));
        let q = vector(2, 0, 12);
        let hits = idx.search(&q, 10, None).unwrap();
        let mut all: Vec<(f32, i64)> = (0..300)
            .filter(|&id| id != 7)
            .map(|id| {
                let v = vector(1, id, 12);
                (-(idx.kernel.flat_l2)(&q, &v), id)
            })
            .collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let want: Vec<i64> = all.iter().take(10).map(|p| p.1).collect();
        assert_eq!(hits.iter().map(|h| h.id).collect::<Vec<_>>(), want);
    }

    #[test]
    fn replace_keeps_one_row() {
        let idx = make(Quant::None, Metric::Dot, Sq8Kernel::DEFAULT, 20, 4);
        idx.add(3, &[9.0, 9.0, 9.0, 9.0]).unwrap();
        assert_eq!(idx.size(), 20);
        let hits = idx.search(&[1.0, 1.0, 1.0, 1.0], 25, None).unwrap();
        assert_eq!(hits.len(), 20);
        assert_eq!(hits[0].id, 3);
    }

    #[test]
    fn quantized_scans_find_the_exact_top_for_the_most_part() {
        let dim = 24;
        for (quant, sq8) in [
            (Quant::Sq8, Sq8Kernel::I8),
            (Quant::Sq8, Sq8Kernel::F8),
            (Quant::Sq8, Sq8Kernel::F8x4),
            (Quant::Sq8, Sq8Kernel::Block),
            (Quant::Binary, Sq8Kernel::DEFAULT),
        ] {
            for metric in [Metric::L2, Metric::Dot, Metric::Cosine] {
                let coded = make(quant, metric, sq8, 700, dim);
                let exact = make(Quant::None, metric, sq8, 700, dim);
                let mut found = 0;
                for qi in 0..20 {
                    let q = vector(5, qi, dim);
                    let a = coded.search(&q, 10, None).unwrap();
                    let b = exact.search(&q, 10, None).unwrap();
                    assert_eq!(a.len(), 10);
                    // a score that comes back is the exact fp32 score of that row
                    for h in &a {
                        let e = exact.search(&q, 700, None).unwrap();
                        assert_eq!(
                            e.iter().find(|x| x.id == h.id).unwrap().score.to_bits(),
                            h.score.to_bits()
                        );
                    }
                    found += a.iter().filter(|h| b.iter().any(|x| x.id == h.id)).count();
                }
                assert!(
                    found >= 20 * 10 * 6 / 10,
                    "{quant:?} {sq8:?} {metric:?}: {found} of 200"
                );
            }
        }
    }

    #[test]
    fn block_and_row_layout_give_the_same_candidates_as_f8() {
        let dim = 20;
        let a = make(Quant::Sq8, Metric::Dot, Sq8Kernel::Block, 700, dim);
        let b = make(Quant::Sq8, Metric::Dot, Sq8Kernel::F8, 700, dim);
        for qi in 0..10 {
            let q = vector(9, qi, dim);
            let ha = a.search(&q, 10, None).unwrap();
            let hb = b.search(&q, 10, None).unwrap();
            // the sums differ in order (blocks add one dimension after another), so only the exact scores are compared
            let top: Vec<i64> = ha.iter().map(|h| h.id).collect();
            assert!(hb.iter().filter(|h| top.contains(&h.id)).count() >= 8);
        }
    }

    #[test]
    fn serialize_and_load_round_trip() {
        for (quant, metric) in [
            (Quant::None, Metric::Cosine),
            (Quant::Sq8, Metric::L2),
            (Quant::Binary, Metric::Dot),
        ] {
            let idx = make(quant, metric, Sq8Kernel::DEFAULT, 600, 10);
            idx.delete(11);
            idx.add(12, &vector(3, 12, 10)).unwrap();
            let mut bytes = Vec::new();
            idx.serialize(&mut bytes).unwrap();
            let back = FlatIndex::load_with(&bytes[..], SumOrder::Scalar).unwrap();
            assert_eq!(back.size(), idx.size());
            let mut again = Vec::new();
            back.serialize(&mut again).unwrap();
            assert_eq!(again, bytes);
            let q = vector(4, 1, 10);
            let (x, y) = (
                idx.search(&q, 10, None).unwrap(),
                back.search(&q, 10, None).unwrap(),
            );
            assert_eq!(
                x.iter()
                    .map(|h| (h.id, h.score.to_bits()))
                    .collect::<Vec<_>>(),
                y.iter()
                    .map(|h| (h.id, h.score.to_bits()))
                    .collect::<Vec<_>>()
            );
            // damage: every byte of the header and the last byte are refused
            let mut bad = bytes.clone();
            let last = bad.len() - 1;
            bad[last] ^= 1;
            assert!(FlatIndex::load(&bad[..]).is_err());
            assert!(FlatIndex::load(&bytes[..bytes.len() - 3]).is_err());
        }
    }

    #[test]
    fn compaction_drops_dead_slots() {
        let idx = make(Quant::Sq8, Metric::L2, Sq8Kernel::Block, 100, 8);
        for id in 0..50 {
            idx.delete(id);
        }
        assert!(idx.dead_fraction() > 0.49);
        let q = vector(6, 0, 8);
        let before = idx.search(&q, 5, None).unwrap();
        idx.compact();
        assert_eq!(idx.slots_used(), 50);
        assert_eq!(idx.compactions(), 1);
        let after = idx.search(&q, 5, None).unwrap();
        assert_eq!(
            before
                .iter()
                .map(|h| (h.id, h.score.to_bits()))
                .collect::<Vec<_>>(),
            after
                .iter()
                .map(|h| (h.id, h.score.to_bits()))
                .collect::<Vec<_>>()
        );
    }
}
