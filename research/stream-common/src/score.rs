//! The scorer of tiervec#723 (moved here for #752): percentiles, recall@10 against the exact answers, the per-class latency record and its JSON,
//! the choice of the search effort, and the limits of the update test.
use crate::Res;
use crate::data::K;

pub fn pct(v: &mut [u64], p: f64) -> u64 {
    if v.is_empty() {
        return 0;
    }
    v.sort_unstable();
    v[((v.len() - 1) as f64 * p).round() as usize]
}
#[derive(Default)]
pub struct Lat {
    pub us: Vec<u64>,
    /// latency from the scheduled start (service time plus the wait behind late operations)
    pub sch: Vec<u64>,
    /// the index (1-based) of each operation in the stream, parallel to `us`
    pub at: Vec<u32>,
    /// the time of each operation that went into waiting for the write gate and for SQLite's write lock (microseconds), and the sums of the two
    pub wait: Vec<u64>,
    pub wait_gate: u64,
    pub wait_lock: u64,
    pub bytes: u64,
    pub cnt: [u64; 3],
    pub slow: Vec<(u64, usize)>,
}
impl Lat {
    pub fn push(&mut self, us: u64, sch: u64, idx: usize, wg: u64, wl: u64) {
        self.wait.push(wg + wl);
        self.wait_gate += wg;
        self.wait_lock += wl;
        self.us.push(us);
        self.sch.push(sch);
        self.at.push(idx as u32);
        self.slow.push((sch, idx));
        if self.slow.len() > 64 {
            self.slow.sort_unstable_by(|a, b| b.cmp(a));
            self.slow.truncate(5);
        }
    }
    /// latency of these operations in each tenth of the operations that were done (also when the run stopped early): n, p50 and p99 of the
    /// service time and of the time from the schedule, so a slow growth shows
    pub fn by_tenth(&self, done: usize) -> String {
        let mut parts = Vec::new();
        for t in 0..10usize {
            let (mut us, mut sch) = (Vec::new(), Vec::new());
            for k in 0..self.at.len() {
                if (self.at[k] as usize - 1) * 10 / done.max(1) == t {
                    us.push(self.us[k]);
                    sch.push(self.sch[k]);
                }
            }
            parts.push(format!(
                "{{\"tenth\":{},\"n\":{},\"p50_us\":{},\"p99_us\":{},\"sched_p50_us\":{},\"sched_p99_us\":{}}}",
                t + 1,
                us.len(),
                pct(&mut us, 0.5),
                pct(&mut us, 0.99),
                pct(&mut sch, 0.5),
                pct(&mut sch, 0.99)
            ));
        }
        format!("[{}]", parts.join(","))
    }
    pub fn json(&mut self) -> String {
        let n = self.us.len();
        let mean = if n == 0 {
            0.0
        } else {
            self.us.iter().sum::<u64>() as f64 / n as f64
        };
        let (over100, over1000) = (
            self.sch.iter().filter(|x| **x > 100_000).count(),
            self.sch.iter().filter(|x| **x > 1_000_000).count(),
        );
        // the work of an operation: its service time without the waits
        let work: Vec<u64> = self
            .us
            .iter()
            .zip(&self.wait)
            .map(|(u, w)| u.saturating_sub(*w))
            .collect();
        self.slow.sort_unstable_by(|a, b| b.cmp(a));
        let slow: Vec<String> = self
            .slow
            .iter()
            .take(3)
            .map(|(u, i)| format!("[{u},{i}]"))
            .collect();
        format!(
            "{{\"n\":{n},\"mean_us\":{mean:.1},\"p50_us\":{},\"p99_us\":{},\"max_us\":{},\"sched_p50_us\":{},\"sched_p99_us\":{},\"sched_max_us\":{},\"over_100ms\":{over100},\"over_1s\":{over1000},\"slowest\":[{}],\"wait_p50_us\":{},\"wait_p99_us\":{},\"wait_max_us\":{},\"wait_gate_sum_us\":{},\"wait_lock_sum_us\":{},\"work_p50_us\":{},\"work_p99_us\":{},\"work_max_us\":{},\"bytes_per_op\":{:.0},\"nbr_reads_per_op\":{:.1},\"nbr_writes_per_op\":{:.1},\"vec_reads_per_op\":{:.1}}}",
            pct(&mut self.us.clone(), 0.5),
            pct(&mut self.us.clone(), 0.99),
            self.us.iter().max().copied().unwrap_or(0),
            pct(&mut self.sch.clone(), 0.5),
            pct(&mut self.sch.clone(), 0.99),
            self.sch.iter().max().copied().unwrap_or(0),
            slow.join(","),
            pct(&mut self.wait.clone(), 0.5),
            pct(&mut self.wait.clone(), 0.99),
            self.wait.iter().max().copied().unwrap_or(0),
            self.wait_gate,
            self.wait_lock,
            pct(&mut work.clone(), 0.5),
            pct(&mut work.clone(), 0.99),
            work.iter().max().copied().unwrap_or(0),
            if n == 0 {
                0.0
            } else {
                self.bytes as f64 / n as f64
            },
            self.cnt[0] as f64 / n.max(1) as f64,
            self.cnt[1] as f64 / n.max(1) as f64,
            self.cnt[2] as f64 / n.max(1) as f64
        )
    }
}

