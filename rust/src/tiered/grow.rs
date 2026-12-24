//! The seal of `MergeMode::Grow` (issues #781 and #752): the rows of the frozen tail are linked into the large graph (`crate::grow`), and the
//! tier swaps that segment for the grown one. Searches and writes go on meanwhile: the old segment is never written.

use super::*;
use crate::effort::grown_effort;

impl TieredIndex {
    /// whether this configuration grows its large graph
    fn grows(cfg: &Config, how: Layout) -> bool {
        cfg.merge_mode == crate::config::MergeMode::Grow
            && how.sq8
            && cfg.graph.sq8_only
            && cfg.graph.rabitq_bits == 0
            && cfg.graph.outside_draws == 0
    }

    /// the segment that a seal of `rows` rows grows: the one with the most live rows of those that can be grown and have room
    fn grow_base(&self, w: &Writer, cfg: &Config, how: Layout, rows: usize) -> Option<usize> {
        if !Self::grows(cfg, how) {
            return None;
        }
        let cap = self.row_cap(cfg, how);
        w.segs
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                crate::grow::takes(&p.segment)
                    && merge::same_graph(&p.segment, &cfg.graph)
                    && p.rows() + rows <= cap
                    && p.rows() > p.dead()
            })
            .max_by_key(|(i, p)| (p.rows() - p.dead(), std::cmp::Reverse(*i)))
            .map(|(i, _)| i)
    }

    /// the bytes that a growth copies beside what a build of its rows takes: the link slots, the arrays of one value a row and the marks
    pub(super) fn grow_extra(&self, w: &Writer, cfg: &Config, how: Layout, rows: usize) -> u64 {
        self.grow_base(w, cfg, how, rows).map_or(0, |i| {
            let per = 4 * (1 + 2 * u64::from(cfg.graph.m)) + 56;
            (w.segs[i].rows() + rows) as u64 * per
        })
    }

    /// The seal by growth, under the work lock. False when this seal cannot grow a graph, and then nothing was done.
    pub(super) fn seal_grown<V: RowVector>(
        &self,
        rows: &[(i64, u64, V)],
        cfg: &Config,
        how: Layout,
    ) -> Result<bool, Error> {
        if rows.is_empty() {
            return Ok(false);
        }
        let (base, hidden) = {
            let w = lock(&self.write);
            self.check_open()?;
            let Some(i) = self.grow_base(&w, cfg, how, rows.len()) else {
                return Ok(false);
            };
            (Arc::clone(&w.segs[i]), w.segs[i].hidden_bits())
        };
        base.segment.verify_vectors()?;
        let vectors: Vec<_> = rows.iter().map(|r| (r.0, r.1, r.2.vector())).collect();
        let added: Vec<crate::grow::Added<'_>> = vectors
            .iter()
            .map(|(id, ver, v)| (*id, *ver, v.as_ref()))
            .collect();
        let closed = || self.closed.load(Ordering::Acquire);
        let ef = cfg.graph.ef_construction as usize;
        let (mut segment, taken) = base.segment.grow(&added, &hidden, ef, &|| {
            if closed() { Err(Error::Closed) } else { Ok(()) }
        })?;
        // the records of the base, with those of the rows that were written
        let held = base.segment.one_bit.load().as_ref().clone();
        if cfg.one_bit_walk
            && let Some(records) = held
            && let Some(q) = &segment.sq8
        {
            let mut changed = taken.clone();
            changed.extend(base.rows() as u32..segment.info.n as u32);
            if let Some(records) = records.regrown(q, segment.info.metric, &changed) {
                segment.one_bit = crate::sync::Cell::new(Arc::new(Some(Arc::new(records))));
            }
        }
        grown_effort(
            &mut segment,
            base.segment.info(),
            added.len(),
            cfg.build_threads as usize,
            &closed,
        )?;
        if let Some(hook) = self.seal_hook_pair().0 {
            hook(); // the segment is grown and not yet published
        }
        {
            let mut w = lock(&self.write);
            self.check_open()?;
            let part = SealedPart::grown(segment, &base, &taken);
            for &(id, ver) in &w.late {
                part.hide_id(id, ver); // the rows that were hidden while the growth ran
            }
            let part = Arc::new(part);
            let segs: Vec<Arc<SealedPart>> = w
                .segs
                .iter()
                .map(|s| Arc::clone(if Arc::ptr_eq(s, &base) { &part } else { s }))
                .collect();
            w.segs = Arc::new(segs);
            w.frozen = None;
            w.late.clear();
            self.publish(&w); // the swap
        }
        drop(base);
        crate::trim::give_back_freed();
        if let Some(hook) = self.seal_hook_pair().1 {
            hook(); // right after the swap, on no write lock
        }
        Ok(true)
    }
}
