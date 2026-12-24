//! Candidate forms of the integer dot, for measurement only (feature `kernel-bench`, issue #752). Every integer form adds the same exact
//! products as the portable dot, so all give the same bits; they differ in how the 8-bit codes reach 16-bit lanes and how wide a step is.
//!
//! - `avx2`: the form of `intq8` (16 codes, `vpmovsxbw` into a 256-bit register, `vpmaddwd`, `vpaddd`).
//! - `vnni`: the same widening, with `vpdpwssd` (AVX-VNNI) and two accumulators over 32 codes.
//! - `sse`: 16 codes, widened and multiplied in 128-bit registers only.
//! - `split`: no widening instruction. 32 codes are loaded once, and two shifts give the even and the odd codes as 16-bit lanes, each in
//!   place; the query is stored in the same order (even values of a block, then its odd ones).
//! - `split-vnni`: `split` with `vpdpwssd`.
//! - `split-sse`: `split` in 128-bit registers, 16 codes a step.

// the number of a row or of a half gives the offset too, so the loops index by it
#![allow(clippy::needless_range_loop)]

use std::sync::atomic::{AtomicU8, Ordering};

/// the names of the forms; `float` is the float kernel of the index
pub const FORMS: [&str; 7] = [
    "float",
    "avx2",
    "vnni",
    "sse",
    "split",
    "split-vnni",
    "split-sse",
];

static WALK: AtomicU8 = AtomicU8::new(1);
static TAIL: AtomicU8 = AtomicU8::new(1);

/// the forms (indexes into `FORMS`) of the searches from now on: `walk` for the dots of the walk of a graph, `tail` for those of the scan
/// of the coded tail
pub fn set_forms(walk: usize, tail: usize) {
    for form in [walk, tail] {
        assert!(form < FORMS.len() && available(form), "no form {form}");
    }
    WALK.store(walk as u8, Ordering::Relaxed);
    TAIL.store(tail as u8, Ordering::Relaxed);
}

pub(crate) fn walk_form() -> u8 {
    WALK.load(Ordering::Relaxed)
}

pub(crate) fn tail_form() -> u8 {
    TAIL.load(Ordering::Relaxed)
}

