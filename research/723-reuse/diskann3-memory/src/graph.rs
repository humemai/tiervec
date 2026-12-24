//! The in-memory side of DiskANN3 (v0.64.0, MIT): a provider that holds one 8-bit code and one neighbour list per slot, and the calls of
//! the index on it. The graph algorithms (search, insert, prune, in-place delete, consolidation) are DiskANN3's; only the storage is here.
//! No full vector is held. The shape of the provider follows the test provider of the DiskANN repository (MIT, Microsoft).

use std::collections::HashMap;
use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError, RwLock};
use std::task::{Context as TaskCx, Poll, Waker};

use diskann::error::Infallible;
use diskann::graph::ext::labeled::{Filtered, QueryLabelProvider};
use diskann::graph::glue::{self, DefaultPostProcessor};
use diskann::graph::search::{AdaptiveL, InlineFilterSearch, Knn, MultihopFilterSearch};
use diskann::graph::workingset;
use diskann::graph::{AdjacencyList, DiskANNIndex, InplaceDeleteMethod, config};
use diskann::neighbor::{BackInserter, Neighbor};
use diskann::provider::{
    DataProvider, DefaultContext as Ctx, Delete, ElementStatus, HasId, NeighborAccessor,
    NeighborAccessorMut, NoopGuard, SetElement,
};
use diskann::utils::{IntoUsize, VectorRepr};
use diskann::{ANNError, ANNResult};
use diskann_quantization::CompressInto;
use diskann_quantization::bits::{MutBitSlice, Unsigned};
use diskann_quantization::scalar::ScalarQuantizer;
use diskann_vector::PreprocessedDistanceFunction;
use diskann_vector::distance::Metric;

/// Slot 0 is the start point of every search. It holds the code of the sample mean and no row.
pub const START: u32 = 0;
const CHUNK: usize = 4096;
const CHUNKS: usize = 1 << 16; // 268M slots

/// The graph runs on the codes as bytes: squared L2 of two codes is the squared distance of the decoded vectors up to one constant factor
/// (the scale of the quantizer), which changes neither an order nor the ratio that alpha compares. Cosine is L2 on unit vectors.
type Dist = <u8 as VectorRepr>::Distance;
type QueryDist = <u8 as VectorRepr>::QueryDistance;

pub struct Slot {
    pub dead: AtomicBool,
    pub row: AtomicI64,
    pub code: RwLock<Box<[u8]>>,
    pub nb: RwLock<Vec<u32>>,
}
impl Default for Slot {
    fn default() -> Slot {
        Slot {
            dead: AtomicBool::new(true),
            row: AtomicI64::new(0),
            code: RwLock::default(),
            nb: RwLock::default(),
        }
    }
}

macro_rules! read {
    ($l:expr) => {
        $l.read().unwrap_or_else(PoisonError::into_inner)
    };
}
macro_rules! write {
    ($l:expr) => {
        $l.write().unwrap_or_else(PoisonError::into_inner)
    };
}

pub struct Mem {
    pub dim: usize,
    chunks: Box<[OnceLock<Box<[Slot]>>]>,
    /// slots handed out so far (live, retired and free)
    pub used: AtomicU32,
}
impl Mem {
    fn new(dim: usize) -> Mem {
        Mem {
            dim,
            chunks: (0..CHUNKS).map(|_| OnceLock::new()).collect(),
            used: AtomicU32::new(0),
        }
    }
    pub fn slot(&self, i: u32) -> &Slot {
        let c = self.chunks[i as usize / CHUNK]
            .get_or_init(|| (0..CHUNK).map(|_| Slot::default()).collect());
        &c[i as usize % CHUNK]
    }
    fn dead(&self, i: u32) -> bool {
        self.slot(i).dead.load(Relaxed)
    }
}

