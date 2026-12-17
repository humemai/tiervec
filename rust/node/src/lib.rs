//! The Node.js binding of the tiervec Rust build (napi-rs). A thin layer over the core crate: classes `FlatIndex`, `IvfIndex` and
//! `TieredIndex`. Nothing here is a second implementation.
//!
//! A vector is a `Float32Array` or an array of numbers. An id is a JavaScript number and must be a safe integer (at most 2^53 - 1 in
//! absolute value); the Java build uses 64-bit ids, which this binding takes only in that range. A hit is `{ id, score }`, best first, and a
//! score is higher for a better match under every metric. A filter is a function `(id) => boolean`. Calls run on the calling thread, except
//! `awaitIdle` and `awaitCapacity`, which wait on the thread pool and return a promise.

#![deny(clippy::all)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use napi::bindgen_prelude::*;
use napi_derive::napi;
use tiervec::{
    Config, Error as CoreError, FlatIndex as CoreFlat, Health, IdFilter, IvfIndex as CoreIvf,
    IvfParams, MergeWorker, Metric, Quant, Scratch, SearchParams, Sq8Kernel, SumOrder,
    TieredIndex as CoreTier,
};

fn err(e: CoreError) -> napi::Error {
    napi::Error::new(Status::GenericFailure, e.to_string())
}

fn bad(message: String) -> napi::Error {
    napi::Error::new(Status::InvalidArg, message)
}

fn metric_of(s: &str) -> Result<Metric> {
    match s.to_ascii_lowercase().as_str() {
        "cosine" => Ok(Metric::Cosine),
        "dot" => Ok(Metric::Dot),
        "l2" => Ok(Metric::L2),
        _ => Err(bad(format!(
            "unknown metric '{s}': use 'cosine', 'dot' or 'l2'"
        ))),
    }
}

fn quant_of(s: &str) -> Result<Quant> {
    match s.to_ascii_lowercase().as_str() {
        "none" => Ok(Quant::None),
        "sq8" => Ok(Quant::Sq8),
        "binary" => Ok(Quant::Binary),
        _ => Err(bad(format!(
            "unknown quant '{s}': use 'none', 'sq8' or 'binary'"
        ))),
    }
}

fn sq8_of(s: &str) -> Result<Sq8Kernel> {
    match s.to_ascii_lowercase().as_str() {
        "i8" => Ok(Sq8Kernel::I8),
        "f8" => Ok(Sq8Kernel::F8),
        "f8x4" => Ok(Sq8Kernel::F8x4),
        "block" => Ok(Sq8Kernel::Block),
        _ => Err(bad(format!(
            "unknown SQ8 kernel '{s}': use 'i8', 'f8', 'f8x4' or 'block'"
        ))),
    }
}

/// a vector from a `Float32Array` or an array of numbers
fn vector(v: Either<Float32Array, Vec<f64>>) -> Vec<f32> {
    match v {
        Either::A(a) => a.to_vec(),
        Either::B(b) => b.into_iter().map(|x| x as f32).collect(),
    }
}

const MAX_SAFE: i64 = (1 << 53) - 1;

/// An id from a JavaScript number: finite, whole and a safe integer. (napi would cut `1.5` to 1 and read `NaN` as 0 if the argument were an
/// `i64`, so the argument is taken as `f64`.)
fn id_of(x: f64) -> Result<i64> {
    if !x.is_finite() || x.fract() != 0.0 || x.abs() > MAX_SAFE as f64 {
        return Err(bad(format!("id {x} is not a safe integer")));
    }
    Ok(x as i64)
}

