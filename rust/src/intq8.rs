//! The dot of a query with SQ8 codes in integers (issue #752), for the walk of a graph and the scan of the coded tail. The query is rounded once per segment to
//! 16-bit integers, and each step of the kernel then multiplies 16 codes, where the float kernel converts and multiplies 8. The
//! walk only orders candidates with it: every distance that a search returns comes from the rescore, and `error` widens the bound
//! between a code distance and that rescore (`Search::rounding`, and `CodedQuery::widen` in the tail).
//!
//! The sums are exact integers, so the AVX-VNNI and AVX2 forms (x86-64), the NEON form (aarch64) and the portable form give the same bits.
//! AVX-VNNI is taken where the CPU has it, which all cores of a processor share. Measured by core type on a hybrid CPU (issue #752), a walk
//! with it was 0.5 to 6% faster than with AVX2 on the efficiency cores and within 2% of it on the performance cores.

/// A query rounded to integers: `q[i]` is about `values[i] * unit`.
pub(crate) struct IntQuery {
    values: Vec<i16>,
    unit: f32,
    /// the Euclidean norm of `q - values * unit`: a dot with a row of codes `c` is off by at most `error * |c|`
    pub(crate) error: f32,
}

impl IntQuery {
    /// `None` for a query that is zero, not finite, or so small that the squares of what the rounding loses underflow (`error` would read
    /// 0): the float kernel answers
    pub(crate) fn new(q: &[f32]) -> Option<IntQuery> {
        if !q.iter().all(|x| x.is_finite()) {
            return None;
        }
        let max = q.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
        if max < 1e-12 {
            return None;
        }
        // a lane of an accumulator takes 2 products of every 16 dimensions, so `dim / 8` of them, each at most `limit * 128`
        // (`limit` stays one below the largest `i16`, so that the rounding of the scale cannot pass it)
        let limit =
            (i32::MAX as usize / (128 * (q.len() / 8 + 2))).min(i16::MAX as usize - 1) as f32;
        let (scale, unit) = (limit / max, max / limit);
        if !(scale.is_finite() && unit > 0.0) {
            return None;
        }
        let mut values = vec![0i16; q.len()];
        let lost = quantize(q, scale, unit, &mut values);
        Some(IntQuery {
            values,
            unit,
            error: lost.sqrt(),
        })
    }

    /// the dots of the query with four rows of codes, each as long as the query
    #[inline]
    pub(crate) fn dot4(&self, rows: [&[i8]; 4]) -> [f32; 4] {
        let n = self.values.len();
        let rows = rows.map(|c| &c[..n]);
        dot4(&self.values, rows).map(|d| d as f32 * self.unit)
    }

    /// the dot of the query with one row of codes: the same number as the row gets in `dot4`
    #[inline]
    pub(crate) fn dot(&self, row: &[i8]) -> f32 {
        let row = &row[..self.values.len()];
        dot1(&self.values, row) as f32 * self.unit
    }
}

/// the dimensions that the portable dot adds in `i32` at a time: `256 * i16::MAX * 128` is below `i32::MAX`
const BLOCK: usize = 256;

/// the exact dot, in the portable form
fn portable_dot(q: &[i16], row: &[i8]) -> i64 {
    q.chunks(BLOCK)
        .zip(row.chunks(BLOCK))
        .map(|(q, c)| {
            let block: i32 = q
                .iter()
                .zip(c)
                .map(|(&a, &b)| i32::from(a) * i32::from(b))
                .sum();
            i64::from(block)
        })
        .sum()
}

#[cfg(target_arch = "x86_64")]
fn has_vnni() -> bool {
    std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("avxvnni")
}

/// the exact dots of `rows`, each as long as `q`
fn dot4(q: &[i16], rows: [&[i8]; 4]) -> [i64; 4] {
    #[cfg(target_arch = "x86_64")]
    if has_vnni() {
        // SAFETY: the CPU has AVX2 and AVX-VNNI
        return unsafe { x86::vnni(q, rows) };
    }
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the CPU has AVX2
        return unsafe { x86::dot4(q, rows) };
    }
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: the CPU has NEON
        return rows.map(|c| unsafe { arm::dot1(q, c) });
    }
    rows.map(|c| portable_dot(q, c))
}