impl DataProvider for Mem {
    type Context = Ctx;
    type InternalId = u32;
    type ExternalId = u32;
    type Error = ANNError;
    type Guard = NoopGuard<u32>;
    fn to_internal_id(&self, _c: &Ctx, gid: &u32) -> Result<u32, ANNError> {
        Ok(*gid)
    }
}
impl Delete for Mem {
    /// A deleted slot keeps its code and its list (in-place delete and consolidation read them) until a full pass has removed the edges.
    async fn delete(&self, _c: &Ctx, gid: &u32) -> Result<(), ANNError> {
        self.slot(*gid).dead.store(true, Relaxed);
        Ok(())
    }
    async fn release(&self, _c: &Ctx, id: u32) -> Result<(), ANNError> {
        write!(self.slot(id).nb).clear();
        Ok(())
    }
    async fn status_by_internal_id(&self, _c: &Ctx, id: u32) -> Result<ElementStatus, ANNError> {
        Ok(if self.dead(id) {
            ElementStatus::Deleted
        } else {
            ElementStatus::Valid
        })
    }
    async fn status_by_external_id(&self, c: &Ctx, gid: &u32) -> Result<ElementStatus, ANNError> {
        self.status_by_internal_id(c, *gid).await
    }
}
impl SetElement<&[u8]> for Mem {
    type SetError = ANNError;
    async fn set_element(&self, _c: &Ctx, id: &u32, e: &[u8]) -> Result<NoopGuard<u32>, ANNError> {
        *write!(self.slot(*id).code) = e.into();
        Ok(NoopGuard::new(*id))
    }
}

pub struct Nbrs<'a>(&'a Mem);
impl HasId for Nbrs<'_> {
    type Id = u32;
}
impl NeighborAccessor for Nbrs<'_> {
    async fn get_neighbors(&mut self, id: u32, out: &mut AdjacencyList<u32>) -> ANNResult<()> {
        out.clear();
        out.extend_from_slice(&read!(self.0.slot(id).nb));
        Ok(())
    }
}
impl NeighborAccessorMut for Nbrs<'_> {
    async fn set_neighbors(&mut self, id: u32, nb: &[u32]) -> ANNResult<()> {
        let mut l = write!(self.0.slot(id).nb);
        l.clear();
        l.extend_from_slice(nb);
        Ok(())
    }
    async fn append_vector(&mut self, id: u32, nb: &[u32]) -> ANNResult<()> {
        let mut l = write!(self.0.slot(id).nb);
        for n in nb {
            if !l.contains(n) {
                l.push(*n);
            }
        }
        Ok(())
    }
}

pub struct Acc<'a> {
    p: &'a Mem,
    dist: QueryDist,
    nbrs: Vec<u32>,
}
impl HasId for Acc<'_> {
    type Id = u32;
}
impl glue::SearchAccessor for Acc<'_> {
    fn starting_points(&self) -> impl Future<Output = ANNResult<Vec<u32>>> + Send {
        std::future::ready(Ok(vec![START]))
    }
    async fn start_point_distances<F: FnMut(u32, f32) + Send>(
        &mut self,
        mut f: F,
    ) -> ANNResult<()> {
        let d = self
            .dist
            .evaluate_similarity(&**read!(self.p.slot(START).code));
        f(START, d);
        Ok(())
    }
    async fn expand_beam<Itr, P, F>(&mut self, ids: Itr, mut pred: P, mut on: F) -> ANNResult<()>
    where
        Itr: Iterator<Item = u32> + Send,
        P: glue::HybridPredicate<u32> + Send + Sync,
        F: FnMut(u32, f32) + Send,
    {
        for id in ids {
            self.nbrs.clear();
            self.nbrs.extend_from_slice(&read!(self.p.slot(id).nb));
            self.nbrs.retain(|i| pred.eval_mut(i));
            // ask for the codes before the first distance: each is its own allocation
            #[cfg(target_arch = "x86_64")]
            for &n in &self.nbrs {
                let code = read!(self.p.slot(n).code);
                for line in code.chunks(64) {
                    // SAFETY: a prefetch is a hint; it reads nothing
                    unsafe {
                        std::arch::x86_64::_mm_prefetch::<{ std::arch::x86_64::_MM_HINT_T0 }>(
                            line.as_ptr().cast(),
                        );
                    }
                }
            }
            for &n in &self.nbrs {
                if n == START || !self.p.dead(n) {
                    on(
                        n,
                        self.dist.evaluate_similarity(&**read!(self.p.slot(n).code)),
                    );
                }
            }
        }
        Ok(())
    }
}

