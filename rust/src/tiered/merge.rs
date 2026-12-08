//! Merge: the segments that a rule picks are rebuilt into one (or, above the size limit, into several), without the rows that are hidden.
//!
//! The rules are those of `pickMerge` of the Java `TieredIndex` (docs/DESIGN.md, "Merge"): the size-ratio trigger, the count rule
//! (`max_segments`, `merge_fan`), the dead rule (`dead_fraction`) and, for `merge_now`, every segment that has hidden rows or room. The rows
//! go into the build in the order of their versions, so the graph is the graph that Java builds from the same rows. The build runs off the
//! write lock. A write that hides a row of an input while the build runs is applied to the new segment at the swap (`carryOver`). The inputs
//! are dropped at the swap; their files are removed by the cleanup of the next checkpoint.

use super::*;
use crate::config::MergeMode;

/// the rows and hidden rows of one segment, as the pick sees them
struct Shape {
    n: usize,
    dead: usize,
}

impl Shape {
    fn live(&self) -> usize {
        self.n - self.dead
    }
}

/// The indexes of the segments that one merge takes, or `None` when none is due (`pickMerge` of Java without the fold of the segments that a
/// seal beside a merge made: the Rust build has no such seal).
fn pick(segs: &[Shape], force: bool, cap: usize, cfg: &Config) -> Option<Vec<usize>> {
    let ns = segs.len();
    if ns == 0 {
        return None;
    }
    if force {
        let mut rest = Vec::new();
        let (mut rows, mut drops) = (0usize, false);
        for (i, s) in segs.iter().enumerate() {
            if s.dead == 0 && s.n >= cap {
                continue; // nothing to drop, and no room for more rows
            }
            rest.push(i);
            drops |= s.dead > 0;
            rows += s.live();
        }
        return (drops || rows.div_ceil(cap) < rest.len()).then_some(rest);
    }
    let live_rows: usize = segs.iter().map(Shape::live).sum();
    let fits = live_rows <= cap;
    // the largest has the most live rows; ties go to the oldest
    let largest = (0..ns).fold(0, |b, i| {
        if segs[i].live() > segs[b].live() {
            i
        } else {
            b
        }
    });
    if fits && cfg.merge_trigger_ratio > 0.0 && ns >= 2 {
        let small: usize = (0..ns)
            .filter(|&i| i != largest)
            .map(|i| segs[i].live())
            .sum();
        if small as f64 > cfg.merge_trigger_ratio * segs[largest].live() as f64 {
            return Some((0..ns).collect());
        }
    }
    let count_candidates = || -> Vec<usize> {
        if cfg.merge_trigger_ratio <= 0.0 || cfg.max_segments < 2 || ns < 2 {
            (0..ns).collect()
        } else {
            (0..ns).filter(|&i| i != largest).collect()
        }
    };
    let cand: Vec<usize> = if fits {
        count_candidates()
    } else {
        (0..ns).filter(|&i| segs[i].live() <= cap / 2).collect()
    };
    let count = if fits { ns } else { cand.len() };
    if count > cfg.max_segments as usize {
        let mut by_live = cand.clone();
        by_live.sort_by_key(|&i| segs[i].live()); // stable: ties stay in segment order
        let k = 2
            .max(count - cfg.max_segments as usize + 1)
            .max((cfg.merge_fan as usize).min(cand.len()))
            .min(cand.len());
        let smallest = &by_live[..k];
        let (mut rows, mut fit) = (0usize, 0);
        for &i in smallest {
            rows += segs[i].live();
            if rows > cap {
                break;
            }
            fit += 1;
        }
        return Some(smallest[..fit].to_vec());
    }
    let mut best = None;
    let mut best_frac = 0.0;
    for (i, s) in segs.iter().enumerate() {
        if s.n > 0 && s.dead > 0 {
            let f = s.dead as f64 / s.n as f64;
            if f >= cfg.dead_fraction && f > best_frac {
                best_frac = f;
                best = Some(i);
            }
        }
    }
    best.map(|i| vec![i])
}

impl TieredIndex {
    /// Merges the segments that the rules of the settings pick now (`mergeNow` of Java, which forces the rules: every segment that has hidden
    /// rows or room is taken, when that drops a row or leaves fewer segments). Returns whether a merge ran. Takes the work lock, so it waits for a
    /// seal that runs; writes and searches go on while it builds.
    pub fn merge_now(&self) -> Result<bool, Error> {
        self.merge(true)
    }

