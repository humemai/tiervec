//! Which segments have the 1-bit records that their walk runs on (`rabitq/records.rs`, issue #803), and when they are made and dropped.
//!
//! A segment that a seal, a merge or a rebuild builds gets them before it is published. A segment that was read from a file has none until a
//! maintenance step makes them (`maintain_step`, which the merge worker and a host's tasks run), and no search makes them. They are the
//! first thing left out when memory is tight: they are made only where the budget has room for them and one more build, and a build that
//! would be refused with them drops them. Without them a segment walks on its 8-bit codes.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::*;
use crate::rabitq::records::{OneBit, OneBitPlan, record_bytes};

/// A smaller segment keeps the walk on its 8-bit codes, which then lie in the cache and cost little (issue #803; measured in
/// `docs/DESIGN.md`, "Walk on 1-bit records").
pub(crate) const MIN_ROWS: usize = if cfg!(test) { 2_000 } else { 10_000 };
/// Below this dimension a 1-bit code orders the rows too poorly: the segment keeps the walk on its 8-bit codes.
pub(crate) const MIN_DIM: usize = 512;

impl TieredIndex {
    /// whether a segment of `rows` rows that `graph` describes should have records, memory aside
    fn one_bit_wanted(&self, on: bool, graph: &GraphParams, rows: usize) -> bool {
        on && graph.sq8_only && rows >= MIN_ROWS && self.dim >= MIN_DIM
    }

    /// the bytes of the records of a build of `rows` rows, for `estimate_build_bytes`
    pub(super) fn one_bit_estimate(&self, cfg: &Config, rows: usize) -> u64 {
        if self.one_bit_wanted(cfg.one_bit_walk, &cfg.graph, rows) {
            (rows * record_bytes(self.dim)) as u64
        } else {
            0
        }
    }

    /// whether the memory room takes the records of `rows` more rows, with room left for one more build (as `layout::wants_compact`)
    fn one_bit_fits(&self, rows: usize) -> bool {
        let room = self.memory_room();
        if room == u64::MAX {
            return true;
        }
        let (dim, m) = (self.dim as u64, u64::from(self.fixed.graph.m));
        let next = layout::Layout::on_heap(&self.fixed).build_bytes(
            (rows as u64).min(layout::LEAST_AUTOMATIC_ROWS),
            dim,
            m,
        );
        let need = (rows * record_bytes(self.dim)) as u64 + next / 4 * 7;
        self.limit_held.load(Ordering::Acquire).saturating_add(need) <= room
    }

    /// the bytes that a build of `rows` rows asks the host for on top of the rest: those of its records, where it will make them
    pub(super) fn one_bit_extra(&self, cfg: &Config, rows: usize) -> u64 {
        if self.one_bit_fits(rows) {
            self.one_bit_estimate(cfg, rows)
        } else {
            0
        }
    }

    /// what the build of a segment is asked to do about its records
    pub(super) fn one_bit_plan(
        &self,
        graph: &GraphParams,
        rows: usize,
        threads: usize,
        base: Option<(Arc<OneBit>, Vec<u64>)>,
    ) -> Option<OneBitPlan> {
        (self.one_bit_wanted(self.fixed.one_bit_walk, graph, rows) && self.one_bit_fits(rows))
            .then_some(OneBitPlan { threads, base })
    }

    /// the bytes of all records that the segments hold
    pub(super) fn one_bit_held(w: &Writer) -> u64 {
        w.segs
            .iter()
            .map(|p| p.segment.one_bit_bytes() as u64)
            .sum()
    }

    /// drops the records of every segment (a search that runs keeps the ones that it took); call it under the write lock
    pub(super) fn drop_one_bit(&self, w: &Writer) {
        for p in w.segs.iter() {
            p.segment.one_bit.store(Arc::new(None));
        }
        self.recount(w);
    }

    /// the held bytes after records came or went
    fn recount(&self, w: &Writer) {
        self.records_held
            .store(Self::one_bit_held(w), Ordering::Release);
        self.limit_held
            .store(Self::limit_held_by(w), Ordering::Release);
        self.report_held(w);
    }

    /// the oldest segment that should get records now
    fn one_bit_missing(&self, w: &Writer) -> Option<Arc<SealedPart>> {
        w.segs
            .iter()
            .find(|p| {
                let s = &p.segment;
                s.sq8.is_some()
                    && s.one_bit.load().is_none()
                    && self.one_bit_wanted(self.fixed.one_bit_walk, &w.cfg.graph, p.rows())
                    && self.one_bit_fits(p.rows())
            })
            .cloned()
    }

    /// records are held and the tier is above its room
    fn one_bit_over(&self, w: &Writer) -> bool {
        self.limit_held.load(Ordering::Acquire) > self.memory_room() && Self::one_bit_held(w) > 0
    }

    /// whether `tend_one_bit` has something to do; false while a writer holds the write lock
    pub(super) fn one_bit_due(&self) -> bool {
        try_lock(&self.write)
            .is_some_and(|w| self.one_bit_over(&w) || self.one_bit_missing(&w).is_some())
    }

    /// Makes the records that segments lack, one segment at a turn of the work lock, or drops them all when the tier is above its memory
    /// room. A turn that another job holds is not waited for.
    pub(super) fn tend_one_bit(&self) {
        loop {
            if !self.one_bit_due() {
                return;
            }
            let Some(_turn) = self.try_lock_work() else {
                return;
            };
            let (part, threads) = {
                let w = lock(&self.write);
                if self.closed.load(Ordering::Acquire) {
                    return;
                }
                if self.one_bit_over(&w) {
                    self.drop_one_bit(&w);
                    return;
                }
                let Some(part) = self.one_bit_missing(&w) else {
                    return;
                };
                (part, w.cfg.build_threads as usize)
            };
            let seg = &part.segment;
            let plan = OneBitPlan {
                threads,
                base: None,
            };
            let stop = || self.closed.load(Ordering::Acquire);
            let made = seg
                .sq8
                .as_ref()
                .and_then(|q| OneBit::make(q, self.dim, self.metric, plan, &stop));
            let Some(made) = made else {
                return; // closed
            };
            seg.one_bit.store(Arc::new(Some(Arc::new(made))));
            self.recount(&lock(&self.write));
        }
    }
}