thread_local! {
    /// The indexes (by address) whose filter callback runs on this thread. A call into any tiervec index from there is refused: it could
    /// wait for a lock that a search holds, on this index or, crossed with another thread, on another one.
    static IN_FILTER: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// Marks an index as inside a filter callback on this thread until it is dropped.
struct FilterScope(usize);

impl FilterScope {
    fn enter<T>(addr: *const T) -> FilterScope {
        let a = addr as usize;
        IN_FILTER.with(|v| v.borrow_mut().push(a));
        FilterScope(a)
    }
}

impl Drop for FilterScope {
    fn drop(&mut self) {
        IN_FILTER.with(|v| {
            let mut v = v.borrow_mut();
            if let Some(i) = v.iter().rposition(|a| *a == self.0) {
                v.remove(i);
            }
        });
    }
}

/// Throws when this thread is inside a filter callback of any index. A filter runs under the read lock of its index, so a call into another
/// index could wait for that index's write lock while a filter of the other one waits for this one (issue #676).
fn not_in_filter<T>(_addr: *const T) -> Result<()> {
    if IN_FILTER.with(|v| !v.borrow().is_empty()) {
        return Err(bad(
            "an index cannot be used from inside a filter callback".to_string()
        ));
    }
    Ok(())
}

/// Throws when a file holds an id that a JavaScript number cannot carry exactly. The layout is the one of `HMFLAT01` (see `FlatIndex.serialize`).
fn check_flat_ids(b: &[u8]) -> Result<()> {
    if b.len() < 37 || b[0..8] != *b"HMFLAT01" {
        return Ok(()); // the loader names the problem
    }
    let dim = i32::from_be_bytes([b[12], b[13], b[14], b[15]]);
    let n = i32::from_be_bytes([b[33], b[34], b[35], b[36]]);
    if dim < 0 || n < 0 {
        return Ok(());
    }
    let (dim, n) = (dim as usize, n as usize);
    let mut at = 37 + if b[32] != 0 { 4 * dim } else { 0 };
    let rec = 8 + 4 * dim;
    for _ in 0..n {
        if at + 8 > b.len() {
            break;
        }
        let id = i64::from_be_bytes(b[at..at + 8].try_into().expect("8 bytes"));
        if id.abs() > MAX_SAFE {
            return Err(bad(format!(
                "the file holds the id {id}, which is not a safe integer: this binding takes ids up to 2^53 - 1"
            )));
        }
        at += rec;
    }
    Ok(())
}

/// One answer of a search.
#[napi(object)]
pub struct Hit {
    pub id: i64,
    pub score: f64,
}

fn hits(h: Vec<tiervec::Hit>) -> Result<Vec<Hit>> {
    h.into_iter()
        .map(|h| {
            if h.id.abs() > MAX_SAFE {
                return Err(bad(format!("the answer id {} is not a safe integer", h.id)));
            }
            Ok(Hit {
                id: h.id,
                score: f64::from(h.score),
            })
        })
        .collect()
}

/// A JavaScript function as an allowed-id filter. An exception that it throws stops the answering (nothing more is allowed) and is thrown
/// by the search.
struct JsFilter<'a> {
    f: Function<'a, i64, bool>,
    error: RefCell<Option<napi::Error>>,
}

impl<'a> JsFilter<'a> {
    fn new(f: Function<'a, i64, bool>) -> Self {
        JsFilter {
            f,
            error: RefCell::new(None),
        }
    }

    fn finish(&self) -> Result<()> {
        match self.error.borrow_mut().take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

impl IdFilter for JsFilter<'_> {
    fn allows(&self, id: i64) -> bool {
        if self.error.borrow().is_some() {
            return false;
        }
        if id.abs() > MAX_SAFE {
            *self.error.borrow_mut() = Some(bad(format!("the id {id} is not a safe integer")));
            return false;
        }
        match self.f.call(id) {
            Ok(b) => b,
            Err(e) => {
                *self.error.borrow_mut() = Some(e);
                false
            }
        }
    }
}

/// A flat index: an exact scan, or a scan on SQ8 or binary codes with an fp32 rerank.
#[napi]
pub struct FlatIndex {
    inner: CoreFlat,
}

#[napi]
impl FlatIndex {
    /// `metric`: 'cosine', 'dot' or 'l2' (default); `quant`: 'none' (default), 'sq8' or 'binary'; `rerank` 0 is the default factor; `sq8`:
    /// 'i8', 'f8', 'f8x4' (default) or 'block'.
    #[napi(constructor)]
    pub fn new(
        dim: u32,
        metric: Option<String>,
        quant: Option<String>,
        rerank: Option<u32>,
        sq8: Option<String>,
    ) -> Result<Self> {
        let inner = CoreFlat::with_options(
            dim as usize,
            metric_of(metric.as_deref().unwrap_or("l2"))?,
            quant_of(quant.as_deref().unwrap_or("none"))?,
            rerank.unwrap_or(0) as usize,
            sq8_of(sq8.as_deref().unwrap_or("f8x4"))?,
            SumOrder::jvm_default(),
        )
        .map_err(err)?;
        Ok(FlatIndex { inner })
    }

