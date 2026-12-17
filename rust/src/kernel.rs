//! The distance kernels. A float score depends on the order in which the terms are added, so each kernel here adds in the order of one
//! Java kernel: `VKern` (fp32 dot and squared L2, the SQ8 dot), the scalar twins of `Kernels`, and the 128-bit SQ8 dot of `NKernels`
//! that an aarch64 JVM uses. Each order has a SIMD form (AVX2 with FMA on x86-64, NEON on aarch64) and a portable form that gives the
//! same bits.
//!
//! The order of the vector kernels with `L` lanes: two accumulators of `L` lanes take `2 * L` elements per step, then the first one takes
//! `L` per step; the two are added lane by lane; the upper half of the lanes is added to the lower half until one lane is left; the rest of
//! the elements is added one by one, without a fused multiply-add.

// the number of a lane or of a register gives the offset of the elements too, so the loops index by it
#![allow(clippy::needless_range_loop)]

/// Which Java kernels the scores must be equal to. It is a property of the machine and the JVM that would read the files, not of the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SumOrder {
    /// The scalar twins of the JVM: `-Dai.humem.tiervec.scalar=true`, or no `jdk.incubator.vector` module.
    Scalar,
    /// A JVM whose preferred float species has 4 lanes: aarch64 with 128-bit vectors.
    Lanes4,
    /// 8 lanes: x86-64 with AVX2.
    Lanes8,
    /// 16 lanes: x86-64 with AVX-512. This crate computes it with 256-bit registers.
    Lanes16,
}

impl SumOrder {
    /// The order that a HotSpot JVM with the Vector API module and default flags uses on this CPU, as far as the CPU features tell.
    /// A JVM can be set to a narrower species (`-XX:MaxVectorSize`, `-XX:UseAVX`); then name the order yourself.
    pub fn jvm_default() -> SumOrder {
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx512f") {
                SumOrder::Lanes16
            } else if std::arch::is_x86_feature_detected!("avx2") {
                SumOrder::Lanes8
            } else {
                SumOrder::Lanes4
            }
        }
        #[cfg(target_arch = "aarch64")]
        {
            SumOrder::Lanes4
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        {
            SumOrder::Scalar
        }
    }
}

type FloatKernel = fn(&[f32], &[f32]) -> f32;
type CodeKernel = fn(&[f32], &[i8]) -> f32;

/// The three kernels of one order, picked once. Both slices of a call have the same length.
#[derive(Clone, Copy)]
pub(crate) struct Kernel {
    pub(crate) dot: FloatKernel,
    /// squared Euclidean distance
    pub(crate) l2: FloatKernel,
    /// the dot of a float query with signed int8 codes
    pub(crate) dot_q8: CodeKernel,
    /// `dot` and `l2` in the order of `VKernels` (the flat tier, `Kernels.normalized`): the rest of the elements goes into the lanes of the
    /// first accumulator, as a masked vector step, instead of one by one after the lane sum. For the scalar order it is the same as `dot`.
    pub(crate) flat_dot: FloatKernel,
    pub(crate) flat_l2: FloatKernel,
}

impl Kernel {
    pub(crate) fn of(order: SumOrder) -> Kernel {
        if order == SumOrder::Scalar {
            return Kernel {
                dot: scalar::dot,
                l2: scalar::l2,
                dot_q8: scalar::dot_q8,
                flat_dot: scalar::dot,
                flat_l2: scalar::l2,
            };
        }
        simd(order).unwrap_or_else(|| portable_kernel(order))
    }
}

fn portable_kernel(order: SumOrder) -> Kernel {
    match order {
        SumOrder::Scalar => Kernel {
            dot: scalar::dot,
            l2: scalar::l2,
            dot_q8: scalar::dot_q8,
            flat_dot: scalar::dot,
            flat_l2: scalar::l2,
        },
        // below 8 lanes the JVM has no vector SQ8 dot of VKern: aarch64 takes the narrow form, any other JVM the scalar twin
        SumOrder::Lanes4 => Kernel {
            dot: portable::dot::<4>,
            l2: portable::l2::<4>,
            dot_q8: if cfg!(target_arch = "aarch64") {
                portable::dot_q8_narrow
            } else {
                scalar::dot_q8
            },
            flat_dot: portable::flat_dot::<4>,
            flat_l2: portable::flat_l2::<4>,
        },
        SumOrder::Lanes8 => Kernel {
            dot: portable::dot::<8>,
            l2: portable::l2::<8>,
            dot_q8: portable::dot_q8::<8>,
            flat_dot: portable::flat_dot::<8>,
            flat_l2: portable::flat_l2::<8>,
        },
        SumOrder::Lanes16 => Kernel {
            dot: portable::dot::<16>,
            l2: portable::l2::<16>,
            dot_q8: portable::dot_q8::<16>,
            flat_dot: portable::flat_dot::<16>,
            flat_l2: portable::flat_l2::<16>,
        },
    }
}