type WorkingSet = workingset::Map<u32, Box<[u8]>, workingset::map::Ref<[u8]>>;
type View<'a> = workingset::map::View<'a, u32, Box<[u8]>, workingset::map::Ref<[u8]>>;

pub struct Prune<'a> {
    p: &'a Mem,
    set: WorkingSet,
    dist: Dist,
}
impl HasId for Prune<'_> {
    type Id = u32;
}
impl glue::PruneAccessor for Prune<'_> {
    type ElementRef<'a> = &'a [u8];
    type View<'a>
        = View<'a>
    where
        Self: 'a;
    type Distance<'a>
        = Dist
    where
        Self: 'a;
    type Neighbors<'a>
        = Nbrs<'a>
    where
        Self: 'a;
    async fn fill<Itr>(&mut self, itr: Itr) -> ANNResult<(Self::View<'_>, Self::Distance<'_>)>
    where
        Itr: ExactSizeIterator<Item = u32> + Clone + Send + Sync,
    {
        let p = self.p;
        let view = self.set.fill(itr, |i| {
            Ok::<_, ANNError>((i == START || !p.dead(i)).then(|| read!(p.slot(i).code).clone()))
        })?;
        Ok((view, self.dist))
    }
    fn neighbors(&mut self) -> Self::Neighbors<'_> {
        Nbrs(self.p)
    }
}

#[derive(Clone, Copy, Default)]
pub struct Strategy;

impl<'a> glue::SearchStrategy<'a, Mem, &'a [u8]> for Strategy {
    type SearchAccessorError = Infallible;
    type SearchAccessor = Acc<'a>;
    fn search_accessor(
        &'a self,
        p: &'a Mem,
        _c: &'a Ctx,
        q: &'a [u8],
    ) -> Result<Acc<'a>, Infallible> {
        Ok(Acc {
            p,
            dist: <u8 as VectorRepr>::query_distance(q, Metric::L2),
            nbrs: Vec::new(),
        })
    }
}
impl<'a> DefaultPostProcessor<'a, Mem, &'a [u8]> for Strategy {
    diskann::default_post_processor!(glue::Pipeline<glue::FilterStartPoints, glue::CopyIds>);
}
impl glue::PruneStrategy<Mem> for Strategy {
    type PruneAccessor<'a> = Prune<'a>;
    type PruneAccessorError = Infallible;
    fn prune_accessor<'a>(
        &'a self,
        p: &'a Mem,
        _c: &'a Ctx,
        capacity: usize,
    ) -> Result<Prune<'a>, Infallible> {
        Ok(Prune {
            p,
            set: workingset::map::Builder::new(workingset::map::Capacity::Default).build(capacity),
            dist: <u8 as VectorRepr>::distance(Metric::L2, Some(p.dim)),
        })
    }
}
impl<'a> glue::InsertStrategy<'a, Mem, &'a [u8]> for Strategy {
    type SearchAccessor = Acc<'a>;
    type SearchAccessorError = Infallible;
    type PruneStrategy = Self;
    fn insert_search_accessor(
        &'a self,
        p: &'a Mem,
        c: &'a Ctx,
        v: &'a [u8],
    ) -> Result<Acc<'a>, Infallible> {
        <Self as glue::SearchStrategy<Mem, &[u8]>>::search_accessor(self, p, c, v)
    }
    fn prune_strategy(&self) -> Self {
        Strategy
    }
}
impl glue::InplaceDeleteStrategy<Mem> for Strategy {
    type DeleteElement<'a> = &'a [u8];
    type DeleteElementGuard = Box<[u8]>;
    type DeleteElementError = ANNError;
    type PruneStrategy = Self;
    type DeleteSearchAccessor<'a> = Acc<'a>;
    type SearchStrategy = Self;
    type SearchPostProcessor = glue::Pipeline<glue::FilterStartPoints, glue::CopyIds>;
    fn prune_strategy(&self) -> Self {
        Strategy
    }
    fn search_strategy(&self) -> Self {
        Strategy
    }
    fn search_post_processor(&self) -> Self::SearchPostProcessor {
        glue::Pipeline::new(glue::FilterStartPoints, glue::CopyIds)
    }
    async fn get_delete_element<'a>(
        &'a self,
        p: &'a Mem,
        _c: &'a Ctx,
        id: u32,
    ) -> Result<Box<[u8]>, ANNError> {
        Ok(read!(p.slot(id).code).clone())
    }
}