    #[napi(getter)]
    pub fn dim(&self) -> u32 {
        self.inner.dim() as u32
    }

    #[napi(getter)]
    pub fn size(&self) -> Result<u32> {
        not_in_filter(&self.inner)?;
        Ok(self.inner.size() as u32)
    }

    /// Adds a vector; the second add of an id replaces its vector.
    #[napi]
    pub fn add(&self, id: f64, vector_: Either<Float32Array, Vec<f64>>) -> Result<()> {
        not_in_filter(&self.inner)?;
        self.inner.add(id_of(id)?, &vector(vector_)).map_err(err)
    }

    /// Takes an id out; true when it was live.
    #[napi]
    pub fn delete(&self, id: f64) -> Result<bool> {
        not_in_filter(&self.inner)?;
        Ok(self.inner.delete(id_of(id)?))
    }

    /// The top `k`, best first. `filter` is a function `(id) => boolean`.
    #[napi]
    pub fn search<'a>(
        &self,
        query: Either<Float32Array, Vec<f64>>,
        k: u32,
        filter: Option<Function<'a, i64, bool>>,
    ) -> Result<Vec<Hit>> {
        not_in_filter(&self.inner)?;
        let q = vector(query);
        let jf = filter.map(JsFilter::new);
        let _scope = FilterScope::enter(&self.inner);
        let found = self
            .inner
            .search(&q, k as usize, jf.as_ref().map(|f| f as &dyn IdFilter))
            .map_err(err)?;
        if let Some(f) = &jf {
            f.finish()?;
        }
        hits(found)
    }

    /// Repacks the live vectors.
    #[napi]
    pub fn compact(&self) -> Result<()> {
        not_in_filter(&self.inner)?;
        self.inner.compact();
        Ok(())
    }

    /// Writes the index in the file format of `FlatIndex.serialize` of the Java build.
    #[napi]
    pub fn save(&self, path: String) -> Result<()> {
        not_in_filter(&self.inner)?;
        let file = std::fs::File::create(&path)
            .map_err(|e| napi::Error::new(Status::GenericFailure, format!("{path}: {e}")))?;
        self.inner
            .serialize(std::io::BufWriter::new(file))
            .map_err(err)
    }

    /// Reads a file that `save` or `FlatIndex.serialize` wrote.
    #[napi(factory)]
    pub fn load(path: String) -> Result<Self> {
        let file = std::fs::File::open(&path)
            .map_err(|e| napi::Error::new(Status::GenericFailure, format!("{path}: {e}")))?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut std::io::BufReader::new(file), &mut bytes)
            .map_err(|e| napi::Error::new(Status::GenericFailure, format!("{path}: {e}")))?;
        check_flat_ids(&bytes)?;
        let inner = CoreFlat::load(&bytes[..]).map_err(err)?;
        Ok(FlatIndex { inner })
    }
}

/// The settings of an IVF index (all optional).
#[napi(object)]
pub struct IvfOptions {
    pub quant: Option<String>,
    pub nlist: Option<u32>,
    pub nprobe: Option<u32>,
    pub train_at: Option<u32>,
    pub rerank_factor: Option<u32>,
    pub overlap: Option<u32>,
    pub seed: Option<i64>,
    pub threads: Option<u32>,
}

/// An IVF index: k-means centroids, one list per centroid, a search probes the nearest `nprobe` lists. It trains itself when the live
/// count reaches `trainAt` (2000).
#[napi]
pub struct IvfIndex {
    inner: CoreIvf,
}

