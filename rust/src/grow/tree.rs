//! Every row of a grown segment is reached from the entry over layer 0. A list that is pruned or replaced can drop the last way to a row, and
//! rows that only lead to each other stay lost though lists name them, so to count the links to a row does not find them, and a walk over all
//! rows at every growth costs more the larger the graph is. Instead each row names a parent, a row whose list holds it, and the chain of
//! parents ends at the root, the entry. A list that drops a child leaves it lost, and the growth gives each lost row a parent again before it
//! ends. The first growth of a segment that has no tree (built, or read from a file) makes it with one walk. The tree also counts the links
//! to each row, which says when the last link to a row that is taken again is found (`Segment::unlink`).
//!
//! A hidden row has a parent too: searches walk through it, and it can be the only way to its children.

use super::{Decoded, Segment, ranked};
use crate::error::Error;
use crate::graph::{self, Scratch, SearchParams};

const NONE: u32 = u32::MAX;

#[derive(Clone)]
pub(crate) struct Tree {
    /// the row from which each row is reached, `NONE` for a lost one; the root names itself
    parent: Vec<u32>,
    root: u32,
    /// the rows that lost their parent and the new ones; some of them can have one again
    lost: Vec<u32>,
    /// the layer 0 links that lead to each row
    links_in: Vec<u32>,
}

impl Tree {
    /// one walk of layer 0 from the entry
    pub(super) fn walked(seg: &Segment) -> Box<Tree> {
        let n = seg.info.n;
        let root = seg.info.entry_row as u32;
        let mut parent = vec![NONE; n];
        parent[root as usize] = root;
        let mut queue = Vec::with_capacity(n);
        queue.push(root);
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
        let mut links_in = vec![0; n];
        for x in (0..n).flat_map(|r| seg.links0(r)) {
            links_in[*x as usize] += 1;
        }
        Box::new(Tree {
            parent,
            root,
            lost,
            links_in,
        })
    }

    pub(super) fn extend_to(&mut self, end: usize) {
        let n = self.parent.len() as u32;
        // to the row, as the other arrays of a value a row: `resize` alone makes room for twice as many
        self.parent.reserve_exact(end - n as usize);
        self.links_in.reserve_exact(end - n as usize);
        self.parent.resize(end, NONE);
        self.lost.extend(n..end as u32);
        self.links_in.resize(end, 0);
    }

    pub(super) fn links_to(&self, row: u32) -> u32 {
        self.links_in[row as usize]
    }

    /// the list of `r` changes from `old` to `new`
    pub(super) fn relist(&mut self, r: u32, old: &[u32], new: &[u32]) {
        for &x in new {
            self.links_in[x as usize] += 1;
        }
        for &x in old {
            self.links_in[x as usize] -= 1;
            if x != self.root && self.parent[x as usize] == r && !new.contains(&x) {
                self.parent[x as usize] = NONE;
                self.lost.push(x);
            }
        }
    }

    pub(crate) fn held_bytes(&self) -> usize {
        4 * (self.parent.len() + self.lost.len() + self.links_in.len())
    }

    /// what the tree says of `seg` is so: each parent holds its child, every chain ends at the entry, and the links to each row are counted
    #[cfg(all(test, not(any(loom, shuttle))))]
    pub(crate) fn check(&self, seg: &Segment) {
        assert_eq!(self.root as usize, seg.info.entry_row);
        let mut known = vec![0u64; seg.info.n.div_ceil(64)];
        for r in 0..seg.info.n as u32 {
            let p = self.parent[r as usize];
            assert!(r == self.root || seg.links0(p as usize).contains(&r));
            assert!(self.attached(r, &mut known), "row {r}");
        }
        assert_eq!(self.links_in, Tree::walked(seg).links_in);
    }

