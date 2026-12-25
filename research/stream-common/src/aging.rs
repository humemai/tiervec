//! The `aging` workload of tiervec#752: a collection of constant size that is renewed several times, oldest rows first, with new rows that
//! arrive in clusters and drift, plus one burst of deletes. It is a stream of its own: the streams `read` and `write` of `data.rs` are frozen
//! (`tests/frozen_streams.rs`) and nothing here touches them.
//!
//! * `n` rows at the start and `n` live all the time (one more for one operation): an add is followed at once by the delete of the oldest live
//!   row (first in, first out, an expiring memory). 10 percent of the writes are updates of a random live row to a nearby vector.
//! * About 20 percent of the operations are searches, 80 percent writes (an add and its delete are two operations).
//! * Halfway through, the oldest `n/10` rows are deleted back to back (the burst, operations `ops/2 + 1` to `ops/2 + n/10`); the adds that follow
//!   refill the collection to `n` without deletes.
//! * The exact answers of this stream are written by the bake-off driver (research/752-core-bakeoff/src/truth.rs).
//! * Optionally (`reuse_after` > 0) a new row is not a fresh pool row but the vector of a row deleted at least that many operations
//!   earlier, the longest deleted first, under a new id. The operations and their order are the same as without it; only the vectors that new
//!   rows bring differ. While no deleted row is that old, a fresh row is used.
//! * The rows arrive in the order of the derived pool file made by `build_pool`: similar vectors in blocks, the blocks in a drifting order.
//!   The updated vectors are in the same file, after the rows. The stream itself is only ids and pool row numbers, so the driver and the exact
//!   answers read vectors the same way as for the other mixes.
use crate::Res;
use crate::data::{Bin, Op, dot};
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AgingSpec {
    pub n: usize,
    pub ops: usize,
    /// the length of the last wait, in operations, between the burst and its last checkpoint (a minute at the default 300 operations per second)
    pub settle_ops: usize,
    pub seed: u64,
    /// 0: every new row is a fresh pool row. Otherwise the fewest operations between a delete and the return of the deleted row's vector
    pub reuse_after: usize,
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
        if self.reuse_after >= self.ops {
            return Err(format!(
                "aging: --reuse-after {} is not below --ops {}: no row could return",
                self.reuse_after, self.ops
            )
            .into());
        }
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
    /// with `reuse_after`: (operation of the delete, pool row) of the deleted rows that have not returned, oldest first
    gone: VecDeque<(usize, usize)>,
    last_returned: Option<usize>,
    returned_before: Option<usize>,
    /// deleted rows that have returned, and the fewest operations between a delete and the return
    pub returned: usize,
    pub shortest_return: Option<usize>,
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
            // resident from the start: the driver's memory must not grow by it during a measured stream
            gone: {
                let mut q = VecDeque::new();
                let most = if spec.reuse_after == 0 {
                    0
                } else {
                    spec.reuse_after + spec.n / 10
                };
                q.resize(most, (0, 0));
                q.clear();
                q
            },
            last_returned: None,
            returned_before: None,
            returned: 0,
            shortest_return: None,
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
        // blended vectors numbered above every raw row, so that neither is taken for the other
        let mut w = Aging::new(spec, usize::MAX / 2);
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
        let pi = self.map.remove(&id).expect("a live row has a vector");
        if self.spec.reuse_after > 0 {
            self.gone.push_back((self.i, pi));
        }
        let p = self.pos.remove(&id).unwrap();
        let last = self.live.pop().unwrap();
        if last != id {
            self.live[p] = last;
            self.pos.insert(last, p);
        }
        Op::Delete(id)
    }
    /// The longest deleted row, if it was deleted at least `reuse_after` operations ago.
    fn take_returning(&mut self) -> Option<usize> {
        let &(at, pi) = self.gone.front()?;
        let age = self.i - at;
        if age < self.spec.reuse_after {
            return None;
        }
        self.gone.pop_front();
        self.returned += 1;
        self.shortest_return = Some(self.shortest_return.map_or(age, |s| s.min(age)));
        self.returned_before = self.last_returned;
        self.last_returned = Some(pi);
        Some(pi)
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
            // the vector the update moves towards: the next fresh row, or, once rows return, the one that returned last
            let back = match self.last_returned {
                // a row is not moved towards itself
                Some(pi) if pi == self.map[&id] => self.returned_before,
                other => other,
            };
            let fresh = back.unwrap_or_else(|| {
                self.cursor += 1;
                self.cursor - 1
            });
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
        let id = self.next_id;
        self.next_id += 1;
        let pi = self.take_returning().unwrap_or_else(|| {
            self.cursor += 1;
            self.cursor - 1
        });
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
    /// cosine between the mean vector of the first `n` rows (the load) and of the last `n` rows that the stream adds; with reuse, of the last
    /// `n` new rows it takes from the file, which is not what the collection holds at its end
    pub start_end_centroid_cos: f64,
}

