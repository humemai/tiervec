//! The walk of layer 0 on the 1-bit records of a segment (`rabitq/records.rs`, issue #803). The rows are ordered by the 1-bit estimate of
//! their distance, and the 8-bit distance is computed only for a row whose lower bound can still beat the worst of the `k` results. The walk
//! stops as `beam` does, on estimates. The results carry 8-bit distances alone.
//!
//! The candidate list is one sorted array, as the search buffer of RaBitQ-Library's HNSW is (Apache-2.0, `hnsw_search_impl.hpp` read; nothing
//! copied). Under a filter, and for a very long list, it is the two heaps of `beam`.

use super::*;
use crate::rabitq::records::OneBit;

/// The candidate list is this much longer than `ef`, as `ef + ef / WIDER`, because an estimate orders the rows less well than the 8-bit
/// distance does: an `ef` then finds about what it finds in the walk on the 8-bit codes (issue #803).
const WIDER: usize = 4;

/// A longer candidate list is kept as heaps also when every row passes: an insert into the sorted array moves what lies behind it.
pub(super) const SORTED_MOST: usize = 1_024;

/// Hidden rows do not count toward the length of the list, so a walk through a region of deleted rows makes the array long. One that is
/// longer than this goes on with the two heaps.
const LONG: usize = if cfg!(test) { 100 } else { 4 * SORTED_MOST };

/// The marks of a candidate, beside the number of its row: a segment has fewer than 2^30 rows (`TieredIndex::most_rows`).
const DONE: u32 = 1 << 31;
const HIDDEN: u32 = 1 << 30;
const ROW: u32 = HIDDEN - 1;

/// The candidates of a walk, nearest first, each with a mark for "expanded" and one for "hidden": all that were seen, up to the `cap`-th row
/// that is not hidden. A hidden row leads the walk on and does not count toward `cap`. The walk expands the rows that the two heaps of `beam`
/// expand, in their order, but for rows at exactly the same distance: a row behind the `cap`-th one that is not hidden would never be
/// expanded there, since that one only moves nearer.
#[derive(Default)]
pub(super) struct Sorted {
    items: Vec<(f32, u32)>,
    cap: usize,
    /// the rows of `items` that are not hidden; when they are `cap`, the last item is one of them
    shown: usize,
    cursor: usize,
}

impl Sorted {
    pub(super) fn clear(&mut self, cap: usize) {
        self.items.clear();
        (self.cap, self.shown, self.cursor) = (cap.max(1), 0, 0);
    }

    /// whether a row at `key` is a candidate: a caller asks before `insert`, and asks whether the row is hidden only when it is one
    #[inline]
    pub(super) fn takes(&self, key: f32) -> bool {
        self.shown < self.cap || self.items.last().is_some_and(|l| key < l.0)
    }

    /// adds a row that `takes` takes
    #[inline]
    pub(super) fn insert(&mut self, key: f32, row: u32, hidden: bool) {
        debug_assert!(self.takes(key) && row <= ROW);
        // a NaN distance (a NaN in the row or in the query) compares with nothing: it ranks last, and the walk can still go through its row
        let key = if key.is_nan() { f32::INFINITY } else { key };
        let at = self.items.partition_point(|x| x.0 <= key);
        self.cursor = self.cursor.min(at);
        if hidden {
            self.items.insert(at, (key, row | HIDDEN));
            return;
        }
        if self.shown == self.cap {
            self.items.pop();
        } else {
            self.shown += 1;
        }
        self.items.insert(at, (key, row));
        if self.shown == self.cap {
            // hidden rows behind the new `cap`-th row
            while self.items.last().is_some_and(|x| x.1 & HIDDEN != 0) {
                self.items.pop();
            }
        }
    }

    pub(super) fn is_long(&self) -> bool {
        self.items.len() > LONG
    }