/// `dot4` for one row
fn dot1(q: &[i16], row: &[i8]) -> i64 {
    #[cfg(target_arch = "x86_64")]
    if has_vnni() {
        // SAFETY: the CPU has AVX2 and AVX-VNNI
        return unsafe { x86::vnni(q, [row]) }[0];
    }
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the CPU has AVX2
        return unsafe { x86::dot1(q, row) };
    }
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: the CPU has NEON
        return unsafe { arm::dot1(q, row) };
    }
    portable_dot(q, row)
}

/// Writes `q * scale`, rounded to the nearest integer (ties to even), into `out` and returns the squared norm of `q - out * unit`.
/// `q` is finite and its largest value times `scale` fits an `i16`.
fn quantize(q: &[f32], scale: f32, unit: f32, out: &mut [i16]) -> f32 {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the CPU has AVX2
        return unsafe { x86::quantize(q, scale, unit, out) };
    }
    portable_quantize(q, scale, unit, out)
}

/// `quantize` in the portable form: eight sums side by side, as the lanes of the AVX2 form, so that the norm has the same bits
fn portable_quantize(q: &[f32], scale: f32, unit: f32, out: &mut [i16]) -> f32 {
    let mut lanes = [0.0f32; 8];
    let whole = q.len() - q.len() % 16;
    for (x, v) in q[..whole].chunks(8).zip(out[..whole].chunks_mut(8)) {
        for ((&x, v), lane) in x.iter().zip(v).zip(&mut lanes) {
            *lane += one(x, scale, unit, v);
        }
    }
    lanes.iter().sum::<f32>() + rest(&q[whole..], scale, unit, &mut out[whole..])
}

/// rounds one value and returns the square of what the rounding lost
fn one(x: f32, scale: f32, unit: f32, out: &mut i16) -> f32 {
    *out = (x * scale).round_ties_even() as i16;
    let d = x - f32::from(*out) * unit;
    d * d
}

