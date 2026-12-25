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

    /// Research only: what a recorded walk (`walk_counts::trace`) touched in the largest segment: rows and dead rows per kind, the
    /// length of the lists it expanded, and the distinct cache lines, 4 KiB pages and 2 MiB pages of the links, records and codes.
    #[cfg(feature = "walk-count")]
    #[doc(hidden)]
    pub fn walk_shape(&self, trace: &[(u8, u32)]) -> String {
        let w = lock(&self.write);
        let p = w.segs.iter().max_by_key(|p| p.rows()).unwrap();
        let seg = &p.segment;
        let hidden = p.hidden_bits();
        let one = seg.one_bit.load().as_ref().clone();
        let (mut n, mut dead, mut listed) = ([0u64; 3], [0u64; 3], 0u64);
        // links, 1-bit records, codes: lines, pages, huge pages
        let mut touched: [[std::collections::HashSet<usize>; 3]; 3] = Default::default();
        let mut mark = |what: usize, at: *const u8, len: usize| {
            for (i, shift) in [6, 12, 21].into_iter().enumerate() {
                for unit in at as usize >> shift..=(at as usize + len.max(1) - 1) >> shift {
                    touched[what][i].insert(unit);
                }
            }
        };
        for &(kind, row) in trace {
            let (k, r) = (kind as usize, row as usize);
            n[k] += 1;
            dead[k] += hidden[r >> 6] >> (r & 63) & 1;
            if k == 0 {
                let list = seg.links0(r);
                listed += list.len() as u64;
                mark(0, list.as_ptr().cast::<u8>(), 4 * list.len());
            } else if k == 1 {
                if let Some(one) = one.as_ref() {
                    let rec = one.rows.row(r);
                    mark(1, rec.as_ptr(), rec.len());
                }
            } else if let Some(sq8) = seg.sq8.as_ref() {
                mark(2, sq8.codes.row(r).as_ptr().cast::<u8>(), seg.info.dim);
            }
        }
        let t: Vec<usize> = touched.iter().flatten().map(|s| s.len()).collect();
        let rows: usize = w.segs.iter().map(|p| p.rows()).sum();
        let gone = hidden
            .iter()
            .map(|x| x.count_ones() as usize)
            .sum::<usize>();
        format!(
            "expanded {} dead_expanded {} list_len {:.2} est {} dead_est {} q8 {} dead_q8 {} link_lines {} link_pages {} link_huge {} rec_lines {} rec_pages {} rec_huge {} code_lines {} code_pages {} code_huge {} segments {} seg_rows {rows} big_rows {} big_dead {gone} grown {}",
            n[0],
            dead[0],
            listed as f64 / n[0].max(1) as f64,
            n[1],
            dead[1],
            n[2],
            dead[2],
            t[0],
            t[1],
            t[2],
            t[3],
            t[4],
            t[5],
            t[6],
            t[7],
            t[8],
            w.segs.len(),
            p.rows(),
            u8::from(seg.grown.is_some()),
        )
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