/// Drive a future that never waits (every await point here is a memory access) on the calling thread.
fn block_on<F: Future>(f: F) -> F::Output {
    let mut f = pin!(f);
    let mut cx = TaskCx::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
}

/// `one` on every item, on up to `threads` threads. DiskANN3's inserts and in-place deletes may run beside each other.
fn parallel<T: Sync>(
    threads: usize,
    items: &[T],
    one: impl Fn(&T) -> ANNResult<()> + Sync,
) -> ANNResult<()> {
    // below this, starting threads costs more than they save
    if threads <= 1 || items.len() < 16 {
        return items.iter().try_for_each(one);
    }
    let next = AtomicU32::new(0);
    std::thread::scope(|sc| {
        let hs: Vec<_> = (0..threads.min(items.len()))
            .map(|_| {
                sc.spawn(|| {
                    while let Some(x) = items.get(next.fetch_add(1, Relaxed) as usize) {
                        one(x)?;
                    }
                    Ok::<_, ANNError>(())
                })
            })
            .collect();
        hs.into_iter().try_for_each(|h| {
            h.join()
                .map_err(|_| ANNError::message("a graph thread panicked"))?
        })
    })
}

/// The squared L2 distance of a query in code units to a code.
fn units_to_code(u: &[f32], code: &[u8]) -> f32 {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: the two features were just found
        return unsafe { units_to_code_avx2(u, code) };
    }
    units_to_code_any(u, code)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn units_to_code_avx2(u: &[f32], code: &[u8]) -> f32 {
    units_to_code_any(u, code)
}
/// Written so that the compiler vectorizes it for the features of its caller.
#[inline(always)]
fn units_to_code_any(u: &[f32], code: &[u8]) -> f32 {
    let (u32s, u_rest) = u.as_chunks::<32>();
    let (c32s, c_rest) = code.as_chunks::<32>();
    let mut sum = [0f32; 32];
    for (a, b) in u32s.iter().zip(c32s) {
        for i in 0..32 {
            let d = a[i] - f32::from(b[i]);
            sum[i] += d * d;
        }
    }
    let rest: f32 = u_rest
        .iter()
        .zip(c_rest)
        .map(|(a, &b)| (a - f32::from(b)) * (a - f32::from(b)))
        .sum();
    sum.iter().sum::<f32>() + rest
}

/// How a filtered search walks the graph, both DiskANN3's own.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Walk {
    /// the walk goes through every row and keeps the allowed ones; the list grows when few of the first `sample` rows are allowed, at
    /// most `most` times
    Inline { sample: usize, most: f64 },
    /// the walk goes through allowed rows only, and looks two links far past the others
    Multihop,
}