/// the values that do not fill a register, one by one
fn rest(q: &[f32], scale: f32, unit: f32, out: &mut [i16]) -> f32 {
    q.iter()
        .zip(out)
        .map(|(&x, v)| one(x, scale, unit, v))
        .sum()
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use std::arch::x86_64::*;

    /// 16 codes from `at`, widened to 16-bit integers
    #[inline]
    #[target_feature(enable = "avx2")]
    fn widen(row: &[i8], at: usize) -> __m256i {
        debug_assert!(at + 16 <= row.len());
        // SAFETY: the callers keep `at + 16` within the row
        _mm256_cvtepi8_epi16(unsafe { _mm_loadu_si128(row.as_ptr().add(at).cast()) })
    }

    /// 16 values of the query from `at`
    #[inline]
    #[target_feature(enable = "avx2")]
    fn load(q: &[i16], at: usize) -> __m256i {
        debug_assert!(at + 16 <= q.len());
        // SAFETY: the callers keep `at + 16` within the query
        unsafe { _mm256_loadu_si256(q.as_ptr().add(at).cast()) }
    }

    /// the sum of the lanes of a register, exact
    #[inline]
    #[target_feature(enable = "avx2")]
    fn sum(a: __m256i) -> i64 {
        let mut lanes = [0i32; 8];
        // SAFETY: the array holds the 32 bytes of the register
        unsafe { _mm256_storeu_si256(lanes.as_mut_ptr().cast(), a) };
        lanes.iter().map(|&x| i64::from(x)).sum()
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn quantize(q: &[f32], scale: f32, unit: f32, out: &mut [i16]) -> f32 {
        let (scales, units) = (_mm256_set1_ps(scale), _mm256_set1_ps(unit));
        let mut lost = _mm256_setzero_ps();
        let whole = q.len() - q.len() % 16;
        for at in (0..whole).step_by(16) {
            let mut halves = [_mm256_setzero_si256(); 2];
            for (h, half) in halves.iter_mut().enumerate() {
                // SAFETY: `at + 16 <= whole <= q.len()`
                let x = unsafe { _mm256_loadu_ps(q.as_ptr().add(at + 8 * h)) };
                // rounds to the nearest, ties to even, as `round_ties_even` does
                *half = _mm256_cvtps_epi32(_mm256_mul_ps(x, scales));
                let d = _mm256_sub_ps(x, _mm256_mul_ps(_mm256_cvtepi32_ps(*half), units));
                lost = _mm256_add_ps(lost, _mm256_mul_ps(d, d));
            }
            // the pack works in the two halves of the register apart: the permute puts the 16 values back in order
            let packed =
                _mm256_permute4x64_epi64::<0b11_01_10_00>(_mm256_packs_epi32(halves[0], halves[1]));
            // SAFETY: `out` is as long as `q`
            unsafe { _mm256_storeu_si256(out.as_mut_ptr().add(at).cast(), packed) };
        }
        let mut lanes = [0.0f32; 8];
        // SAFETY: the array holds the 32 bytes of the register
        unsafe { _mm256_storeu_ps(lanes.as_mut_ptr(), lost) };
        lanes.iter().sum::<f32>() + super::rest(&q[whole..], scale, unit, &mut out[whole..])
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn dot4(q: &[i16], rows: [&[i8]; 4]) -> [i64; 4] {
        let mut acc = [_mm256_setzero_si256(); 4];
        let whole = q.len() - q.len() % 16;
        for at in (0..whole).step_by(16) {
            let x = load(q, at);
            for m in 0..4 {
                acc[m] = _mm256_add_epi32(acc[m], _mm256_madd_epi16(x, widen(rows[m], at)));
            }
        }
        let mut out = acc.map(|a| sum(a));
        for m in 0..4 {
            out[m] += super::portable_dot(&q[whole..], &rows[m][whole..]);
        }
        out
    }

    /// `dot4` and `dot1` with `vpdpwssd`, which multiplies and adds in one step. Each row has two accumulators that take turns, so that
    /// a step does not wait for the one before. Together a lane of the two takes the products that one lane takes in `dot4`, so the
    /// bound of `IntQuery::new` holds for their sum.
    #[target_feature(enable = "avx2,avxvnni")]
    // `h` is the half of a step: it gives the offset too
    #[allow(clippy::needless_range_loop)]
    pub(super) fn vnni<const M: usize>(q: &[i16], rows: [&[i8]; M]) -> [i64; M] {
        let whole = q.len() - q.len() % 16;
        let pairs = q.len() - q.len() % 32;
        let mut acc = [[_mm256_setzero_si256(); 2]; M];
        for at in (0..pairs).step_by(32) {
            for h in 0..2 {
                let x = load(q, at + 16 * h);
                for m in 0..M {
                    acc[m][h] = _mm256_dpwssd_avx_epi32(acc[m][h], x, widen(rows[m], at + 16 * h));
                }
            }
        }
        if pairs < whole {
            let x = load(q, pairs);
            for m in 0..M {
                acc[m][0] = _mm256_dpwssd_avx_epi32(acc[m][0], x, widen(rows[m], pairs));
            }
        }
        let mut out = acc.map(|[a, b]| sum(_mm256_add_epi32(a, b)));
        for m in 0..M {
            out[m] += super::portable_dot(&q[whole..], &rows[m][whole..]);
        }
        out
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn dot1(q: &[i16], row: &[i8]) -> i64 {
        let mut acc = _mm256_setzero_si256();
        let whole = q.len() - q.len() % 16;
        for at in (0..whole).step_by(16) {
            acc = _mm256_add_epi32(acc, _mm256_madd_epi16(load(q, at), widen(row, at)));
        }
        sum(acc) + super::portable_dot(&q[whole..], &row[whole..])
    }
}

#[cfg(target_arch = "aarch64")]
mod arm {
    use std::arch::aarch64::*;

    #[target_feature(enable = "neon")]
    pub(super) fn dot1(q: &[i16], row: &[i8]) -> i64 {
        let mut acc = [vdupq_n_s32(0); 2];
        let whole = q.len() - q.len() % 16;
        for at in (0..whole).step_by(16) {
            // SAFETY: `at + 16 <= whole`, which is at most the length of the query and of the row (the slice below checks the row)
            let c = unsafe { vld1q_s8(row[at..at + 16].as_ptr()) };
            let halves = [vmovl_s8(vget_low_s8(c)), vmovl_high_s8(c)];
            for (h, (a, c)) in acc.iter_mut().zip(halves).enumerate() {
                // SAFETY: as above
                let x = unsafe { vld1q_s16(q.as_ptr().add(at + 8 * h)) };
                *a = vmlal_s16(*a, vget_low_s16(x), vget_low_s16(c));
                *a = vmlal_high_s16(*a, x, c);
            }
        }
        vaddlvq_s32(acc[0]) + vaddlvq_s32(acc[1]) + super::portable_dot(&q[whole..], &row[whole..])
    }
}

#[cfg(test)]
mod tests {
    use super::{IntQuery, dot1, dot4, portable_dot, portable_quantize, quantize};

    #[test]
    fn the_forms_of_this_cpu_give_the_bits_of_the_portable_form() {
        for dim in [1usize, 15, 16, 17, 31, 32, 33, 49, 255, 768, 771, 4_099] {
            let q: Vec<f32> = (0..dim)
                .map(|i| ((i * 53 % 211) as f32 - 105.0) / 997.0)
                .collect();
            let (mut a, mut b) = (vec![0i16; dim], vec![0i16; dim]);
            let scale = 32_000.0 / 0.11;
            let lost = quantize(&q, scale, 1.0 / scale, &mut a);
            let portable = portable_quantize(&q, scale, 1.0 / scale, &mut b);
            assert_eq!((lost.to_bits(), &a), (portable.to_bits(), &b), "dim {dim}");
            let rows: [Vec<i8>; 4] = [3usize, 89, 127, 251]
                .map(|s| (0..dim).map(|i| (i * s % 256) as u8 as i8).collect());
            let four = dot4(&a, [&rows[0], &rows[1], &rows[2], &rows[3]]);
            for (row, got) in rows.iter().zip(four) {
                assert_eq!(got, portable_dot(&a, row), "dim {dim}");
                assert_eq!(got, dot1(&a, row), "dim {dim}");
            }
        }
    }

    /// every x86-64 form that this CPU runs, not only the one that `dot4` picks, on a query and rows that fill each lane to the bound of
    /// `IntQuery::new`
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn each_x86_form_is_exact_at_the_bound_of_the_lanes() {
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        for dim in [
            1usize, 15, 16, 17, 31, 32, 33, 47, 48, 49, 768, 771, 1_023, 1_024, 4_099, 65_536,
        ] {
            // one size for every value: each rounds to the largest integer that the bound allows
            let flat: Vec<f32> = (0..dim)
                .map(|i| if i % 3 == 0 { -1.0 } else { 1.0 })
                .collect();
            let q = IntQuery::new(&flat).expect("a finite query").values;
            let full: Vec<i8> = flat
                .iter()
                .map(|&x| if x < 0.0 { -128 } else { 127 })
                .collect();
            let mixed: Vec<i8> = (0..dim).map(|i| (i * 89 % 256) as u8 as i8).collect();
            let low = vec![-128i8; dim];
            let rows = [&full[..], &mixed, &low, &full];
            let want = rows.map(|row| portable_dot(&q, row));
            // SAFETY: the CPU has AVX2
            unsafe {
                assert_eq!(super::x86::dot4(&q, rows), want, "dim {dim}");
                assert_eq!(super::x86::dot1(&q, &full), want[0], "dim {dim}");
            }
            if super::has_vnni() {
                // SAFETY: the CPU has AVX2 and AVX-VNNI
                unsafe {
                    assert_eq!(super::x86::vnni(&q, rows), want, "dim {dim}");
                    assert_eq!(super::x86::vnni(&q, [&mixed[..]])[0], want[1], "dim {dim}");
                }
            }
        }
    }

    #[test]
    fn the_integer_dot_stays_within_its_error_of_the_exact_dot() {
        for dim in [1usize, 15, 16, 17, 768, 4_099, 65_536] {
            let q: Vec<f32> = (0..dim)
                .map(|i| ((i * 37 % 101) as f32 - 50.0) / 977.0)
                .collect();
            let iq = IntQuery::new(&q).expect("a finite query that is not zero");
            // the extremes first: every code at -128 and at 127, the most that a lane takes
            let rows: [Vec<i8>; 4] = [
                vec![-128; dim],
                vec![127; dim],
                (0..dim).map(|i| (i * 89 % 256) as u8 as i8).collect(),
                q.iter()
                    .map(|&x| if x < 0.0 { -128 } else { 127 })
                    .collect(),
            ];
            let four = iq.dot4([&rows[0], &rows[1], &rows[2], &rows[3]]);
            for (row, got) in rows.iter().zip(four) {
                assert_eq!(iq.dot(row).to_bits(), got.to_bits(), "dim {dim}");
                let exact: f64 = q
                    .iter()
                    .zip(row)
                    .map(|(&a, &b)| f64::from(a) * f64::from(b))
                    .sum();
                let norm = row
                    .iter()
                    .map(|&b| f64::from(b) * f64::from(b))
                    .sum::<f64>()
                    .sqrt();
                let bound = f64::from(iq.error) * norm + exact.abs() * 1e-6 + 1e-6;
                assert!(
                    (f64::from(got) - exact).abs() <= bound,
                    "dim {dim}: {got} against {exact}, bound {bound}"
                );
            }
        }
    }
}
