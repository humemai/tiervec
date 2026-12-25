//! The seal of `MergeMode::Grow` (issues #781 and #752): the rows of the frozen tail are linked into the large graph (`crate::grow`), and the
//! tier swaps that segment for the grown one. Searches and writes go on meanwhile: the old segment is never written.

use super::*;
use crate::effort::grown_effort;
use crate::rows::GROW_CHUNK_ROWS;

impl TieredIndex {
    /// whether this configuration grows its large graph
    fn grows(cfg: &Config, how: Layout) -> bool {
        cfg.grows() && how.sq8
    }

    /// Cuts the segments that a seal, a merge, or a rebuild made into the chunks of a growing graph, when the tier grows one
    /// (`Segment::cut_to_grow`). Before the write lock.
    pub(super) fn cut_for_mode<F>(&self, built: &mut [(Segment, F)]) {
        if lock(&self.write).cfg.grows() {
            built.iter_mut().for_each(|b| b.0.cut_to_grow());
        }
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
    pub(super) fn grow_extra(
        &self,
        w: &Writer,
        cfg: &Config,
        how: Layout,
        rows: usize,
        with_records: bool,
    ) -> u64 {
        self.grow_base(w, cfg, how, rows).map_or(0, |i| {
            // The slots and the arrays of one value a row, whole. Of the codes and the 1-bit records only the chunks that the growth writes
            // in: one a row that it takes back, and the last one
            let part = &w.segs[i];
            let all = part.rows() + rows;
            let touched = all.min((rows + 1).saturating_mul(GROW_CHUNK_ROWS));
            let records = if with_records && part.segment.one_bit_bytes() > 0 {
                crate::rabitq::records::record_bytes(self.dim)
            } else {
                0
            };
            let per = 4 * (1 + 2 * u64::from(cfg.graph.m)) + 56;
            all as u64 * per + touched as u64 * (self.dim + records) as u64
        })
    }

    /// Research only: the visible rows that no walk over layer 0 from the entry reaches, summed over the segments (a flat graph).
    #[cfg(feature = "dist-count")]
    #[doc(hidden)]
    pub fn unreachable_rows(&self) -> usize {
        let w = lock(&self.write);
        w.segs
            .iter()
            .map(|p| {
                let seg = &p.segment;
                let hidden = p.hidden_bits();
                let mut seen = vec![false; p.rows()];
                let mut todo = vec![seg.info.entry_row];
                seen[seg.info.entry_row] = true;
                while let Some(r) = todo.pop() {
                    for &x in seg.links0(r) {
                        if !std::mem::replace(&mut seen[x as usize], true) {
                            todo.push(x as usize);
                        }
                    }
                }
                (0..p.rows())
                    .filter(|&r| !seen[r] && hidden[r >> 6] >> (r & 63) & 1 == 0)
                    .count()
            })
            .sum()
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
        let (base, hidden, records) = {
            let w = lock(&self.write);
            self.check_open()?;
            let Some(i) = self.grow_base(&w, cfg, how, rows.len()) else {
                return Ok(false);
            };
            // the settings of the tier, not of this seal: the records of the base are carried whatever the size of the tail
            (
                Arc::clone(&w.segs[i]),
                w.segs[i].hidden_bits(),
                w.cfg.one_bit_walk,
            )
        };
        base.segment.verify_vectors()?;
        let vectors: Vec<_> = rows.iter().map(|r| (r.0, r.1, r.2.vector())).collect();
        let added: Vec<crate::grow::Added<'_>> = vectors
            .iter()
            .map(|(id, ver, v)| (*id, *ver, v.as_ref()))
            .collect();
        let closed = || self.closed.load(Ordering::Acquire);
        let (started, rate) = (std::time::Instant::now(), self.seal_rate_per_sec());
        let ef = cfg.graph.ef_construction as usize;
        // the records of the base, which the growth carries to the grown segment
        let held = base.segment.one_bit.load().as_ref().clone();
        let held = held.filter(|_| records);
        let (mut segment, taken) = base.segment.grow(
            &added,
            &hidden,
            ef,
            held.as_deref(),
            cfg.graph.pruned() as usize,
            cfg.repair_deletes,
            &|linked| self.batch_done(started, linked, rate),
        )?;
        grown_effort(
            &mut segment,
            base.segment.info(),
            (taken.len(), added.len()),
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
