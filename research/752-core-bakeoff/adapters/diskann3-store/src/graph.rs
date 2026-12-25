//! The provider: the accessor traits of the crate `diskann` over [`Store`], and the three operations (insert, delete, search) with the library's own
//! algorithms. The shape of the accessors (which trait does what, the element wrapper of the prune view, the truncating append) follows
//! `diskann-inmem` of DiskANN (Copyright (c) Microsoft Corporation, MIT license, see THIRD_PARTY.md); the code here is written against the store
//! of this crate.

use crate::changes::Changes;
use crate::log::Log;
use crate::store::{FROZEN, LIVE, RETIRED, START, Store};
use diskann::graph::adjacencylist::Empty;
use diskann::graph::algorithms::{inplace_delete, insert};
use diskann::graph::glue::{self, HybridPredicate};
use diskann::graph::search::Knn;
use diskann::graph::search_output_buffer::IdDistance;
use diskann::graph::{self, AdjacencyList, SearchOutputBuffer, workingset};
use diskann::neighbor::Neighbor;
use diskann::{ANNError, ANNResult};
use diskann_quantization::bits::{Representation, Unsigned};
use diskann_quantization::scalar::{
    CompensatedCosineNormalized, CompensatedSquaredL2, CompensatedVector, CompensatedVectorRef,
    MutCompensatedVectorRef, ScalarQuantizer,
};
use diskann_quantization::{AsFunctor, CompressInto, distances};
use diskann_utils::{Reborrow, ReborrowMut};
use diskann_vector::DistanceFunction;
use std::collections::HashMap;
use std::future::Future;
use std::num::NonZeroUsize;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Waker};

const BITS: usize = 8;
/// How many codes ahead the beam expansion prefetches (the value of `diskann-inmem`).
const LOOKAHEAD: usize = 12;
/// Replacements of the in-place delete (the value of `diskann-inmem`).
const REPLACEMENTS: NonZeroUsize = NonZeroUsize::new(3).unwrap();

const _: fn() = || {
    fn check<T: Representation<BITS>>() {}
    check::<Unsigned>();
};

pub fn code_bytes(dim: usize) -> usize {
    CompensatedVector::<BITS>::canonical_bytes(dim)
}

/// 8-bit scalar codes and the distance between them.
pub struct Coder {
    pub quantizer: ScalarQuantizer,
    pub cosine: bool,
    l2: CompensatedSquaredL2,
    cos: CompensatedCosineNormalized,
}

fn err<E: std::fmt::Display>(e: E) -> ANNError {
    ANNError::message(e.to_string())
}

impl Coder {
    pub fn new(quantizer: ScalarQuantizer, cosine: bool) -> Self {
        let l2: CompensatedSquaredL2 = quantizer.as_functor();
        let cos: CompensatedCosineNormalized = quantizer.as_functor();
        Self {
            quantizer,
            cosine,
            l2,
            cos,
        }
    }

    pub fn dim(&self) -> usize {
        self.quantizer.dim()
    }

    pub fn encode(&self, out: &mut [u8], v: &[f32]) -> ANNResult<()> {
        if v.len() != self.dim() {
            return Err(ANNError::message("wrong dimension"));
        }
        let code = MutCompensatedVectorRef::<BITS>::from_canonical_back_mut(out, self.dim())
            .map_err(err)?;
        self.quantizer.compress_into(v, code).map_err(err)?;
        Ok(())
    }

    pub fn query(&self, v: &[f32]) -> ANNResult<CompensatedVector<BITS>> {
        if v.len() != self.dim() {
            return Err(ANNError::message("wrong dimension"));
        }
        let mut q = CompensatedVector::<BITS>::new_boxed(self.dim());
        self.quantizer
            .compress_into(v, q.reborrow_mut())
            .map_err(err)?;
        Ok(q)
    }

    #[inline]
    fn between(
        &self,
        x: CompensatedVectorRef<'_, BITS>,
        y: CompensatedVectorRef<'_, BITS>,
    ) -> Option<f32> {
        let d: distances::Result<f32> = if self.cosine {
            self.cos.evaluate_similarity(x, y)
        } else {
            self.l2.evaluate_similarity(x, y)
        };
        d.ok()
    }

    /// A code that does not have the layout of one is the farthest there is (codes are checked at load and written by [`Coder::encode`]).
    #[inline]
    fn code<'a>(&self, c: &'a [u8]) -> Option<CompensatedVectorRef<'a, BITS>> {
        CompensatedVectorRef::<BITS>::from_canonical_back(c, self.dim()).ok()
    }
}

