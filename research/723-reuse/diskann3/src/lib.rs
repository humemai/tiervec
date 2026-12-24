//! Prototype for humemai/tiervec#723: DiskANN3 (microsoft/DiskANN v0.64.0, MIT) as the index core over SQLite.
//!
//! The vectors are read from the host's own table `base(id INTEGER PRIMARY KEY, v BLOB)` (stored once). The graph is one table,
//! `dk_nbr(id, nb)`, `nb` the little-endian u32 ids of the neighbours, and `dk_meta` holds the definition and the start point.
//! Every call takes the host's `&Connection` (a `Transaction` derefs to one), so all reads and writes are in the host's transaction.
//!
//! Not production code: rowids must be below `u32::MAX` (a mapping table would be needed otherwise), full fp32 vectors are read for
//! every distance (no codes), one thread, one connection.
//!
//! The shape of the provider follows the test provider and `diskann-bftree` of the DiskANN repository (MIT, Microsoft).

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::task::{Context as TaskCx, Poll, Waker};

use diskann::ANNError;
use diskann::ANNResult;
use diskann::error::{ErrorExt, Infallible, RankedError, TransientError};
use diskann::graph::glue::{self, DefaultPostProcessor};
use diskann::graph::search::Knn;
use diskann::graph::workingset;
use diskann::graph::{AdjacencyList, DiskANNIndex, InplaceDeleteMethod, config};
use diskann::neighbor::Neighbor;
use diskann::provider::{
    self, DataProvider, Delete, ElementStatus, ExecutionContext, HasId, NeighborAccessor,
    NeighborAccessorMut, NoopGuard, SetElement,
};
use diskann::utils::IntoUsize;
use diskann::utils::VectorRepr;
use diskann_vector::PreprocessedDistanceFunction;
use diskann_vector::distance::Metric;
use rusqlite::{Connection, OptionalExtension, params};

/// Counters of the provider calls (neighbour lists read and written, vectors read), for the per-operation counts of the report.
pub static NBR_R: AtomicU64 = AtomicU64::new(0);
pub static NBR_W: AtomicU64 = AtomicU64::new(0);
pub static VEC_R: AtomicU64 = AtomicU64::new(0);
pub fn counters() -> [u64; 3] {
    [
        NBR_R.load(Relaxed),
        NBR_W.load(Relaxed),
        VEC_R.load(Relaxed),
    ]
}

/// The id of the start point (a vector held in `dk_meta` and in memory, not a host row).
pub const START: u32 = u32::MAX;

/// A call context: a pointer to the host's connection, valid for the one blocking call that carries it.
///
/// `DataProvider` demands `Context: Send + Sync + Clone + 'static`, and a `rusqlite::Connection` borrowed from the host is none of
/// these, so the borrow is erased into a raw pointer. This is the one `unsafe` of the prototype.
#[derive(Clone, Copy)]
pub struct Ctx(*const Connection);
// SAFETY: the futures run to completion on the calling thread inside `block_on` and never outlive the borrow; the prototype uses no
// spawn (insert, search, and inplace_delete do not spawn; only multi_insert and multi_inplace_delete do).
unsafe impl Send for Ctx {}
unsafe impl Sync for Ctx {}
impl ExecutionContext for Ctx {}
impl Ctx {
    pub fn new(c: &Connection) -> Ctx {
        Ctx(c as *const Connection)
    }
    fn c(&self) -> &Connection {
        // SAFETY: see the type; the pointer is made from a live `&Connection` that outlives the blocking call
        unsafe { &*self.0 }
    }
}

/// Drive a future that never really waits (every await point here is a synchronous SQLite call) on the calling thread.
pub fn block_on<F: Future>(f: F) -> F::Output {
    let mut f = pin!(f);
    let mut cx = TaskCx::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
}

#[derive(Debug)]
pub struct Unavailable(pub u32);
impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "vector {} is not in the host table", self.0)
    }
}
impl TransientError<ANNError> for Unavailable {
    fn acknowledge<D: std::fmt::Display>(self, _why: D) {}
    fn escalate<D: std::fmt::Display>(self, why: D) -> ANNError {
        ANNError::message(format!("{self}, escalated: {why}"))
    }
}
type AccessError = RankedError<Unavailable, ANNError>;

fn sq(e: rusqlite::Error) -> ANNError {
    ANNError::message(format!("sqlite: {e}"))
}

