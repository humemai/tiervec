//! The neighbor lists of a graph under construction (`build.rs`). The layer 0 lists are one array of `stride` slots per row, which `take_zero`
//! turns into the `edges0` of the segment where it is, so that a build with `M` up to 64 does not hold both (issue #773; `MOST_SLOTS` for
//! a larger `M`). The upper layers, which few rows have, are lists of their own.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// The most layer 0 slots of a row in the array; what is longer goes to `Rest::over`. Only a graph with `M` above 64 has many such lists. Its
/// layer 0 is then copied at the end of a build (`take_zero`), beside the full array.
pub(crate) const MOST_SLOTS: usize = 130;

/// What one row's lock guards: its part of the layer 0 array, and its other lists.
pub(crate) struct Node {
    /// the length of the layer 0 list
    len: u32,
    /// for a row above layer 0, and for one whose layer 0 list is longer than `stride`
    rest: Option<Box<Rest>>,
}

#[derive(Default)]
struct Rest {
    /// the entries of the layer 0 list from `stride` on: `force_into` can make a list that long, and so can `M` above 64
    over: Vec<u32>,
    /// the lists of layer 1 and up
    upper: Vec<Vec<u32>>,
}

impl Node {
    /// the number of layers of the row
    pub(crate) fn layers(&self) -> usize {
        1 + self.rest.as_ref().map_or(0, |r| r.upper.len())
    }

    /// the length of the list at a layer that the row has
    pub(crate) fn list_len(&self, layer: usize) -> usize {
        match layer {
            0 => self.len as usize,
            _ => self.rest.as_ref().map_or(0, |r| r.upper[layer - 1].len()),
        }
    }
}

/// One lock per row (Java: a striped monitor of the owning node, taken by one writer at a time and never nested); a reader copies a list under
/// the read lock, so it always sees a whole list. The slots of a row are atomics only so that rows of one array can be written under their own
/// locks, which order the accesses.
pub(crate) struct Links {
    stride: usize,
    zero: Vec<AtomicU32>,
    rows: Vec<RwLock<Node>>,
}

impl Links {
    /// for layer 0 lists of up to `most` entries, but for the few that `force_into` makes longer
    pub(crate) fn new(most: usize) -> Links {
        Links {
            stride: most.min(MOST_SLOTS),
            zero: Vec::new(),
            rows: Vec::new(),
        }
    }

    /// room for `n` more rows, and no more than that: the array is large
    pub(crate) fn reserve(&mut self, n: usize) {
        self.zero.reserve_exact(n * self.stride);
        self.rows.reserve(n);
    }

    /// appends a row of `level + 1` empty lists
    pub(crate) fn push(&mut self, level: usize) {
        self.zero
            .resize_with(self.zero.len() + self.stride, AtomicU32::default);
        let rest = (level > 0).then(|| {
            Box::new(Rest {
                over: Vec::new(),
                upper: vec![Vec::new(); level],
            })
        });
        self.rows.push(RwLock::new(Node { len: 0, rest }));
    }