/// The index: the store, the codes, the graph settings, and the map from the caller's id to the slot.
pub struct Graph {
    pub store: Store,
    pub coder: Coder,
    pub config: graph::Config,
    pub ids: parking_lot::Mutex<HashMap<u64, u32>>,
    /// Writes hold it for reading (builds insert in parallel), a save for writing. Searches never take it.
    pub writes: parking_lot::RwLock<()>,
    pub changes: Option<Changes>,
    /// The redo log, after a save or a load with `"log": true` (one writer).
    pub log: parking_lot::Mutex<Option<Log>>,
    /// A log write failed: the log lacks an operation that the graph has, so writes are refused until a save.
    pub log_broken: AtomicBool,
}

/// Every future of a provider that works in memory is ready at the first poll.
fn now<F: Future>(f: F) -> ANNResult<F::Output> {
    match pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(x) => Ok(x),
        Poll::Pending => Err(ANNError::message("an in-memory future was not ready")),
    }
}

impl Graph {
    fn search_accessor<'a>(&'a self, v: &[f32]) -> ANNResult<Search<'a>> {
        Ok(Search {
            ix: self,
            query: self.coder.query(v)?,
            list: Vec::with_capacity(self.store.max_degree),
        })
    }

    fn list_written(&self, slot: u32, changed: bool) {
        if let Some(c) = &self.changes {
            c.list_written(slot, changed);
        }
        if changed && let Some(l) = self.log.lock().as_mut() {
            l.dirty.insert(slot);
        }
    }

    fn logged(&self, slot: u32, id: u64, add: bool) -> ANNResult<()> {
        if let Some(l) = self.log.lock().as_mut() {
            let code = add.then(|| self.store.code(slot)).flatten();
            let done = l.append(&self.store, slot, id, code);
            // the graph already has the operation, so it succeeds for the caller; the writes after it are refused
            if done.is_err() {
                self.log_broken.store(true, Ordering::SeqCst);
            }
        }
        Ok(())
    }

    /// The graph has a change that the log lacks: writes are refused until a save.
    fn lose_log(&self) {
        if self.log.lock().is_some() {
            self.log_broken.store(true, Ordering::SeqCst);
        }
    }

    fn writable(&self) -> ANNResult<()> {
        if self.log_broken.load(Ordering::SeqCst) {
            return Err(ANNError::message(
                "a write of the redo log failed: save the index before writing on",
            ));
        }
        Ok(())
    }

    /// `v` is prepared (unit length for cosine). The caller has checked that `id` is not live. `Ok(false)`: the index is full.
    pub fn insert(&self, id: u64, v: &[f32]) -> ANNResult<bool> {
        let _w = self.writes.read();
        self.writable()?;
        // before the guard: our own reader count would keep `acquire` from advancing the epoch to free the slots just retired
        let Some(slot) = self.store.acquire() else {
            return Ok(false);
        };
        let _g = self.store.epochs.enter();
        let done = (|| {
            // SAFETY: the slot came from `acquire` and is not published yet
            self.coder.encode(unsafe { self.store.code_mut(slot) }, v)?;
            self.store.set_id(slot, id);
            self.ids.lock().insert(id, slot);
            self.store.set_state(slot, LIVE);
            if let Some(c) = &self.changes {
                c.code_written();
            }
            let mut access = Insert {
                search: self.search_accessor(v)?,
                prune: Prune { ix: self },
            };
            now(insert::insert(&mut access, &self.config, slot))?
        })();
        if done.is_err() {
            self.ids.lock().remove(&id);
            self.store.set_state(slot, RETIRED);
            self.store.retire(slot);
        }
        if done.is_err() {
            self.lose_log();
        }
        done?;
        self.logged(slot, id, true)?;
        Ok(true)
    }

    /// The library's in-place delete (two hops, 3 replacements). `Ok(false)`: the id is not there.
    pub fn delete(&self, id: u64) -> ANNResult<bool> {
        let _w = self.writes.read();
        self.writable()?;
        let _g = self.store.epochs.enter();
        let Some(slot) = self.ids.lock().remove(&id) else {
            return Ok(false);
        };
        // not readable from here on: no search that starts now returns it, and the repair does not link to it
        self.store.set_state(slot, RETIRED);
        let mut access = Delete {
            prune: Prune { ix: self },
        };
        let kind = inplace_delete::TwoHopAndOneHop {
            replacements: REPLACEMENTS,
        };
        let mut workspace = inplace_delete::Workspace::new();
        let done = now(workspace.two_hop_and_one_hop(&mut access, &kind, &self.config, slot));
        self.store.retire(slot);
        if !matches!(done, Ok(Ok(_))) {
            self.lose_log();
        }
        done??;
        self.logged(slot, id, false)?;
        Ok(true)
    }

    pub fn search(&self, v: &[f32], knn: Knn, ids: &mut [u64], d: &mut [f32]) -> ANNResult<usize> {
        let _g = self.store.epochs.enter();
        let mut accessor = self.search_accessor(v)?;
        let mut out = IdDistance::new(ids, d);
        now(<Knn as graph::Search<u32>>::search(
            knn,
            &mut accessor,
            Translate,
            &mut out,
        ))??;
        Ok(out.current_len())
    }

    /// One epoch advance; returns the slots that became free.
    /// One epoch advance: the slots that became free, and whether there was work (the same as the plain adapter's: the epoch moved and removed
    /// slots still wait, or slots became free). Searches that hold the epoch back are not work, so a caller sleeps instead of spinning.
    pub fn reclaim(&self) -> (usize, bool) {
        let mut free = self.store.free.lock();
        let before = self.store.epochs.current();
        let n = self.store.advance(&mut free);
        let moved = self.store.epochs.current() != before;
        let waiting = !free.current.is_empty() || !free.previous.is_empty();
        (n, n > 0 || (moved && waiting))
    }
}

