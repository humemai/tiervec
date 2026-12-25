//! Real vectors (the Wikipedia Cohere 768-d prefix of tiervec#338), the seeded stream, and the exact answers. Moved from
//! research/723-reuse/diskann3/src/data.rs (tiervec#752) so that the #723 harness and the bake-off driver run the same stream and the same scorer.
use crate::Res;
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;

/// A big-ann style file: u32 n, u32 d, then n*d f32.
pub struct Bin {
    f: File,
    pub d: usize,
    /// the row that `row(0)` reads (`open_from`)
    base: usize,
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
        Ok(Bin { f, d, base: 0 })
    }
    /// The file from row `first` on: `row(i)` reads row `first + i`, so that a run can use rows that no other run has seen.
    pub fn open_from(p: &str, first: usize) -> Res<Bin> {
        let mut b = Bin::open(p)?;
        b.base = first;
        Ok(b)
    }
    pub fn bytes(&self, i: usize) -> Vec<u8> {
        let mut b = vec![0u8; self.d * 4];
        self.f
            .read_exact_at(&mut b, 8 + ((self.base + i) * self.d * 4) as u64)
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
    pub fn is_empty(&self) -> bool {
        self.live.is_empty()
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

pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 8];
    let ((ca, ra), (cb, rb)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    for (x, y) in ca.iter().zip(cb) {
        for i in 0..8 {
            s[i] += x[i] * y[i];
        }
    }
    // the coordinates after the last whole group of eight (a dimension that is not a multiple of eight)
    let tail: f32 = ra.iter().zip(rb).map(|(x, y)| x * y).sum();
    s.iter().sum::<f32>() + tail
}

/// Exact top-K ids by cosine similarity of the first NCK queries over the live set.
pub fn exact(bin: &Bin, qs: &[Vec<f32>], map: &HashMap<u32, usize>, l2: bool) -> Vec<Vec<u32>> {
    let mut ids: Vec<u32> = map.keys().copied().collect();
    ids.sort();
    let d = bin.d;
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

/// The answers of `exact`, computed without holding the live rows in memory: they are read from the file in blocks (so from the page cache,
/// which processes share), and the queries are divided over `threads` threads. The arithmetic per row and the order of the rows are those of
/// `exact`, so the answers are the same.
pub fn exact_streamed(
    bin: &Bin,
    qs: &[Vec<f32>],
    map: &HashMap<u32, usize>,
    l2: bool,
    threads: usize,
) -> Vec<Vec<u32>> {
    const BLOCK: usize = 256;
    let mut rows: Vec<(u32, usize)> = map.iter().map(|(a, b)| (*a, *b)).collect();
    rows.sort();
    let d = bin.d;
    let part = qs.len().div_ceil(threads.max(1)).max(1);
    let scan = |qs: &[Vec<f32>]| -> Vec<Vec<u32>> {
        let qqs: Vec<Vec<f32>> = qs
            .iter()
            .map(|q| {
                let qn = if l2 {
                    1.0
                } else {
                    1.0 / dot(q, q).sqrt().max(1e-20)
                };
                q.iter().map(|x| x * qn).collect()
            })
            .collect();
        let mut tops: Vec<Vec<(f32, u32)>> = vec![Vec::with_capacity(K + 1); qs.len()];
        let mut flat = Vec::with_capacity(BLOCK * d);
        let mut sq = Vec::with_capacity(BLOCK);
        for block in rows.chunks(BLOCK) {
            flat.clear();
            sq.clear();
            for &(_, pi) in block {
                let v = bin.row(pi);
                let inv = if l2 {
                    1.0
                } else {
                    1.0 / dot(&v, &v).sqrt().max(1e-20)
                };
                flat.extend(v.iter().map(|x| x * inv));
                sq.push(dot(&v, &v));
            }
            for (qq, top) in qqs.iter().zip(&mut tops) {
                for (j, row) in flat.chunks_exact(d).enumerate() {
                    let s = if l2 {
                        2.0 * dot(qq, row) - sq[j]
                    } else {
                        dot(qq, row)
                    };
                    if top.len() < K || s > top[K - 1].0 {
                        top.push((s, block[j].0));
                        top.sort_by(|a, b| b.0.total_cmp(&a.0));
                        top.truncate(K);
                    }
                }
            }
        }
        tops.iter()
            .map(|top| top.iter().map(|t| t.1).collect())
            .collect()
    };
    std::thread::scope(|s| {
        let parts: Vec<_> = qs.chunks(part).map(|c| s.spawn(move || scan(c))).collect();
        parts
            .into_iter()
            .flat_map(|h| h.join().expect("a thread of the exact answers"))
            .collect()
    })
}

pub fn read_queries(path: &str, count: usize) -> Res<Vec<Vec<f32>>> {
    let b = Bin::open(path)?;
    Ok((0..count).map(|i| b.row(i)).collect())
}

/// The stream is scored at ten checkpoints, at each tenth of its operations: the count is a positive multiple of ten.
pub fn check_ops(ops: usize) -> Res<()> {
    if ops == 0 || !ops.is_multiple_of(10) {
        return Err(format!(
            "--ops {ops}: the stream has ten checkpoints, ops must be a positive multiple of 10"
        )
        .into());
    }
    Ok(())
}

/// What `write_truth` needs to know about the stream.
#[derive(Clone, Copy)]
pub struct TruthSpec<'a> {
    pub pool: &'a str,
    pub queries: &'a str,
    pub n: usize,
    pub ops: usize,
    pub seed: u64,
    pub mix: &'a str,
    pub l2: bool,
}

/// `gen`: the exact answers at checkpoint 0 (after the load) and after each tenth of the stream, for the first NCK queries, over the first
/// `n` pool rows plus the stream of `seed` and `mix`. Binary: for each of 11 checkpoints, NCK*K u32 ids. `l2` picks the metric.
pub fn write_truth(spec: &TruthSpec, out_path: &str) -> Res<()> {
    check_ops(spec.ops)?;
    let TruthSpec {
        pool,
        queries,
        n,
        ops,
        seed,
        mix,
        l2,
    } = *spec;
    let bin = Bin::open(pool)?;
    let qb = Bin::open(queries)?;
    if qb.d != bin.d {
        return Err(format!(
            "{queries}: dimension {} differs from the pool's {}",
            qb.d, bin.d
        )
        .into());
    }
    let qs = read_queries(queries, 5000)?;
    let mut w = Workload::new(seed, n, 5000, mix);
    let mut out = File::create(out_path)?;
    let mut write = |w: &Workload, c: usize| -> Res<()> {
        let t = std::time::Instant::now();
        let ex = exact(&bin, &qs[..NCK], &w.map, l2);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_counts_the_coordinates_after_the_last_group_of_eight() {
        let a: Vec<f32> = (1..=9).map(|x| x as f32).collect();
        let b = vec![1f32; 9];
        assert_eq!(dot(&a, &b), 45.0); // 1 + ... + 9, the ninth coordinate included
        assert_eq!(dot(&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]), 32.0);
    }

    #[test]
    fn the_streamed_answers_are_those_of_exact() {
        let p = std::env::temp_dir().join(format!("streamed-{}.bin", std::process::id()));
        let (n, d) = (3000u32, 16u32);
        let mut b: Vec<u8> = [n, d].iter().flat_map(|x| x.to_le_bytes()).collect();
        let mut s = 1u64;
        for i in 0..n * d {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
            // every seventh row repeats: equal scores must fall the same way
            let x = if (i / d) % 7 == 0 {
                (i % d) as f32
            } else {
                (s >> 48) as f32 - 3e4
            };
            b.extend_from_slice(&x.to_le_bytes());
        }
        std::fs::write(&p, b).unwrap();
        let bin = Bin::open(p.to_str().unwrap()).unwrap();
        let qs: Vec<Vec<f32>> = (0..23).map(|i| bin.row(i * 7)).collect();
        let map: HashMap<u32, usize> = (0..n)
            .map(|i| (i + 1, (i as usize * 17) % n as usize))
            .collect();
        for l2 in [false, true] {
            let want = exact(&bin, &qs, &map, l2);
            for threads in [1, 3, 64] {
                assert_eq!(
                    exact_streamed(&bin, &qs, &map, l2, threads),
                    want,
                    "l2 {l2}, {threads} threads"
                );
            }
        }
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn ops_must_fit_ten_checkpoints() {
        assert!(check_ops(20_000).is_ok());
        for bad in [0, 9, 11, 19] {
            assert!(check_ops(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_stream_is_the_same_for_the_same_seed() {
        let ops = |seed| {
            let mut w = Workload::new(seed, 50, 5000, "write");
            (0..300)
                .map(|_| format!("{:?}", w.next_op()))
                .collect::<Vec<_>>()
        };
        assert_eq!(ops(1), ops(1));
        assert_ne!(ops(1), ops(2));
    }
}
