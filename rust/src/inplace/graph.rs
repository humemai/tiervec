//! The graph over the slots of `store.rs`: the walk, the choice of links, the insert, and the repair around a deleted row. All of it works on
//! the 8-bit codes; no row is decoded.
//!
//! The insert is that of a growth (`grow.rs`): the walk's list and the rows it expanded are the candidates, the neighbor rule is its two-pass
//! rule, and a list is pruned back to `degree` only when it passes `cap`. The repair is the in-place delete of DiskANN ("two hop and one
//! hop", `diskann/src/graph/algorithms/inplace_delete.rs`, Copyright (c) Microsoft Corporation, MIT license; arXiv 2502.13826), read there and
//! written here against this store.
//!
//! Every row stays within reach of the start: the rows form a tree. Each has a parent, whose list holds a link to it, and the parents lead to
//! `START`, which is never deleted. A prune never drops the link of a parent to its child, a new row is attached to one of its neighbors as a
//! leaf, and the repair of a deleted row gives each of its children another parent, one that is not below the child, before the row leaves
//! the tree. So whole groups cannot be cut off either, whatever the neighbor rule leaves out. One lock (`tree`) covers every change of a
//! parent; a prune takes no lock, see `relink`.

use super::store::{Factors, Guard, LIVE, NONE, Store, Table, WAITING};
use crate::graph::onebit::Sorted;
use crate::intq8::IntQuery;
use crate::kernel::{self, Kernel, SumOrder};
use crate::quantkernel::QuantKernel;
use crate::segment::Metric;
use crate::sq8mean::{quantize_about, unit_scale};
use crate::sync::{Arc, Mutex, lock};

/// The start of every walk: a copy of the row of the sample that is nearest to its mean. It is never deleted and never an answer.
pub(crate) const START: u32 = 0;
/// what a writer sees: the rows of now
pub(crate) const NOW: u64 = LIVE - 1;
/// what the walk of a writer passes through: the rows of now, and the deleted ones that wait for their repair
pub(crate) const PASS: u64 = WAITING - 1;
/// a list takes at most this many deleted rows that wait for their repair beside its `ef`, or eight times the `ef`
const BESIDE: usize = 1000;
/// how many rows ahead of the scoring the walk asks the cache for
const AHEAD: usize = 8;

/// The settings of the graph and of its repair.
#[derive(Clone, Debug)]
pub struct GraphSettings {
    /// the links that a prune leaves (`graph.prunedDegree`), and the most that a list holds (2 `graph.M`)
    pub degree: usize,
    pub cap: usize,
    pub ef_build: usize,
    pub alpha: f32,
    /// around a deleted row: the links that a row which led to it gets, and those that each of its neighbors gets back
    pub repair_in: usize,
    pub repair_out: usize,
    /// the rows that led to it are looked for among its neighbors, and with this also among their neighbors
    pub repair_two_hops: bool,
    /// a row that led to a deleted one is linked again as a new row is when fewer than `degree` / this of its links are left, or when so many
    /// percent of its links went at once, as beside a group that was deleted
    pub renew_part: usize,
    pub renew_lost: usize,
}

impl Default for GraphSettings {
    fn default() -> Self {
        GraphSettings {
            degree: 28,
            cap: 32,
            ef_build: 64,
            alpha: 1.1,
            repair_in: 1,
            repair_out: 1,
            repair_two_hops: true,
            renew_part: 4,
            renew_lost: 34,
        }
    }
}

/// Work done, by the thread that owns the scratch.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    pub expanded: u64,
    /// distances of a query to a row, and of a row to a row
    pub walk: u64,
    pub pair: u64,
    /// links met that lead to a slot without a row
    pub dead_links: u64,
    pub prunes: u64,
    /// link lists written, and the links in them
    pub lists: u64,
    pub links: u64,
    /// rows that led to a deleted row and were found
    pub found_in: u64,
    pub repairs: u64,
    /// children of deleted rows that got another parent, the parents looked at for that, and the steps up the tree
    pub moved: u64,
    pub tried: u64,
    pub climbed: u64,
    /// rows that had lost most of their links and were linked again
    pub renewed: u64,
}

