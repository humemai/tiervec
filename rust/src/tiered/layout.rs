//! The layouts of a segment and the choice between them (`Layout.java` and the AUTO rules of `TieredIndex.java`, issues #325, #394, #449).
//!
//! A segment keeps its fp32 vectors on the heap or mapped from its file, and SQ8 codes of them on the heap or none. Under
//! `vectorStorage AUTO` a tier takes one of two layouts for all its segments: fp32 on the heap (with codes when `graph.sq8` is set), or the
//! compact layout (SQ8 codes on the heap, fp32 mapped). It takes the compact one when its rows in fp32 plus one more build do not fit in the
//! memory budget, and goes back only when they fit in three quarters of it. A segment in the other layout is changed by `relayout_now`
//! without a graph build. The figures are arithmetic over the rows, the dimension and `M`, the same as Java's, so that both pick the same layout.

use super::*;
use crate::config::GraphParams;

/// the slots that the graph builder of Java allocates at a time (`GraphIndex.CHUNK`)
const CHUNK: u64 = 1024;
/// a memory budget does not shrink the automatic segment limit below this many rows (`LEAST_AUTOMATIC_ROWS`)
const LEAST_AUTOMATIC_ROWS: u64 = 100_000;
/// a memory budget does not shrink the seal threshold below this (`MIN_TAIL`)
const MIN_TAIL: usize = 64;

/// How a segment is held: SQ8 codes on the heap (`sq8`), fp32 vectors in the mapped file (`mapped`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) sq8: bool,
    pub(crate) mapped: bool,
    /// the sealed vectors are the fp16 copy: 2 * dim bytes a row (`Layout.fp16`), on the heap unless `half_mapped`
    pub(crate) fp16: bool,
    /// the fp16 copy is read from the mapped file, so it is not held: `vectorStorage MAPPED` only, never under AUTO
    pub(crate) half_mapped: bool,
    /// a sealed row holds its SQ8 codes and no vector at all, on the heap (`graph.sq8Only`, `Layout.codesOnly`): no layout is smaller, so a tier of
    /// this mode has one layout under any `vectorStorage`
    pub(crate) codes_only: bool,
    /// a build of this index holds the codes and no fp32 row (`graph.sq8Only` with no named fp32 precision, issue #784)
    pub(crate) from_codes: bool,
}

/// whether a build of a codes-only index holds no fp32 row (`packed_params`)
pub(super) fn builds_from_codes(graph: &GraphParams) -> bool {
    graph.sq8_only && packed_params(graph).is_some()
}

impl Layout {
    /// the layout that a tier under AUTO takes when its rows do not fit in fp32 on the heap. AUTO does not map the fp16 copy and codes beside it
    /// add heap, so for it this is the heap layout (`sq8` as configured): a change to it never grows the heap
    pub(crate) fn compact(sq8: bool, fp16: bool) -> Layout {
        Layout {
            sq8: sq8 || !fp16,
            mapped: true,
            fp16,
            half_mapped: false,
            codes_only: false,
            from_codes: false,
        }
    }

    pub(crate) fn on_heap(cfg: &Config) -> Layout {
        Layout {
            sq8: cfg.graph.sq8,
            mapped: false,
            fp16: cfg.graph.fp16,
            half_mapped: false,
            codes_only: cfg.graph.sq8_only,
            from_codes: builds_from_codes(&cfg.graph),
        }
    }

    fn graph_vector_bytes(&self, dim: u64) -> u64 {
        4 * dim + if self.sq8 { dim + 12 } else { 0 }
    }

    /// the heap of the full-precision vector of a sealed row (`Layout.sealedVectorBytes`): the fp16 copy keeps its half words on the heap
    /// (2 * dim, as `SealedVectors.Half`) unless it is mapped; otherwise the fp32 vector unless it is mapped
    pub(crate) fn sealed_vector_bytes(&self, dim: u64) -> u64 {
        if self.codes_only || (self.fp16 && self.half_mapped) {
            0
        } else if self.fp16 {
            2 * dim
        } else if self.mapped {
            0
        } else {
            4 * dim
        }
    }

