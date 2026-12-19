//! Merge: the segments that a rule picks are rebuilt into one (or, above the size limit, into several), without the rows that are hidden.
//!
//! The rules are those of `pickMerge` of the Java `TieredIndex` (docs/DESIGN.md, "Merge"): the size-ratio trigger, the count rule
//! (`max_segments`, `merge_fan`; size-tiered by `merge_fan` once the live rows do not fit in one segment, #704), the dead rule (`dead_fraction`) and, for `merge_now`, every segment that has hidden rows or room. The rows
//! go into the build in the order of their versions, so the graph is the graph that Java builds from the same rows. The build runs off the
//! write lock. A write that hides a row of an input while the build runs is applied to the new segment at the swap (`carryOver`). The inputs
//! are dropped at the swap; their files are removed by the cleanup of the next checkpoint.

use super::maintain::{C_FAILURES, SEAL, clock_ns};
use super::*;
use crate::config::MergeMode;
use std::time::Duration;

/// the rows and hidden rows of one segment, as the pick sees them
pub(crate) struct Shape {
    pub(crate) n: usize,
    pub(crate) dead: usize,
}

impl Shape {
    pub(crate) fn live(&self) -> usize {
        self.n - self.dead
    }
}

/// What a merge's build shares with the seals beside it (`SealBeside` of Java). The merge holds the work lock for its whole build, which can
/// take far longer than the tail takes to fill (a merge by rebuild of a large segment: minutes), so a writer would wait for it. The threads of
/// the build look at the tail between their inserts, and one of them seals it when it holds half of the hard tail, then goes on with the
/// merge. One seal runs at a time, and the seals of one merge stop at as many rows as the merge builds. The counters of these seals go up
/// when the merge has let the work lock go (`flush_beside`), since a sink of the host may call the tier.
pub(crate) struct Beside {
    /// one seal at a time, so that there is at most one frozen tail
    turn: Mutex<()>,
    /// the rows that the merge builds: no seal starts once the seals beside it have sealed as many
    merge_rows: AtomicU64,
    sealed: AtomicU64,
    /// the merge has left its build, or a seal beside it failed: no more seals beside it
    over: AtomicBool,
    /// the seals that ran: rows, time and the end of the task (`clock_ns`)
    done: Mutex<Vec<(u64, Duration, u64)>>,
    failures: AtomicU64,
}

impl Beside {
    fn new() -> Beside {
        Beside {
            turn: Mutex::new(()),
            merge_rows: AtomicU64::new(0),
            sealed: AtomicU64::new(0),
            over: AtomicBool::new(false),
            done: Mutex::new(Vec::new()),
            failures: AtomicU64::new(0),
        }
    }
}

/// the permit bytes of a running merge, in the budget until its build ends
struct Reserved<'a>(&'a AtomicU64);

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        self.0.store(0, Ordering::Release);
    }
}

impl TieredIndex {
    /// Seals the active tail on the thread of a running merge's build, when it holds half of the hard tail (a writer waits at the whole of it),
    /// and the merge goes on after it. A thread that finds another one sealing goes on at once. A seal that the budget or the host refuses
    /// waits for the next look; one that fails ends the seals beside this merge (the merge does not fail; the frozen tail stays, and the next
    /// seal takes it).
    pub(super) fn seal_beside(&self, b: &Beside) {
        if b.over.load(Ordering::Acquire) || self.closed.load(Ordering::Acquire) {
            return;
        }
        if self.view.load().tail.rows() < self.hard_tail() / 2 {
            return;
        }
        let Some(_turn) = try_lock(&b.turn) else {
            return;
        };
        // looked at again under the turn: another thread may have sealed the tail meanwhile
        if b.over.load(Ordering::Acquire)
            || b.sealed.load(Ordering::Acquire) >= b.merge_rows.load(Ordering::Acquire)
            || self.view.load().tail.rows() < self.hard_tail() / 2
        {
            return;
        }
        let _lent = self.lend_work();
        let started = std::time::Instant::now();
        match self.seal_inner(true, true) {
            Ok((Sealed::Ran, rows, _permit)) => {
                b.sealed.fetch_add(rows, Ordering::AcqRel);
                lock(&b.done).push((rows, started.elapsed(), clock_ns()));
            }
            Ok(_) | Err(Error::Closed) | Err(Error::BuildRefused { .. }) => {}
            Err(e) => {
                b.over.store(true, Ordering::Release);
                self.note_failure(SEAL, &e);
                b.failures.fetch_add(1, Ordering::AcqRel);
            }
        }
    }