pub struct Search<'a> {
    ix: &'a Graph,
    query: CompensatedVector<BITS>,
    list: Vec<u32>,
}

impl Search<'_> {
    #[inline]
    fn distance(&self, slot: u32) -> Option<f32> {
        let code = self.ix.coder.code(self.ix.store.code(slot)?)?;
        self.ix.coder.between(self.query.reborrow(), code)
    }

    fn expand<I, P, F>(&mut self, ids: I, pred: &mut P, mut found: F)
    where
        I: Iterator<Item = u32>,
        P: HybridPredicate<u32>,
        F: FnMut(u32, f32),
    {
        let store = &self.ix.store;
        let mut list = std::mem::take(&mut self.list);
        for i in ids {
            store.links(i, &mut list);
            list.retain(|x| pred.eval_mut(x) && (*x as usize) < store.slots);
            for &ahead in list.iter().take(LOOKAHEAD) {
                store.prefetch(ahead);
            }
            for (j, &x) in list.iter().enumerate() {
                if let Some(&ahead) = list.get(j + LOOKAHEAD) {
                    store.prefetch(ahead);
                }
                if let Some(d) = self.distance(x) {
                    found(x, d);
                }
            }
        }
        self.list = list;
    }
}

impl diskann::HasId for Search<'_> {
    type Id = u32;
}

impl glue::SearchAccessor for Search<'_> {
    fn starting_points(&mut self) -> impl Future<Output = ANNResult<Vec<u32>>> + Send {
        std::future::ready(Ok(vec![START]))
    }

    fn start_point_distances<F>(&mut self, mut f: F) -> impl Future<Output = ANNResult<()>> + Send
    where
        F: FnMut(u32, f32) + Send,
    {
        let r = match self.distance(START) {
            Some(d) => {
                f(START, d);
                Ok(())
            }
            None => Err(ANNError::message("no start point")),
        };
        std::future::ready(r)
    }

    fn expand_beam<Itr, P, F>(
        &mut self,
        ids: Itr,
        mut pred: P,
        on_neighbors: F,
    ) -> impl Future<Output = ANNResult<()>> + Send
    where
        Itr: Iterator<Item = u32> + Send,
        P: HybridPredicate<u32> + Send + Sync,
        F: FnMut(u32, f32) + Send,
    {
        self.expand(ids, &mut pred, on_neighbors);
        std::future::ready(Ok(()))
    }

    fn max_degree_hint(&self) -> Option<NonZeroUsize> {
        NonZeroUsize::new(self.ix.store.max_degree)
    }
}

/// From slots to the caller's ids: the start point and deleted slots are left out.
#[derive(Clone, Copy)]
struct Translate;

impl<'a> glue::SearchPostProcess<Search<'a>, u64> for Translate {
    type Error = ANNError;

    fn post_process<I, B>(
        &self,
        accessor: &mut Search<'a>,
        candidates: I,
        output: &mut B,
    ) -> impl Future<Output = ANNResult<usize>> + Send
    where
        I: Iterator<Item = Neighbor<u32>> + Send,
        B: SearchOutputBuffer<u64> + Send + ?Sized,
    {
        let store = &accessor.ix.store;
        let before = output.current_len();
        for n in candidates {
            let slot = *n.id();
            if store.state(slot) != LIVE {
                continue;
            }
            if !output
                .push(Neighbor::new(store.id(slot), *n.distance()))
                .is_available()
            {
                break;
            }
        }
        std::future::ready(Ok(output.current_len() - before))
    }
}

pub struct Prune<'a> {
    ix: &'a Graph,
}

/// A code, as the prune view hands it out.
#[derive(Clone, Copy)]
pub struct Element<'a>(&'a [u8]);

