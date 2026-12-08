//! The Node.js binding of the tiervec Rust build (napi-rs). A thin layer over the core crate: classes `FlatIndex`, `IvfIndex` and
//! `TieredIndex`. Nothing here is a second implementation.
//!
//! A vector is a `Float32Array` or an array of numbers. An id is a JavaScript number and must be a safe integer (at most 2^53 - 1 in
//! absolute value); the Java build uses 64-bit ids, which this binding takes only in that range. A hit is `{ id, score }`, best first, and a
//! score is higher for a better match under every metric. A filter is a function `(id) => boolean`. Calls run on the calling thread.

#![deny(clippy::all)]

use std::cell::RefCell;
use std::collections::HashMap;

use napi::bindgen_prelude::*;
use napi_derive::napi;
use tiervec::{
    Config, Error as CoreError, FlatIndex as CoreFlat, IdFilter, IvfIndex as CoreIvf, IvfParams,
    Metric, Quant, Scratch, SearchParams, Sq8Kernel, SumOrder, TieredIndex as CoreTier,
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

fn safe(id: i64) -> Result<i64> {
    if id.abs() > MAX_SAFE {
        return Err(bad(format!("id {id} is not a safe integer")));
    }
    Ok(id)
}

/// One answer of a search.
#[napi(object)]
pub struct Hit {
    pub id: i64,
    pub score: f64,
}

fn hits(h: Vec<tiervec::Hit>) -> Vec<Hit> {
    h.into_iter()
        .map(|h| Hit {
            id: h.id,
            score: f64::from(h.score),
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
    pub fn size(&self) -> u32 {
        self.inner.size() as u32
    }

    /// Adds a vector; the second add of an id replaces its vector.
    #[napi]
    pub fn add(&self, id: i64, vector_: Either<Float32Array, Vec<f64>>) -> Result<()> {
        self.inner.add(safe(id)?, &vector(vector_)).map_err(err)
    }

    /// Takes an id out; true when it was live.
    #[napi]
    pub fn delete(&self, id: i64) -> bool {
        self.inner.delete(id)
    }

    /// The top `k`, best first. `filter` is a function `(id) => boolean`.
    #[napi]
    pub fn search<'a>(
        &self,
        query: Either<Float32Array, Vec<f64>>,
        k: u32,
        filter: Option<Function<'a, i64, bool>>,
    ) -> Result<Vec<Hit>> {
        let q = vector(query);
        let jf = filter.map(JsFilter::new);
        let found = self
            .inner
            .search(&q, k as usize, jf.as_ref().map(|f| f as &dyn IdFilter))
            .map_err(err)?;
        if let Some(f) = &jf {
            f.finish()?;
        }
        Ok(hits(found))
    }

    /// Repacks the live vectors.
    #[napi]
    pub fn compact(&self) {
        self.inner.compact();
    }

    /// Writes the index in the file format of `FlatIndex.serialize` of the Java build.
    #[napi]
    pub fn save(&self, path: String) -> Result<()> {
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
        let inner = CoreFlat::load(std::io::BufReader::new(file)).map_err(err)?;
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
    pub fn size(&self) -> u32 {
        self.inner.size() as u32
    }

    /// The number of lists (0 until the index is trained).
    #[napi(getter)]
    pub fn nlist(&self) -> u32 {
        self.inner.nlist() as u32
    }

    #[napi]
    pub fn add(&self, id: i64, vector_: Either<Float32Array, Vec<f64>>) -> Result<()> {
        self.inner.add(safe(id)?, &vector(vector_)).map_err(err)
    }

    #[napi]
    pub fn delete(&self, id: i64) -> bool {
        self.inner.delete(id)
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
        let q = vector(query);
        let jf = filter.map(JsFilter::new);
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
        Ok(hits(found))
    }

    /// Runs k-means again on the current vectors and publishes new lists.
    #[napi]
    pub fn retrain(&self) {
        self.inner.retrain();
    }

    #[napi]
    pub fn compact(&self) {
        self.inner.compact();
    }
}

fn config_of(config: Option<HashMap<String, String>>) -> Result<Config> {
    match config {
        None => Ok(Config::defaults()),
        Some(m) => Config::from_map(m).map_err(err),
    }
}

/// A tiered index: a flat tail, graph segments, seal, merge and checkpoint, in the directory format of the Java build.
#[napi]
pub struct TieredIndex {
    inner: CoreTier,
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
        Ok(TieredIndex { inner })
    }

    /// Opens the newest valid generation of a directory, taking its lock until `close`.
    #[napi(factory)]
    pub fn open(path: String, config: Option<HashMap<String, String>>) -> Result<Self> {
        let inner = CoreTier::open(path, config_of(config)?).map_err(err)?;
        Ok(TieredIndex { inner })
    }

    #[napi(getter)]
    pub fn dim(&self) -> u32 {
        self.inner.dim() as u32
    }

    #[napi(getter)]
    pub fn size(&self) -> u32 {
        self.inner.len() as u32
    }

    #[napi(getter)]
    pub fn segment_count(&self) -> u32 {
        self.inner.segment_count() as u32
    }

    #[napi]
    pub fn add(&self, id: i64, vector_: Either<Float32Array, Vec<f64>>) -> Result<()> {
        self.inner.add(safe(id)?, &vector(vector_)).map_err(err)
    }

    #[napi]
    pub fn delete(&self, id: i64) -> Result<bool> {
        self.inner.delete(id).map_err(err)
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
        let found = self
            .inner
            .search(&q, &params, &mut Scratch::new())
            .map_err(err)?;
        if let Some(f) = &jf {
            f.finish()?;
        }
        Ok(hits(found))
    }

    /// Seals the active tail into a graph segment now; true when there was a tail to seal.
    #[napi]
    pub fn seal_now(&self) -> Result<bool> {
        self.inner.seal_now().map_err(err)
    }

    /// Merges segments now; true when a merge ran.
    #[napi]
    pub fn merge_now(&self) -> Result<bool> {
        self.inner.merge_now().map_err(err)
    }

    /// Writes a generation to `path` that the Java build can open.
    #[napi]
    pub fn checkpoint(&self, path: String) -> Result<()> {
        self.inner.checkpoint(path).map_err(err)
    }

    /// Closes the tier and releases the lock of its directory; later calls throw.
    #[napi]
    pub fn close(&self) {
        self.inner.close();
    }
}
