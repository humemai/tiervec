//! Shim library of the FFM downcall measurement (issue #649). It holds two stand-ins that the C interface of tiervec does not have yet:
//! `ffm_empty` (a call that does nothing, for the cost of the boundary alone) and `ffm_rerank` (the rerank batch: one query and `n` vectors
//! in one buffer, the best `k` out). The rerank is a plain scalar dot product and a partial selection, not the tiervec kernels: it sizes the
//! boundary for a batch of the planned shape, and its own time is only a placeholder for the real kernel.

use std::os::raw::c_int;

/// The generator that the Java harness repeats: splitmix64 of `seed + i`, mapped to a float in [-1, 1).
pub fn gen_floats(seed: u64, out: &mut [f32]) {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for x in out.iter_mut() {
        s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = s;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        *x = ((z >> 40) as f32) / 8_388_608.0 - 1.0;
    }
}

/// The return code of `ffm_rerank` for arguments the kernel cannot score correctly.
pub const FFM_BAD_ARGS: c_int = -1;

#[unsafe(no_mangle)]
pub extern "C" fn ffm_empty() -> c_int {
    0
}

/// Scores `n` vectors of `dim` floats against `q` by dot product and writes the best `min(k, n)` (id = index in the batch), best first.
///
/// # Safety
/// `q` has `dim` floats, `vecs` has `n * dim` floats, `out_ids` and `out_scores` have room for `k` entries.
///
/// Returns `FFM_BAD_ARGS` (-1) without touching any buffer when `dim` is 0 or not a multiple of 8 (the kernel works in blocks of 8 and would drop the
/// tail coordinates, so the scores would be wrong) or when `k` is 0 (the selection would index an empty list). The check is outside the measured loop.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ffm_rerank(
    q: *const f32,
    dim: usize,
    vecs: *const f32,
    n: usize,
    k: usize,
    out_ids: *mut i64,
    out_scores: *mut f32,
) -> c_int {
    if dim == 0 || !dim.is_multiple_of(8) || k == 0 {
        return FFM_BAD_ARGS;
    }
    // SAFETY: as documented
    let (q, v, ids, sc) = unsafe {
        (
            std::slice::from_raw_parts(q, dim),
            std::slice::from_raw_parts(vecs, n * dim),
            std::slice::from_raw_parts_mut(out_ids, k),
            std::slice::from_raw_parts_mut(out_scores, k),
        )
    };
    rerank(q, v, dim, ids, sc)
}

#[allow(clippy::chunks_exact_to_as_chunks)] // the code that was measured; the rewrite is not worth a second run
pub fn rerank(q: &[f32], v: &[f32], dim: usize, ids: &mut [i64], sc: &mut [f32]) -> c_int {
    let k = ids.len();
    let mut top: Vec<(f32, i64)> = Vec::with_capacity(k + 1);
    for (i, row) in v.chunks_exact(dim).enumerate() {
        let mut acc = [0f32; 8];
        for (a, b) in row.chunks_exact(8).zip(q.chunks_exact(8)) {
            for l in 0..8 {
                acc[l] += a[l] * b[l];
            }
        }
        let s: f32 = acc.iter().sum();
        if top.len() < k || s > top[top.len() - 1].0 {
            let at = top.partition_point(|t| t.0 >= s);
            top.insert(at, (s, i as i64));
            top.truncate(k);
        }
    }
    for (j, t) in top.iter().enumerate() {
        ids[j] = t.1;
        sc[j] = t.0;
    }
    top.len() as c_int
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(dim: usize, n: usize, k: usize) -> (c_int, Vec<i64>, Vec<f32>, Vec<f32>, Vec<f32>) {
        let mut q = vec![0f32; dim];
        let mut v = vec![0f32; n * dim];
        gen_floats(1, &mut q);
        gen_floats(2, &mut v);
        let mut ids = vec![-7i64; k.max(1)];
        let mut sc = vec![-7f32; k.max(1)];
        // SAFETY: the buffers have the documented sizes (k.max(1) entries out)
        let rc = unsafe {
            ffm_rerank(
                q.as_ptr(),
                dim,
                v.as_ptr(),
                n,
                k,
                ids.as_mut_ptr(),
                sc.as_mut_ptr(),
            )
        };
        (rc, ids, sc, q, v)
    }

    #[test]
    fn dim_not_a_multiple_of_8_is_refused_and_writes_nothing() {
        for dim in [1, 7, 9, 12, 100, 770] {
            let (rc, ids, sc, _, _) = call(dim, 20, 5);
            assert_eq!(rc, FFM_BAD_ARGS, "dim {dim}");
            assert!(
                ids.iter().all(|&i| i == -7) && sc.iter().all(|&s| s == -7.0),
                "dim {dim} wrote output"
            );
        }
    }

    #[test]
    fn dim_zero_is_refused() {
        assert_eq!(call(0, 4, 2).0, FFM_BAD_ARGS);
    }

    #[test]
    fn k_zero_is_refused_instead_of_panicking() {
        let (rc, ids, ..) = call(16, 10, 0);
        assert_eq!(rc, FFM_BAD_ARGS);
        assert_eq!(ids[0], -7);
    }

    #[test]
    fn multiples_of_8_still_score_exactly() {
        for dim in [8, 16, 768] {
            let (rc, ids, sc, q, v) = call(dim, 30, 5);
            assert_eq!(rc, 5);
            let mut want: Vec<(f32, i64)> = v
                .chunks_exact(dim)
                .enumerate()
                .map(|(i, r)| (r.iter().zip(&q).map(|(a, b)| a * b).sum::<f32>(), i as i64))
                .collect();
            want.sort_by(|a, b| b.0.total_cmp(&a.0));
            for j in 0..5 {
                assert_eq!(ids[j], want[j].1, "dim {dim} rank {j}");
                assert!((sc[j] - want[j].0).abs() < 1e-4, "dim {dim} rank {j}");
            }
        }
    }
}
