//! The `aging` workload of tiervec#752: a collection of constant size that is renewed several times, oldest rows first, with new rows that
//! arrive in clusters and drift, plus one burst of deletes. It is a stream of its own: the streams `read` and `write` of `data.rs` are frozen
//! (`tests/frozen_streams.rs`) and nothing here touches them.
//!
//! * `n` rows at the start and `n` live all the time (one more for one operation): an add is followed at once by the delete of the oldest live
//!   row (first in, first out, an expiring memory). 10 percent of the writes are updates of a random live row to a nearby vector.
//! * About 20 percent of the operations are searches, 80 percent writes (an add and its delete are two operations).
//! * Halfway through, the oldest `n/10` rows are deleted back to back (the burst, operations `ops/2 + 1` to `ops/2 + n/10`); the adds that follow
//!   refill the collection to `n` without deletes.
//! * The rows arrive in the order of the derived pool file made by `build_pool`: similar vectors in blocks, the blocks in a drifting order.
//!   The updated vectors are in the same file, after the rows. The stream itself is only ids and pool row numbers, so the driver and the exact
//!   answers read vectors the same way as for the other mixes.
use crate::Res;
use crate::data::{Bin, K, Op, dot, exact};
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;

/// Queries scored at each checkpoint of this workload: queries 0..500 (the other mixes score 100).
pub const SCORED: usize = 500;
/// Of the decisions that are not forced (the delete after an add is forced), 322 in 1000 are searches. An add is two operations (add, delete),
/// an update one, so with 10 percent updates among the writes about 20 percent of all operations are searches.
const SEARCH_PER_MILLE: u64 = 322;
const UPDATE_PERCENT: u64 = 10;
/// The weight of the fresh vector in an update: between these two values, the old vector keeps the rest.
const BLEND_MIN: f32 = 0.10;
const BLEND_SPAN: f32 = 0.20;
/// Rows per cluster of the arrival order: the number of clusters is the number of rows needed divided by this.
pub const ROWS_PER_CLUSTER: usize = 4000;
const MAGIC: u32 = 0x4147_5452; // "AGTR"

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AgingSpec {
    pub n: usize,
    pub ops: usize,
    /// the length of the last wait, in operations, between the burst and its last checkpoint (a minute at the default 300 operations per second)
    pub settle_ops: usize,
    pub seed: u64,
}

impl AgingSpec {
    pub fn burst_len(&self) -> usize {
        self.n / 10
    }
    /// The burst is the operations after this one.
    pub fn burst_at(&self) -> usize {
        self.ops / 2
    }
    pub fn in_burst(&self, i: usize) -> bool {
        i > self.burst_at() && i <= self.burst_at() + self.burst_len()
    }
    pub fn validate(&self) -> Res<()> {
        if self.n < 100 {
            return Err("aging: n must be at least 100".into());
        }
        crate::data::check_ops(self.ops)?;
        let last = self.burst_at() + self.burst_len() + self.settle_ops;
        if self.settle_ops == 0 || last > self.ops {
            return Err(format!(
                "aging: the burst ({} deletes after operation {}) and the {} operations after it must fit in --ops {}",
                self.burst_len(),
                self.burst_at(),
                self.settle_ops,
                self.ops
            )
            .into());
        }
        let ops: Vec<usize> = self.checkpoints().iter().map(|c| c.0).collect();
        if ops.windows(2).any(|p| p[0] == p[1]) {
            return Err(format!("aging: two checkpoints fall on one operation (--settle-ops {} with --ops {}): choose another wait", self.settle_ops, self.ops).into());
        }
        Ok(())
    }
    /// The checkpoints after the first one (which is the load), in stream order: ten at each tenth, one directly after the burst and one
    /// `settle_ops` later.
    pub fn checkpoints(&self) -> Vec<(usize, &'static str)> {
        let mut v: Vec<(usize, &'static str)> =
            (1..=10).map(|t| (self.ops / 10 * t, "tenth")).collect();
        v.push((self.burst_at() + self.burst_len(), "burst"));
        v.push((
            self.burst_at() + self.burst_len() + self.settle_ops,
            "settled",
        ));
        v.sort();
        v
    }
}

/// How an update vector is made: the row's old vector moved towards a fresh pool row. `index` is where the result is stored in the pool file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blend {
    pub index: usize,
    pub old: usize,
    pub fresh: usize,
    pub t: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// rows of the pool file that are rows (initial, added, and the fresh vectors that updates move towards)
    pub ordered: usize,
    /// rows after them: the updated vectors
    pub updates: usize,
}
impl Layout {
    pub fn total(&self) -> usize {
        self.ordered + self.updates
    }
}