#[napi]
impl IvfIndex {
    #[napi(constructor)]
    pub fn new(dim: u32, metric: Option<String>, options: Option<IvfOptions>) -> Result<Self> {
        let mut p = IvfParams::default();
        if let Some(o) = options {
            if let Some(q) = o.quant {
                p.quant = quant_of(&q)?;
            }
            if let Some(v) = o.nlist {
                p.nlist = v as usize;
            }
            if let Some(v) = o.nprobe {
                p.nprobe = v as usize;
            }
            if let Some(v) = o.train_at {
                p.train_at = v as usize;
            }
            if let Some(v) = o.rerank_factor {
                p.rerank_factor = v as usize;
            }
            if let Some(v) = o.overlap {
                p.overlap = v as usize;
            }
            if let Some(v) = o.seed {
                p.seed = v;
            }
            if let Some(v) = o.threads
                && v > 0
            {
                p.threads = v as usize;
            }
        }
        let inner = CoreIvf::new(
            dim as usize,
            metric_of(metric.as_deref().unwrap_or("l2"))?,
            p,
            SumOrder::jvm_default(),
        )
        .map_err(err)?;
        Ok(IvfIndex { inner })
    }

    #[napi(getter)]
    pub fn dim(&self) -> u32 {
        self.inner.dim() as u32
    }

    #[napi(getter)]
    pub fn size(&self) -> Result<u32> {
        not_in_filter(&self.inner)?;
        Ok(self.inner.size() as u32)
    }

    /// The number of lists (0 until the index is trained).
    #[napi(getter)]
    pub fn nlist(&self) -> Result<u32> {
        not_in_filter(&self.inner)?;
        Ok(self.inner.nlist() as u32)
    }

    #[napi]
    pub fn add(&self, id: f64, vector_: Either<Float32Array, Vec<f64>>) -> Result<()> {
        not_in_filter(&self.inner)?;
        self.inner.add(id_of(id)?, &vector(vector_)).map_err(err)
    }

    #[napi]
    pub fn delete(&self, id: f64) -> Result<bool> {
        not_in_filter(&self.inner)?;
        Ok(self.inner.delete(id_of(id)?))
    }

    /// The top `k`, best first; `nprobe` 0 or missing is the configured default.
    #[napi]
    pub fn search<'a>(
        &self,
        query: Either<Float32Array, Vec<f64>>,
        k: u32,
        filter: Option<Function<'a, i64, bool>>,
        nprobe: Option<u32>,
    ) -> Result<Vec<Hit>> {
        not_in_filter(&self.inner)?;
        let q = vector(query);
        let jf = filter.map(JsFilter::new);
        let _scope = FilterScope::enter(&self.inner);
        let found = self
            .inner
            .search(
                &q,
                k as usize,
                jf.as_ref().map(|f| f as &dyn IdFilter),
                nprobe.unwrap_or(0) as usize,
            )
            .map_err(err)?;
        if let Some(f) = &jf {
            f.finish()?;
        }
        hits(found)
    }

    /// Runs k-means again on the current vectors and publishes new lists.
    #[napi]
    pub fn retrain(&self) -> Result<()> {
        not_in_filter(&self.inner)?;
        self.inner.retrain();
        Ok(())
    }

    #[napi]
    pub fn compact(&self) -> Result<()> {
        not_in_filter(&self.inner)?;
        self.inner.compact();
        Ok(())
    }
}

fn config_of(config: Option<HashMap<String, String>>) -> Result<Config> {
    match config {
        None => Ok(Config::defaults()),
        Some(m) => Config::from_map(m).map_err(err),
    }
}

/// A wait in milliseconds: not negative and not NaN; a value too large for a `Duration` is a wait without a deadline.
fn timeout_of(ms: f64) -> Result<Duration> {
    if ms.is_nan() || ms < 0.0 {
        return Err(bad(format!(
            "timeout {ms} must be a number of milliseconds, 0 or more"
        )));
    }
    Ok(Duration::try_from_secs_f64(ms / 1000.0).unwrap_or(Duration::MAX))
}