pub struct SqlProvider {
    pub dim: usize,
    pub metric: Metric,
    pub max_degree: usize,
    start: Vec<f32>,
    /// own-copy variant: the vectors are read from `dk_vec` (a second copy in the same file), not from the host table
    pub own: bool,
}

fn decode(b: &[u8], out: &mut Vec<f32>) {
    out.clear();
    out.extend(b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)));
}

impl SqlProvider {
    /// `Ok(true)` and the vector in `buf`, or `Ok(false)` when the host has no such row (deleted: the transient case).
    fn read_vec(&self, c: &Connection, id: u32, buf: &mut Vec<f32>) -> Result<bool, ANNError> {
        VEC_R.fetch_add(1, Relaxed);
        if id == START {
            buf.clear();
            buf.extend_from_slice(&self.start);
            return Ok(true);
        }
        let mut st = c
            .prepare_cached(if self.own {
                "SELECT v FROM dk_vec WHERE id = ?1"
            } else {
                "SELECT v FROM base WHERE id = ?1"
            })
            .map_err(sq)?;
        let mut rows = st.query(params![id]).map_err(sq)?;
        match rows.next().map_err(sq)? {
            Some(r) => {
                let b = r
                    .get_ref(0)
                    .map_err(sq)?
                    .as_blob()
                    .map_err(|e| ANNError::message(format!("blob: {e}")))?;
                decode(b, buf);
                Ok(true)
            }
            None => Ok(false),
        }
    }
    fn get_nbrs(&self, c: &Connection, id: u32, out: &mut AdjacencyList<u32>) -> ANNResult<()> {
        NBR_R.fetch_add(1, Relaxed);
        out.clear();
        let mut st = c
            .prepare_cached("SELECT nb FROM dk_nbr WHERE id = ?1")
            .map_err(sq)?;
        let mut rows = st.query(params![id]).map_err(sq)?;
        if let Some(r) = rows.next().map_err(sq)? {
            let b = r
                .get_ref(0)
                .map_err(sq)?
                .as_blob()
                .map_err(|e| ANNError::message(format!("blob: {e}")))?;
            for ch in b.as_chunks::<4>().0 {
                out.push(u32::from_le_bytes(*ch));
            }
        }
        Ok(())
    }
    fn put_nbrs(&self, c: &Connection, id: u32, nb: &[u32]) -> ANNResult<()> {
        NBR_W.fetch_add(1, Relaxed);
        if nb.is_empty() {
            c.prepare_cached("DELETE FROM dk_nbr WHERE id = ?1")
                .map_err(sq)?
                .execute(params![id])
                .map_err(sq)?;
            return Ok(());
        }
        let mut b = Vec::with_capacity(nb.len() * 4);
        for x in nb {
            b.extend_from_slice(&x.to_le_bytes());
        }
        c.prepare_cached("INSERT OR REPLACE INTO dk_nbr(id, nb) VALUES (?1, ?2)")
            .map_err(sq)?
            .execute(params![id, b])
            .map_err(sq)?;
        Ok(())
    }
    fn exists(&self, c: &Connection, id: u32) -> Result<bool, ANNError> {
        if id == START {
            return Ok(true);
        }
        let r: Option<i64> = c
            .prepare_cached(if self.own {
                "SELECT 1 FROM dk_vec WHERE id = ?1"
            } else {
                "SELECT 1 FROM base WHERE id = ?1"
            })
            .map_err(sq)?
            .query_row(params![id], |r| r.get(0))
            .optional()
            .map_err(sq)?;
        Ok(r.is_some())
    }
}

impl DataProvider for SqlProvider {
    type Context = Ctx;
    type InternalId = u32;
    type ExternalId = u32;
    type Error = ANNError;
    type Guard = NoopGuard<u32>;
    fn to_internal_id(&self, _c: &Ctx, gid: &u32) -> Result<u32, ANNError> {
        Ok(*gid)
    }
}

