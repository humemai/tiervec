//! Which segments have the 1-bit records that their walk runs on (`rabitq/records.rs`, issue #803), and when they are made and dropped.
//!
//! A segment that a seal, a merge or a rebuild builds gets them before it is published. A segment that was read from a file has none until a
//! maintenance step makes them (`maintain_step`, which the merge worker and a host's tasks run), and no search makes them. They are the
//! first thing left out when memory is tight, and optional: they never cause a refusal. A build makes them where they fit beside it, a build
//! that does not fit beside them drops them, and maintenance makes them only where the largest build that may come next fits beside them too
//! and the host grants their bytes. Without them a segment walks on its 8-bit codes.

use std::sync::atomic::Ordering;

use super::maintain::{Done, RECORDS, SEAL};
use super::*;
use crate::rabitq::records::{OneBit, OneBitPlan, record_bytes};
use crate::sync::Arc;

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

    /// the bytes of the records of a build of `rows` rows
    pub(super) fn one_bit_estimate(&self, cfg: &Config, rows: usize) -> u64 {
        if self.one_bit_wanted(cfg.one_bit_walk, &cfg.graph, rows) {
            (rows * record_bytes(self.dim)) as u64
        } else {
            0
        }
    }

    /// what the build of a segment is asked to do about its records; `on`: what the budget check and the permit decided for this build
    pub(super) fn one_bit_plan(
        &self,
        on: bool,
        graph: &GraphParams,
        rows: usize,
        threads: usize,
        base: Option<(Arc<OneBit>, Vec<u64>)>,
    ) -> Option<OneBitPlan> {
        self.one_bit_wanted(on, graph, rows)
            .then_some(OneBitPlan { threads, base })
    }

    /// the room for a tier with its records: unlike `memory_room`, the records of the other tiers take from it too
    fn records_room(&self) -> u64 {
        let others = crate::heap_share::total().saturating_sub(self.share.bytes())
            + crate::heap_share::records_total().saturating_sub(self.records.bytes());
        crate::heap_share::room_beside(self.memory_budget(), others)
    }

    /// what the tier holds, records and the permit of a running merge included
    fn held_and_reserved(&self, w: &Writer) -> u64 {
        Self::held_by(w) + self.maint.merge_reserved.load(Ordering::Acquire)
    }

    /// The one decision about the records of a build of `rows` rows that adds `extra` bytes: the bytes of its records when they fit beside
    /// it, else 0. A build that does not fit beside the records that the tier holds drops them first. Call it under the write lock.
    pub(super) fn records_for(&self, w: &Writer, cfg: &Config, rows: usize, extra: u64) -> u64 {
        let own = self.one_bit_estimate(cfg, rows);
        let needed = self.held_and_reserved(w).saturating_add(extra);
        if needed.saturating_add(own) <= self.records_room() {
            return own;
        }
        if needed > self.memory_room() {
            self.drop_one_bit(w);
        }
        0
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
        self.report_held(w);
    }

    /// The oldest segment that should get records now. Under a budget they come only where there is clearly room: beside them and what the
    /// tier holds, the largest build that may come next (all its rows, or a full tail) still fits, so that no build drops them again.
    fn one_bit_missing(&self, w: &Writer) -> Option<Arc<SealedPart>> {
        let part = w.segs.iter().find(|p| {
            let s = &p.segment;
            s.sq8.is_some()
                && s.one_bit.load().is_none()
                && self.one_bit_wanted(self.fixed.one_bit_walk, &w.cfg.graph, p.rows())
        })?;
        let room = self.records_room();
        if room != u64::MAX {
            let how = self.layout_of(w);
            let rows = (w.segs.iter().map(|p| p.rows()).sum::<usize>() + w.tail.live())
                .max(self.effective_tail_limit())
                .min(self.row_cap(&w.cfg, how));
            let need = self
                .held_and_reserved(w)
                .saturating_add(self.one_bit_estimate(&w.cfg, part.rows()))
                .saturating_add(self.build_extra(rows, &w.cfg, how, false));
            if need > room {
                return None;
            }
        }
        Some(part.clone())
    }

    /// records are held and the tier, or the process with the records of all tiers, is above its room
    fn one_bit_over(&self, w: &Writer) -> bool {
        self.held_and_reserved(w) > self.records_room() && Self::one_bit_held(w) > 0
    }

    /// whether `tend_one_bit` has something to do; false while a writer holds the write lock, and for records that the host has refused, until
    /// their retry is due
    pub(super) fn one_bit_due(&self) -> bool {
        let ready = self.ready(RECORDS);
        try_lock(&self.write)
            .is_some_and(|w| self.one_bit_over(&w) || (ready && self.one_bit_missing(&w).is_some()))
    }

    /// One step of the records: drops them all when the tier is above its room, or makes those of one segment that lacks them, with a permit
    /// of the host for their bytes. A due seal goes first, also in the middle of a segment; a turn of the work lock that another job holds is
    /// not waited for.
    pub(super) fn tend_one_bit(&self) -> Done {
        let stop = || self.closed.load(Ordering::Acquire) || (self.ready(SEAL) && self.seal_due());
        if stop() {
            return Done::Cut;
        }
        let _permit; // its release is a callback of the host: after the work lock
        let Some(_turn) = self.try_lock_work() else {
            return Done::Cut;
        };
        let (part, threads) = {
            let w = lock(&self.write);
            if self.one_bit_over(&w) {
                self.drop_one_bit(&w);
                return Done::Idle;
            }
            let Some(part) = self.one_bit_missing(&w) else {
                return Done::Idle;
            };
            let bytes = self.one_bit_estimate(&w.cfg, part.rows());
            let Some(granted) = self.env.acquire_build(BuildKind::Merge, bytes) else {
                return Done::Deferred;
            };
            _permit = granted;
            (part, w.cfg.build_threads as usize)
        };
        let seg = &part.segment;
        let plan = OneBitPlan {
            threads,
            base: None,
        };
        let made = seg
            .sq8
            .as_ref()
            .and_then(|q| OneBit::make(q, self.dim, self.metric, plan, &stop));
        let Some(made) = made else {
            return Done::Cut; // stopped
        };
        seg.one_bit.store(Arc::new(Some(Arc::new(made))));
        self.report_held(&lock(&self.write));
        Done::Ran
    }
}