pub struct Aging {
    spec: AgingSpec,
    rng: u64,
    i: usize,
    fifo: VecDeque<u32>,
    live: Vec<u32>,
    pos: HashMap<u32, usize>,
    /// the live set: row id to its vector's row in the pool file
    pub map: HashMap<u32, usize>,
    next_id: u32,
    cursor: usize,
    upd_base: usize,
    upd_k: usize,
    sc: usize,
    pending_delete: bool,
    pub blends: Vec<Blend>,
}

impl Aging {
    /// `upd_base` is the first pool row of the updated vectors: `layout(spec).ordered`.
    pub fn new(spec: AgingSpec, upd_base: usize) -> Aging {
        let mut w = Aging {
            spec,
            rng: spec.seed.wrapping_mul(0x9E3779B97F4A7C15) ^ 0xA5A5_5A5A_D1B5_4A32,
            i: 0,
            fifo: VecDeque::new(),
            live: vec![],
            pos: HashMap::new(),
            map: HashMap::new(),
            next_id: 1,
            cursor: 0,
            upd_base,
            upd_k: 0,
            sc: 0,
            pending_delete: false,
            blends: vec![],
        };
        for _ in 0..spec.n {
            let (id, pi) = (w.next_id, w.cursor);
            w.put(id, pi);
            w.next_id += 1;
            w.cursor += 1;
        }
        w
    }
    /// The pool rows the stream of `spec` needs: found by running it once.
    pub fn layout(spec: AgingSpec) -> Layout {
        let mut w = Aging::new(spec, 0);
        for _ in 0..spec.ops {
            w.next_op();
        }
        Layout {
            ordered: w.cursor,
            updates: w.upd_k,
        }
    }
    fn rnd(&mut self) -> u64 {
        self.rng = self.rng.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
    fn put(&mut self, id: u32, pi: usize) {
        self.map.insert(id, pi);
        self.pos.insert(id, self.live.len());
        self.live.push(id);
        self.fifo.push_back(id);
    }
    fn delete_oldest(&mut self) -> Op {
        let id = self.fifo.pop_front().expect("a live row to expire");
        self.map.remove(&id);
        let p = self.pos.remove(&id).unwrap();
        let last = self.live.pop().unwrap();
        if last != id {
            self.live[p] = last;
            self.pos.insert(last, p);
        }
        Op::Delete(id)
    }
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
        self.i += 1;
        if self.spec.in_burst(self.i) {
            self.pending_delete = false;
            return self.delete_oldest();
        }
        if self.pending_delete {
            self.pending_delete = false;
            return self.delete_oldest();
        }
        if self.rnd() % 1000 < SEARCH_PER_MILLE {
            self.sc += 1;
            return Op::Search(SCORED + self.sc % (5000 - SCORED));
        }
        let r = self.rnd() % 100;
        if r < UPDATE_PERCENT && self.live.len() >= 10 {
            let j = (self.rnd() % self.live.len() as u64) as usize;
            let id = self.live[j];
            let fresh = self.cursor;
            self.cursor += 1;
            let t = BLEND_MIN + BLEND_SPAN * ((self.rnd() >> 40) as f32 / (1u64 << 24) as f32);
            let index = self.upd_base + self.upd_k;
            self.upd_k += 1;
            self.blends.push(Blend {
                index,
                old: self.map[&id],
                fresh,
                t,
            });
            self.map.insert(id, index);
            return Op::Update(id, index);
        }
        let (id, pi) = (self.next_id, self.cursor);
        self.next_id += 1;
        self.cursor += 1;
        self.put(id, pi);
        self.pending_delete = self.live.len() > self.spec.n;
        Op::Add(id, pi)
    }
}

