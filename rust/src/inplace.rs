//! Research only (humemai/tiervec#752, `inplace`): one graph that is edited where it lies, in memory. A deleted row leaves the graph at once
//! and its slot takes a later row; no version of the graph is written, so nothing passes over all rows and nothing is held twice.
//!
//! New rows go to a short exact list (the tail), and [`InplaceIndex::seal_now`] links them into the graph in batches.
//!
//! What a search sees: the index as of the version that is current when its walk of the graph has ended. Every row carries the version that
//! brought it and, once deleted, the version that took it away; the search walks first, then reads the version, drops what is gone by then,
//! and scans the tails for what came. So an update that lands during the walk is seen as the new row, which is in a tail, and never as no row,
//! and a deleted row is not returned by a search that ends its walk after the delete. The walk is not a snapshot: it reads each link list
//! whole, as it was before or after an edit; it passes through a deleted row until the graph is repaired around it; and a slot is
//! reused only after every search that could read its old row has ended (`store.rs`). In the same way a tail whose rows are all in the graph
//! stays listed, and is marked by updates and deletes, until every search that began before that has ended. So a search never starts again.

mod graph;
mod idmap;
#[cfg(loom)]
pub mod models;
mod saved;
mod store;
#[cfg(test)]
mod tests;
pub(crate) mod tier;

pub use graph::{Counts, GraphSettings, Scratch};

use std::cell::UnsafeCell;
use std::collections::HashMap;

use crate::graph::{Hit, IdFilter};
use crate::segment::Metric;
use crate::sync::{Arc, AtomicU64, AtomicUsize, Cell, Mutex, Ordering, lock};
use graph::{Graph, NOW, PASS, Reading, START};
use idmap::IdMap;
use store::{LIVE, Table};

/// New rows in the order of their versions, in fp32. Rows are appended by one writer at a time and never change; `len` says how many are whole.
struct Tail {
    dim: usize,
    rows: Box<[UnsafeCell<f32>]>,
    ids: Box<[AtomicU64]>,
    versions: Box<[AtomicU64]>,
    died: Box<[AtomicU64]>,
    len: AtomicUsize,
}

// SAFETY: a row is written once, by the holder of the writer's lock, before `len` covers it (release), and read only below `len` (acquire)
unsafe impl Sync for Tail {}
// SAFETY: plain values
unsafe impl Send for Tail {}

impl Drop for Tail {
    fn drop(&mut self) {
        // so that no deleted vector stays in freed memory; volatile, or the compiler leaves it out
        for x in &mut self.rows {
            // SAFETY: a valid place that only this call reaches
            unsafe { std::ptr::write_volatile(x.get(), 0.0) };
        }
    }
}

impl Tail {
    fn new(dim: usize, rows: usize) -> Tail {
        let words = |x: u64| (0..rows).map(|_| AtomicU64::new(x)).collect();
        Tail {
            dim,
            rows: (0..rows * dim).map(|_| UnsafeCell::new(0.0)).collect(),
            ids: words(0),
            versions: words(0),
            died: words(LIVE),
            len: AtomicUsize::new(0),
        }
    }

    fn full(&self) -> bool {
        self.len.load(Ordering::Relaxed) == self.ids.len()
    }

    /// The caller holds the writer's lock, and the tail is not full.
    fn push(&self, id: i64, version: u64, v: &[f32]) -> u32 {
        let at = self.len.load(Ordering::Relaxed);
        assert!(at < self.ids.len() && v.len() == self.dim);
        for (to, &x) in self.rows[at * self.dim..].iter().zip(v) {
            // SAFETY: no reader looks at a row from `len` on, and this is the only writer (its lock)
            unsafe { *to.get() = x };
        }
        self.ids[at].store(id as u64, Ordering::Relaxed);
        self.versions[at].store(version, Ordering::Relaxed);
        self.len.store(at + 1, Ordering::Release);
        at as u32
    }