impl Delete for SqlProvider {
    /// Deleting is the host's row delete: the vector is gone from `base`, so no distance to it can be computed any more and a
    /// search never returns it. The graph rows are repaired by the index (`inplace_delete`) or later by a sweep.
    async fn delete(&self, c: &Ctx, gid: &u32) -> Result<(), ANNError> {
        c.c()
            .prepare_cached("DELETE FROM base WHERE id = ?1")
            .map_err(sq)?
            .execute(params![gid])
            .map_err(sq)?;
        if self.own {
            c.c()
                .prepare_cached("DELETE FROM dk_vec WHERE id = ?1")
                .map_err(sq)?
                .execute(params![gid])
                .map_err(sq)?;
        }
        Ok(())
    }
    async fn release(&self, c: &Ctx, id: u32) -> Result<(), ANNError> {
        self.put_nbrs(c.c(), id, &[])
    }
    async fn status_by_internal_id(&self, c: &Ctx, id: u32) -> Result<ElementStatus, ANNError> {
        Ok(if self.exists(c.c(), id)? {
            ElementStatus::Valid
        } else {
            ElementStatus::Deleted
        })
    }
    async fn status_by_external_id(&self, c: &Ctx, gid: &u32) -> Result<ElementStatus, ANNError> {
        self.status_by_internal_id(c, *gid).await
    }
}

impl SetElement<&[f32]> for SqlProvider {
    type SetError = ANNError;
    /// Stored once: the adapter wrote the row into the host table before the call, so this stores nothing.
    async fn set_element(&self, c: &Ctx, id: &u32, _e: &[f32]) -> Result<NoopGuard<u32>, ANNError> {
        if !self.exists(c.c(), *id)? {
            return Err(ANNError::message(format!("host row {id} is missing")));
        }
        Ok(NoopGuard::new(*id))
    }
}

pub struct Nbrs<'a> {
    p: &'a SqlProvider,
    c: Ctx,
}
impl HasId for Nbrs<'_> {
    type Id = u32;
}
impl NeighborAccessor for Nbrs<'_> {
    async fn get_neighbors(&mut self, id: u32, out: &mut AdjacencyList<u32>) -> ANNResult<()> {
        self.p.get_nbrs(self.c.c(), id, out)
    }
}
impl NeighborAccessorMut for Nbrs<'_> {
    async fn set_neighbors(&mut self, id: u32, nb: &[u32]) -> ANNResult<()> {
        if nb.len() > self.p.max_degree {
            return Err(ANNError::message("too many neighbors"));
        }
        self.p.put_nbrs(self.c.c(), id, nb)
    }
    async fn append_vector(&mut self, id: u32, nb: &[u32]) -> ANNResult<()> {
        let mut cur = AdjacencyList::new();
        self.p.get_nbrs(self.c.c(), id, &mut cur)?;
        if cur.len() + nb.len() > self.p.max_degree {
            return Err(ANNError::message("append exceeds the max degree"));
        }
        cur.extend_from_slice(nb);
        let v: Vec<u32> = cur.iter().copied().collect();
        self.p.put_nbrs(self.c.c(), id, &v)
    }
}

pub struct Acc<'a> {
    p: &'a SqlProvider,
    c: Ctx,
    dist: <f32 as VectorRepr>::QueryDistance,
    nbrs: AdjacencyList<u32>,
    buf: Vec<f32>,
}
impl HasId for Acc<'_> {
    type Id = u32;
}
impl Acc<'_> {
    fn dist_to(&mut self, id: u32) -> Result<f32, AccessError> {
        if !self
            .p
            .read_vec(self.c.c(), id, &mut self.buf)
            .map_err(RankedError::Error)?
        {
            return Err(RankedError::Transient(Unavailable(id)));
        }
        Ok(self.dist.evaluate_similarity(self.buf.as_slice()))
    }
}
impl glue::SearchAccessor for Acc<'_> {
    fn starting_points(&self) -> impl Future<Output = ANNResult<Vec<u32>>> + Send {
        std::future::ready(Ok(vec![START]))
    }
    async fn start_point_distances<F: FnMut(u32, f32) + Send>(
        &mut self,
        mut f: F,
    ) -> ANNResult<()> {
        let d = self.dist_to(START).escalate("the start point must exist")?;
        f(START, d);
        Ok(())
    }
    async fn expand_beam<Itr, P, F>(&mut self, ids: Itr, mut pred: P, mut on: F) -> ANNResult<()>
    where
        Itr: Iterator<Item = u32> + Send,
        P: glue::HybridPredicate<u32> + Send + Sync,
        F: FnMut(u32, f32) + Send,
    {
        let mut nb = std::mem::take(&mut self.nbrs);
        for id in ids {
            self.p.get_nbrs(self.c.c(), id, &mut nb)?;
            for &n in nb.iter().filter(|i| pred.eval_mut(i)) {
                if let Some(d) = self
                    .dist_to(n)
                    .allow_transient("a deleted row has no vector")?
                {
                    on(n, d);
                }
            }
        }
        self.nbrs = nb;
        Ok(())
    }
}

