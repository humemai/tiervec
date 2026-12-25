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

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use crate::build::{counted, level_of};
use crate::error::Error;
use crate::graph::{self, Scratch, SearchParams};
use crate::rows::{GROW_CHUNK_ROWS, Rows};
use crate::segment::{Metric, Segment, Sq8};
use crate::sq8mean::{MeanSum, quantize_about};
use crate::sync::{Arc, Cell};
use crate::writer::Edges0;

/// under `repairDeletes`: the free slots that stay unused, one row in this many, so that the rows of a growth can go into the chunks that have
/// the most free slots and few chunks of codes are copied
const FREE_RESERVE: usize = 50;

/// the live rows that the walk through deleted rows keeps, and the most deleted rows that it expands (research: `TIERVEC_HEAL`)
pub(crate) const SHORTCUTS: usize = 32;
pub(crate) const EXPANDED: usize = 64;

/// Research only (tiervec#752): how a repair picks, read once from the environment.
pub(crate) struct RepairKnobs {
    /// replacements that an in-neighbor takes for each deleted row in its list (`TIERVEC_REPAIR_IN`, 1; DiskANN3 takes 3)
    pub(crate) per_in: usize,
    /// the rows that get a link to each out-neighbor of a deleted row (`TIERVEC_REPAIR_OUT`, 1; DiskANN3 takes 3; with 0 recall fell to 0.78 on clustered rows)
    pub(crate) per_out: usize,
    /// candidates from a walk through the deleted rows and not from one hop (`TIERVEC_HEAL`, as Qdrant's healer)
    pub(crate) heal: bool,
    /// `near` (the nearest), `rule` (the neighbor rule over the candidates, one for each lost link) or `full` (the neighbor rule over the
    /// kept links and the candidates) (`TIERVEC_REPAIR_PICK`)
    pub(crate) pick: u8,
    /// the links of a deleted row, nearest first, that an in-neighbor chooses from (`TIERVEC_REPAIR_SCAN`, 8)
    pub(crate) scan: usize,
    /// only a list that the delete leaves with fewer links than this takes replacements (`TIERVEC_REPAIR_MIN`, every list)
    pub(crate) min: usize,
    /// after a growth every live row is reached from the entry (`TIERVEC_REACH`, on; 0 leaves only the rows with no link to them linked)
    pub(crate) reach: bool,
}

pub(crate) const PICK_NEAR: u8 = 0;
pub(crate) const PICK_RULE: u8 = 1;
pub(crate) const PICK_FULL: u8 = 2;

pub(crate) fn repair_knobs() -> &'static RepairKnobs {
    static KNOBS: std::sync::OnceLock<RepairKnobs> = std::sync::OnceLock::new();
    KNOBS.get_or_init(|| {
        let n = |k: &str, d: usize| {
            std::env::var(k)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(d)
        };
        RepairKnobs {
            scan: n("TIERVEC_REPAIR_SCAN", 8),
            min: n("TIERVEC_REPAIR_MIN", usize::MAX),
            reach: n("TIERVEC_REACH", 1) != 0,
            per_in: n("TIERVEC_REPAIR_IN", 1),
            per_out: n("TIERVEC_REPAIR_OUT", 1),
            heal: n("TIERVEC_HEAL", 0) != 0,
            pick: match std::env::var("TIERVEC_REPAIR_PICK").as_deref() {
                Ok("rule") => PICK_RULE,
                Ok("full") => PICK_FULL,
                _ => PICK_NEAR,
            },
        }
    })
}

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
struct Decoded(HashMap<u32, Arc<[f32]>>);

/// the most rows that the cache of a growth holds; a growth that filled it would else hold much of the graph as fp32
const DECODED_ROWS: usize = 8192;

impl Decoded {
    /// between two rows of a growth
    fn trim(&mut self) {
        if self.0.len() > DECODED_ROWS {
            self.0.clear();
        }
    }