/// What one thread keeps between walks.
#[derive(Default)]
pub struct Scratch {
    stamp: Vec<u16>,
    walk: u16,
    pub(crate) beam: Sorted,
    list: Vec<u32>,
    pick: Vec<u32>,
    expanded: Vec<(f32, u32)>,
    pub counts: Counts,
}

impl Scratch {
    fn begin(&mut self, slots: usize) {
        if self.stamp.len() < slots {
            // room for the blocks to come, so that a growing index does not ask for it block by block
            self.stamp.resize(slots + slots / 8, 0);
        }
        self.walk = self.walk.wrapping_add(1);
        if self.walk == 0 {
            self.stamp.fill(0);
            self.walk = 1;
        }
    }

    /// true the first time in a walk
    #[inline(always)]
    fn first(&mut self, slot: u32) -> bool {
        let s = &mut self.stamp[slot as usize];
        let new = *s != self.walk;
        *s = self.walk;
        new
    }
}

/// What a walk may read: the rows that `see` allows in the blocks of `table`, for as long as the caller is inside the epoch.
pub(crate) struct Reading<'a> {
    pub(crate) table: &'a Table,
    pub(crate) _inside: &'a Guard<'a>,
    pub(crate) see: u64,
}

/// A query against the codes.
pub(crate) struct Query {
    v: Vec<f32>,
    int: Option<IntQuery>,
    sum: f32,
    norm: f32,
    shift: f32,
}

pub(crate) struct Graph {
    pub(crate) store: Store,
    pub(crate) metric: Metric,
    pub(crate) set: GraphSettings,
    pub(crate) kernel: Kernel,
    codes: QuantKernel,
    pub(crate) mean: Vec<f32>,
    mean_norm: f64,
    tree: Mutex<()>,
}

impl Graph {
    pub(crate) fn new(dim: usize, metric: Metric, set: GraphSettings, mean: Vec<f32>) -> Graph {
        assert!(set.degree >= 1 && set.degree <= set.cap && set.ef_build >= 1);
        Graph {
            store: Store::new(dim, set.cap),
            metric,
            kernel: Kernel::of(SumOrder::jvm_default()),
            codes: QuantKernel::detect(),
            mean_norm: mean.iter().map(|&m| f64::from(m) * f64::from(m)).sum(),
            set,
            mean,
            tree: Mutex::new(()),
        }
    }

    /// `v` in the stored form (of length 1 under cosine)
    pub(crate) fn query(&self, v: &[f32]) -> Query {
        let centered = !self.mean.is_empty();
        let v: Vec<f32> = match centered && self.metric == Metric::L2 {
            true => v.iter().zip(&self.mean).map(|(a, b)| a - b).collect(),
            false => v.to_vec(),
        };
        Query {
            int: self.kernel.int_q8.then(|| IntQuery::new(&v)).flatten(),
            sum: kernel::sum(&v),
            norm: (self.kernel.dot)(&v, &v),
            shift: match centered && self.metric != Metric::L2 {
                true => (self.kernel.dot)(&v, &self.mean),
                false => 0.0,
            },
            v,
        }
    }

    pub(crate) fn encode(&self, v: &[f32], code: &mut [i8]) -> Factors {
        let (base, delta, norm) = quantize_about(&self.mean, self.metric, v, code);
        let shift = match self.metric {
            Metric::L2 => 0.0,
            _ => code
                .iter()
                .zip(&self.mean)
                .map(|(&c, &m)| (f64::from(base) + f64::from(delta) * f64::from(c)) * f64::from(m))
                .sum::<f64>() as f32,
        };
        Factors {
            base,
            delta,
            norm: match self.metric {
                Metric::Cosine => unit_scale(norm),
                _ => norm,
            },
            shift,
            sum: code.iter().map(|&c| i32::from(c)).sum::<i32>() as f32,
        }
    }