    /// what the builder holds of the vector of a row: none of the fp32 row when it builds from the codes
    fn builder_vector_bytes(&self, dim: u64) -> u64 {
        self.graph_vector_bytes(dim) - if self.from_codes { 4 * dim } else { 0 }
    }

    /// the peak of a build per row (`Layout.buildBytesPerRow`)
    fn build_bytes_per_row(&self, dim: u64, m: u64) -> u64 {
        // the `4 * dim` that is taken off again is the fp32 row of the builder, which the sealed segment's own term stands for
        let rows = if self.from_codes { 0 } else { 4 * dim };
        2 * (self.builder_vector_bytes(dim) + 12 * m) + 200 - rows + self.sealed_vector_bytes(dim)
    }

    /// the estimate of a build of `rows` rows (`Layout.buildBytes`); no rows, no build. It counts rows only: the visited-stamp array of every
    /// build thread, the single one too (up to about 8 bytes per row each), is not in it, on both sides (see `estimate_build_bytes`)
    pub(crate) fn build_bytes(&self, rows: u64, dim: u64, m: u64) -> u64 {
        if rows == 0 {
            return 0;
        }
        rows * self.build_bytes_per_row(dim, m) + CHUNK * (self.builder_vector_bytes(dim) + 20)
    }

    /// the heap that a row of a sealed segment holds (`Layout.rowBytes`)
    pub(crate) fn row_bytes(&self, dim: u64, m: u64) -> u64 {
        self.sealed_vector_bytes(dim) + if self.sq8 { dim + 12 } else { 0 } + 12 * m + 100
    }
}

/// the permit of a change of layout of a segment of `n` rows: its image besides the original, and what the conversion makes: the codes of a
/// compact segment, or the vectors (and codes) of one that comes back to the heap. AUTO does not map the fp16 copy, so the image that a compact
/// conversion reloads (`Mapping::Fp32`) holds a new resident array of half words, `2 * dim` a row, while the old segment lives.
pub(super) fn relayout_bytes(
    image: u64,
    n: u64,
    dim: u64,
    compact: bool,
    fp16: bool,
    on_heap: Layout,
    measured: bool,
) -> u64 {
    // a measured conversion reads the new image back without its rows: the codes and their parameters, and the rest of the image (the links
    // and the ids; the rows are `4 * dim` a row of it) are held once more while the walks run
    let measuring = if compact && measured {
        n * (dim + 12) + image.saturating_sub(4 * n * dim)
    } else {
        0
    };
    image
        + measuring
        + n * if compact {
            dim + 12 + if fp16 { 2 * dim } else { 0 }
        } else {
            on_heap.graph_vector_bytes(dim)
        }
}

/// Whether a change to the compact layout (`compact`) or back would change `seg` (`inOtherLayout` of Java). A compact conversion maps the fp32
/// vectors from the file; AUTO does not map the fp16 copy and codes beside it grow the heap, so it is never converted to compact (#573): a segment
/// with fp16 goes back to the heap form (drops its codes) only when the configuration has none.
pub(super) fn in_other_layout(cfg: &Config, seg: &Segment, compact: bool) -> bool {
    // the precision that the segment records decides, not the configuration: a segment of fp32 from before is mapped when it is compact
    if !seg.info().fp16 {
        return seg.is_mapped() != compact;
    }
    // the codes beside an fp16 copy only grow the heap, so none are added; a segment that has them goes back when the configuration has none
    !compact && seg.sq8.is_some() && !cfg.graph.sq8
}

/// `wantsCompact`: whether a tier of `rows` rows takes the compact layout in `room` bytes. `compact_now` is a tier that has a compact segment
/// already: it goes back to fp32 only when the rows fit in three quarters of the half.
#[cfg(test)]
pub(crate) fn wants_compact(
    cfg: &Config,
    dim: usize,
    rows: u64,
    room: u64,
    compact_now: bool,
) -> bool {
    wants_compact_stored(cfg, dim, [rows, 0, 0], room, compact_now)
}