/// Kern.sum of Java: the elements added one after another.
pub(crate) fn sum(a: &[f32]) -> f32 {
    let mut s = 0.0f32;
    for &x in a {
        s += x;
    }
    s
}

/// The fixed order of the lane sum (VKernels.hsum): the upper half onto the lower half until one lane is left.
pub(crate) fn reduce(lanes: &mut [f32]) -> f32 {
    let mut h = lanes.len() / 2;
    while h >= 1 {
        for j in 0..h {
            lanes[j] += lanes[j + h];
        }
        h /= 2;
    }
    lanes[0]
}

fn dot_tail(mut s: f32, a: &[f32], b: &[f32]) -> f32 {
    for (x, y) in a.iter().zip(b) {
        s += x * y;
    }
    s
}

fn l2_tail(mut s: f32, a: &[f32], b: &[f32]) -> f32 {
    for (x, y) in a.iter().zip(b) {
        let d = x - y;
        s += d * d;
    }
    s
}

fn q8_tail(mut s: f32, q: &[f32], c: &[i8]) -> f32 {
    for (x, &y) in q.iter().zip(c) {
        s += x * f32::from(y);
    }
    s
}

/// The scalar twins: four accumulators, multiply then add (not fused), the rest into the first one.
mod scalar {
    fn four(n: usize, term: impl Fn(usize) -> f32) -> f32 {
        let mut s = [0.0f32; 4];
        let mut i = 0;
        while i + 4 <= n {
            s[0] += term(i);
            s[1] += term(i + 1);
            s[2] += term(i + 2);
            s[3] += term(i + 3);
            i += 4;
        }
        while i < n {
            s[0] += term(i);
            i += 1;
        }
        (s[0] + s[1]) + (s[2] + s[3])
    }

    pub(super) fn dot(a: &[f32], b: &[f32]) -> f32 {
        let b = &b[..a.len()];
        four(a.len(), |i| a[i] * b[i])
    }

    pub(super) fn l2(a: &[f32], b: &[f32]) -> f32 {
        let b = &b[..a.len()];
        four(a.len(), |i| {
            let d = a[i] - b[i];
            d * d
        })
    }

    pub(super) fn dot_q8(q: &[f32], c: &[i8]) -> f32 {
        let c = &c[..q.len()];
        four(q.len(), |i| q[i] * f32::from(c[i]))
    }
}

/// The vector orders with plain arrays; `f32::mul_add` rounds once, like the instruction.
mod portable {
    use super::{dot_tail, l2_tail, q8_tail, reduce};

    fn two_accumulators<const L: usize, const FLAT: bool>(
        n: usize,
        term: impl Fn(usize, f32) -> f32,
    ) -> (f32, usize) {
        let mut s0 = [0.0f32; L];
        let mut s1 = [0.0f32; L];
        let mut i = 0;
        while i + 2 * L <= n {
            for j in 0..L {
                s0[j] = term(i + j, s0[j]);
                s1[j] = term(i + L + j, s1[j]);
            }
            i += 2 * L;
        }
        while i + L <= n {
            for j in 0..L {
                s0[j] = term(i + j, s0[j]);
            }
            i += L;
        }
        if FLAT {
            // VKernels: the rest is one masked step into the lanes of the first accumulator
            for j in 0..n - i {
                s0[j] = term(i + j, s0[j]);
            }
            i = n;
        }
        for j in 0..L {
            s0[j] += s1[j];
        }
        (reduce(&mut s0), i)
    }

    fn dot_in<const L: usize, const FLAT: bool>(a: &[f32], b: &[f32]) -> f32 {
        let b = &b[..a.len()];
        let (s, i) = two_accumulators::<L, FLAT>(a.len(), |i, acc| a[i].mul_add(b[i], acc));
        dot_tail(s, &a[i..], &b[i..])
    }

