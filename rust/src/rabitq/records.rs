//! The 1-bit records of a sealed segment that holds SQ8 codes alone (`graph.sq8Only`, issue #803): per row the RaBitQ 1-bit code of its
//! decoded 8-bit row, three factors, and the popcount of the code, side by side, so that the walk of layer 0 reads one place per row and scores
//! four rows at a time.
//! They are derived from the segment's codes, live in memory only, and are in no file and no fingerprint.
//!
//! The estimate and its bound are those of `RabitqCodes::estimate`, about one centroid for all rows of the segment. The rows are the decoded
//! codes, so the bound is about the distance that the walk computes on the 8-bit codes, not about the vector that was added.
//! Under cosine that distance takes the row at length 1 (`sq8mean::unit_scale`) and the records do not: the two differ by about one part
//! in ten thousand, about a hundredth of the bound.
//!
//! A record is `code_bytes` of code and then four words of 4 bytes: three f32 (the term that does not depend on the code, `nr^2` for L2 and
//! `<r, c>` else; `nr / kappa`; `nr * err`) and the popcount of the code as a u32, which the estimator needs. Storing it makes a record 4
//! bytes longer and saves a fifth of the kernel's counting: a walk took about 4% less CPU time (tiervec#752, 1M rows of 768 dimensions).

use super::{Rabitq, RabitqQuery, add_to, average};
use crate::config::GraphParams;
use crate::rows::{GROW_CHUNK_ROWS, Rows};
use crate::segment::{Metric, RABITQ_SEED, Sq8};

/// bytes of the factors and the popcount behind the code of a record
const FACTORS: usize = 16;

/// A smaller segment keeps the walk on its 8-bit codes, which then lie in the cache and cost little (issue #803; measured in
/// `docs/DESIGN.md`, "Walk on 1-bit records").
pub(crate) const MIN_ROWS: usize = if cfg!(test) { 2_000 } else { 10_000 };
/// Below this dimension a 1-bit code orders the rows too poorly: the segment keeps the walk on its 8-bit codes.
pub(crate) const MIN_DIM: usize = 512;

/// The rule of `AUTO`, for the tier and the SQLite adapter: whether a segment of `rows` rows of `dim` coordinates that `graph` describes
/// should have records, memory aside. `on`: `Config::one_bit_walk`, or what a budget decided for this build. It is for codes only. A segment
/// that walks on codes and rescores from a host column (the SQLite adapter) has none: its search time goes to the host reads and to the 8-bit
/// distances of the rows that it rescores, and records would save little of it (issue #803).
pub(crate) fn wanted(on: bool, graph: &GraphParams, rows: usize, dim: usize) -> bool {
    on && graph.sq8_only && rows >= MIN_ROWS && dim >= MIN_DIM
}

/// The quantizer of a segment's records and the records, one a row, in chunks that a merge by insertion shares (`rows.rs`).
pub(crate) struct OneBit {
    pub(crate) rq: Rabitq,
    pub(crate) rows: Rows<u8>,
    /// whether the AVX2 kernel of four codes runs, decided when the records are made; only x86-64 has that kernel
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    wide: bool,
}

/// What a build is asked to do about the records of the segment that it makes.
pub(crate) struct OneBitPlan {
    /// the threads that code rows
    pub(crate) threads: usize,
    /// of a merge by insertion: the records of the segment whose graph was copied, and one bit per row of it that was removed. The rows
    /// that stay are the first rows of the new segment, in their order.
    pub(crate) base: Option<(crate::sync::Arc<OneBit>, Vec<u64>)>,
}

/// the bytes of one record of a row of `dim` coordinates
pub(crate) fn record_bytes(dim: usize) -> usize {
    super::code_bytes_of(dim, 1) + FACTORS
}

/// row `row` as the codes hold it: `base + delta * code`, plus the mean of a centered segment
fn decode(q: &Sq8, row: usize, out: &mut [f32]) {
    let (b, d) = (q.base[row], q.delta[row]);
    for (x, &c) in out.iter_mut().zip(q.codes.row(row)) {
        *x = b + d * f32::from(c);
    }
    for (x, &m) in out.iter_mut().zip(&q.mean) {
        *x += m;
    }
}

