//! The dot of a query with SQ8 codes in integers (issue #752), for the walk of a graph and the scan of the coded tail. The query is rounded once per segment to
//! 16-bit integers, and each step of the kernel then multiplies 16 codes, where the float kernel converts and multiplies 8. The
//! walk only orders candidates with it: every distance that a search returns comes from the rescore, and `error` widens the bound
//! between a code distance and that rescore (`Search::rounding`, and `CodedQuery::widen` in the tail).
//!
//! The sums are exact integers, so the AVX2 form (x86-64), the NEON form (aarch64) and the portable form give the same bits.

/// A query rounded to integers: `q[i]` is about `values[i] * unit`.
pub(crate) struct IntQuery {
    values: Vec<i16>,
    unit: f32,
    /// the Euclidean norm of `q - values * unit`: a dot with a row of codes `c` is off by at most `error * |c|`
    pub(crate) error: f32,
    /// which of the forms under measurement the dots take, and the query in the order of the split forms
    #[cfg(feature = "kernel-bench")]
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    form: u8,
    #[cfg(feature = "kernel-bench")]
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    split: Vec<i16>,
}

#[cfg(feature = "kernel-bench")]
#[path = "intq8_forms.rs"]
pub mod forms;

impl IntQuery {
    /// `None` for a query that is zero, not finite, or so small that the squares of what the rounding loses underflow (`error` would read
    /// 0): the float kernel answers
    pub(crate) fn new(q: &[f32]) -> Option<IntQuery> {
        #[cfg(feature = "kernel-bench")]
        return IntQuery::in_form(q, forms::walk_form());
        #[cfg(not(feature = "kernel-bench"))]
        IntQuery::rounded(q)
    }

    /// `new` for the scan of the coded tail
    pub(crate) fn for_tail(q: &[f32]) -> Option<IntQuery> {
        #[cfg(feature = "kernel-bench")]
        return IntQuery::in_form(q, forms::tail_form());
        #[cfg(not(feature = "kernel-bench"))]
        IntQuery::rounded(q)
    }

    /// the query for the dots of one form under measurement; `None` for the float form
    #[cfg(feature = "kernel-bench")]
    pub(crate) fn in_form(q: &[f32], form: u8) -> Option<IntQuery> {
        if form == 0 {
            return None;
        }
        assert!(forms::available(usize::from(form)), "no form {form}");
        let mut out = IntQuery::rounded(q)?;
        out.form = form;
        // only the split forms read it: the others pay for nothing that the library does not do
        if form >= 4 {
            out.split = forms::split(&out.values, if form == 6 { 16 } else { 32 });
        }
        Some(out)
    }

    fn rounded(q: &[f32]) -> Option<IntQuery> {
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
            #[cfg(feature = "kernel-bench")]
            form: 1,
            #[cfg(feature = "kernel-bench")]
            split: Vec::new(),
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
        #[cfg(all(feature = "kernel-bench", target_arch = "x86_64"))]
        if self.form > 1 {
            return self.candidate(rows).map(|d| d as f32 * self.unit);
        }
        dot4(&self.values, rows).map(|d| d as f32 * self.unit)
    }

    /// the dot of the query with one row of codes: the same number as the row gets in `dot4`
    #[inline]
    pub(crate) fn dot(&self, row: &[i8]) -> f32 {
        let row = &row[..self.values.len()];
        #[cfg(all(feature = "kernel-bench", target_arch = "x86_64"))]
        if self.form > 1 {
            return self.candidate([row])[0] as f32 * self.unit;
        }
        dot1(&self.values, row) as f32 * self.unit
    }
}

#[cfg(all(feature = "kernel-bench", target_arch = "x86_64"))]
impl IntQuery {
    fn candidate<const M: usize>(&self, rows: [&[i8]; M]) -> [i64; M] {
        let (q, s) = (&self.values, &self.split);
        // SAFETY: `in_form` takes only a form that this CPU runs, and `dot` and `dot4` cut every row to the length of the query
        unsafe {
            match self.form {
                2 => forms::x86::vnni(q, rows),
                3 => forms::x86::sse(q, rows),
                4 => forms::x86::split(q, s, rows),
                5 => forms::x86::split_vnni(q, s, rows),
                _ => forms::x86::split_sse(q, s, rows),
            }
        }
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

/// the exact dots of `rows`, each as long as `q`
fn dot4(q: &[i16], rows: [&[i8]; 4]) -> [i64; 4] {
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

    #[cfg(feature = "kernel-bench")]
    #[test]
    fn every_candidate_form_gives_the_bits_of_the_portable_dot() {
        use super::forms::{FORMS, available};
        for dim in [
            1usize, 15, 16, 17, 31, 32, 33, 63, 768, 771, 1023, 1024, 4_099, 65_536,
        ] {
            let q: Vec<f32> = (0..dim)
                .map(|i| ((i * 37 % 101) as f32 - 50.0) / 977.0)
                .collect();
            // every value of one size fills each lane to the bound that `limit` leaves
            let flat: Vec<f32> = (0..dim)
                .map(|i| if i % 3 == 0 { -1.0 } else { 1.0 })
                .collect();
            for form in (1..FORMS.len()).filter(|&f| available(f)) {
                let iq = IntQuery::in_form(&flat, form as u8).expect("a finite query");
                let row: Vec<i8> = flat
                    .iter()
                    .map(|&x| if x < 0.0 { -128 } else { 127 })
                    .collect();
                let want = portable_dot(&iq.values, &row) as f32 * iq.unit;
                assert_eq!(
                    iq.dot(&row).to_bits(),
                    want.to_bits(),
                    "{} dim {dim}",
                    FORMS[form]
                );
                let four = iq.dot4([&row; 4].map(Vec::as_slice));
                assert_eq!(
                    four.map(f32::to_bits),
                    [want.to_bits(); 4],
                    "{} dim {dim}",
                    FORMS[form]
                );
            }
            // the extremes first
            let rows: [Vec<i8>; 4] = [
                vec![-128; dim],
                q.iter()
                    .map(|&x| if x < 0.0 { -128 } else { 127 })
                    .collect(),
                (0..dim).map(|i| (i * 89 % 256) as u8 as i8).collect(),
                (0..dim).map(|i| (i * 251 % 256) as u8 as i8).collect(),
            ];
            for form in (1..FORMS.len()).filter(|&f| available(f)) {
                let iq =
                    IntQuery::in_form(&q, form as u8).expect("a finite query that is not zero");
                let four = iq.dot4([&rows[0], &rows[1], &rows[2], &rows[3]]);
                for (row, got) in rows.iter().zip(four) {
                    let want = portable_dot(&iq.values, row) as f32 * iq.unit;
                    assert_eq!(got.to_bits(), want.to_bits(), "{} dim {dim}", FORMS[form]);
                    assert_eq!(
                        iq.dot(row).to_bits(),
                        want.to_bits(),
                        "{} dim {dim}",
                        FORMS[form]
                    );
                }
            }
        }
    }

    #[test]
    fn the_forms_of_this_cpu_give_the_bits_of_the_portable_form() {
        for dim in [1usize, 15, 16, 17, 255, 768, 4_099] {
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