    fn row(&self, at: usize) -> &[f32] {
        assert!(at < self.len.load(Ordering::Acquire));
        let r = &self.rows[at * self.dim..(at + 1) * self.dim];
        // SAFETY: below `len`, so the row is whole and is not written again; `UnsafeCell<f32>` has the layout of `f32`
        unsafe { std::slice::from_raw_parts(r.as_ptr().cast::<f32>(), self.dim) }
    }
}

/// What a search needs beside the slots: the blocks and the tails, oldest first. Published anew when a block or a tail comes or goes.
#[derive(Clone)]
struct View {
    table: Arc<Table>,
    tails: Vec<Arc<Tail>>,
    /// tails whose rows are all in the graph, for the searches that began before that; a search that finds a tail here as it begins skips it
    linked: Vec<Arc<Tail>>,
}

/// where the newest row of an id lies while a tail holds it
struct InTail {
    tail: Arc<Tail>,
    at: u32,
}

struct Writer {
    slots: IdMap,
    tail_of: HashMap<i64, InTail>,
    /// for each tail of `View::linked`, when it came there (`Store::now`)
    linked_at: Vec<usize>,
}

/// What the index holds, for a measurement.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shape {
    /// slots ever given out, those without a row, and the live rows of the graph
    pub slots: usize,
    pub free: usize,
    pub live: usize,
    pub links: usize,
    /// links that lead to a slot without a row
    pub dead_links: usize,
    pub longest: usize,
    /// live rows that no walk from the start can reach, rows whose parent does not lead to them or not to the start, and the longest way down
    /// the tree
    pub unreachable: usize,
    pub broken: usize,
    pub depth: usize,
    pub bytes: usize,
}

pub struct InplaceIndex {
    graph: Graph,
    view: Cell<View>,
    version: AtomicU64,
    writer: Mutex<Writer>,
    /// one batch at a time
    sealing: Mutex<Scratch>,
    /// the repairs of deletes
    repairing: Mutex<Scratch>,
    /// deleted slots that wait for their repair, and how many may wait: with 0 a delete repairs before it returns
    waiting: Mutex<Vec<u32>>,
    repair_later: usize,
    tail_rows: usize,
}

impl InplaceIndex {
    /// An empty index. The codes are taken about the mean of `sample` (rows as they are given), and the walks start at a copy of the
    /// row nearest to it.
    pub fn new(
        dim: usize,
        metric: Metric,
        set: GraphSettings,
        tail_rows: usize,
        sample: &[Vec<f32>],
    ) -> InplaceIndex {
        let mut sum = crate::sq8mean::MeanSum::new(dim);
        for v in sample {
            let mut v = v.clone();
            crate::build::graph_form_in_place(metric, &mut v);
            sum.add(&v);
        }
        let mean = sum.mean();
        let far = |v: &[f32]| -> f32 { v.iter().zip(&mean).map(|(a, b)| (a - b) * (a - b)).sum() };
        let start = sample
            .iter()
            .map(|v| crate::build::graph_form(metric, v))
            .min_by(|a, b| far(a).total_cmp(&far(b)))
            .unwrap_or_default();
        let start = if start.is_empty() {
            vec![0.0; dim]
        } else {
            start
        };
        let centered = metric == Metric::Cosine;
        let graph = Graph::new(dim, metric, set, if centered { mean } else { Vec::new() });
        let table = graph.store.grown(&graph.store.table());
        let slot = graph.store.acquire(&table).expect("the first block");
        assert_eq!(slot, START);
        let mut start = start;
        crate::build::graph_form_in_place(metric, &mut start);
        let mut code = vec![0i8; dim];
        let f = graph.encode(&start, &mut code);
        // SAFETY: just acquired; its version is above every one that a search sees, so it is never an answer
        unsafe { graph.store.write(&table, slot, &code, f, i64::MIN, LIVE) };
        graph.store.publish(&table, slot);
        InplaceIndex {
            view: Cell::new(Arc::new(View {
                table: Arc::new(table),
                tails: vec![Arc::new(Tail::new(dim, tail_rows))],
                linked: Vec::new(),
            })),
            graph,
            version: AtomicU64::new(1),
            writer: Mutex::new(Writer {
                slots: IdMap::new(),
                tail_of: HashMap::new(),
                linked_at: Vec::new(),
            }),
            sealing: Mutex::new(Scratch::default()),
            repairing: Mutex::new(Scratch::default()),
            waiting: Mutex::new(Vec::new()),
            repair_later: 0,
            tail_rows,
        }
    }