    fn l2_in<const L: usize, const FLAT: bool>(a: &[f32], b: &[f32]) -> f32 {
        let b = &b[..a.len()];
        let (s, i) = two_accumulators::<L, FLAT>(a.len(), |i, acc| {
            let d = a[i] - b[i];
            d.mul_add(d, acc)
        });
        l2_tail(s, &a[i..], &b[i..])
    }

    pub(super) fn dot<const L: usize>(a: &[f32], b: &[f32]) -> f32 {
        dot_in::<L, false>(a, b)
    }

    pub(super) fn l2<const L: usize>(a: &[f32], b: &[f32]) -> f32 {
        l2_in::<L, false>(a, b)
    }

    pub(super) fn flat_dot<const L: usize>(a: &[f32], b: &[f32]) -> f32 {
        dot_in::<L, true>(a, b)
    }

    pub(super) fn flat_l2<const L: usize>(a: &[f32], b: &[f32]) -> f32 {
        l2_in::<L, true>(a, b)
    }

    /// VKern.dotQ8: one accumulator of L lanes.
    pub(super) fn dot_q8<const L: usize>(q: &[f32], c: &[i8]) -> f32 {
        let c = &c[..q.len()];
        let mut s = [0.0f32; L];
        let mut i = 0;
        while i + L <= q.len() {
            for j in 0..L {
                s[j] = q[i + j].mul_add(f32::from(c[i + j]), s[j]);
            }
            i += L;
        }
        q8_tail(reduce(&mut s), &q[i..], &c[i..])
    }

    /// NKernels.dotF8N: one accumulator of 4 lanes that takes 16 elements per step, its lanes added in pairs, (0 + 1) + (2 + 3).
    pub(super) fn dot_q8_narrow(q: &[f32], c: &[i8]) -> f32 {
        let c = &c[..q.len()];
        let mut s = [0.0f32; 4];
        let end = q.len() - q.len() % 16;
        for i in 0..end {
            s[i % 4] = q[i].mul_add(f32::from(c[i]), s[i % 4]);
        }
        q8_tail((s[0] + s[1]) + (s[2] + s[3]), &q[end..], &c[end..])
    }
}

