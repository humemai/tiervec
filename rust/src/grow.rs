//! Research prototype (issue #781), not used by the tier: a sealed graph that takes new rows without being copied into a builder and
//! sealed again. Layer 0 becomes fixed slots (`1 + 2 * m` words a row: the length, then the links) in chunks that the old and the new
//! segment share; a chunk is copied when the first of its lists is written (the chunk pattern of `rows.rs`, issue #796). The old segment
//! is never written, so a search on it gives the answers it gave before.
//!
//! `cut` takes deleted rows out of the layer 0 lists, so that a walk no longer passes through them.
//!
//! Cosine only. `grow` does not know which rows are deleted: cut again after it. Cutting a full list can take the last link to a row
//! away, and nothing repairs that. What it does not do: no row is put on an upper layer, no id may be in the segment already, the slot of a deleted row is not used again, the
//! upper layers are not repaired, 1-bit records are dropped, and the result cannot be saved.

use crate::error::Error;
use crate::graph::{self, Scratch, SearchParams};
use crate::rows::Rows;
use crate::segment::{Metric, Segment, Sq8};
use crate::sq8mean::quantize_about;
use crate::view::normalize;

/// cosine distance of two decoded rows
fn distance(seg: &Segment, a: &[f32], b: &[f32]) -> f32 {
    let dot = seg.kernel.flat_dot;
    1.0 - dot(a, b) / (dot(a, a) * dot(b, b)).sqrt().max(1e-20)
}