/// A timed wait of a tier (`awaitIdle`, `awaitCapacity`), run on the libuv thread pool.
pub struct Wait {
    tier: Arc<CoreTier>,
    timeout: Duration,
    for_room: bool,
}

impl Task for Wait {
    type Output = bool;
    type JsValue = bool;

    fn compute(&mut self) -> Result<bool> {
        Ok(if self.for_room {
            self.tier.await_capacity(self.timeout)
        } else {
            self.tier.await_idle(self.timeout)
        })
    }

    fn resolve(&mut self, _env: Env, output: bool) -> Result<bool> {
        Ok(output)
    }
}

/// A tiered index: a flat tail, graph segments, seal, merge and checkpoint, in the directory format of the Java build.
#[napi]
pub struct TieredIndex {
    // shared so that the waits can run as tasks of the thread pool, which need an owner of their own
    inner: Arc<CoreTier>,
    // a standalone tier seals and merges only through its own worker thread; `close` stops it
    worker: Mutex<Option<MergeWorker>>,
}

/// How often the worker of a tier looks for due work when nothing wakes it: a write that fills the tail wakes it at once, so this only
/// bounds the delay of a tail that turns old and of a retry after a failed step.
const WORKER_PERIOD: Duration = Duration::from_millis(100);

impl TieredIndex {
    fn with_worker(tier: CoreTier) -> Self {
        let inner = Arc::new(tier);
        let worker = inner.spawn_merge_worker(WORKER_PERIOD);
        TieredIndex {
            inner,
            worker: Mutex::new(Some(worker)),
        }
    }
}

#[napi]
impl TieredIndex {
    /// An empty tier in memory. `config` holds the keys of the Java `Config` text form (`{ 'graph.efSearch': '100' }`).
    #[napi(factory)]
    pub fn create(
        dim: u32,
        metric: Option<String>,
        config: Option<HashMap<String, String>>,
    ) -> Result<Self> {
        let inner = CoreTier::create(
            dim as usize,
            metric_of(metric.as_deref().unwrap_or("l2"))?,
            config_of(config)?,
        )
        .map_err(err)?;
        Ok(TieredIndex::with_worker(inner))
    }

    /// Opens the newest valid generation of a directory, taking its lock until `close`.
    #[napi(factory)]
    pub fn open(path: String, config: Option<HashMap<String, String>>) -> Result<Self> {
        let inner = CoreTier::open(path, config_of(config)?).map_err(err)?;
        Ok(TieredIndex::with_worker(inner))
    }

    #[napi(getter)]
    pub fn dim(&self) -> u32 {
        self.inner.dim() as u32
    }

    #[napi(getter)]
    pub fn size(&self) -> Result<u32> {
        not_in_filter(&self.inner)?;
        Ok(self.inner.len() as u32)
    }

    #[napi(getter)]
    pub fn segment_count(&self) -> Result<u32> {
        not_in_filter(&self.inner)?;
        Ok(self.inner.segment_count() as u32)
    }

    #[napi]
    pub fn add(&self, id: f64, vector_: Either<Float32Array, Vec<f64>>) -> Result<()> {
        not_in_filter(&self.inner)?;
        self.inner.add(id_of(id)?, &vector(vector_)).map_err(err)
    }

    #[napi]
    pub fn delete(&self, id: f64) -> Result<bool> {
        not_in_filter(&self.inner)?;
        self.inner.delete(id_of(id)?).map_err(err)
    }

