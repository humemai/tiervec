//! The kernels of the build precisions (issue #642): an int8 dot product of two SQ8 code rows (the symmetric SQ8 build), and an fp16 row
//! widened per distance against an fp32 query (the fp16 build). They change no default: only a build with `BuildPrecision::Sq8Sym` or
//! `BuildPrecision::Fp16` reads them.
//!
//! Every form of a kernel gives the same bits as its portable form. The int8 dot is integer arithmetic, so any order gives the same
//! `i32` (it wraps like the portable sum if it ever overflowed, which needs a dimension above 130,000). The fp16 kernels add in one
//! order: two accumulators of 8 lanes take 16 elements per step, then one takes 8, the two are added lane by lane, the lanes are summed by
//! halves (`kernel::reduce`), and the rest goes in one by one without a fused multiply-add. The widening of an fp16 word is exact, in the
//! instruction and in the portable converter alike.
//!
//! Forms, picked once per builder from the CPU features: x86-64 AVX-512 VNNI and AVX-VNNI (`vpdpbusd`), AVX2 (`vpmovsxbw` and `vpmaddwd`), aarch64 NEON
//! `sdot` (feature `dotprod`), and the portable form. fp16: F16C on x86-64, else the portable form. The environment variable
//! `TIERVEC_QUANT_KERNEL=portable` forces the portable forms (for a run that must say what the portable form costs); nothing else reads it.

// the number of a lane gives the offset of the elements too, so the loops index by it
#![allow(clippy::needless_range_loop)]

use crate::kernel::reduce;
use crate::segment::f16_to_f32;

pub(crate) type DotI8 = fn(&[i8], &[i8]) -> i32;
/// `dot_i8` of one row against four, each of the length of the first
pub(crate) type DotI8x4 = fn(&[i8], [&[i8]; 4]) -> [i32; 4];
pub(crate) type DotF16 = fn(&[f32], &[u16]) -> f32;
pub(crate) type Widen = fn(&[u16], &mut [f32]);

/// The kernels of the build precisions, each in the form that this CPU runs.
#[derive(Clone, Copy)]
pub(crate) struct QuantKernel {
    /// the dot of two rows of signed codes, exact
    pub(crate) dot_i8: DotI8,
    /// `dot_i8` of one row against four in one pass, in the same form
    pub(crate) dot_i8_4: DotI8x4,
    /// the dot of an fp32 query with a row of fp16 words
    pub(crate) dot_f16: DotF16,
    /// the squared distance of an fp32 query to a row of fp16 words
    pub(crate) l2_f16: DotF16,
    /// a row of fp16 words as fp32
    pub(crate) widen_f16: Widen,
    /// the form of the int8 dot that runs: `avx512vnni`, `avxvnni`, `avx2`, `neon-dotprod`, or `portable`
    pub(crate) name_i8: &'static str,
    /// the form of the fp16 kernels that run: `f16c` or `portable`
    pub(crate) name_f16: &'static str,
}

impl QuantKernel {
    /// The best form of each kernel that this CPU has (all portable when `TIERVEC_QUANT_KERNEL=portable`).
    pub(crate) fn detect() -> QuantKernel {
        if std::env::var("TIERVEC_QUANT_KERNEL").is_ok_and(|v| v == "portable") {
            return QuantKernel::portable();
        }
        let (name_i8, dot_i8) = *dot_i8_forms()
            .last()
            .expect("the portable form is always there");
        let (_, dot_i8_4) = *dot_i8x4_forms()
            .last()
            .expect("the portable form is always there");
        let (name_f16, dot_f16, l2_f16, widen_f16) = *f16_forms()
            .last()
            .expect("the portable form is always there");
        QuantKernel {
            dot_i8,
            dot_i8_4,
            dot_f16,
            l2_f16,
            widen_f16,
            name_i8,
            name_f16,
        }
    }

    pub(crate) fn portable() -> QuantKernel {
        QuantKernel {
            dot_i8: portable::dot_i8,
            dot_i8_4: portable::dot_i8_4,
            dot_f16: portable::dot_f16,
            l2_f16: portable::l2_f16,
            widen_f16: portable::widen_f16,
            name_i8: "portable",
            name_f16: "portable",
        }
    }
}