    /// Lets up to `rows` deleted rows wait for [`Self::repair_now`]. A walk still passes through them, and their slots are not reused before.
    pub fn repair_later(mut self, rows: usize) -> Self {
        self.repair_later = rows;
        self
    }

    fn dim(&self) -> usize {
        self.graph.store.dim()
    }

    /// Makes one version of all the changes: the rows (in stored form) first, then the deletes. A search sees all of them or none. The graph is
    /// repaired around the rows that went after that, outside the lock. How many of the ids were held before.
    fn write<'a>(
        &self,
        adds: impl IntoIterator<Item = (i64, &'a [f32])>,
        deletes: &[i64],
    ) -> usize {
        let mut gone = Vec::new();
        let mut held = 0;
        let mut w = lock(&self.writer);
        let version = self.version.load(Ordering::Relaxed) + 1;
        let mut added = false;
        for (id, v) in adds {
            held += usize::from(self.hide(&mut w, id, version, &mut gone));
            let mut view = self.view.load();
            if view.tails.last().is_none_or(|t| t.full()) {
                view = self.new_tail(&view);
            }
            let tail = view.tails.last().expect("a tail with room");
            let at = tail.push(id, version, v);
            let tail = Arc::clone(tail);
            w.tail_of.insert(id, InTail { tail, at });
            added = true;
        }
        for &id in deletes {
            held += usize::from(self.hide(&mut w, id, version, &mut gone));
        }
        if added || held > 0 {
            self.version.store(version, Ordering::Release);
        }
        drop(w);
        if !gone.is_empty() {
            let waiting = {
                let mut waiting = lock(&self.waiting);
                waiting.append(&mut gone);
                waiting.len()
            };
            if waiting > self.repair_later {
                self.repair_now(usize::MAX);
            }
        }
        held
    }

    /// Marks the row of `id` as gone at `version`, in the tail and in the graph: a row that a batch has linked and whose tail is still there is
    /// in both. The caller holds the writer's lock.
    fn hide(&self, w: &mut Writer, id: i64, version: u64, gone: &mut Vec<u32>) -> bool {
        let in_tail = w.tail_of.remove(&id);
        if let Some(t) = &in_tail {
            t.tail.died[t.at as usize].store(version, Ordering::Release);
        }
        let view = self.view.load();
        let slot = w.slots.remove(id, |s| view.table.id(s));
        if let Some(slot) = slot {
            self.graph.store.kill(&view.table, slot, version);
            gone.push(slot);
        }
        in_tail.is_some() || slot.is_some()
    }

    /// Repairs the graph around at most `max` of the deleted rows that wait, and gives their slots back. How many it repaired.
    pub fn repair_now(&self, max: usize) -> usize {
        let mut s = lock(&self.repairing);
        let mut done = 0;
        while done < max {
            let Some(slot) = lock(&self.waiting).pop() else {
                break;
            };
            done += 1;
            let inside = self.graph.store.enter();
            let table = || Arc::clone(&self.view.load().table);
            self.graph.repair(table, &inside, slot, &mut s);
            drop(inside);
            self.graph.store.retire(&table(), slot);
        }
        drop(s);
        self.let_go();
        done
    }

