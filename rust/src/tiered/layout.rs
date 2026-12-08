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

/// How a segment is held: SQ8 codes on the heap (`sq8`), fp32 vectors in the mapped file (`mapped`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) sq8: bool,
    pub(crate) mapped: bool,
}

impl Layout {
    /// the layout that a tier under AUTO takes when its rows do not fit in fp32 on the heap
    pub(crate) const COMPACT: Layout = Layout {
        sq8: true,
        mapped: true,
    };

    pub(crate) fn on_heap(cfg: &Config) -> Layout {
        Layout {
            sq8: cfg.graph.sq8,
            mapped: false,
        }
    }

    fn graph_vector_bytes(&self, dim: u64) -> u64 {
        4 * dim + if self.sq8 { dim + 12 } else { 0 }
    }

    /// the peak of a build per row (`Layout.buildBytesPerRow`)
    fn build_bytes_per_row(&self, dim: u64, m: u64) -> u64 {
        2 * (self.graph_vector_bytes(dim) + 12 * m) + 200 - if self.mapped { 4 * dim } else { 0 }
    }

    /// the estimate of a build of `rows` rows (`Layout.buildBytes`); no rows, no build
    pub(crate) fn build_bytes(&self, rows: u64, dim: u64, m: u64) -> u64 {
        if rows == 0 {
            return 0;
        }
        rows * self.build_bytes_per_row(dim, m) + CHUNK * (self.graph_vector_bytes(dim) + 20)
    }

    /// the heap that a row of a sealed segment holds (`Layout.rowBytes`)
    pub(crate) fn row_bytes(&self, dim: u64, m: u64) -> u64 {
        (if self.mapped { 0 } else { 4 * dim }) + if self.sq8 { dim + 12 } else { 0 } + 12 * m + 100
    }

    /// what a tier of `rows` rows needs to stay in this layout: the rows, and room for one more build of at most `part` rows with the free
    /// heap that G1 wants above it, 7/4 of the estimate (`Layout.tierBytes`)
    fn tier_bytes(&self, rows: u64, part: u64, dim: u64, m: u64) -> u64 {
        rows * self.row_bytes(dim, m) + self.build_bytes(rows.min(part), dim, m) / 4 * 7
    }
}

/// `wantsCompact`: whether a tier of `rows` rows takes the compact layout in `room` bytes. `compact_now` is a tier that has a compact segment
/// already: it goes back to fp32 only when the rows fit in three quarters of the half.
pub(crate) fn wants_compact(
    cfg: &Config,
    dim: usize,
    rows: u64,
    room: u64,
    compact_now: bool,
) -> bool {
    let part = match cfg.max_segment_rows {
        0 => LEAST_AUTOMATIC_ROWS,
        r => u64::from(r).min(LEAST_AUTOMATIC_ROWS),
    };
    let half = room / 2;
    Layout::on_heap(cfg).tier_bytes(rows, part, dim as u64, u64::from(cfg.graph.m))
        > if compact_now { half / 4 * 3 } else { half }
}

impl TieredIndex {
    /// whether the settings leave the layout to the tier (`vectorStorage AUTO`)
    pub(crate) fn automatic(cfg: &Config) -> bool {
        cfg.vector_storage == VectorStorage::Auto
    }

    /// under the write lock: the rows of the tier, tails included (`rowsOf`)
    fn rows_of(w: &Writer) -> u64 {
        let tails = w.tail.live() + w.frozen.as_ref().map_or(0, TailWriter::live);
        (tails + w.segs.iter().map(|p| p.rows()).sum::<usize>()) as u64
    }

    /// under the write lock: the layout of a build that starts now (`layout()`). Without a directory nothing can be mapped.
    pub(super) fn layout_of(&self, w: &Writer) -> Layout {
        let cfg = &w.cfg;
        if !Self::automatic(cfg) {
            return Layout {
                sq8: cfg.graph.sq8,
                mapped: cfg.vector_storage == VectorStorage::Mapped && w.persist.is_some(),
            };
        }
        if w.persist.is_none() {
            return Layout::on_heap(cfg);
        }
        let mapped_now = w.segs.iter().any(|p| p.segment.is_mapped());
        if wants_compact(
            cfg,
            self.dim,
            Self::rows_of(w),
            self.memory_budget(),
            mapped_now,
        ) {
            Layout::COMPACT
        } else {
            Layout::on_heap(cfg)
        }
    }

    /// The layout that a build would take now: `Heap`-like (`mapped` false) or compact under AUTO, or what `vectorStorage` says.
    pub fn is_compact(&self) -> bool {
        let w = lock(&self.write);
        let how = self.layout_of(&w);
        how.sq8 && how.mapped
    }

    /// `smallestBytes`: the heap that the rows need in the smallest layout there is (compact, or fp32 on the heap without a directory), and one
    /// build of at most `part` rows beside them; the tail holds each vector once
    pub(super) fn smallest_bytes(&self, w: &Writer, part: u64, whole: bool) -> u64 {
        let small = if w.persist.is_some() {
            Layout::COMPACT
        } else {
            Layout::on_heap(&w.cfg)
        };
        let (dim, m) = (self.dim as u64, u64::from(w.cfg.graph.m));
        let tails = (w.tail.live() + w.frozen.as_ref().map_or(0, TailWriter::live)) as u64;
        let segs: u64 = w.segs.iter().map(|p| p.rows() as u64).sum();
        let cap = self.row_cap(&w.cfg) as u64;
        segs * small.row_bytes(dim, m)
            + tails * (4 * dim + 64)
            + small.build_bytes(if whole { part } else { part.min(cap) }, dim, m)
    }

    /// Changes the layout of one segment without a graph build (`relayout` of Java): under `vectorStorage AUTO`, the smallest segment that is
    /// not in the layout of the tier gets it. A segment that turns compact gets the codes that it lacks and a file written now, which is
    /// mapped; one that comes back to the heap is read from its file. The rows that are hidden go with it, and a search that runs keeps the old
    /// one. True when a segment was changed.
    pub fn relayout_now(&self) -> Result<bool, Error> {
        let _turn = lock(&self.work);
        let (part, compact, spill, cfg) = {
            let w = lock(&self.write);
            self.check_open()?;
            if !Self::automatic(&w.cfg) {
                return Ok(false);
            }
            let Some(persist) = w.persist.as_ref() else {
                return Ok(false); // nothing is mapped without a directory, and nothing can be
            };
            let compact = self.layout_of(&w).mapped;
            let next = w
                .segs
                .iter()
                .filter(|p| p.segment.is_mapped() != compact)
                .min_by_key(|p| p.rows())
                .cloned();
            let Some(part) = next else {
                return Ok(false);
            };
            (part, compact, persist.spill(), w.cfg.clone())
        };
        // off the lock: the new segment from the graph that exists
        let seg = &part.segment;
        let (new, file) = if compact {
            let computed;
            let codes = match &seg.sq8 {
                Some(q) => q,
                None => {
                    computed = seg.quantized();
                    &computed
                }
            };
            let bytes = seg.to_image_with(Some(codes), true);
            self.spill_image(&spill, &bytes)?
        } else {
            let computed;
            let codes = if cfg.graph.sq8 {
                match &seg.sq8 {
                    Some(q) => Some(q),
                    None => {
                        computed = seg.quantized();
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
        Ok(true)
    }

    /// the graph parameters of a build in `how`
    pub(crate) fn graph_of(cfg: &Config, how: Layout) -> GraphParams {
        GraphParams {
            sq8: how.sq8,
            ..cfg.graph
        }
    }
}
