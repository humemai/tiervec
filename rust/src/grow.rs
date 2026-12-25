//! `MergeMode::Grow` (issues #781 and #752): a sealed graph that keeps SQ8 codes alone takes new rows without being built again. The result
//! is a new segment; the one that it was made from is never written, so a search on an older view gives the answers it gave before.
//!
//! Layer 0 becomes fixed slots (`1 + 2 * m` words a row: the length, then the links) in chunks that the two segments share (`rows.rs`, issue
//! #796), as the codes and the 1-bit records are. A chunk is copied when the first of its rows is written. The other arrays are copied.
//!
//! An id that comes back takes the row that it left (the row is hidden, its id is not), so a segment never holds an id twice and its file is
//! a normal segment file. The layer 0 links that led to the old vector are dropped; the upper layers keep theirs, which only guide the
//! descent.

// the SQLite adapter stores a growth as a delta; without it only the tests read one
#[cfg(any(feature = "sqlite", test))]
pub(crate) mod delta;
pub(crate) mod tree;

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use crate::build::{counted, level_of};
use crate::error::Error;
use crate::graph::{self, Scratch, SearchParams};
use crate::phase::{Part, enter};
use crate::rows::{GROW_CHUNK_ROWS, Rows};
use crate::segment::{Metric, Segment, Sq8};
use crate::sq8mean::{MeanSum, quantize_about};
use crate::sync::{Arc, Cell};
use crate::writer::Edges0;

/// A row to add: its id, its version and its vector in the stored form (normalized under cosine).
pub(crate) type Added<'a> = (i64, u64, &'a [f32]);

/// whether `grow` takes this segment
pub(crate) fn takes(seg: &Segment) -> bool {
    let i = &seg.info;
    i.sq8_only
        && i.rabitq_bits == 0
        && seg.rabitq.is_none()
        && seg.sq8.is_some()
        && seg.versions.is_some()
        && i.n > 0
}

/// the rows whose mean stands for that of a flat graph when its entry is picked
const ENTRY_SAMPLE: usize = 2048;

/// the rows of a segment as construction reads them, decoded once per step
struct Decoded {
    rows: HashMap<u32, Arc<[f32]>>,
    /// research (`Research::codes`): the distance of two rows from their codes, so that no row is decoded for it
    codes: Option<Codes>,
}

/// Research switches of a growth (tiervec#752), each off unless its environment variable is set and not `0`.
#[derive(Clone, Copy, Default)]
pub(crate) struct Research {
    /// `TV_GROW_CODES`: the distance of two rows comes from their int8 codes, so that no row is decoded to choose or prune links
    pub(crate) codes: bool,
    /// `TV_GROW_INDEG`: the count of the links that lead to each row is kept from growth to growth (the same graph)
    pub(crate) indeg: bool,
    /// `TV_GROW_ENTRY`: the entry of a flat graph stays while it is visible and has a link, and until 4,096 more rows have come
    pub(crate) entry: bool,
    /// `TV_GROW_INT8WALK`: the insert walks read the int8 codes and not the 1-bit records
    pub(crate) int8_walk: bool,
    /// `TV_GROW_TREE`: a parent a row keeps every row reached from the entry, in place of the orphan repair (`tree.rs`)
    pub(crate) tree: bool,
    /// `TV_GROW_UNLINK_HOPS` (keeps the in-degree): the old links to a taken row are looked for in the lists within two links of it, and
    /// not in all lists
    pub(crate) unlink_hops: bool,
}

#[cfg(test)]
thread_local! {
    /// a test sets the switches of the growths of its thread here
    pub(crate) static FORCED: std::cell::Cell<Option<Research>> = const { std::cell::Cell::new(None) };
}

impl Research {
    fn current() -> Research {
        #[cfg(test)]
        if let Some(forced) = FORCED.get() {
            return forced;
        }
        let on = |name: &str| std::env::var_os(name).is_some_and(|v| v != "0");
        Research {
            codes: on("TV_GROW_CODES"),
            indeg: on("TV_GROW_INDEG"),
            entry: on("TV_GROW_ENTRY"),
            int8_walk: on("TV_GROW_INT8WALK"),
            tree: on("TV_GROW_TREE"),
            unlink_hops: on("TV_GROW_UNLINK_HOPS"),
        }
    }
}

/// The symmetric distance of two rows of codes, as a build of codes takes it (`GraphBuilder::sym`): the int8 dot of the codes and a few
/// numbers of each row, which give the dot of the two decoded rows.
struct Codes {
    kernel: crate::quantkernel::QuantKernel,
    mean_norm: f64,
    /// of the rows met so far: the sum of the codes, and the dot of the decoded row with the mean
    of: HashMap<u32, (i32, f64), std::hash::BuildHasherDefault<RowHash>>,
}

/// a row number times a large odd constant: the keys are row numbers
#[derive(Default)]
struct RowHash(u64);