/// The same orders over SIMD registers: `N` registers of `W` lanes make one accumulator of `L = N * W` lanes.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod registers {
    use super::{dot_tail, l2_tail, q8_tail, reduce};

    /// One SIMD register of floats. Every method needs the CPU features of the register, and the loads and the store need valid pointers.
    pub(super) trait Reg: Copy {
        const W: usize;
        unsafe fn zero() -> Self;
        unsafe fn load(p: *const f32) -> Self;
        /// `W` signed bytes as floats
        unsafe fn load_i8(p: *const i8) -> Self;
        /// `a * b + c`, rounded once
        unsafe fn fma(a: Self, b: Self, c: Self) -> Self;
        unsafe fn add(a: Self, b: Self) -> Self;
        unsafe fn sub(a: Self, b: Self) -> Self;
        unsafe fn store(self, p: *mut f32);
    }

    #[inline(always)]
    unsafe fn lane_sum<R: Reg, const N: usize>(s: [R; N]) -> f32 {
        let mut lanes = [0.0f32; 16];
        const { assert!(R::W * N <= 16) };
        for (j, r) in s.into_iter().enumerate() {
            // SAFETY: j * W + W <= N * W <= 16
            unsafe { r.store(lanes.as_mut_ptr().add(j * R::W)) };
        }
        reduce(&mut lanes[..R::W * N])
    }

    #[inline(always)]
    pub(super) unsafe fn dot<R: Reg, const N: usize, const FLAT: bool>(
        a: &[f32],
        b: &[f32],
    ) -> f32 {
        let n = a.len();
        let b = &b[..n];
        let l = R::W * N;
        let (pa, pb) = (a.as_ptr(), b.as_ptr());
        // SAFETY: every load reads W elements below n; the caller checked the CPU features
        unsafe {
            let mut s0 = [R::zero(); N];
            let mut s1 = [R::zero(); N];
            let mut i = 0;
            while i + 2 * l <= n {
                for j in 0..N {
                    let at = i + j * R::W;
                    s0[j] = R::fma(R::load(pa.add(at)), R::load(pb.add(at)), s0[j]);
                    s1[j] = R::fma(R::load(pa.add(at + l)), R::load(pb.add(at + l)), s1[j]);
                }
                i += 2 * l;
            }
            while i + l <= n {
                for j in 0..N {
                    let at = i + j * R::W;
                    s0[j] = R::fma(R::load(pa.add(at)), R::load(pb.add(at)), s0[j]);
                }
                i += l;
            }
            if FLAT && i < n {
                // VKernels: the rest is one masked step into the first accumulator; the lanes past the end read 0 * 0
                let (mut ta, mut tb) = ([0.0f32; 16], [0.0f32; 16]);
                ta[..n - i].copy_from_slice(&a[i..]);
                tb[..n - i].copy_from_slice(&b[i..]);
                for j in 0..N {
                    let at = j * R::W;
                    s0[j] = R::fma(
                        R::load(ta.as_ptr().add(at)),
                        R::load(tb.as_ptr().add(at)),
                        s0[j],
                    );
                }
                i = n;
            }
            for j in 0..N {
                s0[j] = R::add(s0[j], s1[j]);
            }
            dot_tail(lane_sum(s0), &a[i..], &b[i..])
        }
    }

    #[inline(always)]
    pub(super) unsafe fn l2<R: Reg, const N: usize, const FLAT: bool>(a: &[f32], b: &[f32]) -> f32 {
        let n = a.len();
        let b = &b[..n];
        let l = R::W * N;
        let (pa, pb) = (a.as_ptr(), b.as_ptr());
        // SAFETY: every load reads W elements below n; the caller checked the CPU features
        unsafe {
            let mut s0 = [R::zero(); N];
            let mut s1 = [R::zero(); N];
            let mut i = 0;
            while i + 2 * l <= n {
                for j in 0..N {
                    let at = i + j * R::W;
                    let d0 = R::sub(R::load(pa.add(at)), R::load(pb.add(at)));
                    let d1 = R::sub(R::load(pa.add(at + l)), R::load(pb.add(at + l)));
                    s0[j] = R::fma(d0, d0, s0[j]);
                    s1[j] = R::fma(d1, d1, s1[j]);
                }
                i += 2 * l;
            }
            while i + l <= n {
                for j in 0..N {
                    let at = i + j * R::W;
                    let d0 = R::sub(R::load(pa.add(at)), R::load(pb.add(at)));
                    s0[j] = R::fma(d0, d0, s0[j]);
                }
                i += l;
            }
            if FLAT && i < n {
                let (mut ta, mut tb) = ([0.0f32; 16], [0.0f32; 16]);
                ta[..n - i].copy_from_slice(&a[i..]);
                tb[..n - i].copy_from_slice(&b[i..]);
                for j in 0..N {
                    let at = j * R::W;
                    let d0 = R::sub(R::load(ta.as_ptr().add(at)), R::load(tb.as_ptr().add(at)));
                    s0[j] = R::fma(d0, d0, s0[j]);
                }
                i = n;
            }
            for j in 0..N {
                s0[j] = R::add(s0[j], s1[j]);
            }
            l2_tail(lane_sum(s0), &a[i..], &b[i..])
        }
    }

    #[inline(always)]
    pub(super) unsafe fn dot_q8<R: Reg, const N: usize>(q: &[f32], c: &[i8]) -> f32 {
        let n = q.len();
        let c = &c[..n];
        let l = R::W * N;
        let (pq, pc) = (q.as_ptr(), c.as_ptr());
        // SAFETY: every load reads W elements below n; the caller checked the CPU features
        unsafe {
            let mut s = [R::zero(); N];
            let mut i = 0;
            while i + l <= n {
                for j in 0..N {
                    let at = i + j * R::W;
                    s[j] = R::fma(R::load(pq.add(at)), R::load_i8(pc.add(at)), s[j]);
                }
                i += l;
            }
            q8_tail(lane_sum(s), &q[i..], &c[i..])
        }
    }
}