impl<'a> Reborrow<'a> for Element<'_> {
    type Target = Element<'a>;
    fn reborrow(&'a self) -> Self::Target {
        Element(self.0)
    }
}

pub struct Between<'a>(&'a Coder);

impl DistanceFunction<Element<'_>, Element<'_>, f32> for Between<'_> {
    #[inline]
    fn evaluate_similarity(&self, x: Element<'_>, y: Element<'_>) -> f32 {
        let c = self.0;
        match (c.code(x.0), c.code(y.0)) {
            (Some(x), Some(y)) => c.between(x, y).unwrap_or(f32::MAX),
            _ => f32::MAX,
        }
    }
}

impl diskann::HasId for Prune<'_> {
    type Id = u32;
}

impl glue::PruneAccessor for Prune<'_> {
    type Neighbors<'a>
        = Self
    where
        Self: 'a;
    type ElementRef<'a> = Element<'a>;
    type View<'a>
        = &'a Self
    where
        Self: 'a;
    type Distance<'a>
        = Between<'a>
    where
        Self: 'a;

    fn neighbors(&mut self) -> impl std::borrow::BorrowMut<Self> + Send {
        self
    }

    async fn fill<'a, Itr>(&'a mut self, _itr: Itr) -> ANNResult<(&'a Self, Between<'a>)>
    where
        Itr: ExactSizeIterator<Item = u32> + Clone + Send + Sync,
    {
        let coder = &self.ix.coder;
        Ok((self, Between(coder)))
    }
}

impl workingset::View<u32> for &Prune<'_> {
    type ElementRef<'a> = Element<'a>;
    type Element<'a>
        = Element<'a>
    where
        Self: 'a;

    fn get(&self, id: u32) -> Option<Element<'_>> {
        self.ix.store.code(id).map(Element)
    }
}

impl glue::NeighborAccessor for Prune<'_> {
    fn get_neighbors(
        &mut self,
        id: u32,
        neighbors: Empty<'_, u32>,
    ) -> impl Future<Output = ANNResult<()>> + Send {
        let mut list = Vec::new();
        self.ix.store.links(id, &mut list);
        let out = neighbors.take();
        let mut to = out.resize(list.len());
        to.copy_from_slice(&list);
        to.finish(list.len());
        std::future::ready(Ok(()))
    }
}

impl glue::NeighborAccessorMut for Prune<'_> {
    fn set_neighbors(
        &mut self,
        id: u32,
        neighbors: &[u32],
    ) -> impl Future<Output = ANNResult<()>> + Send {
        let w = self.ix.store.write_links(id, neighbors, true);
        self.ix.list_written(id, w.changed);
        std::future::ready(Ok(()))
    }

    /// Appends what fits: the list can have changed since the library read it.
    fn append_vector(
        &mut self,
        id: u32,
        neighbors: &[u32],
    ) -> impl Future<Output = ANNResult<()>> + Send {
        let w = self.ix.store.write_links(id, neighbors, false);
        self.ix.list_written(id, w.changed);
        std::future::ready(Ok(()))
    }
}

struct Insert<'a> {
    search: Search<'a>,
    prune: Prune<'a>,
}

impl diskann::HasId for Insert<'_> {
    type Id = u32;
}

impl<'a> insert::Access for Insert<'a> {
    type SearchAccessor<'x>
        = Search<'a>
    where
        Self: 'x;
    type PruneAccessor<'x>
        = Prune<'a>
    where
        Self: 'x;

    fn search_accessor(&mut self) -> impl std::borrow::BorrowMut<Search<'a>> + Send {
        &mut self.search
    }

    fn prune_accessor(&mut self) -> impl std::borrow::BorrowMut<Prune<'a>> + Send {
        &mut self.prune
    }
}

struct Delete<'a> {
    prune: Prune<'a>,
}

impl diskann::HasId for Delete<'_> {
    type Id = u32;
}

impl<'a> inplace_delete::Access for Delete<'a> {
    type PruneAccessor<'x>
        = Prune<'a>
    where
        Self: 'x;

    fn prune_accessor(&mut self) -> impl std::borrow::BorrowMut<Prune<'a>> + Send {
        &mut self.prune
    }

    fn keep_live(
        &mut self,
        ids: &mut AdjacencyList<u32>,
    ) -> impl Future<Output = ANNResult<()>> + Send {
        let store = &self.prune.ix.store;
        ids.retain(|i| store.readable(*i));
        std::future::ready(Ok(()))
    }
}

/// The start point is never a result and never a slot to reclaim.
pub fn freeze_start(graph: &Graph, v: &[f32]) -> ANNResult<()> {
    // SAFETY: the graph is not shared yet
    graph
        .coder
        .encode(unsafe { graph.store.code_mut(START) }, v)?;
    graph.store.set_state(START, FROZEN);
    Ok(())
}