pub fn recall(got: &[Vec<u32>], truth: &[Vec<u32>]) -> f64 {
    let mut hit = 0usize;
    for (g, t) in got.iter().zip(truth) {
        hit += g.iter().take(K).filter(|x| t.contains(x)).count();
    }
    // a query that has no result list, or a result list without a truth, counts as a miss
    hit as f64 / (got.len().max(truth.len()) * K) as f64
}

/// The least recall@10 that the update test accepts.
pub const RECALL_LIMIT: f64 = 0.95;

/// The limits of the update test (#723, #752): recall@10 at least 0.95 at every checkpoint, search p99 at most 100 ms and the slowest
/// operation at most 1 s, both from the scheduled start, and the run kept up with its schedule (it was not stopped).
pub fn meets_limits(recall_min: f64, search_p99_us: u64, slowest_us: u64, stopped: bool) -> bool {
    !stopped && recall_min >= RECALL_LIMIT && search_p99_us <= 100_000 && slowest_us <= 1_000_000
}

/// How far below the best recall of the sweep the chosen effort may be when no effort reaches the target.
pub const NEAR_BEST: f64 = 0.002;

/// The search effort the driver picks after the build, the same way for every candidate: the least effort of `recalls` (effort, recall@10 on
/// the tuning queries, any order) whose recall reaches `target`. When none does, the least effort whose recall is within `NEAR_BEST` of the best
/// one (and not below `RECALL_LIMIT` when the best is not), and `false`: above that point a library pays many times the work for a recall that the codes no longer give.
pub fn choose_effort(recalls: &[(f64, f64)], target: f64) -> Option<(f64, bool)> {
    let mut sorted: Vec<(f64, f64)> = recalls.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((e, _)) = sorted.iter().find(|(_, r)| *r >= target) {
        return Some((*e, true));
    }
    let best = sorted.iter().map(|(_, r)| *r).max_by(f64::total_cmp)?;
    let mut least = best - NEAR_BEST;
    if best >= RECALL_LIMIT {
        least = least.max(RECALL_LIMIT);
    }
    // a recall is a multiple of 1 / (queries * k): the small term keeps a difference of exactly NEAR_BEST in
    sorted
        .iter()
        .find(|(_, r)| *r >= least - 1e-9)
        .map(|(e, _)| (*e, false))
}

/// The efforts tried, one list for every library: the library test's runs take it as `--effort-grid`, the database test walks it itself.
pub const EFFORT_GRID: [f64; 22] = [
    10.0, 16.0, 20.0, 24.0, 32.0, 40.0, 48.0, 64.0, 80.0, 96.0, 120.0, 160.0, 192.0, 240.0, 320.0, 384.0, 480.0, 640.0, 800.0, 1000.0,
    1500.0, 2000.0,
];

/// The bisection between two grid values stops when they are this close, as a share of the upper one (or 1 apart).
pub const EFFORT_STEP: f64 = 0.02;

