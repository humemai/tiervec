//! The owner tag of each id, for the optional filtered search of include/bakeoff.h, and how many live rows each tag has. The driver's ids are
//! small, so the tags are an array that a library's filter reads once per row it looks at; an id of 2^26 and above goes into a map.
use std::collections::HashMap;

const DENSE: u64 = 1 << 26;

#[derive(Default)]
pub struct Tags {
    dense: Vec<u32>,
    sparse: HashMap<u64, u32>,
    rows: HashMap<u32, u64>,
}

impl Tags {
    pub fn get(&self, id: u64) -> u32 {
        if id < DENSE {
            self.dense.get(id as usize).copied().unwrap_or(0)
        } else {
            self.sparse.get(&id).copied().unwrap_or(0)
        }
    }
    /// A row of `tag` became live under `id`.
    pub fn add(&mut self, id: u64, tag: u32) {
        *self.rows.entry(tag).or_default() += 1;
        if id >= DENSE {
            self.sparse.insert(id, tag);
            return;
        }
        let i = id as usize;
        if i >= self.dense.len() {
            if tag == 0 {
                return;
            }
            self.dense.resize(i + 1, 0);
        }
        self.dense[i] = tag;
    }
    /// The row under `id` is gone.
    pub fn remove(&mut self, id: u64) {
        let tag = self.get(id);
        if let Some(n) = self.rows.get_mut(&tag) {
            *n = n.saturating_sub(1);
        }
    }
    /// Live rows of `tag`.
    #[allow(dead_code)] // not every library's filter asks
    pub fn rows(&self, tag: u32) -> u64 {
        self.rows.get(&tag).copied().unwrap_or(0)
    }
}