/// The least-squares slope of `y` over `x`.
pub fn slope(points: &[(f64, f64)]) -> f64 {
    let n = points.len() as f64;
    if points.len() < 2 {
        return 0.0;
    }
    let (mx, my) = (
        points.iter().map(|p| p.0).sum::<f64>() / n,
        points.iter().map(|p| p.1).sum::<f64>() / n,
    );
    let (sxy, sxx) = points.iter().fold((0.0, 0.0), |a, p| {
        (a.0 + (p.0 - mx) * (p.1 - my), a.1 + (p.0 - mx) * (p.0 - mx))
    });
    if sxx == 0.0 { 0.0 } else { sxy / sxx }
}

fn unit(v: &[f32]) -> Vec<f32> {
    let inv = 1.0 / dot(v, v).sqrt().max(1e-20);
    v.iter().map(|x| x * inv).collect()
}

/// The order in which the first `m` rows of `src` arrive: k-means (cosine) with about `m / rows_per_cluster` clusters, the clusters sorted
/// along the first principal axis of their centres, so that one cluster follows a similar one and the data at the end differs from the start;
/// the rows of a cluster in file order. A permutation of `0..m`.
pub fn drift_order(src: &Bin, m: usize, rows_per_cluster: usize) -> Vec<u32> {
    let d = src.d;
    let k = (m / rows_per_cluster.max(1)).max(2);
    let stride = (m / 20_000).max(1);
    let sample: Vec<Vec<f32>> = (0..m).step_by(stride).map(|i| unit(&src.row(i))).collect();
    let mut cen: Vec<Vec<f32>> = (0..k)
        .map(|c| sample[c * sample.len() / k].clone())
        .collect();
    let nearest = |cen: &[Vec<f32>], v: &[f32]| -> usize {
        let mut best = (f32::MIN, 0);
        for (c, ce) in cen.iter().enumerate() {
            let s = dot(v, ce);
            if s > best.0 {
                best = (s, c);
            }
        }
        best.1
    };
    for _ in 0..6 {
        let mut sum = vec![vec![0f32; d]; k];
        let mut cnt = vec![0usize; k];
        for v in &sample {
            let c = nearest(&cen, v);
            cnt[c] += 1;
            for (a, b) in sum[c].iter_mut().zip(v) {
                *a += b;
            }
        }
        for c in 0..k {
            if cnt[c] > 0 {
                cen[c] = unit(&sum[c]);
            }
        }
    }
    // every row to its nearest centre, on a few threads
    let mut label = vec![0u16; m];
    let threads = std::thread::available_parallelism()
        .map_or(2, |p| p.get())
        .min(4);
    let chunk = m.div_ceil(threads);
    std::thread::scope(|s| {
        for (t, part) in label.chunks_mut(chunk).enumerate() {
            let cen = &cen;
            s.spawn(move || {
                for (j, l) in part.iter_mut().enumerate() {
                    *l = nearest(cen, &unit(&src.row(t * chunk + j))) as u16;
                }
            });
        }
    });
    // the first principal axis of the centres, by power iteration (the same start every time)
    let mean: Vec<f32> = (0..d)
        .map(|j| cen.iter().map(|c| c[j]).sum::<f32>() / k as f32)
        .collect();
    let centred: Vec<Vec<f32>> = cen
        .iter()
        .map(|c| c.iter().zip(&mean).map(|(a, b)| a - b).collect())
        .collect();
    let mut v: Vec<f32> = (0..d).map(|j| 1.0 + (j % 7) as f32).collect();
    for _ in 0..60 {
        let proj: Vec<f32> = centred.iter().map(|c| dot(c, &v)).collect();
        let mut nv = vec![0f32; d];
        for (c, p) in centred.iter().zip(&proj) {
            for (a, b) in nv.iter_mut().zip(c) {
                *a += b * p;
            }
        }
        v = unit(&nv);
    }
    let mut by: Vec<(f32, usize)> = centred
        .iter()
        .enumerate()
        .map(|(c, x)| (dot(x, &v), c))
        .collect();
    by.sort_by(|a, b| a.0.total_cmp(&b.0));
    let rank: Vec<usize> = {
        let mut r = vec![0; k];
        for (p, (_, c)) in by.iter().enumerate() {
            r[*c] = p;
        }
        r
    };
    let mut order: Vec<u32> = (0..m as u32).collect();
    order.sort_by_key(|&i| (rank[label[i as usize] as usize], i));
    order
}

