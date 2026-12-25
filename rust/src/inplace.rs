//! Research only (humemai/tiervec#752, `inplace`): one graph that is edited where it lies, in memory. A deleted row leaves the graph at once
//! and its slot takes a later row; no version of the graph is written, so nothing passes over all rows and nothing is held twice.
//!
//! New rows go to a short exact list (the tail), and [`InplaceIndex::seal_now`] links them into the graph in batches. A search sees the
//! index as of one version, whatever is written while it runs: every row carries the version that brought it and, once deleted, the version
//! that took it away, and a slot is reused only after every search that could see its old row has ended (`store.rs`).

mod graph;
mod idmap;
#[cfg(loom)]
pub mod models;
mod store;
#[cfg(test)]
mod tests;

pub use graph::{Counts, GraphSettings, Scratch};

use std::cell::UnsafeCell;
use std::collections::HashMap;

use crate::graph::Hit;
use crate::segment::Metric;
use crate::sync::{Arc, AtomicU64, AtomicUsize, Cell, Mutex, Ordering, lock};
use graph::{Graph, NOW, START};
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
struct View {
    table: Arc<Table>,
    tails: Vec<Arc<Tail>>,
}

/// where the newest row of an id lies while a tail holds it
struct InTail {
    tail: Arc<Tail>,
    at: u32,
}

struct Writer {
    slots: IdMap,
    tail_of: HashMap<i64, InTail>,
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
    /// live rows that no walk from the start can reach, and those that no list names
    pub unreachable: usize,
    pub unnamed: usize,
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
    tail_rows: usize,
}