/// The search effort, one rule for every adapter. The grid is tried in ascending order up to the first value whose recall@10 on the tuning
/// queries reaches `target`; when none does, the least recall that `choose_effort` accepts takes the target's place. Then the integers between
/// that value and the grid value before it are bisected, down to a step of `EFFORT_STEP`, and the least effort that was tried and reaches it
/// is taken. `measure(effort, bisecting)` returns the recall. Returns the effort, its recall, and whether the target is met.
pub fn search_effort(
    grid: &[f64],
    target: f64,
    mut measure: impl FnMut(f64, bool) -> Res<f64>,
) -> Res<(f64, f64, bool)> {
    let mut recalls = Vec::new();
    for &e in grid {
        let r = measure(e, false)?;
        recalls.push((e, r));
        if r >= target {
            break; // grid values are ascending
        }
    }
    let (at, met) = choose_effort(&recalls, target).ok_or("empty effort grid")?;
    let best = recalls.iter().map(|x| x.1).fold(f64::MIN, f64::max);
    let need = if met {
        target
    } else if best >= RECALL_LIMIT {
        (best - NEAR_BEST).max(RECALL_LIMIT) - 1e-9
    } else {
        best - NEAR_BEST - 1e-9
    };
    let i = recalls.iter().position(|x| x.0 == at).unwrap_or(0);
    let (mut hi, mut hi_recall) = recalls[i];
    if i > 0 {
        let mut lo = recalls[i - 1].0;
        if lo.fract() == 0.0 && hi.fract() == 0.0 {
            while hi - lo > (hi * EFFORT_STEP).floor().max(1.0) {
                let mid = ((lo + hi) / 2.0).floor();
                let r = measure(mid, true)?;
                if r >= need {
                    (hi, hi_recall) = (mid, r);
                } else {
                    lo = mid;
                }
            }
        }
    }
    Ok((hi, hi_recall, met))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recall_counts_the_first_k_hits_found_in_the_truth() {
        let truth = vec![(1..=10).collect::<Vec<u32>>(), (11..=20).collect()];
        let got = vec![
            vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 99],                // 9 of 10
            vec![11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 1, 2], // extra hits past K are ignored
        ];
        assert!((recall(&got, &truth) - 19.0 / 20.0).abs() < 1e-12);
        let none = vec![vec![], vec![]];
        assert_eq!(recall(&none, &truth), 0.0);
        // a partial batch is not inflated: one perfect result list against two truth queries is 0.5
        assert_eq!(recall(&[truth[0].clone()], &truth), 0.5);
    }

    #[test]
    fn percentiles_use_the_nearest_rank_of_the_sorted_values() {
        let mut v: Vec<u64> = (1..=100).rev().collect();
        assert_eq!(pct(&mut v, 0.5), 51); // (99 * 0.5).round() = 50 -> value 51
        assert_eq!(pct(&mut v, 0.99), 99);
        assert_eq!(pct(&mut v, 1.0), 100);
        assert_eq!(pct(&mut [], 0.5), 0);
    }

    #[test]
    fn latency_record_counts_slow_operations_from_the_schedule() {
        let mut l = Lat::default();
        l.push(1_000, 2_000, 1, 0, 0);
        l.push(1_000, 150_000, 2, 0, 0); // waited behind a late operation: over 100 ms from the schedule
        l.push(1_000, 1_500_000, 3, 0, 0);
        let j = l.json();
        assert!(j.contains("\"n\":3"), "{j}");
        assert!(j.contains("\"over_100ms\":2"), "{j}");
        assert!(j.contains("\"over_1s\":1"), "{j}");
        assert!(j.contains("\"sched_max_us\":1500000"), "{j}");
        assert!(j.contains("\"p50_us\":1000"), "{j}");
        let t = l.by_tenth(3);
        assert!(t.starts_with("[{\"tenth\":1,\"n\":1"), "{t}");
    }

    #[test]
    fn serializing_does_not_reorder_the_records_that_by_tenth_reads() {
        let mut l = Lat::default();
        l.push(1_000, 2_000, 1, 0, 0);
        l.push(100, 200, 2, 0, 0);
        let before = l.by_tenth(2);
        let _ = l.json();
        assert_eq!(l.by_tenth(2), before);
    }

    #[test]
    fn effort_is_the_least_that_reaches_the_target() {
        let r = [(160.0, 0.97), (40.0, 0.90), (80.0, 0.951), (320.0, 0.99)];
        assert_eq!(choose_effort(&r, 0.95), Some((80.0, true)));
        assert_eq!(
            choose_effort(&r, 0.999),
            Some((320.0, false)),
            "none reaches it: the best, and the target is not met"
        );
        assert_eq!(
            choose_effort(&[(10.0, 0.5), (20.0, 0.5)], 0.95),
            Some((10.0, false))
        );
        assert_eq!(choose_effort(&[], 0.95), None);
        assert_eq!(
            choose_effort(&[(240.0, 0.9492), (480.0, 0.9510)], 0.97),
            Some((480.0, false)),
            "no effort below the limit while another one is above it"
        );
        let flat = [
            (80.0, 0.946),
            (240.0, 0.9575),
            (480.0, 0.9591),
            (2000.0, 0.9595),
        ];
        assert_eq!(
            choose_effort(&flat, 0.97),
            Some((240.0, false)),
            "the codes give no more: the least effort near the best, not the last thousandth at eight times the work"
        );
    }

    #[test]
    fn limits_are_the_three_of_the_issue_and_a_stopped_run_fails() {
        assert!(meets_limits(0.95, 100_000, 1_000_000, false));
        assert!(!meets_limits(0.949, 10, 10, false));
        assert!(!meets_limits(0.99, 100_001, 10, false));
        assert!(!meets_limits(0.99, 10, 1_000_001, false));
        assert!(!meets_limits(0.99, 10, 10, true));
    }
}