/// Safe functions around the generic kernels for one register type. They are reachable through `simd` only, after its feature check.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
macro_rules! wrap {
    ($features:literal, $reg:ty, $n:literal, $module:ident) => {
        pub(super) mod $module {
            use super::*;

            #[target_feature(enable = $features)]
            fn dot_in(a: &[f32], b: &[f32]) -> f32 {
                // SAFETY: this function has the features of the register
                unsafe { registers::dot::<$reg, $n, false>(a, b) }
            }
            #[target_feature(enable = $features)]
            fn l2_in(a: &[f32], b: &[f32]) -> f32 {
                // SAFETY: as above
                unsafe { registers::l2::<$reg, $n, false>(a, b) }
            }
            #[target_feature(enable = $features)]
            fn flat_dot_in(a: &[f32], b: &[f32]) -> f32 {
                // SAFETY: as above
                unsafe { registers::dot::<$reg, $n, true>(a, b) }
            }
            #[target_feature(enable = $features)]
            fn flat_l2_in(a: &[f32], b: &[f32]) -> f32 {
                // SAFETY: as above
                unsafe { registers::l2::<$reg, $n, true>(a, b) }
            }
            pub(in super::super) fn flat_dot(a: &[f32], b: &[f32]) -> f32 {
                // SAFETY: `simd` hands this function out only on a CPU with the features
                unsafe { flat_dot_in(a, b) }
            }
            pub(in super::super) fn flat_l2(a: &[f32], b: &[f32]) -> f32 {
                // SAFETY: as above
                unsafe { flat_l2_in(a, b) }
            }
            #[target_feature(enable = $features)]
            fn q8_in(q: &[f32], c: &[i8]) -> f32 {
                // SAFETY: as above
                unsafe { registers::dot_q8::<$reg, $n>(q, c) }
            }
            pub(in super::super) fn dot(a: &[f32], b: &[f32]) -> f32 {
                // SAFETY: `simd` hands this function out only on a CPU with the features
                unsafe { dot_in(a, b) }
            }
            pub(in super::super) fn l2(a: &[f32], b: &[f32]) -> f32 {
                // SAFETY: as above
                unsafe { l2_in(a, b) }
            }
            #[allow(dead_code)] // x86-64 has no SQ8 dot of 4 lanes: the JVM uses the scalar twin there
            pub(in super::super) fn dot_q8(q: &[f32], c: &[i8]) -> f32 {
                // SAFETY: as above
                unsafe { q8_in(q, c) }
            }
        }
    };
}

#[cfg(target_arch = "x86_64")]
#[allow(unused_unsafe)] // which intrinsics need `unsafe` depends on the features of the target
mod x86 {
    use super::registers::{self, Reg};
    use std::arch::x86_64::*;

    impl Reg for __m256 {
        const W: usize = 8;
        #[inline(always)]
        unsafe fn zero() -> Self {
            unsafe { _mm256_setzero_ps() }
        }
        #[inline(always)]
        unsafe fn load(p: *const f32) -> Self {
            unsafe { _mm256_loadu_ps(p) }
        }
        #[inline(always)]
        unsafe fn load_i8(p: *const i8) -> Self {
            unsafe { _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_loadl_epi64(p.cast()))) }
        }
        #[inline(always)]
        unsafe fn fma(a: Self, b: Self, c: Self) -> Self {
            unsafe { _mm256_fmadd_ps(a, b, c) }
        }
        #[inline(always)]
        unsafe fn add(a: Self, b: Self) -> Self {
            unsafe { _mm256_add_ps(a, b) }
        }
        #[inline(always)]
        unsafe fn sub(a: Self, b: Self) -> Self {
            unsafe { _mm256_sub_ps(a, b) }
        }
        #[inline(always)]
        unsafe fn store(self, p: *mut f32) {
            unsafe { _mm256_storeu_ps(p, self) }
        }
    }

    impl Reg for __m128 {
        const W: usize = 4;
        #[inline(always)]
        unsafe fn zero() -> Self {
            unsafe { _mm_setzero_ps() }
        }
        #[inline(always)]
        unsafe fn load(p: *const f32) -> Self {
            unsafe { _mm_loadu_ps(p) }
        }
        #[inline(always)]
        unsafe fn load_i8(p: *const i8) -> Self {
            unsafe {
                _mm_cvtepi32_ps(_mm_cvtepi8_epi32(_mm_cvtsi32_si128(
                    p.cast::<i32>().read_unaligned(),
                )))
            }
        }
        #[inline(always)]
        unsafe fn fma(a: Self, b: Self, c: Self) -> Self {
            unsafe { _mm_fmadd_ps(a, b, c) }
        }
        #[inline(always)]
        unsafe fn add(a: Self, b: Self) -> Self {
            unsafe { _mm_add_ps(a, b) }
        }
        #[inline(always)]
        unsafe fn sub(a: Self, b: Self) -> Self {
            unsafe { _mm_sub_ps(a, b) }
        }
        #[inline(always)]
        unsafe fn store(self, p: *mut f32) {
            unsafe { _mm_storeu_ps(p, self) }
        }
    }

    wrap!("avx2,fma", __m128, 1, l4);
    wrap!("avx2,fma", __m256, 1, l8);
    wrap!("avx2,fma", __m256, 2, l16);
}