/// `wants_compact` for a directory that is opened: `rows` is `[rows priced by the configuration (the tail), segment rows stored as fp32 (`VEC`),
/// segment rows stored as the fp16 copy (`VEC16`)]`. A segment keeps the precision of its file whatever the configuration says (an fp32
/// segment loads at 4 bytes a row element, an fp16 one at 2), so each is priced by its own.
pub(crate) fn wants_compact_stored(
    cfg: &Config,
    dim: usize,
    rows: [u64; 3],
    room: u64,
    compact_now: bool,
) -> bool {
    let part = match cfg.max_segment_rows {
        0 => LEAST_AUTOMATIC_ROWS,
        r => u64::from(r).min(LEAST_AUTOMATIC_ROWS),
    };
    let half = room / 2;
    let (dim, m) = (dim as u64, u64::from(cfg.graph.m));
    let on = Layout::on_heap(cfg);
    let at = |fp16| Layout { fp16, ..on };
    // compact must retain less vector heap than the heap layout, else it only costs a rewrite; under fp16 the rows that record fp32 can still be mapped
    let g = &cfg.graph;
    let mut relieves = Layout::compact(g.sq8, g.fp16).row_bytes(dim, m) < on.row_bytes(dim, m);
    if !relieves && g.fp16 && rows[1] > 0 {
        relieves = Layout::compact(g.sq8, false).row_bytes(dim, m) < at(false).row_bytes(dim, m);
    }
    if !relieves {
        return false;
    }
    let total: u64 = rows.iter().sum();
    // the rows, and room for one more build of at most `part` rows with the free heap that G1 wants above it, 7/4 of the estimate
    // (`Layout.tierBytes`)
    let held = rows[0] * on.row_bytes(dim, m)
        + rows[1] * at(false).row_bytes(dim, m)
        + rows[2] * at(true).row_bytes(dim, m);
    held + on.build_bytes(total.min(part), dim, m) / 4 * 7
        > if compact_now { half / 4 * 3 } else { half }
}

impl TieredIndex {
    /// whether the settings leave the layout to the tier (`vectorStorage AUTO`)
    pub(crate) fn automatic(cfg: &Config) -> bool {
        cfg.vector_storage == VectorStorage::Auto && !cfg.graph.sq8_only // codes-only rows have one layout
    }

    /// whether a merge or a rebuild is checked against the memory room: every index under AUTO, the codes-only mode too. That mode has one layout and
    /// so no choice to make, but it holds the same rows and the same fp32 input, and the budget refusal is not a choice of layout (`budgeted` of Java)
    pub(crate) fn budgeted(cfg: &Config) -> bool {
        cfg.vector_storage == VectorStorage::Auto
    }

    /// under the write lock: the rows of the tier, tails included (`rowsOf`), as `[tail rows, segment rows stored as fp32, segment rows stored
    /// as the fp16 copy]`: a segment is priced by the precision of its file (#573)
    fn rows_of(w: &Writer) -> [u64; 3] {
        let mut rows = [
            (w.tail.live() + w.frozen.as_ref().map_or(0, TailWriter::live)) as u64,
            0,
            0,
        ];
        for p in w.segs.iter() {
            rows[1 + usize::from(p.segment.info().fp16)] += p.rows() as u64;
        }
        rows
    }

    /// under the write lock: the layout of a build that starts now (`layout()`). Without a directory nothing can be mapped.
    pub(super) fn layout_of(&self, w: &Writer) -> Layout {
        let cfg = &w.cfg;
        if !Self::automatic(cfg) {
            let mapped =
                cfg.vector_storage == VectorStorage::Mapped && w.spills() && !cfg.graph.sq8_only;
            return Layout {
                sq8: cfg.graph.sq8,
                mapped,
                fp16: cfg.graph.fp16,
                half_mapped: mapped,
                codes_only: cfg.graph.sq8_only,
                from_codes: builds_from_codes(&cfg.graph),
            };
        }
        if !w.spills() {
            return Layout::on_heap(cfg);
        }
        let mapped_now = w
            .segs
            .iter()
            .any(|p| in_other_layout(cfg, &p.segment, false));
        if wants_compact_stored(
            cfg,
            self.dim,
            Self::rows_of(w),
            self.memory_room(),
            mapped_now,
        ) {
            Layout::compact(cfg.graph.sq8, cfg.graph.fp16)
        } else {
            Layout::on_heap(cfg)
        }
    }

