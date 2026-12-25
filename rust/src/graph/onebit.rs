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

    /// the first `n` rows that are not expanded
    pub(super) fn next(&mut self, n: usize) -> impl Iterator<Item = u32> + '_ {
        self.peek();
        let from = self.cursor.min(self.items.len());
        let rest = self.items[from..].iter();
        rest.filter(|x| x.1 & DONE == 0).take(n).map(|x| x.1)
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
    /// the candidates when rows are hidden, under `Walk::open_sorted`
    pub(super) marked: super::walk::Marked,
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
        // only rows that pass count toward the beam: two heaps, or (`Walk::open_sorted`, no filter) an array that knows which rows pass
        let mixed = self.hidden.is_some() || self.filter.is_some();
        let by_marks = mixed && s.switches.open_sorted && self.sorts(s, cap);
        let open = (mixed && !by_marks) || cap > SORTED_MOST;
        let ask = self.ahead != Ahead::No;
        let early = ask && s.switches.early_links;
        let width = usize::from(s.switches.width.max(1));
        let mut lists = std::mem::take(&mut s.one_bit);
        let Lists {
            sorted,
            marked,
            pool,
            pick,
            found,
            need,
        } = &mut lists;
        sorted.clear(cap);
        marked.clear(cap);
        pool.clear();
        s.candidates.clear();
        s.results.clear();
        let mut calls = if below > 0.0 {
            cap.saturating_mul(WALK_FIRST)
        } else {
            0
        };
        let (mut visited, mut asked) = (0usize, 1usize);
        s.mark(entry);
        let first = one.estimate(&q, entry).0;
        let passes = self.passes(entry);
        if open {
            s.candidates.push(first, entry as u32);
            if passes {
                pool.push(-first, entry as u32);
            }
        } else if by_marks {
            marked.insert(first, entry as u32, passes);
        } else {
            sorted.insert(first, entry as u32);
        }
        let mut stopped = self.stop(s, 1);
        if passes && !stopped {
            s.results.push(-entry_distance, entry as u32);
        }
        let mut over = false;
        while !stopped {
            // the neighbors of up to `width` candidates, which are then loaded and scored together
            pick.clear();
            let mut taken = 0;
            while taken < width && !stopped {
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
                } else if by_marks {
                    if budget > 0 && visited > budget {
                        over = marked.peek().is_some();
                        break;
                    }
                    if calls > 0 && asked > calls && marked.peek().is_some() {
                        if self.stop(s, SAMPLE)
                            || scan_first(below, self.seg.info.n, |r| self.passes(r))
                        {
                            over = true;
                            break;
                        }
                        calls = 0;
                        continue;
                    }
                    let Some(c) = marked.pop() else { break };
                    c
                } else {
                    let Some(c) = sorted.pop() else { break };
                    c
                } as usize;
                taken += 1;
                s.expands(c);
                count_walk(0, 1);
                if early {
                    // a guess at the next candidate: a neighbor of this one may still come before it
                    let next = if open {
                        s.candidates.top().map(|(_, row)| row)
                    } else if by_marks {
                        marked.peek()
                    } else {
                        sorted.peek_two().0
                    };
                    self.ask_links(next, None);
                }
                stopped = self.gather(s, self.seg.links0(c), pick);
            }
            if over || taken == 0 {
                break;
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
            // with several candidates a step, a list's worth of rows at a time, so that the bound follows the k-th as it moves
            let part = if width > 1 {
                2 * self.seg.info.m as usize
            } else {
                usize::MAX
            };
            let mut from = 0usize;
            loop {
                let to = pick.len().min(from.saturating_add(part.max(1)));
                need.clear();
                for (&x, &(estimate, bound)) in pick[from..to].iter().zip(&found[from..to]) {
                    let possible = s.results.len() < k
                        || s.results
                            .top()
                            .is_some_and(|(key, _)| estimate - bound < -key);
                    if !open && !by_marks {
                        if possible {
                            need.push(x);
                        }
                        sorted.insert(estimate, x);
                        continue;
                    }
                    let candidate = if by_marks {
                        marked.takes(estimate)
                    } else {
                        pool.len() < cap || pool.top().is_some_and(|(key, _)| estimate < -key)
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
                    if by_marks {
                        marked.insert(estimate, x, passes);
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
                // once, when the last rows of the step are in the candidate list
                // the neighbor lists of the rows that are expanded next
                if ask && to == pick.len() {
                    if open {
                        self.ask_links(s.candidates.top().map(|(_, row)| row), None);
                    } else if by_marks {
                        for next in marked.next(width) {
                            self.ask_links(Some(next), None);
                        }
                    } else if width > 1 {
                        for next in sorted.next(width) {
                            self.ask_links(Some(next), None);
                        }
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
                from = to;
                if from >= pick.len() {
                    break;
                }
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
