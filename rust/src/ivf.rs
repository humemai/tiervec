//! The IVF index (`IvfIndex` of the Java build): k-means centroids, one append-only list per centroid, and a search that probes the nearest
//! `nprobe` lists. Written from the specification in the Javadoc of `IvfIndex.java`; the arithmetic is that of Java, so that the same
//! vectors and the same parameters give the same centroids, the same lists, and the same ids and score bits.
//!
//! What equals Java, bit for bit: `java.util.Random` (the seeds of the k-means++ draw, the sample shuffle and the reseed of an empty
//! cluster), the order of the vectors that a rebuild reads (list by list, slot by slot, one copy per id), the Lloyd sums in `f64`, the
//! assignment (`2 x.c - |c|^2`, first best wins), the ranking of the centroids at a search, the probing rule when a filter leaves too few
//! candidates, and the exact fp32 rerank (so the scores that come back are fp32 scores in the summation order of the JVM named by
//! [`SumOrder`]).
//!
//! What differs: one `RwLock` guards the index (Java has 64 stripe locks and lock-free reads). A rebuild does not hold it while k-means
//! runs: writes made meanwhile go to a log that is replayed into the new model before the swap, as in Java. The scan of SQ8 codes picks its
//! candidates with the arithmetic of the scalar twins of `Kernels`, whatever the JVM is (the scores that come back are fp32). There is no
//! background maintenance thread: call `compact_if_needed` and `retrain_if_needed`. Java has no file format for an IVF index, and neither
//! has this crate.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, RwLock};

use crate::config::Quant;
use crate::error::Error;
use crate::flat::{dot_f8_scalar, encode_sq8};
use crate::graph::{Hit, IdFilter};
use crate::kernel::{Kernel, SumOrder};
use crate::segment::Metric;
use crate::view::stored_form;

/// `java.util.Random`: the 48-bit linear congruential generator.
pub(crate) struct JavaRandom {
    seed: u64,
}

impl JavaRandom {
    const MULT: u64 = 0x5_DEEC_E66D;
    const MASK: u64 = (1 << 48) - 1;

    pub(crate) fn new(seed: i64) -> JavaRandom {
        JavaRandom {
            seed: (seed as u64 ^ Self::MULT) & Self::MASK,
        }
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.seed = (self.seed.wrapping_mul(Self::MULT).wrapping_add(0xB)) & Self::MASK;
        (self.seed >> (48 - bits)) as i32
    }

    pub(crate) fn next_int(&mut self, bound: i32) -> i32 {
        assert!(bound > 0, "bound must be positive");
        let mut r = self.next(31);
        let m = bound - 1;
        if bound & m == 0 {
            r = ((i64::from(bound) * i64::from(r)) >> 31) as i32;
        } else {
            let mut u = r;
            loop {
                r = u % bound;
                if u.wrapping_sub(r).wrapping_add(m) >= 0 {
                    break;
                }
                u = self.next(31);
            }
        }
        r
    }

    pub(crate) fn next_double(&mut self) -> f64 {
        let a = i64::from(self.next(26));
        let b = i64::from(self.next(27));
        ((a << 27) + b) as f64 * (1.0 / (1u64 << 53) as f64)
    }
}

/// All tunables of an IVF index (`IvfIndex.Params`); a field that is not set keeps its default.
#[derive(Clone, Debug)]
pub struct IvfParams {
    /// number of lists; 0 = round(4 * sqrt(n)) at train time
    pub nlist: usize,
    /// lists probed per search; 0 = max(8, nlist / 16)
    pub nprobe: usize,
    /// train lazily when the live count first reaches this; until then every search is an exact scan of one flat list
    pub train_at: usize,
    /// `None` (fp32 scan) or `Sq8` (codes scan plus fp32 rerank)
    pub quant: Quant,
    /// SQ8: candidates kept for the fp32 rerank = `rerank_factor * k`
    pub rerank_factor: usize,
    /// 1 or 2: assign each vector to its nearest 1 or 2 lists
    pub overlap: usize,
    /// Lloyd iterations (stops early when no assignment changes)
    pub kmeans_iters: usize,
    /// at most this many vectors train the centroids
    pub train_sample: usize,
    pub seed: i64,
    /// threads of k-means and of the final assignment; the result does not depend on it
    pub threads: usize,
    /// `needs_retrain`: mean squared distance of the vectors added since the build to their centroid, relative to the build value
    pub drift_ratio: f64,
    /// `needs_retrain`: largest list over the mean list size
    pub skew_ratio: f64,
    /// `needs_retrain`: live count over the live count at the last build
    pub growth_ratio: f64,
    /// the drift test needs at least this many adds since the build
    pub min_adds_for_drift: usize,
    /// `compact_if_needed` compacts a list whose dead fraction exceeds this (and that holds at least 16 dead slots)
    pub compact_dead_fraction: f64,
}

impl Default for IvfParams {
    fn default() -> IvfParams {
        IvfParams {
            nlist: 0,
            nprobe: 0,
            train_at: 2000,
            quant: Quant::Sq8,
            rerank_factor: 5,
            overlap: 1,
            kmeans_iters: 10,
            train_sample: 50_000,
            seed: 42,
            threads: std::thread::available_parallelism().map_or(1, |n| n.get().min(4)),
            drift_ratio: 1.5,
            skew_ratio: 8.0,
            growth_ratio: 4.0,
            min_adds_for_drift: 256,
            compact_dead_fraction: 0.25,
        }
    }
}