    /// The layout that a build would take now: `Heap`-like (`mapped` false) or compact under AUTO, or what `vectorStorage` says.
    pub fn is_compact(&self) -> bool {
        let w = lock(&self.write);
        let how = self.layout_of(&w);
        how.mapped // the compact layout of an fp16 tier has no codes of its own, so the mapping is what tells
    }

    /// `smallestBytes`: the heap that the rows need in the smallest layout there is (compact, or fp32 on the heap without a directory), and one
    /// build of at most `part` rows beside them; the tail holds each vector once
    pub(super) fn smallest_bytes(&self, w: &Writer, part: u64, whole: bool) -> u64 {
        let tails = (w.tail.live() + w.frozen.as_ref().map_or(0, TailWriter::live)) as u64;
        let segs: u64 = w.segs.iter().map(|p| p.rows() as u64).sum();
        self.smallest_bytes_of(w, segs, tails, part, whole)
    }

    /// `smallest_bytes` for `segs` rows in segments and `tails` rows in a tail, which are not those of `w` when a rebuild sizes its
    /// replacement; `w` gives the settings and whether the tier may map
    pub(super) fn smallest_bytes_of(
        &self,
        w: &Writer,
        segs: u64,
        tails: u64,
        part: u64,
        whole: bool,
    ) -> u64 {
        let small = if w.spills() {
            Layout {
                from_codes: builds_from_codes(&w.cfg.graph),
                ..Layout::compact(w.cfg.graph.sq8, w.cfg.graph.fp16)
            }
        } else {
            Layout::on_heap(&w.cfg)
        };
        let (dim, m) = (self.dim as u64, u64::from(w.cfg.graph.m));
        let cap = self.row_cap(&w.cfg, small) as u64;
        segs * small.row_bytes(dim, m)
            + tails * Self::tail_row_bytes(&w.cfg, self.dim, self.metric)
            + small.build_bytes(if whole { part } else { part.min(cap) }, dim, m)
    }

    /// Changes the layout of one segment without a graph build (`relayout` of Java): under `vectorStorage AUTO`, the smallest segment that is
    /// not in the layout of the tier gets it. A segment that turns compact gets the codes that it lacks and a file written now, which is
    /// mapped; one that comes back to the heap is read from its file. The rows that are hidden go with it, and a search that runs keeps the old
    /// one. True when a segment was changed.
    pub fn relayout_now(&self) -> Result<bool, Error> {
        let turn = self.lock_work();
        Ok(self.relayout_locked(turn)?.unwrap_or(false))
    }