    #[inline(always)]
    fn of_query(&self, q: &Query, f: Factors, dot: f32) -> f32 {
        let dv = f.base * q.sum + f.delta * dot + q.shift;
        match self.metric {
            Metric::L2 => q.norm - 2.0 * dv + f.norm,
            Metric::Cosine => 1.0 - dv * f.norm,
            Metric::Dot => -dv,
        }
    }

    /// The distances of the query to `rows`, all of them readable by the caller.
    #[inline]
    fn score(&self, t: &Table, q: &Query, rows: &[u32], mut found: impl FnMut(f32, u32)) {
        let (fours, rest) = rows.as_chunks::<4>();
        let one = |x: u32| {
            // SAFETY: the caller's promise
            let c = unsafe { t.code(x) };
            match &q.int {
                Some(int) => int.dot(c),
                None => (self.kernel.dot_q8)(&q.v, c),
            }
        };
        for r in fours {
            let d = match &q.int {
                // SAFETY: as above
                Some(int) => int.dot4(r.map(|x| unsafe { t.code(x) })),
                None => r.map(one),
            };
            for (&x, d) in r.iter().zip(d) {
                found(self.of_query(q, t.factors(x), d), x);
            }
        }
        for &x in rest {
            found(self.of_query(q, t.factors(x), one(x)), x);
        }
    }

    #[inline(always)]
    fn of_pair(&self, a: Factors, b: Factors, dot: i32) -> f32 {
        let f = f64::from;
        let mut dv = self.store_dim() * f(a.base) * f(b.base)
            + f(a.base) * f(b.delta) * f(b.sum)
            + f(b.base) * f(a.delta) * f(a.sum)
            + f(a.delta) * f(b.delta) * f64::from(dot);
        if self.metric != Metric::L2 {
            dv += f(a.shift) + f(b.shift) + self.mean_norm;
        }
        match self.metric {
            Metric::L2 => (f(a.norm) - 2.0 * dv + f(b.norm)) as f32,
            Metric::Cosine => (1.0 - dv * f(a.norm) * f(b.norm)) as f32,
            Metric::Dot => -dv as f32,
        }
    }

    fn store_dim(&self) -> f64 {
        self.store.dim() as f64
    }

    /// the distances of row `a` to up to four rows, all of them readable by the caller
    #[inline]
    fn pairs(&self, t: &Table, a: u32, to: &[u32], out: &mut [f32; 4]) {
        // SAFETY: the caller's promise
        let (ca, fa) = (unsafe { t.code(a) }, t.factors(a));
        if let &[b0, b1, b2, b3] = to {
            // SAFETY: as above
            let c = [b0, b1, b2, b3].map(|b| unsafe { t.code(b) });
            let d = (self.codes.dot_i8_4)(ca, c);
            for i in 0..4 {
                out[i] = self.of_pair(fa, t.factors(to[i]), d[i]);
            }
        } else {
            for (o, &b) in out.iter_mut().zip(to) {
                // SAFETY: as above
                let d = (self.codes.dot_i8)(ca, unsafe { t.code(b) });
                *o = self.of_pair(fa, t.factors(b), d);
            }
        }
    }

    /// the rows of `of` that can be read, by their distance to row `from`, nearest first
    fn ranked(&self, t: &Table, from: u32, of: &[u32], n: &mut Counts) -> Vec<(f32, u32)> {
        let live: Vec<u32> = of
            .iter()
            .copied()
            .filter(|&x| x != from && t.readable(x, NOW))
            .collect();
        n.pair += live.len() as u64;
        let mut near = Vec::with_capacity(live.len());
        let mut d = [0.0; 4];
        for part in live.chunks(4) {
            self.pairs(t, from, part, &mut d);
            near.extend(d.iter().copied().zip(part.iter().copied()));
        }
        near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        near
    }