    /// The top `k` with a beam of `ef` (0 or missing: the beam of the configuration), best first.
    #[napi]
    pub fn search<'a>(
        &self,
        query: Either<Float32Array, Vec<f64>>,
        k: u32,
        ef: Option<u32>,
        filter: Option<Function<'a, i64, bool>>,
    ) -> Result<Vec<Hit>> {
        not_in_filter(&self.inner)?;
        let q = vector(query);
        let jf = filter.map(JsFilter::new);
        let ef = ef.unwrap_or(0) as usize;
        let mut params = if ef == 0 {
            self.inner.default_params(k as usize)
        } else {
            SearchParams::new(k as usize, ef)
        };
        if let Some(f) = jf.as_ref() {
            params = params.filter(f as &dyn IdFilter);
        }
        let _scope = FilterScope::enter(&self.inner);
        let found = self
            .inner
            .search(&q, &params, &mut Scratch::new())
            .map_err(err)?;
        if let Some(f) = &jf {
            f.finish()?;
        }
        hits(found)
    }

    /// Seals the active tail into a graph segment now; true when there was a tail to seal.
    #[napi]
    pub fn seal_now(&self) -> Result<bool> {
        not_in_filter(&self.inner)?;
        self.inner.seal_now().map_err(err)
    }

    /// Merges segments now; true when a merge ran.
    #[napi]
    pub fn merge_now(&self) -> Result<bool> {
        not_in_filter(&self.inner)?;
        self.inner.merge_now().map_err(err)
    }

    /// Writes a generation to `path` that the Java build can open.
    #[napi]
    pub fn checkpoint(&self, path: String) -> Result<()> {
        not_in_filter(&self.inner)?;
        self.inner.checkpoint(path).map_err(err)
    }

    /// How the background maintenance is doing: `'ok'`, `'degraded'` (a seal or merge failed 3 times in a row; it is retried) or `'failed'`
    /// (the maintenance cannot run).
    #[napi]
    pub fn health(&self) -> Result<&'static str> {
        not_in_filter(&self.inner)?;
        Ok(match self.inner.health() {
            Health::Ok => "ok",
            Health::Degraded => "degraded",
            Health::Failed => "failed",
        })
    }

    /// The failure text of the last background step that failed, or null.
    #[napi]
    pub fn last_error(&self) -> Result<Option<String>> {
        not_in_filter(&self.inner)?;
        Ok(self.inner.last_error())
    }

    /// Waits up to `timeoutMs` milliseconds until no seal, change of layout or merge is due; resolves to true when the tier is idle. The wait
    /// runs on the thread pool, so the event loop goes on.
    #[napi(ts_return_type = "Promise<boolean>")]
    pub fn await_idle(&self, timeout_ms: f64) -> Result<AsyncTask<Wait>> {
        not_in_filter(&self.inner)?;
        Ok(AsyncTask::new(Wait {
            tier: Arc::clone(&self.inner),
            timeout: timeout_of(timeout_ms)?,
            for_room: false,
        }))
    }

    /// Waits up to `timeoutMs` milliseconds until the active tail has room for a write; resolves to true when it has. Runs on the thread pool.
    #[napi(ts_return_type = "Promise<boolean>")]
    pub fn await_capacity(&self, timeout_ms: f64) -> Result<AsyncTask<Wait>> {
        not_in_filter(&self.inner)?;
        Ok(AsyncTask::new(Wait {
            tier: Arc::clone(&self.inner),
            timeout: timeout_of(timeout_ms)?,
            for_room: true,
        }))
    }

    /// Looks for due maintenance now and asks the worker to do it; it does not wait (use `awaitIdle` for that).
    #[napi]
    pub fn maintain(&self) -> Result<()> {
        not_in_filter(&self.inner)?;
        // a standalone tier does its work on its worker: wake it
        if let Some(worker) = self
            .worker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            worker.wake();
        }
        Ok(())
    }

    /// The counters and gauges of the tier as an object of the names of the Java build (`'tiervec.seals'`) to numbers.
    #[napi]
    pub fn metrics(&self) -> Result<HashMap<String, f64>> {
        not_in_filter(&self.inner)?;
        Ok(self
            .inner
            .metrics()
            .into_iter()
            .map(|(name, value)| (name.to_string(), value as f64))
            .collect())
    }

    /// Closes the tier and releases the lock of its directory; later calls throw.
    #[napi]
    pub fn close(&self) -> Result<()> {
        not_in_filter(&self.inner)?;
        // the worker stops first: a build that runs finishes while the tier still holds the lock of its directory. The worker lock is held
        // across both, so a second call waits for the first. A worker that stops on purpose is not a failure of the tier.
        let mut worker = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        drop(worker.take());
        self.inner.close();
        Ok(())
    }
}