type WorkingSet = workingset::Map<u32, Box<[f32]>, workingset::map::Ref<[f32]>>;
type View<'a> = workingset::map::View<'a, u32, Box<[f32]>, workingset::map::Ref<[f32]>>;

pub struct Prune<'a> {
    p: &'a SqlProvider,
    c: Ctx,
    set: WorkingSet,
    dist: <f32 as VectorRepr>::Distance,
}
impl HasId for Prune<'_> {
    type Id = u32;
}
impl glue::PruneAccessor for Prune<'_> {
    type ElementRef<'a> = &'a [f32];
    type View<'a>
        = View<'a>
    where
        Self: 'a;
    type Distance<'a>
        = <f32 as VectorRepr>::Distance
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
        let (p, c) = (self.p, self.c);
        let view = self.set.fill(itr, |i| {
            let mut b = Vec::new();
            Ok::<_, ANNError>(if p.read_vec(c.c(), i, &mut b)? {
                Some(b.into_boxed_slice())
            } else {
                None
            })
        })?;
        Ok((view, self.dist))
    }
    fn neighbors(&mut self) -> Self::Neighbors<'_> {
        Nbrs {
            p: self.p,
            c: self.c,
        }
    }
}

#[derive(Clone, Default)]
pub struct Strategy;

impl<'a> glue::SearchStrategy<'a, SqlProvider, &'a [f32]> for Strategy {
    type SearchAccessorError = Infallible;
    type SearchAccessor = Acc<'a>;
    fn search_accessor(
        &'a self,
        p: &'a SqlProvider,
        c: &'a Ctx,
        q: &'a [f32],
    ) -> Result<Acc<'a>, Infallible> {
        Ok(Acc {
            p,
            c: *c,
            dist: <f32 as VectorRepr>::query_distance(q, p.metric),
            nbrs: AdjacencyList::new(),
            buf: Vec::new(),
        })
    }
}
impl<'a> DefaultPostProcessor<'a, SqlProvider, &'a [f32]> for Strategy {
    diskann::default_post_processor!(glue::Pipeline<glue::FilterStartPoints, glue::CopyIds>);
}
impl glue::PruneStrategy<SqlProvider> for Strategy {
    type PruneAccessor<'a> = Prune<'a>;
    type PruneAccessorError = Infallible;
    fn prune_accessor<'a>(
        &'a self,
        p: &'a SqlProvider,
        c: &'a Ctx,
        capacity: usize,
    ) -> Result<Prune<'a>, Infallible> {
        let set = workingset::map::Builder::new(workingset::map::Capacity::Default).build(capacity);
        Ok(Prune {
            p,
            c: *c,
            set,
            dist: <f32 as VectorRepr>::distance(p.metric, Some(p.dim)),
        })
    }
}
impl<'a> glue::InsertStrategy<'a, SqlProvider, &'a [f32]> for Strategy {
    type SearchAccessor = Acc<'a>;
    type SearchAccessorError = Infallible;
    type PruneStrategy = Self;
    fn insert_search_accessor(
        &'a self,
        p: &'a SqlProvider,
        c: &'a Ctx,
        v: &'a [f32],
    ) -> Result<Acc<'a>, Infallible> {
        <Self as glue::SearchStrategy<SqlProvider, &[f32]>>::search_accessor(self, p, c, v)
    }
    fn prune_strategy(&self) -> Self {
        Strategy
    }
}
impl glue::InplaceDeleteStrategy<SqlProvider> for Strategy {
    type DeleteElement<'a> = &'a [f32];
    type DeleteElementGuard = Box<[f32]>;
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
        p: &'a SqlProvider,
        c: &'a Ctx,
        id: u32,
    ) -> Result<Box<[f32]>, ANNError> {
        let mut b = Vec::new();
        if !p.read_vec(c.c(), id, &mut b)? {
            return Err(ANNError::message("row to delete is not in the host table"));
        }
        Ok(b.into_boxed_slice())
    }
}