    /// The neighbor rule of a growth (`grow.rs`, `select`) on the codes: from the nearest on, a candidate is taken when no row taken before is
    /// nearer to it than the row itself is; with `alpha` above 1 a second pass fills what is left with those that pass at `alpha`.
    fn select(&self, t: &Table, near: &[(f32, u32)], max: usize, n: &mut Counts) -> Vec<u32> {
        let alpha = self.set.alpha;
        let two = alpha > 1.0;
        let scaled = |d: f32| if d >= 0.0 { d * alpha } else { d };
        let mut taken: Vec<u32> = Vec::with_capacity(max);
        let mut later: Vec<(f32, u32)> = Vec::new();
        let mut b = [0.0; 4];
        for &(d, row) in near {
            if taken.len() >= max {
                break;
            }
            let (mut ok, mut maybe) = (true, two);
            for part in taken.chunks(4) {
                self.pairs(t, row, part, &mut b);
                n.pair += part.len() as u64;
                let least = b[..part.len()]
                    .iter()
                    .copied()
                    .fold(f32::INFINITY, f32::min);
                if scaled(least) <= d {
                    (ok, maybe) = (false, false);
                    break;
                }
                ok &= !(two && least <= d);
            }
            if ok {
                taken.push(row);
            } else if maybe {
                later.push((d, row));
            }
        }
        let first = taken.len();
        for (d, row) in later {
            if taken.len() >= max {
                break;
            }
            let free = taken[first..].chunks(4).all(|part| {
                self.pairs(t, row, part, &mut b);
                n.pair += part.len() as u64;
                b[..part.len()].iter().all(|&x| scaled(x) > d)
            });
            if free {
                taken.push(row);
            }
        }
        taken
    }

    /// The walk from `START`: afterwards `s.beam` holds the nearest `ef` slots that a reader of version `see` may read. Rows that came later than
    /// `see` can be among them, and deleted rows that wait for their repair, which take no room from the `ef`: the caller asks `Table::answers`.
    pub(crate) fn walk(
        &self,
        &Reading { table: t, see, .. }: &Reading<'_>,
        q: &Query,
        ef: usize,
        s: &mut Scratch,
        keep: bool,
    ) {
        s.begin(t.slots());
        s.beam.clear(ef);
        s.expanded.clear();
        s.first(START);
        let mut beam = std::mem::take(&mut s.beam);
        let (mut list, mut pick) = (std::mem::take(&mut s.list), std::mem::take(&mut s.pick));
        self.score(t, q, &[START], |d, x| beam.insert(d, x));
        s.counts.walk += 1;
        // a group that was just deleted would else fill the list of a search that ends near it
        let gone = self.store.any_waits();
        let mut room = if gone { BESIDE.max(8 * ef) } else { 0 };
        let mut take = |beam: &mut Sorted, d: f32, x: u32| {
            if room > 0 && t.died(x) != LIVE {
                room -= 1;
                beam.insert_beside(d, x);
            } else {
                beam.insert(d, x);
            }
        };
        while let Some((d, c)) = beam.pop_at() {
            if keep {
                s.expanded.push((d, c));
            }
            s.counts.expanded += 1;
            t.links(c, &mut list);
            // the rows not met before, asked for a few ahead of the look at their stamps
            list.retain(|&x| (x as usize) < t.slots() && s.first(x));
            list.iter().take(AHEAD).for_each(|&x| t.warm(x));
            pick.clear();
            let mut done = 0;
            for i in 0..list.len() {
                if let Some(&x) = list.get(i + AHEAD) {
                    t.warm(x);
                }
                if t.readable(list[i], see) {
                    pick.push(list[i]);
                }
                if pick.len() - done == 4 {
                    self.score(t, q, &pick[done..], |d, x| take(&mut beam, d, x));
                    done += 4;
                }
            }
            self.score(t, q, &pick[done..], |d, x| take(&mut beam, d, x));
            s.counts.walk += pick.len() as u64;
            s.counts.dead_links += (list.len() - pick.len()) as u64;
            if let (Some(next), _) = beam.peek_two() {
                t.warm_links(next);
            }
        }
        (s.beam, s.list, s.pick) = (beam, list, pick);
    }