    /// Moves the list into the heaps of `beam`: the rows that are not expanded into `candidates`, the ones that are not hidden into `nearest`,
    /// keys negated.
    pub(super) fn move_to(&mut self, candidates: &mut Heap, nearest: &mut Heap) {
        for (key, x) in self.items.drain(..) {
            if x & DONE == 0 {
                candidates.push(key, x & ROW);
            }
            if x & HIDDEN == 0 {
                nearest.push(-key, x & ROW);
            }
        }
    }

    /// the nearest row that is not expanded
    pub(super) fn peek(&mut self) -> Option<u32> {
        while let Some(x) = self.items.get(self.cursor) {
            if x.1 & DONE == 0 {
                return Some(x.1 & ROW);
            }
            self.cursor += 1;
        }
        None
    }

    /// `peek`, and marks the row as expanded
    pub(super) fn pop(&mut self) -> Option<u32> {
        let row = self.peek()?;
        self.items[self.cursor].1 |= DONE;
        Some(row)
    }

    /// `peek`, and the row that is not expanded after it
    pub(super) fn peek_two(&mut self) -> (Option<u32>, Option<u32>) {
        let next = self.peek();
        let after = next.and_then(|_| {
            let mut rest = self.items[self.cursor + 1..].iter();
            rest.find(|x| x.1 & DONE == 0).map(|x| x.1 & ROW)
        });
        (next, after)
    }

    /// the rows of the array that are not hidden with their keys, smallest key first
    pub(super) fn rows(&self) -> impl Iterator<Item = (f32, u32)> + '_ {
        let shown = self.items.iter().filter(|x| x.1 & HIDDEN == 0);
        shown.map(|x| (x.0, x.1 & ROW))
    }
}

/// the part of a `Scratch` that only this walk uses
#[derive(Default)]
pub(super) struct Lists {
    pub(super) sorted: Sorted,
    /// the estimates of the passing rows of the beam, keys negated: the top is the worst
    pool: Heap,
    /// the rows of one neighbor list that are visited for the first time, their estimates, and those that get an 8-bit distance
    pick: Vec<u32>,
    found: Vec<(f32, f32)>,
    need: Vec<u32>,
}