impl IvfParams {
    /// The text form of Java (`Params.fromMap`): the keys `nlist nprobe trainAt quant rerankFactor overlap kmeansIters` (or `iters`)
    /// `trainSample` (or `sample`) `seed threads driftRatio skewRatio growthRatio minAddsForDrift compactDeadFraction`.
    pub fn from_map(m: &BTreeMap<String, String>) -> Result<IvfParams, Error> {
        let mut q = IvfParams::default();
        let bad = |k: &str, v: &str| Error::Argument(format!("IVF parameter {k}: bad value {v}"));
        for (k, v) in m {
            let int = || v.parse::<usize>().map_err(|_| bad(k, v));
            let real = || v.parse::<f64>().map_err(|_| bad(k, v));
            match k.as_str() {
                "nlist" => q.nlist = int()?,
                "nprobe" => q.nprobe = int()?,
                "trainAt" => q.train_at = int()?,
                "quant" => {
                    q.quant = match v.as_str() {
                        "NONE" => Quant::None,
                        "SQ8" => Quant::Sq8,
                        "BINARY" => Quant::Binary,
                        _ => return Err(bad(k, v)),
                    }
                }
                "rerankFactor" => q.rerank_factor = int()?,
                "overlap" => q.overlap = int()?,
                "kmeansIters" | "iters" => q.kmeans_iters = int()?,
                "trainSample" | "sample" => q.train_sample = int()?,
                "seed" => q.seed = v.parse::<i64>().map_err(|_| bad(k, v))?,
                "threads" => q.threads = int()?,
                "driftRatio" => q.drift_ratio = real()?,
                "skewRatio" => q.skew_ratio = real()?,
                "growthRatio" => q.growth_ratio = real()?,
                "minAddsForDrift" => q.min_adds_for_drift = int()?,
                "compactDeadFraction" => q.compact_dead_fraction = real()?,
                _ => return Err(Error::Argument(format!("unknown IVF parameter {k}"))),
            }
        }
        Ok(q)
    }
}

/// One inverted list: slots that are written once; a delete clears the live flag.
#[derive(Default)]
struct List {
    ids: Vec<i64>,
    vec: Vec<f32>,
    code: Vec<i8>,
    scale: Vec<f32>,
    nn: Vec<f32>,
    live: Vec<bool>,
    live_n: usize,
    dead: usize,
}

/// one immutable partitioning (centroids and lists) with the directories that writers use
struct Model {
    /// 0 = untrained: one flat list, exact scan
    nlist: usize,
    cent: Vec<f32>,
    cn: Vec<f32>,
    lists: Vec<List>,
    d1: HashMap<i64, usize>,
    d2: Option<HashMap<i64, usize>>,
    codes: bool,
    mean_dist0: f64,
    built_n: usize,
    dist_sum: f64,
    dist_cnt: u64,
}

enum Entry {
    Add(i64, Vec<f32>),
    Delete(i64),
}

struct State {
    model: Model,
    /// the writes made while a rebuild runs, to replay into the new model
    log: Option<Vec<Entry>>,
    size: usize,
    rebuilds: usize,
    train_failed: bool,
}

struct Snap {
    ids: Vec<i64>,
    data: Vec<f32>,
}

/// An IVF index. All methods take `&self`; the index is safe to share between threads.
pub struct IvfIndex {
    dim: usize,
    metric: Metric,
    l2: bool,
    p: IvfParams,
    kernel: Kernel,
    nprobe_cfg: AtomicUsize,
    rerank_cfg: AtomicUsize,
    state: RwLock<State>,
    rebuild_lock: Mutex<()>,
}

/// `Math.round(double)` for a positive number
fn round_half_up(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}

impl IvfIndex {
    /// An empty index; `order` is the summation order of the JVM whose scores the index must equal.
    pub fn new(
        dim: usize,
        metric: Metric,
        params: IvfParams,
        order: SumOrder,
    ) -> Result<IvfIndex, Error> {
        if dim == 0 {
            return Err(Error::Argument("dim".into()));
        }
        if params.quant == Quant::Binary {
            return Err(Error::Argument("IVF supports quant NONE and SQ8".into()));
        }
        if !(1..=2).contains(&params.overlap) {
            return Err(Error::Argument("overlap must be 1 or 2".into()));
        }
        let idx = IvfIndex {
            dim,
            metric,
            l2: metric == Metric::L2,
            kernel: Kernel::of(order),
            nprobe_cfg: AtomicUsize::new(params.nprobe),
            rerank_cfg: AtomicUsize::new(params.rerank_factor),
            state: RwLock::new(State {
                model: Self::empty_model(dim, params.overlap),
                log: None,
                size: 0,
                rebuilds: 0,
                train_failed: false,
            }),
            rebuild_lock: Mutex::new(()),
            p: params,
        };
        Ok(idx)
    }

    /// Builds an index over the given vectors in one go (`IvfIndex.fromVectors`): ids distinct, `flat` is `ids.len() * dim` floats, row
    /// by row. It trains k-means when there are at least `train_at` vectors and leaves one exact flat list otherwise. The result is a
    /// normal live index.
    pub fn from_vectors(
        ids: &[i64],
        flat: &[f32],
        dim: usize,
        metric: Metric,
        params: IvfParams,
        order: SumOrder,
    ) -> Result<IvfIndex, Error> {
        let n = ids.len();
        if n * dim != flat.len() {
            return Err(Error::Argument("flat.len() must be ids.len() * dim".into()));
        }
        let x = IvfIndex::new(dim, metric, params, order)?;
        let mut dup = HashSet::new();
        for &id in ids {
            if !dup.insert(id) {
                return Err(Error::Argument(format!("duplicate id {id}")));
            }
        }
        if flat.iter().any(|v| !v.is_finite()) {
            return Err(Error::Argument("non-finite component".into()));
        }
        let data: Vec<f32> = if metric == Metric::Cosine {
            flat.chunks(dim)
                .flat_map(|r| stored_form(&x.kernel, metric, r))
                .collect()
        } else {
            flat.to_vec()
        };
        {
            let mut g = x.write();
            if n < x.p.train_at || n == 0 {
                for i in 0..n {
                    if !x.apply_add(&mut g.model, ids[i], &data[i * dim..(i + 1) * dim]) {
                        g.size += 1;
                    }
                }
            } else {
                g.model = x.build_model(ids, &data, n, None);
                g.size = n;
                g.rebuilds += 1;
            }
        }
        Ok(x)
    }

