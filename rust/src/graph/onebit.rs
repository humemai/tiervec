//! The walk of layer 0 on the 1-bit records of a segment (`rabitq/records.rs`, issue #803). The rows are ordered by the 1-bit estimate of
//! their distance, and the 8-bit distance is computed only for a row whose lower bound can still beat the worst of the `k` results. The walk
//! stops as `beam` does, on estimates. The results carry 8-bit distances alone.
//!
//! The candidate list is one sorted array when nothing is hidden or filtered, as the search buffer of RaBitQ-Library's HNSW is (Apache-2.0,
//! `hnsw_search_impl.hpp` read; nothing copied). Otherwise, and for a very long list, it is the two heaps of `beam`, so that only rows that pass count
//! toward the beam.

use super::*;
use crate::rabitq::records::OneBit;

/// The candidate list is this much longer than `ef`, as `ef + ef / WIDER`, because an estimate orders the rows less well than the 8-bit
/// distance does: an `ef` then finds about what it finds in the walk on the 8-bit codes (issue #803).
const WIDER: usize = 4;

/// A longer candidate list is kept as heaps also when every row passes: an insert into the sorted array moves what lies behind it.
pub(super) const SORTED_MOST: usize = 1_024;

const DONE: u32 = 1 << 31;

/// the `cap` best estimates seen, nearest first, each with a mark for "expanded"
#[derive(Default)]
pub(super) struct Sorted {
    items: Vec<(f32, u32)>,
    cap: usize,
    cursor: usize,
}

impl Sorted {
    pub(super) fn clear(&mut self, cap: usize) {
        self.items.clear();
        (self.cap, self.cursor) = (cap, 0);
    }

    #[inline]
    pub(super) fn insert(&mut self, key: f32, row: u32) {
        // a NaN distance (a NaN in the row or in the query) compares with nothing: it ranks last, and the walk can still go through its row
        let key = if key.is_nan() { f32::INFINITY } else { key };
        if self.items.len() >= self.cap && self.items.last().is_some_and(|l| key >= l.0) {
            return;
        }
        let at = self.items.partition_point(|x| x.0 <= key);
        if self.items.len() >= self.cap {
            self.items.pop();
        }
        self.items.insert(at, (key, row));
        self.cursor = self.cursor.min(at);
    }

    /// the nearest row that is not expanded
    fn peek(&mut self) -> Option<u32> {
        while let Some(x) = self.items.get(self.cursor) {
            if x.1 & DONE == 0 {
                return Some(x.1);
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
            rest.find(|x| x.1 & DONE == 0).map(|x| x.1)
        });
        (next, after)
    }

    /// the rows of the array with their keys, smallest key first
    pub(super) fn rows(&self) -> impl Iterator<Item = (f32, u32)> + '_ {
        self.items.iter().map(|x| (x.0, x.1 & !DONE))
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
        // only rows that pass count toward the beam, which one sorted array cannot say
        let open = self.hidden.is_some() || self.filter.is_some() || cap > SORTED_MOST;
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
            sorted.insert(first, entry as u32);
        }
        let mut stopped = self.stop(s, 1);
        if passes && !stopped {
            s.results.push(-entry_distance, entry as u32);
        }
        let mut over = false;
        let width = usize::from(if s.expand == 0 { EXPAND } else { s.expand }).min(MAX_EXPAND);
        let mut front = [0usize; MAX_EXPAND];
        while !stopped {
            let c = if open {
                let Some((estimate, c)) = s.candidates.top() else {
                    break;
                };
                if pool.len() >= cap && pool.top().is_some_and(|(key, _)| estimate > -key) {
                    break;
                }
                if budget > 0 && visited > budget {
                    over = true;
                    break;
                }
                if calls > 0 && asked > calls {
                    if self.stop(s, SAMPLE)
                        || scan_first(below, self.seg.info.n, |r| self.passes(r))
                    {
                        over = true;
                        break;
                    }
                    calls = 0;
                    continue;
                }
                s.candidates.pop();
                c
            } else {
                let Some(c) = sorted.pop() else { break };
                c
            } as usize;
            // the rows of this step: the nearest, and as many of the next ones as the width allows and the walk would still expand
            front[0] = c;
            let mut taken = 1;
            // a walk with rows that it hides or filters widens only while the rows taken so far cannot reach the budget of visits, nor the
            // count at which walk first takes its sample: it then stops or samples where the walk of one row a step would. The count is
            // used also when no sample is due, so that the hits do not depend on `walk_first`
            let sample_at = cap.saturating_mul(WALK_FIRST);
            let links = |c: usize| (self.seg.off0[c + 1] - self.seg.off0[c]) as usize;
            let mut most = if open { links(c) } else { 0 };
            while taken < width {
                if open && ((budget > 0 && visited + most > budget) || asked + most > sample_at) {
                    break;
                }
                let next = if open {
                    let worst = pool.top().map(|(key, _)| -key);
                    match s.candidates.top() {
                        Some((estimate, next))
                            if pool.len() < cap || worst.is_none_or(|w| estimate <= w) =>
                        {
                            s.candidates.pop();
                            next
                        }
                        _ => break,
                    }
                } else {
                    let Some(next) = sorted.pop() else { break };
                    next
                };
                front[taken] = next as usize;
                taken += 1;
                if open {
                    most += links(next as usize);
                }
            }
            let front = &front[..taken];
            let list_of = |c: usize| {
                let (from, to) = (self.seg.off0[c] as usize, self.seg.off0[c + 1] as usize);
                self.seg.edges0.get(from..to).unwrap_or_default()
            };
            if ask {
                for &c in &front[1..] {
                    prefetch::range(list_of(c), 0, list_of(c).len());
                }
            }
            pick.clear();
            for &c in front {
                stopped = self.gather(s, list_of(c), pick);
                if stopped {
                    break;
                }
                count_walk(0, 1);
            }
            visited += pick.len();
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
                if !open {
                    if possible {
                        need.push(x);
                    }
                    sorted.insert(estimate, x);
                    continue;
                }
                let candidate =
                    pool.len() < cap || pool.top().is_some_and(|(key, _)| estimate < -key);
                // the filter is asked only about a row that it can make a difference for
                let passes = (candidate || possible) && self.passes(x as usize);
                if passes && possible {
                    need.push(x);
                }
                if candidate {
                    s.candidates.push(estimate, x);
                    asked += 1;
                    if passes {
                        pool.push(-estimate, x);
                        if pool.len() > cap {
                            pool.pop();
                        }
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
mod nan_tests {
    use super::Sorted;
    use crate::{Config, IdVector, Metric, Scratch, TieredIndex};

    #[test]
    fn a_nan_key_ranks_last_and_is_still_expanded() {
        let mut sorted = Sorted::default();
        sorted.clear(2);
        sorted.insert(f32::NAN, 7);
        assert_eq!(sorted.pop(), Some(7));
        sorted.insert(1.0, 1);
        sorted.insert(2.0, 2);
        sorted.insert(f32::NAN, 3);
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
}
