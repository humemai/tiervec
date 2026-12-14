//! Where a segment without fp32 vectors reads them (issue #577, store-once): the host's own column.

/// The full-precision vectors that a host keeps outside the index. A segment whose image has no `VEC` and no `VEC16` (docs/SEGMENT-FORMAT.md,
/// "External vectors") walks on its SQ8 codes and asks this for the rows that it rescores: the host column is then the only fp32 copy.
///
/// `row` copies the vector of `id` into `out` (`out.len()` is the dimension) and returns true, or returns false when the host has no vector
/// for the id (the row was deleted, or its vector is not readable). The vector is the host's own, as it stands in the search's snapshot: a
/// cosine index normalizes it after the read, so the host stores the raw one. The copy is owned, not a slice of the host's page, so the
/// source may reuse its buffers and read through a cursor. A candidate for which this returns false is left out of the answer.
pub trait VectorSource {
    fn row(&self, id: i64, out: &mut [f32]) -> bool;
}
