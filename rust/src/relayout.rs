//! Research only (tiervec#752, idea #26): copies of a segment whose rows are numbered again in another order, so that rows that a walk
//! reads together lie together. The graph is the same: every list keeps its order, only the row numbers change, so a search gives the same
//! answers. Orders: `base` (as it is), `random`, `bfs` (breadth first over layer 0 from the entry), `rcm` (reverse Cuthill-McKee), and
//! `gorder` (the greedy window order of Wei et al., "Speedup Graph Processing by Graph Ordering", SIGMOD 2016, written from the paper).
//! `+one` puts each array in one piece, `+huge` does that and asks for 2 MiB pages.

use crate::rows::{GROW_CHUNK_ROWS, Rows};
use crate::segment::{Segment, Sq8};
use crate::sync::{Arc, Cell};

const NONE: u32 = u32::MAX;

/// `order[new] = old`
pub(crate) fn order(seg: &Segment, name: &str) -> Vec<u32> {
    let n = seg.info.n;
    match name {
        "base" => (0..n as u32).collect(),
        "random" => {
            let mut o: Vec<u32> = (0..n as u32).collect();
            let mut x = 0x9e37_79b9_7f4a_7c15u64;
            for i in (1..n).rev() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                o.swap(i, (x % (i as u64 + 1)) as usize);
            }
            o
        }
        "bfs" => bfs(seg),
        "rcm" => rcm(seg),
        "gorder" => gorder(seg, 5),
        other => panic!("no order named {other}"),
    }
}

fn bfs(seg: &Segment) -> Vec<u32> {
    let n = seg.info.n;
    let mut seen = vec![false; n];
    let mut order: Vec<u32> = Vec::with_capacity(n);
    let mut head = 0;
    for start in std::iter::once(seg.info.entry_row).chain(0..n) {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        order.push(start as u32);
        while head < order.len() {
            let c = order[head] as usize;
            head += 1;
            for &x in seg.links0(c) {
                if !std::mem::replace(&mut seen[x as usize], true) {
                    order.push(x);
                }
            }
        }
    }
    order
}

/// the links into each row, as offsets and rows
fn incoming(seg: &Segment) -> (Vec<u32>, Vec<u32>) {
    let n = seg.info.n;
    let mut off = vec![0u32; n + 1];
    for c in 0..n {
        for &x in seg.links0(c) {
            off[x as usize + 1] += 1;
        }
    }
    for i in 0..n {
        off[i + 1] += off[i];
    }
    let mut at = off.clone();
    let mut from = vec![0u32; off[n] as usize];
    for c in 0..n {
        for &x in seg.links0(c) {
            from[at[x as usize] as usize] = c as u32;
            at[x as usize] += 1;
        }
    }
    (off, from)
}

/// Cuthill-McKee on the links taken both ways, reversed
fn rcm(seg: &Segment) -> Vec<u32> {
    let n = seg.info.n;
    let (off, from) = incoming(seg);
    let degree = |c: usize| seg.links0(c).len() + (off[c + 1] - off[c]) as usize;
    let mut starts: Vec<u32> = (0..n as u32).collect();
    starts.sort_by_key(|&c| (degree(c as usize), c));
    let mut seen = vec![false; n];
    let mut order: Vec<u32> = Vec::with_capacity(n);
    let (mut head, mut next) = (0, Vec::new());
    for start in starts {
        if std::mem::replace(&mut seen[start as usize], true) {
            continue;
        }
        order.push(start);
        while head < order.len() {
            let c = order[head] as usize;
            head += 1;
            next.clear();
            let into = &from[off[c] as usize..off[c + 1] as usize];
            for &x in seg.links0(c).iter().chain(into) {
                if !std::mem::replace(&mut seen[x as usize], true) {
                    next.push(x);
                }
            }
            next.sort_by_key(|&x| (degree(x as usize), x));
            order.extend_from_slice(&next);
        }
    }
    order.reverse();
    order
}

/// rows in lists by their key, for keys that go up and down by one
struct Buckets {
    key: Vec<u32>,
    prev: Vec<u32>,
    next: Vec<u32>,
    head: Vec<u32>,
    top: usize,
}

impl Buckets {
    fn new(n: usize) -> Buckets {
        let mut b = Buckets {
            key: vec![0; n],
            prev: vec![NONE; n],
            next: vec![NONE; n],
            head: vec![NONE],
            top: 0,
        };
        for x in (0..n as u32).rev() {
            b.link(x);
        }
        b
    }

