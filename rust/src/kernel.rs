//! The distance kernels. A float score depends on the order in which the terms are added, so each kernel here adds in one fixed order
//! (a [`SumOrder`]): the fp32 dot and squared L2 and the SQ8 dot in 4, 8, or 16 lanes, or one element after another. The orders were
//! ported from the Java build (removed 2026-12-17, branch `java-final`) because the golden directories of `conformance/` were written
//! with them. Each order has a SIMD form (AVX2 with FMA on x86-64, NEON on aarch64) and a portable form that gives the same bits.
//!
//! The order of the vector kernels with `L` lanes: two accumulators of `L` lanes take `2 * L` elements per step, then the first one takes
//! `L` per step; the two are added lane by lane; the upper half of the lanes is added to the lower half until one lane is left; the rest of
//! the elements is added one by one, without a fused multiply-add.

// the number of a lane or of a register gives the offset of the elements too, so the loops index by it
#![allow(clippy::needless_range_loop)]

/// The summation order of the kernels, so that the same files give the same score bits. It is a property of the machine that reads the files,
/// not of the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SumOrder {
    /// One element after another, the same on every machine.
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
/// One query against four rows: element `r` of the result is the bits of the single-row kernel on row `r`.
type FloatKernel4 = fn(&[f32], [&[f32]; 4]) -> [f32; 4];
type CodeKernel4 = fn(&[f32], [&[i8]; 4]) -> [f32; 4];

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
    /// The same five kernels for one query against four rows (issue #722): each row keeps the accumulators, the order and the tail of the
    /// single-row kernel, so every score has the same bits as there. The four loads of the rows are in flight together.
    pub(crate) dot4: FloatKernel4,
    pub(crate) l2_4: FloatKernel4,
    pub(crate) dot_q8_4: CodeKernel4,
    pub(crate) flat_dot4: FloatKernel4,
    pub(crate) flat_l2_4: FloatKernel4,
    /// whether the walk of a graph and the scan of the coded tail may take their SQ8 dots in integers (`intq8`): every vector order, not the scalar one
    pub(crate) int_q8: bool,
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
                dot4: scalar::dot4,
                l2_4: scalar::l2_4,
                dot_q8_4: scalar::dot_q8_4,
                flat_dot4: scalar::dot4,
                flat_l2_4: scalar::l2_4,
                int_q8: false,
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
            dot4: scalar::dot4,
            l2_4: scalar::l2_4,
            dot_q8_4: scalar::dot_q8_4,
            flat_dot4: scalar::dot4,
            flat_l2_4: scalar::l2_4,
            int_q8: false,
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
            dot4: portable::dot4::<4>,
            l2_4: portable::l2_4::<4>,
            dot_q8_4: if cfg!(target_arch = "aarch64") {
                portable::dot_q8_narrow4
            } else {
                scalar::dot_q8_4
            },
            flat_dot4: portable::flat_dot4::<4>,
            flat_l2_4: portable::flat_l2_4::<4>,
            int_q8: true,
        },
        SumOrder::Lanes8 => Kernel {
            dot: portable::dot::<8>,
            l2: portable::l2::<8>,
            dot_q8: portable::dot_q8::<8>,
            flat_dot: portable::flat_dot::<8>,
            flat_l2: portable::flat_l2::<8>,
            dot4: portable::dot4::<8>,
            l2_4: portable::l2_4::<8>,
            dot_q8_4: portable::dot_q8_4::<8>,
            flat_dot4: portable::flat_dot4::<8>,
            flat_l2_4: portable::flat_l2_4::<8>,
            int_q8: true,
        },
        SumOrder::Lanes16 => Kernel {
            dot: portable::dot::<16>,
            l2: portable::l2::<16>,
            dot_q8: portable::dot_q8::<16>,
            flat_dot: portable::flat_dot::<16>,
            flat_l2: portable::flat_l2::<16>,
            dot4: portable::dot4::<16>,
            l2_4: portable::l2_4::<16>,
            dot_q8_4: portable::dot_q8_4::<16>,
            flat_dot4: portable::flat_dot4::<16>,
            flat_l2_4: portable::flat_l2_4::<16>,
            int_q8: true,
        },
    }
}