    /// Afterwards `s.beam` holds the nearest `k` (and a few) of all the rows of version `see` that `allows` takes.
    pub(crate) fn scan(
        &self,
        &Reading { table: t, see, .. }: &Reading<'_>,
        q: &Query,
        k: usize,
        s: &mut Scratch,
        allows: &dyn Fn(i64) -> bool,
    ) {
        s.beam.clear(k + 16);
        for x in 0..t.slots() as u32 {
            if t.readable(x, see) && t.answers(x, see) && allows(t.id(x)) {
                self.score(t, q, &[x], |d, x| s.beam.insert(d, x));
                s.counts.walk += 1;
            }
        }
    }

    /// The links that a new row at `slot` gets: a walk with its vector, then the neighbor rule over all that the walk kept or expanded.
    pub(crate) fn choose(
        &self,
        t: &Table,
        inside: &Guard<'_>,
        slot: u32,
        q: &Query,
        s: &mut Scratch,
    ) -> Vec<u32> {
        let rows = Reading {
            table: t,
            _inside: inside,
            see: PASS,
        };
        self.walk(&rows, q, self.set.ef_build, s, true);
        let mut near = std::mem::take(&mut s.expanded);
        near.extend(s.beam.rows());
        near.retain(|&(_, x)| x != slot && t.readable(x, NOW));
        near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        near.dedup_by_key(|x| x.1);
        let chosen = self.select(t, &near, self.set.degree, &mut s.counts);
        s.expanded = near;
        chosen
    }

    /// Changes the list of `x`: without `gone`, and with `new` appended. A list that would pass `cap` is pruned to `degree`, and then it also
    /// loses its links to slots without a row; the links to the children of `x` always stay. True when the list holds all of `new` that are
    /// children of `x`: `false`, and no change, when the children alone would pass `cap`.
    ///
    /// Beside `attach`: it names `x` as the parent first and writes the list of `x` after that, also when the link is there already. A prune that
    /// read the parents before that finds another first word when it writes, and starts again.
    fn relink(&self, t: &Table, x: u32, gone: Option<u32>, new: &[u32], s: &mut Scratch) -> bool {
        let n = &mut s.counts;
        let mut list = Vec::with_capacity(self.set.cap + new.len());
        // a slot past this table was added since: it may be a child
        let child = |y: u32| (y as usize) >= t.slots() || t.parent(y) == x;
        loop {
            let head = t.links(x, &mut list);
            let before = list.len();
            list.retain(|&y| Some(y) != gone);
            let mut changed = list.len() != before;
            for &y in new {
                if y != x && !list.contains(&y) {
                    list.push(y);
                    changed = true;
                }
                changed |= child(y);
            }
            if !changed {
                return true;
            }
            if list.len() > self.set.cap {
                list.retain(|&y| t.readable(y, NOW) || child(y));
            }
            if list.len() > self.set.cap {
                n.prunes += 1;
                let near = self.ranked(t, x, &list, n);
                let mut kept = self.select(t, &near, self.set.degree, n);
                let mut rest: Vec<u32> = list.iter().copied().filter(|&y| child(y)).collect();
                if rest.len() > self.set.cap {
                    return false;
                }
                rest.retain(|y| !kept.contains(y));
                // the farthest of the chosen links make room
                while kept.len() + rest.len() > self.set.cap {
                    let i = kept.iter().rposition(|&y| !child(y));
                    kept.remove(i.expect("the children fit"));
                }
                kept.append(&mut rest);
                list = kept;
            }
            if t.change_links(x, head, &list) {
                n.lists += 1;
                n.links += list.len() as u64;
                return true;
            }
        }
    }

