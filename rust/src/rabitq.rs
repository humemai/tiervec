//! RaBitQ codes of 1, 2 and 4 bits per dimension (issue #74, #164), with a per-row distance estimator and its error bound.
//!
//! Borrowed from RaBitQ (Gao and Long, SIGMOD 2024, arXiv 2405.12497) and extended RaBitQ (Gao et al., SIGMOD 2025, arXiv 2409.09913), read in
//! `VectorDB-NTU/RaBitQ-Library` (Apache-2.0), commit `68724b362c34fa9e27bab00708735a5195024845`: `src/core/rabitq_impl.cpp`
//! (`one_bit::one_bit_code_with_factor_into`, `code_factor_terms`, `ex_bits::event_sweep`, `ex_bits_code`), `include/rabitqlib/core/estimator.hpp`
//! (`split_single_estdist`, `xy_single_full_dist`), `src/core/query.cpp` (the 4-bit query of the 1-bit estimator). `THIRD_PARTY.md` has the row.
//! Nothing is copied: the code below is written from those files and the papers, and it differs where tiervec's walk needs it to.
//!
//! What a row is. The caller picks a centroid `c` (the mean of the rows, or zero). A row `x` is the residual `r = x - c`, its norm `nr`, and a
//! code of the rotated unit residual `o' = P r / nr`, where `P` is a seeded orthogonal transform (random signs, a Walsh-Hadamard transform of
//! 64 coordinates, and a permutation, four times; `O(D log 64)`, no matrix is stored). The code of `B` bits per dimension is the integer
//! `u` in `0..2^B`: the sign of `o'` is the top bit, and the magnitude is quantized to the `B - 1` bits below it at the scale that maximizes the
//! cosine of the code with `o'` (the exact event sweep of the library, so no table of constants). The code value is `x_bar = u - (2^B - 1) / 2`,
//! and `kappa = <x_bar, o'>`. For a query `q`, with `qr = q - t c` and `q' = P qr` (`t` is 1 for L2; for a dot product see below):
//!
//! ```text
//! <r / nr, qr> ~ <x_bar, q'> / kappa        (unbiased; the error is of order |qr| * sqrt((|x_bar|^2 / kappa^2 - 1) / (D - 1)))
//! L2 distance^2  = nr^2 + |qr|^2 - 2 nr <r / nr, qr>        dot product = <c, q> + t <r, c> + nr <r / nr, qr>
//! ```
//!
//! A dot product is exact in `t` for every `t`, because `<r, c>` is stored, so `t` is free. It is `<q, c> / <c, c>`, which makes `|qr|`, and with
//! it the error, the smallest: the error follows the part of the query that the centroid does not carry. With `t = 1` it follows `|q - c|`,
//! which is mostly the centroid when the rows are longer than the queries (inner-product data that is not normalized), and the codes then
//! rank almost at random.
//!
//! The error bound is `1.9` (the `kConstEpsilon` of the library) times that error order, so a bound holds for about 94 in 100 pairs of a row and a
//! query at one bit and for more at more bits (a probabilistic bound, as in the library, not a certain one). The library scales its 1-bit
//! factor by `2^-(B-1)` for the extended bits; here the factor is computed from the code of `B` bits itself, the same formula.
//!
//! The per-row cost, and where it differs from the library. One row is one stride of `D * B / 8` bytes and 16 bytes of factors, scored on its
//! own at the walk: the FastScan layout of the library needs 32 rows of one block in one table lookup, and the graph walk reaches rows by
//! id, so it is not used. The query is quantized once to 4 bits (1-bit codes, as the library does) or 8 bits (2 and 4 bits), so that
//! every kernel is an integer sum: the same value in every form, and the float steps after it are the same code for all of them.
//!
//! Layout of the code (all forms read it, `D` is a multiple of 64):
//! * 1 bit: bit `d % 8` of byte `d / 8` is the sign of dimension `d`. The query is 4 planes of the same layout (plane `k` is bit `k` of the
//!   4-bit query, one after the other).
//! * 2 bits: a block of 64 dimensions is 16 bytes; byte `j` holds the dimensions `j`, `j + 16`, `j + 32` and `j + 48` in bit pairs 0 to 3.
//! * 4 bits: a block of 64 dimensions is 32 bytes; byte `j` holds the dimension `j` in the low nibble and `j + 32` in the high nibble.
//!
//! Forms, picked once per quantizer: x86-64 AVX2 (nibble-table popcount for 1 bit; `vpmaddubsw` and `vpmaddwd` for 2 and 4 bits, whose pair
//! sums are at most `2 * 255 * 15`, no saturation), AVX-VNNI and AVX-512 VNNI (`vpdpbusd` for 2 and 4 bits: four byte products into each `i32`
//! lane, exact), aarch64 NEON (`vcnt` for 1 bit) and NEON `udot` (feature `dotprod`, for 2 and 4 bits), and
//! the portable form. `TIERVEC_QUANT_KERNEL=portable` forces the portable form, as for the build kernels of `quantkernel.rs`.

#![allow(
    clippy::needless_range_loop,
    clippy::chunks_exact_to_as_chunks,
    clippy::unnecessary_cast
)]

use crate::error::Error;
use crate::segment::{Metric, f16_to_f32};

/// the `kConstEpsilon` of the library: the number of standard deviations of the error that the bound covers
const EPSILON: f64 = 1.9;
/// rounds of the rotation
const ROUNDS: usize = 4;
/// The width of the Walsh-Hadamard blocks of the rotation, and the padding of the dimension.
const BLOCK: usize = 64;

type DotPlanes = fn(&[u8], &[u8]) -> u32;
type DotBytes = fn(&[u8], &[u8]) -> u32;

/// The forms of the three integer kernels that this CPU runs.
#[derive(Clone, Copy)]
pub(crate) struct RabitqForm {
    /// the sum over the 4 planes of the query of `popcount(code & plane) << k` (code, planes)
    dot1: DotPlanes,
    /// the sum of `query[d] * code[d]` for 2-bit codes (query bytes, code bytes)
    dot2: DotBytes,
    /// the same for 4-bit codes
    dot4: DotBytes,
    /// `portable`, `avx2`, `avxvnni`, `avx512vnni`, `neon`, or `neon-dotprod`
    pub(crate) name: &'static str,
}

/// The forms of this CPU, the portable one first, then in rising speed.
pub(crate) fn forms() -> Vec<RabitqForm> {
    #[allow(unused_mut)]
    let mut v = vec![RabitqForm {
        dot1: portable::dot1,
        dot2: portable::dot2,
        dot4: portable::dot4,
        name: "portable",
    }];
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        v.push(RabitqForm {
            dot1: x86::dot1,
            dot2: x86::dot2,
            dot4: x86::dot4,
            name: "avx2",
        });
        // the 2-bit and 4-bit sums with `vpdpbusd` (the query bytes are the unsigned operand, the codes at most 15 the signed one, so no offset
        // is needed); the 1-bit kernel has no byte products and stays the AVX2 form
        if std::arch::is_x86_feature_detected!("avxvnni") {
            v.push(RabitqForm {
                dot1: x86::dot1,
                dot2: x86::dot2_vnni,
                dot4: x86::dot4_vnni,
                name: "avxvnni",
            });
        }
        if std::arch::is_x86_feature_detected!("avx512f")
            && std::arch::is_x86_feature_detected!("avx512bw")
            && std::arch::is_x86_feature_detected!("avx512vl")
            && std::arch::is_x86_feature_detected!("avx512vnni")
        {
            v.push(RabitqForm {
                dot1: x86::dot1,
                dot2: x86::dot2_vnni512,
                dot4: x86::dot4_vnni512,
                name: "avx512vnni",
            });
        }
    }
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        v.push(RabitqForm {
            dot1: arm::dot1,
            dot2: portable::dot2,
            dot4: portable::dot4,
            name: "neon",
        });
        if std::arch::is_aarch64_feature_detected!("dotprod") {
            v.push(RabitqForm {
                dot1: arm::dot1,
                dot2: arm::dot2,
                dot4: arm::dot4,
                name: "neon-dotprod",
            });
        }
    }
    v
}

fn detect() -> RabitqForm {
    let all = forms();
    if std::env::var("TIERVEC_QUANT_KERNEL").is_ok_and(|v| v == "portable") {
        return all[0];
    }
    *all.last().expect("the portable form is always there")
}

/// The name of the RaBitQ kernel that runs on this CPU, for a result file: `avx2`, `avxvnni`, `avx512vnni`, `neon`, `neon-dotprod`, or `portable`.
pub fn rabitq_kernel_name() -> &'static str {
    detect().name
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// the rotation

fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    state.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

/// A seeded orthogonal transform of `n` coordinates (`n` a multiple of 64): `ROUNDS` times random signs, a Walsh-Hadamard transform of each
/// block of 64, and a permutation of all coordinates. The adds of the transform are in one fixed order, so the result is the same on every CPU.
struct Rotation {
    n: usize,
    signs: Vec<Vec<f32>>,
    perms: Vec<Vec<u32>>,
}

impl Rotation {
    fn new(n: usize, seed: u64) -> Rotation {
        let mut state = seed ^ 0x9E37_79B9_7F4A_7C15;
        let mut signs = Vec::new();
        let mut perms = Vec::new();
        for _ in 0..ROUNDS {
            signs.push(
                (0..n)
                    .map(|_| {
                        if next(&mut state) >> 63 == 0 {
                            1.0
                        } else {
                            -1.0
                        }
                    })
                    .collect(),
            );
            let mut p: Vec<u32> = (0..n as u32).collect();
            for i in (1..n).rev() {
                let j = (next(&mut state) % (i as u64 + 1)) as usize;
                p.swap(i, j);
            }
            perms.push(p);
        }
        Rotation { n, signs, perms }
    }

