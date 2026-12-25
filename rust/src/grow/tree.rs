//! Research (`TV_GROW_TREE`, tiervec#752): every row is reached from the entry over layer 0, kept by one parent a row and no pass over all
//! rows. Each row but the root names a row whose list holds it, and the chain of these names ends at the root (the entry). A list that drops
//! a child leaves the child lost, and the growth gives every lost row a parent again before it ends. So the guarantee of a full walk holds
//! at the cost of the lists that changed. The first growth of a segment without a tree walks it once.

use super::{Decoded, Segment, ranked};
use crate::graph::{self, Scratch, SearchParams};

const NONE: u32 = u32::MAX;

#[derive(Clone)]
pub(crate) struct Tree {
    /// the row from which each row is reached; the root names itself
    parent: Vec<u32>,
    root: u32,
    /// the rows whose parent no longer holds them, and the new ones
    lost: Vec<u32>,
}

impl Tree {
    /// one walk of layer 0 from the entry
    pub(super) fn walked(seg: &Segment) -> Box<Tree> {
        let n = seg.info.n;
        let root = seg.info.entry_row as u32;
        let mut parent = vec![NONE; n];
        parent[root as usize] = root;
        let mut queue = vec![root];
        let mut at = 0;
        while at < queue.len() {
            let u = queue[at];
            at += 1;
            for &x in seg.links0(u as usize) {
                if parent[x as usize] == NONE {
                    parent[x as usize] = u;
                    queue.push(x);
                }
            }
        }
        let lost = (0..n as u32)
            .filter(|&r| parent[r as usize] == NONE)
            .collect();
        Box::new(Tree { parent, root, lost })
    }

    pub(super) fn extend_to(&mut self, end: usize) {
        let n = self.parent.len() as u32;
        self.parent.resize(end, NONE);
        self.lost.extend(n..end as u32);
    }

    /// the list of `r` changes from `old` to `new`
    pub(super) fn relist(&mut self, r: u32, old: &[u32], new: &[u32]) {
        for &x in old {
            if x != self.root && self.parent[x as usize] == r && !new.contains(&x) {
                self.parent[x as usize] = NONE;
                self.lost.push(x);
            }
        }
    }

    /// Whether the chain of `y` ends at the root. A chain that does is noted in `known`, a bit a row, so each row of it is stepped over once
    /// in a growth: chains grow long as a graph is rewritten. A lost row has no parent, so no such chain passes one. The notes hold while no
    /// attached row loses its parent, which is the case while lost rows are reattached.
    fn attached(&self, y: u32, known: &mut [u64]) -> bool {
        let noted = |known: &[u64], r: u32| known[r as usize / 64] >> (r % 64) & 1 == 1;
        let mut top = y;
        let mut steps = 0;
        while top != self.root && !noted(known, top) {
            top = self.parent[top as usize];
            steps += 1;
            // a chain without a cycle has at most one step a row
            if top == NONE || steps > self.parent.len() {
                return false;
            }
        }
        let mut r = y;
        while r != top {
            known[r as usize / 64] |= 1 << (r % 64);
            r = self.parent[r as usize];
        }
        true
    }
}

impl Segment {
    fn tree(&mut self) -> &mut Tree {
        self.tree.as_mut().expect("a tree is kept")
    }

    /// Puts `row` into the list of `x`: appended while there is room, else for the farthest row of the list that is no child of `x`. False
    /// when every row of a full list is a child and `evict` is not set.
    fn force_child(&mut self, cache: &mut Decoded, x: u32, row: u32, evict: bool) -> bool {
        let max = 2 * self.info.m as usize;
        let mut list = self.links0(x as usize).to_vec();
        if !list.contains(&row) {
            if list.len() < max {
                list.push(row);
            } else {
                let far = ranked(self, cache, x, &list);
                let tree = self.tree();
                let y = far
                    .iter()
                    .rev()
                    .find(|&&(_, y)| tree.parent[y as usize] != x)
                    .or(far.last().filter(|_| evict));
                let Some(&(_, y)) = y else { return false };
                let j = list.iter().position(|&l| l == y).expect("ranked from it");
                list[j] = row;
            }
            self.set_links0(x, &list);
        }
        self.tree().parent[row as usize] = x;
        true
    }

    /// gives every lost row a parent again, and makes the entry the root
    pub(super) fn reattach(
        &mut self,
        cache: &mut Decoded,
        hidden: &[u64],
        scratch: &mut Scratch,
        params: &SearchParams<'_>,
    ) {
        let entry = self.info.entry_row as u32;
        let old = self.tree().root;
        if entry != old {
            // the entry becomes the root, and the old root its child: every chain that led to the old root goes on to the entry
            let tree = self.tree();
            tree.root = entry;
            tree.parent[entry as usize] = entry;
            self.force_child(cache, entry, old, true);
        }
        let mut known = vec![0u64; self.info.n.div_ceil(64)];
        while let Some(x) = self.tree().lost.pop() {
            cache.trim();
            let tree = self.tree.as_ref().expect("a tree is kept");
            if x == tree.root || tree.parent[x as usize] != NONE {
                continue;
            }
            // a row that both link: no distance is taken for it
            let near =
                self.links0(x as usize).iter().copied().find(|&y| {
                    self.links0(y as usize).contains(&x) && tree.attached(y, &mut known)
                });
            if let Some(y) = near {
                self.tree().parent[x as usize] = y;
                continue;
            }
            let own: Vec<u32> = (self.links0(x as usize).iter().copied())
                .filter(|&y| tree.attached(y, &mut known))
                .collect();
            let mut from: Vec<u32> = ranked(self, cache, x, &own)
                .into_iter()
                .map(|(_, y)| y)
                .collect();
            if from.is_empty() {
                let v = cache.get(self, x);
                let hits = graph::search(
                    self,
                    &v,
                    params,
                    params.k,
                    Some(graph::Hidden::Bits(hidden)),
                    scratch,
                );
                let tree = self.tree.as_ref().expect("a tree is kept");
                from.extend(
                    (hits.iter().filter_map(|h| self.row_of(h.id)))
                        .map(|y| y as u32)
                        .filter(|&y| tree.attached(y, &mut known)),
                );
            }
            if from
                .into_iter()
                .any(|y| self.force_child(cache, y, x, false))
            {
                continue;
            }
            // every near row is full of children: any row that is attached
            for y in 0..self.info.n as u32 {
                if self.tree().attached(y, &mut known) && self.force_child(cache, y, x, false) {
                    break;
                }
            }
        }
    }
}