/// The rows of the pool file before the updated vectors. Without reuse, the rows the stream takes. With reuse, those the same stream takes
/// without it, or all that the source file holds if that is fewer: then both pool files start with the same rows, and only the updated vectors
/// differ. Fails when the source holds fewer rows than the stream takes.
pub fn pool_ordered(spec: AgingSpec, src_rows: usize) -> Res<usize> {
    let takes = Aging::layout(spec).ordered;
    if src_rows < takes {
        return Err(format!("the source holds {src_rows} rows, the stream needs {takes}").into());
    }
    if spec.reuse_after == 0 {
        return Ok(takes);
    }
    let fresh = Aging::layout(AgingSpec {
        reuse_after: 0,
        ..spec
    });
    Ok(fresh.ordered.min(src_rows))
}

/// Holds a writer to `AGING_WRITE_MB_S` megabytes a second (no limit when unset), for a host where timed runs share the disk: every 64 MiB
/// the file's own data is synced and dropped from the page cache, never the whole host's.
struct Pacer {
    rate: f64,
    t0: std::time::Instant,
    done: u64,
    synced: u64,
}
impl Pacer {
    fn new() -> Res<Pacer> {
        let rate = match std::env::var("AGING_WRITE_MB_S") {
            Ok(v) => match v.parse::<f64>() {
                Ok(mb) if mb > 0.0 => mb * 1e6,
                _ => return Err(format!("AGING_WRITE_MB_S={v}: not a positive number").into()),
            },
            Err(_) => 0.0,
        };
        Ok(Pacer {
            rate,
            t0: std::time::Instant::now(),
            done: 0,
            synced: 0,
        })
    }
    /// Time that passed without writing is not saved up for a burst.
    fn restart(&mut self) {
        (self.t0, self.done, self.synced) = (std::time::Instant::now(), 0, 0);
    }
    /// `true` when the bytes so far should be flushed and handed to [`Pacer::sync`].
    fn wrote(&mut self, n: usize) -> bool {
        self.done += n as u64;
        self.rate > 0.0 && self.done - self.synced >= 64 << 20
    }
    /// `drop`: also from the page cache; not while the file's own rows are still read back.
    fn sync(&mut self, f: &File, drop: bool) -> Res<()> {
        f.sync_data()?;
        if drop {
            drop_cached(f);
        }
        self.synced = self.done;
        let due = self.done as f64 / self.rate - self.t0.elapsed().as_secs_f64();
        std::thread::sleep(std::time::Duration::from_secs_f64(due.max(0.0)));
        Ok(())
    }
}
#[cfg(target_os = "linux")]
fn drop_cached(f: &File) {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn posix_fadvise(fd: i32, offset: i64, len: i64, advice: i32) -> i32;
    }
    /// POSIX_FADV_DONTNEED
    const DONTNEED: i32 = 4;
    // SAFETY: a descriptor that `f` holds open; the call is advice and reads no memory of ours
    unsafe { posix_fadvise(f.as_raw_fd(), 0, 0, DONTNEED) };
}
#[cfg(not(target_os = "linux"))]
fn drop_cached(_: &File) {}