    fn get(&mut self, seg: &Segment, row: u32) -> Arc<[f32]> {
        Arc::clone(
            self.0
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
    let mut taken: Vec<(u32, Arc<[f32]>)> = Vec::with_capacity(max);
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

    /// The free slots that a growth may give to `want` new ids: hidden rows that an earlier growth has repaired (they have no links) and that
    /// no id of this growth owns. Beyond the reserve only, from the chunks with the most of them first.
    fn free_slots(&self, dead: &dyn Fn(usize) -> bool, claimed: &[u64], want: usize) -> Vec<u32> {
        let free: Vec<u32> = (0..self.info.n)
            .filter(|&r| {
                dead(r) && claimed[r >> 6] >> (r & 63) & 1 == 0 && self.links0(r).is_empty()
            })
            .map(|r| r as u32)
            .collect();
        let take = want.min(free.len().saturating_sub(self.info.n / FREE_RESERVE));
        if take == 0 {
            return Vec::new();
        }
        let mut chunks: Vec<&[u32]> = free
            .chunk_by(|&a, &b| a as usize / GROW_CHUNK_ROWS == b as usize / GROW_CHUNK_ROWS)
            .collect();
        chunks.sort_by_key(|c| Reverse(c.len()));
        let mut out: Vec<u32> = chunks.into_iter().flatten().take(take).copied().collect();
        // popped from the end: the densest chunk first
        out.reverse();
        out
    }

    /// The live rows that a walk from the deleted rows `from_rows` through deleted rows alone reaches, the nearest to `from` first (Qdrant's
    /// `search_shortcuts_on_level`, Apache-2.0, written anew). `old` are the vectors of the deleted rows from before this growth.
    fn shortcuts(
        &self,
        cache: &mut Decoded,
        old: (&Segment, &mut Decoded),
        from: &[f32],
        from_rows: &[u32],
        is: &dyn Fn(u32) -> bool,
    ) -> Vec<(f32, u32)> {
        let (base, then) = old;
        let mut seen: std::collections::HashSet<u32> = from_rows.iter().copied().collect();
        // deleted rows to expand, the nearest last
        let mut pending: Vec<(f32, u32)> = from_rows
            .iter()
            .map(|&d| (distance(self, from, &then.get(base, d)), d))
            .collect();
        let mut found: Vec<(f32, u32)> = Vec::new();
        let mut expanded = 0;
        while expanded < EXPANDED {
            pending.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
            let Some((d, at)) = pending.pop() else { break };
            if found.len() >= SHORTCUTS && d > found[SHORTCUTS - 1].0 {
                break;
            }
            expanded += 1;
            for &x in self.links0(at as usize) {
                if !seen.insert(x) {
                    continue;
                }
                if is(x) {
                    pending.push((distance(self, from, &then.get(base, x)), x));
                } else {
                    let d = distance(self, from, &cache.get(self, x));
                    let i = found.partition_point(|f| f.0 <= d);
                    found.insert(i, (d, x));
                    found.truncate(SHORTCUTS);
                }
            }
        }
        found
    }

    /// Repairs the links around the rows of `gone` (deleted, or about to hold a new vector), after the in-place delete of DiskANN3
    /// (arXiv 2502.13826): a row that links to a deleted row drops it and takes near rows of the deleted row's live neighbours; each of
    /// those neighbours gets links from the others nearest to it; the deleted row keeps no link. One pass over the lists finds every row
    /// that links to one, so none is left. `base` is the segment before this growth.
    fn repair_gone(&mut self, cache: &mut Decoded, base: &Segment, gone: &[u64], pruned: usize) {
        let knobs = repair_knobs();
        let is = |x: u32| gone[x as usize >> 6] >> (x & 63) & 1 != 0;
        let n = self.info.n as u32;
        let max = 2 * self.info.m as usize;
        let mut then = Decoded(HashMap::new());
        let outs: HashMap<u32, Vec<u32>> = (0..n)
            .filter(|&d| is(d))
            .map(|d| {
                let live = self.links0(d as usize).iter().copied();
                (d, live.filter(|&x| !is(x)).collect())
            })
            .collect();
        for a in 0..n {
            if is(a) || !self.links0(a as usize).iter().any(|&x| is(x)) {
                continue;
            }
            cache.trim();
            then.trim();
            let old = self.links0(a as usize).to_vec();
            let mut list: Vec<u32> = old.iter().copied().filter(|&x| !is(x)).collect();
            let from = cache.get(self, a);
            let lost: Vec<u32> = old.iter().copied().filter(|&x| is(x)).collect();
            if list.len() >= knobs.min || knobs.per_in == 0 {
                // it keeps enough links
            } else if knobs.pick == PICK_NEAR && !knobs.heal {
                for d in &lost {
                    let other: Vec<u32> = outs[d]
                        .iter()
                        .copied()
                        .filter(|&x| x != a && !list.contains(&x))
                        .take(knobs.scan)
                        .collect();
                    let near = ranked(self, cache, &from, &other);
                    list.extend(near.iter().take(knobs.per_in).map(|x| x.1));
                }
            } else {
                let mut near = if knobs.heal {
                    self.shortcuts(cache, (base, &mut then), &from, &lost, &is)
                } else {
                    let mut other: Vec<u32> =
                        lost.iter().flat_map(|d| outs[d].iter().copied()).collect();
                    other.sort_unstable();
                    other.dedup();
                    ranked(self, cache, &from, &other)
                };
                near.retain(|&(_, x)| x != a && !list.contains(&x));
                let want = (knobs.per_in * lost.len()).min(max.saturating_sub(list.len()));
                match knobs.pick {
                    PICK_RULE => list.extend(select(self, cache, &near, want, false)),
                    PICK_FULL => list.extend(near.iter().map(|x| x.1)),
                    _ => list.extend(near.iter().take(want).map(|x| x.1)),
                }
            }
            let cap = match (knobs.pick, pruned) {
                (PICK_FULL, p) if p > 0 => p.min(max),
                _ => max,
            };
            if list.len() > cap {
                let near = ranked(self, cache, &from, &list);
                list = match pruned {
                    0 => select(self, cache, &near, max, true),
                    r => select(self, cache, &near, r.min(max), false),
                };
            }
            self.set_links0(a, &list);
        }
        for d in (0..n).filter(|&d| is(d)) {
            let near_of = &outs[&d];
            for &o in near_of.iter().filter(|_| knobs.per_out > 0) {
                cache.trim();
                let from = cache.get(self, o);
                let other: Vec<u32> = near_of.iter().copied().filter(|&x| x != o).collect();
                let near = ranked(self, cache, &from, &other);
                for &(_, b) in near.iter().take(knobs.per_out) {
                    self.add_link(cache, b, 0, o, pruned);
                }
            }
        }
        for d in (0..n).filter(|&d| is(d)) {
            self.set_links0(d, &[]);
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

    /// merges the rows from `n` on into the order by id, and the rows below `n` of `moved`, which have another id now
    fn index_new_rows(&mut self, n: usize, moved: &[u32]) {
        if !moved.is_empty() {
            let mut out = vec![0u64; n.div_ceil(64)];
            for &r in moved {
                out[r as usize >> 6] |= 1 << (r & 63);
            }
            self.by_id
                .retain(|&r| out[r as usize >> 6] >> (r & 63) & 1 == 0);
        }
        let ids = &self.ids;
        let mut new: Vec<u32> = (n as u32..self.info.n as u32)
            .chain(moved.iter().copied())
            .collect();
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
        let mut indeg = vec![0u32; n];
        for r in 0..n {
            for &x in self.links0(r) {
                indeg[x as usize] += 1;
            }
        }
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
                ranked(self, cache, &from, own).first().map(|&(_, x)| x)
            };
            let Some(x) = near else { continue };
            let mut list = self.links0(x as usize).to_vec();
            if list.len() < max {
                list.push(row as u32);
            } else {
                let at = cache.get(self, x);
                let farthest = ranked(self, cache, &at, &list)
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

    /// Gives every live row that no walk over layer 0 from the entry reaches a link from a near row that one does reach. A delete can cut
    /// the only way into a group of rows that still link to each other, so `link_orphans`, which sees only rows with no link to them,
    /// does not find them. One pass over the lists, and one search for each group that was cut off.
    fn link_unreachable(
        &mut self,
        cache: &mut Decoded,
        hidden: &[u64],
        scratch: &mut Scratch,
        params: &SearchParams<'_>,
    ) {
        let n = self.info.n;
        let max = 2 * self.info.m as usize;
        let is_hidden = |r: usize| hidden[r >> 6] >> (r & 63) & 1 != 0;
        let mut indeg = vec![0u32; n];
        for r in 0..n {
            for &x in self.links0(r) {
                indeg[x as usize] += 1;
            }
        }
        let mut seen = vec![false; n];
        let mut todo = Vec::new();
        let reach = |of: &Segment, from: usize, seen: &mut [bool], todo: &mut Vec<usize>| {
            if !std::mem::replace(&mut seen[from], true) {
                todo.push(from);
            }
            while let Some(r) = todo.pop() {
                for &x in of.links0(r) {
                    if !std::mem::replace(&mut seen[x as usize], true) {
                        todo.push(x as usize);
                    }
                }
            }
        };
        reach(self, self.info.entry_row, &mut seen, &mut todo);
        for row in 0..n {
            if seen[row] || is_hidden(row) {
                continue;
            }
            cache.trim();
            let from = cache.get(self, row as u32);
            let hits = graph::search(
                self,
                &from,
                params,
                params.k,
                Some(graph::Hidden::Bits(hidden)),
                scratch,
            );
            // nearest first: a list with room, else one that can give up a link whose target keeps another
            let near: Vec<usize> = hits
                .iter()
                .filter_map(|h| self.row_of(h.id))
                .filter(|&x| x != row && seen[x])
                .collect();
            let Some(&first) = near.first() else { continue };
            let roomy = near.iter().take(8).find(|&&x| self.links0(x).len() < max);
            let x = *roomy.unwrap_or(&first);
            let mut list = self.links0(x).to_vec();
            if list.len() < max {
                list.push(row as u32);
            } else {
                let at = cache.get(self, x as u32);
                let farthest = ranked(self, cache, &at, &list)
                    .into_iter()
                    .rev()
                    .find(|&(_, y)| indeg[y as usize] > 1);
                let Some(j) = farthest.and_then(|(_, y)| list.iter().position(|&l| l == y)) else {
                    continue;
                };
                indeg[list[j] as usize] -= 1;
                list[j] = row as u32;
            }
            self.set_links0(x as u32, &list);
            indeg[row] += 1;
            reach(self, row, &mut seen, &mut todo);
        }
    }

    /// A segment with the rows of this one and `added`, in the order of their versions. `dead` marks, one bit a row, the rows that are
    /// hidden: no new link goes to one, and an id of `added` that this segment holds (in a hidden row) takes that row. Gives the segment
    /// and the rows that were taken so. `tick` is told the rows linked so far every 32 rows and ends the growth with its error; it paces a
    /// throttled seal. `records` are the 1-bit records of this segment:
    /// those of the new rows are coded before the rows are linked, the walks of the growth take them as a search does, and the grown segment
    /// holds them. The caller sets the measured effort.
    #[allow(clippy::too_many_arguments)] // the parts of one growth, each needed once
    pub(crate) fn grow(
        &self,
        added: &[Added<'_>],
        dead: &[u64],
        ef: usize,
        records: Option<&crate::rabitq::records::OneBit>,
        pruned: usize,
        repair: bool,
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
        // the row that each id still has here, hidden
        let mut held = Vec::with_capacity(added.len());
        let mut claimed = vec![0u64; n.div_ceil(64)];
        for &(id, _, v) in added {
            // any value is taken, as a build takes it: a seal that fails on one row would leave the frozen tail for good
            if v.len() != self.info.dim {
                return Err(Error::Argument(format!("row {id}: wrong dimension")));
            }
            let row = self.row_of(id);
            if !seen.insert(id) || row.is_some_and(|r| !is_dead(r)) {
                // ordinary writes hide the older copy of an id
                return Err(Error::corrupt(
                    "VERS",
                    format!("id {id} is visible in two inputs"),
                ));
            }
            if let Some(r) = row {
                claimed[r >> 6] |= 1 << (r & 63);
            }
            held.push(row);
        }
        // the slots of deleted rows that new ids take
        let repair = repair && self.info.flat;
        let mut free = if repair {
            let new_ids = held.iter().filter(|r| r.is_none()).count();
            self.free_slots(&is_dead, &claimed, new_ids)
        } else {
            Vec::new()
        };
        // the free slots that are given out
        let mut given = Vec::with_capacity(free.len());
        for row in held {
            let row = row.or_else(|| {
                let r = free.pop()?;
                given.push(r);
                Some(r as usize)
            });
            match row {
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
        let mut out = self.extended(end)?;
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
        out.index_new_rows(n, &given);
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
        let mut cache = Decoded(HashMap::new());
        // the rows that lose every link to them: the taken ones, and under `repairDeletes` every deleted row that still has links
        let mut gone = vec![0u64; end.div_ceil(64)];
        for &r in &reused {
            gone[r as usize >> 6] |= 1 << (r & 63);
        }
        if repair {
            for r in (0..n).filter(|&r| is_dead(r) && !out.links0(r).is_empty()) {
                gone[r >> 6] |= 1 << (r & 63);
            }
        }
        if gone.iter().any(|&w| w != 0) {
            // the links of the entry of a flat graph, before this growth takes any away
            let before = match out.info.flat {
                true => out.links0(out.info.entry_row).to_vec(),
                false => Vec::new(),
            };
            if repair {
                out.repair_gone(&mut cache, self, &gone, pruned);
                // the walks below read the new vectors of the taken rows
                cache.0.clear();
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
        out.link_orphans(&mut cache, &hidden, &mut scratch, &params);
        if repair && repair_knobs().reach {
            out.link_unreachable(&mut cache, &hidden, &mut scratch, &params);
        }
        tick(added.len() as u64)?;
        #[cfg(feature = "dist-count")]
        {
            let mut counts = [added.len() as u64, 0, 0, 0];
            for r in 0..end {
                let was: &[u32] = if r < n { self.links0(r) } else { &[] };
                let now = out.links0(r);
                if was != now {
                    let kept = now.iter().filter(|x| was.contains(x)).count();
                    counts[1] += 1;
                    counts[2] += kept as u64;
                    counts[3] += (now.len() - kept) as u64;
                }
            }
            crate::build::distances::add_grown(counts);
        }
        // the length of the file, which sizes a permit: nothing reads it as the length of a file that exists
        out.info.file_length =
            self.info.file_length + (end - n) as u64 * self.info.file_length / n.max(1) as u64;
        Ok((out, reused))
    }
}