/// whether this CPU runs the form
pub fn available(form: usize) -> bool {
    if form >= FORMS.len() {
        return false;
    }
    #[cfg(target_arch = "x86_64")]
    {
        match form {
            // `avx2` is the library's own dispatch: without AVX2 it runs the portable dot (on aarch64 NEON)
            0 | 1 => true,
            2 | 5 => {
                std::arch::is_x86_feature_detected!("avx2")
                    && std::arch::is_x86_feature_detected!("avxvnni")
            }
            _ => std::arch::is_x86_feature_detected!("avx2"),
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        form <= 1
    }
}

/// the values of `q` with each whole block of `block` values reordered: its even ones, then its odd ones
pub(crate) fn split(q: &[i16], block: usize) -> Vec<i16> {
    let mut out = q.to_vec();
    for (from, to) in q.chunks_exact(block).zip(out.chunks_exact_mut(block)) {
        for i in 0..block / 2 {
            to[i] = from[2 * i];
            to[block / 2 + i] = from[2 * i + 1];
        }
    }
    out
}

#[cfg(target_arch = "x86_64")]
pub(crate) mod x86 {
    use std::arch::x86_64::*;

    /// `q` past its last whole block of `block` values is in the order of the row
    fn rest<const M: usize>(q: &[i16], rows: [&[i8]; M], from: usize, out: &mut [i64; M]) {
        for m in 0..M {
            out[m] += super::super::portable_dot(&q[from..], &rows[m][from..]);
        }
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn sum(a: __m256i) -> i64 {
        let mut lanes = [0i32; 8];
        // SAFETY: the array holds the 32 bytes of the register
        unsafe { _mm256_storeu_si256(lanes.as_mut_ptr().cast(), a) };
        lanes.iter().map(|&x| i64::from(x)).sum()
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn sum_sse(a: __m128i) -> i64 {
        let mut lanes = [0i32; 4];
        // SAFETY: the array holds the 16 bytes of the register
        unsafe { _mm_storeu_si128(lanes.as_mut_ptr().cast(), a) };
        lanes.iter().map(|&x| i64::from(x)).sum()
    }

    /// # Safety
    /// the CPU has AVX2 and AVX-VNNI; every row is as long as `q`
    #[target_feature(enable = "avx2,avxvnni")]
    pub(crate) unsafe fn vnni<const M: usize>(q: &[i16], rows: [&[i8]; M]) -> [i64; M] {
        let rows = rows.map(|c| &c[..q.len()]);
        let whole = q.len() - q.len() % 32;
        let mut acc = [[_mm256_setzero_si256(); 2]; M];
        for at in (0..whole).step_by(32) {
            for h in 0..2 {
                // SAFETY: `at + 32 <= whole <= q.len()`
                let x = unsafe { _mm256_loadu_si256(q.as_ptr().add(at + 16 * h).cast()) };
                for m in 0..M {
                    // SAFETY: as above, and the row is as long as `q`
                    let c = unsafe { _mm_loadu_si128(rows[m].as_ptr().add(at + 16 * h).cast()) };
                    acc[m][h] = _mm256_dpwssd_avx_epi32(acc[m][h], x, _mm256_cvtepi8_epi16(c));
                }
            }
        }
        let mut out = acc.map(|[a, b]| sum(_mm256_add_epi32(a, b)));
        rest(q, rows, whole, &mut out);
        out
    }

    /// # Safety
    /// the CPU has AVX2; every row is as long as `q`
    #[target_feature(enable = "avx2")]
    pub(crate) unsafe fn sse<const M: usize>(q: &[i16], rows: [&[i8]; M]) -> [i64; M] {
        let rows = rows.map(|c| &c[..q.len()]);
        let whole = q.len() - q.len() % 16;
        let mut acc = [[_mm_setzero_si128(); 2]; M];
        for at in (0..whole).step_by(16) {
            // SAFETY: `at + 16 <= whole <= q.len()`
            let (lo, hi) = unsafe {
                (
                    _mm_loadu_si128(q.as_ptr().add(at).cast()),
                    _mm_loadu_si128(q.as_ptr().add(at + 8).cast()),
                )
            };
            for m in 0..M {
                // SAFETY: as above, and the row is as long as `q`
                let c = unsafe { _mm_loadu_si128(rows[m].as_ptr().add(at).cast()) };
                let a = _mm_cvtepi8_epi16(c);
                let b = _mm_cvtepi8_epi16(_mm_unpackhi_epi64(c, c));
                acc[m][0] = _mm_add_epi32(acc[m][0], _mm_madd_epi16(lo, a));
                acc[m][1] = _mm_add_epi32(acc[m][1], _mm_madd_epi16(hi, b));
            }
        }
        // each lane is as full as the bound of the query allows, so the two are added in 64 bits
        let mut out = acc.map(|[a, b]| sum_sse(a) + sum_sse(b));
        rest(q, rows, whole, &mut out);
        out
    }

    macro_rules! split256 {
        ($name:ident, $features:literal, $add:expr) => {
            /// # Safety
            /// the CPU has the features of the function; `s` is `split(q, 32)` and every row is as long as `q`
            #[target_feature(enable = $features)]
            pub(crate) unsafe fn $name<const M: usize>(
                q: &[i16],
                s: &[i16],
                rows: [&[i8]; M],
            ) -> [i64; M] {
                let rows = rows.map(|c| &c[..q.len()]);
                let s = &s[..q.len()];
                let whole = q.len() - q.len() % 32;
                let mut acc = [[_mm256_setzero_si256(); 2]; M];
                for at in (0..whole).step_by(32) {
                    // SAFETY: `at + 32 <= whole <= s.len()`
                    let (even, odd) = unsafe {
                        (
                            _mm256_loadu_si256(s.as_ptr().add(at).cast()),
                            _mm256_loadu_si256(s.as_ptr().add(at + 16).cast()),
                        )
                    };
                    for m in 0..M {
                        // SAFETY: as above, and the row is as long as `q`
                        let c = unsafe { _mm256_loadu_si256(rows[m].as_ptr().add(at).cast()) };
                        let low = _mm256_srai_epi16::<8>(_mm256_slli_epi16::<8>(c));
                        let high = _mm256_srai_epi16::<8>(c);
                        acc[m][0] = $add(acc[m][0], even, low);
                        acc[m][1] = $add(acc[m][1], odd, high);
                    }
                }
                let mut out = acc.map(|[a, b]| sum(_mm256_add_epi32(a, b)));
                rest(q, rows, whole, &mut out);
                out
            }
        };
    }
    split256!(split, "avx2", |a, x, c| _mm256_add_epi32(
        a,
        _mm256_madd_epi16(x, c)
    ));
    split256!(split_vnni, "avx2,avxvnni", |a, x, c| {
        _mm256_dpwssd_avx_epi32(a, x, c)
    });

    /// # Safety
    /// the CPU has AVX2; `s` is `split(q, 16)` and every row is as long as `q`
    #[target_feature(enable = "avx2")]
    pub(crate) unsafe fn split_sse<const M: usize>(
        q: &[i16],
        s: &[i16],
        rows: [&[i8]; M],
    ) -> [i64; M] {
        let rows = rows.map(|c| &c[..q.len()]);
        let s = &s[..q.len()];
        let whole = q.len() - q.len() % 16;
        let mut acc = [[_mm_setzero_si128(); 2]; M];
        for at in (0..whole).step_by(16) {
            // SAFETY: `at + 16 <= whole <= s.len()`
            let (even, odd) = unsafe {
                (
                    _mm_loadu_si128(s.as_ptr().add(at).cast()),
                    _mm_loadu_si128(s.as_ptr().add(at + 8).cast()),
                )
            };
            for m in 0..M {
                // SAFETY: as above, and the row is as long as `q`
                let c = unsafe { _mm_loadu_si128(rows[m].as_ptr().add(at).cast()) };
                let low = _mm_srai_epi16::<8>(_mm_slli_epi16::<8>(c));
                let high = _mm_srai_epi16::<8>(c);
                acc[m][0] = _mm_add_epi32(acc[m][0], _mm_madd_epi16(even, low));
                acc[m][1] = _mm_add_epi32(acc[m][1], _mm_madd_epi16(odd, high));
            }
        }
        // each lane is as full as the bound of the query allows, so the two are added in 64 bits
        let mut out = acc.map(|[a, b]| sum_sse(a) + sum_sse(b));
        rest(q, rows, whole, &mut out);
        out
    }
}