#[cfg(target_arch = "aarch64")]
#[allow(unused_unsafe)] // which intrinsics need `unsafe` depends on the features of the target
mod arm {
    use super::q8_tail;
    use super::registers::{self, Reg};
    use std::arch::aarch64::*;

    impl Reg for float32x4_t {
        const W: usize = 4;
        #[inline(always)]
        unsafe fn zero() -> Self {
            unsafe { vdupq_n_f32(0.0) }
        }
        #[inline(always)]
        unsafe fn load(p: *const f32) -> Self {
            unsafe { vld1q_f32(p) }
        }
        #[inline(always)]
        unsafe fn load_i8(p: *const i8) -> Self {
            unsafe {
                let bytes = vcreate_s8(u64::from(p.cast::<u32>().read_unaligned()));
                vcvtq_f32_s32(vmovl_s16(vget_low_s16(vmovl_s8(bytes))))
            }
        }
        #[inline(always)]
        unsafe fn fma(a: Self, b: Self, c: Self) -> Self {
            unsafe { vfmaq_f32(c, a, b) }
        }
        #[inline(always)]
        unsafe fn add(a: Self, b: Self) -> Self {
            unsafe { vaddq_f32(a, b) }
        }
        #[inline(always)]
        unsafe fn sub(a: Self, b: Self) -> Self {
            unsafe { vsubq_f32(a, b) }
        }
        #[inline(always)]
        unsafe fn store(self, p: *mut f32) {
            unsafe { vst1q_f32(p, self) }
        }
    }

    wrap!("neon", float32x4_t, 1, l4);
    wrap!("neon", float32x4_t, 2, l8);
    wrap!("neon", float32x4_t, 4, l16);

    #[target_feature(enable = "neon")]
    fn narrow_in(q: &[f32], c: &[i8]) -> f32 {
        let c = &c[..q.len()];
        let end = q.len() - q.len() % 16;
        let mut lanes = [0.0f32; 4];
        // SAFETY: every load reads 4 elements below `end`, and `lanes` has room for one register
        unsafe {
            let mut s = float32x4_t::zero();
            for at in (0..end).step_by(4) {
                s = float32x4_t::fma(
                    float32x4_t::load(q.as_ptr().add(at)),
                    float32x4_t::load_i8(c.as_ptr().add(at)),
                    s,
                );
            }
            s.store(lanes.as_mut_ptr());
        }
        q8_tail(
            (lanes[0] + lanes[1]) + (lanes[2] + lanes[3]),
            &q[end..],
            &c[end..],
        )
    }

    pub(super) fn dot_q8_narrow(q: &[f32], c: &[i8]) -> f32 {
        // SAFETY: NEON is part of every aarch64 CPU this crate runs on; `simd` checks it
        unsafe { narrow_in(q, c) }
    }
}