/// The handle of the prototype: the DiskANN3 index over the provider, and the search and build settings.
#[derive(Clone)]
pub struct Dk {
    ix: Arc<DiskANNIndex<SqlProvider>>,
    pub dim: usize,
    pub l_search: usize,
    pub delete_method: InplaceDeleteMethod,
}

pub struct Settings {
    pub dim: usize,
    pub metric: Metric,
    pub degree: usize,
    pub l_build: usize,
    pub own: bool,
    /// the pruning factor alpha, in thousandths (1200 is the library default)
    pub alpha_milli: usize,
}

fn index_for(s: &Settings, start: Vec<f32>) -> Result<Arc<DiskANNIndex<SqlProvider>>, ANNError> {
    let mut b = config::Builder::new(
        s.degree,
        config::MaxDegree::same(),
        s.l_build,
        s.metric.into(),
    );
    b.alpha(s.alpha_milli as f32 / 1000.0);
    let cfg = b
        .build()
        .map_err(|e| ANNError::message(format!("config: {e:?}")))?;
    let p = SqlProvider {
        dim: s.dim,
        metric: s.metric,
        max_degree: s.degree,
        start,
        own: s.own,
    };
    Ok(Arc::new(DiskANNIndex::new(cfg, p, None)))
}

fn metric_code(m: Metric) -> i64 {
    match m {
        Metric::L2 => 0,
        Metric::InnerProduct => 1,
        Metric::Cosine => 2,
        _ => 3,
    }
}
fn metric_of(i: i64) -> Metric {
    match i {
        0 => Metric::L2,
        1 => Metric::InnerProduct,
        2 => Metric::Cosine,
        _ => Metric::CosineNormalized,
    }
}

