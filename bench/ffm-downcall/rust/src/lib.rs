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

#[unsafe(no_mangle)]
pub extern "C" fn ffm_empty() -> c_int {
    0
}

/// Scores `n` vectors of `dim` floats against `q` by dot product and writes the best `min(k, n)` (id = index in the batch), best first.
///
/// # Safety
/// `q` has `dim` floats, `vecs` has `n * dim` floats, `out_ids` and `out_scores` have room for `k` entries.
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