/// The neighbor rule of the build (`GraphBuilder::select`, without the second pass of `alpha` above 1): from the nearest on, a candidate
/// is taken when no row taken before is nearer to it than the row itself is. `fill` then fills the list with the nearest of the others.
fn select(seg: &Segment, near: &[(f32, u32)], max: usize, fill: bool) -> Vec<u32> {
    let alpha = seg.info.alpha;
    let mut taken: Vec<(u32, Vec<f32>)> = Vec::with_capacity(max);
    for &(d, row) in near {
        if taken.len() >= max {
            break;
        }
        let v = seg.row_vector(row as usize).into_owned();
        if taken.iter().all(|(_, s)| distance(seg, &v, s) * alpha > d) {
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

    /// `search` without the rows whose bit is set in `hidden`: the walk may pass through them, the answer does not hold them.
    #[doc(hidden)]
    pub fn search_hidden(
        &self,
        query: &[f32],
        params: &SearchParams<'_>,
        hidden: &[u64],
        scratch: &mut Scratch,
    ) -> Vec<crate::graph::Hit> {
        let ef = params.beam_of(self).max(params.k);
        let hidden = Some(crate::graph::Hidden::Bits(hidden));
        graph::search(self, query, params, ef, hidden, scratch)
    }

    /// A segment in which no layer 0 list of a live row leads to a row whose bit is set in `dead`. Such a list takes, as
    /// `GraphBuilder::consolidate` does, the live rows that it had and the live neighbors of the deleted ones, and keeps of them what
    /// the neighbor rule keeps. The deleted rows stay in the arrays, with their own lists (the entry point may be one of them).
    #[doc(hidden)]
    pub fn cut(&self, dead: &[u64]) -> Result<Segment, Error> {
        let mut out = self.grow(&[], 1)?;
        let m = out.info.m as usize;
        let gone = |r: u32| dead[r as usize >> 6] >> (r & 63) & 1 != 0;
        for row in 0..out.info.n as u32 {
            if gone(row) || !out.links0(row as usize).iter().any(|&x| gone(x)) {
                continue;
            }
            let mut pool: Vec<u32> = Vec::new();
            for &x in out.links0(row as usize) {
                if !gone(x) {
                    pool.push(x);
                } else {
                    let theirs = out.links0(x as usize).iter().copied();
                    pool.extend(theirs.filter(|&y| y != row && !gone(y)));
                }
            }
            pool.sort_unstable();
            pool.dedup();
            let from = out.row_vector(row as usize).into_owned();
            let mut near: Vec<(f32, u32)> = pool
                .iter()
                .map(|&x| (distance(&out, &from, &out.row_vector(x as usize)), x))
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            let list = if near.len() <= 2 * m {
                near.iter().map(|&(_, x)| x).collect()
            } else {
                select(&out, &near, 2 * m, true)
            };
            set(out.grown.as_mut().expect("grown"), row, &list);
        }
        Ok(out)
    }

    /// A segment with the rows of this one and `added` (id, version, vector), linked on layer 0 with a beam of `ef`.
    #[doc(hidden)]
    pub fn grow(&self, added: &[(i64, i64, &[f32])], ef: usize) -> Result<Segment, Error> {
        let (Some(q), true, None) = (&self.sq8, self.info.sq8_only, &self.rabitq) else {
            return Err(Error::Argument(
                "grow takes a segment that keeps SQ8 codes alone".into(),
            ));
        };
        let (n, m) = (self.info.n, self.info.m as usize);
        if self.info.metric != Metric::Cosine || ef == 0 {
            return Err(Error::Argument(
                "grow takes a cosine segment and a beam of at least 1".into(),
            ));
        }
        let mut seen = std::collections::HashSet::with_capacity(added.len());
        for &(id, _, v) in added {
            if v.len() != self.info.dim || !v.iter().all(|x| x.is_finite()) {
                return Err(Error::Argument(format!(
                    "row {id}: not a finite vector of this dimension"
                )));
            }
            if self.row_of(id).is_some() || !seen.insert(id) {
                return Err(Error::Argument(format!("id {id} is there already")));
            }
        }
        let mut links = match &self.grown {
            Some(g) => g.clone(),
            None => {
                // a build can leave a list longer than 2m (`force_into` of the orphan repair)
                let longest = (0..n).map(|r| self.links0(r).len()).max().unwrap_or(0);
                let width = 1 + longest.max(2 * m);
                let mut flat = vec![0u32; n * width];
                for (row, slot) in flat.chunks_exact_mut(width).enumerate() {
                    let l = self.links0(row);
                    slot[0] = l.len() as u32;
                    slot[1..=l.len()].copy_from_slice(l);
                }
                Rows::from_vec(width, flat)
            }
        };
        let mut info = self.info.clone();
        info.n = n + added.len();
        let mut sq8 = Sq8 {
            codes: q.codes.clone(),
            base: q.base.clone(),
            delta: q.delta.clone(),
            norm: q.norm.clone(),
            mean: q.mean.clone(),
        };
        if !added.is_empty() {
            sq8.codes.own_last();
            links.own_last();
        }
        let mut ids = self.ids.clone();
        let mut versions = self.versions.clone();
        let mut level = self.level.clone();
        let mut up_idx = self.up_idx.clone();
        let mut vectors = Vec::with_capacity(added.len());
        for &(id, version, v) in added {
            let mut v = v.to_vec();
            normalize(&self.kernel, info.metric, &mut v);
            let (base, delta, norm) =
                quantize_about(&sq8.mean, info.metric, &v, sq8.codes.push_zeroed());
            sq8.base.push(base);
            sq8.delta.push(delta);
            sq8.norm.push(norm);
            ids.push(id);
            if let Some(vs) = &mut versions {
                vs.push(version);
            }
            level.push(0);
            up_idx.push(-1);
            links.push_zeroed();
            vectors.push(v);
        }
        // the old order by id, with the new rows merged into it
        let mut new: Vec<u32> = (n as u32..info.n as u32).collect();
        new.sort_unstable_by_key(|&r| ids[r as usize]);
        let mut by_id = Vec::with_capacity(info.n);
        let mut from = 0;
        for r in new {
            let at =
                from + self.by_id[from..].partition_point(|&o| ids[o as usize] < ids[r as usize]);
            by_id.extend_from_slice(&self.by_id[from..at]);
            by_id.push(r);
            from = at;
        }
        by_id.extend_from_slice(&self.by_id[from..]);
        let mut out = Segment {
            info,
            kernel: self.kernel,
            ids,
            versions,
            by_id,
            vectors: crate::mapped::Vectors::Codes,
            level,
            off0: Vec::new(),
            edges0: Vec::new(),
            up_idx,
            up_off: self.up_off.clone(),
            up_edges: self.up_edges.clone(),
            sq8: Some(sq8),
            rabitq: None,
            one_bit: crate::sync::Cell::new(std::sync::Arc::new(None)),
            dropped_code_bytes: self.dropped_code_bytes,
            grown: Some(links),
        };
        let mut scratch = Scratch::new();
        let params = SearchParams::new(ef, ef).compact_ef(ef);
        for (i, v) in vectors.iter().enumerate() {
            let row = (n + i) as u32;
            // a row is found once a list leads to it, so the walk sees the rows added before it
            // the search sees the rows below this one alone: the later rows of the batch are not linked yet
            out.info.n = row as usize;
            let hits = graph::search(&out, v, &params, ef, None, &mut scratch);
            out.info.n = n + added.len();
            let mut near: Vec<(f32, u32)> = hits
                .iter()
                .filter_map(|h| out.row_of(h.id))
                // a segment with few rows is scanned, which also finds the rows not linked yet
                .filter(|&r| (r as u32) < row)
                .map(|r| (distance(&out, v, &out.row_vector(r)), r as u32))
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            let chosen = select(&out, &near, m, false);
            for &other in &chosen {
                let list = out.links0(other as usize);
                let list = if list.len() < 2 * m {
                    let mut list = list.to_vec();
                    list.push(row);
                    list
                } else {
                    let from = out.row_vector(other as usize).into_owned();
                    let mut near: Vec<(f32, u32)> = list
                        .iter()
                        .chain([&row])
                        .map(|&x| (distance(&out, &from, &out.row_vector(x as usize)), x))
                        .collect();
                    near.sort_by(|a, b| a.0.total_cmp(&b.0));
                    select(&out, &near, 2 * m, true)
                };
                set(out.grown.as_mut().expect("grown"), other, &list);
            }
            set(out.grown.as_mut().expect("grown"), row, &chosen);
        }
        Ok(out)
    }
}

fn set(links: &mut Rows<u32>, row: u32, list: &[u32]) {
    let slot = links.row_mut(row as usize);
    slot[0] = list.len() as u32;
    slot[1..=list.len()].copy_from_slice(list);
}