impl InplaceIndex {
    /// An empty index. The codes are taken about the mean of `sample` (rows as they are given), and the walks start at that mean.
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
        let start = match set.start_at_mean {
            true => mean.clone(),
            false => sample
                .iter()
                .map(|v| crate::build::graph_form(metric, v))
                .min_by(|a, b| far(a).total_cmp(&far(b)))
                .unwrap_or_default(),
        };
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
            })),
            graph,
            version: AtomicU64::new(1),
            writer: Mutex::new(Writer {
                slots: IdMap::new(),
                tail_of: HashMap::new(),
            }),
            sealing: Mutex::new(Scratch::default()),
            repairing: Mutex::new(Scratch::default()),
            tail_rows,
        }
    }

    fn dim(&self) -> usize {
        self.graph.store.dim()
    }

    /// Makes one version of the deletes and the row. The new version is visible when this returns; the graph is repaired around a deleted row
    /// after that, outside the lock.
    fn write(&self, id: i64, v: Option<&[f32]>) -> bool {
        let mut w = lock(&self.writer);
        let mut view = self.view.load();
        let version = self.version.load(Ordering::Relaxed) + 1;
        let mut held = false;
        if let Some(t) = w.tail_of.remove(&id) {
            t.tail.died[t.at as usize].store(version, Ordering::Release);
            held = true;
        }
        // a row that a batch has linked and whose tail is still there is in both
        let gone = w.slots.remove(id, |s| view.table.id(s));
        if let Some(slot) = gone {
            self.graph.store.kill(&view.table, slot, version);
            held = true;
        }
        if v.is_none() && !held {
            return false;
        }
        if let Some(v) = v {
            if view.tails.last().is_none_or(|t| t.full()) {
                view = self.new_tail(&view);
            }
            let tail = view.tails.last().expect("a tail with room");
            let at = tail.push(id, version, v);
            w.tail_of.insert(
                id,
                InTail {
                    tail: Arc::clone(tail),
                    at,
                },
            );
        }
        self.version.store(version, Ordering::Release);
        drop(w);
        if let Some(slot) = gone {
            let mut s = lock(&self.repairing);
            let inside = self.graph.store.enter();
            self.graph
                .repair(&self.view.load().table, &inside, slot, &mut s);
            drop(inside);
            self.graph.store.retire(slot);
        }
        true
    }

    /// the caller holds the writer's lock
    fn new_tail(&self, view: &View) -> Arc<View> {
        let mut tails = view.tails.clone();
        tails.push(Arc::new(Tail::new(self.dim(), self.tail_rows)));
        let next = Arc::new(View {
            table: Arc::clone(&view.table),
            tails,
        });
        self.view.store(Arc::clone(&next));
        next
    }

    /// Adds a row, or replaces the row of its id.
    pub fn add(&self, id: i64, v: &[f32]) {
        assert_eq!(v.len(), self.dim());
        let mut v = v.to_vec();
        crate::view::normalize(&self.graph.kernel, self.graph.metric, &mut v);
        self.write(id, Some(&v));
    }

    /// `false` when the index does not hold the id.
    pub fn delete(&self, id: i64) -> bool {
        self.write(id, None)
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
                tails: view.tails.clone(),
            }));
        }
    }

    /// Links one row into the graph. `publish` makes the slot readable, or says that the row is gone by now.
    fn link(
        &self,
        (id, version, v): (i64, u64, &[f32]),
        code: &mut [i8],
        s: &mut Scratch,
        publish: impl FnOnce(&Table, u32) -> bool,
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
                            return false;
                        }
                        self.graph.store.publish(table, slot);
                        // the map reads ids from the table of now, which can have more blocks
                        let now = self.view.load();
                        w.slots.insert(id, slot, |s| now.table.id(s));
                        true
                    },
                );
            }
            let mut w = lock(&self.writer);
            w.tail_of.retain(|_, t| !Arc::ptr_eq(&t.tail, &tail));
            let view = self.view.load();
            let mut tails = view.tails.clone();
            tails.retain(|t| !Arc::ptr_eq(t, &tail));
            self.view.store(Arc::new(View {
                table: Arc::clone(&view.table),
                tails,
            }));
        }
    }

    /// Links many rows into an index that no search reads yet, on `threads` threads. No row is held as fp32 beyond the few in work.
    #[cfg(not(any(loom, shuttle)))]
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
                            self.graph.store.publish(table, slot);
                            let now = self.view.load();
                            w.slots.insert(id, slot, |s| now.table.id(s));
                            true
                        });
                    }
                    let mut t = total.lock().expect("no panic");
                    t.add(&s.counts);
                });
            }
        });
        total.into_inner().expect("no panic")
    }

    /// The `k` nearest rows as of the version at the start of the search, nearest first.
    pub fn search(&self, q: &[f32], k: usize, ef: usize, s: &mut Scratch) -> Vec<Hit> {
        assert_eq!(q.len(), self.dim());
        let g = &self.graph;
        let mut v = q.to_vec();
        crate::view::normalize(&g.kernel, g.metric, &mut v);
        // the order matters: first the epoch, then the version, and the view that was there when the version was read
        let inside = g.store.enter();
        let (view, see) = loop {
            let view = self.view.load();
            let see = self.version.load(Ordering::Acquire);
            if Arc::ptr_eq(&view, &self.view.load()) {
                break (view, see);
            }
        };
        let mut best: Vec<(f32, i64)> = Vec::with_capacity(ef.max(k) + k);
        for tail in &view.tails {
            for at in 0..tail.len.load(Ordering::Acquire) {
                if tail.versions[at].load(Ordering::Relaxed) > see
                    || tail.died[at].load(Ordering::Acquire) <= see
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
        let query = g.query(&v);
        g.walk(&view.table, &inside, &query, ef.max(k), see, s, false);
        let mut taken = 0;
        for (d, slot) in s.beam.rows() {
            if taken == k {
                break;
            }
            if view.table.version(slot) <= see {
                taken += 1;
                let id = view.table.id(slot);
                // a row that a batch has just linked is in its tail too
                if !best.iter().any(|b| b.1 == id) {
                    best.push((d, id));
                }
            }
        }
        best.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        best.truncate(k);
        best.into_iter()
            .map(|(d, id)| Hit {
                id,
                score: match g.metric {
                    Metric::Cosine => 1.0 - d,
                    Metric::L2 | Metric::Dot => -d,
                },
            })
            .collect()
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
        let mut named = vec![false; slots];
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
                named[y as usize] = true;
                out.dead_links += usize::from(!t.readable(y, NOW));
            }
        }
        let mut todo = vec![START];
        reached[START as usize] = true;
        while let Some(x) = todo.pop() {
            t.links(x, &mut list);
            for &y in &list {
                if t.readable(y, NOW) && !std::mem::replace(&mut reached[y as usize], true) {
                    todo.push(y);
                }
            }
        }
        for x in 1..slots {
            if t.died(x as u32) == LIVE {
                out.unreachable += usize::from(!reached[x]);
                out.unnamed += usize::from(!named[x]);
            }
        }
        out
    }

    fn bytes(&self) -> usize {
        let view = self.view.load();
        let w = lock(&self.writer);
        view.table.bytes()
            + self.graph.store.bytes()
            + w.slots.bytes()
            + view.tails.len() * self.tail_rows * (self.dim() * 4 + 24)
    }
}