/// The allowed rows as the library asks for them: by slot.
struct Allowed<'a> {
    mem: &'a Mem,
    /// row ids, ascending
    ids: &'a [i64],
}
impl std::fmt::Debug for Allowed<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::write!(f, "{} allowed rows", self.ids.len())
    }
}
impl QueryLabelProvider<u32> for Allowed<'_> {
    fn is_match(&self, slot: u32) -> bool {
        slot != START
            && self
                .ids
                .binary_search(&self.mem.slot(slot).row.load(Relaxed))
                .is_ok()
    }
}

#[derive(Clone, Copy)]
pub struct Build {
    pub degree: usize,
    pub l_build: usize,
    pub alpha: f32,
    /// keep a list full after a prune (DiskANN3's `saturate_after_prune`)
    pub saturate: bool,
}

/// The index over `Mem`, the quantizer, and which slot holds which row. One thread changes it (inserts of one batch may run in parallel);
/// searches run beside it.
pub struct Graph {
    pub ix: DiskANNIndex<Mem>,
    pub quant: ScalarQuantizer,
    pub map: Mutex<HashMap<i64, u32>>,
}

/// The slots that hold no row. Only the applying side touches them.
#[derive(Default)]
pub struct Slots {
    pub free: Vec<u32>,
    /// deleted slots that lists may still point to
    pub retired: Vec<u32>,
}

impl Graph {
    pub fn new(dim: usize, b: Build, quant: ScalarQuantizer) -> ANNResult<Graph> {
        let mut c = config::Builder::new(
            b.degree,
            config::MaxDegree::default_slack(),
            b.l_build,
            Metric::L2.into(),
        );
        c.alpha(b.alpha);
        c.saturate_after_prune(b.saturate);
        let cfg = c
            .build()
            .map_err(|e| ANNError::message(format!("config: {e:?}")))?;
        Ok(Graph {
            ix: DiskANNIndex::new(cfg, Mem::new(dim), None),
            quant,
            map: Mutex::default(),
        })
    }
    pub fn mem(&self) -> &Mem {
        self.ix.provider()
    }
    pub fn encode(&self, v: &[f32]) -> ANNResult<Box<[u8]>> {
        let mut out = vec![0u8; v.len()];
        let bits = MutBitSlice::<8, Unsigned>::new(out.as_mut_slice(), v.len())
            .map_err(|e| ANNError::message(format!("code: {e}")))?;
        self.quant
            .compress_into(v, bits)
            .map_err(|e| ANNError::message(format!("encode: {e}")))?;
        Ok(out.into())
    }
    /// The start point, from the mean of a sample. Call once, before the first `apply`.
    pub fn set_start(&self, mean: &[f32]) -> ANNResult<()> {
        let s = self.mem().slot(START);
        *write!(s.code) = self.encode(mean)?;
        s.dead.store(false, Relaxed);
        self.mem().used.store(1, Relaxed);
        Ok(())
    }
    pub fn len(&self) -> usize {
        self.rows().len()
    }
    pub fn rows(&self) -> MutexGuard<'_, HashMap<i64, u32>> {
        self.map.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Takes a batch of distinct rows to their new state: `None` is a row that is gone, `Some(code)` a new or changed one.
    pub fn apply(
        &self,
        slots: &mut Slots,
        batch: Vec<(i64, Option<Box<[u8]>>)>,
        threads: usize,
    ) -> ANNResult<()> {
        let gone: Vec<u32> = {
            let mut map = self.rows();
            batch
                .iter()
                .filter_map(|(row, _)| map.remove(row))
                .collect()
        };
        parallel(threads, &gone, |slot| {
            block_on(self.ix.inplace_delete(
                Strategy,
                &Ctx,
                slot,
                3,
                InplaceDeleteMethod::TwoHopAndOneHop,
            ))
        })?;
        slots.retired.extend(gone);
        let mut inserts = Vec::new();
        for (row, code) in batch {
            if let Some(code) = code {
                let slot = match slots.free.pop() {
                    Some(s) => s,
                    None => self.ix.provider().used.fetch_add(1, Relaxed),
                };
                let s = self.mem().slot(slot);
                *write!(s.code) = code.clone();
                write!(s.nb).clear();
                s.row.store(row, Relaxed);
                s.dead.store(false, Relaxed);
                self.rows().insert(row, slot);
                inserts.push((slot, code));
            }
        }
        parallel(threads, &inserts, |(slot, code)| {
            block_on(self.ix.insert(&Strategy, &Ctx, slot, &**code))
        })
    }
    /// DiskANN3's consolidation of one slot: replace edges to deleted slots with their neighbours, pruned.
    pub fn consolidate(&self, slot: u32) -> ANNResult<()> {
        if !self.mem().dead(slot) {
            block_on(self.ix.consolidate_vector(&Strategy, &Ctx, slot))?;
        }
        Ok(())
    }
    /// The step of the quantizer: one for every dimension (`ScalarQuantizer` holds one scale and a shift per dimension).
    pub fn step_size(&self) -> f32 {
        self.quant.scale() / 255.0
    }