    pub(crate) fn read(&self, row: u32) -> RwLockReadGuard<'_, Node> {
        self.rows[row as usize]
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn write(&self, row: u32) -> RwLockWriteGuard<'_, Node> {
        self.rows[row as usize]
            .write()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn node(&mut self, row: usize) -> &mut Node {
        self.rows[row]
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// the layer 0 list of a row, in its order; `node` is the row's, locked
    pub(crate) fn zero<'a>(&'a self, row: u32, node: &'a Node) -> impl Iterator<Item = u32> + 'a {
        let from = row as usize * self.stride;
        let in_place = (node.len as usize).min(self.stride);
        let over = node.rest.as_ref().map_or(&[][..], |r| &r.over);
        self.zero[from..from + in_place]
            .iter()
            .map(|a| a.load(Ordering::Relaxed))
            .chain(over.iter().copied())
    }

    /// the layer 0 list of a row as one slice, copied to `short`, or to `long` when it is longer than that; `node` is the row's, locked
    pub(crate) fn zero_slice<'a>(
        &self,
        row: u32,
        node: &Node,
        short: &'a mut [u32; MOST_SLOTS],
        long: &'a mut Vec<u32>,
    ) -> &'a [u32] {
        if node.len as usize > MOST_SLOTS {
            long.extend(self.zero(row, node));
            return long;
        }
        for (to, v) in short.iter_mut().zip(self.zero(row, node)) {
            *to = v;
        }
        &short[..node.len as usize]
    }

    /// appends the list of a row at one layer to `out` (nothing above the layers of the row)
    pub(crate) fn extend(&self, row: u32, node: &Node, layer: usize, out: &mut Vec<u32>) {
        if layer == 0 {
            out.extend(self.zero(row, node));
        } else if let Some(list) = node.rest.as_ref().and_then(|r| r.upper.get(layer - 1)) {
            out.extend_from_slice(list);
        }
    }

    /// replaces the list of a row at a layer that it has; `node` is the row's, locked for writing
    pub(crate) fn set(&self, row: u32, node: &mut Node, layer: usize, new: &[u32]) {
        if layer > 0 {
            let rest = node.rest.as_mut().expect("a row above layer 0");
            rest.upper[layer - 1] = new.to_vec();
            return;
        }
        let from = row as usize * self.stride;
        for (slot, &v) in self.zero[from..from + self.stride].iter().zip(new) {
            slot.store(v, Ordering::Relaxed);
        }
        node.len = new.len() as u32;
        let over = new.get(self.stride..).unwrap_or_default();
        if !over.is_empty() {
            node.rest.get_or_insert_default().over = over.to_vec();
        } else if let Some(rest) = &mut node.rest {
            rest.over = Vec::new();
        }
    }

    /// The number of layer 0 links of the rows that `map` keeps, and whether the lists can be compacted where they are: what is written must
    /// end at or before the slots of the next row. Only lists longer than their slots can break this.
    fn kept(&mut self, map: &[u32]) -> (usize, bool) {
        let (mut links, mut fits) = (0, true);
        for (o, &r) in map.iter().enumerate() {
            if r != u32::MAX {
                links += self.node(o).len as usize;
                fits &= links <= (o + 1) * self.stride;
            }
        }
        (links, fits)
    }

    /// The layer 0 lists of the rows that `map` keeps (`u32::MAX` marks one that leaves), one after the other and renumbered by it, with the
    /// start of each row, and the end of the last, in `off0`. The array of the lists becomes the result, and the lists are gone after it;
    /// the upper layers stay.
    pub(crate) fn take_zero(&mut self, map: &[u32], off0: &mut [u32]) -> Vec<u32> {
        let stride = self.stride;
        let (links, fits) = self.kept(map);
        // lists that do not fit go into an array of their own
        let mut own = Vec::with_capacity(if fits { 0 } else { links });
        let mut at = 0;
        for (o, &r) in map.iter().enumerate() {
            if r == u32::MAX {
                continue;
            }
            off0[r as usize] = at as u32;
            let new = |v: u32| Some(map[v as usize]).filter(|&v| v != u32::MAX);
            if !fits {
                let node = self.read(o as u32);
                own.extend(self.zero(o as u32, &node).filter_map(new));
                at = own.len();
                continue;
            }
            let len = self.node(o).len as usize;
            for i in o * stride..o * stride + len.min(stride) {
                if let Some(v) = new(*self.zero[i].get_mut()) {
                    *self.zero[at].get_mut() = v;
                    at += 1;
                }
            }
            if len > stride {
                let rest = self.node(o).rest.as_mut().expect("a long list");
                for v in std::mem::take(&mut rest.over).into_iter().filter_map(new) {
                    *self.zero[at].get_mut() = v;
                    at += 1;
                }
            }
        }
        off0[off0.len() - 1] = at as u32;
        let mut zero = std::mem::take(&mut self.zero);
        if !fits {
            return own;
        }
        zero.truncate(at);
        // the standard library collects this into the allocation that it reads
        let mut edges: Vec<u32> = zero.into_iter().map(AtomicU32::into_inner).collect();
        edges.shrink_to_fit();
        edges
    }

    /// the upper lists of a row, from layer 1 on
    pub(crate) fn upper(&mut self, row: usize) -> &[Vec<u32>] {
        self.node(row).rest.as_ref().map_or(&[][..], |r| &r.upper)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `take_zero` renumbers the lists and drops the rows that leave: in the array of the lists when they fit there, also with a list longer
    /// than its slots, and else in another one
    #[test]
    fn take_zero_compacts_in_place_when_the_lists_fit() {
        let short: [&[u32]; 4] = [&[1, 2, 3], &[0, 3], &[0], &[2, 1, 0]];
        let long_first: [&[u32]; 4] = [&[1, 2, 3, 1, 3], &[0, 3], &[0], &[2, 1, 0]];
        let long_later: [&[u32]; 4] = [&[2], &[0, 3], &[0, 1, 3, 2, 0], &[2, 1, 0]];
        let long_leaves: [&[u32]; 4] = [&[1, 2, 3], &[0, 3, 2, 0, 3], &[0], &[2, 1, 0]];
        for (lists, in_place) in [
            (short, true),
            (long_first, false),
            (long_later, true),
            (long_leaves, true),
        ] {
            let mut links = Links::new(3);
            links.reserve(4);
            (0..4).for_each(|_| links.push(0));
            for (row, list) in lists.into_iter().enumerate() {
                let mut node = links.write(row as u32);
                links.set(row as u32, &mut node, 0, list);
                let mut got = Vec::new();
                links.extend(row as u32, &node, 0, &mut got);
                assert_eq!(got, list);
            }
            // row 1 leaves
            let map = [0, u32::MAX, 1, 2];
            let (mut want, mut want_off) = (Vec::new(), vec![0]);
            for row in [0, 2, 3] {
                let kept = lists[row].iter().map(|&v| map[v as usize]);
                want.extend(kept.filter(|&v| v != u32::MAX));
                want_off.push(want.len() as u32);
            }
            assert_eq!(links.zero.capacity(), 12, "the reserve is exact");
            assert_eq!(links.kept(&map).1, in_place, "{lists:?}");
            let mut off0 = [0; 4];
            let edges = links.take_zero(&map, &mut off0);
            assert_eq!(edges, want, "{lists:?}");
            assert_eq!(off0, want_off[..], "{lists:?}");
        }
    }
}