    /// the caller holds the writer's lock
    fn new_tail(&self, view: &View) -> Arc<View> {
        let mut next = view.clone();
        next.tails
            .push(Arc::new(Tail::new(self.dim(), self.tail_rows)));
        let next = Arc::new(next);
        self.view.store(Arc::clone(&next));
        next
    }

    /// Adds a row, or replaces the row of its id.
    pub fn add(&self, id: i64, v: &[f32]) {
        self.apply(&[(id, v)], &[]);
    }

    /// `false` when the index does not hold the id.
    pub fn delete(&self, id: i64) -> bool {
        self.write([], &[id]) == 1
    }

    /// All of these changes as one, the adds first. How many of the ids were held before.
    pub fn apply(&self, adds: &[(i64, &[f32])], deletes: &[i64]) -> usize {
        let dim = self.dim();
        assert!(adds.iter().all(|a| a.1.len() == dim));
        let mut rows: Vec<f32> = adds.iter().flat_map(|a| a.1).copied().collect();
        for v in rows.chunks_mut(dim) {
            crate::view::normalize(&self.graph.kernel, self.graph.metric, v);
        }
        let ids = adds.iter().map(|a| a.0);
        self.write(ids.zip(rows.chunks(dim)), deletes)
    }

    /// the rows of the tails, those that were deleted since too
    pub(crate) fn pending(&self) -> usize {
        let view = self.view.load();
        let len = |t: &Arc<Tail>| t.len.load(Ordering::Acquire);
        view.tails.iter().map(len).sum()
    }

    /// For a count of what a save has to write: per slot a number that changes with its list, and the version that brought its row (0: none).
    pub fn marks(&self) -> Vec<(u32, u64)> {
        let t = Arc::clone(&self.view.load().table);
        let slots = 0..self.graph.store.counts().0 as u32;
        slots
            .map(|x| match t.died(x) == LIVE {
                true => (t.mark(x), t.version(x)),
                false => (0, 0),
            })
            .collect()
    }

    /// whether no row was ever linked into the graph
    pub(crate) fn is_bare(&self) -> bool {
        self.graph.store.counts().0 == 1
    }

    /// the live rows of the tails, in stored form
    pub(crate) fn tail_live(&self) -> Vec<(i64, Vec<f32>)> {
        let _w = lock(&self.writer);
        let mut out = Vec::new();
        for t in &self.view.load().tails {
            for at in 0..t.len.load(Ordering::Acquire) {
                if t.died[at].load(Ordering::Acquire) == LIVE {
                    out.push((t.ids[at].load(Ordering::Relaxed) as i64, t.row(at).to_vec()));
                }
            }
        }
        out
    }