impl OneBit {
    /// The records of the `n` rows of `q`. The centroid is the mean that the codes are taken about; codes of the rows themselves have none,
    /// and then it is the mean of the decoded rows. With a `base` (a merge by insertion) the records of the rows that stayed are taken over,
    /// in shared chunks, and only the added rows are coded, about the base's centroid; a base about another mean than `q`'s is not used.
    /// `None` when `stop` said so, and for a dimension below 2.
    pub(crate) fn make(
        q: &Sq8,
        dim: usize,
        metric: Metric,
        plan: OneBitPlan,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<OneBit> {
        let n = q.base.len();
        let base = plan
            .base
            .filter(|(b, _)| q.mean.is_empty() || b.rq.centroid == q.mean);
        let centroid = match &base {
            Some((b, _)) => b.rq.centroid.clone(),
            None if !q.mean.is_empty() => q.mean.clone(),
            None => {
                let (mut row, mut sum) = (vec![0.0f32; dim], vec![0.0f64; dim]);
                for i in 0..n {
                    decode(q, i, &mut row);
                    add_to(&mut sum, &row);
                }
                average(&sum, n)
            }
        };
        let rq = Rabitq::new(dim, 1, metric, Some(&centroid), RABITQ_SEED).ok()?;
        let width = record_bytes(dim);
        let kept = base.map(|(b, removed)| {
            let mut rows = b.rows.clone();
            rows.retain(|r| removed[r >> 6] >> (r & 63) & 1 == 0);
            rows
        });
        let from = kept.as_ref().map_or(0, Rows::rows);
        debug_assert!(from <= n);
        let mut fresh = vec![0u8; (n - from) * width];
        let per = (n - from).div_ceil(plan.threads.max(1)).max(1);
        std::thread::scope(|scope| {
            for (t, part) in fresh.chunks_mut(per * width).enumerate() {
                let rq = &rq;
                scope.spawn(move || {
                    let (mut row, mut code) = (vec![0.0f32; dim], Vec::new());
                    for (i, out) in part.chunks_exact_mut(width).enumerate() {
                        if i % 1024 == 0 && stop() {
                            return;
                        }
                        decode(q, from + t * per + i, &mut row);
                        rq.record(&row, &mut code, out);
                    }
                });
            }
        });
        if stop() {
            return None;
        }
        let rows = match kept {
            Some(mut rows) => {
                for record in fresh.chunks_exact(width) {
                    rows.push(record);
                }
                rows.shrink_to_fit();
                rows
            }
            // the records follow the codes into the small chunks of a growing graph
            None if q.codes.chunk_rows() == GROW_CHUNK_ROWS => Rows::from_vec_to_grow(width, fresh),
            None => Rows::from_vec(width, fresh),
        };
        let wide = rq.form.name.starts_with("avx");
        Some(OneBit { rq, rows, wide })
    }

    /// These records for the codes `q` of a grown segment (`grow.rs`): the rows of `changed`, which are rows of these records or follow
    /// them without a gap, are coded again about the same centroid; every other chunk is shared.
    pub(crate) fn regrown(&self, q: &Sq8, metric: Metric, changed: &[u32]) -> Option<OneBit> {
        let dim = self.rq.centroid.len();
        let rq = Rabitq::new(dim, 1, metric, Some(&self.rq.centroid), RABITQ_SEED).ok()?;
        let mut rows = self.rows.clone();
        rows.chunk_to_grow();
        rows.own_last();
        let (mut row, mut code) = (vec![0.0f32; dim], Vec::new());
        let mut changed = changed.to_vec();
        changed.sort_unstable();
        for r in changed.into_iter().map(|r| r as usize) {
            if r == rows.rows() {
                rows.push_zeroed();
            }
            decode(q, r, &mut row);
            rq.record(&row, &mut code, rows.row_mut(r));
        }
        Some(OneBit {
            rq,
            rows,
            wide: self.wide,
        })
    }

    /// the bytes that the records hold
    pub(crate) fn held_bytes(&self) -> usize {
        self.rows.held_bytes() + 4 * self.rq.centroid.len()
    }

    #[inline(always)]
    pub(crate) fn prefetch(&self, row: usize) {
        let r = self.rows.row(row);
        crate::prefetch::range(r, 0, r.len());
    }

    #[inline(always)]
    fn finish(&self, q: &RabitqQuery, rec: &[u8], ipu: u32) -> (f32, f32) {
        let f: &[[u8; 4]] = rec[self.rq.code_bytes()..].as_chunks::<4>().0;
        let sumu = u32::from_le_bytes(f[3]);
        let (add, scale, err) = (
            f32::from_le_bytes(f[0]),
            f32::from_le_bytes(f[1]),
            f32::from_le_bytes(f[2]),
        );
        let ip = scale * (q.delta * ipu as f32 + q.vl * sumu as f32 - q.half_sumq);
        match self.rq.metric {
            Metric::L2 => (add + q.qq - 2.0 * ip, 2.0 * err * q.qnorm),
            Metric::Cosine => (
                1.0 - (q.cq + (q.t * f64::from(add)) as f32 + ip),
                err * q.qnorm,
            ),
            Metric::Dot => (-(q.cq + (q.t * f64::from(add)) as f32 + ip), err * q.qnorm),
        }
    }

    /// The estimate of the walk's distance (smaller is nearer) to one row, and its error bound.
    pub(crate) fn estimate(&self, q: &RabitqQuery, row: usize) -> (f32, f32) {
        let rec = self.rows.row(row);
        let [ipu] = self.sums([&rec[..self.rq.code_bytes()]], &q.q);
        self.finish(q, rec, ipu)
    }

    /// `estimate` of four rows, with the same bits
    pub(crate) fn estimate4(&self, q: &RabitqQuery, rows: [u32; 4]) -> [(f32, f32); 4] {
        let rec = rows.map(|r| self.rows.row(r as usize));
        let cb = self.rq.code_bytes();
        let sums = self.sums(rec.map(|r| &r[..cb]), &q.q);
        std::array::from_fn(|i| self.finish(q, rec[i], sums[i]))
    }

    /// `sum of popcount(code & plane k) << k` of each code
    #[inline(always)]
    fn sums<const N: usize>(&self, codes: [&[u8]; N], planes: &[u8]) -> [u32; N] {
        #[cfg(target_arch = "x86_64")]
        if self.wide {
            let cb = self.rq.code_bytes();
            assert!(codes.iter().all(|c| c.len() == cb) && planes.len() == 4 * cb);
            // SAFETY: `wide` says an AVX form of `forms`, which is handed out on a CPU with AVX2 only, and the lengths are checked
            return unsafe { sums_avx2(codes, planes) };
        }
        codes.map(|c| (self.rq.form.dot1)(c, planes))
    }
}

impl Rabitq {
    /// writes the record of `v` into `out`; `code` is scratch
    fn record(&self, v: &[f32], code: &mut Vec<u8>, out: &mut [u8]) {
        let f = self.encode(v, code);
        let add = match self.metric {
            Metric::L2 => f.nr * f.nr,
            Metric::Dot | Metric::Cosine => f.rc,
        };
        let (bytes, factors) = out.split_at_mut(code.len());
        bytes.copy_from_slice(code);
        let ones: u32 = code.iter().map(|b| b.count_ones()).sum();
        let words = [add, f.nr * f.inv_kappa, f.nr * f.err].map(f32::to_le_bytes);
        for (to, x) in factors
            .chunks_exact_mut(4)
            .zip(words.into_iter().chain([ones.to_le_bytes()]))
        {
            to.copy_from_slice(&x);
        }
    }
}

/// `N` codes against the four planes of the query, each plane loaded once for all of them. A byte of the weighted count is at most
/// `8 * (1 + 2 + 4 + 8) = 120`, so one `vpsadbw` a block and code does the work of four. A code is a multiple of 8 bytes; what is left
/// after the blocks of 32 goes by words.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,popcnt")]
#[allow(unused_unsafe)]
unsafe fn sums_avx2<const N: usize>(codes: [&[u8]; N], planes: &[u8]) -> [u32; N] {
    use std::arch::x86_64::*;
    let n = codes[0].len();
    let mut out = [0u32; N];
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
            }
            at += 32;
        }
        for i in 0..N {
            let v = dot[i];
            let s = _mm_add_epi64(_mm256_castsi256_si128(v), _mm256_extracti128_si256(v, 1));
            out[i] = (_mm_cvtsi128_si64(s) + _mm_extract_epi64(s, 1)) as u32;
        }
    }
    while at < n {
        let word =
            |s: &[u8], a: usize| u64::from_le_bytes(s[a..a + 8].try_into().expect("8 bytes"));
        for i in 0..N {
            let c = word(codes[i], at);
            for k in 0..4 {
                out[i] += (c & word(planes, k * n + at)).count_ones() << k;
            }
        }
        at += 8;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{RabitqCodes, forms, next};
    use super::*;

    fn codes_of(n: usize, dim: usize, centered: bool) -> (Sq8, Vec<f32>) {
        let mut x = 9u64;
        let v: Vec<f32> = (0..n * dim)
            .map(|_| (next(&mut x) >> 40) as f32 / (1u64 << 24) as f32 - 0.4)
            .collect();
        let mut q = Sq8 {
            codes: Rows::new(dim),
            base: Vec::new(),
            delta: Vec::new(),
            norm: Vec::new(),
            mean: if centered {
                super::super::mean(&v, dim)
            } else {
                Vec::new()
            },
        };
        for row in v.chunks_exact(dim) {
            let (b, d, nn) =
                crate::sq8mean::quantize_about(&q.mean, Metric::Dot, row, q.codes.push_zeroed());
            q.base.push(b);
            q.delta.push(d);
            q.norm.push(nn);
        }
        (q, v)
    }

    fn plan(threads: usize) -> OneBitPlan {
        OneBitPlan {
            threads,
            base: None,
        }
    }

    /// the records give the estimate and the bound of the codes and factors kept apart, and every kernel form gives the same bits
    #[test]
    fn records_estimate_as_the_codes_do_on_every_form() {
        for dim in [64usize, 192, 256, 300, 768, 1536] {
            for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
                for centered in [false, true] {
                    let (q8, v) = codes_of(40, dim, centered);
                    let mut one = OneBit::make(&q8, dim, metric, plan(3), &|| false).unwrap();
                    let mut decoded = vec![0.0f32; 40 * dim];
                    for (i, row) in decoded.chunks_exact_mut(dim).enumerate() {
                        decode(&q8, i, row);
                    }
                    let mut codes = RabitqCodes::new();
                    for row in decoded.chunks_exact(dim) {
                        codes.push(&one.rq, row);
                    }
                    let query = RabitqQuery::new(&one.rq, &v[dim..2 * dim]);
                    let mut first: Option<Vec<(f32, f32)>> = None;
                    for form in forms() {
                        one.rq.form = form;
                        one.wide = form.name.starts_with("avx");
                        let mut got = Vec::new();
                        for base in (0..40u32).step_by(4) {
                            let four = one.estimate4(&query, [base, base + 1, base + 2, base + 3]);
                            for (i, &e) in four.iter().enumerate() {
                                assert_eq!(e, one.estimate(&query, base as usize + i));
                            }
                            got.extend(four);
                        }
                        for (row, &(d, bound)) in got.iter().enumerate() {
                            let (score, b) = codes.estimate(&one.rq, &query, row);
                            let want = match metric {
                                Metric::Cosine => 1.0 - score,
                                _ => -score,
                            };
                            let near = |a: f32, b: f32| (a - b).abs() <= 1e-4 * (1.0 + b.abs());
                            assert!(near(d, want) && near(bound, b), "{dim} {metric:?}");
                        }
                        match &first {
                            Some(f) => assert!(f == &got, "{dim} {metric:?} {}", form.name),
                            None => first = Some(got),
                        }
                    }
                }
            }
        }
    }

    /// records taken over from a base and extended are those of coding every row about the same centroid
    #[test]
    fn extended_records_are_those_of_coding_from_nothing() {
        for centered in [false, true] {
            let (dim, n, old) = (96usize, 500usize, 300usize);
            let (all, _) = codes_of(n, dim, centered);
            // the segment before the merge: the first `old` rows, about the same mean
            let mut before = Sq8 {
                codes: Rows::new(dim),
                base: all.base[..old].to_vec(),
                delta: all.delta[..old].to_vec(),
                norm: all.norm[..old].to_vec(),
                mean: all.mean.clone(),
            };
            for r in 0..old {
                before.codes.push(all.codes.row(r));
            }
            let base = OneBit::make(&before, dim, Metric::Cosine, plan(1), &|| false).unwrap();
            // every seventh row of the base is removed by the merge
            let mut removed = vec![0u64; old.div_ceil(64)];
            let stays: Vec<usize> = (0..n).filter(|&r| r >= old || r % 7 != 0).collect();
            for r in (0..old).step_by(7) {
                removed[r / 64] |= 1 << (r % 64);
            }
            let mut after = Sq8 {
                codes: Rows::new(dim),
                base: stays.iter().map(|&r| all.base[r]).collect(),
                delta: stays.iter().map(|&r| all.delta[r]).collect(),
                norm: stays.iter().map(|&r| all.norm[r]).collect(),
                mean: all.mean.clone(),
            };
            for &r in &stays {
                after.codes.push(all.codes.row(r));
            }
            let base = crate::sync::Arc::new(base);
            let kept = OneBit::make(
                &after,
                dim,
                Metric::Cosine,
                OneBitPlan {
                    threads: 2,
                    base: Some((base.clone(), removed)),
                },
                &|| false,
            )
            .unwrap();
            assert_eq!(kept.rq.centroid, base.rq.centroid);
            assert_eq!(kept.rows.rows(), stays.len());
            let mut record = vec![0u8; record_bytes(dim)];
            let (mut row, mut code) = (vec![0.0f32; dim], Vec::new());
            for i in 0..stays.len() {
                decode(&after, i, &mut row);
                kept.rq.record(&row, &mut code, &mut record);
                assert_eq!(kept.rows.row(i), record, "row {i} centered {centered}");
            }
        }
    }

    #[test]
    fn a_stopped_make_gives_nothing() {
        let (q8, _) = codes_of(100, 64, true);
        assert!(OneBit::make(&q8, 64, Metric::Cosine, plan(2), &|| true).is_none());
    }
}
