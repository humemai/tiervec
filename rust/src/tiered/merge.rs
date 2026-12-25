//! Merge: the segments that a rule picks are rebuilt into one (or, above the size limit, into several), without the rows that are hidden.
//!
//! The rules are those of `pickMerge` of the Java `TieredIndex` (docs/DESIGN.md, "Merge"): the size-ratio trigger, the count rule
//! (`max_segments`, `merge_fan`), the dead rule (`dead_fraction`) and, for `merge_now`, every segment that has hidden rows or room. The rows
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

/// The segment of `among` (indexes into `segs`, not empty) with the most live rows; ties go to the oldest. Of all segments it is the largest
/// one, of the segments that a merge takes it is the one whose graph the merge can copy (`MergeMode::Insert`).
pub(crate) fn largest_of(segs: &[Shape], among: impl IntoIterator<Item = usize>) -> usize {
    among
        .into_iter()
        .max_by_key(|&i| (segs[i].live(), std::cmp::Reverse(i)))
        .unwrap_or(0)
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
    let largest = largest_of(segs, 0..ns);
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

/// `pick` for the in-memory tier, which under `MergeMode::Grow` keeps one graph: a segment beside the large one, which a seal during a
/// compaction left, is folded into it at once. The SQLite adapter, which grows the graph of a segment in the same way, asks this too.
pub(crate) fn pick_in_tier(
    segs: &[Shape],
    force: bool,
    cap: usize,
    cfg: &Config,
) -> Option<Vec<usize>> {
    let fits = || segs.iter().map(Shape::live).sum::<usize>() <= cap;
    if !force && cfg.grows() && segs.len() >= 2 && fits() {
        return Some((0..segs.len()).collect());
    }
    pick(segs, force, cap, cfg)
}

/// What `MergeMode::Insert` asks about a merge and its base, the largest segment that the merge takes (`largest_of`). The tier and the SQLite
/// adapter both ask here; what only one kind of storage needs to know, they check themselves.
pub(crate) struct Reuse {
    /// the live rows of all inputs, which are the rows of the result
    pub(crate) rows: usize,
    /// the most rows of one segment
    pub(crate) cap: usize,
    /// the rows of the base, the hidden ones included
    pub(crate) base_rows: usize,
    pub(crate) base_hidden: usize,
    /// whether the graph of the base has the settings of the index (`same_graph`)
    pub(crate) same_graph: bool,
    /// the rows hidden and inserted since the graph of the base was built from all rows; 0 where nobody counts them
    pub(crate) base_churn: u64,
}

impl Reuse {
    /// The churn of the result when the graph of the base may be copied, `None` when the merge builds from all rows: the result has rows and
    /// fits one segment, the graph has the settings of the index, the hidden share of the base is at most `dead_fraction`, and the churn is at
    /// most `churn_limit` times the rows of the result.
    pub(crate) fn churn(&self, dead_fraction: f64, churn_limit: f64) -> Option<u64> {
        if self.rows == 0
            || self.rows > self.cap
            || !self.same_graph
            || self.base_hidden as f64 > dead_fraction * self.base_rows as f64
        {
            return None;
        }
        let added = self.rows - (self.base_rows - self.base_hidden);
        let churn = self.base_churn + (self.base_hidden + added) as u64;
        (churn as f64 <= churn_limit * self.rows as f64).then_some(churn)
    }
}

/// whether the graph of a segment can be copied and grown for `now`: the same shape (the codes can be remade)
pub(crate) fn same_graph(built: &Segment, now: &GraphParams) -> bool {
    let i = built.info();
    i.m == now.m
        && i.ef_construction == now.ef_construction
        && i.alpha == now.alpha
        && i.flat == now.flat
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
        pick_in_tier(&shapes, false, cap, &w.cfg).is_some_and(|idx| !idx.is_empty())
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
            let Some(mut idx) = pick_in_tier(&shapes, force, cap, &w.cfg) else {
                return Ok(MergeOutcome::Idle);
            };
            if idx.is_empty() {
                return Ok(MergeOutcome::Idle);
            }
            // Under `Grow` a merge of all segments copies the large graph. When the budget or the host refuses that, a due merge takes the
            // other segments among themselves, and fewer of them, the smallest, until it fits, so that what seals left does not pile up
            let large = largest_of(&shapes, 0..shapes.len());
            let fewer = |idx: &mut Vec<usize>| {
                if force || !w.cfg.grows() || idx.len() <= 2 {
                    return false;
                }
                if idx.contains(&large) {
                    idx.retain(|&i| i != large);
                } else {
                    let half = (idx.len() / 2).max(2);
                    idx.sort_by_key(|&i| shapes[i].live());
                    idx.truncate(half);
                    idx.sort_unstable();
                }
                true
            };
            loop {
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
                // MergeMode.INSERT: the graph of the base, the largest segment that the merge takes, is copied and the rows of the others are
                // inserted, when `Reuse` allows it. The tier counts no churn, so it sets no limit on it. A merge of one segment builds anew: with
                // `merge_now` a host gets a graph that is made from all rows (under `Grow` only when the merge takes one segment)
                let base = largest_of(&shapes, idx.iter().copied());
                let mut insert = idx.iter().position(|&i| i == base).filter(|&at| {
                    let reuse = Reuse {
                        rows: visible,
                        cap,
                        base_rows: shapes[base].n,
                        base_hidden: seen[at].iter().map(|b| b.count_ones() as usize).sum(),
                        same_graph: same_graph(&picked[at].segment, &w.cfg.graph),
                        base_churn: 0,
                    };
                    // under `Grow` a merge that is due copies the graph also of one segment, whatever its hidden share: that is its compaction
                    if w.cfg.grows() {
                        (!force || idx.len() > 1) && reuse.churn(1.0, f64::INFINITY).is_some()
                    } else {
                        w.cfg.merge_mode != MergeMode::Rebuild
                            && idx.len() > 1
                            && reuse.churn(w.cfg.dead_fraction, f64::INFINITY).is_some()
                    }
                });
                // whether the merge takes the largest segment of the tier
                let big_merge = idx.contains(&largest_of(&shapes, 0..shapes.len()));
                // an INSERT merge copies every physical row of its base before the hidden ones are dropped, so it is charged for them (#466); when
                // only the rebuild fits, the rebuild runs
                let hidden_base = insert.map_or(0, |at| {
                    seen[at]
                        .iter()
                        .map(|b| b.count_ones() as usize)
                        .sum::<usize>()
                });
                // the cap is read once, before the estimate; the build gets this configuration, not a new read of the budget
                let mut pinned = self.pinned(&w.cfg, how);
                let mut checked = self.check_budget(
                    &w,
                    visible + hidden_base,
                    &pinned,
                    how,
                    "a merge",
                    Build::Merge {
                        force,
                        whole: insert.is_some(),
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
                        },
                    );
                    if checked.is_ok() {
                        insert = None;
                    }
                }
                let asked = match checked {
                    Err(Error::BuildRefused { .. }) if !force => {
                        if fewer(&mut idx) {
                            continue;
                        }
                        return Ok(MergeOutcome::Waited);
                    }
                    checked => checked?,
                };
                // the permit of the host: a due merge waits when it is refused, a forced one reports it
                let (permit, records) =
                    match self.permit(BuildKind::Merge, asked, "a merge", visible) {
                        Err(Error::BuildRefused { .. }) if !force => {
                            if fewer(&mut idx) {
                                continue;
                            }
                            return Ok(MergeOutcome::Waited);
                        }
                        permit => permit?,
                    };
                pinned.one_bit_walk = records > 0; // carried through the build
                let extra = asked.0 + records;
                break (
                    picked, seen, pinned, how, visible, insert, big_merge, permit, extra,
                );
            }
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
        // the vectors are read where they lie, one at a time by the build, as Java does (#458); a row of an fp16 copy is widened when the build
        // takes it (`SegmentRow`)
        let live =
            |at: usize, row: usize| insert != Some(at) && seen[at][row >> 6] >> (row & 63) & 1 == 0;
        // room for the rows that are listed below: not those of a graph that is copied
        let listed = (picked.iter().enumerate())
            .filter(|&(at, _)| insert != Some(at))
            .map(|(_, p)| p.rows())
            .sum::<usize>();
        let mut rows = Vec::with_capacity(listed.min(visible));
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
                rows.push((seg.ids[row], ver, SegmentRow(seg, row)));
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
                    flat: info.flat,
                    pruned_degree: cfg.graph.pruned_degree,
                    fp16: cfg.graph.fp16,
                    sq8_only: cfg.graph.sq8_only,
                    rabitq_bits: cfg.graph.rabitq_bits,
                    sq8_centered: cfg.graph.sq8_centered,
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
                    cfg.one_bit_walk,
                )?]
            }
            None => {
                let mean = kept_mean(&cfg.graph, &picked, &seen);
                self.build_segments(&rows, &cfg, how, rate, true, beside, None, &mean)?
            }
        };
        let mut merged = merged;
        if insert.is_none() {
            self.renumber_built(&mut merged); // built from all rows: its chunks are its own
        }
        self.cut_for_mode(&mut merged);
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
        // the graph's lists are many small blocks that glibc would keep (issues #703 and #752). After every merge: what the small merges of a
        // load leave is not all used again by the next, and it adds up. No lock is held here
        crate::trim::give_back_freed();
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