    fn link(&mut self, x: u32) {
        let k = self.key[x as usize] as usize;
        if k >= self.head.len() {
            self.head.resize(k + 1, NONE);
        }
        let h = self.head[k];
        self.next[x as usize] = h;
        self.prev[x as usize] = NONE;
        if h != NONE {
            self.prev[h as usize] = x;
        }
        self.head[k] = x;
        self.top = self.top.max(k);
    }

    fn unlink(&mut self, x: u32) {
        let (p, q) = (self.prev[x as usize], self.next[x as usize]);
        if p == NONE {
            self.head[self.key[x as usize] as usize] = q;
        } else {
            self.next[p as usize] = q;
        }
        if q != NONE {
            self.prev[q as usize] = p;
        }
    }

    fn step(&mut self, x: u32, up: bool) {
        self.unlink(x);
        let k = &mut self.key[x as usize];
        *k = if up { *k + 1 } else { *k - 1 };
        self.link(x);
    }

    fn take(&mut self) -> u32 {
        while self.head[self.top] == NONE {
            self.top -= 1;
        }
        let x = self.head[self.top];
        self.unlink(x);
        x
    }
}

/// Next comes the row with the most links to, from, or in common (a shared source) with the last `window` rows.
fn gorder(seg: &Segment, window: usize) -> Vec<u32> {
    let n = seg.info.n;
    let (off, from) = incoming(seg);
    let mut placed = vec![false; n];
    let mut q = Buckets::new(n);
    let mut order: Vec<u32> = Vec::with_capacity(n);
    let score = |v: usize, up: bool, q: &mut Buckets, placed: &[bool]| {
        let mut touch = |x: u32| {
            if !placed[x as usize] {
                q.step(x, up);
            }
        };
        for &x in seg.links0(v) {
            touch(x);
        }
        for &u in &from[off[v] as usize..off[v + 1] as usize] {
            touch(u);
            for &x in seg.links0(u as usize) {
                if x as usize != v {
                    touch(x);
                }
            }
        }
    };
    let entry = seg.info.entry_row as u32;
    q.unlink(entry);
    let mut v = entry;
    loop {
        placed[v as usize] = true;
        order.push(v);
        if order.len() == n {
            return order;
        }
        score(v as usize, true, &mut q, &placed);
        if order.len() > window {
            let old = order[order.len() - 1 - window];
            score(old as usize, false, &mut q, &placed);
        }
        v = q.take();
    }
}