    /// The rows of the `l` nearest codes that the search list of size `l` finds, nearest first by the distance of the codes. With
    /// `estimate`, each comes with the squared L2 distance from `q` itself (not from its code) to the decoded code of the row.
    /// `only` leaves rows out by id (ids ascending), with DiskANN3's filtered search.
    pub fn search(
        &self,
        q: &[f32],
        l: usize,
        estimate: bool,
        only: Option<(&[i64], Walk)>,
    ) -> ANNResult<Vec<(i64, f32)>> {
        let code = self.encode(q)?;
        let mem = self.mem();
        let mut out = vec![Neighbor::<u32>::default(); l];
        let params = Knn::new(l, None).map_err(|e| ANNError::message(format!("{e:?}")))?;
        let mut buffer = BackInserter::new(out.as_mut_slice());
        let st = match only {
            None => block_on(self.ix.search(params, &Strategy, &Ctx, &*code, &mut buffer))?,
            Some((ids, walk)) => {
                let allowed = Allowed { mem, ids };
                let strategy = Filtered::new(Strategy, &allowed);
                match walk {
                    Walk::Inline { sample, most } => {
                        let adaptive = AdaptiveL::new(sample, most)
                            .map_err(|e| ANNError::message(format!("{e}")))?;
                        let p = InlineFilterSearch::new(params, Some(adaptive));
                        block_on(self.ix.search(p, &strategy, &Ctx, &*code, &mut buffer))?
                    }
                    Walk::Multihop => {
                        let p = MultihopFilterSearch::new(params);
                        block_on(self.ix.search(p, &strategy, &Ctx, &*code, &mut buffer))?
                    }
                }
            }
        };
        let n = st.result_count.into_usize().min(l);
        // the query in the units of the codes
        let inverse = 1.0 / self.step_size();
        let units: Vec<f32> = if estimate {
            q.iter()
                .zip(self.quant.shift())
                .map(|(x, s)| (x - s) * inverse)
                .collect()
        } else {
            Vec::new()
        };
        let square = self.step_size() * self.step_size();
        Ok(out[..n]
            .iter()
            .filter(|x| !mem.dead(*x.id()))
            .map(|x| {
                let s = mem.slot(*x.id());
                let d = if estimate {
                    square * units_to_code(&units, &read!(s.code))
                } else {
                    0.0
                };
                (s.row.load(Relaxed), d)
            })
            .collect())
    }
    /// The mean number of neighbours of the live slots.
    pub fn mean_degree(&self) -> f64 {
        let map = self.rows();
        let sum: usize = map
            .values()
            .map(|s| read!(self.mem().slot(*s).nb).len())
            .sum();
        sum as f64 / map.len().max(1) as f64
    }
}