    #[inline(always)]
    /// `out = P x` for `x` of at most `n` coordinates (the rest is zero); `tmp` is scratch
    fn apply(&self, x: &[f32], out: &mut Vec<f32>, tmp: &mut Vec<f32>) {
        out.clear();
        out.extend_from_slice(x);
        out.resize(self.n, 0.0);
        tmp.resize(self.n, 0.0);
        for round in 0..ROUNDS {
            for (v, s) in out.iter_mut().zip(&self.signs[round]) {
                *v *= s;
            }
            for block in out.chunks_exact_mut(BLOCK) {
                let mut h = 1;
                while h < BLOCK {
                    for start in (0..BLOCK).step_by(2 * h) {
                        for j in start..start + h {
                            let (a, b) = (block[j], block[j + h]);
                            block[j] = a + b;
                            block[j + h] = a - b;
                        }
                    }
                    h *= 2;
                }
                for v in block.iter_mut() {
                    *v *= 0.125; // 1 / sqrt(64), exact
                }
            }
            for (i, &d) in self.perms[round].iter().enumerate() {
                tmp[d as usize] = out[i];
            }
            std::mem::swap(out, tmp);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// the quantizer

/// What a row keeps besides its code.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RowFactors {
    /// the norm of the residual `x - c`
    nr: f32,
    /// `1 / kappa`
    inv_kappa: f32,
    /// the error of the estimate of `<r / nr, qr>` per unit of `|qr|`, with the 1.9 standard deviations
    err: f32,
    /// the sum of the code values `u`
    sumu: u32,
    /// `<r, c>`, the part of a dot product that the residual of the query does not carry
    rc: f32,
}

/// the bytes of the code of one row of `dim` coordinates at `bits` per dimension (`Rabitq::code_bytes` without a quantizer)
pub(crate) fn code_bytes_of(dim: usize, bits: usize) -> usize {
    dim.div_ceil(BLOCK) * BLOCK * bits / 8
}

/// The parameters of one set of codes: dimension, width, metric, centroid, rotation, and the kernel form.
pub struct Rabitq {
    dim: usize,
    padded: usize,
    bits: usize,
    metric: Metric,
    centroid: Vec<f32>,
    rot: Rotation,
    form: RabitqForm,
}

impl Rabitq {
    /// A quantizer of `bits` (1, 2 or 4) per dimension for vectors of `dim` coordinates. `centroid` is the centre that the residuals are taken from
    /// (`None` is zero; the mean of the rows is the usual choice, see [`mean`]). `seed` fixes the rotation.
    pub fn new(
        dim: usize,
        bits: usize,
        metric: Metric,
        centroid: Option<&[f32]>,
        seed: u64,
    ) -> Result<Rabitq, Error> {
        if !matches!(bits, 1 | 2 | 4) {
            return Err(Error::Argument(
                "RaBitQ codes have 1, 2 or 4 bits".to_string(),
            ));
        }
        if dim < 2 {
            return Err(Error::Argument(
                "RaBitQ needs a dimension of at least 2".to_string(),
            ));
        }
        let centroid = match centroid {
            Some(c) if c.len() == dim => c.to_vec(),
            Some(_) => {
                return Err(Error::Argument(
                    "the centroid has the wrong dimension".to_string(),
                ));
            }
            None => vec![0.0; dim],
        };
        let padded = dim.div_ceil(BLOCK) * BLOCK;
        Ok(Rabitq {
            dim,
            padded,
            bits,
            metric,
            centroid,
            rot: Rotation::new(padded, seed),
            form: detect(),
        })
    }

    /// the same quantizer on another kernel form (for the tests that compare forms)
    #[cfg(test)]
    fn with_form(mut self, form: RabitqForm) -> Rabitq {
        self.form = form;
        self
    }

    /// the bytes of the code of one row
    pub fn code_bytes(&self) -> usize {
        self.padded * self.bits / 8
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn bits(&self) -> usize {
        self.bits
    }

    /// the centre that the residuals are taken from (a segment file keeps it, so that a reader makes the same quantizer)
    pub fn centroid(&self) -> &[f32] {
        &self.centroid
    }

    /// The quantizer of one set of rows (the mean of the rows as the centroid) and the codes of the rows, in row order. `vectors` is `n * dim`
    /// floats. This is the entry point of a sealed graph segment (docs/SEGMENT-FORMAT.md, "RaBitQ codes"), and that of an IVF list later.
    pub fn encode_rows(
        vectors: &[f32],
        dim: usize,
        bits: usize,
        metric: Metric,
        seed: u64,
    ) -> Result<(Rabitq, RabitqCodes), Error> {
        let centroid = (!vectors.is_empty()).then(|| mean(vectors, dim));
        let rq = Rabitq::new(dim, bits, metric, centroid.as_deref(), seed)?;
        let mut codes = RabitqCodes::new();
        for v in vectors.chunks_exact(dim) {
            codes.push(&rq, v);
        }
        Ok((rq, codes))
    }

    /// `encode_rows` of the rows of an fp16 copy (`dim` half words a row), widened one at a time: the same centroid and codes as for the widened
    /// array, which is never made (issue #642)
    pub(crate) fn encode_half_rows<'a>(
        half: impl ExactSizeIterator<Item = &'a [u16]> + Clone,
        dim: usize,
        bits: usize,
        metric: Metric,
        seed: u64,
    ) -> Result<(Rabitq, RabitqCodes), Error> {
        let mut row = vec![0.0f32; dim];
        let widen = |row: &mut [f32], h: &[u16]| {
            row.iter_mut().zip(h).for_each(|(x, &w)| *x = f16_to_f32(w));
        };
        let centroid = (half.len() > 0).then(|| {
            let mut sum = vec![0.0f64; dim];
            for h in half.clone() {
                widen(&mut row, h);
                add_to(&mut sum, &row);
            }
            average(&sum, half.len())
        });
        let rq = Rabitq::new(dim, bits, metric, centroid.as_deref(), seed)?;
        let mut codes = RabitqCodes::new();
        for h in half {
            widen(&mut row, h);
            codes.push(&rq, &row);
        }
        Ok((rq, codes))
    }

    /// the kernel form that scores the rows: `avx2`, `avxvnni`, `avx512vnni`, `neon`, `neon-dotprod` or `portable`
    pub fn kernel_name(&self) -> &'static str {
        self.form.name
    }

    /// The code and the factors of one row.
    fn encode(&self, v: &[f32], code: &mut Vec<u8>) -> RowFactors {
        let d = self.padded;
        code.clear();
        code.resize(self.code_bytes(), 0);
        let r: Vec<f32> = v.iter().zip(&self.centroid).map(|(a, c)| a - c).collect();
        let nr = r
            .iter()
            .map(|x| f64::from(*x) * f64::from(*x))
            .sum::<f64>()
            .sqrt();
        if nr == 0.0 || !nr.is_finite() {
            return RowFactors {
                nr: 0.0,
                inv_kappa: 0.0,
                err: 0.0,
                sumu: 0,
                rc: 0.0,
            };
        }
        let rc = r
            .iter()
            .zip(&self.centroid)
            .map(|(a, c)| a * c)
            .sum::<f32>();
        let unit: Vec<f32> = r.iter().map(|x| (f64::from(*x) / nr) as f32).collect();
        let (mut o, mut tmp) = (Vec::new(), Vec::new());
        self.rot.apply(&unit, &mut o, &mut tmp);
        let ex = self.bits - 1;
        let levels = best_levels(&o, (1u32 << ex) - 1);
        let top = 1u32 << ex;
        let half = f64::from((1u32 << self.bits) - 1) / 2.0;
        let (mut s2, mut kappa, mut sumu) = (0.0f64, 0.0f64, 0u32);
        let mut u = vec![0u8; d];
        for i in 0..d {
            let m = u32::from(levels[i]);
            let value = if o[i] > 0.0 { top + m } else { top - 1 - m };
            u[i] = value as u8;
            let centred = f64::from(value) - half;
            s2 += centred * centred;
            kappa += centred * f64::from(o[i]);
            sumu += value;
        }
        pack(self.bits, &u, code);
        if kappa <= 0.0 {
            code.fill(0);
            return RowFactors {
                nr: nr as f32,
                inv_kappa: 0.0,
                err: 0.0,
                sumu: 0,
                rc,
            };
        }
        let spread = ((s2 / (kappa * kappa) - 1.0) / (d as f64 - 1.0)).max(0.0);
        RowFactors {
            nr: nr as f32,
            inv_kappa: (1.0 / kappa) as f32,
            err: (EPSILON * spread.sqrt()) as f32,
            sumu,
            rc,
        }
    }
}

/// The mean of `rows` vectors of `dim` coordinates, the usual centroid.
pub fn mean(vectors: &[f32], dim: usize) -> Vec<f32> {
    let mut sum = vec![0.0f64; dim];
    let rows = vectors.len() / dim;
    for row in vectors.chunks_exact(dim) {
        add_to(&mut sum, row);
    }
    average(&sum, rows)
}

fn add_to(sum: &mut [f64], row: &[f32]) {
    for (s, x) in sum.iter_mut().zip(row) {
        *s += f64::from(*x);
    }
}

fn average(sum: &[f64], rows: usize) -> Vec<f32> {
    sum.iter()
        .map(|s| (s / rows.max(1) as f64) as f32)
        .collect()
}

/// The levels of the magnitudes of a unit vector (`o`, signs ignored) that maximize the cosine of the code `level + 0.5` with the vector: the
/// event sweep of the library (`ex_bits::event_sweep`), over every scale at which one coordinate steps to its next level. A step is a pair
/// (scale, coordinate), and ties in the scale are taken together.
fn best_levels(o: &[f32], max_code: u32) -> Vec<u8> {
    let d = o.len();
    let mut levels = vec![0u8; d];
    if max_code == 0 {
        return levels;
    }
    let mag: Vec<f64> = o.iter().map(|x| f64::from(x.abs())).collect();
    let mut events: Vec<(f64, u32)> = Vec::with_capacity(d * max_code as usize);
    for (i, &m) in mag.iter().enumerate() {
        if m > 0.0 {
            for k in 1..=max_code {
                events.push((f64::from(k) / m, i as u32));
            }
        }
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut cur = vec![0u32; d];
    let mut den = d as f64 * 0.25;
    let mut num = 0.5 * mag.iter().sum::<f64>();
    let (mut best, mut best_at) = (num / den.sqrt(), 0usize);
    let mut at = 0;
    while at < events.len() {
        let t = events[at].0;
        while at < events.len() && events[at].0 == t {
            let i = events[at].1 as usize;
            cur[i] += 1;
            den += 2.0 * f64::from(cur[i]);
            num += mag[i];
            at += 1;
        }
        let ip = num / den.sqrt();
        if ip > best {
            best = ip;
            best_at = at;
        }
    }
    for &(_, i) in &events[..best_at] {
        levels[i as usize] += 1;
    }
    levels
}

/// Packs the code values `u` (one per dimension, `padded` of them) in the layout of the module.
fn pack(bits: usize, u: &[u8], out: &mut [u8]) {
    match bits {
        1 => {
            for (d, &v) in u.iter().enumerate() {
                out[d / 8] |= (v & 1) << (d % 8);
            }
        }
        2 => {
            for (b, block) in u.chunks_exact(64).enumerate() {
                for j in 0..16 {
                    out[16 * b + j] =
                        (0..4).fold(0u8, |a, s| a | (block[16 * s + j] & 3) << (2 * s));
                }
            }
        }
        _ => {
            for (b, block) in u.chunks_exact(64).enumerate() {
                for j in 0..32 {
                    out[32 * b + j] = (block[j] & 15) | (block[32 + j] & 15) << 4;
                }
            }
        }
    }
}

/// The code values of a packed row (the inverse of `pack`), for the tests and for an exact decode.
#[cfg(test)]
pub(crate) fn unpack(bits: usize, code: &[u8], padded: usize) -> Vec<u8> {
    let mut u = vec![0u8; padded];
    match bits {
        1 => {
            for (d, v) in u.iter_mut().enumerate() {
                *v = (code[d / 8] >> (d % 8)) & 1;
            }
        }
        2 => {
            for (b, block) in code.chunks_exact(16).enumerate() {
                for j in 0..16 {
                    for s in 0..4 {
                        u[64 * b + 16 * s + j] = (block[j] >> (2 * s)) & 3;
                    }
                }
            }
        }
        _ => {
            for (b, block) in code.chunks_exact(32).enumerate() {
                for j in 0..32 {
                    u[64 * b + j] = block[j] & 15;
                    u[64 * b + 32 + j] = block[j] >> 4;
                }
            }
        }
    }
    u
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// the query

/// What one query needs once: the rotated query quantized to 4 bits (planes, for 1-bit codes) or 8 bits, and the terms of the estimator.
pub struct RabitqQuery {
    bits: usize,
    /// 1-bit codes: 4 planes of `padded / 8` bytes; else the 8-bit query of `padded` bytes
    q: Vec<u8>,
    delta: f32,
    vl: f32,
    /// `(2^B - 1) / 2 * sum(q')`
    half_sumq: f32,
    /// `|qr|^2`
    qq: f32,
    qnorm: f32,
    /// `<c, q>`
    cq: f32,
    /// the multiple of the centroid that was taken from the query (the module text); f64, because it can pass the range of f32 when the
    /// centroid is nearly zero
    t: f64,
}

impl RabitqQuery {
    pub fn new(rq: &Rabitq, query: &[f32]) -> RabitqQuery {
        RabitqQuery::prepare(rq, query)
    }

    /// PROTOTYPE (#803): `new` compiled for AVX2: the same operations in the same order, so the same query bit for bit
    pub(crate) fn new_wide(rq: &Rabitq, query: &[f32]) -> RabitqQuery {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            #[target_feature(enable = "avx2")]
            fn wide(rq: &Rabitq, query: &[f32]) -> RabitqQuery {
                RabitqQuery::prepare(rq, query)
            }
            // SAFETY: the CPU has AVX2
            return unsafe { wide(rq, query) };
        }
        RabitqQuery::prepare(rq, query)
    }

    #[inline(always)]
    fn prepare(rq: &Rabitq, query: &[f32]) -> RabitqQuery {
        let d = rq.padded;
        let cq = query
            .iter()
            .zip(&rq.centroid)
            .map(|(a, c)| f64::from(*a) * f64::from(*c))
            .sum::<f64>();
        let cc = rq
            .centroid
            .iter()
            .map(|c| f64::from(*c) * f64::from(*c))
            .sum::<f64>();
        // A row keeps `<r, c>` as an f32. Under this limit it can round to 0 while `t` is huge, so the centroid is taken as zero: what stays in
        // the query is then exact, and a centroid this short has nothing to take out.
        let t = match rq.metric {
            Metric::L2 => 1.0,
            Metric::Dot | Metric::Cosine if cc >= f64::from(f32::MIN_POSITIVE) => cq / cc,
            Metric::Dot | Metric::Cosine => 0.0,
        };
        let qr: Vec<f32> = query
            .iter()
            .zip(&rq.centroid)
            .map(|(a, c)| (f64::from(*a) - t * f64::from(*c)) as f32)
            .collect();
        let (mut rotated, mut tmp) = (Vec::new(), Vec::new());
        rq.rot.apply(&qr, &mut rotated, &mut tmp);
        let qq = qr.iter().map(|x| x * x).sum::<f32>();
        let sumq = rotated.iter().sum::<f32>();
        let (lo, hi) = rotated
            .iter()
            .fold((f32::MAX, f32::MIN), |(l, h), &x| (l.min(x), h.max(x)));
        let qbits = if rq.bits == 1 { 4 } else { 8 };
        let steps = ((1u32 << qbits) - 1) as f32;
        let delta = if hi > lo { (hi - lo) / steps } else { 1.0 };
        let quantized: Vec<u8> = rotated
            .iter()
            .map(|&x| (((x - lo) / delta + 0.5).floor()).clamp(0.0, steps) as u8)
            .collect();
        let q = if rq.bits == 1 {
            let mut planes = vec![0u8; 4 * (d / 8)];
            for (i, &v) in quantized.iter().enumerate() {
                for k in 0..4 {
                    planes[k * (d / 8) + i / 8] |= ((v >> k) & 1) << (i % 8);
                }
            }
            planes
        } else {
            quantized
        };
        RabitqQuery {
            bits: rq.bits,
            q,
            delta,
            vl: lo,
            half_sumq: f32::from((1u16 << rq.bits) as u16 - 1) / 2.0 * sumq,
            qq,
            qnorm: qq.sqrt(),
            cq: cq as f32,
            t,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// the codes of many rows

/// The codes and factors of rows, in row order.
pub struct RabitqCodes {
    codes: Vec<u8>,
    factors: Vec<RowFactors>,
}

impl RabitqCodes {
    pub fn new() -> RabitqCodes {
        RabitqCodes {
            codes: Vec::new(),
            factors: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.factors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.factors.is_empty()
    }

    /// the code bytes of all rows, `code_bytes` a row
    pub fn code_bytes(&self) -> &[u8] {
        &self.codes
    }

    /// The factors of all rows as 5 floats a row (`nr`, `1 / kappa`, `err`, the bits of `sumu`, `rc`), the form that a segment file keeps.
    pub fn factors(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(5 * self.factors.len());
        for f in &self.factors {
            out.extend_from_slice(&[f.nr, f.inv_kappa, f.err, f32::from_bits(f.sumu), f.rc]);
        }
        out
    }

    /// The codes of rows that were written with [`code_bytes`](Self::code_bytes) and [`factors`](Self::factors); the caller checks the lengths.
    pub fn from_parts(codes: Vec<u8>, factors: &[f32]) -> RabitqCodes {
        RabitqCodes {
            codes,
            factors: factors
                .chunks_exact(5)
                .map(|f| RowFactors {
                    nr: f[0],
                    inv_kappa: f[1],
                    err: f[2],
                    sumu: f[3].to_bits(),
                    rc: f[4],
                })
                .collect(),
        }
    }

    /// Encodes `v` as the next row and returns its number.
    pub fn push(&mut self, rq: &Rabitq, v: &[f32]) -> usize {
        let mut code = Vec::new();
        let f = rq.encode(v, &mut code);
        self.codes.extend_from_slice(&code);
        self.factors.push(f);
        self.factors.len() - 1
    }

    /// asks the cache for the code and the factors of `row` (issue #722); a hint, it reads no byte
    pub(crate) fn prefetch(&self, rq: &Rabitq, row: usize) {
        let cb = rq.code_bytes();
        crate::prefetch::range(&self.codes, row * cb, cb);
        crate::prefetch::range(&self.factors, row, 1);
    }

    /// The estimate for one row and its error: `(score, bound)`. The score is higher for a nearer row (`-distance^2` for L2, the dot product
    /// otherwise, as the exact kernels of tiervec); the true score is within `bound` of it for most rows (see the module text).
    pub fn estimate(&self, rq: &Rabitq, q: &RabitqQuery, row: usize) -> (f32, f32) {
        let cb = rq.code_bytes();
        let code = &self.codes[row * cb..(row + 1) * cb];
        let f = self.factors[row];
        let ipu = match rq.bits {
            1 => (rq.form.dot1)(code, &q.q),
            2 => (rq.form.dot2)(&q.q, code),
            _ => (rq.form.dot4)(&q.q, code),
        };
        let num = q.delta * ipu as f32 + q.vl * f.sumu as f32 - q.half_sumq;
        let ip = num * f.inv_kappa;
        match rq.metric {
            Metric::L2 => {
                let d2 = f.nr * f.nr + q.qq - 2.0 * f.nr * ip;
                (-d2, 2.0 * f.nr * f.err * q.qnorm)
            }
            Metric::Dot | Metric::Cosine => (
                q.cq + (q.t * f64::from(f.rc)) as f32 + f.nr * ip,
                f.nr * f.err * q.qnorm,
            ),
        }
    }

    /// The estimates of the contiguous rows `from..to`, for a scan of a list (an IVF list, a flat tail) instead of a visit by id: the same
    /// value for each row as [`estimate`](Self::estimate), written to `out` (cleared first). This is the entry point that a batched layout
    /// (FastScan blocks of 32 rows) would replace without changing the callers.
    pub fn estimate_range(
        &self,
        rq: &Rabitq,
        q: &RabitqQuery,
        from: usize,
        to: usize,
        out: &mut Vec<(f32, f32)>,
    ) {
        out.clear();
        out.extend((from..to.min(self.len())).map(|r| self.estimate(rq, q, r)));
    }

    /// The `n` rows with the best estimates, best first (ties: the smaller row), for the exact rerank that follows.
    pub fn top(&self, rq: &Rabitq, q: &RabitqQuery, n: usize) -> Vec<(u32, f32)> {
        debug_assert_eq!(q.bits, rq.bits);
        let mut all: Vec<(u32, f32)> = (0..self.len())
            .map(|r| (r as u32, self.estimate(rq, q, r).0))
            .collect();
        let order = |a: &(u32, f32), b: &(u32, f32)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
        if n < all.len() {
            all.select_nth_unstable_by(n, order);
            all.truncate(n);
        }
        all.sort_by(order);
        all
    }
}

impl Default for RabitqCodes {
    fn default() -> Self {
        RabitqCodes::new()
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// PROTOTYPE (#803): one record per row

/// PROTOTYPE (#803): the 1-bit code of a row and its factors side by side: `code_bytes` of code, then three f32: the term that does not
/// depend on the code (`nr^2` for L2, `<r, c>` else), `nr / kappa`, and `nr * err`. `sumu` is the popcount of the code, which the kernel
/// counts.
pub(crate) struct Records {
    data: Vec<u8>,
    pub(crate) stride: usize,
    cb: usize,
    avx2: bool,
}

impl Records {
    #[cfg(test)]
    pub(crate) fn new(rq: &Rabitq, codes: &RabitqCodes) -> Records {
        assert_eq!(rq.bits, 1);
        let mut records = Records::empty(rq, codes.len());
        for (code, f) in codes.codes.chunks_exact(records.cb).zip(&codes.factors) {
            records.push(rq.metric, code, f);
        }
        records
    }

    fn empty(rq: &Rabitq, rows: usize) -> Records {
        let cb = rq.code_bytes();
        let stride = cb + 12;
        #[cfg(target_arch = "x86_64")]
        let avx2 = std::arch::is_x86_feature_detected!("avx2");
        #[cfg(not(target_arch = "x86_64"))]
        let avx2 = false;
        Records {
            data: Vec::with_capacity(stride * rows),
            stride,
            cb,
            avx2,
        }
    }

    fn push(&mut self, metric: Metric, code: &[u8], f: &RowFactors) {
        self.data.extend_from_slice(code);
        let add = match metric {
            Metric::L2 => f.nr * f.nr,
            Metric::Dot | Metric::Cosine => f.rc,
        };
        for v in [add, f.nr * f.inv_kappa, f.nr * f.err] {
            self.data.extend_from_slice(&v.to_le_bytes());
        }
    }

    /// the quantizer and the records of `n` rows that `row` writes one at a time: the centroid and the codes of `encode_rows`, without the
    /// rows side by side in memory and without codes kept apart
    pub(crate) fn from_rows(
        dim: usize,
        metric: Metric,
        seed: u64,
        n: usize,
        mut row: impl FnMut(usize, &mut [f32]),
    ) -> Result<(Rabitq, Records), Error> {
        let mut v = vec![0.0f32; dim];
        let mut sum = vec![0.0f64; dim];
        for i in 0..n {
            row(i, &mut v);
            add_to(&mut sum, &v);
        }
        let rq = Rabitq::new(dim, 1, metric, Some(&average(&sum, n)), seed)?;
        let mut records = Records::empty(&rq, n);
        let mut code = Vec::new();
        for i in 0..n {
            row(i, &mut v);
            let f = rq.encode(&v, &mut code);
            records.push(metric, &code, &f);
        }
        Ok((rq, records))
    }

    pub(crate) fn bytes(&self) -> usize {
        self.data.len()
    }

    #[inline(always)]
    fn record(&self, row: usize) -> &[u8] {
        &self.data[row * self.stride..(row + 1) * self.stride]
    }

    #[inline(always)]
    pub(crate) fn prefetch(&self, row: usize) {
        crate::prefetch::range(&self.data, row * self.stride, self.stride);
    }

    #[inline(always)]
    fn finish(&self, rq: &Rabitq, q: &RabitqQuery, rec: &[u8], ipu: u32, sumu: u32) -> (f32, f32) {
        let f: &[[u8; 4]] = rec[self.cb..].as_chunks::<4>().0;
        let (add, scale, err) = (
            f32::from_le_bytes(f[0]),
            f32::from_le_bytes(f[1]),
            f32::from_le_bytes(f[2]),
        );
        let ip = scale * (q.delta * ipu as f32 + q.vl * sumu as f32 - q.half_sumq);
        match rq.metric {
            Metric::L2 => (-(add + q.qq - 2.0 * ip), 2.0 * err * q.qnorm),
            Metric::Dot | Metric::Cosine => {
                (q.cq + (q.t * f64::from(add)) as f32 + ip, err * q.qnorm)
            }
        }
    }

    pub(crate) fn estimate(&self, rq: &Rabitq, q: &RabitqQuery, row: usize) -> (f32, f32) {
        let rec = self.record(row);
        let [(ipu, sumu)] = self.sums([&rec[..self.cb]], &q.q);
        self.finish(rq, q, rec, ipu, sumu)
    }

    pub(crate) fn estimate4(
        &self,
        rq: &Rabitq,
        q: &RabitqQuery,
        rows: [u32; 4],
    ) -> [(f32, f32); 4] {
        let rec = rows.map(|r| self.record(r as usize));
        let sums = self.sums(rec.map(|r| &r[..self.cb]), &q.q);
        std::array::from_fn(|i| self.finish(rq, q, rec[i], sums[i].0, sums[i].1))
    }

    /// `(sum of popcount(code & plane k) << k, popcount(code))` of each code
    #[inline(always)]
    fn sums<const N: usize>(&self, codes: [&[u8]; N], planes: &[u8]) -> [(u32, u32); N] {
        #[cfg(target_arch = "x86_64")]
        if self.avx2 {
            assert!(codes.iter().all(|c| c.len() == self.cb) && planes.len() == 4 * self.cb);
            // SAFETY: the CPU has AVX2 and the lengths are checked
            return unsafe { sums_avx2(codes, planes) };
        }
        codes.map(|c| {
            (
                portable::dot1(c, planes),
                c.iter().map(|b| b.count_ones()).sum(),
            )
        })
    }
}

/// PROTOTYPE (#803): `N` codes against the four planes of the query, each plane loaded once for all of them. A byte of the weighted count is
/// at most `8 * (1 + 2 + 4 + 8) = 120`, so one `vpsadbw` a block and code does what four did. A code is a multiple of 8 bytes; what is
/// left after the blocks of 32 goes by words.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,popcnt")]
#[allow(unused_unsafe)]
unsafe fn sums_avx2<const N: usize>(codes: [&[u8]; N], planes: &[u8]) -> [(u32, u32); N] {
    use std::arch::x86_64::*;
    let n = codes[0].len();
    let mut out = [(0u32, 0u32); N];
    let mut at = 0;
    // SAFETY: every load reads 32 bytes below `n` of a code or of a plane (the planes hold `4 * n` bytes), as the caller checked
    unsafe {
        let lut = _mm256_setr_epi8(
            0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3, 2, 3, 3, 4, 0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3, 2,
            3, 3, 4,
        );
        let low = _mm256_set1_epi8(0x0f);
        let zero = _mm256_setzero_si256();
        let count = |x| {
            let lo = _mm256_and_si256(x, low);
            let hi = _mm256_and_si256(_mm256_srli_epi16(x, 4), low);
            _mm256_add_epi8(_mm256_shuffle_epi8(lut, lo), _mm256_shuffle_epi8(lut, hi))
        };
        let mut dot = [zero; N];
        let mut ones = [zero; N];
        while at + 32 <= n {
            let p: [__m256i; 4] =
                std::array::from_fn(|k| _mm256_loadu_si256(planes.as_ptr().add(k * n + at).cast()));
            for i in 0..N {
                let c = _mm256_loadu_si256(codes[i].as_ptr().add(at).cast());
                let mut w = count(_mm256_and_si256(c, p[3]));
                for k in [2, 1, 0] {
                    w = _mm256_add_epi8(_mm256_add_epi8(w, w), count(_mm256_and_si256(c, p[k])));
                }
                dot[i] = _mm256_add_epi64(dot[i], _mm256_sad_epu8(w, zero));
                ones[i] = _mm256_add_epi64(ones[i], _mm256_sad_epu8(count(c), zero));
            }
            at += 32;
        }
        for i in 0..N {
            for (v, o) in [(dot[i], &mut out[i].0), (ones[i], &mut out[i].1)] {
                let s = _mm_add_epi64(_mm256_castsi256_si128(v), _mm256_extracti128_si256(v, 1));
                *o = (_mm_cvtsi128_si64(s) + _mm_extract_epi64(s, 1)) as u32;
            }
        }
    }
    while at < n {
        let word =
            |s: &[u8], a: usize| u64::from_le_bytes(s[a..a + 8].try_into().expect("8 bytes"));
        for i in 0..N {
            let c = word(codes[i], at);
            out[i].1 += c.count_ones();
            for k in 0..4 {
                out[i].0 += (c & word(planes, k * n + at)).count_ones() << k;
            }
        }
        at += 8;
    }
    out
}

/// PROTOTYPE (#803): how often the true score of a row is past `score + bound`, the only way in which the bound can drop a row that
/// belongs in the results. Run by hand: `cargo test --release --lib bound_misses -- --ignored --nocapture`; `TV803_REAL=name:file:skip:dim`
/// adds a data file (fp32 rows, normalized here; its last 200 rows of the first 20,200 are the queries).
#[cfg(test)]
mod bound_test {
    use super::*;

    fn unit(rows: &mut [f32], dim: usize) {
        for r in rows.chunks_mut(dim) {
            let n = r.iter().map(|x| x * x).sum::<f32>().sqrt();
            r.iter_mut().for_each(|x| *x /= n.max(f32::MIN_POSITIVE));
        }
    }

    fn uniform(x: &mut u64) -> f32 {
        (next(x) >> 40) as f32 / (1u64 << 24) as f32
    }

    fn gauss(x: &mut u64) -> f32 {
        (-2.0 * (1.0 - uniform(x)).ln()).sqrt() * (std::f32::consts::TAU * uniform(x)).cos()
    }

    fn measure(name: &str, dim: usize, metric: Metric, mut rows: Vec<f32>, mut queries: Vec<f32>) {
        if metric == Metric::Cosine {
            unit(&mut rows, dim);
            unit(&mut queries, dim);
        }
        let (rq, codes) = Rabitq::encode_rows(&rows, dim, 1, metric, 1).unwrap();
        let rec = Records::new(&rq, &codes);
        let n = rows.len() / dim;
        let (mut all, mut all_miss, mut top, mut top_miss) = (0u64, 0u64, 0u64, 0u64);
        for query in queries.chunks_exact(dim) {
            let q = RabitqQuery::new(&rq, query);
            let mut truth: Vec<(f32, usize)> = rows
                .chunks_exact(dim)
                .enumerate()
                .map(|(i, r)| {
                    let score = match metric {
                        Metric::L2 => -r
                            .iter()
                            .zip(query)
                            .map(|(a, b)| (a - b) * (a - b))
                            .sum::<f32>(),
                        _ => r.iter().zip(query).map(|(a, b)| a * b).sum(),
                    };
                    (score, i)
                })
                .collect();
            truth.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (rank, &(score, row)) in truth.iter().enumerate() {
                let (est, bound) = rec.estimate(&rq, &q, row);
                // the slack of fp32 sums
                let miss = u64::from(score > est + bound + 1e-6 * (1.0 + score.abs()));
                all += 1;
                all_miss += miss;
                if rank < 10 {
                    top += 1;
                    top_miss += miss;
                }
            }
        }
        println!(
            "{name}\t{dim}\t{metric:?}\t{n}\t{:.3}\t{:.3}\t{top}",
            100.0 * all_miss as f64 / all as f64,
            100.0 * top_miss as f64 / top as f64
        );
    }

    #[test]
    #[ignore = "a measurement, not a check"]
    fn bound_misses() {
        println!("family\tdim\tmetric\trows\tmiss_all_pct\tmiss_top10_pct\ttop10_pairs");
        let (n, nq) = (4000usize, 200usize);
        for dim in [768usize, 1536] {
            for metric in [Metric::Cosine, Metric::L2, Metric::Dot] {
                let mut x = 11u64;
                let mut make = |count: usize, f: &dyn Fn(&mut u64, usize, usize) -> f32| {
                    let mut v = Vec::with_capacity(count * dim);
                    for i in 0..count {
                        for j in 0..dim {
                            v.push(f(&mut x, i, j));
                        }
                    }
                    v
                };
                let normal = |x: &mut u64, _: usize, _: usize| gauss(x);
                measure("gaussian", dim, metric, make(n, &normal), make(nq, &normal));
                // one large component a row, at one of 8 places, on a large component that all rows share
                let spike = |x: &mut u64, i: usize, j: usize| {
                    let shared = if j == 0 { 4.0 } else { 0.0 };
                    let own = if j == 1 + i % 8 {
                        1.0 + uniform(x)
                    } else {
                        0.0
                    };
                    shared + own + 0.004 * gauss(x)
                };
                measure(
                    "one large component",
                    dim,
                    metric,
                    make(n, &spike),
                    make(nq, &spike),
                );
                // the small components of a row are all equal, as rounding errors that share a sign are
                let level: Vec<f32> = (0..n + nq).map(|i| (i % 97) as f32 / 97.0 - 0.5).collect();
                let flat = |x: &mut u64, i: usize, j: usize| {
                    if j == 0 {
                        1.0
                    } else {
                        0.01 * level[i] + 0.00002 * gauss(x)
                    }
                };
                measure("shared sign", dim, metric, make(n, &flat), make(nq, &flat));
            }
        }
        // the rows of `a_row_whose_rounding_errors_share_a_sign_is_found` (tail.rs, branch tail-sq8-722) as the codes of their 8-bit
        // codes see them: fillers, the row C with 100 small components a step high, and the best row, flat or alternating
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
        let cases = [
            ("tail case 0", vec![1.0f32; dim], &flat),
            (
                "tail case 1",
                (0..dim).map(|j| 1.0 + 0.5 * (j % 3) as f32).collect(),
                &flat,
            ),
            (
                "tail case 2",
                large(&|j| if j % 2 == 0 { 2.0 } else { 0.0 }),
                &wavy,
            ),
        ];
        for (name, q, a) in &cases {
            for metric in [Metric::Cosine, Metric::L2, Metric::Dot] {
                let rows: Vec<f32> = (0..40)
                    .flat_map(|id| match id {
                        7 => c.clone(),
                        23 => (*a).clone(),
                        _ => filler.clone(),
                    })
                    .collect();
                measure(name, dim, metric, rows, q.clone());
            }
        }
        if let Ok(spec) = std::env::var("TV803_REAL") {
            for spec in spec.split(',') {
                let p: Vec<&str> = spec.split(':').collect();
                let (skip, dim): (usize, usize) = (p[2].parse().unwrap(), p[3].parse().unwrap());
                use std::io::{Read, Seek, SeekFrom};
                let mut f = std::fs::File::open(p[1]).unwrap();
                f.seek(SeekFrom::Start(skip as u64)).unwrap();
                let mut b = vec![0u8; 20_200 * dim * 4];
                f.read_exact(&mut b).unwrap();
                let mut v: Vec<f32> = b
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&x| f32::from_le_bytes(x))
                    .collect();
                let queries = v.split_off(20_000 * dim);
                add_time(p[0], dim, &v);
                measure(p[0], dim, Metric::Cosine, v, queries);
            }
        }
    }

    /// what an add pays for the 1-bit code of a row (made when the row enters a segment), against building the segment, one thread each
    fn add_time(name: &str, dim: usize, v: &[f32]) {
        let mut rows = v.to_vec();
        unit(&mut rows, dim);
        let n = rows.len() / dim;
        let mut map: std::collections::BTreeMap<String, String> = crate::Config::defaults()
            .to_map()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        for (k, value) in [
            ("graph.sq8", "true"),
            ("graph.sq8Only", "true"),
            ("graph.sq8Centered", "true"),
            ("tailLimit", "1000000"),
            ("buildThreads", "1"),
        ] {
            map.insert(k.to_string(), value.to_string());
        }
        let index =
            crate::TieredIndex::create(dim, Metric::Cosine, crate::Config::from_map(map).unwrap())
                .unwrap();
        let t = std::time::Instant::now();
        index
            .rebuild_from(
                rows.chunks_exact(dim)
                    .enumerate()
                    .map(|(i, v)| crate::IdVector {
                        id: i as i64,
                        v: v.to_vec(),
                    }),
            )
            .unwrap();
        let build = t.elapsed().as_secs_f64() * 1e6 / n as f64;
        let mut codes_us = Vec::new();
        let mut bytes = 0;
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let (rq, codes) = Rabitq::encode_rows(&rows, dim, 1, Metric::Cosine, 1).unwrap();
            let rec = Records::new(&rq, &codes);
            codes_us.push(t.elapsed().as_secs_f64() * 1e6 / n as f64);
            bytes = rec.data.len() / n;
        }
        codes_us.sort_by(f64::total_cmp);
        println!(
            "add\t{name}\t{dim}\trows {n}\tbuild_us_per_row {build:.1}\tcode_us_per_row {:.2} ({:.2} to {:.2})\trecord_bytes {bytes}",
            codes_us[1], codes_us[0], codes_us[2]
        );
    }
}

/// PROTOTYPE (#803): the records give the estimate and the bound of the codes and factors kept apart
#[cfg(test)]
mod records_test {
    use super::*;

    #[test]
    fn records_estimate_as_the_codes_do() {
        for dim in [64usize, 192, 256, 300, 768, 1536] {
            for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
                let mut x = 9u64;
                let v: Vec<f32> = (0..dim * 40)
                    .map(|_| (next(&mut x) >> 40) as f32 / (1u64 << 24) as f32 - 0.4)
                    .collect();
                let (rq, codes) = Rabitq::encode_rows(&v, dim, 1, metric, 1).unwrap();
                let rec = Records::new(&rq, &codes);
                let (_, streamed) = Records::from_rows(dim, metric, 1, 40, |i, out| {
                    out.copy_from_slice(&v[i * dim..(i + 1) * dim]);
                })
                .unwrap();
                assert!(streamed.data == rec.data, "{dim} {metric:?}");
                let q = RabitqQuery::new(&rq, &v[dim..2 * dim]);
                for base in (0..40u32).step_by(4) {
                    let four = rec.estimate4(&rq, &q, [base, base + 1, base + 2, base + 3]);
                    for (i, &got) in four.iter().enumerate() {
                        let row = base as usize + i;
                        let want = codes.estimate(&rq, &q, row);
                        let near = |a: f32, b: f32| (a - b).abs() <= 1e-4 * (1.0 + b.abs());
                        assert!(
                            near(got.0, want.0) && near(got.1, want.1),
                            "{dim} {metric:?}"
                        );
                        assert_eq!(got, rec.estimate(&rq, &q, row));
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// the kernels

mod portable {
    pub(super) fn dot1(code: &[u8], planes: &[u8]) -> u32 {
        let n = code.len();
        let mut total = 0u32;
        for (w, chunk) in code.chunks_exact(8).enumerate() {
            let c = u64::from_le_bytes(chunk.try_into().expect("8 bytes"));
            for k in 0..4 {
                let p = u64::from_le_bytes(
                    planes[k * n + 8 * w..k * n + 8 * w + 8]
                        .try_into()
                        .expect("8 bytes"),
                );
                total += (c & p).count_ones() << k;
            }
        }
        total
    }

    pub(super) fn dot2(q: &[u8], code: &[u8]) -> u32 {
        let mut s = 0u32;
        for (b, block) in code.chunks_exact(16).enumerate() {
            for j in 0..16 {
                for t in 0..4 {
                    s += u32::from(q[64 * b + 16 * t + j]) * u32::from((block[j] >> (2 * t)) & 3);
                }
            }
        }
        s
    }

    pub(super) fn dot4(q: &[u8], code: &[u8]) -> u32 {
        let mut s = 0u32;
        for (b, block) in code.chunks_exact(32).enumerate() {
            for j in 0..32 {
                s += u32::from(q[64 * b + j]) * u32::from(block[j] & 15)
                    + u32::from(q[64 * b + 32 + j]) * u32::from(block[j] >> 4);
            }
        }
        s
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(unused_unsafe)] // which intrinsics need `unsafe` depends on the features of the target
mod x86 {
    use std::arch::x86_64::*;

    /// 32 bytes of code per step: for each of the 4 planes, `code & plane`, its bytes counted by two nibble lookups (`vpshufb`), the counts
    /// summed into 4 `u64` lanes (`vpsadbw`). Integer, so the total is that of the portable form. The last bytes (fewer than 32) go by words.
    #[target_feature(enable = "avx2")]
    fn dot1_in(code: &[u8], planes: &[u8]) -> u32 {
        let n = code.len();
        let (pc, pp) = (code.as_ptr(), planes.as_ptr());
        let mut at = 0;
        let mut total = 0u32;
        // SAFETY: every load reads 32 bytes below n of the code and of a plane (the planes hold 4 * n bytes); the feature is that of this function
        unsafe {
            let lut = _mm256_setr_epi8(
                0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3, 2, 3, 3, 4, 0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3,
                2, 3, 3, 4,
            );
            let low = _mm256_set1_epi8(0x0f);
            let zero = _mm256_setzero_si256();
            let mut acc = [_mm256_setzero_si256(); 4];
            while at + 32 <= n {
                let c = _mm256_loadu_si256(pc.add(at).cast());
                for k in 0..4 {
                    let p = _mm256_loadu_si256(pp.add(k * n + at).cast());
                    let x = _mm256_and_si256(c, p);
                    let lo = _mm256_and_si256(x, low);
                    let hi = _mm256_and_si256(_mm256_srli_epi16(x, 4), low);
                    let cnt =
                        _mm256_add_epi8(_mm256_shuffle_epi8(lut, lo), _mm256_shuffle_epi8(lut, hi));
                    acc[k] = _mm256_add_epi64(acc[k], _mm256_sad_epu8(cnt, zero));
                }
                at += 32;
            }
            for k in 0..4 {
                let mut l = [0u64; 4];
                _mm256_storeu_si256(l.as_mut_ptr().cast(), acc[k]);
                total += (l.iter().sum::<u64>() as u32) << k;
            }
        }
        while at + 8 <= n {
            let c = u64::from_le_bytes(code[at..at + 8].try_into().expect("8 bytes"));
            for k in 0..4 {
                let p = u64::from_le_bytes(
                    planes[k * n + at..k * n + at + 8]
                        .try_into()
                        .expect("8 bytes"),
                );
                total += (c & p).count_ones() << k;
            }
            at += 8;
        }
        total
    }

    pub(super) fn dot1(code: &[u8], planes: &[u8]) -> u32 {
        // SAFETY: `forms` hands this function out only on a CPU with AVX2
        unsafe { dot1_in(code, planes) }
    }

    fn hsum(v: __m256i) -> u32 {
        let mut l = [0i32; 8];
        // SAFETY: stores 32 bytes into a 32-byte array; AVX is the baseline of the callers
        unsafe { _mm256_storeu_si256(l.as_mut_ptr().cast(), v) };
        l.iter().map(|&x| x as u32).fold(0u32, u32::wrapping_add)
    }

    /// A block of 64 dimensions is 32 bytes of code: the low nibbles are the dimensions 0..32 and the high nibbles 32..64. `vpmaddubsw` takes the
    /// query (unsigned) against the nibble (at most 15), pair sums at most 7650, then `vpmaddwd` with ones widens them to `i32`; exact.
    #[target_feature(enable = "avx2")]
    fn dot4_in(q: &[u8], code: &[u8]) -> u32 {
        let blocks = code.len() / 32;
        let (pq, pc) = (q.as_ptr(), code.as_ptr());
        // SAFETY: a block reads 32 bytes of the code and 64 of the query, both below their lengths; the feature is that of this function
        unsafe {
            let ones = _mm256_set1_epi16(1);
            let mask = _mm256_set1_epi8(0x0f);
            let mut acc = _mm256_setzero_si256();
            for b in 0..blocks {
                let c = _mm256_loadu_si256(pc.add(32 * b).cast());
                let lo = _mm256_and_si256(c, mask);
                let hi = _mm256_and_si256(_mm256_srli_epi16(c, 4), mask);
                let ql = _mm256_loadu_si256(pq.add(64 * b).cast());
                let qh = _mm256_loadu_si256(pq.add(64 * b + 32).cast());
                let s =
                    _mm256_add_epi16(_mm256_maddubs_epi16(ql, lo), _mm256_maddubs_epi16(qh, hi));
                acc = _mm256_add_epi32(acc, _mm256_madd_epi16(s, ones));
            }
            hsum(acc)
        }
    }

    pub(super) fn dot4(q: &[u8], code: &[u8]) -> u32 {
        // SAFETY: `forms` hands this function out only on a CPU with AVX2
        unsafe { dot4_in(q, code) }
    }

    /// A block of 64 dimensions is 16 bytes of code: the bit pair `t` of byte `j` is the dimension `16 t + j`.
    #[target_feature(enable = "avx2")]
    fn dot2_in(q: &[u8], code: &[u8]) -> u32 {
        let blocks = code.len() / 16;
        let (pq, pc) = (q.as_ptr(), code.as_ptr());
        // SAFETY: a block reads 16 bytes of the code and 64 of the query, both below their lengths; the feature is that of this function
        unsafe {
            let ones = _mm_set1_epi16(1);
            let mask = _mm_set1_epi8(3);
            let mut acc = _mm_setzero_si128();
            for b in 0..blocks {
                let c = _mm_loadu_si128(pc.add(16 * b).cast());
                let t0 = _mm_and_si128(c, mask);
                let t1 = _mm_and_si128(_mm_srli_epi16(c, 2), mask);
                let t2 = _mm_and_si128(_mm_srli_epi16(c, 4), mask);
                let t3 = _mm_and_si128(_mm_srli_epi16(c, 6), mask);
                let q0 = _mm_loadu_si128(pq.add(64 * b).cast());
                let q1 = _mm_loadu_si128(pq.add(64 * b + 16).cast());
                let q2 = _mm_loadu_si128(pq.add(64 * b + 32).cast());
                let q3 = _mm_loadu_si128(pq.add(64 * b + 48).cast());
                let s = _mm_add_epi16(
                    _mm_add_epi16(_mm_maddubs_epi16(q0, t0), _mm_maddubs_epi16(q1, t1)),
                    _mm_add_epi16(_mm_maddubs_epi16(q2, t2), _mm_maddubs_epi16(q3, t3)),
                );
                acc = _mm_add_epi32(acc, _mm_madd_epi16(s, ones));
            }
            let mut l = [0i32; 4];
            _mm_storeu_si128(l.as_mut_ptr().cast(), acc);
            l.iter().map(|&x| x as u32).fold(0u32, u32::wrapping_add)
        }
    }

    pub(super) fn dot2(q: &[u8], code: &[u8]) -> u32 {
        // SAFETY: `forms` hands this function out only on a CPU with AVX2
        unsafe { dot2_in(q, code) }
    }

    fn hsum128(v: __m128i) -> u32 {
        let mut l = [0i32; 4];
        // SAFETY: stores 16 bytes into a 16-byte array; SSE2 is the baseline
        unsafe { _mm_storeu_si128(l.as_mut_ptr().cast(), v) };
        l.iter().map(|&x| x as u32).fold(0u32, u32::wrapping_add)
    }

    /// As `dot4_in`, with `vpdpbusd`: the query bytes (0 to 255) are its unsigned operand and the nibbles (0 to 15) its signed one, four
    /// products into each `i32` lane, no offset and no saturation.
    #[target_feature(enable = "avx2,avxvnni")]
    fn dot4_vnni_in(q: &[u8], code: &[u8]) -> u32 {
        let blocks = code.len() / 32;
        let (pq, pc) = (q.as_ptr(), code.as_ptr());
        // SAFETY: a block reads 32 bytes of the code and 64 of the query, both below their lengths; the features are those of this function
        unsafe {
            let mask = _mm256_set1_epi8(0x0f);
            // one accumulator for the low nibbles and one for the high ones, and two blocks a step, so that four chains of `vpdpbusd` run side by side
            let mut acc = [_mm256_setzero_si256(); 4];
            let mut b = 0;
            while b < blocks {
                for k in 0..2.min(blocks - b) {
                    let c = _mm256_loadu_si256(pc.add(32 * (b + k)).cast());
                    let lo = _mm256_and_si256(c, mask);
                    let hi = _mm256_and_si256(_mm256_srli_epi16(c, 4), mask);
                    let ql = _mm256_loadu_si256(pq.add(64 * (b + k)).cast());
                    let qh = _mm256_loadu_si256(pq.add(64 * (b + k) + 32).cast());
                    acc[2 * k] = _mm256_dpbusd_avx_epi32(acc[2 * k], ql, lo);
                    acc[2 * k + 1] = _mm256_dpbusd_avx_epi32(acc[2 * k + 1], qh, hi);
                }
                b += 2;
            }
            let sum = _mm256_add_epi32(
                _mm256_add_epi32(acc[0], acc[1]),
                _mm256_add_epi32(acc[2], acc[3]),
            );
            hsum(sum)
        }
    }

    pub(super) fn dot4_vnni(q: &[u8], code: &[u8]) -> u32 {
        // SAFETY: `forms` hands this function out only on a CPU with AVX2 and AVX-VNNI
        unsafe { dot4_vnni_in(q, code) }
    }

    /// As `dot2_in`, with `vpdpbusd`, two blocks (32 bytes of code) a step: the bit pair `t` of the 32 bytes against the 16 query bytes of the
    /// term `t` of each of the two blocks. A last single block goes through the 128-bit form.
    #[target_feature(enable = "avx2,avxvnni")]
    fn dot2_vnni_in(q: &[u8], code: &[u8]) -> u32 {
        let blocks = code.len() / 16;
        let (pq, pc) = (q.as_ptr(), code.as_ptr());
        let mut b = 0;
        // SAFETY: a block reads 16 bytes of the code and 64 of the query, both below their lengths; the features are those of this function
        unsafe {
            let mask = _mm256_set1_epi8(3);
            // one accumulator per bit pair, so that four chains of `vpdpbusd` run side by side
            let mut acc = [_mm256_setzero_si256(); 4];
            while b + 2 <= blocks {
                let c = _mm256_loadu_si256(pc.add(16 * b).cast());
                let lane = |t: usize| {
                    _mm256_inserti128_si256(
                        _mm256_castsi128_si256(_mm_loadu_si128(pq.add(64 * b + 16 * t).cast())),
                        _mm_loadu_si128(pq.add(64 * (b + 1) + 16 * t).cast()),
                        1,
                    )
                };
                acc[0] = _mm256_dpbusd_avx_epi32(acc[0], lane(0), _mm256_and_si256(c, mask));
                acc[1] = _mm256_dpbusd_avx_epi32(
                    acc[1],
                    lane(1),
                    _mm256_and_si256(_mm256_srli_epi16(c, 2), mask),
                );
                acc[2] = _mm256_dpbusd_avx_epi32(
                    acc[2],
                    lane(2),
                    _mm256_and_si256(_mm256_srli_epi16(c, 4), mask),
                );
                acc[3] = _mm256_dpbusd_avx_epi32(
                    acc[3],
                    lane(3),
                    _mm256_and_si256(_mm256_srli_epi16(c, 6), mask),
                );
                b += 2;
            }
            let mut total = hsum(_mm256_add_epi32(
                _mm256_add_epi32(acc[0], acc[1]),
                _mm256_add_epi32(acc[2], acc[3]),
            ));
            if b < blocks {
                let m = _mm_set1_epi8(3);
                let c = _mm_loadu_si128(pc.add(16 * b).cast());
                let mut a = _mm_setzero_si128();
                a = _mm_dpbusd_avx_epi32(
                    a,
                    _mm_loadu_si128(pq.add(64 * b).cast()),
                    _mm_and_si128(c, m),
                );
                a = _mm_dpbusd_avx_epi32(
                    a,
                    _mm_loadu_si128(pq.add(64 * b + 16).cast()),
                    _mm_and_si128(_mm_srli_epi16(c, 2), m),
                );
                a = _mm_dpbusd_avx_epi32(
                    a,
                    _mm_loadu_si128(pq.add(64 * b + 32).cast()),
                    _mm_and_si128(_mm_srli_epi16(c, 4), m),
                );
                a = _mm_dpbusd_avx_epi32(
                    a,
                    _mm_loadu_si128(pq.add(64 * b + 48).cast()),
                    _mm_and_si128(_mm_srli_epi16(c, 6), m),
                );
                total = total.wrapping_add(hsum128(a));
            }
            total
        }
    }

    pub(super) fn dot2_vnni(q: &[u8], code: &[u8]) -> u32 {
        // SAFETY: `forms` hands this function out only on a CPU with AVX2 and AVX-VNNI
        unsafe { dot2_vnni_in(q, code) }
    }

    /// As `dot4_vnni_in` on 512-bit registers: two blocks (64 bytes of code) a step, the query halves of the two blocks side by side. A last
    /// single block goes through the 256-bit form of the same instruction.
    #[target_feature(enable = "avx2,avx512f,avx512bw,avx512vl,avx512vnni")]
    fn dot4_vnni512_in(q: &[u8], code: &[u8]) -> u32 {
        let blocks = code.len() / 32;
        let (pq, pc) = (q.as_ptr(), code.as_ptr());
        let mut b = 0;
        // SAFETY: a block reads 32 bytes of the code and 64 of the query, both below their lengths; the features are those of this function
        unsafe {
            let mask = _mm512_set1_epi8(0x0f);
            // the low and the high nibbles in two accumulators: two chains of `vpdpbusd` side by side
            let (mut acc_lo, mut acc_hi) = (_mm512_setzero_si512(), _mm512_setzero_si512());
            while b + 2 <= blocks {
                let c = _mm512_loadu_si512(pc.add(32 * b).cast());
                let lo = _mm512_and_si512(c, mask);
                let hi = _mm512_and_si512(_mm512_srli_epi16(c, 4), mask);
                let join = |at: usize| {
                    _mm512_inserti64x4(
                        _mm512_castsi256_si512(_mm256_loadu_si256(pq.add(at).cast())),
                        _mm256_loadu_si256(pq.add(at + 64).cast()),
                        1,
                    )
                };
                acc_lo = _mm512_dpbusd_epi32(acc_lo, join(64 * b), lo);
                acc_hi = _mm512_dpbusd_epi32(acc_hi, join(64 * b + 32), hi);
                b += 2;
            }
            let mut total = _mm512_reduce_add_epi32(_mm512_add_epi32(acc_lo, acc_hi)) as u32;
            if b < blocks {
                let m = _mm256_set1_epi8(0x0f);
                let c = _mm256_loadu_si256(pc.add(32 * b).cast());
                let mut a = _mm256_setzero_si256();
                a = _mm256_dpbusd_epi32(
                    a,
                    _mm256_loadu_si256(pq.add(64 * b).cast()),
                    _mm256_and_si256(c, m),
                );
                a = _mm256_dpbusd_epi32(
                    a,
                    _mm256_loadu_si256(pq.add(64 * b + 32).cast()),
                    _mm256_and_si256(_mm256_srli_epi16(c, 4), m),
                );
                total = total.wrapping_add(hsum(a));
            }
            total
        }
    }

    pub(super) fn dot4_vnni512(q: &[u8], code: &[u8]) -> u32 {
        // SAFETY: `forms` hands this function out only on a CPU with AVX-512 F, BW, VL and VNNI
        unsafe { dot4_vnni512_in(q, code) }
    }

    /// As `dot2_vnni_in` on 512-bit registers: four blocks (64 bytes of code) a step. The last blocks (fewer than four) go one by one
    /// through the 128-bit form.
    #[target_feature(enable = "avx2,avx512f,avx512bw,avx512vl,avx512vnni")]
    fn dot2_vnni512_in(q: &[u8], code: &[u8]) -> u32 {
        let blocks = code.len() / 16;
        let (pq, pc) = (q.as_ptr(), code.as_ptr());
        let mut b = 0;
        // SAFETY: a block reads 16 bytes of the code and 64 of the query, both below their lengths; the features are those of this function
        unsafe {
            let mask = _mm512_set1_epi8(3);
            // one accumulator per bit pair: four chains of `vpdpbusd` side by side
            let mut acc = [_mm512_setzero_si512(); 4];
            while b + 4 <= blocks {
                let c = _mm512_loadu_si512(pc.add(16 * b).cast());
                let lane = |t: usize| {
                    let at = |k: usize| _mm_loadu_si128(pq.add(64 * (b + k) + 16 * t).cast());
                    let x = _mm512_castsi128_si512(at(0));
                    let x = _mm512_inserti32x4(x, at(1), 1);
                    let x = _mm512_inserti32x4(x, at(2), 2);
                    _mm512_inserti32x4(x, at(3), 3)
                };
                acc[0] = _mm512_dpbusd_epi32(acc[0], lane(0), _mm512_and_si512(c, mask));
                acc[1] = _mm512_dpbusd_epi32(
                    acc[1],
                    lane(1),
                    _mm512_and_si512(_mm512_srli_epi16(c, 2), mask),
                );
                acc[2] = _mm512_dpbusd_epi32(
                    acc[2],
                    lane(2),
                    _mm512_and_si512(_mm512_srli_epi16(c, 4), mask),
                );
                acc[3] = _mm512_dpbusd_epi32(
                    acc[3],
                    lane(3),
                    _mm512_and_si512(_mm512_srli_epi16(c, 6), mask),
                );
                b += 4;
            }
            let both = _mm512_add_epi32(
                _mm512_add_epi32(acc[0], acc[1]),
                _mm512_add_epi32(acc[2], acc[3]),
            );
            let mut total = _mm512_reduce_add_epi32(both) as u32;
            while b < blocks {
                let m = _mm_set1_epi8(3);
                let c = _mm_loadu_si128(pc.add(16 * b).cast());
                let mut a = _mm_setzero_si128();
                a = _mm_dpbusd_epi32(
                    a,
                    _mm_loadu_si128(pq.add(64 * b).cast()),
                    _mm_and_si128(c, m),
                );
                a = _mm_dpbusd_epi32(
                    a,
                    _mm_loadu_si128(pq.add(64 * b + 16).cast()),
                    _mm_and_si128(_mm_srli_epi16(c, 2), m),
                );
                a = _mm_dpbusd_epi32(
                    a,
                    _mm_loadu_si128(pq.add(64 * b + 32).cast()),
                    _mm_and_si128(_mm_srli_epi16(c, 4), m),
                );
                a = _mm_dpbusd_epi32(
                    a,
                    _mm_loadu_si128(pq.add(64 * b + 48).cast()),
                    _mm_and_si128(_mm_srli_epi16(c, 6), m),
                );
                total = total.wrapping_add(hsum128(a));
                b += 1;
            }
            total
        }
    }

    pub(super) fn dot2_vnni512(q: &[u8], code: &[u8]) -> u32 {
        // SAFETY: `forms` hands this function out only on a CPU with AVX-512 F, BW, VL and VNNI
        unsafe { dot2_vnni512_in(q, code) }
    }
}

#[cfg(target_arch = "aarch64")]
#[allow(unused_unsafe)] // which intrinsics need `unsafe` depends on the features of the target
mod arm {
    use std::arch::aarch64::*;

    /// 16 bytes of code per step: for each of the 4 planes `vcnt` counts the bits of `code & plane` per byte, `vpaddl` and `vpadal` add them
    /// into `u32` lanes. Integer, so the total is that of the portable form. The last bytes (fewer than 16) go by words.
    #[target_feature(enable = "neon")]
    fn dot1_in(code: &[u8], planes: &[u8]) -> u32 {
        let n = code.len();
        let mut at = 0;
        let mut total = 0u32;
        // SAFETY: every load reads 16 bytes below n of the code and of a plane (the planes hold 4 * n bytes); the feature is that of this function
        unsafe {
            let mut acc = [vdupq_n_u32(0); 4];
            while at + 16 <= n {
                let c = vld1q_u8(code.as_ptr().add(at));
                for k in 0..4 {
                    let p = vld1q_u8(planes.as_ptr().add(k * n + at));
                    let cnt = vcntq_u8(vandq_u8(c, p));
                    acc[k] = vpadalq_u16(acc[k], vpaddlq_u8(cnt));
                }
                at += 16;
            }
            for k in 0..4 {
                total += vaddvq_u32(acc[k]) << k;
            }
        }
        while at + 8 <= n {
            let c = u64::from_le_bytes(code[at..at + 8].try_into().expect("8 bytes"));
            for k in 0..4 {
                let p = u64::from_le_bytes(
                    planes[k * n + at..k * n + at + 8]
                        .try_into()
                        .expect("8 bytes"),
                );
                total += (c & p).count_ones() << k;
            }
            at += 8;
        }
        total
    }

    pub(super) fn dot1(code: &[u8], planes: &[u8]) -> u32 {
        // SAFETY: `forms` hands this function out only on a CPU with NEON
        unsafe { dot1_in(code, planes) }
    }

    /// `udot` (`vdotq_u32`) adds four products of unsigned bytes into each `u32` lane; exact. Layout as in the portable form: the low nibbles
    /// of 32 bytes are the dimensions 0..32 of the block and the high nibbles 32..64.
    #[target_feature(enable = "neon,dotprod")]
    fn dot4_in(q: &[u8], code: &[u8]) -> u32 {
        let blocks = code.len() / 32;
        // SAFETY: a block reads 32 bytes of the code and 64 of the query, both below their lengths; the features are those of this function
        unsafe {
            let mask = vdupq_n_u8(0x0f);
            let mut acc = vdupq_n_u32(0);
            for b in 0..blocks {
                let (pq, pc) = (q.as_ptr().add(64 * b), code.as_ptr().add(32 * b));
                for half in 0..2 {
                    let c = vld1q_u8(pc.add(16 * half));
                    acc = vdotq_u32(acc, vld1q_u8(pq.add(16 * half)), vandq_u8(c, mask));
                    acc = vdotq_u32(acc, vld1q_u8(pq.add(32 + 16 * half)), vshrq_n_u8(c, 4));
                }
            }
            vaddvq_u32(acc)
        }
    }

    pub(super) fn dot4(q: &[u8], code: &[u8]) -> u32 {
        // SAFETY: `forms` hands this function out only on a CPU with `dotprod`
        unsafe { dot4_in(q, code) }
    }

    /// as `dot4_in`; the bit pair `t` of byte `j` of a 16-byte block is the dimension `16 t + j`
    #[target_feature(enable = "neon,dotprod")]
    fn dot2_in(q: &[u8], code: &[u8]) -> u32 {
        let blocks = code.len() / 16;
        // SAFETY: a block reads 16 bytes of the code and 64 of the query, both below their lengths; the features are those of this function
        unsafe {
            let mask = vdupq_n_u8(3);
            let mut acc = vdupq_n_u32(0);
            for b in 0..blocks {
                let pq = q.as_ptr().add(64 * b);
                let c = vld1q_u8(code.as_ptr().add(16 * b));
                acc = vdotq_u32(acc, vld1q_u8(pq), vandq_u8(c, mask));
                acc = vdotq_u32(acc, vld1q_u8(pq.add(16)), vandq_u8(vshrq_n_u8(c, 2), mask));
                acc = vdotq_u32(acc, vld1q_u8(pq.add(32)), vandq_u8(vshrq_n_u8(c, 4), mask));
                acc = vdotq_u32(acc, vld1q_u8(pq.add(48)), vshrq_n_u8(c, 6));
            }
            vaddvq_u32(acc)
        }
    }

    pub(super) fn dot2(q: &[u8], code: &[u8]) -> u32 {
        // SAFETY: `forms` hands this function out only on a CPU with `dotprod`
        unsafe { dot2_in(q, code) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gauss(state: &mut u64) -> f32 {
        let u = |s: &mut u64| ((next(s) >> 11) as f64 + 1.0) / (1u64 << 53) as f64;
        let (a, b) = (u(state), u(state));
        ((-2.0 * a.ln()).sqrt() * (2.0 * std::f64::consts::PI * b).cos()) as f32
    }

    /// clustered data: rows are a centre plus noise, so that the centroid is not zero
    fn data(n: usize, dim: usize, seed: u64) -> Vec<f32> {
        let mut s = seed;
        let centres: Vec<f32> = (0..8 * dim).map(|_| gauss(&mut s)).collect();
        let mut out = Vec::with_capacity(n * dim);
        for i in 0..n {
            let c = &centres[(i % 8) * dim..(i % 8 + 1) * dim];
            out.extend(c.iter().map(|x| x + 0.7 * gauss(&mut s)));
        }
        out
    }

    #[test]
    fn the_rotation_keeps_norms_and_is_deterministic() {
        let mut s = 7u64;
        for n in [64usize, 192, 768, 1024] {
            let rot = Rotation::new(n, 42);
            let x: Vec<f32> = (0..n).map(|_| gauss(&mut s)).collect();
            let y: Vec<f32> = (0..n).map(|_| gauss(&mut s)).collect();
            let (mut rx, mut ry, mut t) = (Vec::new(), Vec::new(), Vec::new());
            rot.apply(&x, &mut rx, &mut t);
            rot.apply(&y, &mut ry, &mut t);
            let dot =
                |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(p, q)| f64::from(p * q)).sum::<f64>();
            assert!(
                (dot(&x, &x) - dot(&rx, &rx)).abs() < 1e-3 * dot(&x, &x),
                "norm n {n}"
            );
            assert!(
                (dot(&x, &y) - dot(&rx, &ry)).abs() < 1e-3 * dot(&x, &x),
                "dot n {n}"
            );
            let mut again = Vec::new();
            Rotation::new(n, 42).apply(&x, &mut again, &mut t);
            assert_eq!(rx, again);
            assert_ne!(rx, x);
        }
    }

    #[test]
    fn pack_and_unpack_are_inverse() {
        let mut s = 99u64;
        for bits in [1usize, 2, 4] {
            for padded in [64usize, 128, 768] {
                let u: Vec<u8> = (0..padded)
                    .map(|_| (next(&mut s) as u8) & ((1u8 << bits) - 1))
                    .collect();
                let mut code = vec![0u8; padded * bits / 8];
                pack(bits, &u, &mut code);
                assert_eq!(
                    unpack(bits, &code, padded),
                    u,
                    "bits {bits} padded {padded}"
                );
            }
        }
    }

    /// Every form of the three integer kernels gives the portable value, on random rows and on the extremes (every query byte 255 against
    /// every code at its largest, where a 16-bit step that saturated would show), at several dimensions.
    #[test]
    fn every_form_equals_the_portable_form() {
        let all = forms();
        assert_eq!(all[0].name, "portable");
        let mut s = 5u64;
        for padded in [64usize, 128, 192, 704, 768, 1024, 1536] {
            for case in 0..3 {
                for &bits in &[1usize, 2, 4] {
                    let max = (1u8 << bits) - 1;
                    let u: Vec<u8> = (0..padded)
                        .map(|_| {
                            if case == 2 {
                                max
                            } else {
                                (next(&mut s) as u8) & max
                            }
                        })
                        .collect();
                    let mut code = vec![0u8; padded * bits / 8];
                    pack(bits, &u, &mut code);
                    let qbits = if bits == 1 { 4 } else { 8 };
                    let q: Vec<u8> = (0..padded)
                        .map(|_| {
                            if case == 2 {
                                ((1u16 << qbits) - 1) as u8
                            } else {
                                (next(&mut s) as u8) & ((1u16 << qbits) - 1) as u8
                            }
                        })
                        .collect();
                    // the value from the unpacked code, by hand
                    let want: u32 = if bits == 1 {
                        (0..4)
                            .map(|k| {
                                (0..padded)
                                    .map(|d| u32::from(u[d] & (q[d] >> k) & 1))
                                    .sum::<u32>()
                                    << k
                            })
                            .sum()
                    } else {
                        (0..padded).map(|d| u32::from(u[d]) * u32::from(q[d])).sum()
                    };
                    let planes: Vec<u8> = if bits == 1 {
                        let mut p = vec![0u8; 4 * padded / 8];
                        for (i, &v) in q.iter().enumerate() {
                            for k in 0..4 {
                                p[k * padded / 8 + i / 8] |= ((v >> k) & 1) << (i % 8);
                            }
                        }
                        p
                    } else {
                        Vec::new()
                    };
                    for f in &all {
                        let got = match bits {
                            1 => (f.dot1)(&code, &planes),
                            2 => (f.dot2)(&q, &code),
                            _ => (f.dot4)(&q, &code),
                        };
                        assert_eq!(
                            got, want,
                            "{} bits {bits} padded {padded} case {case}",
                            f.name
                        );
                    }
                }
            }
        }
    }

    /// Codes built under every form give the same estimates to the bit, and the kernel name is one of the known ones.
    #[test]
    fn estimates_are_the_same_bits_in_every_form() {
        let dim = 200;
        let v = data(60, dim, 3);
        let c = mean(&v, dim);
        for bits in [1usize, 2, 4] {
            let mut reference: Option<Vec<(u32, u32)>> = None;
            for f in forms() {
                let rq = Rabitq::new(dim, bits, Metric::L2, Some(&c), 1)
                    .unwrap()
                    .with_form(f);
                let mut codes = RabitqCodes::new();
                for row in v.chunks_exact(dim) {
                    codes.push(&rq, row);
                }
                let q = RabitqQuery::new(&rq, &v[..dim]);
                let mut batch = Vec::new();
                codes.estimate_range(&rq, &q, 0, codes.len(), &mut batch);
                for (r, b) in batch.iter().enumerate() {
                    assert_eq!(*b, codes.estimate(&rq, &q, r));
                }
                let got: Vec<(u32, u32)> = (0..codes.len())
                    .map(|r| {
                        let (s, b) = codes.estimate(&rq, &q, r);
                        (s.to_bits(), b.to_bits())
                    })
                    .collect();
                match &reference {
                    None => reference = Some(got),
                    Some(want) => assert_eq!(&got, want, "{} bits {bits}", f.name),
                }
            }
        }
        assert!(
            [
                "avx512vnni",
                "avxvnni",
                "avx2",
                "neon",
                "neon-dotprod",
                "portable"
            ]
            .contains(&rabitq_kernel_name())
        );
    }

    /// The estimate is near the truth, the error shrinks with the width, and the bound covers the error for nearly every pair
    /// (a probabilistic bound: 1.9 standard deviations of the error, so the test asks for 90 pairs in 100 and not for all).
    #[test]
    fn the_error_bound_holds_on_a_seeded_sample() {
        let (n, dim, nq) = (1500, 192, 20);
        let v = data(n + nq, dim, 11);
        let (rows, queries) = v.split_at(n * dim);
        let c = mean(rows, dim);
        for metric in [Metric::L2, Metric::Dot] {
            let mut mean_errors = Vec::new();
            for bits in [1usize, 2, 4] {
                let rq = Rabitq::new(dim, bits, metric, Some(&c), 5).unwrap();
                let mut codes = RabitqCodes::new();
                for row in rows.chunks_exact(dim) {
                    codes.push(&rq, row);
                }
                let (mut covered, mut total, mut abs, mut scale) = (0usize, 0usize, 0.0f64, 0.0f64);
                for q in queries.chunks_exact(dim) {
                    let prepared = RabitqQuery::new(&rq, q);
                    for (r, row) in rows.chunks_exact(dim).enumerate() {
                        let truth: f32 = match metric {
                            Metric::L2 => -row
                                .iter()
                                .zip(q)
                                .map(|(a, b)| (a - b) * (a - b))
                                .sum::<f32>(),
                            _ => row.iter().zip(q).map(|(a, b)| a * b).sum::<f32>(),
                        };
                        let (est, bound) = codes.estimate(&rq, &prepared, r);
                        let err = (est - truth).abs();
                        covered += usize::from(err <= bound);
                        total += 1;
                        abs += f64::from(err);
                        scale += f64::from(truth.abs());
                    }
                }
                let rate = covered as f64 / total as f64;
                mean_errors.push(abs / scale);
                assert!(
                    rate >= 0.90,
                    "{metric:?} bits {bits}: the bound covers {rate:.4} of the pairs"
                );
            }
            assert!(
                mean_errors[0] > mean_errors[1] && mean_errors[1] > mean_errors[2],
                "{metric:?}: the relative error must fall with the width: {mean_errors:?}"
            );
        }
    }

    /// Recall at tiny scale: the estimate picks `k * factor` rows and the exact distance reranks them.
    #[test]
    fn recall_smoke_at_tiny_scale() {
        let (n, dim, nq, k) = (2000, 128, 30, 10);
        let v = data(n + nq, dim, 21);
        let (rows, queries) = v.split_at(n * dim);
        let c = mean(rows, dim);
        for (bits, factor, want) in [(1usize, 10usize, 0.85), (2, 5, 0.93), (4, 3, 0.97)] {
            let rq = Rabitq::new(dim, bits, Metric::L2, Some(&c), 9).unwrap();
            let mut codes = RabitqCodes::new();
            for row in rows.chunks_exact(dim) {
                codes.push(&rq, row);
            }
            let exact = |q: &[f32], r: usize| -> f32 {
                -rows[r * dim..(r + 1) * dim]
                    .iter()
                    .zip(q)
                    .map(|(a, b)| (a - b) * (a - b))
                    .sum::<f32>()
            };
            let mut hit = 0;
            for q in queries.chunks_exact(dim) {
                let mut truth: Vec<(usize, f32)> = (0..n).map(|r| (r, exact(q, r))).collect();
                truth.sort_by(|a, b| b.1.total_cmp(&a.1));
                let truth: Vec<usize> = truth[..k].iter().map(|t| t.0).collect();
                let prepared = RabitqQuery::new(&rq, q);
                let mut picked: Vec<(usize, f32)> = codes
                    .top(&rq, &prepared, k * factor)
                    .iter()
                    .map(|&(r, _)| (r as usize, exact(q, r as usize)))
                    .collect();
                picked.sort_by(|a, b| b.1.total_cmp(&a.1));
                hit += picked[..k].iter().filter(|p| truth.contains(&p.0)).count();
            }
            let recall = hit as f64 / (nq * k) as f64;
            assert!(
                recall >= want,
                "bits {bits} factor {factor}: recall {recall:.3}"
            );
        }
    }

    /// Inner-product data that is not normalized: long rows with a common part, and queries a sixteenth of their length. The codes must rank as
    /// well for a short query as for a long one (a dot product only scales with the query), so the centroid may not add its length to the error.
    #[test]
    fn a_short_query_ranks_long_rows_by_dot_product() {
        let (n, dim, nq, k) = (2000, 128, 30, 10);
        let v = data(n + nq, dim, 33);
        let (rows, queries) = v.split_at(n * dim);
        let mut s = 34u64;
        let common: Vec<f32> = (0..dim).map(|_| 3.0 * gauss(&mut s)).collect();
        let rows: Vec<f32> = rows
            .chunks_exact(dim)
            .flat_map(|r| r.iter().zip(&common).map(|(x, c)| x + c))
            .collect();
        let c = mean(&rows, dim);
        let exact = |q: &[f32], r: usize| -> f32 {
            rows[r * dim..(r + 1) * dim]
                .iter()
                .zip(q)
                .map(|(a, b)| a * b)
                .sum::<f32>()
        };
        for (bits, factor, want) in [(1usize, 10usize, 0.85), (2, 5, 0.93), (4, 3, 0.97)] {
            let rq = Rabitq::new(dim, bits, Metric::Dot, Some(&c), 9).unwrap();
            let mut codes = RabitqCodes::new();
            for row in rows.chunks_exact(dim) {
                codes.push(&rq, row);
            }
            for scale in [1.0f32, 1.0 / 16.0] {
                let mut hit = 0;
                for q in queries.chunks_exact(dim) {
                    let q: Vec<f32> = q.iter().map(|x| x * scale).collect();
                    let mut truth: Vec<(u32, f32)> =
                        (0..n).map(|r| (r as u32, exact(&q, r))).collect();
                    truth.sort_by(|a, b| b.1.total_cmp(&a.1));
                    let picked = codes.top(&rq, &RabitqQuery::new(&rq, &q), k * factor);
                    hit += truth[..k]
                        .iter()
                        .filter(|t| picked.iter().any(|p| p.0 == t.0))
                        .count();
                }
                let recall = hit as f64 / (nq * k) as f64;
                assert!(
                    recall >= want,
                    "bits {bits} factor {factor} query scale {scale}: recall {recall:.3}"
                );
            }
        }
    }

    /// A centroid near zero makes the multiple of it that the query gives up larger than an f32 holds; the estimates stay finite.
    #[test]
    fn a_centroid_near_zero_keeps_dot_estimates_finite() {
        let (rq, codes) =
            Rabitq::encode_rows(&[0.0, 0.0, 2e-22, 0.0], 2, 1, Metric::Dot, 3).unwrap();
        let q = RabitqQuery::new(&rq, &[1e17, 0.0]);
        for r in 0..codes.len() {
            let (score, bound) = codes.estimate(&rq, &q, r);
            assert!(
                score.is_finite() && bound.is_finite(),
                "row {r}: {score} {bound}"
            );
        }
    }

    #[test]
    fn a_centroid_too_short_for_f32_keeps_the_order_of_dot_products() {
        let p = |e: i32| 2f32.powi(e);
        let (rq, codes) =
            Rabitq::encode_rows(&[0.0, 0.0, p(-79), 0.0], 2, 1, Metric::Dot, 3).unwrap();
        let q = RabitqQuery::new(&rq, &[p(56), 0.0]);
        let (zero, _) = codes.estimate(&rq, &q, 0);
        let (long, _) = codes.estimate(&rq, &q, 1);
        assert!(long > zero, "{long} {zero}"); // the true dot products are 2^-23 and 0
    }

    #[test]
    fn a_row_at_the_centroid_is_exact_and_bad_input_is_refused() {
        let dim = 64;
        let c = vec![0.5f32; dim];
        let rq = Rabitq::new(dim, 4, Metric::L2, Some(&c), 1).unwrap();
        let mut codes = RabitqCodes::new();
        codes.push(&rq, &c);
        let q: Vec<f32> = (0..dim).map(|i| i as f32 / 10.0).collect();
        let (est, _) = codes.estimate(&rq, &RabitqQuery::new(&rq, &q), 0);
        let truth: f32 = -q
            .iter()
            .zip(&c)
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f32>();
        assert!((est - truth).abs() < 1e-3 * truth.abs());
        assert!(Rabitq::new(dim, 3, Metric::L2, None, 1).is_err());
        assert!(Rabitq::new(1, 1, Metric::L2, None, 1).is_err());
        assert!(Rabitq::new(dim, 2, Metric::L2, Some(&c[..10]), 1).is_err());
    }
}