impl Dk {
    /// Make the tables (the host table must exist). `start` is the start-point vector (the mean of a sample of the vectors).
    pub fn create(c: &Connection, s: &Settings, start: &[f32]) -> Result<Dk, ANNError> {
        c.execute_batch("CREATE TABLE IF NOT EXISTS dk_meta(k TEXT PRIMARY KEY, v BLOB NOT NULL); CREATE TABLE IF NOT EXISTS dk_nbr(id INTEGER PRIMARY KEY, nb BLOB NOT NULL);").map_err(sq)?;
        if s.own {
            c.execute_batch(
                "CREATE TABLE IF NOT EXISTS dk_vec(id INTEGER PRIMARY KEY, v BLOB NOT NULL)",
            )
            .map_err(sq)?;
        }
        let sb: Vec<u8> = start.iter().flat_map(|x| x.to_le_bytes()).collect();
        for (k, v) in [
            ("dim", (s.dim as i64).to_le_bytes().to_vec()),
            ("metric", metric_code(s.metric).to_le_bytes().to_vec()),
            ("degree", (s.degree as i64).to_le_bytes().to_vec()),
            ("l_build", (s.l_build as i64).to_le_bytes().to_vec()),
            ("own", (s.own as i64).to_le_bytes().to_vec()),
            ("alpha", (s.alpha_milli as i64).to_le_bytes().to_vec()),
            ("start", sb),
        ] {
            c.execute(
                "INSERT OR REPLACE INTO dk_meta VALUES (?1, ?2)",
                params![k, v],
            )
            .map_err(sq)?;
        }
        Ok(Dk {
            ix: index_for(s, start.to_vec())?,
            dim: s.dim,
            l_search: 100,
            delete_method: InplaceDeleteMethod::TwoHopAndOneHop,
        })
    }
    /// Reopen from the tables alone: no rebuild, nothing is read but the definition and the start point.
    pub fn open(c: &Connection) -> Result<Dk, ANNError> {
        let get = |k: &str| -> Result<Vec<u8>, ANNError> {
            c.query_row("SELECT v FROM dk_meta WHERE k = ?1", params![k], |r| {
                r.get(0)
            })
            .map_err(sq)
        };
        let i = |k: &str| -> Result<i64, ANNError> {
            Ok(i64::from_le_bytes(
                get(k)?.try_into().map_err(|_| ANNError::message("meta"))?,
            ))
        };
        let s = Settings {
            dim: i("dim")? as usize,
            metric: metric_of(i("metric")?),
            degree: i("degree")? as usize,
            l_build: i("l_build")? as usize,
            alpha_milli: i("alpha")? as usize,
            own: c
                .query_row("SELECT v FROM dk_meta WHERE k = 'own'", [], |r| {
                    r.get::<_, Vec<u8>>(0)
                })
                .map(|b| b.iter().any(|x| *x != 0))
                .unwrap_or(false),
        };
        let mut start = Vec::new();
        decode(&get("start")?, &mut start);
        Ok(Dk {
            ix: index_for(&s, start)?,
            dim: s.dim,
            l_search: 100,
            delete_method: InplaceDeleteMethod::TwoHopAndOneHop,
        })
    }
    pub fn insert(&self, c: &Connection, id: u32, v: &[f32]) -> ANNResult<()> {
        let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        c.prepare_cached("INSERT INTO base(id, v) VALUES (?1, ?2)")
            .map_err(sq)?
            .execute(params![id, &b])
            .map_err(sq)?;
        if self.ix.provider().own {
            c.prepare_cached("INSERT INTO dk_vec(id, v) VALUES (?1, ?2)")
                .map_err(sq)?
                .execute(params![id, &b])
                .map_err(sq)?;
        }
        let ctx = Ctx::new(c);
        block_on(self.ix.insert(&Strategy, &ctx, &id, v))
    }
    pub fn delete(&self, c: &Connection, id: u32) -> ANNResult<()> {
        let ctx = Ctx::new(c);
        block_on(
            self.ix
                .inplace_delete(Strategy, &ctx, &id, 3, self.delete_method),
        )
    }
    /// An update is a delete and an insert of the same id (the old edges into `id` stay and now lead to the new vector).
    pub fn update(&self, c: &Connection, id: u32, v: &[f32]) -> ANNResult<()> {
        self.delete(c, id)?;
        self.insert(c, id, v)
    }
    pub fn search(&self, c: &Connection, q: &[f32], k: usize) -> ANNResult<Vec<(u32, f32)>> {
        let ctx = Ctx::new(c);
        let mut out = vec![Neighbor::<u32>::default(); k];
        let params = Knn::new(self.l_search.max(k), None)
            .map_err(|e| ANNError::message(format!("{e:?}")))?;
        let st = block_on(self.ix.search(
            params,
            &Strategy,
            &ctx,
            q,
            &mut diskann::neighbor::BackInserter::new(out.as_mut_slice()),
        ))?;
        let n = st.result_count.into_usize().min(k);
        Ok(out[..n].iter().map(|x| (*x.id(), *x.distance())).collect())
    }
    /// The sweep a host runs after deletes: drop edges to rows that are gone from every neighbour list (`drop_deleted_neighbors`).
    /// Reads every list and a row-exists check per edge. Returns the number of lists rewritten.
    pub fn sweep(&self, c: &Connection) -> ANNResult<usize> {
        self.sweep_range(c, 0, u32::MAX)
    }
    /// The same for the lists with `lo <= id < hi` (a host runs it in slices, each in one write transaction, on its own thread).
    pub fn sweep_range(&self, c: &Connection, lo: u32, hi: u32) -> ANNResult<usize> {
        let ctx = Ctx::new(c);
        let ids: Vec<u32> = c
            .prepare("SELECT id FROM dk_nbr WHERE id >= ?1 AND id < ?2")
            .map_err(sq)?
            .query_map(params![lo, hi], |r| r.get::<_, u32>(0))
            .map_err(sq)?
            .collect::<Result<_, _>>()
            .map_err(sq)?;
        let p = self.ix.provider();
        let mut changed = 0;
        let mut nb = Nbrs { p, c: ctx };
        for id in ids {
            let mut cur = AdjacencyList::new();
            p.get_nbrs(c, id, &mut cur)?;
            let before = cur.len();
            let mut keep: Vec<u32> = Vec::with_capacity(cur.len());
            for n in cur.iter().copied() {
                if p.exists(c, n)? {
                    keep.push(n);
                }
            }
            if !p.exists(c, id)? {
                block_on(provider::NeighborAccessorMut::set_neighbors(
                    &mut nb,
                    id,
                    &[],
                ))?;
                changed += 1;
            } else if keep.len() != before {
                block_on(provider::NeighborAccessorMut::set_neighbors(
                    &mut nb, id, &keep,
                ))?;
                changed += 1;
            }
        }
        Ok(changed)
    }
}