    /// Makes `p` the parent of `c`, with the link. False when `p` is not in the tree or has no room. The caller holds the lock of the tree and took
    /// `t` under it (rows come into the tree under that lock, so `t` has them all), and `p` is not below `c`.
    fn attach(&self, t: &Table, p: u32, c: u32, gone: Option<u32>, s: &mut Scratch) -> bool {
        if p != START && t.parent(p) == NONE {
            return false;
        }
        t.set_parent(c, p);
        self.relink(t, p, gone, &[c], s)
    }

    /// Makes a row at or below `p` the parent of `c`: a list that is full of children leads to one with room, a leaf at the latest.
    fn attach_below(&self, t: &Table, mut p: u32, c: u32, gone: Option<u32>, s: &mut Scratch) {
        let mut list = Vec::new();
        while !self.attach(t, p, c, gone, s) {
            t.links(p, &mut list);
            let next = list
                .iter()
                .find(|&&y| y != c && Some(y) != gone && t.parent(y) == p);
            p = *next.expect("a full list of children has another child");
        }
    }

    /// whether `x` is `c` or below it in the tree; also true for a row that is not in the tree
    fn below(&self, t: &Table, mut x: u32, c: u32, n: &mut Counts) -> bool {
        while x != START {
            if x == c || x == NONE {
                return true;
            }
            n.climbed += 1;
            x = t.parent(x);
        }
        false
    }

    /// Closes the graph around the killed row at `slot`: its children get other parents, the rows found that led to it get its nearest
    /// neighbors instead, and each of its neighbors gets a link from the ones nearest to it. Rows that led to it and were not found keep
    /// their link, which a walk skips.
    pub(crate) fn repair(
        &self,
        table: impl FnOnce() -> Arc<Table>,
        inside: &Guard<'_>,
        slot: u32,
        s: &mut Scratch,
    ) {
        let _tree = lock(&self.tree);
        let t = &*table();
        s.counts.repairs += 1;
        let mut out = Vec::new();
        t.links(slot, &mut out);
        out.retain(|&x| x != slot && (x as usize) < t.slots());
        let children: Vec<u32> = out
            .iter()
            .copied()
            .filter(|&x| t.parent(x) == slot)
            .collect();
        out.retain(|&x| t.readable(x, NOW));
        s.begin(t.slots());
        s.first(slot);
        let mut near: Vec<u32> = out.iter().copied().filter(|&x| s.first(x)).collect();
        // the parent leads to it, whether the lists near it say so or not
        let parent = t.parent(slot);
        debug_assert_ne!(parent, NONE);
        let mut into: Vec<u32> = vec![parent];
        // the rows near it that lead to a child of it
        let mut lead: Vec<(u32, u32)> = Vec::new();
        let mut list = std::mem::take(&mut s.list);
        let hops = near.len();
        let mut i = 0;
        while i < near.len() {
            let x = near[i];
            if let Some(&y) = near.get(i + 4) {
                t.warm_links(y);
            }
            t.links(x, &mut list);
            if x != parent && list.contains(&slot) {
                into.push(x);
            }
            for &c in &children {
                if x != c && list.contains(&c) {
                    lead.push((c, x));
                }
            }
            if i < hops && self.set.repair_two_hops {
                near.extend(
                    list.iter()
                        .copied()
                        .filter(|&y| (y as usize) < t.slots() && s.first(y)),
                );
            }
            i += 1;
        }
        s.list = list;
        for c in children {
            s.counts.moved += 1;
            let found = lead.iter().filter(|l| l.0 == c).any(|&(_, x)| {
                s.counts.tried += 1;
                t.readable(x, NOW)
                    && !self.below(t, x, c, &mut s.counts)
                    && self.attach(t, x, c, None, s)
            });
            if !found {
                self.attach_below(t, parent, c, Some(slot), s);
            }
        }
        t.set_parent(slot, NONE);
        // the parent can be a deleted row that waits for its own repair
        into.retain(|&x| x == START || t.readable(x, NOW));
        s.counts.found_in += into.len() as u64;
        let lost = |a: u32, list: &mut Vec<u32>| {
            t.links(a, list);
            let dead = list.iter().filter(|&&x| !t.readable(x, NOW)).count();
            dead * 100 >= list.len() * self.set.renew_lost
        };
        let mut list = std::mem::take(&mut s.list);
        let holed: Vec<bool> = into.iter().map(|&a| lost(a, &mut list)).collect();
        s.list = list;
        // the links to add, by the row that gets them
        let mut add: Vec<(u32, u32)> = Vec::new();
        for &a in &into {
            let to = self.ranked(t, a, &out, &mut s.counts);
            add.extend(to.iter().take(self.set.repair_in).map(|&(_, b)| (a, b)));
        }
        if self.set.repair_out > 0 {
            for &a in &out {
                let from = self.ranked(t, a, &out, &mut s.counts);
                add.extend(from.iter().take(self.set.repair_out).map(|&(_, b)| (b, a)));
            }
        }
        let mut of: Vec<u32> = into.clone();
        of.extend(add.iter().map(|x| x.0));
        of.sort_unstable();
        of.dedup();
        for a in of {
            let new: Vec<u32> = add.iter().filter(|x| x.0 == a).map(|x| x.1).collect();
            self.relink(t, a, Some(slot), &new, s);
        }
        // when a whole group goes, the rows around it have no neighbor left to pass on
        for (a, holed) in into.into_iter().zip(holed) {
            t.links(a, &mut out);
            let left = out.iter().filter(|&&x| t.readable(x, NOW)).count();
            let thin = holed || left < self.set.degree / self.set.renew_part;
            if a != START && thin && left + 1 < self.store.live() {
                self.renew(t, inside, a, s);
            }
        }
    }