#[derive(Debug)]
pub struct PoolReport {
    pub layout: Layout,
    pub clusters: usize,
    /// mean cosine between an updated vector and the vector it replaces
    pub update_cos_mean: f64,
    pub update_cos_min: f64,
    /// cosine between the mean vector of the first `n` rows (the load) and of the last `n` rows that the stream adds
    pub start_end_centroid_cos: f64,
}

/// Writes the derived pool file of the aging stream: the first `layout.ordered` rows of `src` in drifting cluster order, then the updated
/// vectors (`(1 - t) * old + t * fresh`). The file is a big-ann style file, so the driver maps it like any pool file.
pub fn build_pool(
    src_path: &str,
    out_path: &str,
    spec: AgingSpec,
    rows_per_cluster: usize,
) -> Res<PoolReport> {
    spec.validate()?;
    let src = Bin::open(src_path)?;
    let d = src.d;
    let layout = Aging::layout(spec);
    let src_rows = (std::fs::metadata(src_path)?.len() as usize - 8) / (d * 4);
    if src_rows < layout.ordered {
        return Err(format!(
            "{src_path} holds {src_rows} rows, the stream needs {}",
            layout.ordered
        )
        .into());
    }
    let order = drift_order(&src, layout.ordered, rows_per_cluster);
    let tmp = format!("{out_path}.tmp");
    let out = File::create(&tmp)?;
    {
        let mut w = std::io::BufWriter::with_capacity(1 << 22, &out);
        w.write_all(&(layout.total() as u32).to_le_bytes())?;
        w.write_all(&(d as u32).to_le_bytes())?;
        for &i in &order {
            w.write_all(&src.bytes(i as usize))?;
        }
        w.flush()?;
    }
    let dst = Bin::open(&tmp)?;
    let mut st = Aging::new(spec, layout.ordered);
    for _ in 0..spec.ops {
        st.next_op();
    }
    let at = |i: usize| 8 + (i * d * 4) as u64;
    let (mut cos_sum, mut cos_min) = (0f64, 1f64);
    for b in &st.blends {
        let (old, fresh) = (dst.row(b.old), dst.row(b.fresh));
        let new: Vec<f32> = old
            .iter()
            .zip(&fresh)
            .map(|(o, f)| (1.0 - b.t) * o + b.t * f)
            .collect();
        let c = (dot(&old, &new) / (dot(&old, &old) * dot(&new, &new)).sqrt()) as f64;
        cos_sum += c;
        cos_min = cos_min.min(c);
        let bytes: Vec<u8> = new.iter().flat_map(|x| x.to_le_bytes()).collect();
        out.write_all_at(&bytes, at(b.index))?;
    }
    out.sync_all()?;
    let centroid = |from: usize, to: usize| {
        let mut s = vec![0f32; d];
        for i in (from..to).step_by(((to - from) / 5000).max(1)) {
            for (a, b) in s.iter_mut().zip(dst.row(i)) {
                *a += b;
            }
        }
        unit(&s)
    };
    let rep = PoolReport {
        layout,
        clusters: (layout.ordered / rows_per_cluster.max(1)).max(2),
        update_cos_mean: cos_sum / st.blends.len().max(1) as f64,
        update_cos_min: cos_min,
        start_end_centroid_cos: dot(
            &centroid(0, spec.n),
            &centroid(layout.ordered - spec.n, layout.ordered),
        ) as f64,
    };
    std::fs::rename(&tmp, out_path)?;
    Ok(rep)
}