    /// counts the seals that ran beside a merge, after the merge has let the work lock go
    fn flush_beside(&self, b: &Beside) {
        let done = std::mem::take(&mut *lock(&b.done));
        for (rows, took, end) in done {
            self.count_seal_at(rows, took, end);
        }
        self.bump(C_FAILURES, b.failures.swap(0, Ordering::AcqRel));
    }
}

/// The indexes of the segments that one merge takes, or `None` when none is due (`pickMerge` of Java without the fold of the segments that a
/// seal beside a merge made: the count rule takes them after the merge, #560).
pub(crate) fn pick(segs: &[Shape], force: bool, cap: usize, cfg: &Config) -> Option<Vec<usize>> {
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
    // Once the live rows do not fit in one segment the count rule is size-tiered (#704, `tier_group`), not a count: the delta that earlier
    // merges built is always among the smallest, so a count rule rebuilt all of it at every seal.
    if !fits && let Some(group) = tier_group(segs, &cand, cap, cfg) {
        return Some(group);
    }
    let count = ns;
    if fits && count > cfg.max_segments as usize {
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

/// The group size of the size-tiered rule: how many segments of one size tier must exist, and how much larger than the smallest of a group a member
/// may be. The one place that names it, so that a constant in place of `merge_fan` is a one-line change (#704).
fn tier_fan(cfg: &Config) -> usize {
    (cfg.merge_fan as usize).max(2)
}

/// The size-tiered count rule for the case where the live rows do not fit in one segment (#704). `cand` holds the segments that are at most
/// half full. Starting from the smallest, a group is the segments with at most `fan` times the live rows of its smallest member (`fan` is
/// `merge_fan`, at least 2); the first group of `fan` or more is merged (the prefix of it that fits in `cap`). So a segment is never folded into
/// one more than `fan` times larger than the smallest of the group, and a row is rebuilt about log_fan(rows / seal size) times.
/// When none is due, each range [L, fan * L) of live rows holds at most `fan - 1` segments, so the candidates number at most
/// `(fan - 1) * (1 + floor(log_fan(cap / 2 / smallest)))`, with the smallest counted as at least 1 row. `max_segments` is not read here.
fn tier_group(segs: &[Shape], cand: &[usize], cap: usize, cfg: &Config) -> Option<Vec<usize>> {
    let fan = tier_fan(cfg);
    let mut by_live = cand.to_vec();
    by_live.sort_by_key(|&i| segs[i].live()); // stable: ties stay in segment order
    for (start, &first) in by_live.iter().enumerate() {
        let reach = segs[first].live().max(1).saturating_mul(fan);
        let end = by_live[start..]
            .iter()
            .take_while(|&&i| segs[i].live() <= reach)
            .count();
        if end < fan {
            continue;
        }
        let (mut rows, mut fit) = (0usize, 0);
        for &i in &by_live[start..start + end] {
            rows += segs[i].live();
            if rows > cap {
                break;
            }
            fit += 1;
        }
        return Some(by_live[start..start + fit].to_vec());
    }
    None
}

/// whether the graph of a segment can be copied and grown for `now`: the same shape (the codes can be remade)
fn same_graph(built: &Segment, now: &GraphParams) -> bool {
    let i = built.info();
    i.m == now.m && i.ef_construction == now.ef_construction && i.alpha == now.alpha
}

impl TieredIndex {
    /// Merges the segments that the rules of the settings pick now (`mergeNow` of Java, which forces the rules: every segment that has hidden
    /// rows or room is taken, when that drops a row or leaves fewer segments). Returns whether a merge ran. Takes the work lock, so it waits for a
    /// seal that runs; writes and searches go on while it builds.
    pub fn merge_now(&self) -> Result<bool, Error> {
        Ok(self.merge(true)? == MergeOutcome::Ran)
    }

    /// Merges when the rules of the settings say a merge is due (the check that the worker of Java makes after a seal); returns whether one ran.
    pub fn merge_if_due(&self) -> Result<bool, Error> {
        Ok(self.merge(false)? == MergeOutcome::Ran)
    }

    /// whether the rules of the settings say that a merge is due now (`pickMerge(segs, false, cap) != null`), without running it
    pub(super) fn merge_is_due(&self) -> bool {
        self.merge_is_due_in(&lock(&self.write))
    }

    /// `merge_is_due` for a caller that holds the write lock
    pub(super) fn merge_is_due_in(&self, w: &Writer) -> bool {
        let shapes: Vec<Shape> = w
            .segs
            .iter()
            .map(|s| Shape {
                n: s.rows(),
                dead: s.dead(),
            })
            .collect();
        let cap = self.row_cap(&w.cfg, self.layout_of(w));
        pick(&shapes, false, cap, &w.cfg).is_some_and(|idx| !idx.is_empty())
    }

    pub(super) fn merge(&self, force: bool) -> Result<MergeOutcome, Error> {
        let turn = self.lock_work();
        self.merge_locked(force, turn)
    }

    /// `merge` with the work lock held by the caller
    pub(super) fn merge_locked(&self, force: bool, turn: Turn<'_>) -> Result<MergeOutcome, Error> {
        // a forced merge (`merge_now`) builds and does nothing else
        let beside = Beside::new();
        let out = self.merge_body(force, turn, (!force).then_some(&beside));
        beside.over.store(true, Ordering::Release);
        self.flush_beside(&beside); // the turn is let go by now, on every path
        out
    }

    fn merge_body(
        &self,
        force: bool,
        turn: Turn<'_>,
        beside: Option<&Beside>,
    ) -> Result<MergeOutcome, Error> {
        let started = std::time::Instant::now();
        let busy = self.busy(2);
        // under the write lock: pick, and note which rows each input has hidden by now (the rows that are hidden later are carried over)
        let (picked, seen, cfg, how, visible, insert, big_merge, _permit, extra) = {
            let w = lock(&self.write);
            self.check_open()?;
            if self.inline_stop_with(&w.cfg) {
                return Ok(MergeOutcome::Cut); // a writer held the lock past the end of the wait: no build starts
            }
            let shapes: Vec<Shape> = w
                .segs
                .iter()
                .map(|s| Shape {
                    n: s.rows(),
                    dead: s.dead(),
                })
                .collect();
            let how = self.layout_of(&w);
            let cap = self.row_cap(&w.cfg, how);
            let Some(idx) = pick(&shapes, force, cap, &w.cfg) else {
                return Ok(MergeOutcome::Idle);
            };
            if idx.is_empty() {
                return Ok(MergeOutcome::Idle);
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
            // MergeMode.INSERT: the graph of the largest segment is copied and the rest inserted, unless the merge does not take the largest
            // segment or takes it alone, too much of it is hidden, the result may not fit in one segment, or its graph has other settings
            let big = (0..shapes.len()).fold(0, |b, i| {
                if shapes[i].live() > shapes[b].live() {
                    i
                } else {
                    b
                }
            });
            let at = idx.iter().position(|&i| i == big);
            let mut insert = match at {
                Some(at)
                    if w.cfg.merge_mode == MergeMode::Insert
                        && picked.len() > 1
                        && visible > 0
                        && same_graph(&picked[at].segment, &w.cfg.graph)
                        && visible <= cap =>
                {
                    let hidden: usize = seen[at].iter().map(|b| b.count_ones() as usize).sum();
                    (hidden as f64 <= w.cfg.dead_fraction * shapes[big].n as f64).then_some(at)
                }
                _ => None,
            };
            // an INSERT merge copies every physical row of its base before the hidden ones are dropped, so it is charged for them (#466); when
            // only the rebuild fits, the rebuild runs
            let hidden_base = insert.map_or(0, |at| {
                seen[at]
                    .iter()
                    .map(|b| b.count_ones() as usize)
                    .sum::<usize>()
            });
            // the cap is read once, before the estimate; the build gets this configuration, not a new read of the budget
            let pinned = self.pinned(&w.cfg, how);
            // the fp32 rows that the build widens: the visible rows of the selected fp16 segments, but not the base of an INSERT merge, whose
            // graph is copied
            let widened = |base: Option<usize>| -> usize {
                picked
                    .iter()
                    .zip(&seen)
                    .enumerate()
                    .filter(|&(i, (p, _))| Some(i) != base && p.segment.info().widens())
                    .map(|(_, (p, bits))| {
                        p.rows() - bits.iter().map(|b| b.count_ones() as usize).sum::<usize>()
                    })
                    .sum()
            };
            let mut checked = self.check_budget(
                &w,
                visible + hidden_base,
                &pinned,
                how,
                "a merge",
                Build::Merge {
                    force,
                    whole: insert.is_some(),
                    widened: widened(insert),
                },
            );
            if insert.is_some() && matches!(checked, Err(Error::BuildRefused { .. })) {
                checked = self.check_budget(
                    &w,
                    visible,
                    &pinned,
                    how,
                    "a merge",
                    Build::Merge {
                        force,
                        whole: false,
                        widened: widened(None),
                    },
                );
                if checked.is_ok() {
                    insert = None;
                }
            }
            let extra = match checked {
                Err(Error::BuildRefused { .. }) if !force => return Ok(MergeOutcome::Waited),
                checked => checked?,
            };
            // the permit of the host: a due merge waits when it is refused, a forced one reports it
            let permit = match self.permit(BuildKind::Merge, extra, "a merge", visible) {
                Err(Error::BuildRefused { .. }) if !force => return Ok(MergeOutcome::Waited),
                permit => permit?,
            };
            (
                picked,
                seen,
                pinned,
                how,
                visible,
                insert,
                at.is_some(),
                permit,
                extra,
            )
        };
        if let Some(b) = beside {
            b.merge_rows.store(visible as u64, Ordering::Release);
        }
        self.maint.merge_reserved.store(extra, Ordering::Release);
        let reserved = Reserved(&self.maint.merge_reserved);
        // The vectors of a mapped segment were not checksummed at open (issue #716): the merge reads them all, so it checks them first, and a
        // damaged vector is never copied into a new segment that would carry a valid checksum of its own
        for part in &picked {
            part.segment.verify_vectors()?;
        }
        // off the lock: the rows that were visible at that moment, in the order of their versions
        // the vectors are read where they lie, one at a time by the build, as Java does (#458)
        // a row of the fp16 copy is widened here, where the build reads it, and held for the build only
        let live =
            |at: usize, row: usize| insert != Some(at) && seen[at][row >> 6] >> (row & 63) & 1 == 0;
        let mut widened: Vec<Vec<f32>> = Vec::new();
        for (at, part) in picked.iter().enumerate() {
            if part.segment.info().widens() {
                widened.extend(
                    (0..part.rows())
                        .filter(|&row| live(at, row))
                        .map(|row| part.segment.row_vector(row).into_owned()),
                );
            }
        }
        let mut widened = widened.iter();
        let mut rows: Vec<RowRef<'_>> = Vec::with_capacity(visible);
        for (at, part) in picked.iter().enumerate() {
            if insert == Some(at) {
                continue; // its graph is copied, not read row by row
            }
            let seg = &part.segment;
            for row in 0..part.rows() {
                if !live(at, row) {
                    continue; // hidden copy: dropped here
                }
                let ver = seg.versions.as_ref().map_or(0, |v| v[row]) as u64;
                let v: &[f32] = if seg.info().widens() {
                    widened.next().expect("one widened row per live row")
                } else {
                    seg.vectors.as_f32().map_or(&[][..], |s| {
                        &s[row * seg.info().dim..(row + 1) * seg.info().dim]
                    })
                };
                rows.push((seg.ids[row], ver, v));
            }
        }
        rows.sort_by_key(|r| r.1); // stable: a tie stays in the order of the inputs
        let rate = cfg.merge_rate_per_sec.max(0) as u32;
        let merged = match insert {
            Some(at) => {
                let info = picked[at].segment.info();
                let params = GraphParams {
                    m: info.m,
                    ef_construction: info.ef_construction,
                    ef_search: info.ef_search,
                    alpha: info.alpha,
                    sq8: how.sq8,
                    seed: info.seed,
                    outside_draws: cfg.graph.outside_draws,
                    fp16: cfg.graph.fp16,
                    sq8_only: cfg.graph.sq8_only,
                    rabitq_bits: cfg.graph.rabitq_bits,
                    build_precision: cfg.graph.build_precision,
                };
                vec![self.build_inserted(
                    &picked[at],
                    &seen[at],
                    &rows,
                    params,
                    how,
                    rate,
                    cfg.build_threads as usize,
                    beside,
                )?]
            }
            None => self.build_segments(&rows, &cfg, how, rate, true, beside)?,
        };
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
        drop(w);
        // the inputs go here, before the tier is idle again: this is the last hold of a segment that no reader has, and its file is removed by
        // its drop (`PendingFile`). Left to the end of the function, a caller that waits for an idle tier saw the files of a big merge still
        // being removed, one by one (#683)
        let built_rows = rows.len() as u64;
        drop(rows); // borrows from the inputs
        drop(picked);
        drop(busy); // before the work lock: once it is free another job may set `activity`, and this drop must not overwrite it
        drop(reserved); // before the work lock too: the next merge sets its own
        drop(turn); // the counters go to a sink of the host, which may call the tier: not under the work lock
        // the rows that the merge built in: with MergeMode.INSERT the copied graph of the base is not one of them (`built` of Java)
        self.count_merge(built_rows, big_merge, started.elapsed());
        Ok(MergeOutcome::Ran)
    }
}

/// what a merge did
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MergeOutcome {
    /// nothing was due
    Idle,
    /// a merge was due and the budget or the host did not let it run: it waits
    Waited,
    Ran,
    /// the wait of an inline caller was over when the step was to start: nothing ran and nothing is recorded
    Cut,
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

    /// `pick` of main before #704, to show that the case where the live rows fit in one segment did not change and what the old rule cost
    #[allow(clippy::manual_inspect)]
    fn legacy_pick(segs: &[Shape], force: bool, cap: usize, cfg: &Config) -> Option<Vec<usize>> {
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

    fn big_cfg(fan: u32) -> Config {
        let mut c = cfg();
        c.merge_fan = fan;
        c
    }

    #[test]
    fn once_the_rows_do_not_fit_the_count_rule_is_size_tiered() {
        let c = cfg();
        let cap = 1000;
        // two full segments (above half the limit) make the live rows not fit; a count of the small ones alone is no reason to merge
        let full = [(900, 0), (900, 0)];
        let with = |small: &[(usize, usize)]| shapes(&[&full[..], small].concat());
        // a lone delta and a new seal: the seal waits for a peer of its size (the old rule rebuilt the 300 with the 20)
        assert_eq!(
            pick(&with(&[(400, 0), (300, 0), (20, 0)]), false, cap, &c),
            Some(vec![3, 2])
        );
        assert_eq!(
            legacy_pick(&with(&[(400, 0), (300, 0), (20, 0)]), false, cap, &c),
            Some(vec![4, 3])
        );
        // two seals of the same size merge, and a seal of 20 beside a delta of 300 does not
        assert_eq!(pick(&with(&[(300, 0), (20, 0)]), false, cap, &c), None);
        assert_eq!(
            pick(&with(&[(20, 0), (20, 0)]), false, cap, &c),
            Some(vec![2, 3])
        );
        // a group is the segments within fan times the smallest of it: 20, 20, 40 merge, 90 stays
        assert_eq!(
            pick(&with(&[(90, 0), (20, 0), (40, 0), (20, 0)]), false, cap, &c),
            Some(vec![3, 5, 4])
        );
        // fan 4: three of a size are not enough, four are, and the group takes all that are within 4 times the smallest (80 rows here: not the 90)
        let f4 = big_cfg(4);
        assert_eq!(
            pick(&with(&[(20, 0), (20, 0), (20, 0)]), false, cap, &f4),
            None
        );
        assert_eq!(
            pick(
                &with(&[(20, 0), (20, 0), (20, 0), (50, 0), (90, 0)]),
                false,
                cap,
                &f4
            ),
            Some(vec![2, 3, 4, 5])
        );
        assert_eq!(
            pick(
                &with(&[(20, 0), (20, 0), (20, 0), (200, 0)]),
                false,
                cap,
                &f4
            ),
            None
        );
        // `max_segments` is not read: a high count limit does not stop the merge of two of a size
        let mut high = cfg();
        high.max_segments = 50;
        assert_eq!(
            pick(&with(&[(20, 0), (20, 0)]), false, cap, &high),
            Some(vec![2, 3])
        );
        // the group is cut where its rows stop fitting in one segment; a segment above half the limit is never an input
        assert_eq!(
            pick(&shapes(&[(500, 0), (500, 0), (500, 0)]), false, cap, &c),
            Some(vec![0, 1])
        );
        assert_eq!(
            pick(&shapes(&[(600, 0), (600, 0), (500, 0)]), false, cap, &c),
            None
        );
        // the shapes of a stuck smoke (7,500 rows in 8 segments of 633 to 1,087): the old rule takes the smallest ones at a large limit, and
        // at a limit of 3,000 (not fit) the group of the smallest, 633, reaches 1,266 and takes every segment, cut where the rows stop fitting
        let smoke = shapes(&[
            (1087, 0),
            (1048, 0),
            (1048, 0),
            (1048, 0),
            (1048, 0),
            (1048, 0),
            (1048, 0),
            (633, 0),
        ]);
        assert!(pick(&smoke, false, 100_000, &c).is_some());
        assert_eq!(pick(&smoke, false, 3000, &c), Some(vec![7, 1, 2]));
        // the dead rule still applies when no group is due
        assert_eq!(pick(&with(&[(100, 40)]), false, cap, &c), Some(vec![2]));
        // the forced merge is the same rule as before
        assert_eq!(
            pick(&with(&[(20, 0), (300, 0)]), true, cap, &c),
            legacy_pick(&with(&[(20, 0), (300, 0)]), true, cap, &c)
        );
    }

    #[test]
    fn while_the_live_rows_fit_in_one_segment_pick_is_what_it_was() {
        let mut z = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move |m: u64| {
            z ^= z << 13;
            z ^= z >> 7;
            z ^= z << 17;
            z % m
        };
        let (mut fits, mut some) = (0, 0);
        for _ in 0..30_000 {
            let mut c = Config::defaults();
            c.merge_trigger_ratio = [0.0, 0.5, 1.0][next(3) as usize];
            c.max_segments = 1 + next(4) as u32;
            c.merge_fan = 2 + next(3) as u32;
            c.dead_fraction = [0.1, 0.3][next(2) as usize];
            let n = 1 + next(7) as usize;
            let segs: Vec<Shape> = (0..n)
                .map(|_| {
                    let n = next(400) as usize;
                    Shape {
                        n,
                        dead: (next(100) as usize * n / 250).min(n),
                    }
                })
                .collect();
            let live: usize = segs.iter().map(Shape::live).sum();
            let cap = (live + next(3) as usize * 100).max(1); // the live rows fit
            for force in [false, true] {
                let (new, old) = (
                    pick(&segs, force, cap, &c),
                    legacy_pick(&segs, force, cap, &c),
                );
                assert_eq!(new, old, "{force} {cap} {c:?}");
                fits += 1;
                some += new.is_some() as usize;
            }
        }
        assert!(
            fits > 50_000 && some > 5_000,
            "the cases cover the rules: {fits} {some}"
        );
    }

    type PickFn = fn(&[Shape], bool, usize, &Config) -> Option<Vec<usize>>;

    /// 180 seals of 2000 rows beside two full segments, merged by `pick` after each seal until none is due: (rows rebuilt per row added,
    /// most segments after the merges, most candidates (segments at most half full) after the merges)
    fn simulate(rule: PickFn, c: &Config) -> (f64, usize, usize) {
        let (seal, seals, cap) = (2000usize, 180usize, 1_000_000usize);
        let mut segs = vec![
            Shape {
                n: 600_000,
                dead: 0,
            },
            Shape {
                n: 600_000,
                dead: 0,
            },
        ];
        let (mut rebuilt, mut most, mut most_small) = (0usize, 0usize, 0usize);
        for _ in 0..seals {
            segs.push(Shape { n: seal, dead: 0 });
            while let Some(idx) = rule(&segs, false, cap, c) {
                let rows: usize = idx.iter().map(|&i| segs[i].live()).sum();
                rebuilt += rows;
                let mut gone = idx.clone();
                gone.sort_unstable();
                for &i in gone.iter().rev() {
                    segs.remove(i);
                }
                segs.push(Shape { n: rows, dead: 0 });
            }
            most = most.max(segs.len());
            most_small = most_small.max(segs.iter().filter(|s| s.live() <= cap / 2).count());
        }
        // the seals of a merge beside it are not simulated: they are 2000-row segments like these
        (rebuilt as f64 / (seal * seals) as f64, most, most_small)
    }

    #[test]
    fn a_stream_of_seals_beside_full_segments_rebuilds_each_row_a_logarithmic_number_of_times() {
        let (seal, cap) = (2000f64, 1_000_000f64);
        for fan in [2u32, 4] {
            let c = big_cfg(fan);
            let (amp, most, small) = simulate(pick, &c);
            // the ranges [seal * fan^t, seal * fan^(t+1)) below half the limit: a merged group is at least fan times its smallest member, so
            // every rebuild lifts a row at least one range, and a row is rebuilt at most once per range
            let ranges = 1 + ((cap / 2.0 / seal).log(fan as f64)).floor() as usize;
            // when no merge is due, a range holds at most fan - 1 segments
            let small_bound = (fan as usize - 1) * ranges;
            eprintln!(
                "fan {fan}: amplification {amp:.2} (bound {ranges}), segments {most}, candidates {small} (bound {small_bound})"
            );
            assert!(
                amp <= ranges as f64,
                "fan {fan}: {amp} rows rebuilt per row added, bound {ranges}"
            );
            assert!(
                small <= small_bound,
                "fan {fan}: {small} candidates, bound {small_bound}"
            );
            assert_eq!(most, small + 2); // the two full segments are never inputs
            // the old rule, with the same seals, has no such bound: it rebuilds the whole delta at each seal
            let (old_amp, old_most, _) = simulate(legacy_pick, &c);
            eprintln!("old rule, fan {fan}: amplification {old_amp:.2}, segments {old_most}");
            assert!(
                old_amp > ranges as f64 * 2.0,
                "fan {fan}: the old rule is inside the bound: {old_amp}"
            );
        }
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
    fn a_closed_tier_does_not_merge() {
        let t = TieredIndex::create(4, Metric::L2, Config::defaults()).unwrap();
        t.close();
        assert!(matches!(t.merge_now(), Err(Error::Closed)));
    }

    #[test]
    fn insert_mode_with_no_visible_row_publishes_no_segment() {
        let mut c = Config::defaults();
        c.build_threads = 1;
        c.merge_mode = MergeMode::Insert;
        c.dead_fraction = 1.0;
        let t = TieredIndex::create_with(2, Metric::L2, c, SumOrder::Scalar).unwrap();
        for id in 0..10 {
            t.add(id, &[id as f32, 1.0]).unwrap();
        }
        t.seal_now().unwrap();
        for id in 10..15 {
            t.add(id, &[id as f32, 1.0]).unwrap();
        }
        t.seal_now().unwrap();
        for id in 0..15 {
            t.delete(id).unwrap();
        }
        assert!(t.merge_now().unwrap());
        assert_eq!((t.segment_count(), t.len()), (0, 0));
    }

    #[test]
    fn insert_mode_merges_by_insertion_and_gives_the_answers_of_the_rows() {
        let mut c = Config::defaults();
        c.build_threads = 1;
        c.merge_mode = MergeMode::Insert;
        let t = TieredIndex::create_with(4, Metric::L2, c, SumOrder::Scalar).unwrap();
        let vec = |id: i64| vec![id as f32, 1.0, 0.0, (id % 3) as f32];
        for id in 0..40 {
            t.add(id, &vec(id)).unwrap();
        }
        t.seal_now().unwrap();
        for id in 40..60 {
            t.add(id, &vec(id)).unwrap();
        }
        t.seal_now().unwrap();
        for id in [2, 9, 30, 33, 45] {
            t.delete(id).unwrap();
        }
        t.add(5, &vec(500)).unwrap(); // a replace of a row of the largest segment
        t.add(50, &vec(501)).unwrap(); // a replace of a row of the other one
        t.seal_now().unwrap();
        assert_eq!(t.segment_count(), 3);
        let live = t.len();
        assert!(t.merge_now().unwrap());
        assert_eq!(t.segment_count(), 1);
        assert_eq!(t.len(), live);
        let mut s = Scratch::new();
        let p = SearchParams::new(1, 200);
        for id in 0..60 {
            let (want, v) = match id {
                5 => (5, vec(500)),
                50 => (50, vec(501)),
                _ => (id, vec(id)),
            };
            let hits = t.search(&v, &p, &mut s).unwrap();
            if [2, 9, 30, 33, 45].contains(&id) {
                assert!(hits.iter().all(|h| h.id != id), "deleted id {id} is a hit");
            } else {
                assert_eq!(hits.first().map(|h| h.id), Some(want), "id {id}");
            }
        }
        assert_eq!(
            t.view().unwrap().segments()[0].info().n,
            live,
            "no hidden row is left in the merged segment"
        );
    }

    /// every stored row of the tier by id: the bits of its elements (the fp16 copy widens exactly, so equal floats are equal half words)
    fn stored_bits(t: &TieredIndex) -> std::collections::BTreeMap<i64, Vec<u32>> {
        let mut rows = std::collections::BTreeMap::new();
        for seg in t.view().unwrap().segments() {
            for row in 0..seg.info().n {
                let bits = seg.row_vector(row).iter().map(|x| x.to_bits()).collect();
                rows.insert(seg.ids[row], bits);
            }
        }
        rows
    }

    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn a_cosine_merge_keeps_the_stored_half_words_bit_for_bit() {
        for mode in [MergeMode::Insert, MergeMode::Rebuild] {
            let mut c = Config::defaults();
            c.build_threads = 1;
            c.merge_mode = mode;
            c.graph.fp16 = true;
            let t = TieredIndex::create_with(8, Metric::Cosine, c, SumOrder::Scalar).unwrap();
            let vec = |id: i64| -> Vec<f32> {
                if id == 0 {
                    // a row whose unit form moves by one half-float step when it is normalized a second time (found by a check of the arithmetic, #570)
                    return vec![-3.0, -3.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
                }
                (0..8)
                    .map(|j| ((id * 7919 + j * 104_729) % 2003) as f32 / 1000.0 - 1.0)
                    .collect()
            };
            for id in 0..1500 {
                t.add(id, &vec(id)).unwrap();
            }
            t.seal_now().unwrap();
            for id in 1500..3000 {
                t.add(id, &vec(id)).unwrap();
            }
            t.seal_now().unwrap();
            assert_eq!(t.segment_count(), 2);
            let before = stored_bits(&t);
            assert!(t.merge_now().unwrap());
            assert_eq!(t.segment_count(), 1);
            let after = stored_bits(&t);
            assert_eq!(before.len(), 3000);
            assert_eq!(before, after, "{mode:?}: a merge changed a stored vector");
        }
    }
}