/// Writes the derived pool file of the aging stream: the first `layout.ordered` rows of `src` in drifting cluster order, then the updated
/// vectors (`(1 - t) * old + t * fresh`). The file is a big-ann style file, so the driver maps it like any pool file.
pub fn build_pool(
    src_path: &str,
    out_path: &str,
    spec: AgingSpec,
    rows_per_cluster: usize,
    first_row: usize,
) -> Res<PoolReport> {
    spec.validate()?;
    // before the long work: a bad limit is refused at once
    let mut pace = Pacer::new()?;
    let src = Bin::open_from(src_path, first_row)?;
    let d = src.d;
    let layout = Aging::layout(spec);
    let src_rows = (std::fs::metadata(src_path)?.len() as usize - 8) / (d * 4);
    let ordered = pool_ordered(spec, src_rows.saturating_sub(first_row))
        .map_err(|e| format!("{src_path} from row {first_row} on: {e}"))?;
    let layout = Layout { ordered, ..layout };
    let order = drift_order(&src, layout.ordered, rows_per_cluster);
    let tmp = format!("{out_path}.tmp");
    let out = File::create(&tmp)?;
    {
        let mut w = std::io::BufWriter::with_capacity(1 << 22, &out);
        w.write_all(&(layout.total() as u32).to_le_bytes())?;
        w.write_all(&(d as u32).to_le_bytes())?;
        pace.restart();
        for &i in &order {
            w.write_all(&src.bytes(i as usize))?;
            if pace.wrote(d * 4) {
                w.flush()?;
                pace.sync(&out, true)?;
            }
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
    pace.restart();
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
        if pace.wrote(bytes.len()) {
            pace.sync(&out, false)?;
        }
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
    // with reuse the file holds more ordered rows than the stream takes; the figure is of those it takes
    let end = layout.ordered.min(Aging::layout(spec).ordered);
    let rep = PoolReport {
        layout,
        clusters: (layout.ordered / rows_per_cluster.max(1)).max(2),
        update_cos_mean: cos_sum / st.blends.len().max(1) as f64,
        update_cos_min: cos_min,
        start_end_centroid_cos: dot(&centroid(0, spec.n), &centroid(end - spec.n, end)) as f64,
    };
    std::fs::rename(&tmp, out_path)?;
    Ok(rep)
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
            reuse_after: 0,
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
                reuse_after: 0,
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

    /// The derived pool file has the rows of the layout, an updated vector is the blend of the two rows it names, and a first row moves the
    /// rows of the source that it is made from.
    #[test]
    fn pool_file_holds_the_rows_of_the_layout() {
        let dir = std::env::temp_dir().join(format!("aging-round-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, der) = (dir.join("s.bin"), dir.join("d.bin"));
        write_bin(&src, 3000, 12, 5);
        let s = AgingSpec {
            n: 300,
            ops: 3000,
            settle_ops: 300,
            seed: 3,
            reuse_after: 0,
        };
        let rep = build_pool(src.to_str().unwrap(), der.to_str().unwrap(), s, 100, 0).unwrap();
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
        // from a later row on, the derived file holds other rows of the source and no row before it
        let later = dir.join("later.bin");
        build_pool(src.to_str().unwrap(), later.to_str().unwrap(), s, 100, 2900).unwrap_err();
        let small = AgingSpec {
            ops: 1000,
            settle_ops: 100,
            ..s
        };
        let rep = build_pool(
            src.to_str().unwrap(),
            later.to_str().unwrap(),
            small,
            100,
            1000,
        )
        .unwrap();
        let (l, all) = (
            Bin::open(later.to_str().unwrap()).unwrap(),
            Bin::open(src.to_str().unwrap()).unwrap(),
        );
        let from: std::collections::HashSet<Vec<u8>> = (1000..1000 + rep.layout.ordered)
            .map(|i| all.bytes(i))
            .collect();
        assert!((0..rep.layout.ordered).all(|i| from.contains(&l.bytes(i))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The stream of `s` replayed: each operation without its pool row, the rows that adds bring, and the stream at the end.
    fn replay(s: AgingSpec) -> (Vec<(u8, u64)>, Aging) {
        let mut w = Aging::new(
            s,
            Aging::layout(AgingSpec {
                reuse_after: 0,
                ..s
            })
            .ordered,
        );
        let mut deleted_at = std::collections::HashMap::new();
        let mut ops = vec![];
        for i in 1..=s.ops {
            let before = w.map.clone();
            ops.push(match w.next_op() {
                Op::Search(q) => (0, q as u64),
                Op::Add(id, pi) => {
                    assert!(
                        !before.values().any(|p| *p == pi),
                        "a row came back while it was live"
                    );
                    if let Some(at) = deleted_at.remove(&pi) {
                        assert!(i - at >= s.reuse_after);
                    }
                    (1, id as u64)
                }
                Op::Update(id, _) => (2, id as u64),
                Op::Delete(id) => {
                    deleted_at.insert(before[&id], i);
                    (3, id as u64)
                }
            });
        }
        (ops, w)
    }

    #[test]
    fn reuse_changes_only_the_vectors_that_new_rows_bring() {
        let fresh = spec(20_000);
        let reused = AgingSpec {
            reuse_after: fresh.n,
            ..fresh
        };
        let ((a, wa), (b, wb)) = (replay(fresh), replay(reused));
        assert_eq!(a, b);
        assert_eq!(wa.returned, 0);
        assert!(wb.returned > 0);
        assert!(wb.shortest_return.unwrap() >= reused.reuse_after);
        assert!(Aging::layout(reused).ordered < Aging::layout(fresh).ordered);
        assert_eq!(Aging::layout(reused).updates, Aging::layout(fresh).updates);
        // a returned row saves a fresh one
        assert!(Aging::layout(reused).ordered + wb.returned <= Aging::layout(fresh).ordered);
    }
}