    /// `relayout_now` with the work lock held by the caller
    /// `None`: the wait of an inline caller was over once the write lock was held, and nothing started.
    pub(super) fn relayout_locked(&self, _turn: Turn<'_>) -> Result<Option<bool>, Error> {
        let (part, compact, spill, cfg, _permit) = {
            let w = lock(&self.write);
            self.check_open()?;
            if self.inline_stop_with(&w.cfg) {
                return Ok(None);
            }
            if !Self::automatic(&w.cfg) {
                return Ok(Some(false));
            }
            let Some(persist) = w.persist.as_ref().filter(|_| w.spills()) else {
                return Ok(Some(false)); // nothing is mapped without a directory, and nothing can be
            };
            let compact = self.layout_of(&w).mapped;
            let next = w
                .segs
                .iter()
                .filter(|p| in_other_layout(&w.cfg, &p.segment, compact))
                .min_by_key(|p| p.rows())
                .cloned();
            let Some(part) = next else {
                return Ok(Some(false));
            };
            // the new codes of a compact segment, or the vectors (and codes) of one that comes back to the heap: a change of layout builds no
            // graph, and asks the host for a MERGE permit with their bytes
            let n = part.rows() as u64;
            // the image of the segment is built beside the original, which stays live until the swap, so the estimate holds its whole length
            // besides the new codes (or the vectors) that the conversion makes
            let bytes = relayout_bytes(
                part.segment.held_image_len(),
                n,
                self.dim as u64,
                compact,
                part.segment.info().fp16,
                Layout::on_heap(&w.cfg),
                compact && crate::effort::relayout_measured(&part.segment, w.cfg.graph.rabitq_bits),
            );
            let Some(permit) = self.env.acquire_build(BuildKind::Merge, bytes) else {
                return Ok(Some(false)); // the host refuses for now: the next round asks again
            };
            (part, compact, persist.spill(), w.cfg.clone(), permit)
        };
        // off the lock: the new segment from the graph that exists
        let seg = &part.segment;
        // the new image copies the vectors under a checksum of its own: a damaged vector found here is refused, not copied (issue #716)
        seg.verify_vectors()?;
        let (new, file) = if compact {
            let computed;
            let codes = match &seg.sq8 {
                Some(q) => q,
                None => {
                    computed = seg.quantized(cfg.graph.sq8_centered);
                    &computed
                }
            };
            // codes that the file lacked: the segment walks on them from now, so its effort is measured on the image (`effort.rs`)
            let bytes = crate::effort::measure_relayout(
                seg.to_image_with(Some(codes), true),
                seg,
                cfg.graph.rabitq_bits,
                self.order,
                cfg.build_threads as usize,
            );
            self.spill_image(&spill, &bytes, Mapping::Fp32)?
        } else {
            let computed;
            let codes = if cfg.graph.sq8 {
                match &seg.sq8 {
                    Some(q) => Some(q),
                    None => {
                        computed = seg.quantized(cfg.graph.sq8_centered);
                        Some(&computed)
                    }
                }
            } else {
                None
            };
            let bytes = seg.to_image_with(codes, codes.is_some());
            let heap = Segment::from_image(bytes, Path::new("<relayout>"), self.order)?;
            (heap, None)
        };
        let moved = SealedPart::fresh(new, file);
        if !compact && part.file_id() >= 0 && !part.pending_in(&spill.0) {
            moved.set_file_id(part.file_id()); // the file that a manifest names still holds this segment
        }
        // under the write lock: the swap, with the rows that are hidden by now
        let mut w = lock(&self.write);
        self.check_open()?;
        for (row, mark) in part.hidden_marks() {
            moved.hide_id(part.segment.ids[row], mark);
        }
        let moved = Arc::new(moved);
        let segs: Vec<Arc<SealedPart>> = w
            .segs
            .iter()
            .map(|p| {
                if Arc::ptr_eq(p, &part) {
                    moved.clone()
                } else {
                    p.clone()
                }
            })
            .collect();
        w.segs = Arc::new(segs);
        self.publish(&w);
        Ok(Some(true))
    }

    /// `automaticRowCap`: the largest number of rows whose build estimate is at most four sevenths (1 / 1.75) of what `held` leaves of `budget`,
    /// or at most an eighth of the budget when that is more; at least `LEAST_AUTOMATIC_ROWS`, and never more than a segment can hold
    pub(super) fn automatic_row_cap(
        &self,
        budget: u64,
        held: u64,
        how: Layout,
        cfg: &Config,
    ) -> usize {
        let (dim, m) = (self.dim as u64, u64::from(cfg.graph.m));
        let for_build = (budget / 8).max(budget.saturating_sub(held) / 7 * 4);
        let rows = for_build.saturating_sub(CHUNK * (how.graph_vector_bytes(dim) + 20))
            / how.build_bytes_per_row(dim, m);
        rows.max(LEAST_AUTOMATIC_ROWS)
            .min(self.most_rows(cfg) as u64) as usize
    }

    /// The most rows of a segment that a build which starts now may have: `max_segment_rows`, or under no setting the automatic limit of the
    /// memory budget (`segmentRowCap()` of Java, "Segment size" in `docs/DESIGN.md`).
    pub fn segment_row_cap(&self) -> usize {
        let w = lock(&self.write);
        let how = self.layout_of(&w);
        self.row_cap(&w.cfg, how)
    }