    pub fn len(&self) -> usize {
        let w = lock(&self.writer);
        let t = self.view.load();
        let both = w
            .tail_of
            .keys()
            .filter(|&&id| w.slots.get(id, |s| t.table.id(s)).is_some())
            .count();
        w.slots.len() + w.tail_of.len() - both
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// A free slot, with the table that holds it; adds a block when no slot is free.
    fn slot(&self) -> (u32, Arc<Table>) {
        let view = self.view.load();
        if let Some(s) = self.graph.store.acquire(&view.table) {
            return (s, Arc::clone(&view.table));
        }
        let _w = lock(&self.writer);
        loop {
            // another thread can have added one meanwhile
            let view = self.view.load();
            if let Some(s) = self.graph.store.acquire(&view.table) {
                return (s, Arc::clone(&view.table));
            }
            self.view.store(Arc::new(View {
                table: Arc::new(self.graph.store.grown(&view.table)),
                ..View::clone(&view)
            }));
        }
    }

    /// Links one row into the graph. `publish` makes the slot readable, or says that the row is gone by now (`None`).
    fn link(
        &self,
        (id, version, v): (i64, u64, &[f32]),
        code: &mut [i8],
        s: &mut Scratch,
        publish: impl FnOnce(&Table, u32) -> Option<Arc<Table>>,
    ) {
        let (slot, table) = self.slot();
        let g = &self.graph;
        let f = g.encode(v, code);
        // SAFETY: just acquired
        unsafe { g.store.write(&table, slot, code, f, id, version) };
        let inside = g.store.enter();
        let q = g.query(v);
        if !g.link(&table, &inside, slot, &q, s, || publish(&table, slot)) {
            g.store.give_back(slot);
        }
    }

    /// Links every row of the tails into the graph, oldest first, and drops the tails. Searches and writes go on meanwhile: a row is in the
    /// graph before it leaves its tail.
    pub fn seal_now(&self) {
        let mut s = lock(&self.sealing);
        let mut code = vec![0i8; self.dim()];
        let tails = {
            let _w = lock(&self.writer);
            let view = self.view.load();
            let old: Vec<_> = view.tails.clone();
            if old.iter().all(|t| t.len.load(Ordering::Relaxed) == 0) {
                return;
            }
            self.new_tail(&view);
            old
        };
        for tail in tails {
            for at in 0..tail.len.load(Ordering::Acquire) {
                if tail.died[at].load(Ordering::Acquire) != LIVE {
                    continue;
                }
                let id = tail.ids[at].load(Ordering::Relaxed) as i64;
                let version = tail.versions[at].load(Ordering::Relaxed);
                self.link(
                    (id, version, tail.row(at)),
                    &mut code,
                    &mut s,
                    |table, slot| {
                        // a delete marks the row under the same lock, so it either marks the slot too or is seen here
                        let mut w = lock(&self.writer);
                        if tail.died[at].load(Ordering::Acquire) != LIVE {
                            return None;
                        }
                        self.graph.store.publish(table, slot);
                        // the map reads ids from the table of now, which can have more blocks
                        let now = self.view.load();
                        w.slots.insert(id, slot, |s| now.table.id(s));
                        Some(Arc::clone(&now.table))
                    },
                );
            }
            let mut w = lock(&self.writer);
            let mut next = View::clone(&self.view.load());
            next.tails.retain(|t| !Arc::ptr_eq(t, &tail));
            next.linked.push(tail);
            self.view.store(Arc::new(next));
            w.linked_at.push(self.graph.store.now());
        }
        self.let_go();
    }

    /// Clears what no search is left for: the slots of repaired rows, and the tails whose rows were all in the graph when every search of now
    /// began.
    fn let_go(&self) {
        let store = &self.graph.store;
        store.settle(|| Arc::clone(&self.view.load().table));
        let mut w = lock(&self.writer);
        let past = w.linked_at.iter().take_while(|&&at| store.is_past(at));
        let past = past.count();
        if past == 0 {
            return;
        }
        w.linked_at.drain(..past);
        let mut next = View::clone(&self.view.load());
        let gone: Vec<_> = next.linked.drain(..past).collect();
        self.view.store(Arc::new(next));
        w.tail_of
            .retain(|_, t| !gone.iter().any(|g| Arc::ptr_eq(g, &t.tail)));
    }

    /// Links many rows into an index that no search reads yet, on `threads` threads; of an id that comes twice
    /// one row is taken. No row is held as fp32 beyond the few in work.
    pub fn load(
        &self,
        rows: impl Iterator<Item = (i64, Vec<f32>)> + Send,
        threads: usize,
    ) -> Counts {
        let version = self.version.load(Ordering::Relaxed);
        let rows = std::sync::Mutex::new(rows);
        let total = std::sync::Mutex::new(Counts::default());
        std::thread::scope(|scope| {
            for _ in 0..threads.max(1) {
                scope.spawn(|| {
                    let mut s = Scratch::default();
                    let mut code = vec![0i8; self.dim()];
                    loop {
                        let next = rows.lock().expect("no panic in the source").next();
                        let Some((id, mut v)) = next else { break };
                        crate::view::normalize(&self.graph.kernel, self.graph.metric, &mut v);
                        self.link((id, version, &v), &mut code, &mut s, |table, slot| {
                            let mut w = lock(&self.writer);
                            let now = self.view.load();
                            if w.slots.get(id, |s| now.table.id(s)).is_some() {
                                return None;
                            }
                            self.graph.store.publish(table, slot);
                            w.slots.insert(id, slot, |s| now.table.id(s));
                            Some(Arc::clone(&now.table))
                        });
                    }
                    let mut t = total.lock().expect("no panic");
                    t.add(&s.counts);
                });
            }
        });
        total.into_inner().expect("no panic")
    }

    /// The `k` nearest rows, nearest first, as of the version at the end of the walk (see the top of this file).
    ///
    /// What a caller may count on: a row whose delete had returned before the search began is never in the answer, and an updated row is never
    /// scored by the vector that it had before an update that had returned by then. A write that runs beside the search is seen whole or not at
    /// all, with all the rows of its batch, and no id is in the answer twice.
    pub fn search(&self, q: &[f32], k: usize, ef: usize, s: &mut Scratch) -> Vec<Hit> {
        self.search_where(q, k, ef, None, s)
    }

    /// `search` among the rows that `filter` allows. The walk goes through every row, with a beam that is wider by the share of rows that are
    /// allowed; when that comes near a pass over all rows, or finds too few, the rows are scanned.
    pub fn search_where(
        &self,
        q: &[f32],
        k: usize,
        ef: usize,
        filter: Option<&dyn IdFilter>,
        s: &mut Scratch,
    ) -> Vec<Hit> {
        assert_eq!(q.len(), self.dim());
        let g = &self.graph;
        let mut v = q.to_vec();
        crate::view::normalize(&g.kernel, g.metric, &mut v);
        let query = g.query(&v);
        let mut beam = ef.max(k);
        if let Some(allowed) = filter.and_then(|f| f.allowed_count()) {
            let slots = self.view.load().table.slots();
            beam = beam.saturating_mul(slots / (allowed as usize).clamp(1, slots));
        }
        let allows = |id: i64| filter.is_none_or(|f| f.allows(id));
        // the order matters: the epoch, the view, the version that says what the walk may read, the walk, and only then the version of the answer
        let inside = g.store.enter();
        let first = self.view.load();
        let table = &first.table;
        let rows = Reading {
            table,
            _inside: &inside,
            see: self.version.load(Ordering::Acquire),
        };
        let mut near: Vec<(f32, i64)> = Vec::with_capacity(k);
        let (last, see) = loop {
            let scan = filter.is_some() && beam > table.slots() / 8;
            if scan {
                g.scan(&rows, &query, k, s, &allows);
            } else {
                g.walk(&rows, &query, beam, s, false);
            }
            // the view that was there when the version was read
            let now = loop {
                let view = self.view.load();
                let see = self.version.load(Ordering::Acquire);
                if Arc::ptr_eq(&view, &self.view.load()) {
                    break (view, see);
                }
            };
            near.clear();
            for (d, slot) in s.beam.rows() {
                if near.len() == k {
                    break;
                }
                if table.answers(slot, now.1) && allows(table.id(slot)) {
                    near.push((d, table.id(slot)));
                }
            }
            if filter.is_none() || scan || near.len() == k {
                break now;
            }
            beam *= 4;
        };
        // A row that the walk could not know is in a tail of the last view: a tail that was linked since this search began is still listed there,
        // for the search holds up `let_go`. Of the versions of an id exactly one is live as of `see`, so where the graph and a tail both have the
        // id they have the same row.
        let known = |t: &Arc<Tail>| first.linked.iter().any(|f| Arc::ptr_eq(f, t));
        let tails = last.linked.iter().filter(|t| !known(t)).chain(&last.tails);
        let mut best: Vec<(f32, i64)> = Vec::with_capacity(2 * k + 1);
        for tail in tails {
            for at in 0..tail.len.load(Ordering::Acquire) {
                if tail.versions[at].load(Ordering::Relaxed) > see
                    || tail.died[at].load(Ordering::Acquire) <= see
                    || !allows(tail.ids[at].load(Ordering::Relaxed) as i64)
                {
                    continue;
                }
                let r = tail.row(at);
                let d = match g.metric {
                    Metric::L2 => (g.kernel.l2)(&v, r),
                    Metric::Cosine => 1.0 - (g.kernel.dot)(&v, r),
                    Metric::Dot => -(g.kernel.dot)(&v, r),
                };
                if best.len() < k || d < best[k - 1].0 {
                    let i = best.partition_point(|x| x.0 <= d);
                    best.insert(i, (d, tail.ids[at].load(Ordering::Relaxed) as i64));
                    best.truncate(k);
                }
            }
        }
        for (d, id) in near {
            // a row that a batch has just linked is in its tail too
            if !best.iter().any(|b| b.1 == id) {
                best.push((d, id));
            }
        }
        best.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        best.truncate(k);
        let hit = |(d, id): (f32, i64)| Hit {
            id,
            score: match g.metric {
                Metric::Cosine => 1.0 - d,
                Metric::L2 | Metric::Dot => -d,
            },
        };
        best.into_iter().map(hit).collect()
    }

    /// the work of batches and of repairs since the last call
    pub fn take_counts(&self) -> (Counts, Counts) {
        let take = |m: &Mutex<Scratch>| std::mem::take(&mut lock(m).counts);
        (take(&self.sealing), take(&self.repairing))
    }

    /// Passes over the whole graph, for a measurement or a test; no write may run beside it.
    pub fn shape(&self) -> Shape {
        let view = self.view.load();
        let t = &view.table;
        let (slots, free) = self.graph.store.counts();
        let mut out = Shape {
            slots,
            free,
            bytes: self.bytes(),
            ..Shape::default()
        };
        let mut reached = vec![false; slots];
        let mut list = Vec::new();
        for x in 0..slots as u32 {
            if t.died(x) != LIVE {
                continue;
            }
            out.live += usize::from(x != START);
            t.links(x, &mut list);
            out.links += list.len();
            out.longest = out.longest.max(list.len());
            for &y in &list {
                out.dead_links += usize::from(!t.readable(y, NOW));
            }
        }
        let mut todo = vec![START];
        reached[START as usize] = true;
        while let Some(x) = todo.pop() {
            t.links(x, &mut list);
            for &y in &list {
                if t.readable(y, PASS) && !std::mem::replace(&mut reached[y as usize], true) {
                    todo.push(y);
                }
            }
        }
        // the depth of every row in the tree, found by going up until a row whose depth is known
        let mut depth = vec![0usize; slots];
        for x in 1..slots as u32 {
            if t.died(x) != LIVE {
                continue;
            }
            out.unreachable += usize::from(!reached[x as usize]);
            let (mut way, mut y) = (Vec::new(), x);
            while y != START && depth[y as usize] == 0 {
                let p = t.parent(y);
                if p as usize >= slots || way.len() > slots {
                    out.broken += 1;
                    break;
                }
                t.links(p, &mut list);
                out.broken += usize::from(!list.contains(&y));
                way.push(y);
                y = p;
            }
            let mut d = depth[y as usize];
            for y in way.into_iter().rev() {
                d += 1;
                depth[y as usize] = d;
            }
            out.depth = out.depth.max(d);
        }
        out
    }

    fn bytes(&self) -> usize {
        let view = self.view.load();
        let w = lock(&self.writer);
        view.table.bytes()
            + self.graph.store.bytes()
            + w.slots.bytes()
            + lock(&self.waiting).capacity() * 4
            + (view.tails.len() + view.linked.len()) * self.tail_rows * (self.dim() * 4 + 24)
    }
}
