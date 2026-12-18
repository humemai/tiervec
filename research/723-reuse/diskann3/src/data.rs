//! Real vectors (the Wikipedia Cohere 768-d prefix of tiervec#338), the seeded stream, and the exact answers.
use crate::{Args, Res};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;

/// A big-ann style file: u32 n, u32 d, then n*d f32.
pub struct Bin {
    f: File,
    pub d: usize,
}
impl Bin {
    pub fn open(p: &str) -> Res<Bin> {
        let f = File::open(p)?;
        let mut h = [0u8; 8];
        f.read_exact_at(&mut h, 0)?;
        let d = u32::from_le_bytes(h[4..8].try_into()?) as usize;
        if d == 0 || d > 65_536 {
            return Err(format!("{p}: implausible dimension {d} in the header").into());
        }
        Ok(Bin { f, d })
    }
    pub fn bytes(&self, i: usize) -> Vec<u8> {
        let mut b = vec![0u8; self.d * 4];
        self.f
            .read_exact_at(&mut b, 8 + (i * self.d * 4) as u64)
            .expect("read row");
        b
    }
    pub fn row(&self, i: usize) -> Vec<f32> {
        self.bytes(i)
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect()
    }
}

pub const NCK: usize = 100; // queries scored at each checkpoint: queries 0..100
pub const K: usize = 10;

#[derive(Clone, Copy, Debug)]
pub enum Op {
    Search(usize),
    Add(u32, usize),
    Update(u32, usize),
    Delete(u32),
}

/// The stream of #723, from a seed. `map` is the live set (row id to
/// the index of its vector in the pool file) after the last returned operation.
pub struct Workload {
    rng: u64,
    live: Vec<u32>,
    pos: HashMap<u32, usize>,
    pub map: HashMap<u32, usize>,
    next_id: u32,
    cursor: usize,
    nq: usize,
    sc: usize,
    sp: u64,
}
impl Workload {
    /// `mix`: `read` (4 searches per write, as #632), `write` (1 search per 8 writes), or `even` (50 percent searches).
    pub fn new(seed: u64, n: usize, nq: usize, mix: &str) -> Workload {
        let sp = match mix {
            "read" => 800,
            "write" => 111,
            _ => 500,
        };
        let mut w = Workload {
            rng: seed.wrapping_mul(0x9E3779B97F4A7C15) ^ 0xD1B54A32D192ED03,
            live: vec![],
            pos: HashMap::new(),
            map: HashMap::new(),
            next_id: 1,
            cursor: 0,
            nq,
            sc: 0,
            sp,
        };
        for _ in 0..n {
            let (id, pi) = (w.next_id, w.cursor);
            w.put(id, pi);
            w.next_id += 1;
            w.cursor += 1;
        }
        w
    }
    fn rnd(&mut self) -> u64 {
        self.rng = self.rng.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
    fn put(&mut self, id: u32, pi: usize) {
        if self.map.insert(id, pi).is_none() {
            self.pos.insert(id, self.live.len());
            self.live.push(id);
        }
    }
    fn del(&mut self, id: u32) {
        self.map.remove(&id);
        let p = self.pos.remove(&id).unwrap();
        let last = self.live.pop().unwrap();
        if last != id {
            self.live[p] = last;
            self.pos.insert(last, p);
        }
    }
    /// The initial rows: (id, pool index).
    pub fn initial(&self) -> Vec<(u32, usize)> {
        let mut v: Vec<_> = self.map.iter().map(|(a, b)| (*a, *b)).collect();
        v.sort();
        v
    }
    pub fn len(&self) -> usize {
        self.live.len()
    }
    pub fn next_op(&mut self) -> Op {
        if self.rnd() % 1000 < self.sp {
            self.sc += 1;
            return Op::Search(NCK + self.sc % (self.nq - NCK));
        }
        let r = self.rnd() % 100; // writes: 50 percent add, 30 update, 20 delete
        if r < 50 || self.live.len() < 10 {
            let (id, pi) = (self.next_id, self.cursor);
            self.next_id += 1;
            self.cursor += 1;
            self.put(id, pi);
            return Op::Add(id, pi);
        }
        let j = (self.rnd() % self.live.len() as u64) as usize;
        let id = self.live[j];
        if r < 80 {
            let pi = self.cursor;
            self.cursor += 1;
            self.map.insert(id, pi);
            Op::Update(id, pi)
        } else {
            self.del(id);
            Op::Delete(id)
        }
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 8];
    for (x, y) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        for i in 0..8 {
            s[i] += x[i] * y[i];
        }
    }
    s.iter().sum()
}