/// asks for huge pages for the whole 2 MiB pages inside `data`, and has the kernel make them now
pub(crate) fn huge<T>(data: &[T]) {
    #[cfg(target_os = "linux")]
    {
        const HUGE: usize = 2 << 20;
        let from = (data.as_ptr() as usize).next_multiple_of(HUGE);
        let to = (data.as_ptr() as usize + size_of_val(data)) / HUGE * HUGE;
        if to > from {
            // SAFETY: the range lies inside `data`; neither call changes a byte
            unsafe {
                libc::madvise(from as *mut libc::c_void, to - from, libc::MADV_HUGEPAGE);
                libc::madvise(
                    from as *mut libc::c_void,
                    to - from,
                    25, /* MADV_COLLAPSE */
                );
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = data;
}

/// the rows of `a` in the order `order`, in chunks of the size of `a`, or in one piece
pub(crate) fn rows<T: Copy + Default>(a: &Rows<T>, order: &[u32], one: bool, big: bool) -> Rows<T> {
    let width = a.width();
    let mut flat = Vec::with_capacity(order.len() * width);
    for &o in order {
        flat.extend_from_slice(a.row(o as usize));
    }
    if one {
        let out = Rows::in_one(width, flat);
        if big {
            out.chunks().for_each(huge);
        }
        out
    } else if a.chunk_rows() == GROW_CHUNK_ROWS {
        Rows::from_vec_to_grow(width, flat)
    } else {
        Rows::from_vec(width, flat)
    }
}

/// a copy of `seg`, with its records, whose row `r` is row `order[r]` of `seg`
pub(crate) fn permuted(seg: &Segment, order: &[u32], one: bool, big: bool) -> Segment {
    let n = seg.info.n;
    assert_eq!(order.len(), n);
    let mut new_of = vec![NONE; n];
    for (new, &old) in order.iter().enumerate() {
        new_of[old as usize] = new as u32;
    }
    let old = || order.iter().map(|&o| o as usize);
    fn pick<T: Copy>(a: &[T], order: &[u32]) -> Vec<T> {
        order.iter().map(|&o| a[o as usize]).collect()
    }
    let grown = seg.grown.as_ref().map(|g| {
        let mut out = rows(g, order, one, false);
        for r in 0..n {
            let slot = out.row_mut(r);
            let len = slot[0] as usize;
            slot[1..=len]
                .iter_mut()
                .for_each(|x| *x = new_of[*x as usize]);
        }
        if big {
            out.chunks().for_each(huge);
        }
        out
    });
    let (mut off0, mut edges0) = (Vec::new(), Vec::new());
    if seg.grown.is_none() {
        off0.reserve_exact(n + 1);
        edges0.reserve_exact(seg.edges0.len());
        off0.push(0u32);
        for o in old() {
            edges0.extend(seg.links0(o).iter().map(|&x| new_of[x as usize]));
            off0.push(edges0.len() as u32);
        }
    }
    let sq8 = seg.sq8.as_ref().map(|q| Sq8 {
        codes: rows(&q.codes, order, one, big),
        base: pick(&q.base, order),
        delta: pick(&q.delta, order),
        norm: pick(&q.norm, order),
        mean: q.mean.clone(),
    });
    let one_bit = seg.one_bit.load();
    let one_bit = one_bit
        .as_ref()
        .as_ref()
        .map(|b| Arc::new(b.permuted(seg.info.metric, order, one, big)));
    let mut info = seg.info.clone();
    info.entry_row = new_of[seg.info.entry_row] as usize;
    let out = Segment {
        info,
        kernel: seg.kernel,
        ids: old().map(|o| seg.ids[o]).collect(),
        versions: seg.versions.as_ref().map(|v| old().map(|o| v[o]).collect()),
        by_id: seg.by_id.iter().map(|&r| new_of[r as usize]).collect(),
        vectors: crate::mapped::Vectors::Codes,
        level: pick(&seg.level, order),
        off0,
        edges0,
        up_idx: pick(&seg.up_idx, order),
        up_off: seg.up_off.clone(),
        up_edges: seg.up_edges.iter().map(|&x| new_of[x as usize]).collect(),
        sq8,
        rabitq: None,
        one_bit: Cell::new(Arc::new(one_bit)),
        dropped_code_bytes: seg.dropped_code_bytes,
        grown,
    };
    if big {
        huge(&out.off0);
        huge(&out.edges0);
        if let Some(q) = &out.sq8 {
            huge(&q.base);
            huge(&q.delta);
            huge(&q.norm);
        }
    }
    out
}

/// `TV_RENUMBER=bfs` or `gorder` (research, tiervec#752): the order that a rebuild or a merge which builds from all rows gives its rows
pub(crate) fn switch() -> Option<&'static str> {
    static SWITCH: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    SWITCH
        .get_or_init(|| std::env::var("TV_RENUMBER").ok().filter(|v| !v.is_empty()))
        .as_deref()
}

/// Moves row `order[r]` of `a` to row `r` for every `r`, in place: one row and one bit a row are held beside the array. A chunk that is
/// shared with another array is copied by the write, so call it on arrays that were just built.
fn rows_in_place<T: Copy + Default>(a: &mut Rows<T>, order: &[u32]) {
    let mut done = vec![false; order.len()];
    let (mut first, mut moved) = (Vec::new(), Vec::new());
    for start in 0..order.len() {
        if done[start] || order[start] as usize == start {
            continue;
        }
        first.clear();
        first.extend_from_slice(a.row(start));
        let mut to = start;
        loop {
            done[to] = true;
            let from = order[to] as usize;
            if from == start {
                a.row_mut(to).copy_from_slice(&first);
                break;
            }
            moved.clear();
            moved.extend_from_slice(a.row(from));
            a.row_mut(to).copy_from_slice(&moved);
            to = from;
        }
    }
}

impl Segment {
    /// Numbers the rows of a segment that was just built, and that no one else holds, again in the order `name`. The codes and the records
    /// move in place; the arrays of a few bytes a row and the links are copied, one after another.
    pub(crate) fn renumber(&mut self, name: &str) {
        let n = self.info.n;
        if n == 0 || self.sq8.is_none() || self.grown.is_some() || self.rabitq.is_some() {
            return;
        }
        let order = order(self, name);
        let mut new_of = vec![NONE; n];
        for (new, &old) in order.iter().enumerate() {
            new_of[old as usize] = new as u32;
        }
        fn pick<T: Copy>(a: &mut Vec<T>, order: &[u32]) {
            if !a.is_empty() {
                *a = order.iter().map(|&o| a[o as usize]).collect();
            }
        }
        let mut off0 = Vec::with_capacity(n + 1);
        let mut edges0 = Vec::with_capacity(self.edges0.len());
        off0.push(0u32);
        for &o in &order {
            edges0.extend(self.links0(o as usize).iter().map(|&x| new_of[x as usize]));
            off0.push(edges0.len() as u32);
        }
        (self.off0, self.edges0) = (off0, edges0);
        pick(&mut self.ids, &order);
        if let Some(v) = self.versions.as_mut() {
            pick(v, &order);
        }
        pick(&mut self.level, &order);
        pick(&mut self.up_idx, &order);
        for x in self.by_id.iter_mut().chain(&mut self.up_edges) {
            *x = new_of[*x as usize];
        }
        self.info.entry_row = new_of[self.info.entry_row] as usize;
        let q = self.sq8.as_mut().expect("checked");
        rows_in_place(&mut q.codes, &order);
        pick(&mut q.base, &order);
        pick(&mut q.delta, &order);
        pick(&mut q.norm, &order);
        let held = self.one_bit.load();
        if held.is_some() {
            // the cell lets go first, so that the records are held once and written in place
            self.one_bit.store(Arc::new(None));
            let mut records = Arc::try_unwrap(held)
                .ok()
                .flatten()
                .and_then(Arc::into_inner)
                .expect("records that no one else holds");
            rows_in_place(&mut records.rows, &order);
            self.one_bit.store(Arc::new(Some(Arc::new(records))));
        }
    }

    /// Research only: the 64 byte lines and 4 KiB pages that one walk of layer 0 reads of the 1-bit records, the codes, the links and
    /// the visited marks, from the rows that it expanded and the rows that it scored in 8 bits. Each array is taken as one piece from a page
    /// start. Returns `[lines, pages]` of records, codes, links, marks.
    #[doc(hidden)]
    pub fn research_touched(&self, expanded: &[u32], coded: &[u32]) -> [[usize; 2]; 4] {
        use std::collections::HashSet;
        fn add(set: &mut [HashSet<usize>; 2], from: usize, len: usize) {
            for (s, unit) in set.iter_mut().zip([64, 4096]) {
                (from / unit..=(from + len - 1) / unit).for_each(|u| {
                    s.insert(u);
                });
            }
        }
        let mut sets: [[HashSet<usize>; 2]; 4] = Default::default();
        let record = self
            .one_bit
            .load()
            .as_ref()
            .as_ref()
            .map_or(0, |b| b.rows.width());
        let dim = self.info.dim;
        let mut visited = HashSet::new();
        let entry = self.info.entry_row as u32;
        for &x in
            std::iter::once(&entry).chain(expanded.iter().flat_map(|&c| self.links0(c as usize)))
        {
            if visited.insert(x) {
                add(&mut sets[0], x as usize * record, record);
                add(&mut sets[3], x as usize * 2, 2);
            }
        }
        for &x in coded {
            add(&mut sets[1], x as usize * dim, dim);
        }
        for &c in expanded {
            let c = c as usize;
            match &self.grown {
                Some(g) => add(
                    &mut sets[2],
                    c * g.width() * 4,
                    4 * (1 + self.links0(c).len()),
                ),
                None => {
                    let len = self.links0(c).len().max(1) * 4;
                    add(&mut sets[2], self.off0[c] as usize * 4, len);
                }
            }
        }
        sets.map(|s| s.map(|h| h.len()))
    }

    /// Research only: of the layer 0 links, the share whose ends lie fewer than `span` rows apart
    #[doc(hidden)]
    pub fn research_near(&self, span: usize) -> f64 {
        let (mut near, mut all) = (0usize, 0usize);
        for c in 0..self.info.n {
            for &x in self.links0(c) {
                all += 1;
                near += usize::from(c.abs_diff(x as usize) < span);
            }
        }
        near as f64 / all.max(1) as f64
    }
}