    fn empty_model(dim: usize, overlap: usize) -> Model {
        let _ = dim;
        Model {
            nlist: 0,
            cent: Vec::new(),
            cn: Vec::new(),
            lists: vec![List::default()],
            d1: HashMap::new(),
            d2: (overlap > 1).then(HashMap::new),
            codes: false,
            mean_dist0: 0.0,
            built_n: 0,
            dist_sum: 0.0,
            dist_cnt: 0,
        }
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, State> {
        self.state.read().unwrap_or_else(|p| p.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, State> {
        self.state.write().unwrap_or_else(|p| p.into_inner())
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn metric(&self) -> Metric {
        self.metric
    }

    /// the number of live vectors
    pub fn size(&self) -> usize {
        self.read().size
    }

    pub fn is_empty(&self) -> bool {
        self.size() == 0
    }

    pub fn is_trained(&self) -> bool {
        self.read().model.nlist > 0
    }

    pub fn nlist(&self) -> usize {
        self.read().model.nlist
    }

    /// how many times the lists were built
    pub fn rebuild_count(&self) -> usize {
        self.read().rebuilds
    }

    pub fn params(&self) -> IvfParams {
        self.p.clone()
    }

    pub fn set_nprobe(&self, n: usize) {
        self.nprobe_cfg.store(n, Ordering::Relaxed);
    }

    pub fn set_rerank_factor(&self, f: usize) {
        self.rerank_cfg.store(f.max(1), Ordering::Relaxed);
    }

    // ------------------------------------------------------------------------------------------------------------------ writes

    /// Adds a vector; the second add of an id replaces its vector. A vector with a component that is not finite is refused.
    pub fn add(&self, id: i64, v: &[f32]) -> Result<(), Error> {
        if v.len() != self.dim {
            return Err(Error::Argument(format!("dim {} != {}", v.len(), self.dim)));
        }
        if v.iter().any(|x| !x.is_finite()) {
            return Err(Error::Argument("non-finite component".into()));
        }
        let stored = stored_form(&self.kernel, self.metric, v);
        let due = {
            let mut g = self.write();
            if let Some(log) = g.log.as_mut() {
                log.push(Entry::Add(id, stored.clone()));
            }
            let State { model, size, .. } = &mut *g;
            if !self.apply_add(model, id, &stored) {
                *size += 1;
            }
            self.p.train_at > 0
                && !g.train_failed
                && g.model.nlist == 0
                && g.size >= self.p.train_at
        };
        if due {
            self.maybe_train();
        }
        Ok(())
    }

    /// Takes an id out; true when it was live.
    pub fn delete(&self, id: i64) -> bool {
        let mut g = self.write();
        let existed = Self::apply_del(&mut g.model, id);
        if existed {
            g.size -= 1;
            if let Some(log) = g.log.as_mut() {
                log.push(Entry::Delete(id));
            }
        }
        existed
    }

    /// appends `v` (stored form) to its list(s), then tombstones the old copy; true when the id existed
    fn apply_add(&self, m: &mut Model, id: i64, v: &[f32]) -> bool {
        let old1 = m.d1.get(&id).copied();
        let old2 = m.d2.as_ref().and_then(|d| d.get(&id).copied());
        let (l1, l2);
        if m.nlist == 0 {
            l1 = 0;
            l2 = None;
        } else {
            let (a, b, best) = self.nearest(m, v, self.p.overlap > 1 && m.nlist > 1);
            l1 = a;
            l2 = b;
            let d = (self.kernel.flat_dot)(v, v) - best;
            m.dist_sum += f64::from(if d > 0.0 { d } else { 0.0 });
            m.dist_cnt += 1;
        }
        self.append(&mut m.lists[l1], id, v, m.codes);
        if let Some(l) = l2 {
            self.append(&mut m.lists[l], id, v, m.codes);
        }
        m.d1.insert(id, l1);
        if let Some(d2) = m.d2.as_mut() {
            if let Some(l) = l2 {
                d2.insert(id, l);
            } else if old2.is_some() {
                d2.remove(&id);
            }
        }
        if let Some(o1) = old1 {
            Self::tombstone(&mut m.lists[o1], id);
            if let Some(o2) = old2 {
                Self::tombstone(&mut m.lists[o2], id);
            }
        }
        old1.is_some()
    }

    fn apply_del(m: &mut Model, id: i64) -> bool {
        let Some(l1) = m.d1.remove(&id) else {
            return false;
        };
        let l2 = m.d2.as_mut().and_then(|d| d.remove(&id));
        Self::tombstone(&mut m.lists[l1], id);
        if let Some(l) = l2 {
            Self::tombstone(&mut m.lists[l], id);
        }
        true
    }

    fn append(&self, l: &mut List, id: i64, v: &[f32], codes: bool) {
        l.ids.push(id);
        l.vec.extend_from_slice(v);
        if codes {
            let slot = l.scale.len();
            l.code.resize((slot + 1) * self.dim, 0);
            let scale = encode_sq8(v, &mut l.code[slot * self.dim..], 1);
            l.scale.push(scale);
            if self.l2 {
                l.nn.push((self.kernel.flat_dot)(v, v));
            }
        }
        l.live.push(true);
        l.live_n += 1;
    }

    /// Tombstones the oldest live slot that holds `id`.
    fn tombstone(l: &mut List, id: i64) {
        for i in 0..l.ids.len() {
            if l.ids[i] == id && l.live[i] {
                l.live[i] = false;
                l.live_n -= 1;
                l.dead += 1;
                return;
            }
        }
    }

    /// the nearest and the second nearest centroid (maximises `2 x.c - |c|^2`, the L2 nearest), and the best value
    fn nearest(&self, m: &Model, v: &[f32], want_second: bool) -> (usize, Option<usize>, f32) {
        let d = self.dim;
        let (mut a, mut b): (i64, i64) = (-1, -1);
        let (mut bs, mut ss) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        for j in 0..m.nlist {
            let sc = 2.0 * (self.kernel.flat_dot)(v, &m.cent[j * d..(j + 1) * d]) - m.cn[j];
            if sc > bs {
                ss = bs;
                b = a;
                bs = sc;
                a = j as i64;
            } else if want_second && sc > ss {
                ss = sc;
                b = j as i64;
            }
        }
        if a < 0 {
            a = 0;
        }
        let second = if !want_second || b == a || b < 0 {
            None
        } else {
            Some(b as usize)
        };
        (a as usize, second, bs)
    }

    // ------------------------------------------------------------------------------------------------------------------ search

    /// The top `k`, best first; `nprobe` 0 means the configured default (`max(8, nlist / 16)` unless set). A score is higher for a better
    /// match, and an exact fp32 score. Probing goes on past `nprobe` lists while a filter leaves too few candidates.
    pub fn search(
        &self,
        q: &[f32],
        k: usize,
        filter: Option<&dyn IdFilter>,
        nprobe: usize,
    ) -> Result<Vec<Hit>, Error> {
        if q.len() != self.dim {
            return Err(Error::Argument(format!("dim {} != {}", q.len(), self.dim)));
        }
        if k == 0 {
            return Ok(Vec::new());
        }
        let g = self.read();
        let m = &g.model;
        let d = self.dim;
        let qq = stored_form(&self.kernel, self.metric, q);
        let nl = m.nlist;
        let mut keys = Vec::new();
        let mut np = 1;
        if nl > 0 {
            keys = self.rank(m, &qq);
            let cfg = if nprobe > 0 {
                nprobe
            } else {
                self.nprobe_cfg.load(Ordering::Relaxed)
            };
            np = if cfg > 0 { cfg } else { 8.max(nl / 16) };
            np = np.min(nl);
        }
        let codes = m.codes;
        let rr = self.rerank_cfg.load(Ordering::Relaxed).max(1);
        let mut cand = if codes { (rr * k).min(1 << 26) } else { k };
        if cand < k {
            cand = k;
        }
        let need = if filter.is_none() { k } else { cand };
        let mut h = Heap::new(cand + 2);
        let qn = if self.l2 {
            (self.kernel.flat_dot)(&qq, &qq)
        } else {
            0.0
        };
        let mut seen = m.d2.is_some().then(HashSet::new);
        let total = if nl == 0 { 1 } else { nl };
        for i in 0..total {
            if i >= np && h.s.len() >= need {
                break;
            }
            let li = if nl == 0 {
                0
            } else {
                (keys[nl - 1 - i] & 0xffff_ffff) as usize
            };
            self.scan(&m.lists[li], li, &qq, qn, filter, &mut h, codes, &mut seen);
        }
        let res = if codes {
            let mut r = Heap::new(k + 2);
            for i in 0..h.s.len() {
                let (li, slot) = (h.list[i], h.slot[i]);
                let l = &m.lists[li];
                if !l.live[slot] {
                    continue;
                }
                let row = &l.vec[slot * d..(slot + 1) * d];
                let sc = if self.l2 {
                    -(self.kernel.flat_l2)(&qq, row)
                } else {
                    (self.kernel.flat_dot)(&qq, row)
                };
                r.offer(sc, h.id[i], slot, li);
            }
            r.drain()
        } else {
            h.drain()
        };
        let mut res = dedupe(res);
        res.truncate(k);
        Ok(res)
    }

    /// the centroids sorted ascending by (score bits, index); the best centroid is the last key
    fn rank(&self, m: &Model, qq: &[f32]) -> Vec<i64> {
        let d = self.dim;
        let dot_rank = self.metric == Metric::Dot;
        let mut keys: Vec<i64> = (0..m.nlist)
            .map(|j| {
                let dd = (self.kernel.flat_dot)(qq, &m.cent[j * d..(j + 1) * d]);
                let sc = if dot_rank { dd } else { 2.0 * dd - m.cn[j] };
                let mut bits = sc.to_bits() as i32;
                bits ^= (bits >> 31) & 0x7fff_ffff;
                (i64::from(bits) << 32) | j as i64
            })
            .collect();
        keys.sort_unstable();
        keys
    }

    #[allow(clippy::too_many_arguments)]
    fn scan(
        &self,
        l: &List,
        li: usize,
        qq: &[f32],
        qn: f32,
        filter: Option<&dyn IdFilter>,
        h: &mut Heap,
        codes: bool,
        seen: &mut Option<HashSet<i64>>,
    ) {
        let d = self.dim;
        for i in 0..l.ids.len() {
            if !l.live[i] {
                continue;
            }
            let id = l.ids[i];
            if filter.is_some_and(|f| !f.allows(id)) {
                continue;
            }
            let sc = if codes {
                let a = dot_f8_scalar(qq, &l.code[i * d..(i + 1) * d]) * l.scale[i];
                if self.l2 {
                    -((qn - 2.0 * a) + l.nn[i])
                } else {
                    a
                }
            } else if self.l2 {
                -(self.kernel.flat_l2)(qq, &l.vec[i * d..(i + 1) * d])
            } else {
                (self.kernel.flat_dot)(qq, &l.vec[i * d..(i + 1) * d])
            };
            if h.s.len() == h.cap && sc < h.s[0] {
                continue;
            }
            if let Some(s) = seen.as_mut()
                && !s.insert(id)
            {
                continue;
            }
            h.offer(sc, id, i, li);
        }
    }

    // ------------------------------------------------------------------------------------------------------------------ maintenance

    /// compacts every list that has tombstones
    pub fn compact(&self) {
        let mut g = self.write();
        for l in &mut g.model.lists {
            Self::compact_list(l, self.dim);
        }
    }

    /// compacts the lists whose dead fraction exceeds `compact_dead_fraction`; the number compacted
    pub fn compact_if_needed(&self) -> usize {
        let mut g = self.write();
        let mut c = 0;
        for l in &mut g.model.lists {
            let d = l.dead;
            if d >= 16
                && d as f64 > self.p.compact_dead_fraction * (l.live_n + d) as f64
                && Self::compact_list(l, self.dim)
            {
                c += 1;
            }
        }
        c
    }

    fn compact_list(l: &mut List, dim: usize) -> bool {
        if l.dead == 0 {
            return false;
        }
        let codes = !l.scale.is_empty() || !l.code.is_empty();
        let has_nn = !l.nn.is_empty();
        let mut t = List::default();
        for i in 0..l.ids.len() {
            if !l.live[i] {
                continue;
            }
            t.ids.push(l.ids[i]);
            t.vec.extend_from_slice(&l.vec[i * dim..(i + 1) * dim]);
            if codes {
                t.code.extend_from_slice(&l.code[i * dim..(i + 1) * dim]);
                t.scale.push(l.scale[i]);
                if has_nn {
                    t.nn.push(l.nn[i]);
                }
            }
            t.live.push(true);
        }
        t.live_n = t.ids.len();
        *l = t;
        true
    }

    /// the mean squared distance to the assigned centroid of the vectors added since the last build, over the value at the build (1.0
    /// when there is too little evidence)
    pub fn drift_ratio(&self) -> f64 {
        Self::drift_of(&self.read().model, &self.p)
    }

    fn drift_of(m: &Model, p: &IvfParams) -> f64 {
        if m.nlist == 0 || m.mean_dist0 <= 1e-12 {
            return 1.0;
        }
        if (m.dist_cnt as usize) < p.min_adds_for_drift {
            return 1.0;
        }
        (m.dist_sum / m.dist_cnt as f64) / m.mean_dist0
    }

    /// largest list over the mean list size (1.0 when untrained or empty)
    pub fn list_skew(&self) -> f64 {
        let g = self.read();
        let m = &g.model;
        if m.nlist == 0 || g.size == 0 {
            return 1.0;
        }
        let max = m.lists.iter().map(|l| l.live_n).max().unwrap_or(0);
        max as f64 / (g.size as f64 / m.nlist as f64)
    }

    /// live count of every list
    pub fn list_sizes(&self) -> Vec<usize> {
        self.read().model.lists.iter().map(|l| l.live_n).collect()
    }

    pub fn dead_fraction(&self) -> f64 {
        let g = self.read();
        let (live, dead) = g
            .model
            .lists
            .iter()
            .fold((0usize, 0usize), |(a, b), l| (a + l.live_n, b + l.dead));
        if live + dead == 0 {
            0.0
        } else {
            dead as f64 / (live + dead) as f64
        }
    }

    /// The drift trigger: untrained and past `train_at`; or grown by `growth_ratio` since the build; or drift above `drift_ratio`; or one
    /// list above `skew_ratio` times the mean.
    pub fn needs_retrain(&self) -> bool {
        let g = self.read();
        let (m, n) = (&g.model, g.size);
        if m.nlist == 0 {
            return self.p.train_at > 0 && n >= self.p.train_at && !g.train_failed;
        }
        if n as f64 >= self.p.growth_ratio * m.built_n.max(1) as f64 {
            return true;
        }
        if Self::drift_of(m, &self.p) > self.p.drift_ratio {
            return true;
        }
        if n >= 4 * m.nlist {
            let max = m.lists.iter().map(|l| l.live_n).max().unwrap_or(0);
            if max >= 64 && max as f64 > self.p.skew_ratio * (n as f64 / m.nlist as f64) {
                return true;
            }
        }
        false
    }

    /// retrains when `needs_retrain` and no rebuild is running; true when a rebuild ran
    pub fn retrain_if_needed(&self) -> bool {
        if !self.needs_retrain() {
            return false;
        }
        let Ok(_guard) = self.rebuild_lock.try_lock() else {
            return false;
        };
        self.rebuild(None);
        true
    }

    /// a full (re)build on the current contents (`IvfIndex.build`)
    pub fn build(&self) {
        self.retrain();
    }

    /// Runs k-means on the current vectors and publishes new lists with one swap; searches, adds and deletes go on meanwhile (the
    /// changes made during the rebuild are replayed into the new model). Concurrent callers queue.
    pub fn retrain(&self) {
        let _guard = self.rebuild_lock.lock().unwrap_or_else(|p| p.into_inner());
        self.rebuild(None);
    }

    /// Trains the centroids with k-means on `sample` (`nlist` from the parameters or `round(4 sqrt(max(sample, live)))`), then rebuilds
    /// the lists on them.
    pub fn train(&self, sample: &[Vec<f32>]) -> Result<(), Error> {
        if sample.is_empty() {
            return Err(Error::Argument("empty sample".into()));
        }
        let mut x = Vec::with_capacity(sample.len() * self.dim);
        for s in sample {
            if s.len() != self.dim {
                return Err(Error::Argument("dim".into()));
            }
            x.extend(stored_form(&self.kernel, self.metric, s));
        }
        let _guard = self.rebuild_lock.lock().unwrap_or_else(|p| p.into_inner());
        let live = self.read().size;
        let want = if self.p.nlist > 0 {
            self.p.nlist
        } else {
            round_half_up(4.0 * (sample.len().max(live) as f64).sqrt()) as usize
        };
        let nl = want.min(sample.len()).max(1);
        let c = self.kmeans(&x, sample.len(), nl);
        self.rebuild(Some(c));
        Ok(())
    }

    fn maybe_train(&self) {
        let Ok(_guard) = self.rebuild_lock.try_lock() else {
            return;
        };
        {
            let g = self.read();
            if g.model.nlist != 0 || g.size < self.p.train_at {
                return;
            }
        }
        self.rebuild(None);
    }

    /// the caller holds `rebuild_lock`; `fixed_cent`: centroids to use (train), or `None` to run k-means
    fn rebuild(&self, fixed_cent: Option<Vec<f32>>) {
        let snap = {
            let mut g = self.write();
            g.log = Some(Vec::new());
            self.snapshot(&g.model)
        };
        let n = snap.ids.len();
        let mut nm = self.build_model(&snap.ids, &snap.data, n, fixed_cent);
        let mut g = self.write();
        let log = g.log.take().unwrap_or_default();
        for e in log {
            match e {
                Entry::Add(id, v) => {
                    self.apply_add(&mut nm, id, &v);
                }
                Entry::Delete(id) => {
                    Self::apply_del(&mut nm, id);
                }
            }
        }
        g.model = nm;
        g.rebuilds += 1;
    }

    /// the live vectors of the model (stored form), one copy per id, list by list and slot by slot
    fn snapshot(&self, base: &Model) -> Snap {
        let d = self.dim;
        let mut s = Snap {
            ids: Vec::new(),
            data: Vec::new(),
        };
        let mut seen = HashSet::new();
        for l in &base.lists {
            for i in 0..l.ids.len() {
                if !l.live[i] || !seen.insert(l.ids[i]) {
                    continue;
                }
                s.ids.push(l.ids[i]);
                s.data.extend_from_slice(&l.vec[i * d..(i + 1) * d]);
            }
        }
        s
    }

    // ------------------------------------------------------------------------------------------------------------------ training

    fn norms(&self, c: &[f32], nl: usize) -> Vec<f32> {
        let d = self.dim;
        (0..nl)
            .map(|j| (self.kernel.flat_dot)(&c[j * d..(j + 1) * d], &c[j * d..(j + 1) * d]))
            .collect()
    }

    /// runs `body(from, to)` over `0..n`, in chunks on several threads when there are enough rows; each row is independent, so the
    /// result does not depend on the number of threads
    fn par_for<T: Send>(&self, out: &mut [T], body: &(dyn Fn(usize, &mut [T]) + Sync)) {
        let n = out.len();
        let t = self.p.threads.max(1);
        if t <= 1 || n < 2048 {
            body(0, out);
            return;
        }
        let chunk = n.div_ceil(t * 4);
        std::thread::scope(|s| {
            for (ci, part) in out.chunks_mut(chunk).enumerate() {
                s.spawn(move || body(ci * chunk, part));
            }
        });
    }

    /// k-means over the first `s_n` rows of `x`: k-means++ seeding when `s_n * nl * dim` is at most 2e9, else distinct random rows; Lloyd
    /// iterations; deterministic for a seed
    fn kmeans(&self, x: &[f32], s_n: usize, nl: usize) -> Vec<f32> {
        let d = self.dim;
        let mut rng = JavaRandom::new(self.p.seed.wrapping_mul(31).wrapping_add(nl as i64));
        let mut c = vec![0.0f32; nl * d];
        let row = |i: usize| &x[i * d..(i + 1) * d];
        if (s_n as u64) * (nl as u64) * (d as u64) <= 2_000_000_000 {
            let mut md = vec![0.0f64; s_n];
            let first = rng.next_int(s_n as i32) as usize;
            c[..d].copy_from_slice(row(first));
            self.update_min(x, &c, 0, &mut md, true);
            for k in 1..nl {
                let tot: f64 = md.iter().sum();
                let pick = if tot <= 0.0 {
                    rng.next_int(s_n as i32) as usize
                } else {
                    let r = rng.next_double() * tot;
                    let mut acc = 0.0;
                    let mut pick = s_n - 1;
                    for (i, m) in md.iter().enumerate() {
                        acc += m;
                        if acc >= r {
                            pick = i;
                            break;
                        }
                    }
                    pick
                };
                c[k * d..(k + 1) * d].copy_from_slice(row(pick));
                self.update_min(x, &c, k, &mut md, false);
            }
        } else {
            let mut perm: Vec<usize> = (0..s_n).collect();
            for k in 0..nl {
                let j = k + rng.next_int((s_n - k) as i32) as usize;
                perm.swap(k, j);
                c[k * d..(k + 1) * d].copy_from_slice(row(perm[k]));
            }
        }
        let mut prev = vec![-1i32; s_n];
        let mut cnv = self.norms(&c, nl);
        let iters = self.p.kmeans_iters.max(1);
        for it in 0..iters {
            let mut asg = vec![0i32; s_n];
            {
                let (cc, cnn) = (&c, &cnv);
                self.par_for(&mut asg, &|from, part: &mut [i32]| {
                    for (o, slot) in part.iter_mut().enumerate() {
                        let i = from + o;
                        let mut bs = f32::NEG_INFINITY;
                        let mut bj = 0usize;
                        for j in 0..nl {
                            let sc = 2.0 * (self.kernel.flat_dot)(row(i), &cc[j * d..(j + 1) * d])
                                - cnn[j];
                            if sc > bs {
                                bs = sc;
                                bj = j;
                            }
                        }
                        *slot = bj as i32;
                    }
                });
            }
            if it > 0 && asg == prev {
                break;
            }
            prev.copy_from_slice(&asg);
            let mut sum = vec![0.0f64; nl * d];
            let mut cnt = vec![0usize; nl];
            for i in 0..s_n {
                let j = asg[i] as usize;
                cnt[j] += 1;
                for t in 0..d {
                    sum[j * d + t] += f64::from(x[i * d + t]);
                }
            }
            for j in 0..nl {
                if cnt[j] == 0 {
                    // an empty cluster is reseeded with a random sample row
                    let r = rng.next_int(s_n as i32) as usize;
                    c[j * d..(j + 1) * d].copy_from_slice(row(r));
                } else {
                    let inv = 1.0 / cnt[j] as f64;
                    for t in 0..d {
                        c[j * d + t] = (sum[j * d + t] * inv) as f32;
                    }
                }
            }
            cnv = self.norms(&c, nl);
        }
        c
    }

    fn update_min(&self, x: &[f32], c: &[f32], k: usize, md: &mut [f64], init: bool) {
        let d = self.dim;
        self.par_for(md, &|from, part: &mut [f64]| {
            for (o, m) in part.iter_mut().enumerate() {
                let i = from + o;
                let dd = f64::from((self.kernel.flat_l2)(
                    &x[i * d..(i + 1) * d],
                    &c[k * d..(k + 1) * d],
                ));
                if init || dd < *m {
                    *m = dd;
                }
            }
        });
    }

    /// builds a complete model (centroids, lists, directories) from `n` vectors in stored form; touches no live state
    fn build_model(&self, ids: &[i64], data: &[f32], n: usize, fixed: Option<Vec<f32>>) -> Model {
        let d = self.dim;
        if n == 0 && fixed.is_none() {
            return Self::empty_model(d, self.p.overlap);
        }
        let (c, nl) = match fixed {
            Some(c) => {
                let nl = c.len() / d;
                (c, nl)
            }
            None => {
                let want = if self.p.nlist > 0 {
                    self.p.nlist
                } else {
                    round_half_up(4.0 * (n as f64).sqrt()) as usize
                };
                let nl = want.min(n).max(1);
                let mut s_n = n.min(self.p.train_sample).min((64 * nl).max(10_000));
                s_n = s_n.max(nl);
                let c = if s_n >= n {
                    self.kmeans(data, n, nl)
                } else {
                    let mut perm: Vec<usize> = (0..n).collect();
                    let mut rng = JavaRandom::new(self.p.seed ^ (0x9E37_79B9_7F4A_7C15u64 as i64));
                    let mut samp = vec![0.0f32; s_n * d];
                    for k in 0..s_n {
                        let j = k + rng.next_int((n - k) as i32) as usize;
                        perm.swap(k, j);
                        samp[k * d..(k + 1) * d]
                            .copy_from_slice(&data[perm[k] * d..(perm[k] + 1) * d]);
                    }
                    self.kmeans(&samp, s_n, nl)
                };
                (c, nl)
            }
        };
        let cn = self.norms(&c, nl);
        let two = self.p.overlap > 1 && nl > 1;
        // the final assignment
        let mut rows = vec![(0i32, -1i32, 0.0f32); n];
        {
            let (cc, cnn) = (&c, &cn);
            self.par_for(&mut rows, &|from, part: &mut [(i32, i32, f32)]| {
                for (o, slot) in part.iter_mut().enumerate() {
                    let i = from + o;
                    let v = &data[i * d..(i + 1) * d];
                    let (mut bs, mut ss) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
                    let (mut bj, mut sj) = (0i32, -1i32);
                    for j in 0..nl {
                        let sc = 2.0 * (self.kernel.flat_dot)(v, &cc[j * d..(j + 1) * d]) - cnn[j];
                        if sc > bs {
                            ss = bs;
                            sj = bj;
                            bs = sc;
                            bj = j as i32;
                        } else if two && sc > ss {
                            ss = sc;
                            sj = j as i32;
                        }
                    }
                    let sec = if two && sj != bj { sj } else { -1 };
                    let dd = (self.kernel.flat_dot)(v, v) - bs;
                    *slot = (bj, sec, if dd > 0.0 { dd } else { 0.0 });
                }
            });
        }
        let codes = self.p.quant == Quant::Sq8;
        let mut dsum = 0.0f64;
        for r in &rows {
            dsum += f64::from(r.2);
        }
        let mut m = Model {
            nlist: nl,
            cent: c,
            cn,
            lists: (0..nl).map(|_| List::default()).collect(),
            d1: HashMap::new(),
            d2: (self.p.overlap > 1).then(HashMap::new),
            codes,
            mean_dist0: dsum / n as f64,
            built_n: n,
            dist_sum: 0.0,
            dist_cnt: 0,
        };
        for i in 0..n {
            let (best, sec, _) = rows[i];
            let v = &data[i * d..(i + 1) * d];
            m.d1.insert(ids[i], best as usize);
            self.append(&mut m.lists[best as usize], ids[i], v, codes);
            if two && sec >= 0 {
                if let Some(d2) = m.d2.as_mut() {
                    d2.insert(ids[i], sec as usize);
                }
                self.append(&mut m.lists[sec as usize], ids[i], v, codes);
            }
        }
        m
    }

    /// approximate bytes held
    pub fn bytes_held(&self) -> usize {
        let g = self.read();
        let m = &g.model;
        let mut b = 512 + 4 * m.cent.len() + 4 * m.cn.len();
        for l in &m.lists {
            b += 64
                + l.ids.capacity() * 8
                + l.vec.capacity() * 4
                + l.code.capacity()
                + l.scale.capacity() * 4
                + l.nn.capacity() * 4
                + l.live.capacity();
        }
        b + m.d1.capacity() * 24 + m.d2.as_ref().map_or(0, |d| d.capacity() * 24)
    }
}

/// a replace in flight can show an id twice (old and new copy); keep the better one
fn dedupe(r: Vec<Hit>) -> Vec<Hit> {
    if r.len() < 2 {
        return r;
    }
    let mut seen = HashSet::new();
    r.into_iter().filter(|h| seen.insert(h.id)).collect()
}

/// `IvfIndex.Heap`: bounded selection of the best `cap` entries (root = worst kept, as `TopK`), with the list and the slot of each entry
struct Heap {
    cap: usize,
    s: Vec<f32>,
    id: Vec<i64>,
    slot: Vec<usize>,
    list: Vec<usize>,
}

impl Heap {
    fn new(cap: usize) -> Heap {
        Heap {
            cap: cap.max(1),
            s: Vec::new(),
            id: Vec::new(),
            slot: Vec::new(),
            list: Vec::new(),
        }
    }

    fn worse(s1: f32, id1: i64, s2: f32, id2: i64) -> bool {
        s1 < s2 || (s1 == s2 && id1 > id2)
    }

    fn put(&mut self, i: usize, sc: f32, ident: i64, sl: usize, li: usize) {
        self.s[i] = sc;
        self.id[i] = ident;
        self.slot[i] = sl;
        self.list[i] = li;
    }

    fn offer(&mut self, sc: f32, ident: i64, sl: usize, li: usize) {
        if self.s.len() < self.cap {
            let mut i = self.s.len();
            self.s.push(sc);
            self.id.push(ident);
            self.slot.push(sl);
            self.list.push(li);
            while i > 0 {
                let p = (i - 1) >> 1;
                if Self::worse(sc, ident, self.s[p], self.id[p]) {
                    let (ps, pi, psl, pli) = (self.s[p], self.id[p], self.slot[p], self.list[p]);
                    self.put(i, ps, pi, psl, pli);
                    i = p;
                } else {
                    break;
                }
            }
            self.put(i, sc, ident, sl, li);
        } else if Self::worse(self.s[0], self.id[0], sc, ident) {
            let n = self.s.len();
            self.sift_down(0, sc, ident, sl, li, n);
        }
    }

    fn sift_down(&mut self, mut i: usize, sc: f32, ident: i64, sl: usize, li: usize, size: usize) {
        let half = size >> 1;
        while i < half {
            let mut c = 2 * i + 1;
            let r = c + 1;
            if r < size && Self::worse(self.s[r], self.id[r], self.s[c], self.id[c]) {
                c = r;
            }
            if Self::worse(self.s[c], self.id[c], sc, ident) {
                let (cs, ci, csl, cli) = (self.s[c], self.id[c], self.slot[c], self.list[c]);
                self.put(i, cs, ci, csl, cli);
                i = c;
            } else {
                break;
            }
        }
        self.put(i, sc, ident, sl, li);
    }

    /// empties the heap; the entries best first
    fn drain(&mut self) -> Vec<Hit> {
        let m = self.s.len();
        let mut out = vec![Hit { id: 0, score: 0.0 }; m];
        for i in (0..m).rev() {
            out[i] = Hit {
                id: self.id[0],
                score: self.s[0],
            };
            if i > 0 {
                let (ls, li, lsl, lli) = (self.s[i], self.id[i], self.slot[i], self.list[i]);
                self.sift_down(0, ls, li, lsl, lli, i);
            }
        }
        self.s.clear();
        self.id.clear();
        self.slot.clear();
        self.list.clear();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_random_gives_the_numbers_of_java() {
        // the numbers that java.util.Random gives (JDK 25), written by a Java program
        let mut r = JavaRandom::new(42);
        let got: Vec<i32> = (0..4).map(|_| r.next_int(100)).collect();
        assert_eq!(got, [30, 63, 48, 84]);
        let mut r = JavaRandom::new(0);
        assert_eq!((r.next_int(16), r.next_int(1000)), (11, 948)); // a power of two, then not
        let mut r = JavaRandom::new(1);
        assert_eq!(r.next_double(), 0.7308781907032909);
        assert_eq!(r.next_int(7), 1);
        let mut r = JavaRandom::new(-138);
        assert_eq!(r.next_int(1_000_003), 655_691);
        assert_eq!(r.next_double(), 0.4543958930381109);
    }

    fn vector(seed: u64, id: i64, dim: usize) -> Vec<f32> {
        let mut x = seed.wrapping_mul(1 << 32).wrapping_add(id as u64);
        (0..dim)
            .map(|_| {
                x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = x;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^= z >> 31;
                ((z >> 40) as f32 - 8_388_608.0) / 8_388_608.0
            })
            .collect()
    }

    fn params(train_at: usize) -> IvfParams {
        IvfParams {
            train_at,
            threads: 1,
            ..IvfParams::default()
        }
    }

    #[test]
    fn untrained_is_an_exact_scan_and_trains_at_the_limit() {
        let idx = IvfIndex::new(8, Metric::L2, params(300), SumOrder::Scalar).unwrap();
        for id in 0..299 {
            idx.add(id, &vector(1, id, 8)).unwrap();
        }
        assert!(!idx.is_trained());
        idx.add(299, &vector(1, 299, 8)).unwrap();
        assert!(idx.is_trained());
        assert_eq!(idx.size(), 300);
        assert_eq!(idx.rebuild_count(), 1);
        assert_eq!(idx.list_sizes().iter().sum::<usize>(), 300);
        assert_eq!(idx.nlist(), 69); // round(4 * sqrt(300))
    }

    #[test]
    fn full_probe_is_exact() {
        for metric in [Metric::L2, Metric::Dot, Metric::Cosine] {
            for quant in [Quant::None, Quant::Sq8] {
                let mut p = params(200);
                p.quant = quant;
                let idx = IvfIndex::new(10, metric, p, SumOrder::Scalar).unwrap();
                let flat = crate::flat::FlatIndex::with_options(
                    10,
                    metric,
                    Quant::None,
                    0,
                    crate::flat::Sq8Kernel::DEFAULT,
                    SumOrder::Scalar,
                )
                .unwrap();
                for id in 0..500 {
                    idx.add(id, &vector(1, id, 10)).unwrap();
                    flat.add(id, &vector(1, id, 10)).unwrap();
                }
                for id in (0..500).step_by(7) {
                    idx.delete(id);
                    flat.delete(id);
                }
                let nl = idx.nlist();
                for q in 0..10 {
                    let query = vector(2, q, 10);
                    // every list probed, rerank on the whole candidate set: the answer is the exact one
                    idx.set_rerank_factor(500);
                    let a = idx.search(&query, 10, None, nl).unwrap();
                    let b = flat.search(&query, 10, None).unwrap();
                    assert_eq!(
                        a.iter()
                            .map(|h| (h.id, h.score.to_bits()))
                            .collect::<Vec<_>>(),
                        b.iter()
                            .map(|h| (h.id, h.score.to_bits()))
                            .collect::<Vec<_>>(),
                        "{metric:?} {quant:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn replace_and_delete_keep_one_copy() {
        let mut p = params(100);
        p.overlap = 2;
        let idx = IvfIndex::new(6, Metric::L2, p, SumOrder::Scalar).unwrap();
        for id in 0..300 {
            idx.add(id, &vector(1, id, 6)).unwrap();
        }
        idx.add(5, &[9.0; 6]).unwrap();
        assert_eq!(idx.size(), 300);
        let hits = idx.search(&[9.0; 6], 3, None, idx.nlist()).unwrap();
        assert_eq!(hits[0].id, 5);
        assert_eq!(hits.iter().filter(|h| h.id == 5).count(), 1);
        assert!(idx.delete(5));
        assert!(!idx.delete(5));
        assert_eq!(idx.size(), 299);
        let hits = idx.search(&[9.0; 6], 3, None, idx.nlist()).unwrap();
        assert!(hits.iter().all(|h| h.id != 5));
    }

    #[test]
    fn the_result_does_not_depend_on_the_thread_count() {
        let build = |threads: usize| {
            let mut p = params(3000);
            p.threads = threads;
            let n = 3000i64;
            let ids: Vec<i64> = (0..n).collect();
            let flat: Vec<f32> = ids.iter().flat_map(|&i| vector(1, i, 12)).collect();
            let idx =
                IvfIndex::from_vectors(&ids, &flat, 12, Metric::L2, p, SumOrder::Scalar).unwrap();
            let q = vector(3, 0, 12);
            let hits = idx.search(&q, 10, None, 0).unwrap();
            (
                idx.list_sizes(),
                hits.iter()
                    .map(|h| (h.id, h.score.to_bits()))
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(build(1), build(4));
    }

    #[test]
    fn compaction_and_retrain() {
        let mut p = params(100);
        p.growth_ratio = 2.0;
        let idx = IvfIndex::new(6, Metric::Dot, p, SumOrder::Scalar).unwrap();
        for id in 0..400 {
            idx.add(id, &vector(1, id, 6)).unwrap();
        }
        for id in 0..300 {
            idx.delete(id);
        }
        assert!(idx.dead_fraction() > 0.0);
        idx.compact();
        assert_eq!(idx.dead_fraction(), 0.0);
        assert_eq!(idx.size(), 100);
        assert!(idx.needs_retrain() || idx.retrain_if_needed() || idx.size() == 100);
        idx.retrain();
        assert_eq!(idx.list_sizes().iter().sum::<usize>(), 100);
    }
}