    /// what the segments and the tail rows hold, by arithmetic and without a lock (`heldBytesForLimit`): a tail row holds its vector, and the
    /// id, the version, the live bit and the id map around it, and its codes if the list has them (`tail_row_bytes`)
    pub(super) fn limit_held_by(w: &Writer, dim: usize, metric: Metric) -> u64 {
        let tails = w.tail.live() + w.frozen.as_ref().map_or(0, TailWriter::live);
        tails as u64 * Self::tail_row_bytes(&w.cfg, dim, metric)
            + w.segs.iter().map(|p| p.heap_bytes() as u64).sum::<u64>()
    }

    /// What a row of the tail holds: 4 * dim + 64 bytes, and its codes where the list keeps them (`tail::quant_of`). Every estimate of the
    /// tail uses this.
    fn tail_row_bytes(cfg: &Config, dim: usize, metric: Metric) -> u64 {
        let codes = crate::tail::code_bytes(dim, metric, crate::tail::quant_of(cfg, dim));
        4 * dim as u64 + 64 + codes as u64
    }

    /// The seal threshold in force: `tail_limit`, or less when the budget of the host is small, about an eighth of it for the tail
    /// (`effectiveTailLimit`). A tier that runs on its own keeps `tail_limit`.
    pub fn effective_tail_limit(&self) -> usize {
        self.tail_limit_of(self.fixed.tail_limit as usize)
    }

    /// `effective_tail_limit` for a `tail_limit` the caller has read (it takes no lock: a caller that holds the write lock can use it)
    pub(super) fn tail_limit_of(&self, limit: usize) -> usize {
        if !self.hosted {
            return limit;
        }
        let budget = self.memory_budget();
        if budget == u64::MAX {
            return limit;
        }
        let per_row = Self::tail_row_bytes(&self.fixed, self.dim, self.metric);
        let by_budget = (budget / 8 / per_row).min(limit as u64) as usize;
        by_budget.max(MIN_TAIL.min(limit))
    }