/// The name of the kernel that a build of `precision` runs on this CPU, for a result file: `avx512vnni`, `avxvnni`, `avx2`, `neon-dotprod`, `f16c`,
/// `avx2-fma`, `neon`, `scalar`, or `portable`. The precisions `Fp32` and `Sq8` read the kernels of the walk, which the order of the
/// sums picks; `Fp16` and `Sq8Sym` read the kernels of this module.
pub fn build_kernel_name(
    precision: crate::config::BuildPrecision,
    order: crate::kernel::SumOrder,
) -> String {
    use crate::config::BuildPrecision::*;
    match precision {
        Sq8Sym => QuantKernel::detect().name_i8.to_string(),
        Fp16 => QuantKernel::detect().name_f16.to_string(),
        Fp32 | Sq8 => {
            if order == crate::kernel::SumOrder::Scalar {
                return "scalar".to_string();
            }
            #[cfg(target_arch = "x86_64")]
            if std::arch::is_x86_feature_detected!("avx2")
                && std::arch::is_x86_feature_detected!("fma")
            {
                return "avx2-fma".to_string();
            }
            #[cfg(target_arch = "aarch64")]
            if std::arch::is_aarch64_feature_detected!("neon") {
                return "neon".to_string();
            }
            "portable".to_string()
        }
    }
}

/// The int8 dot forms of this CPU, the portable one first, then in rising speed.
pub(crate) fn dot_i8_forms() -> Vec<(&'static str, DotI8)> {
    #[allow(unused_mut)]
    let mut v: Vec<(&'static str, DotI8)> = vec![("portable", portable::dot_i8 as DotI8)];
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            v.push(("avx2", x86::dot_i8_avx2));
        }
        if std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("avxvnni")
        {
            v.push(("avxvnni", x86::dot_i8_vnni));
        }
        if std::arch::is_x86_feature_detected!("avx512f")
            && std::arch::is_x86_feature_detected!("avx512bw")
            && std::arch::is_x86_feature_detected!("avx512vnni")
        {
            v.push(("avx512vnni", x86::dot_i8_vnni512));
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if std::arch::is_aarch64_feature_detected!("dotprod") {
            v.push(("neon-dotprod", arm::dot_i8_dotprod));
        }
    }
    v
}

/// The four-row forms of the int8 dot, under the names and in the order of `dot_i8_forms`.
pub(crate) fn dot_i8x4_forms() -> Vec<(&'static str, DotI8x4)> {
    dot_i8_forms()
        .into_iter()
        .map(|(name, _)| {
            let f: DotI8x4 = match name {
                #[cfg(target_arch = "x86_64")]
                "avx2" => x86::dot_i8_4_avx2,
                #[cfg(target_arch = "x86_64")]
                "avxvnni" => x86::dot_i8_4_vnni,
                #[cfg(target_arch = "x86_64")]
                "avx512vnni" => x86::dot_i8_4_vnni512,
                #[cfg(target_arch = "aarch64")]
                "neon-dotprod" => arm::dot_i8_4_dotprod,
                "portable" => portable::dot_i8_4,
                // a new one-row form needs its four-row form here
                other => unreachable!("no four-row form of {other}"),
            };
            (name, f)
        })
        .collect()
}

type F16Form = (&'static str, DotF16, DotF16, Widen);

/// The fp16 forms of this CPU, the portable one first.
pub(crate) fn f16_forms() -> Vec<F16Form> {
    #[allow(unused_mut)]
    let mut v: Vec<F16Form> = vec![(
        "portable",
        portable::dot_f16 as DotF16,
        portable::l2_f16 as DotF16,
        portable::widen_f16 as Widen,
    )];
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
            && std::arch::is_x86_feature_detected!("f16c")
        {
            v.push(("f16c", x86::dot_f16, x86::l2_f16, x86::widen_f16));
        }
    }
    v
}

mod portable {
    use super::{f16_to_f32, reduce};

    pub(super) fn dot_i8(a: &[i8], b: &[i8]) -> i32 {
        a.iter().zip(b).fold(0i32, |s, (&x, &y)| {
            s.wrapping_add(i32::from(x) * i32::from(y))
        })
    }

    pub(super) fn dot_i8_4(a: &[i8], b: [&[i8]; 4]) -> [i32; 4] {
        b.map(|b| dot_i8(a, b))
    }

    /// two accumulators of 8 lanes, then one, the lanes added by halves; the caller adds the rest
    fn lanes(n: usize, term: impl Fn(usize, f32) -> f32) -> (f32, usize) {
        let mut s0 = [0.0f32; 8];
        let mut s1 = [0.0f32; 8];
        let mut i = 0;
        while i + 16 <= n {
            for j in 0..8 {
                s0[j] = term(i + j, s0[j]);
                s1[j] = term(i + 8 + j, s1[j]);
            }
            i += 16;
        }
        while i + 8 <= n {
            for j in 0..8 {
                s0[j] = term(i + j, s0[j]);
            }
            i += 8;
        }
        for j in 0..8 {
            s0[j] += s1[j];
        }
        (reduce(&mut s0), i)
    }