impl std::hash::Hasher for RowHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u32(u32::from(b));
        }
    }
    fn write_u32(&mut self, x: u32) {
        self.0 = (self.0.rotate_left(32) ^ u64::from(x)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

impl Codes {
    fn new(seg: &Segment) -> Option<Codes> {
        let q = seg.sq8.as_ref()?;
        Some(Codes {
            kernel: crate::quantkernel::QuantKernel::detect(),
            mean_norm: q.mean.iter().map(|&m| f64::from(m) * f64::from(m)).sum(),
            of: HashMap::default(),
        })
    }

    fn of(&mut self, q: &Sq8, row: u32) -> (i32, f64) {
        *self.of.entry(row).or_insert_with(|| {
            let codes = q.codes.row(row as usize);
            let (base, delta) = (
                f64::from(q.base[row as usize]),
                f64::from(q.delta[row as usize]),
            );
            let sum = codes.iter().map(|&c| i32::from(c)).sum();
            let shift = codes
                .iter()
                .zip(&q.mean)
                .map(|(&c, &m)| (base + delta * f64::from(c)) * f64::from(m))
                .sum();
            (sum, shift)
        })
    }

    fn distance(&mut self, seg: &Segment, a: u32, b: u32) -> f32 {
        counted(1);
        let q = seg.sq8.as_ref().expect("a segment that grows has codes");
        let ((sa, ha), (sb, hb)) = (self.of(q, a), self.of(q, b));
        let (ai, bi) = (a as usize, b as usize);
        let (ra, rb) = (q.codes.row(ai), q.codes.row(bi));
        let dot = f64::from((self.kernel.dot_i8)(ra, rb));
        let (b1, d1) = (f64::from(q.base[ai]), f64::from(q.delta[ai]));
        let (b2, d2) = (f64::from(q.base[bi]), f64::from(q.delta[bi]));
        let mut dv = seg.info.dim as f64 * b1 * b2
            + b1 * d2 * f64::from(sb)
            + b2 * d1 * f64::from(sa)
            + d1 * d2 * dot;
        if !q.mean.is_empty() && seg.info.metric != Metric::L2 {
            dv += ha + hb + self.mean_norm;
        }
        let dv = dv as f32;
        match seg.info.metric {
            Metric::L2 => q.norm[ai] - 2.0 * dv + q.norm[bi],
            Metric::Cosine => 1.0 - dv,
            Metric::Dot => -dv,
        }
    }
}

/// the most rows that the cache of a growth holds; a growth that filled it would else hold much of the graph as fp32
const DECODED_ROWS: usize = 8192;

impl Decoded {
    /// between two rows of a growth
    fn trim(&mut self) {
        if self.rows.len() > DECODED_ROWS {
            self.rows.clear();
        }
    }

    /// the distance of row `a` to row `b`
    fn between(&mut self, seg: &Segment, a: u32, b: u32) -> f32 {
        if let Some(codes) = &mut self.codes {
            return codes.distance(seg, a, b);
        }
        let (va, vb) = (self.get(seg, a), self.get(seg, b));
        distance(seg, &va, &vb)
    }

    fn get(&mut self, seg: &Segment, row: u32) -> Arc<[f32]> {
        Arc::clone(
            self.rows
                .entry(row)
                .or_insert_with(|| seg.row_vector(row as usize).into_owned().into()),
        )
    }
}

fn distance(seg: &Segment, a: &[f32], b: &[f32]) -> f32 {
    counted(1);
    match seg.info.metric {
        Metric::L2 => (seg.kernel.l2)(a, b),
        Metric::Cosine => 1.0 - (seg.kernel.dot)(a, b),
        Metric::Dot => -(seg.kernel.dot)(a, b),
    }
}

/// the rows of `of` by their distance to row `from`, nearest first
fn ranked(seg: &Segment, cache: &mut Decoded, from: u32, of: &[u32]) -> Vec<(f32, u32)> {
    let mut near: Vec<(f32, u32)> = of
        .iter()
        .map(|&x| (cache.between(seg, from, x), x))
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    near
}

/// The neighbor rule of the build (`GraphBuilder::select`): from the nearest on, a candidate is taken when no row taken before is nearer to
/// it than the row itself is; with `alpha` above 1 a second pass fills what is left with those that pass at `alpha`. `fill` then tops up with
/// the nearest of the others.
fn select(
    seg: &Segment,
    cache: &mut Decoded,
    near: &[(f32, u32)],
    max: usize,
    fill: bool,
) -> Vec<u32> {
    let alpha = seg.info.alpha;
    let two = alpha > 1.0;
    let scaled = |d: f32| if d >= 0.0 { d * alpha } else { d };
    let mut taken: Vec<u32> = Vec::with_capacity(max);
    let mut later: Vec<(f32, u32)> = Vec::new();
    for &(d, row) in near {
        if taken.len() >= max {
            break;
        }
        let (mut ok, mut maybe) = (true, two);
        for &s in &taken {
            let between = cache.between(seg, row, s);
            if scaled(between) <= d {
                (ok, maybe) = (false, false);
                break;
            }
            if two && between <= d {
                ok = false;
            }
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
        if taken[first..]
            .iter()
            .all(|&s| scaled(cache.between(seg, row, s)) > d)
        {
            taken.push(row);
        }
    }
    let mut out: Vec<u32> = taken;
    if fill {
        for &(_, row) in near {
            if out.len() >= max {
                break;
            }
            if !out.contains(&row) {
                out.push(row);
            }
        }
    }
    out
}

impl Segment {
    /// The layer 0 links of row `c`.
    #[inline(always)]
    pub(crate) fn links0(&self, c: usize) -> &[u32] {
        match &self.grown {
            Some(g) => {
                let row = g.row(c);
                &row[1..1 + row[0] as usize]
            }
            None => self
                .edges0
                .get(self.off0[c] as usize..self.off0[c + 1] as usize)
                .unwrap_or_default(),
        }
    }

    /// layer 0 as a writer takes it: the offsets, which a graph that grows has to sum up, and the links
    pub(crate) fn layer0(&self) -> (std::borrow::Cow<'_, [u32]>, Edges0<'_>) {
        if self.grown.is_none() {
            return (self.off0.as_slice().into(), Edges0::Array(&self.edges0));
        }
        let n = self.info.n;
        let mut off0 = Vec::with_capacity(n + 1);
        let mut end = 0;
        off0.push(end);
        for r in 0..n {
            end += self.links0(r).len() as u32;
            off0.push(end);
        }
        (off0.into(), Edges0::Rows(self))
    }

    /// the list of row `r` at layer `l` of 1 and up, empty when the row has no such layer
    fn upper(&self, r: u32, l: usize) -> &[u32] {
        let b = self.up_idx[r as usize];
        if b < 0 || l > usize::from(self.level[r as usize]) {
            return &[];
        }
        let at = b as usize + l - 1;
        &self.up_edges[self.up_off[at] as usize..self.up_off[at + 1] as usize]
    }

    /// the loader checks each offset alone; a growth reads and rewrites the spans, so they are checked before it
    fn check_upper(&self) -> Result<(), Error> {
        if self.up_off.windows(2).any(|w| w[0] > w[1])
            || self
                .up_off
                .last()
                .is_some_and(|&e| e as usize > self.up_edges.len())
        {
            return Err(Error::corrupt("UP_OFF", "offsets out of order".to_string()));
        }
        for (r, (&b, &level)) in self.up_idx.iter().zip(&self.level).enumerate() {
            if level > 0 && (b < 0 || b as usize + usize::from(level) >= self.up_off.len()) {
                return Err(Error::corrupt(
                    "UP_IDX",
                    format!("row {r} has no valid upper layers"),
                ));
            }
        }
        Ok(())
    }

    fn set_upper(&mut self, r: u32, l: usize, list: &[u32]) {
        let at = self.up_idx[r as usize] as usize + l - 1;
        let (from, to) = (self.up_off[at] as usize, self.up_off[at + 1] as usize);
        self.up_edges.splice(from..to, list.iter().copied());
        let (was, now) = ((to - from) as u32, list.len() as u32);
        for end in &mut self.up_off[at + 1..] {
            *end = *end - was + now;
        }
    }

    /// the layer 0 links that lead to each row
    fn count_indeg(&self) -> Vec<u32> {
        let mut indeg = vec![0u32; self.info.n];
        for r in 0..self.info.n {
            for &x in self.links0(r) {
                indeg[x as usize] += 1;
            }
        }
        indeg
    }

    fn set_links0(&mut self, r: u32, list: &[u32]) {
        if let Some(mut tree) = self.tree.take() {
            tree.relist(r, self.links0(r as usize), list);
            self.tree = Some(tree);
        }
        if let Some(mut indeg) = self.indeg.take() {
            for &x in self.links0(r as usize) {
                indeg[x as usize] -= 1;
            }
            for &x in list {
                indeg[x as usize] += 1;
            }
            self.indeg = Some(indeg);
        }
        let slot = self
            .grown
            .as_mut()
            .expect("a grown segment")
            .row_mut(r as usize);
        slot[0] = list.len() as u32;
        slot[1..=list.len()].copy_from_slice(list);
    }

    fn list(&self, r: u32, l: usize) -> &[u32] {
        if l == 0 {
            self.links0(r as usize)
        } else {
            self.upper(r, l)
        }
    }

    fn set_list(&mut self, r: u32, l: usize, list: &[u32]) {
        if l == 0 {
            self.set_links0(r, list);
        } else {
            self.set_upper(r, l, list);
        }
    }

    /// layer 0 in slots, from the arrays of a built segment or as the grown one holds it
    fn slots(&self) -> Rows<u32> {
        if let Some(g) = &self.grown {
            return g.clone();
        }
        let n = self.info.n;
        // a build can leave a list longer than 2m (`force_into` of the orphan repair)
        let longest = (0..n).map(|r| self.links0(r).len()).max().unwrap_or(0);
        let width = 1 + longest.max(2 * self.info.m as usize);
        let mut flat = vec![0u32; n * width];
        for (row, slot) in flat.chunks_exact_mut(width).enumerate() {
            let l = self.links0(row);
            slot[0] = l.len() as u32;
            slot[1..=l.len()].copy_from_slice(l);
        }
        Rows::from_vec_to_grow(width, flat)
    }

    /// The nearest `ef` rows of `q` at layer `l` of 1 and up, from `from`, nearest first.
    fn upper_beam(
        &self,
        distance: &impl Fn(u32) -> f32,
        from: u32,
        l: usize,
        ef: usize,
    ) -> Vec<(f32, u32)> {
        #[derive(PartialEq)]
        struct At(f32, u32);
        impl Eq for At {}
        impl Ord for At {
            fn cmp(&self, o: &At) -> std::cmp::Ordering {
                self.0.total_cmp(&o.0).then(self.1.cmp(&o.1))
            }
        }
        impl PartialOrd for At {
            fn partial_cmp(&self, o: &At) -> Option<std::cmp::Ordering> {
                Some(self.cmp(o))
            }
        }
        counted(1);
        let d = distance(from);
        let mut seen = std::collections::HashSet::from([from]);
        let mut todo = BinaryHeap::from([Reverse(At(d, from))]);
        let mut found = BinaryHeap::from([At(d, from)]);
        while let Some(Reverse(At(d, c))) = todo.pop() {
            if found.len() >= ef && found.peek().is_some_and(|w| d > w.0) {
                break;
            }
            for &x in self.upper(c, l) {
                if !seen.insert(x) {
                    continue;
                }
                counted(1);
                let d = distance(x);
                if found.len() < ef || found.peek().is_some_and(|w| d < w.0) {
                    todo.push(Reverse(At(d, x)));
                    found.push(At(d, x));
                    if found.len() > ef {
                        found.pop();
                    }
                }
            }
        }
        found
            .into_sorted_vec()
            .into_iter()
            .map(|At(d, x)| (d, x))
            .collect()
    }

    /// the link from `x` to the row `o` at one layer, with the prune of a full list (`GraphBuilder::add_reverse`)
    fn add_link(&mut self, cache: &mut Decoded, x: u32, l: usize, o: u32, pruned: usize) {
        let max = if l == 0 { 2 } else { 1 } * self.info.m as usize;
        if self.list(x, l).contains(&o) {
            return;
        }
        let mut list = self.list(x, l).to_vec();
        list.push(o);
        if list.len() > max {
            crate::phase::count(4, 1);
            let near = ranked(self, cache, x, &list);
            list = if l == 0 && pruned > 0 {
                // the rule of DiskANN: back to fewer links than the cap, so that the next back links append with no prune
                select(self, cache, &near, pruned.min(max), false)
            } else {
                select(self, cache, &near, max, true)
            };
        }
        self.set_list(x, l, &list);
    }

    /// Takes the layer 0 links to the rows of `gone`, one bit a row, out of the lists of the other rows. Their own lists stay until their turn.
    fn unlink(&mut self, gone: &[u64]) {
        let is = |x: u32| gone[x as usize >> 6] >> (x & 63) & 1 != 0;
        for r in 0..self.info.n as u32 {
            // one bit ORed over the whole list and tested once: no branch a link, and nearly every list of a large graph names no row of `gone`
            let named = self
                .links0(r as usize)
                .iter()
                .fold(0, |a, &x| a | (gone[x as usize >> 6] >> (x & 63)));
            if !is(r) && named & 1 != 0 {
                let list: Vec<u32> = self
                    .links0(r as usize)
                    .iter()
                    .copied()
                    .filter(|&x| !is(x))
                    .collect();
                self.set_links0(r, &list);
            }
        }
    }

    /// `unlink` for the lists of the rows within two links of each taken row, while the kept in-degree says that a link to it is left
    fn unlink_hops(&mut self, taken: &[u32], gone: &[u64]) {
        let is = |x: u32| gone[x as usize >> 6] >> (x & 63) & 1 != 0;
        let drop = |seg: &mut Segment, r: u32| {
            if !is(r) && seg.links0(r as usize).iter().any(|&x| is(x)) {
                let list: Vec<u32> = seg
                    .links0(r as usize)
                    .iter()
                    .copied()
                    .filter(|&x| !is(x))
                    .collect();
                seg.set_links0(r, &list);
            }
        };
        let left = |seg: &Segment, t: u32| seg.indeg.as_ref().is_none_or(|d| d[t as usize] > 0);
        for &t in taken {
            let near = self.links0(t as usize).to_vec();
            for &r in &near {
                drop(self, r);
            }
            for &r in &near {
                if !left(self, t) {
                    break;
                }
                for r2 in self.links0(r as usize).to_vec() {
                    drop(self, r2);
                }
            }
        }
    }

    /// This segment with room for `end` rows, as a growth and the replay of one (`delta.rs`) start: layer 0 in slots, the codes and the slots
    /// in chunks that are shared until they are written, the new rows zero but for their levels, and `by_id` of the old rows only
    /// (`index_new_rows` follows, once the new rows have their ids).
    fn extended(&self, end: usize) -> Result<Segment, Error> {
        let mut out = self.copy_to_grow()?;
        out.extend_to(end);
        Ok(out)
    }

    /// Cuts the codes, and the 1-bit records when there are any, into the small chunks of a growing graph. A tier that grows does this to
    /// every segment as it takes it: chunk by chunk while the codes are of this segment alone, so that its first growth copies only what it
    /// writes, as the estimate of a growth counts it.
    pub(crate) fn cut_to_grow(&mut self) {
        let metric = self.info.metric;
        let Some(q) = self.sq8.as_mut() else { return };
        q.codes.chunk_to_grow();
        let held = self.one_bit.load();
        if let Some(records) = held.as_ref()
            && records.rows.chunk_rows() != GROW_CHUNK_ROWS
            && let Some(records) = records.regrown(q, metric, &[])
        {
            drop(held);
            self.one_bit = Cell::new(Arc::new(Some(Arc::new(records))));
        }
    }

    /// The segment as one that can grow: a copy that shares the chunks of the codes and the slots with `self` until a row of one is written.
    fn copy_to_grow(&self) -> Result<Segment, Error> {
        let Some(q) = self.sq8.as_ref() else {
            return Err(Error::Argument(
                "a segment without codes cannot grow".into(),
            ));
        };
        let mut links = self.slots();
        let mut codes = q.codes.clone();
        codes.chunk_to_grow();
        codes.own_last();
        links.own_last();
        Ok(Segment {
            info: self.info.clone(),
            kernel: self.kernel,
            ids: self.ids.clone(),
            versions: Some(match &self.versions {
                Some(v) => v.clone(),
                None => vec![0; self.info.n],
            }),
            by_id: self.by_id.clone(),
            vectors: crate::mapped::Vectors::Codes,
            level: self.level.clone(),
            off0: Vec::new(),
            edges0: Vec::new(),
            up_idx: self.up_idx.clone(),
            up_off: self.up_off.clone(),
            up_edges: self.up_edges.clone(),
            sq8: Some(Sq8 {
                codes,
                base: q.base.clone(),
                delta: q.delta.clone(),
                norm: q.norm.clone(),
                mean: q.mean.clone(),
            }),
            rabitq: None,
            one_bit: Cell::new(Arc::new(None)),
            dropped_code_bytes: self.dropped_code_bytes,
            grown: Some(links),
            indeg: self.indeg.clone(),
            tree: self.tree.clone(),
        })
    }

    /// Adds empty rows up to `end`, each with the layers that its number gives it. They are not in the order by id yet (`index_new_rows`).
    fn extend_to(&mut self, end: usize) {
        let n = self.info.n;
        let q = self.sq8.as_mut().expect("a segment that grows has codes");
        let links = self.grown.as_mut().expect("a segment that grows has slots");
        self.info.n = end;
        self.ids.resize(end, 0);
        if let Some(v) = &mut self.versions {
            v.resize(end, 0);
        }
        for v in [&mut q.base, &mut q.delta, &mut q.norm] {
            v.resize(end, 0.0);
        }
        for r in n..end {
            let lv = if self.info.flat {
                0
            } else {
                level_of(self.info.seed, r as u64, self.info.m)
            };
            self.level.push(lv as u8);
            if lv == 0 {
                self.up_idx.push(-1);
            } else {
                self.up_idx.push(self.up_off.len() as i32);
                self.up_off
                    .extend(std::iter::repeat_n(self.up_edges.len() as u32, lv + 1));
            }
            q.codes.push_zeroed();
            links.push_zeroed();
        }
        if let Some(indeg) = &mut self.indeg {
            indeg.resize(end, 0);
        }
        if let Some(tree) = &mut self.tree {
            tree.extend_to(end);
        }
    }

    /// merges the rows from `n` on into the order by id
    fn index_new_rows(&mut self, n: usize) {
        let ids = &self.ids;
        let mut new: Vec<u32> = (n as u32..self.info.n as u32).collect();
        new.sort_unstable_by_key(|&r| ids[r as usize]);
        let mut by_id = Vec::with_capacity(self.info.n);
        let mut from = 0;
        for r in new {
            let to =
                from + self.by_id[from..].partition_point(|&o| ids[o as usize] < ids[r as usize]);
            by_id.extend_from_slice(&self.by_id[from..to]);
            by_id.push(r);
            from = to;
        }
        by_id.extend_from_slice(&self.by_id[from..]);
        self.by_id = by_id;
    }

    /// the words of one slot of layer 0 of a grown segment
    #[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // the SQLite adapter
    fn slot_width(&self) -> usize {
        self.grown.as_ref().map_or(0, Rows::width)
    }

    /// Where the walks of a growth of a flat graph start: every one of them starts at the entry, and from a row that leads to no visible row
    /// they would find too few rows and scan all of them. That is the entry while it keeps such a link and the growth does not take it, else
    /// one of the rows that it linked to (`before`), else the first row that does. `None` when no row does.
    pub(crate) fn walk_start(
        &self,
        before: &[u32],
        taken: &dyn Fn(usize) -> bool,
        dead: &dyn Fn(usize) -> bool,
    ) -> Option<usize> {
        let live = |r: usize| !taken(r) && !dead(r);
        let leads = |r: usize| !taken(r) && self.links0(r).iter().any(|&x| live(x as usize));
        std::iter::once(self.info.entry_row)
            .chain(before.iter().map(|&x| x as usize).filter(|&r| live(r)))
            .find(|&r| leads(r))
            .or_else(|| (0..self.info.n).find(|&r| live(r) && leads(r)))
    }

    /// The entry of a flat graph (`graph.flat`), picked again as rows come and go: of a sample of the rows that are not hidden, the one
    /// nearest (squared L2) to their mean, and from there down the links of layer 0 while a linked row is nearer. A build takes the nearest
    /// of all rows to the mean of all, which is two passes over the graph.
    fn pick_entry(&mut self, cache: &mut Decoded, hidden: &[u64]) {
        let live = |r: &usize| hidden[r >> 6] >> (r & 63) & 1 == 0;
        // a row with no link of its own would be all that a search finds
        let leads = |r: &usize| live(r) && !self.links0(*r).is_empty();
        let visible = (0..self.info.n).filter(leads).count();
        if visible == 0 {
            return;
        }
        let step = (visible / ENTRY_SAMPLE).max(1);
        let sample: Vec<usize> = (0..self.info.n).filter(leads).step_by(step).collect();
        let mut sum = MeanSum::new(self.info.dim);
        for &r in &sample {
            sum.add(&cache.get(self, r as u32));
        }
        let mean = sum.mean();
        let far = |v: &[f32]| -> f32 {
            counted(1);
            v.iter().zip(&mean).map(|(a, b)| (a - b) * (a - b)).sum()
        };
        let mut best = (f32::INFINITY, sample[0]);
        for &r in &sample {
            let d = far(&cache.get(self, r as u32));
            if d < best.0 {
                best = (d, r);
            }
        }
        loop {
            let from = best.1;
            for &x in self.links0(from) {
                if leads(&(x as usize)) {
                    let d = far(&cache.get(self, x));
                    if d < best.0 {
                        best = (d, x as usize);
                    }
                }
            }
            if best.1 == from {
                break;
            }
        }
        self.info.entry_row = best.1;
        cache.trim();
    }

    /// Gives every row that is not hidden and that no layer 0 list leads to a link from a near row: a pruned or a replaced list can have held
    /// the last one. The near row gives up its farthest link whose target keeps another, when its list is full (`GraphBuilder::force_into`).
    fn link_orphans(
        &mut self,
        cache: &mut Decoded,
        hidden: &[u64],
        scratch: &mut Scratch,
        params: &SearchParams<'_>,
    ) {
        let n = self.info.n;
        let mut indeg = match &self.indeg {
            Some(kept) => kept.clone(),
            None => self.count_indeg(),
        };
        debug_assert_eq!(indeg, self.count_indeg());
        let max = 2 * self.info.m as usize;
        let entry = self.info.entry_row;
        for row in 0..n {
            cache.trim();
            if indeg[row] > 0 || row == entry || hidden[row >> 6] >> (row & 63) & 1 != 0 {
                continue;
            }
            let from = cache.get(self, row as u32);
            let own = self.links0(row);
            let near = if own.is_empty() {
                let hits = graph::search(
                    self,
                    &from,
                    params,
                    params.k,
                    Some(graph::Hidden::Bits(hidden)),
                    scratch,
                );
                hits.iter()
                    .filter_map(|h| self.row_of(h.id))
                    .find(|&x| x != row)
                    .map(|x| x as u32)
            } else {
                ranked(self, cache, row as u32, own)
                    .first()
                    .map(|&(_, x)| x)
            };
            let Some(x) = near else { continue };
            let mut list = self.links0(x as usize).to_vec();
            if list.len() < max {
                list.push(row as u32);
            } else {
                let farthest = ranked(self, cache, x, &list)
                    .into_iter()
                    .rev()
                    .find(|&(_, y)| indeg[y as usize] > 1);
                let Some(j) = farthest.and_then(|(_, y)| list.iter().position(|&l| l == y)) else {
                    continue;
                };
                indeg[list[j] as usize] -= 1;
                list[j] = row as u32;
            }
            self.set_links0(x, &list);
            indeg[row] += 1;
        }
    }

    /// A segment with the rows of this one and `added`, in the order of their versions. `dead` marks, one bit a row, the rows that are
    /// hidden: no new link goes to one, and an id of `added` that this segment holds (in a hidden row) takes that row. Gives the segment
    /// and the rows that were taken so. `tick` is told the rows linked so far every 32 rows and ends the growth with its error; it paces a
    /// throttled seal. `records` are the 1-bit records of this segment:
    /// those of the new rows are coded before the rows are linked, the walks of the growth take them as a search does, and the grown segment
    /// holds them. The caller sets the measured effort.
    pub(crate) fn grow(
        &self,
        added: &[Added<'_>],
        dead: &[u64],
        ef: usize,
        records: Option<&crate::rabitq::records::OneBit>,
        pruned: usize,
        tick: &dyn Fn(u64) -> Result<(), Error>,
    ) -> Result<(Segment, Vec<u32>), Error> {
        let Some(q) = self.sq8.as_ref().filter(|_| takes(self)) else {
            return Err(Error::Argument(
                "grow takes a segment that keeps SQ8 codes alone".into(),
            ));
        };
        let (n, m, ef) = (self.info.n, self.info.m as usize, ef.max(1));
        self.check_upper()?;
        let is_dead = |r: usize| dead.get(r >> 6).is_some_and(|w| w >> (r & 63) & 1 != 0);
        // where each new row goes
        let mut at = Vec::with_capacity(added.len());
        let mut reused = Vec::new();
        let mut end = n;
        let mut seen = std::collections::HashSet::with_capacity(added.len());
        for &(id, _, v) in added {
            // any value is taken, as a build takes it: a seal that fails on one row would leave the frozen tail for good
            if v.len() != self.info.dim {
                return Err(Error::Argument(format!("row {id}: wrong dimension")));
            }
            let held = self.row_of(id);
            if !seen.insert(id) || held.is_some_and(|r| !is_dead(r)) {
                // ordinary writes hide the older copy of an id
                return Err(Error::corrupt(
                    "VERS",
                    format!("id {id} is visible in two inputs"),
                ));
            }
            match held {
                Some(r) => {
                    reused.push(r as u32);
                    at.push(r as u32);
                }
                None => {
                    at.push(end as u32);
                    end += 1;
                }
            }
        }
        let part = enter(Part::Copy);
        let research = Research::current();
        let mut out = self.extended(end)?;
        if (research.indeg || research.unlink_hops) && out.indeg.is_none() {
            out.indeg = Some(out.count_indeg());
        }
        // before any list changes, and from the entry of the base
        if research.tree && out.tree.is_none() {
            let _part = enter(Part::Orphans);
            out.tree = Some(tree::Tree::walked(&out));
        }
        drop(part);
        let part = enter(Part::Encode);
        let q_out = out.sq8.as_mut().expect("takes");
        for (&(id, ver, v), &r) in added.iter().zip(&at) {
            let r = r as usize;
            let (b, d, nn) = quantize_about(&q.mean, out.info.metric, v, q_out.codes.row_mut(r));
            (q_out.base[r], q_out.delta[r], q_out.norm[r]) = (b, d, nn);
            out.ids[r] = id;
            if let Some(versions) = &mut out.versions {
                versions[r] = ver as i64;
            }
            out.info.ver_min = out.info.ver_min.min(ver as i64);
            out.info.ver_max = out.info.ver_max.max(ver as i64);
        }
        out.index_new_rows(n);
        // the records of the base, with those of the rows that are written: the walks below then take them, as a search does
        // research (`Research::int8_walk`): they are put on the grown segment after the walks, which then take the int8 codes
        let mut later = None;
        if let (Some(records), Some(q)) = (records, &out.sq8) {
            let mut changed = reused.clone();
            changed.extend(n as u32..end as u32);
            if let Some(records) = records.regrown(q, out.info.metric, &changed) {
                let records = Cell::new(Arc::new(Some(Arc::new(records))));
                if research.int8_walk {
                    later = Some(records);
                } else {
                    out.one_bit = records;
                }
            }
        }
        drop(part);
        let part = enter(Part::Unlink);
        // the rows that are hidden, the taken ones not
        let mut hidden = vec![0u64; end.div_ceil(64)];
        let words = dead.len().min(hidden.len());
        hidden[..words].copy_from_slice(&dead[..words]);
        for &r in &reused {
            hidden[r as usize >> 6] &= !(1 << (r & 63));
        }
        // No list leads to a taken row from here on. Its own list stays until its turn: the upper lists of others still lead to it, and a walk
        // that ends on it has to get on from it, or it finds that row alone and scans every row
        if !reused.is_empty() {
            let mut gone = vec![0u64; end.div_ceil(64)];
            // the links of the entry of a flat graph, before this growth takes any away
            let before = match out.info.flat {
                true => out.links0(out.info.entry_row).to_vec(),
                false => Vec::new(),
            };
            for &r in &reused {
                gone[r as usize >> 6] |= 1 << (r & 63);
            }
            if research.unlink_hops {
                out.unlink_hops(&reused, &gone);
            } else {
                out.unlink(&gone);
            }
            if out.info.flat {
                let taken = |r: usize| gone[r >> 6] >> (r & 63) & 1 != 0;
                out.info.entry_row = out
                    .walk_start(&before, &taken, &is_dead)
                    .unwrap_or(at[0] as usize);
            }
        }
        drop(part);
        let mut cache = Decoded {
            rows: HashMap::new(),
            codes: research.codes.then(|| Codes::new(&out)).flatten(),
        };
        let mut scratch = Scratch::new();
        scratch.reserve(end);
        let params = SearchParams::new(ef, ef).compact_ef(ef);
        let mut linked = n;
        // the rows of this growth that are linked
        let mut done = vec![0u64; end.div_ceil(64)];
        for (i, (&(_, _, v), &row)) in added.iter().zip(&at).enumerate() {
            if i > 0 && i % 32 == 0 {
                tick(i as u64)?;
            }
            cache.trim();
            let lv = usize::from(out.level[row as usize]);
            let top = out.info.max_level;
            // the upper layers: down to the layer of the row, then a beam on each of its layers
            let mut cur = out.info.entry_row as u32;
            if lv < top {
                let distance = graph::code_distances(&out, v, &mut scratch);
                for l in (lv + 1..=top).rev() {
                    cur = out.upper_beam(&distance, cur, l, 1)[0].1;
                }
            }
            // links to the row on the upper layers come after the walk of layer 0, whose descent would else reach it
            let mut up: Vec<(u32, usize)> = Vec::new();
            for l in (1..=lv.min(top)).rev() {
                let mut near =
                    out.upper_beam(&graph::code_distances(&out, v, &mut scratch), cur, l, ef);
                cur = near[0].1;
                near.retain(|&(_, x)| x != row && hidden[x as usize >> 6] >> (x & 63) & 1 == 0);
                let chosen = select(&out, &mut cache, &near, m, false);
                // the links that rows of this growth made to a taken row stay
                let back = out.upper(row, l).to_vec();
                out.set_upper(row, l, &chosen);
                for y in back {
                    if done[y as usize >> 6] >> (y & 63) & 1 != 0 && out.upper(y, l).contains(&row)
                    {
                        out.add_link(&mut cache, row, l, y, pruned);
                    }
                }
                up.extend(chosen.into_iter().map(|x| (x, l)));
            }
            // the links that rows of this growth made to a taken row stay, the ones it had before do not
            let mut back = out.links0(row as usize).to_vec();
            // only a row whose list of now has this one: an old link to a row that was taken again is not one
            back.retain(|&y| {
                done[y as usize >> 6] >> (y & 63) & 1 != 0 && out.links0(y as usize).contains(&row)
            });
            // a walk can end on a taken row, to which upper lists still lead. It gets on from there by the row's links of layer 1, which are
            // chosen for its new vector, also when the rows of its old list were all taken too
            if (row as usize) < n && lv >= 1 {
                let mut seed = out.upper(row, 1).to_vec();
                for &x in out.links0(row as usize) {
                    if seed.len() < 2 * m && !seed.contains(&x) {
                        seed.push(x);
                    }
                }
                out.set_links0(row, &seed);
            }
            // layer 0: the walk of a search, which sees the rows that are linked
            let part = enter(Part::Walk);
            out.info.n = linked;
            if pruned > 0 {
                scratch.record_expanded(true);
            }
            // the rows that the walk picked, by their distance on the codes; none of them is read as fp32 for it
            let walked = graph::search_found(
                &out,
                v,
                &params,
                ef,
                Some(graph::Hidden::Bits(&hidden)),
                &mut scratch,
                true,
            );
            drop(part);
            let part = enter(Part::Rescore);
            out.info.n = end;
            let expanded = scratch.record_expanded(false);
            // a segment with few rows is scanned, which also finds the rows that are not linked yet
            let new = |x: u32| (x as usize) < linked && x != row;
            let scored_on_codes = matches!(walked, graph::Found::Codes { .. });
            let mut near = match walked {
                graph::Found::Codes { rows, d, .. } => {
                    let mut near: Vec<(f32, u32)> =
                        d.into_iter().zip(rows).filter(|&(_, x)| new(x)).collect();
                    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                    near
                }
                graph::Found::Hits(hits) => {
                    let found: Vec<u32> = hits
                        .iter()
                        .filter_map(|h| out.row_of(h.id))
                        .map(|x| x as u32)
                        .filter(|&x| new(x))
                        .collect();
                    ranked(&out, &mut cache, row, &found)
                }
            };
            if pruned > 0 {
                // and the rows that the walk expanded on its way, which give the long links
                let have: std::collections::HashSet<u32> = near.iter().map(|x| x.1).collect();
                let more: Vec<u32> = expanded
                    .into_iter()
                    .filter(|&x| new(x) && !have.contains(&x))
                    .filter(|&x| hidden[x as usize >> 6] >> (x & 63) & 1 == 0)
                    .collect();
                // scored as `near` was, so that the two sort on one scale: a walk on the codes scores from `v` itself, and under cosine
                // divides by the length of the decoded row, which the decoded row against itself does not
                if scored_on_codes {
                    counted(more.len() as u64);
                    let to = graph::code_distances(&out, v, &mut scratch);
                    near.extend(more.iter().map(|&x| (to(x), x)));
                } else {
                    near.extend(ranked(&out, &mut cache, row, &more));
                }
                near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            }
            drop(part);
            let part = enter(Part::Forward);
            let forward = match pruned {
                0 => m,
                r => r.min(2 * m),
            };
            let chosen = select(&out, &mut cache, &near, forward, false);
            out.set_links0(row, &chosen);
            drop(part);
            let part = enter(Part::Reverse);
            for y in back {
                out.add_link(&mut cache, row, 0, y, pruned);
            }
            for &x in &chosen {
                out.add_link(&mut cache, x, 0, row, pruned);
            }
            drop(part);
            done[row as usize >> 6] |= 1 << (row & 63);
            for (x, l) in up {
                if l <= usize::from(out.level[x as usize]) {
                    out.add_link(&mut cache, x, l, row, pruned);
                }
            }
            linked = linked.max(row as usize + 1);
            if lv > top {
                out.info.max_level = lv;
                out.info.entry_row = row as usize;
            }
        }
        // research (`Research::entry`)
        let keeps = research.entry && {
            let e = out.info.entry_row;
            hidden[e >> 6] >> (e & 63) & 1 == 0 && !out.links0(e).is_empty() && n >> 12 == end >> 12
        };
        if out.info.flat && !keeps {
            let _part = enter(Part::Entry);
            out.pick_entry(&mut cache, &hidden);
        }
        let part = enter(Part::Orphans);
        if out.tree.is_some() {
            out.reattach(&mut cache, &hidden, &mut scratch, &params);
        } else {
            out.link_orphans(&mut cache, &hidden, &mut scratch, &params);
        }
        drop(part);
        if let Some(records) = later {
            out.one_bit = records;
        }
        tick(added.len() as u64)?;
        // the length of the file, which sizes a permit: nothing reads it as the length of a file that exists
        out.info.file_length =
            self.info.file_length + (end - n) as u64 * self.info.file_length / n.max(1) as u64;
        Ok((out, reused))
    }
}