/// The mean that a merge which builds from all rows codes them about, empty when it takes a new one. Under `graph.sq8Only` (issue #779) the
/// rows of the inputs are decoded codes: coded again about the mean that they were coded about, they keep their values. The mean is that of
/// the input with the most visible rows that has one (the oldest on a tie), so that only the rows of the other inputs are coded anew.
fn kept_mean(graph: &GraphParams, picked: &[Arc<SealedPart>], seen: &[Vec<u64>]) -> Vec<f32> {
    if !(graph.sq8_only && graph.centered()) {
        return Vec::new();
    }
    picked
        .iter()
        .zip(seen)
        .filter_map(|(part, hidden)| {
            let mean = &part.segment.sq8.as_ref()?.mean;
            let gone: usize = hidden.iter().map(|w| w.count_ones() as usize).sum();
            (!mean.is_empty()).then(|| (part.rows() - gone, mean))
        })
        .rev()
        .max_by_key(|&(visible, _)| visible)
        .map_or_else(Vec::new, |(_, mean)| mean.clone())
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

    /// Issue #809: a merge of small segments copies the graph of the larger of them. Seen by the mean of the codes, which an insert merge
    /// takes over from its base, and a rebuild from all rows takes anew.
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn insert_mode_keeps_the_graph_of_the_largest_small_segment() {
        let mut c = Config::defaults();
        c.build_threads = 1;
        c.merge_mode = MergeMode::Insert;
        c.graph.sq8 = true;
        c.graph.sq8_centered = Some(true);
        c.merge_trigger_ratio = 0.0;
        c.max_segments = 2;
        let t = TieredIndex::create_with(4, Metric::L2, c, SumOrder::Scalar).unwrap();
        for (from, to) in [(0i64, 300i64), (300, 400), (400, 440)] {
            for id in from..to {
                t.add(id, &[id as f32, 1.0, 0.0, (id % 3) as f32]).unwrap();
            }
            t.seal_now().unwrap();
        }
        let segment = |rows: usize| {
            let view = t.view().unwrap();
            let seg = view.segments().into_iter().find(|s| s.info().n == rows);
            seg.map(|s| s.sq8.as_ref().unwrap().mean.clone())
        };
        let base = segment(100).unwrap();
        assert!(t.merge_if_due().unwrap());
        assert_eq!(t.segment_count(), 2);
        assert_eq!(
            segment(140),
            Some(base),
            "the base of the merge was rebuilt"
        );
    }

    /// A forced merge of one segment builds its graph from all rows, also in `Insert` mode: seen by the mean of the codes, which is that of the
    /// rows that are left, and in an insert merge would be that of the segment before.
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn insert_mode_rebuilds_a_forced_merge_of_one_segment() {
        let mut c = Config::defaults();
        c.build_threads = 1;
        c.merge_mode = MergeMode::Insert;
        c.graph.sq8 = true;
        c.graph.sq8_centered = Some(true);
        let t = TieredIndex::create_with(4, Metric::L2, c, SumOrder::Scalar).unwrap();
        for id in 0..300i64 {
            t.add(id, &[id as f32, 1.0, 0.0, (id % 3) as f32]).unwrap();
        }
        t.seal_now().unwrap();
        let mean = || {
            let view = t.view().unwrap();
            let seg = view.segments()[0];
            seg.sq8.as_ref().unwrap().mean.clone()
        };
        let before = mean();
        for id in 0..10 {
            assert!(t.delete(id).unwrap());
        }
        assert!(t.merge_now().unwrap());
        assert_eq!((t.segment_count(), t.len()), (1, 290));
        assert!(mean()[0] > before[0] + 1.0, "the graph was copied");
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