    /// Merges when the rules of the settings say a merge is due (the check that the worker of Java makes after a seal); returns whether one ran.
    pub fn merge_if_due(&self) -> Result<bool, Error> {
        self.merge(false)
    }

    fn merge(&self, force: bool) -> Result<bool, Error> {
        let _turn = lock(&self.work);
        // under the write lock: pick, and note which rows each input has hidden by now (the rows that are hidden later are carried over)
        let (picked, seen, cfg, how, visible) = {
            let w = lock(&self.write);
            self.check_open()?;
            if w.cfg.merge_mode == MergeMode::Insert {
                return Err(Error::Unsupported(
                    "mergeMode INSERT is not built yet (docs/RUST-PARITY.md, row `merge-policy`)"
                        .into(),
                ));
            }
            let shapes: Vec<Shape> = w
                .segs
                .iter()
                .map(|s| Shape {
                    n: s.rows(),
                    dead: s.dead(),
                })
                .collect();
            let cap = self.row_cap(&w.cfg);
            let Some(idx) = pick(&shapes, force, cap, &w.cfg) else {
                return Ok(false);
            };
            if idx.is_empty() {
                return Ok(false);
            }
            let picked: Vec<Arc<SealedPart>> = idx.iter().map(|&i| w.segs[i].clone()).collect();
            let seen: Vec<Vec<u64>> = picked.iter().map(|p| p.hidden_bits()).collect();
            // the budget before any row is copied: a refused merge allocates nothing (a due one waits, a forced one reports it)
            let visible: usize = picked
                .iter()
                .zip(&seen)
                .map(|(p, bits)| {
                    p.rows() - bits.iter().map(|b| b.count_ones() as usize).sum::<usize>()
                })
                .sum();
            let how = self.layout_of(&w);
            match self.check_budget(&w, visible, how, "a merge", Build::Merge { force }) {
                Err(Error::BuildRefused { .. }) if !force => return Ok(false),
                checked => checked?,
            }
            (picked, seen, w.cfg.clone(), how, visible)
        };
        // off the lock: the rows that were visible at that moment, in the order of their versions
        let mut rows: Rows = Vec::with_capacity(visible);
        for (part, bits) in picked.iter().zip(&seen) {
            let seg = &part.segment;
            for row in 0..part.rows() {
                if bits[row >> 6] >> (row & 63) & 1 != 0 {
                    continue; // hidden copy: dropped here
                }
                let ver = seg.versions.as_ref().map_or(0, |v| v[row]) as u64;
                rows.push((seg.ids[row], ver, seg.row_vector(row).to_vec()));
            }
        }
        rows.sort_by_key(|r| r.1); // stable: a tie stays in the order of the inputs
        let merged = self.build_segments(&rows, &cfg, how, cfg.merge_rate_per_sec.max(0) as u32)?;
        // under the write lock: the swap
        let mut w = lock(&self.write);
        self.check_open()?;
        let mut keep: Vec<Arc<SealedPart>> = w
            .segs
            .iter()
            .filter(|s| !picked.iter().any(|p| Arc::ptr_eq(p, s)))
            .cloned()
            .collect();
        for (segment, file) in merged {
            let part = SealedPart::fresh(segment, file);
            for (input, bits) in picked.iter().zip(&seen) {
                for (row, mark) in input.hidden_marks() {
                    if bits[row >> 6] >> (row & 63) & 1 == 0 {
                        part.hide_id(input.segment.ids[row], mark); // hidden while the build ran
                    }
                }
            }
            keep.push(Arc::new(part));
        }
        w.segs = Arc::new(keep);
        self.publish(&w); // the swap
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shapes(v: &[(usize, usize)]) -> Vec<Shape> {
        v.iter().map(|&(n, dead)| Shape { n, dead }).collect()
    }

    fn cfg() -> Config {
        let mut c = Config::defaults();
        c.merge_trigger_ratio = 0.0;
        c.max_segments = 2;
        c.merge_fan = 2;
        c
    }

    #[test]
    fn the_count_rule_takes_the_smallest_segments_and_the_dead_rule_one() {
        let c = cfg();
        // three segments over the limit of two: the two with the fewest live rows
        assert_eq!(
            pick(&shapes(&[(100, 0), (10, 0), (20, 0)]), false, 1000, &c),
            Some(vec![1, 2])
        );
        // two segments: nothing is due, until one is 30% hidden
        assert_eq!(pick(&shapes(&[(100, 0), (50, 10)]), false, 1000, &c), None);
        assert_eq!(
            pick(&shapes(&[(100, 0), (50, 15)]), false, 1000, &c),
            Some(vec![1])
        );
        // the size-ratio trigger takes everything when the small ones outweigh the large one
        let mut t = cfg();
        t.merge_trigger_ratio = 0.5;
        assert_eq!(
            pick(&shapes(&[(100, 0), (60, 0)]), false, 1000, &t),
            Some(vec![0, 1])
        );
        assert_eq!(pick(&shapes(&[(100, 0), (40, 0)]), false, 1000, &t), None);
    }

    #[test]
    fn a_forced_merge_skips_full_segments_and_needs_something_to_gain() {
        let c = cfg();
        // a full segment without hidden rows stays; one segment alone with nothing hidden is not merged
        assert_eq!(pick(&shapes(&[(150, 0), (40, 0)]), true, 150, &c), None);
        assert_eq!(
            pick(&shapes(&[(150, 0), (40, 5)]), true, 150, &c),
            Some(vec![1])
        );
        // two small segments leave one
        assert_eq!(
            pick(&shapes(&[(40, 0), (40, 0)]), true, 150, &c),
            Some(vec![0, 1])
        );
        // 300 rows at a limit of 150 need 2 segments, so three of 100 rows become two, and two of 100 rows stay two
        assert_eq!(
            pick(&shapes(&[(100, 0), (100, 0), (100, 0)]), true, 150, &c),
            Some(vec![0, 1, 2])
        );
        assert_eq!(pick(&shapes(&[(100, 0), (100, 0)]), true, 150, &c), None);
        assert_eq!(pick(&[], true, 150, &c), None);
    }

    #[test]
    fn a_merge_drops_hidden_rows_keeps_the_answers_and_does_not_move_the_version() {
        let mut c = Config::defaults();
        c.build_threads = 1;
        let t = TieredIndex::create_with(4, Metric::L2, c, SumOrder::Scalar).unwrap();
        let vec = |id: i64| vec![id as f32, 1.0, 0.0, (id % 3) as f32];
        for id in 0..30 {
            t.add(id, &vec(id)).unwrap();
        }
        t.seal_now().unwrap();
        for id in 30..60 {
            t.add(id, &vec(id)).unwrap();
        }
        t.seal_now().unwrap();
        for id in (0..60).step_by(4) {
            t.delete(id).unwrap();
        }
        t.add(5, &vec(500)).unwrap(); // a replace of a sealed row
        let (version, live) = (t.version(), t.len());
        let q = vec![7.0, 1.0, 0.0, 1.0];
        let mut s = Scratch::new();
        let before = t.search(&q, &SearchParams::new(10, 200), &mut s).unwrap();
        assert_eq!(t.segment_count(), 2);
        assert!(t.merge_now().unwrap());
        assert_eq!(t.segment_count(), 1);
        assert_eq!((t.version(), t.len()), (version, live));
        let after = t.search(&q, &SearchParams::new(10, 200), &mut s).unwrap();
        assert_eq!(before, after);
        // the merged segment holds only the live rows: nothing is left to merge
        assert!(!t.merge_now().unwrap());
        let view = t.view().unwrap();
        assert_eq!(view.segments()[0].info().n, live - t.pending_tail());
    }

    #[test]
    fn a_tier_that_is_closed_or_asks_for_insert_mode_does_not_merge() {
        let mut c = Config::defaults();
        c.merge_mode = MergeMode::Insert;
        let t = TieredIndex::create(4, Metric::L2, c).unwrap();
        assert!(matches!(t.merge_now(), Err(Error::Unsupported(_))));
        let t = TieredIndex::create(4, Metric::L2, Config::defaults()).unwrap();
        t.close();
        assert!(matches!(t.merge_now(), Err(Error::Closed)));
    }
}