#[cfg(target_arch = "x86_64")]
fn simd(order: SumOrder) -> Option<Kernel> {
    if !(std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma"))
    {
        return None;
    }
    Some(match order {
        SumOrder::Scalar => return None,
        SumOrder::Lanes4 => Kernel {
            dot: x86::l4::dot,
            l2: x86::l4::l2,
            flat_dot: x86::l4::flat_dot,
            flat_l2: x86::l4::flat_l2,
            dot_q8: scalar::dot_q8,
        },
        SumOrder::Lanes8 => Kernel {
            dot: x86::l8::dot,
            l2: x86::l8::l2,
            flat_dot: x86::l8::flat_dot,
            flat_l2: x86::l8::flat_l2,
            dot_q8: x86::l8::dot_q8,
        },
        SumOrder::Lanes16 => Kernel {
            dot: x86::l16::dot,
            l2: x86::l16::l2,
            flat_dot: x86::l16::flat_dot,
            flat_l2: x86::l16::flat_l2,
            dot_q8: x86::l16::dot_q8,
        },
    })
}

#[cfg(target_arch = "aarch64")]
fn simd(order: SumOrder) -> Option<Kernel> {
    if !std::arch::is_aarch64_feature_detected!("neon") {
        return None;
    }
    Some(match order {
        SumOrder::Scalar => return None,
        SumOrder::Lanes4 => Kernel {
            dot: arm::l4::dot,
            l2: arm::l4::l2,
            flat_dot: arm::l4::flat_dot,
            flat_l2: arm::l4::flat_l2,
            dot_q8: arm::dot_q8_narrow,
        },
        SumOrder::Lanes8 => Kernel {
            dot: arm::l8::dot,
            l2: arm::l8::l2,
            flat_dot: arm::l8::flat_dot,
            flat_l2: arm::l8::flat_l2,
            dot_q8: arm::l8::dot_q8,
        },
        SumOrder::Lanes16 => Kernel {
            dot: arm::l16::dot,
            l2: arm::l16::l2,
            flat_dot: arm::l16::flat_dot,
            flat_l2: arm::l16::flat_l2,
            dot_q8: arm::l16::dot_q8,
        },
    })
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn simd(_order: SumOrder) -> Option<Kernel> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    /// The SIMD form of every order gives the bits of its portable form, for every length and for slices that start anywhere.
    #[test]
    fn simd_and_portable_forms_are_bitwise_equal() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut float = || ((next(&mut seed) >> 40) as f32 / (1u32 << 23) as f32 - 1.0) * 3.0;
        let a: Vec<f32> = (0..400).map(|_| float()).collect();
        let b: Vec<f32> = (0..400).map(|_| float()).collect();
        let c: Vec<i8> = (0..400)
            .map(|i| ((i * 73 + 11) % 255 - 127) as i8)
            .collect();
        for order in [SumOrder::Lanes4, SumOrder::Lanes8, SumOrder::Lanes16] {
            let (fast, slow) = (Kernel::of(order), portable_kernel(order));
            for n in 0..300 {
                for from in 0..4 {
                    let (a, b, c) = (
                        &a[from..from + n],
                        &b[from + 1..from + 1 + n],
                        &c[from..from + n],
                    );
                    assert_eq!(
                        (fast.dot)(a, b).to_bits(),
                        (slow.dot)(a, b).to_bits(),
                        "dot {order:?} n {n}"
                    );
                    assert_eq!(
                        (fast.l2)(a, b).to_bits(),
                        (slow.l2)(a, b).to_bits(),
                        "l2 {order:?} n {n}"
                    );
                    assert_eq!(
                        (fast.dot_q8)(a, c).to_bits(),
                        (slow.dot_q8)(a, c).to_bits(),
                        "dot_q8 {order:?} n {n}"
                    );
                    assert_eq!(
                        (fast.flat_dot)(a, b).to_bits(),
                        (slow.flat_dot)(a, b).to_bits(),
                        "flat dot {order:?} n {n}"
                    );
                    assert_eq!(
                        (fast.flat_l2)(a, b).to_bits(),
                        (slow.flat_l2)(a, b).to_bits(),
                        "flat l2 {order:?} n {n}"
                    );
                }
            }
        }
    }

    /// The data of `rust/interop/java/ai/humem/tiervec/KernelProbe.java`: the same generator on both sides, so the inputs are equal bits.
    fn probe_data(seed: u64, n: usize) -> Vec<u64> {
        let mut x = seed;
        (0..n)
            .map(|_| {
                x = x
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                x
            })
            .collect()
    }

    /// Every length from 1 to 140 (so every block boundary of 4, 8 and 16 lanes, minus 1, exact and plus 1) of the fp32 dot, the squared L2 and
    /// the SQ8 dot of the JVM that wrote `TIERVEC_KERNEL_PROBE` (cold, interpreted, C1 or C2 compiled: the file says which, and the CI job runs
    /// them all) must be equal to the bits of this crate, in the order of that JVM and in the scalar twins.
    #[test]
    fn java_kernels_give_equal_bits_at_every_block_boundary() {
        let Ok(path) = std::env::var("TIERVEC_KERNEL_PROBE") else {
            return;
        };
        let text = std::fs::read_to_string(&path).expect("the probe file of the JVM");
        let mut lines = text.lines();
        let lanes: usize = lines
            .next()
            .and_then(|l| l.strip_prefix("lanes\t"))
            .and_then(|l| l.parse().ok())
            .expect("the lanes line");
        let order = match lanes {
            0 => SumOrder::Scalar,
            4 => SumOrder::Lanes4,
            8 => SumOrder::Lanes8,
            16 => SumOrder::Lanes16,
            other => panic!("no summation order for {other} float lanes"),
        };
        let float = |v: &u64| {
            let m = ((v >> 40) & 0xFF_FFFF) as f32;
            (m / 16777216f32 - 0.5f32) * (1u32 << ((v >> 20) & 7)) as f32
        };
        let x: Vec<f32> = probe_data(1, 140).iter().map(float).collect();
        let y: Vec<f32> = probe_data(2, 140).iter().map(float).collect();
        let c: Vec<i8> = probe_data(3, 140)
            .iter()
            .map(|v| ((v >> 33) & 0xFF) as u8 as i8)
            .collect();
        let loose_q8 = std::env::var("TIERVEC_KERNEL_PROBE_LOOSE_Q8").is_ok_and(|v| v == "1");
        let (vector, scalar) = (Kernel::of(order), Kernel::of(SumOrder::Scalar));
        let mut rows = 0;
        for line in lines {
            let f: Vec<&str> = line.split('\t').collect();
            let n: usize = f[0].parse().unwrap();
            let want: Vec<u32> = f[1..]
                .iter()
                .map(|h| u32::from_str_radix(h, 16).unwrap())
                .collect();
            let got = [
                (vector.dot)(&x[..n], &y[..n]).to_bits(),
                (vector.l2)(&x[..n], &y[..n]).to_bits(),
                (vector.dot_q8)(&x[..n], &c[..n]).to_bits(),
                (scalar.dot)(&x[..n], &y[..n]).to_bits(),
                (scalar.l2)(&x[..n], &y[..n]).to_bits(),
                (scalar.dot_q8)(&x[..n], &c[..n]).to_bits(),
                (vector.flat_dot)(&x[..n], &y[..n]).to_bits(),
                (vector.flat_l2)(&x[..n], &y[..n]).to_bits(),
            ];
            let names = [
                "dot",
                "l2",
                "dot_q8",
                "scalar dot",
                "scalar l2",
                "scalar dot_q8",
                "flat dot",
                "flat l2",
            ];
            for k in 0..8 {
                // The SQ8 dot of an aarch64 JVM (`NKernels.dotF8N`) sums its 4 lanes with `reduceLanes(ADD)`, whose order the interpreter, C1
                // and C2 do not share (C2 adds in pairs, as this crate does); a probe of a JVM that was not C2-compiled names the rule loose.
                if k == 2 && lanes == 4 && loose_q8 {
                    let (a, b) = (f32::from_bits(got[k]), f32::from_bits(want[k]));
                    assert!(
                        (a - b).abs() <= 1e-6 * (1.0 + b.abs()),
                        "{} at length {n}: {a} against {b}, {path}",
                        names[k]
                    );
                    continue;
                }
                assert_eq!(
                    got[k], want[k],
                    "{} at length {n}, {lanes} lanes, {path}",
                    names[k]
                );
            }
            rows += 1;
        }
        assert_eq!(rows, 140);
    }

    /// Small integers add without rounding, so every order must give the exact value: this catches an element that is skipped or read twice.
    #[test]
    fn every_order_covers_every_element_once() {
        for order in [
            SumOrder::Scalar,
            SumOrder::Lanes4,
            SumOrder::Lanes8,
            SumOrder::Lanes16,
        ] {
            let k = Kernel::of(order);
            for n in 0..200usize {
                let a: Vec<f32> = (0..n).map(|i| (i % 7) as f32 - 3.0).collect();
                let b: Vec<f32> = (0..n).map(|i| (i % 5) as f32).collect();
                let c: Vec<i8> = (0..n).map(|i| (i % 5) as i8).collect();
                let dot: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
                let l2: f32 = a.iter().zip(&b).map(|(x, y)| (x - y) * (x - y)).sum();
                assert_eq!((k.dot)(&a, &b), dot, "dot {order:?} n {n}");
                assert_eq!((k.l2)(&a, &b), l2, "l2 {order:?} n {n}");
                assert_eq!((k.dot_q8)(&a, &c), dot, "dot_q8 {order:?} n {n}");
            }
        }
    }
}
