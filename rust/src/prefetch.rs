//! Cache prefetch for the graph walk (issue #607, item 1): the walk asks for the rows of the unvisited neighbors of a candidate before it
//! scores the first of them, so that the loads of the rows overlap instead of following one another. It is a hint to the CPU: it reads no
//! byte, changes no value and faults on no address, so a search returns the same answer with it and without it. Only x86-64 has it here
//! (`_mm_prefetch`, in the baseline); elsewhere every function is empty.

/// the size of a cache line in bytes
const LINE: usize = 64;

/// the most lines of one row that are asked for: a row of fp32 at 1,536 dimensions is 96 lines (the walk asks for four rows at a time, so a group is
/// at most 384 lines, 24 KiB, which a core's L1d takes)
const MAX_LINES: usize = 96;

/// asks for the cache lines of `len` elements of `data` from element `start` on (at most `MAX_LINES` lines); an address outside the slice
/// is harmless, the hint never faults
#[inline(always)]
pub(crate) fn range<T>(data: &[T], start: usize, len: usize) {
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
        let bytes = len.saturating_mul(size_of::<T>());
        let first = data.as_ptr().wrapping_add(start).cast::<i8>();
        // the lines from the one of the first byte to the one of the last: a row that does not start on a line reaches into one more
        // than its bytes alone would fill
        let lines = (first.addr() % LINE + bytes)
            .div_ceil(LINE)
            .clamp(1, MAX_LINES);
        for l in 0..lines {
            // SAFETY: a prefetch is a hint, it reads no byte and faults on no address; sse is part of the x86-64 baseline
            unsafe { _mm_prefetch::<_MM_HINT_T0>(first.wrapping_add(l * LINE)) };
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (data, start, len, LINE, MAX_LINES);
    }
}