impl Search<'_> {
    /// `beam` and `walk_first` on the records: the same budget of visits, the same sample of the filter (`below`; 0.0: none), and the same
    /// place for the results (`s.out`, the `k` nearest by 8-bit distance). Returns the rows that it looked at, or `None` where the exact
    /// scan has to answer.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn beam_one_bit(
        &self,
        s: &mut Scratch,
        one: &OneBit,
        entry: usize,
        entry_distance: f32,
        (ef, k): (usize, usize),
        budget: usize,
        below: f64,
    ) -> Option<usize> {
        let q = RabitqQuery::new(&one.rq, &s.query);
        let cap = ef.saturating_add(ef / WIDER);
        let budget = if budget > 0 {
            budget.max(cap.saturating_mul(50))
        } else {
            0
        };
        let mut open = !self.sorts(cap);
        let ask = self.ahead != Ahead::No;
        let mut lists = std::mem::take(&mut s.one_bit);
        let Lists {
            sorted,
            pool,
            pick,
            found,
            need,
        } = &mut lists;
        sorted.clear(cap);
        pool.clear();
        s.candidates.clear();
        s.results.clear();
        let mut calls = if below > 0.0 {
            cap.saturating_mul(WALK_FIRST)
        } else {
            0
        };
        let (mut visited, mut asked) = (0usize, 1usize);
        s.stamp[entry] = s.walk;
        let first = one.estimate(&q, entry).0;
        let passes = self.passes(entry);
        if open {
            s.candidates.push(first, entry as u32);
            if passes {
                pool.push(-first, entry as u32);
            }
        } else {
            sorted.insert(first, entry as u32, !passes);
        }
        let mut stopped = self.stop(s, 1);
        if passes && !stopped {
            s.results.push(-entry_distance, entry as u32);
        }
        let mut over = false;
        while !stopped {
            if !open && sorted.is_long() {
                sorted.move_to(&mut s.candidates, pool);
                open = true;
            }
            let nearest = if open {
                let worst = pool.top().filter(|_| pool.len() >= cap);
                (s.candidates.top())
                    .filter(|&(estimate, _)| worst.is_none_or(|(key, _)| estimate <= -key))
                    .map(|(_, row)| row)
            } else {
                sorted.peek()
            };
            let Some(c) = nearest else { break };
            if budget > 0 && visited > budget {
                over = true;
                break;
            }
            if calls > 0 && asked > calls {
                if self.stop(s, SAMPLE) || scan_first(below, self.seg.info.n, |r| self.passes(r)) {
                    over = true;
                    break;
                }
                calls = 0;
            }
            if open {
                s.candidates.pop();
            } else {
                sorted.pop();
            }
            let c = c as usize;
            s.expands(c);
            // the row that is next as things stand, so that its list is on its way while the rows of this one are scored: a neighbor of this
            // one can still come before it, and is then asked for below
            let next = if open {
                s.candidates.top().map(|(_, row)| row)
            } else {
                sorted.peek()
            };
            self.ask_links(next, None);
            let list = self.seg.links0(c);
            stopped = self.gather(s, list, pick);
            visited += pick.len();
            count_walk(0, 1);
            count_walk(1, pick.len());
            if ask {
                for &x in pick.iter() {
                    one.prefetch(x as usize);
                }
            }
            found.clear();
            let (quads, rest) = pick.as_chunks::<4>();
            for &g in quads {
                found.extend(one.estimate4(&q, g));
            }
            for &x in rest {
                found.push(one.estimate(&q, x as usize));
            }
            need.clear();
            for (&x, &(estimate, bound)) in pick.iter().zip(found.iter()) {
                let possible = s.results.len() < k
                    || s.results
                        .top()
                        .is_some_and(|(key, _)| estimate - bound < -key);
                let candidate = if open {
                    pool.len() < cap || pool.top().is_some_and(|(key, _)| estimate < -key)
                } else {
                    sorted.takes(estimate)
                };
                // the filter is asked only about a row that it can make a difference for
                let passes = (candidate || possible) && self.passes(x as usize);
                if passes && possible {
                    need.push(x);
                }
                if !candidate {
                    continue;
                }
                asked += 1;
                if !open {
                    sorted.insert(estimate, x, !passes);
                    continue;
                }
                s.candidates.push(estimate, x);
                if passes {
                    pool.push(-estimate, x);
                    if pool.len() > cap {
                        pool.pop();
                    }
                }
            }
            // the neighbor list of the row that is expanded next
            if ask {
                if open {
                    self.ask_links(s.candidates.top().map(|(_, row)| row), None);
                } else {
                    let (next, after) = sorted.peek_two();
                    self.ask_links(next, after);
                }
            }
            count_walk(2, need.len());
            if !need.is_empty() {
                let mut dist = std::mem::take(&mut s.dist);
                self.score_rows(&s.query, need, &mut dist);
                for (&x, &d) in need.iter().zip(&dist) {
                    if s.results.len() < k || s.results.top().is_some_and(|(key, _)| d < -key) {
                        s.results.push(-d, x);
                        if s.results.len() > k {
                            s.results.pop();
                        }
                    }
                }
                s.dist = dist;
            }
        }
        s.one_bit = lists;
        if over {
            return None;
        }
        s.drain_results();
        Some(visited + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::Sorted;
    use crate::{Config, IdVector, Metric, Scratch, TieredIndex};

    #[test]
    fn a_nan_key_ranks_last_and_is_still_expanded() {
        let mut sorted = Sorted::default();
        sorted.clear(2);
        sorted.insert(f32::NAN, 7, false);
        assert_eq!(sorted.pop(), Some(7));
        sorted.insert(1.0, 1, false);
        sorted.insert(2.0, 2, false);
        assert!(!sorted.takes(f32::NAN));
        assert_eq!(
            (sorted.pop(), sorted.pop(), sorted.pop()),
            (Some(1), Some(2), None)
        );
    }

    #[test]
    fn a_nan_query_walks_and_does_not_scan_the_segment() {
        let (n, dim) = (4_000usize, 16usize);
        let t = TieredIndex::create(dim, Metric::Cosine, Config::defaults()).unwrap();
        t.rebuild_from((0..n).map(|i| {
            IdVector {
                id: i as i64,
                v: (0..dim)
                    .map(|d| (((i * 31 + d * 17) % 101) as f32) - 50.0)
                    .collect(),
            }
        }))
        .unwrap();
        let mut s = Scratch::new();
        let hits = t
            .search(&vec![f32::NAN; dim], &t.default_params(10), &mut s)
            .unwrap();
        assert_eq!(hits.len(), 10);
        assert!(s.distance_work() < n as u64 / 2, "{}", s.distance_work());
    }

    #[test]
    fn the_list_ends_at_the_last_row_that_counts_and_hidden_rows_do_not() {
        let mut sorted = Sorted::default();
        sorted.clear(2);
        for (key, row, hidden) in [(5.0, 5, true), (3.0, 3, false), (9.0, 9, false)] {
            assert!(sorted.takes(key));
            sorted.insert(key, row, hidden);
        }
        // two rows count: nothing behind the second of them is a candidate
        assert!(!sorted.takes(9.5));
        sorted.insert(1.0, 1, true);
        // 9 falls out, and 5 behind the new second row with it
        sorted.insert(2.0, 2, false);
        let popped: Vec<u32> = std::iter::from_fn(|| sorted.pop()).collect();
        assert_eq!(popped, [1, 2, 3]);
        assert_eq!(sorted.rows().collect::<Vec<_>>(), [(2.0, 2), (3.0, 3)]);
    }

    fn row(id: i64, dim: usize) -> Vec<f32> {
        let mut x = (id as u64 + 3).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        (0..dim)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 40) as f32 / (1u64 << 24) as f32 - 0.5
            })
            .collect()
    }

    /// a filter that lets every row pass: under it the walk keeps the two heaps
    struct All;

    impl crate::IdFilter for All {
        fn allows(&self, _: i64) -> bool {
            true
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn the_list_and_the_heaps_walk_the_same_way_past_deleted_rows() {
        // 512 dimensions: the walk on the records; 24: the walk on the 8-bit codes. One row of nine is deleted, or all but one of five, with
        // which the list gets so long that the walk goes on with the heaps
        for (dim, n, most) in [
            (512, 2_500, false),
            (24, 3_000, false),
            (512, 2_500, true),
            (24, 3_000, true),
        ] {
            let gone = |id: i64| if most { id % 5 != 0 } else { id % 9 == 0 };
            let mut cfg = Config::defaults();
            cfg.graph.sq8 = true;
            cfg.graph.sq8_only = true;
            cfg.merge_mode = crate::MergeMode::Grow;
            cfg.dead_fraction = 0.5;
            let t = TieredIndex::create(dim, Metric::Cosine, cfg).unwrap();
            t.rebuild_from((0..n).map(|id| IdVector {
                id,
                v: row(id, dim),
            }))
            .unwrap();
            for id in (0..n).filter(|&id| gone(id)) {
                t.delete(id).unwrap();
            }
            let (mut a, mut b) = (Scratch::new(), Scratch::new());
            for q in 0..40 {
                let q = row(1_000_000 + q, dim);
                let params = || t.default_params(10).compact_ef(60);
                let list = t.search(&q, &params(), &mut a).unwrap();
                let heaps = t.search(&q, &params().filter(&All), &mut b).unwrap();
                assert_eq!(list, heaps, "dim {dim}");
                assert_eq!((list.len(), a.distance_work()), (10, b.distance_work()));
                assert!(list.iter().all(|h| !gone(h.id)), "a deleted row");
            }
            assert!(most || a.distance_work() < 40 * n as u64 / 2, "it scanned");
            assert_eq!(a.scans, 0, "it scanned");
        }
    }
}
