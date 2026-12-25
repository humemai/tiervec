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
#[cfg(any(feature = "sqlite", all(test, not(any(loom, shuttle)))))]
pub(crate) mod delta;

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use crate::build::{counted, level_of};
use crate::config::Config;
use crate::error::Error;
use crate::graph::{self, Scratch, SearchParams};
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

/// A decoded row. One growth owns its rows, so this is the `Arc` of `std` also where `crate::sync` swaps in that of loom or shuttle, which
/// cannot be made from a `Vec`.
type Row = std::sync::Arc<[f32]>;

/// what a growth takes from the configuration
#[derive(Clone, Copy)]
pub(crate) struct Settings {
    /// `graph.prunedDegree`
    pruned: usize,
    /// `growLinkChunkRows` and `growDecodedRows`, which change what a growth holds and not what it makes
    pub(crate) link_rows: usize,
    decoded_rows: usize,
}

impl Settings {
    pub(crate) fn of(cfg: &Config) -> Settings {
        Settings {
            pruned: cfg.graph.pruned() as usize,
            link_rows: cfg.grow_link_chunk_rows as usize,
            decoded_rows: cfg.grow_decoded_rows as usize,
        }
    }
}

/// the rows of a segment as construction reads them, decoded once per step
struct Decoded {
    held: HashMap<u32, Row>,
    /// the most rows held; a growth that kept every row would hold much of the graph as fp32
    most: usize,
}

/// (n, of): a row is well named when `n` of the `of` nearest rows that it links to link back to it. A growth looks for the others that it
/// touched by their own vector.
const WELL_NAMED: (usize, usize) = (3, 6);
/// the same for a row whose link another one takes (`adopt`)
const NAMED: (usize, usize) = (1, 3);
/// the beam with which a growth looks for the rows that it touched
const FIND_BEAM: usize = 16;
/// how many of the rows nearest to a row are asked for room before one has to give up a link for it (`adopt`)
const ADOPTERS: usize = 10;

impl Decoded {
    /// between two rows of a growth
    fn trim(&mut self) {
        if self.held.len() > self.most {
            self.held.clear();
        }
    }