    /// Links the row `a` as if it were new, beside the links that it has.
    fn renew(&self, t: &Table, inside: &Guard<'_>, a: u32, s: &mut Scratch) {
        s.counts.renewed += 1;
        let f = t.factors(a);
        // SAFETY: the caller found it readable inside this epoch
        let code = unsafe { t.code(a) };
        let mut v: Vec<f32> = code
            .iter()
            .map(|&c| f.base + f.delta * f32::from(c))
            .collect();
        v.iter_mut().zip(&self.mean).for_each(|(x, m)| *x += m);
        crate::view::normalize(&self.kernel, self.metric, &mut v);
        let q = self.query(&v);
        let chosen = self.choose(t, inside, a, &q, s);
        self.relink(t, a, None, &chosen, s);
        for x in chosen {
            self.relink(t, x, None, &[a], s);
        }
    }

    /// Links the new row at `slot`, which `publish` makes readable and answers with the blocks of now (`None`: the row is gone, and nothing links
    /// to it).
    pub(crate) fn link(
        &self,
        t: &Table,
        inside: &Guard<'_>,
        slot: u32,
        q: &Query,
        s: &mut Scratch,
        publish: impl FnOnce() -> Option<Arc<Table>>,
    ) -> bool {
        let chosen = self.choose(t, inside, slot, q, s);
        t.set_links(slot, &chosen);
        {
            // a delete that comes at once waits here with its repair
            let _tree = lock(&self.tree);
            let Some(now) = publish() else {
                return false;
            };
            // a leaf below the nearest neighbor that takes it
            if !chosen.iter().any(|&p| self.attach(&now, p, slot, None, s)) {
                self.attach_below(&now, START, slot, None, s);
            }
        }
        for &x in &chosen {
            if t.parent(slot) != x {
                self.relink(t, x, None, &[slot], s);
            }
        }
        true
    }
}

impl Counts {
    pub(crate) fn add(&mut self, o: &Counts) {
        self.expanded += o.expanded;
        self.walk += o.walk;
        self.pair += o.pair;
        self.dead_links += o.dead_links;
        self.prunes += o.prunes;
        self.lists += o.lists;
        self.links += o.links;
        self.found_in += o.found_in;
        self.repairs += o.repairs;
        self.moved += o.moved;
        self.tried += o.tried;
        self.climbed += o.climbed;
        self.renewed += o.renewed;
    }
}