    /// the graph parameters of a build in `how`
    pub(crate) fn graph_of(cfg: &Config, how: Layout) -> GraphParams {
        GraphParams {
            sq8: how.sq8,
            ..cfg.graph
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_of(m: u32, sq8: bool, max_rows: u32) -> Config {
        let mut c = Config::defaults();
        c.graph.m = m;
        c.graph.sq8 = sq8;
        c.max_segment_rows = max_rows;
        c
    }

    /// the compact layout never retains more vector heap than the heap layout, and fp32 rows under fp16 are priced at 4 bytes an element (#573)
    #[test]
    fn compact_never_grows_the_heap_and_rows_are_priced_by_their_file() {
        for (sq8, fp16) in [(false, false), (false, true), (true, false), (true, true)] {
            for dim in [16u64, 128, 768, 1536] {
                let heap = Layout {
                    sq8,
                    mapped: false,
                    fp16,
                    half_mapped: false,
                    codes_only: false,
                    from_codes: false,
                };
                assert!(
                    Layout::compact(sq8, fp16).row_bytes(dim, 16) <= heap.row_bytes(dim, 16),
                    "sq8={sq8} fp16={fp16} dim={dim}"
                );
            }
        }
        let mut half = cfg_of(16, false, 0);
        half.graph.fp16 = true;
        let (dim, rows) = (768usize, 1_000_000u64);
        // an fp16 tier has nothing to relieve whatever the room; fp32 still goes compact
        assert!(!wants_compact(&half, dim, 10 * rows, 1 << 30, false));
        assert!(wants_compact(
            &cfg_of(16, false, 0),
            dim,
            10 * rows,
            1 << 30,
            false
        ));
        // fp32 rows under fp16 are priced wider: a room on the line at 2 bytes is over it with them
        let need = Layout::on_heap(&half).row_bytes(dim as u64, 16) * rows
            + Layout::on_heap(&half).build_bytes(100_000, dim as u64, 16) / 4 * 7;
        assert!(!wants_compact_stored(
            &half,
            dim,
            [rows, 0, 0],
            2 * need,
            false
        ));
        assert!(wants_compact_stored(
            &half,
            dim,
            [0, rows, 0],
            2 * need,
            false
        ));
    }

    #[test]
    fn the_fp16_copy_keeps_its_half_words_on_the_heap() {
        let (dim, m) = (768u64, 16u64);
        let at = |sq8, mapped, fp16| Layout {
            sq8,
            mapped,
            fp16,
            half_mapped: false,
            codes_only: false,
            from_codes: false,
        };
        let (heap, mapped) = (at(false, false, false), at(false, true, false));
        let (heap16, mapped16) = (at(false, false, true), at(false, true, true));
        let fp32_row = 2 * (4 * dim + 12 * m) + 200;
        assert_eq!(heap.build_bytes_per_row(dim, m), fp32_row);
        assert_eq!(mapped.build_bytes_per_row(dim, m), fp32_row - 4 * dim);
        // the sealed segment holds 2 * dim bytes a row (as `Layout.sealedVectorBytes` of Java) when only fp32 is mapped, as under AUTO
        assert_eq!(heap16.build_bytes_per_row(dim, m), fp32_row - 2 * dim);
        assert_eq!(mapped16.build_bytes_per_row(dim, m), fp32_row - 2 * dim);
        assert_eq!(mapped.build_bytes(100_000, dim, m), 368_766_208);
        assert_eq!(
            mapped16.build_bytes(100_000, dim, m),
            368_766_208 + 100_000 * 2 * dim
        );
        assert_eq!(heap.row_bytes(dim, m), 4 * dim + 12 * m + 100);
        assert_eq!(mapped.row_bytes(dim, m), 12 * m + 100);
        assert_eq!(heap16.row_bytes(dim, m), 2 * dim + 12 * m + 100);
        assert_eq!(mapped16.row_bytes(dim, m), 2 * dim + 12 * m + 100);
        // `vectorStorage MAPPED` maps the copy: the row then holds no vector, as with a mapped fp32
        let half_mapped = Layout {
            half_mapped: true,
            ..mapped16
        };
        assert_eq!(half_mapped.row_bytes(dim, m), mapped.row_bytes(dim, m));
        assert_eq!(
            half_mapped.build_bytes(100_000, dim, m),
            mapped.build_bytes(100_000, dim, m)
        );
    }

    /// a relayout that measures the segment (issue #746) reads the new image back without its rows: the codes and their parameters, and the
    /// links and ids of the image, are held once more; a relayout that does not measure, or one back to the heap, is not charged for it
    #[test]
    fn a_measured_relayout_is_charged_the_codes_and_links_that_it_reads_back() {
        let (n, dim) = (500_000u64, 768u64);
        let image = n * 4 * dim + 40_000_000; // the rows, and 40 MB of links and ids
        let heap = Layout::compact(false, false);
        let plain = relayout_bytes(image, n, dim, true, false, heap, false);
        let measured = relayout_bytes(image, n, dim, true, false, heap, true);
        assert_eq!(measured - plain, n * (dim + 12) + 40_000_000);
        // the rows of the image are not charged a second time
        assert!(measured - plain < n * 4 * dim);
        assert_eq!(
            relayout_bytes(image, n, dim, false, false, heap, true),
            relayout_bytes(image, n, dim, false, false, heap, false)
        );
    }

    #[test]
    fn a_compact_relayout_of_the_fp16_copy_is_charged_its_new_half_array() {
        let (image, n, dim) = (1_000_000u64, 500u64, 768u64);
        let heap = Layout::compact(false, false);
        // fp32: mapped on reload, no new array; fp16: not mapped by AUTO, so 2 * dim a row more
        let fp32 = relayout_bytes(image, n, dim, true, false, heap, false);
        let fp16 = relayout_bytes(image, n, dim, true, true, heap, false);
        assert_eq!(fp32, image + n * (dim + 12));
        assert_eq!(fp16, fp32 + n * 2 * dim);
        // back to the heap is unchanged by the copy
        assert_eq!(
            relayout_bytes(image, n, dim, false, true, heap, false),
            relayout_bytes(image, n, dim, false, false, heap, false)
        );
    }
}