    /// Whether the chain of `y` ends at the root. A chain that does is noted in `known`, a bit a row, so that a growth steps over each row of
    /// it once: chains grow long as a graph is rewritten. A lost row has no parent, so no such chain passes one. The notes hold while no
    /// attached row loses its parent, which is so while lost rows are attached.
    fn attached(&self, y: u32, known: &mut [u64]) -> bool {
        let noted = |known: &[u64], r: u32| known[r as usize / 64] >> (r % 64) & 1 == 1;
        let mut top = y;
        while top != self.root && !noted(known, top) {
            top = self.parent[top as usize];
            if top == NONE {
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
    pub(super) fn tree(&mut self) -> &mut Tree {
        self.tree.as_mut().expect("a growth keeps a tree")
    }

    /// Makes `row` a child of `x`: its list holds the row already, has room for it, or gives up its farthest row that is no child of `x`, or
    /// with `evict` its farthest row. False when it cannot.
    fn force_child(&mut self, cache: &mut Decoded, x: u32, row: u32, evict: bool) -> bool {
        let max = 2 * self.info.m as usize;
        let mut list = self.links0(x as usize).to_vec();
        if !list.contains(&row) {
            if list.len() < max {
                list.push(row);
            } else {
                let parent = &self.tree().parent;
                let child = |y: u32| parent[y as usize] == x;
                if !evict && list.iter().all(|&y| child(y)) {
                    return false;
                }
                let at = cache.get(self, x);
                let far = ranked(self, cache, &at, &list);
                let parent = &self.tree().parent;
                let y = (far.iter().rev())
                    .find(|&&(_, y)| parent[y as usize] != x)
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

    /// Gives every lost row a parent again, and makes the entry the root. `tick` is asked every 32 rows and ends it with its error.
    pub(super) fn reattach(
        &mut self,
        cache: &mut Decoded,
        hidden: &[u64],
        scratch: &mut Scratch,
        params: &SearchParams<'_>,
        tick: &dyn Fn() -> Result<(), Error>,
    ) -> Result<(), Error> {
        let entry = self.info.entry_row as u32;
        let old = self.tree().root;
        if entry != old {
            // the old root becomes a child of the entry, so every chain that led to it goes on to the entry
            let tree = self.tree();
            tree.root = entry;
            tree.parent[entry as usize] = entry;
            self.force_child(cache, entry, old, true);
        }
        let mut known = vec![0u64; self.info.n.div_ceil(64)];
        let mut seen = 0;
        while let Some(x) = self.tree().lost.pop() {
            seen += 1;
            if seen % 32 == 0 {
                tick()?;
            }
            cache.trim();
            let tree = self.tree.as_ref().expect("a growth keeps a tree");
            if tree.parent[x as usize] != NONE {
                continue;
            }
            let own = self.links0(x as usize);
            // a row that both link: no distance is taken for it
            let near = own
                .iter()
                .copied()
                .find(|&y| self.links0(y as usize).contains(&x) && tree.attached(y, &mut known));
            if let Some(y) = near {
                self.tree().parent[x as usize] = y;
                continue;
            }
            let own: Vec<u32> = (own.iter().copied())
                .filter(|&y| tree.attached(y, &mut known))
                .collect();
            let v = cache.get(self, x);
            let mut from: Vec<u32> = ranked(self, cache, &v, &own)
                .into_iter()
                .map(|(_, y)| y)
                .collect();
            if from.is_empty() {
                let bits = Some(graph::Hidden::Bits(hidden));
                let hits = graph::search(self, &v, params, params.k, bits, scratch);
                let tree = self.tree.as_ref().expect("a growth keeps a tree");
                from.extend(
                    (hits.iter().filter_map(|h| self.row_of(h.id)))
                        .map(|y| y as u32)
                        .filter(|&y| tree.attached(y, &mut known)),
                );
            }
            if (from.into_iter()).any(|y| self.force_child(cache, y, x, false)) {
                continue;
            }
            // every near row is full of children: any row that is attached
            for y in 0..self.info.n as u32 {
                if self.tree().attached(y, &mut known) && self.force_child(cache, y, x, false) {
                    break;
                }
            }
        }
        Ok(())
    }
}
