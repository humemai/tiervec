//! The list of the newest rows: at most `limit` float32 vectors in one block, searched by an exact scan.
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy)]
pub struct Row {
    pub id: u64,
    pub tag: Option<u32>,
    /// position in the order of writes: the smallest is moved first; a new one for each write of the row
    pub seq: u64,
    /// 1 / length under cosine
    scale: f32,
}

pub struct List {
    dim: usize,
    cosine: bool,
    data: Vec<f32>,
    rows: Vec<Option<Row>>,
    free: Vec<usize>,
    at: HashMap<u64, usize>,
    age: BTreeMap<u64, usize>,
    next: u64,
}

const LANES: usize = 32;

/// Sum of `f(a[i], b[i])`, in fixed lanes so that the compiler vectorizes it.
#[inline]
fn sum(a: &[f32], b: &[f32], f: impl Fn(f32, f32) -> f32) -> f32 {
    let mut lanes = [0.0f32; LANES];
    let ((ac, ar), (bc, br)) = (a.as_chunks::<LANES>(), b.as_chunks::<LANES>());
    let tail: f32 = ar.iter().zip(br).map(|(x, y)| f(*x, *y)).sum();
    for (x, y) in ac.iter().zip(bc) {
        for i in 0..LANES {
            lanes[i] += f(x[i], y[i]);
        }
    }
    lanes.iter().sum::<f32>() + tail
}

fn inverse_length(v: &[f32]) -> f32 {
    let n: f64 = v.iter().map(|x| f64::from(*x) * f64::from(*x)).sum();
    (1.0 / n.sqrt()) as f32
}

impl List {
    pub fn new(dim: usize, cosine: bool, limit: usize) -> Self {
        List {
            dim,
            cosine,
            data: vec![0.0; dim * limit],
            rows: vec![None; limit],
            free: (0..limit).rev().collect(),
            at: HashMap::with_capacity(limit),
            age: BTreeMap::new(),
            next: 0,
        }
    }
    pub fn len(&self) -> usize {
        self.at.len()
    }
    pub fn full(&self) -> bool {
        self.free.is_empty()
    }
    pub fn contains(&self, id: u64) -> bool {
        self.at.contains_key(&id)
    }
    pub fn tag_of(&self, id: u64) -> Option<u32> {
        self.at.get(&id).and_then(|s| self.rows[*s]?.tag)
    }
    fn vector(&self, slot: usize) -> &[f32] {
        &self.data[slot * self.dim..(slot + 1) * self.dim]
    }

    /// Adds the row, or replaces the vector of the row with this id; either way it becomes the newest. The caller makes room first.
    pub fn put(&mut self, id: u64, v: &[f32], tag: Option<u32>) {
        let slot = match self.at.get(&id) {
            Some(&s) => {
                if let Some(old) = self.rows[s] {
                    self.age.remove(&old.seq);
                }
                s
            }
            None => self.free.pop().expect("the list has a free slot"),
        };
        self.data[slot * self.dim..(slot + 1) * self.dim].copy_from_slice(v);
        let scale = if self.cosine { inverse_length(v) } else { 1.0 };
        let seq = self.next;
        self.next += 1;
        self.rows[slot] = Some(Row {
            id,
            tag,
            seq,
            scale,
        });
        self.at.insert(id, slot);
        self.age.insert(seq, slot);
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let Some(slot) = self.at.remove(&id) else {
            return false;
        };
        if let Some(row) = self.rows[slot].take() {
            self.age.remove(&row.seq);
        }
        self.free.push(slot);
        true
    }

    /// The row written longest ago, with a copy of its vector.
    pub fn oldest(&self) -> Option<(Row, Box<[f32]>)> {
        let slot = *self.age.first_key_value()?.1;
        Some((self.rows[slot]?, self.vector(slot).into()))
    }

    /// Every row, oldest first.
    pub fn by_age(&self) -> impl Iterator<Item = (Row, &[f32])> {
        self.age
            .values()
            .filter_map(|&s| Some((self.rows[s]?, self.vector(s))))
    }

    /// The `k` nearest rows (of `tag`, if given), in no order, as (distance, id): squared L2, or 1 - cos.
    pub fn nearest(&self, q: &[f32], k: usize, tag: Option<u32>) -> Vec<(f32, u64)> {
        let q_scale = if self.cosine { inverse_length(q) } else { 1.0 };
        let mut out: Vec<(f32, u64)> = Vec::with_capacity(self.len());
        for (slot, row) in self.rows.iter().enumerate() {
            let Some(row) = row else { continue };
            // a row of bk_add has tag 0 (bakeoff.h)
            if tag.is_some_and(|t| row.tag.unwrap_or(0) != t) {
                continue;
            }
            let v = self.vector(slot);
            let d = if self.cosine {
                // scaled before the product, which cannot overflow then
                1.0 - sum(q, v, |a, b| (a * q_scale) * (b * row.scale))
            } else {
                sum(q, v, |a, b| (a - b) * (a - b))
            };
            out.push((d, row.id));
        }
        if out.len() > k {
            out.select_nth_unstable_by(k - 1, order);
            out.truncate(k);
        }
        out
    }

    /// The ids of every row, sorted.
    pub fn ids(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self.at.keys().copied().collect();
        v.sort_unstable();
        v
    }

    pub fn bytes(&self) -> usize {
        self.data.len() * 4
            + self.rows.len() * std::mem::size_of::<Option<Row>>()
            + self.free.capacity() * 8
            + self.at.capacity() * 17
            + self.age.len() * 16
    }
}

pub fn order(a: &(f32, u64), b: &(f32, u64)) -> std::cmp::Ordering {
    a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))
}