/// `gen` for the aging stream: a 20-byte header (magic, scored queries, ops, settle ops, n) and then, for the load and for each checkpoint of
/// `spec.checkpoints()` in stream order, `SCORED * K` u32 ids: the exact top ten of queries 0..500 over the live set.
pub fn write_truth_aging(
    pool: &str,
    queries: &str,
    spec: AgingSpec,
    l2: bool,
    out_path: &str,
) -> Res<()> {
    spec.validate()?;
    let bin = Bin::open(pool)?;
    let layout = Aging::layout(spec);
    let rows = (std::fs::metadata(pool)?.len() as usize - 8) / (bin.d * 4);
    if rows != layout.total() {
        return Err(format!("{pool} holds {rows} rows, the aging stream needs {} (made by `aging-pool` for the same --n, --ops, --seed)", layout.total()).into());
    }
    let qs = crate::data::read_queries(queries, 5000)?;
    if qs[0].len() != bin.d {
        return Err("the query file has another dimension than the pool".into());
    }
    let mut w = Aging::new(spec, layout.ordered);
    let mut out = File::create(out_path)?;
    for h in [
        MAGIC,
        SCORED as u32,
        spec.ops as u32,
        spec.settle_ops as u32,
        spec.n as u32,
    ] {
        out.write_all(&h.to_le_bytes())?;
    }
    let mut write = |w: &Aging, name: &str| -> Res<()> {
        let t = std::time::Instant::now();
        for q in exact(&bin, &qs[..SCORED], &w.map, l2) {
            for i in 0..K {
                out.write_all(&q.get(i).copied().unwrap_or(0).to_le_bytes())?;
            }
        }
        eprintln!(
            "checkpoint {name}: live {} exact in {:.1}s",
            w.len(),
            t.elapsed().as_secs_f64()
        );
        Ok(())
    };
    write(&w, "load")?;
    let cks = spec.checkpoints();
    let mut next = 0;
    for i in 1..=spec.ops {
        w.next_op();
        if next < cks.len() && cks[next].0 == i {
            write(&w, &format!("{} at operation {i}", cks[next].1))?;
            next += 1;
        }
    }
    Ok(())
}