    pub(super) fn dot_f16(q: &[f32], h: &[u16]) -> f32 {
        let h = &h[..q.len()];
        let (mut s, i) = lanes(q.len(), |i, acc| q[i].mul_add(f16_to_f32(h[i]), acc));
        for k in i..q.len() {
            s += q[k] * f16_to_f32(h[k]);
        }
        s
    }

    pub(super) fn l2_f16(q: &[f32], h: &[u16]) -> f32 {
        let h = &h[..q.len()];
        let (mut s, i) = lanes(q.len(), |i, acc| {
            let d = q[i] - f16_to_f32(h[i]);
            d.mul_add(d, acc)
        });
        for k in i..q.len() {
            let d = q[k] - f16_to_f32(h[k]);
            s += d * d;
        }
        s
    }

    pub(super) fn widen_f16(h: &[u16], out: &mut [f32]) {
        for (o, &w) in out.iter_mut().zip(h) {
            *o = f16_to_f32(w);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(unused_unsafe)] // which intrinsics need `unsafe` depends on the features of the target
mod x86 {
    use super::{f16_to_f32, reduce};
    use std::arch::x86_64::*;

    /// 32 codes per step with `vpdpbusd`, which takes an unsigned and a signed byte. The row `a` is made unsigned by adding 128 (flipping the
    /// sign bit), so each step adds `sum((a + 128) * b)`; the surplus `128 * sum(b)` is counted by the same instruction against a row of
    /// ones and taken off at the end. It accumulates into `i32` without saturation (`vpdpbusd`, not `vpdpbusds`), so the result is exact.
    #[target_feature(enable = "avx2,avxvnni")]
    fn dot_vnni_in(a: &[i8], b: &[i8]) -> i32 {
        let n = a.len();
        let b = &b[..n];
        let (pa, pb) = (a.as_ptr(), b.as_ptr());
        let mut tail_at = 0;
        let mut total = 0i32;
        // SAFETY: every load reads 32 bytes below n; the features are those of this function
        unsafe {
            let flip = _mm256_set1_epi8(i8::MIN);
            let ones = _mm256_set1_epi8(1);
            let mut acc = _mm256_setzero_si256();
            let mut sum = _mm256_setzero_si256();
            while tail_at + 32 <= n {
                let u = _mm256_xor_si256(_mm256_loadu_si256(pa.add(tail_at).cast()), flip);
                let s = _mm256_loadu_si256(pb.add(tail_at).cast());
                acc = _mm256_dpbusd_avx_epi32(acc, u, s);
                sum = _mm256_dpbusd_avx_epi32(sum, ones, s);
                tail_at += 32;
            }
            let (mut la, mut ls) = ([0i32; 8], [0i32; 8]);
            _mm256_storeu_si256(la.as_mut_ptr().cast(), acc);
            _mm256_storeu_si256(ls.as_mut_ptr().cast(), sum);
            for j in 0..8 {
                total = total
                    .wrapping_add(la[j])
                    .wrapping_sub(ls[j].wrapping_mul(128));
            }
        }
        for k in tail_at..n {
            total = total.wrapping_add(i32::from(a[k]) * i32::from(b[k]));
        }
        total
    }

    pub(super) fn dot_i8_vnni(a: &[i8], b: &[i8]) -> i32 {
        // SAFETY: `dot_i8_forms` hands this function out only on a CPU with AVX2 and AVX-VNNI
        unsafe { dot_vnni_in(a, b) }
    }

    /// As `dot_vnni_in` on 512-bit registers: 64 codes per step with `vpdpbusd`, the same offset of 128 taken off at the end. The last bytes
    /// (fewer than 64) are one masked load of each side: a masked-off byte of `b` is 0, so its product and its share of the sum are 0 whatever
    /// the flipped byte of `a` holds.
    #[target_feature(enable = "avx512f,avx512bw,avx512vnni")]
    fn dot_vnni512_in(a: &[i8], b: &[i8]) -> i32 {
        let n = a.len();
        let b = &b[..n];
        let (pa, pb) = (a.as_ptr(), b.as_ptr());
        let mut at = 0;
        // SAFETY: every full load reads 64 bytes below n, the masked load reads only the bytes below n; the features are those of this function
        unsafe {
            let flip = _mm512_set1_epi8(i8::MIN);
            let ones = _mm512_set1_epi8(1);
            let mut acc = _mm512_setzero_si512();
            let mut sum = _mm512_setzero_si512();
            while at + 64 <= n {
                let u = _mm512_xor_si512(_mm512_loadu_si512(pa.add(at).cast()), flip);
                let s = _mm512_loadu_si512(pb.add(at).cast());
                acc = _mm512_dpbusd_epi32(acc, u, s);
                sum = _mm512_dpbusd_epi32(sum, ones, s);
                at += 64;
            }
            if at < n {
                let mask: __mmask64 = (1u64 << (n - at)) - 1;
                let u = _mm512_xor_si512(_mm512_maskz_loadu_epi8(mask, pa.add(at)), flip);
                let s = _mm512_maskz_loadu_epi8(mask, pb.add(at));
                acc = _mm512_dpbusd_epi32(acc, u, s);
                sum = _mm512_dpbusd_epi32(sum, ones, s);
            }
            _mm512_reduce_add_epi32(acc)
                .wrapping_sub(_mm512_reduce_add_epi32(sum).wrapping_mul(128))
        }
    }

    pub(super) fn dot_i8_vnni512(a: &[i8], b: &[i8]) -> i32 {
        // SAFETY: `dot_i8_forms` hands this function out only on a CPU with AVX-512 F, BW and VNNI
        unsafe { dot_vnni512_in(a, b) }
    }

    /// 16 codes per step: both sides sign-extended to 16 bits (`vpmovsxbw`) and `vpmaddwd`, which adds the products of pairs into `i32`
    /// (at most 2 * 128 * 128 = 32,768, no saturation). The form with `vpmaddubsw` is not used: it saturates its pairs in 16 bits.
    #[target_feature(enable = "avx2")]
    fn dot_avx2_in(a: &[i8], b: &[i8]) -> i32 {
        let n = a.len();
        let b = &b[..n];
        let (pa, pb) = (a.as_ptr(), b.as_ptr());
        let mut at = 0;
        let mut total = 0i32;
        // SAFETY: every load reads 16 bytes below n; the feature is that of this function
        unsafe {
            let mut acc = _mm256_setzero_si256();
            while at + 16 <= n {
                let x = _mm256_cvtepi8_epi16(_mm_loadu_si128(pa.add(at).cast()));
                let y = _mm256_cvtepi8_epi16(_mm_loadu_si128(pb.add(at).cast()));
                acc = _mm256_add_epi32(acc, _mm256_madd_epi16(x, y));
                at += 16;
            }
            let mut l = [0i32; 8];
            _mm256_storeu_si256(l.as_mut_ptr().cast(), acc);
            for j in 0..8 {
                total = total.wrapping_add(l[j]);
            }
        }
        for k in at..n {
            total = total.wrapping_add(i32::from(a[k]) * i32::from(b[k]));
        }
        total
    }

    pub(super) fn dot_i8_avx2(a: &[i8], b: &[i8]) -> i32 {
        // SAFETY: `dot_i8_forms` hands this function out only on a CPU with AVX2
        unsafe { dot_avx2_in(a, b) }
    }

    /// Four rows against one. Here each row `b` is the unsigned side (128 added), so the surplus `128 * sum(a)` is one number for all four:
    /// five `vpdpbusd` a step instead of the eight of four calls of `dot_vnni_in`, and the loads of the four rows run side by side.
    #[target_feature(enable = "avx2,avxvnni")]
    fn dot4_vnni_in(a: &[i8], b: [&[i8]; 4]) -> [i32; 4] {
        let n = a.len();
        let b = b.map(|b| &b[..n]);
        let mut at = 0;
        let mut out = [0i32; 4];
        // SAFETY: every load reads 32 bytes below n; the features are those of this function
        unsafe {
            let flip = _mm256_set1_epi8(i8::MIN);
            let ones = _mm256_set1_epi8(1);
            let mut acc = [_mm256_setzero_si256(); 4];
            let mut sum = _mm256_setzero_si256();
            while at + 32 <= n {
                let s = _mm256_loadu_si256(a.as_ptr().add(at).cast());
                for r in 0..4 {
                    let u =
                        _mm256_xor_si256(_mm256_loadu_si256(b[r].as_ptr().add(at).cast()), flip);
                    acc[r] = _mm256_dpbusd_avx_epi32(acc[r], u, s);
                }
                sum = _mm256_dpbusd_avx_epi32(sum, ones, s);
                at += 32;
            }
            let surplus = lanes_avx2(sum).wrapping_mul(128);
            for r in 0..4 {
                out[r] = lanes_avx2(acc[r]).wrapping_sub(surplus);
            }
        }
        rest4(a, b, at, out)
    }

    /// the sum of the eight `i32` lanes, wrapping
    #[target_feature(enable = "avx2")]
    fn lanes_avx2(v: __m256i) -> i32 {
        let x = _mm_add_epi32(_mm256_castsi256_si128(v), _mm256_extracti128_si256(v, 1));
        let x = _mm_add_epi32(x, _mm_shuffle_epi32(x, 0x4e));
        let x = _mm_add_epi32(x, _mm_shuffle_epi32(x, 0xb1));
        _mm_cvtsi128_si32(x)
    }

    /// the codes from `at` on, one by one
    fn rest4(a: &[i8], b: [&[i8]; 4], at: usize, mut out: [i32; 4]) -> [i32; 4] {
        for r in 0..4 {
            for k in at..a.len() {
                out[r] = out[r].wrapping_add(i32::from(a[k]) * i32::from(b[r][k]));
            }
        }
        out
    }

    pub(super) fn dot_i8_4_vnni(a: &[i8], b: [&[i8]; 4]) -> [i32; 4] {
        // SAFETY: `dot_i8x4_forms` hands this function out only on a CPU with AVX2 and AVX-VNNI
        unsafe { dot4_vnni_in(a, b) }
    }

    /// As `dot4_vnni_in` on 512-bit registers, with the masked last load of `dot_vnni512_in`: a masked-off byte of `a` is 0, so its
    /// product and its share of the sum are 0 whatever the flipped byte of `b` holds.
    #[target_feature(enable = "avx512f,avx512bw,avx512vnni")]
    fn dot4_vnni512_in(a: &[i8], b: [&[i8]; 4]) -> [i32; 4] {
        let n = a.len();
        let b = b.map(|b| &b[..n]);
        let mut at = 0;
        // SAFETY: every full load reads 64 bytes below n, a masked load reads only the bytes below n; the features are those of this
        // function
        unsafe {
            let flip = _mm512_set1_epi8(i8::MIN);
            let ones = _mm512_set1_epi8(1);
            let mut acc = [_mm512_setzero_si512(); 4];
            let mut sum = _mm512_setzero_si512();
            while at + 64 <= n {
                let s = _mm512_loadu_si512(a.as_ptr().add(at).cast());
                for r in 0..4 {
                    let u =
                        _mm512_xor_si512(_mm512_loadu_si512(b[r].as_ptr().add(at).cast()), flip);
                    acc[r] = _mm512_dpbusd_epi32(acc[r], u, s);
                }
                sum = _mm512_dpbusd_epi32(sum, ones, s);
                at += 64;
            }
            if at < n {
                let mask: __mmask64 = (1u64 << (n - at)) - 1;
                let s = _mm512_maskz_loadu_epi8(mask, a.as_ptr().add(at));
                for r in 0..4 {
                    let u = _mm512_xor_si512(
                        _mm512_maskz_loadu_epi8(mask, b[r].as_ptr().add(at)),
                        flip,
                    );
                    acc[r] = _mm512_dpbusd_epi32(acc[r], u, s);
                }
                sum = _mm512_dpbusd_epi32(sum, ones, s);
            }
            let surplus = _mm512_reduce_add_epi32(sum).wrapping_mul(128);
            acc.map(|x| _mm512_reduce_add_epi32(x).wrapping_sub(surplus))
        }
    }

    pub(super) fn dot_i8_4_vnni512(a: &[i8], b: [&[i8]; 4]) -> [i32; 4] {
        // SAFETY: `dot_i8x4_forms` hands this function out only on a CPU with AVX-512 F, BW and VNNI
        unsafe { dot4_vnni512_in(a, b) }
    }

    /// Four rows against one as `dot_avx2_in` scores one: the row `a` is widened once a step.
    #[target_feature(enable = "avx2")]
    fn dot4_avx2_in(a: &[i8], b: [&[i8]; 4]) -> [i32; 4] {
        let n = a.len();
        let b = b.map(|b| &b[..n]);
        let mut at = 0;
        let mut out = [0i32; 4];
        // SAFETY: every load reads 16 bytes below n; the feature is that of this function
        unsafe {
            let mut acc = [_mm256_setzero_si256(); 4];
            while at + 16 <= n {
                let x = _mm256_cvtepi8_epi16(_mm_loadu_si128(a.as_ptr().add(at).cast()));
                for r in 0..4 {
                    let y = _mm256_cvtepi8_epi16(_mm_loadu_si128(b[r].as_ptr().add(at).cast()));
                    acc[r] = _mm256_add_epi32(acc[r], _mm256_madd_epi16(x, y));
                }
                at += 16;
            }
            for r in 0..4 {
                out[r] = lanes_avx2(acc[r]);
            }
        }
        rest4(a, b, at, out)
    }

    pub(super) fn dot_i8_4_avx2(a: &[i8], b: [&[i8]; 4]) -> [i32; 4] {
        // SAFETY: `dot_i8x4_forms` hands this function out only on a CPU with AVX2
        unsafe { dot4_avx2_in(a, b) }
    }

    #[target_feature(enable = "avx2,fma,f16c")]
    fn dot_f16_in(q: &[f32], h: &[u16]) -> f32 {
        let n = q.len();
        let h = &h[..n];
        let (pq, ph) = (q.as_ptr(), h.as_ptr());
        let mut i = 0;
        let mut lanes = [0.0f32; 8];
        // SAFETY: every load reads 8 elements below n; the features are those of this function
        unsafe {
            let mut s0 = _mm256_setzero_ps();
            let mut s1 = _mm256_setzero_ps();
            while i + 16 <= n {
                let w0 = _mm256_cvtph_ps(_mm_loadu_si128(ph.add(i).cast()));
                let w1 = _mm256_cvtph_ps(_mm_loadu_si128(ph.add(i + 8).cast()));
                s0 = _mm256_fmadd_ps(_mm256_loadu_ps(pq.add(i)), w0, s0);
                s1 = _mm256_fmadd_ps(_mm256_loadu_ps(pq.add(i + 8)), w1, s1);
                i += 16;
            }
            while i + 8 <= n {
                let w0 = _mm256_cvtph_ps(_mm_loadu_si128(ph.add(i).cast()));
                s0 = _mm256_fmadd_ps(_mm256_loadu_ps(pq.add(i)), w0, s0);
                i += 8;
            }
            _mm256_storeu_ps(lanes.as_mut_ptr(), _mm256_add_ps(s0, s1));
        }
        let mut s = reduce(&mut lanes);
        for k in i..n {
            s += q[k] * f16_to_f32(h[k]);
        }
        s
    }

    #[target_feature(enable = "avx2,fma,f16c")]
    fn l2_f16_in(q: &[f32], h: &[u16]) -> f32 {
        let n = q.len();
        let h = &h[..n];
        let (pq, ph) = (q.as_ptr(), h.as_ptr());
        let mut i = 0;
        let mut lanes = [0.0f32; 8];
        // SAFETY: as in `dot_f16_in`
        unsafe {
            let mut s0 = _mm256_setzero_ps();
            let mut s1 = _mm256_setzero_ps();
            while i + 16 <= n {
                let w0 = _mm256_cvtph_ps(_mm_loadu_si128(ph.add(i).cast()));
                let w1 = _mm256_cvtph_ps(_mm_loadu_si128(ph.add(i + 8).cast()));
                let d0 = _mm256_sub_ps(_mm256_loadu_ps(pq.add(i)), w0);
                let d1 = _mm256_sub_ps(_mm256_loadu_ps(pq.add(i + 8)), w1);
                s0 = _mm256_fmadd_ps(d0, d0, s0);
                s1 = _mm256_fmadd_ps(d1, d1, s1);
                i += 16;
            }
            while i + 8 <= n {
                let w0 = _mm256_cvtph_ps(_mm_loadu_si128(ph.add(i).cast()));
                let d0 = _mm256_sub_ps(_mm256_loadu_ps(pq.add(i)), w0);
                s0 = _mm256_fmadd_ps(d0, d0, s0);
                i += 8;
            }
            _mm256_storeu_ps(lanes.as_mut_ptr(), _mm256_add_ps(s0, s1));
        }
        let mut s = reduce(&mut lanes);
        for k in i..n {
            let d = q[k] - f16_to_f32(h[k]);
            s += d * d;
        }
        s
    }

    #[target_feature(enable = "avx2,f16c")]
    fn widen_in(h: &[u16], out: &mut [f32]) {
        let n = h.len().min(out.len());
        let mut i = 0;
        // SAFETY: every load and store covers 8 elements below n; the features are those of this function
        unsafe {
            while i + 8 <= n {
                let w = _mm256_cvtph_ps(_mm_loadu_si128(h.as_ptr().add(i).cast()));
                _mm256_storeu_ps(out.as_mut_ptr().add(i), w);
                i += 8;
            }
        }
        for k in i..n {
            out[k] = f16_to_f32(h[k]);
        }
    }

    pub(super) fn dot_f16(q: &[f32], h: &[u16]) -> f32 {
        // SAFETY: `f16_forms` hands this function out only on a CPU with AVX2, FMA and F16C
        unsafe { dot_f16_in(q, h) }
    }

    pub(super) fn l2_f16(q: &[f32], h: &[u16]) -> f32 {
        // SAFETY: as above
        unsafe { l2_f16_in(q, h) }
    }

    pub(super) fn widen_f16(h: &[u16], out: &mut [f32]) {
        // SAFETY: as above
        unsafe { widen_in(h, out) }
    }
}

#[cfg(target_arch = "aarch64")]
#[allow(unused_unsafe)] // which intrinsics need `unsafe` depends on the features of the target
mod arm {
    use std::arch::aarch64::*;

    /// 16 codes per step with `sdot` (`vdotq_s32`), which adds four products of signed bytes into each `i32` lane; exact.
    #[target_feature(enable = "neon,dotprod")]
    fn dot_in(a: &[i8], b: &[i8]) -> i32 {
        let n = a.len();
        let b = &b[..n];
        let mut at = 0;
        let mut total = 0i32;
        // SAFETY: every load reads 16 bytes below n; the features are those of this function
        unsafe {
            let mut acc = vdupq_n_s32(0);
            while at + 16 <= n {
                acc = vdotq_s32(
                    acc,
                    vld1q_s8(a.as_ptr().add(at)),
                    vld1q_s8(b.as_ptr().add(at)),
                );
                at += 16;
            }
            let mut l = [0i32; 4];
            vst1q_s32(l.as_mut_ptr(), acc);
            for j in 0..4 {
                total = total.wrapping_add(l[j]);
            }
        }
        for k in at..n {
            total = total.wrapping_add(i32::from(a[k]) * i32::from(b[k]));
        }
        total
    }

    /// four rows against one in one pass of `sdot`
    #[target_feature(enable = "neon,dotprod")]
    fn dot4_in(a: &[i8], b: [&[i8]; 4]) -> [i32; 4] {
        let n = a.len();
        let b = b.map(|b| &b[..n]);
        let mut at = 0;
        let mut out = [0i32; 4];
        // SAFETY: every load reads 16 bytes below n; the features are those of this function
        unsafe {
            let mut acc = [vdupq_n_s32(0); 4];
            while at + 16 <= n {
                let x = vld1q_s8(a.as_ptr().add(at));
                for r in 0..4 {
                    acc[r] = vdotq_s32(acc[r], x, vld1q_s8(b[r].as_ptr().add(at)));
                }
                at += 16;
            }
            for r in 0..4 {
                let mut l = [0i32; 4];
                vst1q_s32(l.as_mut_ptr(), acc[r]);
                out[r] = l.iter().fold(0i32, |s, &x| s.wrapping_add(x));
            }
        }
        for r in 0..4 {
            for k in at..n {
                out[r] = out[r].wrapping_add(i32::from(a[k]) * i32::from(b[r][k]));
            }
        }
        out
    }

    pub(super) fn dot_i8_4_dotprod(a: &[i8], b: [&[i8]; 4]) -> [i32; 4] {
        // SAFETY: `dot_i8x4_forms` hands this function out only on a CPU with `dotprod`
        unsafe { dot4_in(a, b) }
    }

    pub(super) fn dot_i8_dotprod(a: &[i8], b: &[i8]) -> i32 {
        // SAFETY: `dot_i8_forms` hands this function out only on a CPU with `dotprod`
        unsafe { dot_in(a, b) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segment::f32_to_f16;

    fn next(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    /// Every form of the int8 dot gives the portable value, at every length from 0 to 300 and from slices that start anywhere, on random
    /// codes and on the extremes: rows of -128 against rows of +127 and of -127 (where a form that saturates in 16 bits goes wrong).
    #[test]
    fn every_int8_form_equals_the_portable_form() {
        let mut seed = 0x1234_5678_9ABC_DEF1u64;
        let random: Vec<i8> = (0..700)
            .map(|_| (next(&mut seed) >> 33) as u8 as i8)
            .collect();
        let other: Vec<i8> = (0..700)
            .map(|_| (next(&mut seed) >> 29) as u8 as i8)
            .collect();
        let cases: Vec<(&str, Vec<i8>, Vec<i8>)> = vec![
            ("random", random, other),
            ("-128 against +127", vec![-128; 700], vec![127; 700]),
            ("-128 against -127", vec![-128; 700], vec![-127; 700]),
            ("-128 against -128", vec![-128; 700], vec![-128; 700]),
            ("+127 against -128", vec![127; 700], vec![-128; 700]),
        ];
        let forms = dot_i8_forms();
        assert_eq!(forms[0].0, "portable");
        for (what, a, b) in &cases {
            for n in (0..300).chain([768, 1024, 1536 / 4 * 3]) {
                for from in 0..4 {
                    let (a, b) = (
                        &a[from..from + n.min(690 - from)],
                        &b[from + 1..from + 1 + n.min(690 - from)],
                    );
                    let want = portable::dot_i8(a, b);
                    for (name, f) in &forms {
                        assert_eq!(f(a, b), want, "{name} on {what}, length {}", a.len());
                    }
                }
            }
        }
        // the extreme value by hand: 700 products of -128 * 127
        assert_eq!(
            portable::dot_i8(&vec![-128; 700], &vec![127; 700]),
            -128 * 127 * 700
        );
    }

    /// Every four-row form gives the portable value of each of its rows, at every length (odd ones included), from slices that start
    /// anywhere, and on the extremes.
    #[test]
    fn every_four_row_int8_form_equals_the_one_row_form() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let random: Vec<i8> = (0..8000)
            .map(|_| (next(&mut seed) >> 33) as u8 as i8)
            .collect();
        let forms = dot_i8x4_forms();
        assert_eq!(
            forms.iter().map(|f| f.0).collect::<Vec<_>>(),
            dot_i8_forms().iter().map(|f| f.0).collect::<Vec<_>>()
        );
        for n in (0..300).chain([767, 768, 769, 1024, 1536]) {
            for from in 0..4 {
                let a = &random[from..][..n];
                let b = [1, 3, 5, 7].map(|k| &random[from + k + k * 500..][..n]);
                for (name, f) in &forms {
                    let want = b.map(|b| portable::dot_i8(a, b));
                    assert_eq!(f(a, b), want, "{name} length {n} from {from}");
                }
            }
        }
        for (x, y) in [(-128i8, 127i8), (-128, -127), (-128, -128), (127, -128)] {
            let (a, b) = (vec![x; 1537], vec![y; 1537]);
            let want = portable::dot_i8(&a, &b);
            for (name, f) in &forms {
                assert_eq!(f(&a, [&b, &b, &b, &b]), [want; 4], "{name} {x} {y}");
            }
        }
    }

    /// The fp16 kernels and the widening give the portable bits, with normal, subnormal, and large words, at every length.
    #[test]
    fn every_fp16_form_equals_the_portable_form() {
        let mut seed = 0x0DDB_1A5E_5BAD_5EEDu64;
        let mut float = || ((next(&mut seed) >> 40) as f32 / (1u32 << 23) as f32 - 1.0) * 3.0;
        let q: Vec<f32> = (0..400).map(|_| float()).collect();
        let mut h: Vec<u16> = (0..400).map(|_| f32_to_f16(float())).collect();
        // subnormal words (down to 2^-24), the largest finite word, and a zero of each sign
        h[3] = 0x0001;
        h[4] = 0x03ff;
        h[5] = 0x7bff;
        h[6] = 0x8000;
        h[7] = 0x8001;
        for (name, dot, l2, widen) in f16_forms() {
            for n in 0..300 {
                for from in 0..4 {
                    let (q, h) = (&q[from..from + n], &h[from + 1..from + 1 + n]);
                    assert_eq!(
                        dot(q, h).to_bits(),
                        portable::dot_f16(q, h).to_bits(),
                        "dot {name} n {n}"
                    );
                    assert_eq!(
                        l2(q, h).to_bits(),
                        portable::l2_f16(q, h).to_bits(),
                        "l2 {name} n {n}"
                    );
                    let (mut a, mut b) = (vec![0.0f32; n], vec![0.0f32; n]);
                    widen(h, &mut a);
                    portable::widen_f16(h, &mut b);
                    assert_eq!(
                        a.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                        b.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                        "widen {name} n {n}"
                    );
                }
            }
        }
    }

    /// Small integers add without rounding, so the portable fp16 kernels must give the exact value: an element skipped or read twice shows.
    #[test]
    fn the_fp16_kernels_cover_every_element_once() {
        for n in 0..200usize {
            let q: Vec<f32> = (0..n).map(|i| (i % 7) as f32 - 3.0).collect();
            let h: Vec<u16> = (0..n).map(|i| f32_to_f16((i % 5) as f32)).collect();
            let dot: f32 = (0..n).map(|i| q[i] * (i % 5) as f32).sum();
            let l2: f32 = (0..n).map(|i| (q[i] - (i % 5) as f32).powi(2)).sum();
            for (name, d, s, _) in f16_forms() {
                assert_eq!(d(&q, &h), dot, "dot {name} n {n}");
                assert_eq!(s(&q, &h), l2, "l2 {name} n {n}");
            }
        }
    }

    #[test]
    fn the_detected_forms_are_named() {
        let k = QuantKernel::detect();
        assert!(["avx512vnni", "avxvnni", "avx2", "neon-dotprod", "portable"].contains(&k.name_i8));
        assert!(["f16c", "portable"].contains(&k.name_f16));
        let p = QuantKernel::portable();
        assert_eq!((p.name_i8, p.name_f16), ("portable", "portable"));
    }
}