    fn get(&mut self, seg: &Segment, row: u32) -> Row {
        Row::clone(
            self.held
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

/// the rows of `of` by their distance to `from`, nearest first
fn ranked(seg: &Segment, cache: &mut Decoded, from: &[f32], of: &[u32]) -> Vec<(f32, u32)> {
    let mut near: Vec<(f32, u32)> = of
        .iter()
        .map(|&x| (distance(seg, from, &cache.get(seg, x)), x))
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
    let mut taken: Vec<(u32, Row)> = Vec::with_capacity(max);
    let mut later: Vec<(f32, u32)> = Vec::new();
    for &(d, row) in near {
        if taken.len() >= max {
            break;
        }
        let v = cache.get(seg, row);
        let (mut ok, mut maybe) = (true, two);
        for (_, s) in &taken {
            let between = distance(seg, &v, s);
            if scaled(between) <= d {
                (ok, maybe) = (false, false);
                break;
            }
            if two && between <= d {
                ok = false;
            }
        }
        if ok {
            taken.push((row, v));
        } else if maybe {
            later.push((d, row));
        }
    }
    let first = taken.len();
    for (d, row) in later {
        if taken.len() >= max {
            break;
        }
        let v = cache.get(seg, row);
        if taken[first..]
            .iter()
            .all(|(_, s)| scaled(distance(seg, &v, s)) > d)
        {
            taken.push((row, v));
        }
    }
    let mut out: Vec<u32> = taken.into_iter().map(|(row, _)| row).collect();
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

    fn set_links0(&mut self, r: u32, list: &[u32]) {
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

    /// layer 0 in slots, `rows` of them a chunk, from the arrays of a built segment or as the grown one holds it
    fn slots(&self, rows: usize) -> Rows<u32> {
        if let Some(g) = &self.grown {
            let mut g = g.clone();
            g.chunk_to_grow(rows);
            return g;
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
        Rows::from_vec_to_grow(width, flat, rows)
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
            let from = cache.get(self, x);
            let near = ranked(self, cache, &from, &list);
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
            if !is(r) && self.links0(r as usize).iter().any(|&x| is(x)) {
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

    /// This segment with room for `end` rows, as a growth and the replay of one (`delta.rs`) start: layer 0 in slots, the codes and the slots
    /// in chunks that are shared until they are written, the new rows zero but for their levels, and `by_id` of the old rows only
    /// (`index_new_rows` follows, once the new rows have their ids).
    fn extended(&self, end: usize, link_rows: usize) -> Result<Segment, Error> {
        let mut out = self.copy_to_grow(link_rows)?;
        out.extend_to(end);
        Ok(out)
    }

    /// Cuts the codes, and the 1-bit records when there are any, into the small chunks of a growing graph, of `rows` rows. A tier that grows
    /// does this to every segment as it takes it: chunk by chunk while the codes are of this segment alone, so that its first growth copies
    /// only what it writes, as the estimate of a growth counts it.
    pub(crate) fn cut_to_grow(&mut self, rows: usize) {
        let metric = self.info.metric;
        let Some(q) = self.sq8.as_mut() else { return };
        q.codes.chunk_to_grow(rows);
        let held = self.one_bit.load();
        if let Some(records) = held.as_ref()
            && records.rows.chunk_rows() > q.codes.chunk_rows()
            && let Some(records) = records.regrown(q, metric, &[])
        {
            drop(held);
            self.one_bit = Cell::new(Arc::new(Some(Arc::new(records))));
        }
    }

    /// The segment as one that can grow: a copy that shares the chunks of the codes and the slots with `self` until a row of one is written.
    fn copy_to_grow(&self, link_rows: usize) -> Result<Segment, Error> {
        let Some(q) = self.sq8.as_ref() else {
            return Err(Error::Argument(
                "a segment without codes cannot grow".into(),
            ));
        };
        let mut links = self.slots(link_rows);
        let mut codes = q.codes.clone();
        codes.chunk_to_grow(GROW_CHUNK_ROWS);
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

    /// Whether `n` of the `of` nearest rows that `row` links to link back to it, `but` not counted. A search for the vector of a row ends
    /// among the rows nearest to it, and finds it by their lists: the list of a row far away does not help.
    fn named_near(&self, cache: &mut Decoded, row: u32, but: u32, (n, of): (usize, usize)) -> bool {
        let v = cache.get(self, row);
        ranked(self, cache, &v, self.links0(row as usize))
            .iter()
            .take(of)
            .filter(|&&(_, x)| x != but && self.links0(x as usize).contains(&row))
            .count()
            >= n
    }

    /// The rows that a growth from `base` can have made hard to find: the new ones, and those that a list named before and names no more.
    fn touched(&self, base: &Segment, at: &[u32]) -> Vec<u32> {
        let mut rows = at.to_vec();
        let shared = base.grown.as_ref().zip(self.grown.as_ref());
        for r in 0..base.info.n {
            if shared.is_some_and(|(a, b)| a.shares_row(b, r)) {
                continue;
            }
            let now = self.links0(r);
            rows.extend(base.links0(r).iter().filter(|x| !now.contains(x)));
        }
        rows.sort_unstable();
        rows.dedup();
        rows
    }

    /// Links `row` from one of the rows nearest to it that `may` allows: from the nearest one with room in its list, else from the nearest one
    /// that has a link to give up, its farthest whose target keeps a near row that names it and that `spare(from, target)` allows. Gives the
    /// row that took it.
    #[allow(clippy::too_many_arguments)]
    fn adopt(
        &mut self,
        cache: &mut Decoded,
        row: u32,
        hidden: &[u64],
        scratch: &mut Scratch,
        params: &SearchParams<'_>,
        may: &dyn Fn(u32) -> bool,
        spare: &dyn Fn(u32, u32) -> bool,
    ) -> Option<u32> {
        let max = 2 * self.info.m as usize;
        let v = cache.get(self, row);
        let hits = graph::search(
            self,
            &v,
            params,
            params.k,
            Some(graph::Hidden::Bits(hidden)),
            scratch,
        );
        let mut near: Vec<u32> = hits
            .iter()
            .filter_map(|h| self.row_of(h.id))
            .map(|x| x as u32)
            .chain(self.links0(row as usize).iter().copied())
            .filter(|&x| x != row && hidden[x as usize >> 6] >> (x & 63) & 1 == 0 && may(x))
            .collect();
        near.sort_unstable();
        near.dedup();
        let near = ranked(self, cache, &v, &near);
        let roomy = near
            .iter()
            .take(ADOPTERS)
            .find(|&&(_, x)| self.links0(x as usize).len() < max);
        let (x, list) = if let Some(&(_, x)) = roomy {
            let mut list = self.links0(x as usize).to_vec();
            list.push(row);
            (x, list)
        } else {
            near.iter().find_map(|&(_, x)| {
                let mut list = self.links0(x as usize).to_vec();
                let at = cache.get(self, x);
                let (_, y) = (ranked(self, cache, &at, &list).into_iter().rev())
                    .find(|&(_, y)| spare(x, y) && self.named_near(cache, y, x, NAMED))?;
                let j = list.iter().position(|&l| l == y)?;
                list[j] = row;
                Some((x, list))
            })?
        };
        self.set_links0(x, &list);
        let mut own = self.links0(row as usize).to_vec();
        if own.len() < max && !own.contains(&x) {
            own.push(x);
            self.set_links0(row, &own);
        }
        Some(x)
    }

    /// Makes the rows that are not hidden ones that a search finds. First each of `touched` that few near rows name and that a search with a
    /// small beam does not find by its own vector gets a link from a near row: a pruned or a replaced list can have held it. Then each that
    /// no walk over layer 0 reaches from the entry row gets a link from a near row that one does, which gives up only links that are not the
    /// way by which this walk first reached their targets, so no row that was reached is lost by it.
    fn link_orphans(
        &mut self,
        cache: &mut Decoded,
        hidden: &[u64],
        scratch: &mut Scratch,
        params: &SearchParams<'_>,
        touched: &[u32],
    ) {
        let n = self.info.n;
        let entry = self.info.entry_row;
        let is_hidden = |r: usize| hidden[r >> 6] >> (r & 63) & 1 != 0;
        let small = SearchParams::new(FIND_BEAM, FIND_BEAM).compact_ef(FIND_BEAM);
        for &row in touched.iter().filter(|&&r| !is_hidden(r as usize)) {
            cache.trim();
            if self.named_near(cache, row, u32::MAX, WELL_NAMED) {
                continue;
            }
            let v = cache.get(self, row);
            let marks = Some(graph::Hidden::Bits(hidden));
            let hits = graph::search(self, &v, &small, FIND_BEAM, marks, scratch);
            if hits.iter().all(|h| h.id != self.ids[row as usize]) {
                self.adopt(cache, row, hidden, scratch, params, &|_| true, &|_, _| true);
            }
        }
        // the row from which the walk first reached each row, `NONE` while it has not
        const NONE: u32 = u32::MAX;
        let mut from = vec![NONE; n];
        let mut queue = Vec::with_capacity(n);
        from[entry] = entry as u32;
        queue.push(entry as u32);
        let mut walked = 0;
        self.walk(&mut from, &mut queue, &mut walked);
        let max = 2 * self.info.m as usize;
        for row in 0..n {
            cache.trim();
            if from[row] != NONE || is_hidden(row) {
                continue;
            }
            let near = self.adopt(
                cache,
                row as u32,
                hidden,
                scratch,
                params,
                &|x| from[x as usize] != NONE,
                &|x, y| from[y as usize] != x,
            );
            // should every near one hold only links of the walk: the rows that were reached, in the order of the walk
            let taken = near.or_else(|| {
                let (x, list) = queue.iter().find_map(|&x| {
                    let mut list = self.links0(x as usize).to_vec();
                    if list.len() < max {
                        list.push(row as u32);
                    } else {
                        let j = list.iter().position(|&y| from[y as usize] != x)?;
                        list[j] = row as u32;
                    }
                    Some((x, list))
                })?;
                self.set_links0(x, &list);
                Some(x)
            });
            let Some(x) = taken else { continue };
            from[row] = x;
            queue.push(row as u32);
            self.walk(&mut from, &mut queue, &mut walked);
        }
    }

    /// goes on with the walk over layer 0 from the rows of `queue` from `walked` on
    fn walk(&self, from: &mut [u32], queue: &mut Vec<u32>, walked: &mut usize) {
        while *walked < queue.len() {
            let u = queue[*walked];
            *walked += 1;
            for &x in self.links0(u as usize) {
                if from[x as usize] == u32::MAX {
                    from[x as usize] = u;
                    queue.push(x);
                }
            }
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
        settings: Settings,
        tick: &dyn Fn(u64) -> Result<(), Error>,
    ) -> Result<(Segment, Vec<u32>), Error> {
        let Some(q) = self.sq8.as_ref().filter(|_| takes(self)) else {
            return Err(Error::Argument(
                "grow takes a segment that keeps SQ8 codes alone".into(),
            ));
        };
        let (n, m, ef) = (self.info.n, self.info.m as usize, ef.max(1));
        let pruned = settings.pruned;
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
        let mut out = self.extended(end, settings.link_rows)?;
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
        if let (Some(records), Some(q)) = (records, &out.sq8) {
            let mut changed = reused.clone();
            changed.extend(n as u32..end as u32);
            if let Some(records) = records.regrown(q, out.info.metric, &changed) {
                out.one_bit = Cell::new(Arc::new(Some(Arc::new(records))));
            }
        }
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
            out.unlink(&gone);
            if out.info.flat {
                let taken = |r: usize| gone[r >> 6] >> (r & 63) & 1 != 0;
                out.info.entry_row = out
                    .walk_start(&before, &taken, &is_dead)
                    .unwrap_or(at[0] as usize);
            }
        }
        let mut cache = Decoded {
            held: HashMap::new(),
            most: settings.decoded_rows,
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
                    let from = cache.get(&out, row);
                    ranked(&out, &mut cache, &from, &found)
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
                    let from = cache.get(&out, row);
                    near.extend(ranked(&out, &mut cache, &from, &more));
                }
                near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            }
            let forward = match pruned {
                0 => m,
                r => r.min(2 * m),
            };
            let chosen = select(&out, &mut cache, &near, forward, false);
            out.set_links0(row, &chosen);
            for y in back {
                out.add_link(&mut cache, row, 0, y, pruned);
            }
            for &x in &chosen {
                out.add_link(&mut cache, x, 0, row, pruned);
            }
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
        if out.info.flat {
            out.pick_entry(&mut cache, &hidden);
        }
        let touched = out.touched(self, &at);
        out.link_orphans(&mut cache, &hidden, &mut scratch, &params, &touched);
        tick(added.len() as u64)?;
        // the length of the file, which sizes a permit: nothing reads it as the length of a file that exists
        out.info.file_length =
            self.info.file_length + (end - n) as u64 * self.info.file_length / n.max(1) as u64;
        Ok((out, reused))
    }
}

/// (live rows, live rows that no layer 0 list leads to, live rows that no walk over layer 0 from the entry row reaches, the same when the
/// walk may also start at every row of the upper layers that the entry row leads to)
#[cfg(all(test, not(any(loom, shuttle))))]
pub(crate) fn unreached(seg: &Segment, hidden: &[u64]) -> [usize; 4] {
    let n = seg.info.n;
    let is_hidden = |r: usize| hidden.get(r >> 6).is_some_and(|w| w >> (r & 63) & 1 != 0);
    let mut indeg = vec![0u32; n];
    for r in 0..n {
        for &x in seg.links0(r) {
            indeg[x as usize] += 1;
        }
    }
    let walk = |seeds: Vec<u32>| {
        let mut seen = vec![false; n];
        for &s in &seeds {
            seen[s as usize] = true;
        }
        let mut queue = seeds;
        while let Some(u) = queue.pop() {
            for &v in seg.links0(u as usize) {
                if !std::mem::replace(&mut seen[v as usize], true) {
                    queue.push(v);
                }
            }
        }
        seen
    };
    let entry = seg.info.entry_row as u32;
    let mut upper = vec![entry];
    let mut held = std::collections::HashSet::from([entry]);
    let mut at = 0;
    while at < upper.len() {
        let u = upper[at];
        at += 1;
        for l in 1..=usize::from(seg.level[u as usize]) {
            for &v in seg.upper(u, l) {
                if held.insert(v) {
                    upper.push(v);
                }
            }
        }
    }
    let (a, b) = (walk(vec![entry]), walk(upper));
    let live = |f: &dyn Fn(usize) -> bool| (0..n).filter(|&r| !is_hidden(r) && f(r)).count();
    [
        live(&|_| true),
        live(&|r| indeg[r] == 0 && r != entry as usize),
        live(&|r| !a[r]),
        live(&|r| !b[r]),
    ]
}