/// The truth of `write_truth_aging`: one list per checkpoint (the load first), each `SCORED` lists of ten ids. Returns the `settle_ops` that it
/// was made with. Fails when the header does not match `n` and `ops`.
pub fn read_truth_aging(path: &str, n: usize, ops: usize) -> Res<(usize, Vec<Vec<Vec<u32>>>)> {
    let b = std::fs::read(path)?;
    if b.len() < 20 {
        return Err(format!("{path}: shorter than the header of an aging truth file").into());
    }
    let h: Vec<u32> = b[..20]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    if h[0] != MAGIC || h[1] as usize != SCORED {
        return Err(format!("{path}: not a truth file of the aging stream").into());
    }
    if h[2] as usize != ops || h[4] as usize != n {
        return Err(format!(
            "{path}: made for n={} ops={}, this run has n={n} ops={ops}",
            h[4], h[2]
        )
        .into());
    }
    let settle = h[3] as usize;
    let spec = AgingSpec {
        n,
        ops,
        settle_ops: settle,
        seed: 0,
    };
    spec.validate()?;
    let want = (1 + spec.checkpoints().len()) * SCORED * K * 4;
    if b.len() != 20 + want {
        return Err(format!("{path}: {} bytes of answers, {want} expected", b.len() - 20).into());
    }
    let u: Vec<u32> = b[20..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    Ok((
        settle,
        u.chunks(SCORED * K)
            .map(|c| c.chunks(K).map(|q| q.to_vec()).collect())
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(ops: usize) -> AgingSpec {
        AgingSpec {
            n: 1000,
            ops,
            settle_ops: 500,
            seed: 1,
        }
    }

    #[test]
    fn size_stays_constant_and_the_oldest_row_goes_first() {
        let s = spec(20_000);
        let mut w = Aging::new(s, Aging::layout(s).ordered);
        let (mut last_deleted, mut deletes, mut adds, mut searches, mut updates) =
            (0u32, 0, 0, 0, 0);
        for i in 1..=s.ops {
            match w.next_op() {
                Op::Delete(id) => {
                    assert!(id > last_deleted, "expiry must go in age order");
                    last_deleted = id;
                    deletes += 1;
                }
                Op::Add(..) => adds += 1,
                Op::Update(..) => updates += 1,
                Op::Search(q) => {
                    assert!((SCORED..5000).contains(&q));
                    searches += 1
                }
            }
            if i < s.burst_at() {
                assert!((1000..=1001).contains(&w.len()), "{} live at {i}", w.len());
            }
        }
        let f = |x: usize| x as f64 / s.ops as f64;
        assert!(
            (f(searches) - 0.20).abs() < 0.02,
            "searches {}",
            f(searches)
        );
        assert!(updates > 0 && adds > 0 && deletes > 0);
        let writes = adds + updates + deletes;
        assert!(
            (updates as f64 / (adds + updates) as f64 - 0.10).abs() < 0.03,
            "updates are 10 percent of the writes"
        );
        assert_eq!(searches + writes, s.ops);
    }

    #[test]
    fn burst_deletes_a_tenth_back_to_back_and_the_writes_refill() {
        let s = spec(20_000);
        let mut w = Aging::new(s, 0);
        for i in 1..=s.ops {
            let op = w.next_op();
            if s.in_burst(i) {
                assert!(matches!(op, Op::Delete(_)), "operation {i} of the burst");
            }
            if i == s.burst_at() + s.burst_len() {
                assert!(
                    (899..=901).contains(&w.len()),
                    "{} live after the burst",
                    w.len()
                );
            }
            if i == s.burst_at() + s.burst_len() + s.settle_ops {
                assert!(
                    (999..=1001).contains(&w.len()),
                    "{} live a while after the burst",
                    w.len()
                );
            }
        }
        assert_eq!(s.checkpoints().len(), 12);
        let ops: Vec<usize> = s.checkpoints().iter().map(|c| c.0).collect();
        assert!(
            ops.windows(2).all(|p| p[0] < p[1]),
            "checkpoints are distinct and in order"
        );
    }

    #[test]
    fn the_stream_is_the_same_for_the_same_seed_and_renews_the_collection() {
        let s = spec(30_000);
        let run = |seed| {
            let s = AgingSpec { seed, ..s };
            let mut w = Aging::new(s, Aging::layout(s).ordered);
            (0..s.ops)
                .map(|_| format!("{:?}", w.next_op()))
                .collect::<Vec<_>>()
        };
        assert_eq!(run(1), run(1));
        assert_ne!(run(1), run(2));
        let mut w = Aging::new(s, Aging::layout(s).ordered);
        let mut oldest_left = 0;
        for _ in 0..s.ops {
            w.next_op();
            oldest_left = *w.map.keys().min().unwrap();
        }
        assert!(
            oldest_left > 2 * s.n as u32,
            "after {} operations every row of the load is gone and the stream passed 2 renewals",
            s.ops
        );
    }

    #[test]
    fn an_update_row_is_in_the_updated_region_and_the_layout_adds_up() {
        let s = spec(20_000);
        let l = Aging::layout(s);
        let mut w = Aging::new(s, l.ordered);
        for _ in 0..s.ops {
            match w.next_op() {
                Op::Update(_, pi) => assert!(pi >= l.ordered && pi < l.total()),
                Op::Add(_, pi) => assert!(pi < l.ordered),
                _ => {}
            }
        }
        assert_eq!(w.blends.len(), l.updates);
        assert!(
            w.blends
                .iter()
                .all(|b| (0.1..=0.3).contains(&b.t) && b.fresh < l.ordered && b.old < b.index)
        );
    }

    #[test]
    fn bad_specs_are_refused() {
        assert!(
            AgingSpec {
                settle_ops: 20_000,
                ..spec(20_000)
            }
            .validate()
            .is_err()
        );
        assert!(
            AgingSpec {
                n: 50,
                ..spec(20_000)
            }
            .validate()
            .is_err()
        );
        assert!(spec(20_005).validate().is_err());
        // settle 1900 puts the last checkpoint on the same operation as the sixth tenth
        assert!(
            AgingSpec {
                n: 1000,
                ops: 20_000,
                settle_ops: 1900,
                seed: 1
            }
            .validate()
            .is_err()
        );
        assert!(spec(20_000).validate().is_ok());
    }

    #[test]
    fn slope_of_a_line() {
        let p: Vec<(f64, f64)> = (0..5).map(|i| (i as f64, 1.0 - 0.02 * i as f64)).collect();
        assert!((slope(&p) + 0.02).abs() < 1e-12);
        assert_eq!(slope(&[(1.0, 1.0)]), 0.0);
    }

    /// Two far-apart groups of vectors, mixed in the file: the drift order puts each group in one run.
    #[test]
    fn drift_order_makes_blocks_of_similar_vectors() {
        let dir = std::env::temp_dir().join(format!("aging-drift-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("p.bin");
        let (rows, d) = (4000usize, 16usize);
        let mut f = std::fs::File::create(&p).unwrap();
        f.write_all(&(rows as u32).to_le_bytes()).unwrap();
        f.write_all(&(d as u32).to_le_bytes()).unwrap();
        let mut s = 99u64;
        for i in 0..rows {
            for j in 0..d {
                s = s
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let noise = ((s >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.2;
                let center = if (i * 7 + i / 3) % 2 == 0 {
                    if j < 8 { 1.0 } else { 0.0 }
                } else if j < 8 {
                    0.0
                } else {
                    1.0
                };
                f.write_all(&(center + noise).to_le_bytes()).unwrap();
            }
        }
        drop(f);
        let src = Bin::open(p.to_str().unwrap()).unwrap();
        let order = drift_order(&src, rows, 2000);
        let mut seen = order.clone();
        seen.sort();
        assert_eq!(seen, (0..rows as u32).collect::<Vec<_>>(), "a permutation");
        let side = |i: u32| src.row(i as usize)[0] > 0.5;
        let switches = order
            .windows(2)
            .filter(|w| side(w[0]) != side(w[1]))
            .count();
        assert_eq!(switches, 1, "each group is one run");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn write_bin(path: &std::path::Path, rows: usize, d: usize, seed: u64) {
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(&(rows as u32).to_le_bytes()).unwrap();
        f.write_all(&(d as u32).to_le_bytes()).unwrap();
        let mut s = seed;
        for _ in 0..rows * d {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            f.write_all(&(((s >> 40) as f32 / (1u64 << 24) as f32) - 0.5).to_le_bytes())
                .unwrap();
        }
    }

    /// The derived pool file, the truth file and their readers agree: the file has the rows of the layout, an updated vector is the blend of
    /// the two rows it names, the truth file carries one answer set per checkpoint, and a truth file of another size is refused.
    #[test]
    fn pool_truth_and_reader_round_trip() {
        let dir = std::env::temp_dir().join(format!("aging-round-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, qs, der, tr) = (
            dir.join("s.bin"),
            dir.join("q.bin"),
            dir.join("d.bin"),
            dir.join("t.bin"),
        );
        write_bin(&src, 3000, 12, 5);
        write_bin(&qs, 5000, 12, 6);
        let s = AgingSpec {
            n: 300,
            ops: 3000,
            settle_ops: 300,
            seed: 3,
        };
        let rep = build_pool(src.to_str().unwrap(), der.to_str().unwrap(), s, 100).unwrap();
        assert_eq!(rep.layout, Aging::layout(s));
        let d = Bin::open(der.to_str().unwrap()).unwrap();
        let mut w = Aging::new(s, rep.layout.ordered);
        for _ in 0..s.ops {
            w.next_op();
        }
        let b = w.blends[0];
        let (o, f, got) = (d.row(b.old), d.row(b.fresh), d.row(b.index));
        for j in 0..12 {
            assert!((got[j] - ((1.0 - b.t) * o[j] + b.t * f[j])).abs() < 1e-6);
        }
        assert!(rep.update_cos_mean > 0.5);
        write_truth_aging(
            der.to_str().unwrap(),
            qs.to_str().unwrap(),
            s,
            false,
            tr.to_str().unwrap(),
        )
        .unwrap();
        let (settle, truth) = read_truth_aging(tr.to_str().unwrap(), 300, 3000).unwrap();
        assert_eq!(
            (settle, truth.len(), truth[0].len(), truth[0][0].len()),
            (300, 13, SCORED, K)
        );
        assert!(read_truth_aging(tr.to_str().unwrap(), 301, 3000).is_err());
        assert!(read_truth_aging(tr.to_str().unwrap(), 300, 3010).is_err());
        // a pool file of another stream is refused
        let other = AgingSpec { ops: 2000, ..s };
        assert!(
            write_truth_aging(
                der.to_str().unwrap(),
                qs.to_str().unwrap(),
                other,
                false,
                tr.to_str().unwrap()
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