/// Exact top-K ids by cosine similarity of the first NCK queries over the live set.
pub fn exact(bin: &Bin, qs: &[Vec<f32>], map: &HashMap<u32, usize>) -> Vec<Vec<u32>> {
    let mut ids: Vec<u32> = map.keys().copied().collect();
    ids.sort();
    let d = bin.d;
    let l2 = crate::arms::is_l2();
    let mut sq: Vec<f32> = Vec::with_capacity(ids.len());
    let mut flat = Vec::with_capacity(ids.len() * d);
    for id in &ids {
        let v = bin.row(map[id]);
        let inv = if l2 {
            1.0
        } else {
            1.0 / dot(&v, &v).sqrt().max(1e-20)
        };
        flat.extend(v.iter().map(|x| x * inv));
        sq.push(dot(&v, &v));
    }
    qs.iter()
        .map(|q| {
            let qn = if l2 {
                1.0
            } else {
                1.0 / dot(q, q).sqrt().max(1e-20)
            };
            let qq: Vec<f32> = q.iter().map(|x| x * qn).collect();
            let mut top: Vec<(f32, u32)> = Vec::with_capacity(K + 1);
            for (j, row) in flat.chunks_exact(d).enumerate() {
                // cosine: dot of unit vectors; L2: 2 q.v - |v|^2, which orders like -(squared distance) for one q
                let s = if l2 {
                    2.0 * dot(&qq, row) - sq[j]
                } else {
                    dot(&qq, row)
                };
                if top.len() < K || s > top[K - 1].0 {
                    top.push((s, ids[j]));
                    top.sort_by(|a, b| b.0.total_cmp(&a.0));
                    top.truncate(K);
                }
            }
            top.iter().map(|t| t.1).collect()
        })
        .collect()
}

pub fn read_queries(path: &str, count: usize) -> Res<Vec<Vec<f32>>> {
    let b = Bin::open(path)?;
    Ok((0..count).map(|i| b.row(i)).collect())
}

/// `gen --pool P --queries Q --n N --ops M --seed S --out F`: the exact answers at checkpoint 0 (after the load) and after each tenth
/// of the stream, for the first NCK queries. Binary: for each of 11 checkpoints, NCK*K u32 ids.
pub fn gen_cmd(a: &Args) -> Res<()> {
    let (n, ops): (usize, usize) = (a.num("n", None), a.num("ops", None));
    let bin = Bin::open(&a.req("pool"))?;
    let qs = read_queries(&a.req("queries"), 5000)?;
    let mut w = Workload::new(a.num("seed", Some(1)), n, 5000, &a.req("mix"));
    let mut out = File::create(a.req("out"))?;
    let mut write = |w: &Workload, c: usize| -> Res<()> {
        let t = std::time::Instant::now();
        let ex = exact(&bin, &qs[..NCK], &w.map);
        for q in &ex {
            for i in 0..K {
                out.write_all(&q.get(i).copied().unwrap_or(0).to_le_bytes())?;
            }
        }
        eprintln!(
            "checkpoint {c}: live {} exact in {:.1}s",
            w.len(),
            t.elapsed().as_secs_f64()
        );
        Ok(())
    };
    write(&w, 0)?;
    for i in 1..=ops {
        w.next_op();
        if i % (ops / 10) == 0 {
            write(&w, i / (ops / 10))?;
        }
    }
    Ok(())
}

pub fn read_truth(path: &str) -> Res<Vec<Vec<Vec<u32>>>> {
    let b = std::fs::read(path)?;
    if b.is_empty() || b.len() % (NCK * K * 4) != 0 {
        return Err(format!(
            "{path}: {} bytes is not a whole number of checkpoints",
            b.len()
        )
        .into());
    }
    let u: Vec<u32> = b
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    Ok(u.chunks(NCK * K)
        .map(|c| c.chunks(K).map(|q| q.to_vec()).collect())
        .collect())
}

/// `metriccheck --pool P --queries Q --n N`: on the first N vectors (not unit length), how far the exact cosine and exact L2 top-10 differ.
pub fn metriccheck_cmd(a: &Args) -> Res<()> {
    let n: usize = a.num("n", Some(3000));
    let bin = Bin::open(&a.req("pool"))?;
    let qs = read_queries(&a.req("queries"), NCK)?;
    let map: HashMap<u32, usize> = (0..n).map(|i| (i as u32 + 1, i)).collect();
    let norms: Vec<f32> = (0..n)
        .map(|i| {
            let v = bin.row(i);
            dot(&v, &v).sqrt()
        })
        .collect();
    let nq: Vec<f32> = qs.iter().map(|q| dot(q, q).sqrt()).collect();
    let cos = exact(&bin, &qs, &map); // the metric is a global: switch it and run again
    crate::arms::L2.store(true, std::sync::atomic::Ordering::Relaxed);
    let l2 = exact(&bin, &qs, &map);
    let (mut same_set, mut overlap, mut same_top1) = (0, 0.0, 0);
    for (c, l) in cos.iter().zip(&l2) {
        if c.iter().all(|x| l.contains(x)) {
            same_set += 1;
        }
        overlap += c.iter().filter(|x| l.contains(x)).count() as f64 / K as f64;
        if c[0] == l[0] {
            same_top1 += 1;
        }
    }
    println!(
        "METRICCHECK n={n} vector norms {:.2}..{:.2}, query norms {:.2}..{:.2}",
        norms.iter().cloned().fold(f32::MAX, f32::min),
        norms.iter().cloned().fold(0.0, f32::max),
        nq.iter().cloned().fold(f32::MAX, f32::min),
        nq.iter().cloned().fold(0.0, f32::max)
    );
    println!(
        "METRICCHECK {} queries: identical top-10 set for {same_set}, same top-1 for {same_top1}, mean overlap of the top-10 {:.3}",
        cos.len(),
        overlap / cos.len() as f64
    );
    Ok(())
}