/// The elements added one after another.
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

    // the four-row forms of the scalar order are four calls: there is no register to share
    pub(super) fn dot4(a: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
        rows.map(|b| dot(a, b))
    }

    pub(super) fn l2_4(a: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
        rows.map(|b| l2(a, b))
    }

    pub(super) fn dot_q8_4(q: &[f32], rows: [&[i8]; 4]) -> [f32; 4] {
        rows.map(|c| dot_q8(q, c))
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

    // the four-row forms of the portable orders are four calls of the single-row form
    pub(super) fn dot4<const L: usize>(a: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
        rows.map(|b| dot::<L>(a, b))
    }

    pub(super) fn l2_4<const L: usize>(a: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
        rows.map(|b| l2::<L>(a, b))
    }

    pub(super) fn flat_dot4<const L: usize>(a: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
        rows.map(|b| flat_dot::<L>(a, b))
    }

    pub(super) fn flat_l2_4<const L: usize>(a: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
        rows.map(|b| flat_l2::<L>(a, b))
    }

    pub(super) fn dot_q8_4<const L: usize>(q: &[f32], rows: [&[i8]; 4]) -> [f32; 4] {
        rows.map(|c| dot_q8::<L>(q, c))
    }

    pub(super) fn dot_q8_narrow4(q: &[f32], rows: [&[i8]; 4]) -> [f32; 4] {
        rows.map(|c| dot_q8_narrow(q, c))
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

    /// Runs `f` on the four rows in groups of `G`.
    #[inline(always)]
    pub(super) fn by_groups<const G: usize, T: Copy>(
        rows: [T; 4],
        f: impl Fn([T; G]) -> [f32; G],
    ) -> [f32; 4] {
        let mut out = [0.0f32; 4];
        for (g, group) in rows.as_chunks::<G>().0.iter().enumerate() {
            let part = f(*group);
            out[g * G..(g + 1) * G].copy_from_slice(&part);
        }
        out
    }

    /// `dot` of one query against `M` rows in one loop: the same accumulators, order and tail for every row (`dot` is this with `M = 1`),
    /// so a score has the same bits as the single-row kernel. The loads of the query are shared; the loads of the rows are independent.
    #[inline(always)]
    pub(super) unsafe fn dot_rows<R: Reg, const N: usize, const FLAT: bool, const M: usize>(
        a: &[f32],
        rows: [&[f32]; M],
    ) -> [f32; M] {
        let n = a.len();
        let l = R::W * N;
        let pa = a.as_ptr();
        let pb: [*const f32; M] = rows.map(|b| b[..n].as_ptr());
        // SAFETY: every load reads W elements below n of a slice of n elements; the caller checked the CPU features
        unsafe {
            let mut s0 = [[R::zero(); N]; M];
            let mut s1 = [[R::zero(); N]; M];
            let mut i = 0;
            while i + 2 * l <= n {
                for j in 0..N {
                    let at = i + j * R::W;
                    let (x0, x1) = (R::load(pa.add(at)), R::load(pa.add(at + l)));
                    for m in 0..M {
                        s0[m][j] = R::fma(x0, R::load(pb[m].add(at)), s0[m][j]);
                        s1[m][j] = R::fma(x1, R::load(pb[m].add(at + l)), s1[m][j]);
                    }
                }
                i += 2 * l;
            }
            while i + l <= n {
                for j in 0..N {
                    let at = i + j * R::W;
                    let x0 = R::load(pa.add(at));
                    for m in 0..M {
                        s0[m][j] = R::fma(x0, R::load(pb[m].add(at)), s0[m][j]);
                    }
                }
                i += l;
            }
            let mut out = [0.0f32; M];
            for m in 0..M {
                let mut at_end = i;
                if FLAT && i < n {
                    let (mut ta, mut tb) = ([0.0f32; 16], [0.0f32; 16]);
                    ta[..n - i].copy_from_slice(&a[i..]);
                    tb[..n - i].copy_from_slice(&rows[m][i..n]);
                    for j in 0..N {
                        let at = j * R::W;
                        s0[m][j] = R::fma(
                            R::load(ta.as_ptr().add(at)),
                            R::load(tb.as_ptr().add(at)),
                            s0[m][j],
                        );
                    }
                    at_end = n;
                }
                for j in 0..N {
                    s0[m][j] = R::add(s0[m][j], s1[m][j]);
                }
                out[m] = dot_tail(lane_sum(s0[m]), &a[at_end..], &rows[m][at_end..n]);
            }
            out
        }
    }

    /// `l2` of one query against `M` rows; see `dot_rows`.
    #[inline(always)]
    pub(super) unsafe fn l2_rows<R: Reg, const N: usize, const FLAT: bool, const M: usize>(
        a: &[f32],
        rows: [&[f32]; M],
    ) -> [f32; M] {
        let n = a.len();
        let l = R::W * N;
        let pa = a.as_ptr();
        let pb: [*const f32; M] = rows.map(|b| b[..n].as_ptr());
        // SAFETY: as in `dot_rows`
        unsafe {
            let mut s0 = [[R::zero(); N]; M];
            let mut s1 = [[R::zero(); N]; M];
            let mut i = 0;
            while i + 2 * l <= n {
                for j in 0..N {
                    let at = i + j * R::W;
                    let (x0, x1) = (R::load(pa.add(at)), R::load(pa.add(at + l)));
                    for m in 0..M {
                        let d0 = R::sub(x0, R::load(pb[m].add(at)));
                        let d1 = R::sub(x1, R::load(pb[m].add(at + l)));
                        s0[m][j] = R::fma(d0, d0, s0[m][j]);
                        s1[m][j] = R::fma(d1, d1, s1[m][j]);
                    }
                }
                i += 2 * l;
            }
            while i + l <= n {
                for j in 0..N {
                    let at = i + j * R::W;
                    let x0 = R::load(pa.add(at));
                    for m in 0..M {
                        let d0 = R::sub(x0, R::load(pb[m].add(at)));
                        s0[m][j] = R::fma(d0, d0, s0[m][j]);
                    }
                }
                i += l;
            }
            let mut out = [0.0f32; M];
            for m in 0..M {
                let mut at_end = i;
                if FLAT && i < n {
                    let (mut ta, mut tb) = ([0.0f32; 16], [0.0f32; 16]);
                    ta[..n - i].copy_from_slice(&a[i..]);
                    tb[..n - i].copy_from_slice(&rows[m][i..n]);
                    for j in 0..N {
                        let at = j * R::W;
                        let d0 = R::sub(R::load(ta.as_ptr().add(at)), R::load(tb.as_ptr().add(at)));
                        s0[m][j] = R::fma(d0, d0, s0[m][j]);
                    }
                    at_end = n;
                }
                for j in 0..N {
                    s0[m][j] = R::add(s0[m][j], s1[m][j]);
                }
                out[m] = l2_tail(lane_sum(s0[m]), &a[at_end..], &rows[m][at_end..n]);
            }
            out
        }
    }

    /// `dot_q8` of one query against `M` rows of codes: one accumulator per row, so the `M` chains of fused multiply-adds run side by side.
    #[inline(always)]
    pub(super) unsafe fn dot_q8_rows<R: Reg, const N: usize, const M: usize>(
        q: &[f32],
        rows: [&[i8]; M],
    ) -> [f32; M] {
        let n = q.len();
        let l = R::W * N;
        let pq = q.as_ptr();
        let pc: [*const i8; M] = rows.map(|c| c[..n].as_ptr());
        // SAFETY: as in `dot_rows`
        unsafe {
            let mut s = [[R::zero(); N]; M];
            let mut i = 0;
            while i + l <= n {
                for j in 0..N {
                    let at = i + j * R::W;
                    let x = R::load(pq.add(at));
                    for m in 0..M {
                        s[m][j] = R::fma(x, R::load_i8(pc[m].add(at)), s[m][j]);
                    }
                }
                i += l;
            }
            let mut out = [0.0f32; M];
            for m in 0..M {
                out[m] = q8_tail(lane_sum(s[m]), &q[i..], &rows[m][i..n]);
            }
            out
        }
    }
}

/// Safe functions around the generic kernels for one register type. They are reachable through `simd` only, after its feature check.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
macro_rules! wrap {
    ($features:literal, $reg:ty, $n:literal, $g:literal, $module:ident) => {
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
            // the four-row forms: `$g` rows per pass (a register file that holds four rows of accumulators takes four, a wider order
            // takes pairs), each group with the accumulators of the single-row kernel
            #[target_feature(enable = $features)]
            fn dot4_in<const FLAT: bool>(a: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
                // SAFETY: this function has the features of the register
                registers::by_groups::<$g, _>(rows, |g| unsafe {
                    registers::dot_rows::<$reg, $n, FLAT, $g>(a, g)
                })
            }
            #[target_feature(enable = $features)]
            fn l2_4_in<const FLAT: bool>(a: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
                // SAFETY: as above
                registers::by_groups::<$g, _>(rows, |g| unsafe {
                    registers::l2_rows::<$reg, $n, FLAT, $g>(a, g)
                })
            }
            #[target_feature(enable = $features)]
            fn q8_4_in(q: &[f32], rows: [&[i8]; 4]) -> [f32; 4] {
                // SAFETY: as above
                registers::by_groups::<$g, _>(rows, |g| unsafe {
                    registers::dot_q8_rows::<$reg, $n, $g>(q, g)
                })
            }
            pub(in super::super) fn dot4(a: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
                // SAFETY: `simd` hands this function out only on a CPU with the features
                unsafe { dot4_in::<false>(a, rows) }
            }
            pub(in super::super) fn l2_4(a: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
                // SAFETY: as above
                unsafe { l2_4_in::<false>(a, rows) }
            }
            pub(in super::super) fn flat_dot4(a: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
                // SAFETY: as above
                unsafe { dot4_in::<true>(a, rows) }
            }
            pub(in super::super) fn flat_l2_4(a: &[f32], rows: [&[f32]; 4]) -> [f32; 4] {
                // SAFETY: as above
                unsafe { l2_4_in::<true>(a, rows) }
            }
            #[allow(dead_code)] // x86-64 has no SQ8 dot of 4 lanes: the JVM uses the scalar twin there
            pub(in super::super) fn dot_q8_4(q: &[f32], rows: [&[i8]; 4]) -> [f32; 4] {
                // SAFETY: as above
                unsafe { q8_4_in(q, rows) }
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

    wrap!("avx2,fma", __m128, 1, 4, l4);
    wrap!("avx2,fma", __m256, 1, 4, l8);
    wrap!("avx2,fma", __m256, 2, 2, l16);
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

    wrap!("neon", float32x4_t, 1, 4, l4);
    wrap!("neon", float32x4_t, 2, 4, l8);
    wrap!("neon", float32x4_t, 4, 2, l16);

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

    pub(super) fn dot_q8_narrow4(q: &[f32], rows: [&[i8]; 4]) -> [f32; 4] {
        rows.map(|c| dot_q8_narrow(q, c))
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
            dot4: x86::l4::dot4,
            l2_4: x86::l4::l2_4,
            flat_dot4: x86::l4::flat_dot4,
            flat_l2_4: x86::l4::flat_l2_4,
            int_q8: true,
            dot_q8_4: scalar::dot_q8_4,
        },
        SumOrder::Lanes8 => Kernel {
            dot: x86::l8::dot,
            l2: x86::l8::l2,
            flat_dot: x86::l8::flat_dot,
            flat_l2: x86::l8::flat_l2,
            dot_q8: x86::l8::dot_q8,
            dot4: x86::l8::dot4,
            l2_4: x86::l8::l2_4,
            flat_dot4: x86::l8::flat_dot4,
            flat_l2_4: x86::l8::flat_l2_4,
            int_q8: true,
            dot_q8_4: x86::l8::dot_q8_4,
        },
        SumOrder::Lanes16 => Kernel {
            dot: x86::l16::dot,
            l2: x86::l16::l2,
            flat_dot: x86::l16::flat_dot,
            flat_l2: x86::l16::flat_l2,
            dot_q8: x86::l16::dot_q8,
            dot4: x86::l16::dot4,
            l2_4: x86::l16::l2_4,
            flat_dot4: x86::l16::flat_dot4,
            flat_l2_4: x86::l16::flat_l2_4,
            int_q8: true,
            dot_q8_4: x86::l16::dot_q8_4,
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
            dot4: arm::l4::dot4,
            l2_4: arm::l4::l2_4,
            flat_dot4: arm::l4::flat_dot4,
            flat_l2_4: arm::l4::flat_l2_4,
            int_q8: true,
            dot_q8_4: arm::dot_q8_narrow4,
        },
        SumOrder::Lanes8 => Kernel {
            dot: arm::l8::dot,
            l2: arm::l8::l2,
            flat_dot: arm::l8::flat_dot,
            flat_l2: arm::l8::flat_l2,
            dot_q8: arm::l8::dot_q8,
            dot4: arm::l8::dot4,
            l2_4: arm::l8::l2_4,
            flat_dot4: arm::l8::flat_dot4,
            flat_l2_4: arm::l8::flat_l2_4,
            int_q8: true,
            dot_q8_4: arm::l8::dot_q8_4,
        },
        SumOrder::Lanes16 => Kernel {
            dot: arm::l16::dot,
            l2: arm::l16::l2,
            flat_dot: arm::l16::flat_dot,
            flat_l2: arm::l16::flat_l2,
            dot_q8: arm::l16::dot_q8,
            dot4: arm::l16::dot4,
            l2_4: arm::l16::l2_4,
            flat_dot4: arm::l16::flat_dot4,
            flat_l2_4: arm::l16::flat_l2_4,
            int_q8: true,
            dot_q8_4: arm::l16::dot_q8_4,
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

    /// Scoring four rows in one pass gives, for every row, the bits of the single-row kernel (issue #722): every order, the SIMD and the
    /// portable form, every length from 0 to 130 and a few large ones, rows that start at any offset and differ in length from the offset.
    #[test]
    fn four_row_kernels_give_the_bits_of_the_single_row_kernels() {
        let mut seed = 0x1234_5678_9ABC_DEF1u64;
        let mut float = || ((next(&mut seed) >> 40) as f32 / (1u32 << 23) as f32 - 1.0) * 3.0;
        let len = 4 * 4096 + 64;
        let q: Vec<f32> = (0..len).map(|_| float()).collect();
        let rows: Vec<Vec<f32>> = (0..4)
            .map(|_| (0..len).map(|_| float()).collect())
            .collect();
        let codes: Vec<Vec<i8>> = (0..4)
            .map(|r| {
                (0..len)
                    .map(|i| (((i * 73 + r * 31 + 11) % 255) - 127) as i8)
                    .collect()
            })
            .collect();
        let lengths: Vec<usize> = (0..=130)
            .chain([255, 256, 257, 768, 1000, 1536, 4096])
            .collect();
        for order in [
            SumOrder::Scalar,
            SumOrder::Lanes4,
            SumOrder::Lanes8,
            SumOrder::Lanes16,
        ] {
            let mut kernels = vec![Kernel::of(order)];
            if order != SumOrder::Scalar {
                kernels.push(portable_kernel(order));
            }
            for k in kernels {
                for &n in &lengths {
                    for from in 0..3 {
                        let a = &q[from..from + n];
                        let f: [&[f32]; 4] =
                            std::array::from_fn(|r| &rows[r][from + r..from + r + n]);
                        let c: [&[i8]; 4] =
                            std::array::from_fn(|r| &codes[r][from + r..from + r + n]);
                        let cases: [(&str, FloatKernel4, FloatKernel); 4] = [
                            ("dot", k.dot4, k.dot),
                            ("l2", k.l2_4, k.l2),
                            ("flat dot", k.flat_dot4, k.flat_dot),
                            ("flat l2", k.flat_l2_4, k.flat_l2),
                        ];
                        for (name, four, one) in cases {
                            let got = four(a, f);
                            for r in 0..4 {
                                assert_eq!(
                                    got[r].to_bits(),
                                    one(a, f[r]).to_bits(),
                                    "{name} {order:?} n {n} from {from} row {r}"
                                );
                            }
                        }
                        let got = (k.dot_q8_4)(a, c);
                        for r in 0..4 {
                            assert_eq!(
                                got[r].to_bits(),
                                (k.dot_q8)(a, c[r]).to_bits(),
                                "dot_q8 {order:?} n {n} from {from} row {r}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// A score does not depend on the other three rows of its group: rows that cancel badly (large terms that nearly offset) get the same bits
    /// at every position of a group, with other rows beside them, and as the one row.
    #[test]
    fn a_four_row_score_does_not_depend_on_the_other_rows() {
        let n = 17;
        let q = vec![1.0f32; n];
        let mut hard = vec![0.0f32; n];
        hard[..3].copy_from_slice(&[16_777_216.0, 1.0, -16_777_216.0]);
        let easy: Vec<f32> = (0..n).map(|i| i as f32 * 0.25 - 2.0).collect();
        let other: Vec<f32> = (0..n).map(|i| ((i * 7) % 5) as f32 - 2.5).collect();
        for order in [
            SumOrder::Scalar,
            SumOrder::Lanes4,
            SumOrder::Lanes8,
            SumOrder::Lanes16,
        ] {
            let k = Kernel::of(order);
            let rows = [&hard[..], &easy[..], &other[..], &easy[..]];
            let cases: [(&str, FloatKernel4, FloatKernel); 4] = [
                ("dot", k.dot4, k.dot),
                ("l2", k.l2_4, k.l2),
                ("flat dot", k.flat_dot4, k.flat_dot),
                ("flat l2", k.flat_l2_4, k.flat_l2),
            ];
            for (name, four, one) in cases {
                for shift in 0..4 {
                    let turned: [&[f32]; 4] = std::array::from_fn(|i| rows[(i + shift) % 4]);
                    let got = four(&q, turned);
                    for i in 0..4 {
                        assert_eq!(
                            got[i].to_bits(),
                            one(&q, turned[i]).to_bits(),
                            "{name} {order:?} shift {shift} slot {i}"
                        );
                    }
                }
            }
        }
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
