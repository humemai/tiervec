//! The neighbor lists of a graph under construction (`build.rs`). The layer 0 lists are one array of `stride` slots per row, which `take_zero`
//! turns into the `edges0` of the segment where it is, so that a build never holds both (issue #773). The upper layers, which few rows have,
//! are lists of their own.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// What one row's lock guards: its part of the layer 0 array, and its other lists.
pub(crate) struct Node {
    /// the length of the layer 0 list
    len: u32,
    /// for a row above layer 0, and for one whose layer 0 list is longer than `stride`
    rest: Option<Box<Rest>>,
}

#[derive(Default)]
struct Rest {
    /// the entries of the layer 0 list from `stride` on: only `force_into` makes a list that long, or a file that holds one
    over: Vec<u32>,
    /// the lists of layer 1 and up
    upper: Vec<Vec<u32>>,
}

impl Node {
    /// the number of layers of the row
    pub(crate) fn layers(&self) -> usize {
        1 + self.rest.as_ref().map_or(0, |r| r.upper.len())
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
    pub(crate) fn new(stride: usize) -> Links {
        Links {
            stride,
            zero: Vec::new(),
            rows: Vec::new(),
        }
    }

    /// room for `n` more rows
    pub(crate) fn reserve(&mut self, n: usize) {
        self.zero.reserve(n * self.stride);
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

    /// The layer 0 lists of the rows that `map` keeps (`u32::MAX` marks one that leaves), one after the other and renumbered by it, with the
    /// start of each row, and the end of the last, in `off0`. The array of the lists becomes the result, and the lists are gone after it;
    /// the upper layers stay.
    pub(crate) fn take_zero(&mut self, map: &[u32], off0: &mut [u32]) -> Vec<u32> {
        let stride = self.stride;
        let mut long = false;
        let mut links = 0;
        for (node, &r) in self.rows.iter_mut().zip(map) {
            let len = node.get_mut().unwrap_or_else(PoisonError::into_inner).len as usize;
            long |= len > stride;
            if r != u32::MAX {
                links += len;
            }
        }
        // with a list longer than its slots, the lists would not stay behind the rows that they are read from: they go into an array of
        // their own
        let mut own = Vec::with_capacity(if long { links } else { 0 });
        let mut at = 0;
        for (o, &r) in map.iter().enumerate() {
            if r == u32::MAX {
                continue;
            }
            off0[r as usize] = at as u32;
            if long {
                let node = self.read(o as u32);
                own.extend(
                    self.zero(o as u32, &node)
                        .map(|v| map[v as usize])
                        .filter(|&v| v != u32::MAX),
                );
                at = own.len();
                continue;
            }
            let len = self.rows[o]
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner)
                .len as usize;
            // `at` is never past the slot that is read: the rows before this one hold no more links than slots
            for i in o * stride..o * stride + len {
                let v = map[*self.zero[i].get_mut() as usize];
                if v != u32::MAX {
                    *self.zero[at].get_mut() = v;
                    at += 1;
                }
            }
        }
        off0[off0.len() - 1] = at as u32;
        let mut zero = std::mem::take(&mut self.zero);
        if long {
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
        let node = self.rows[row]
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        node.rest.as_ref().map_or(&[][..], |r| &r.upper)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `take_zero` renumbers the lists and drops the rows that leave, with every list in its slots and with one that is longer than them
    #[test]
    fn take_zero_is_the_same_with_and_without_a_list_longer_than_its_slots() {
        for long in [false, true] {
            let mut links = Links::new(3);
            (0..4).for_each(|_| links.push(0));
            let first: &[u32] = if long { &[1, 2, 3, 1, 3] } else { &[1, 2, 3] };
            for (row, list) in [first, &[0, 3], &[0], &[2, 1, 0]].into_iter().enumerate() {
                let mut node = links.write(row as u32);
                links.set(row as u32, &mut node, 0, list);
                let mut got = Vec::new();
                links.extend(row as u32, &node, 0, &mut got);
                assert_eq!(got, list);
            }
            // row 1 leaves
            let map = [0, u32::MAX, 1, 2];
            let mut off0 = [0; 4];
            let edges = links.take_zero(&map, &mut off0);
            let first: &[u32] = if long { &[1, 2, 2] } else { &[1, 2] };
            assert_eq!(edges, [first, &[0], &[1, 0]].concat(), "long {long}");
            let n = first.len() as u32;
            assert_eq!(off0, [0, n, n + 1, n + 3], "long {long}");
        }
    }
}
