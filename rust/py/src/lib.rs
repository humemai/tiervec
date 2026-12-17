//! The Python binding of the tiervec Rust build. A thin layer over the core crate: classes `FlatIndex`, `IvfIndex` and `TieredIndex`, and the
//! exceptions that the core's errors become. Nothing here is a second implementation: every search, write, seal and checkpoint is the core's.
//!
//! A vector is any buffer of `float32` (a NumPy row, an `array.array("f")`) or any sequence of floats. A hit is `(id, score)`, best first,
//! and a score is higher for a better match under every metric. A filter is a callable `id -> bool`; it runs with the GIL, so a search with
//! a filter is serialized with other Python threads at each call of it. Searches and writes release the GIL otherwise.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pyo3::buffer::PyBuffer;
use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyOSError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyDict;
use tiervec::{
    Config, Error, FlatIndex, Health, IdFilter, IvfIndex, IvfParams, MergeWorker, Metric, Quant,
    Scratch, SearchParams, Sq8Kernel, SumOrder, TieredIndex,
};

create_exception!(
    tiervec,
    TiervecError,
    PyException,
    "The base of the errors of tiervec."
);
create_exception!(
    tiervec,
    ClosedError,
    TiervecError,
    "The tiered index is closed."
);
create_exception!(
    tiervec,
    LockedError,
    TiervecError,
    "Another process or tier holds the directory."
);
create_exception!(
    tiervec,
    CorruptError,
    TiervecError,
    "A checksum, a length or a structure check of a file failed."
);

fn err(e: Error) -> PyErr {
    let text = e.to_string();
    match e {
        Error::Argument(_) => PyValueError::new_err(text),
        Error::Io { .. } => PyOSError::new_err(text),
        Error::Closed => ClosedError::new_err(text),
        Error::Locked(_) => LockedError::new_err(text),
        Error::Corrupt { .. } => CorruptError::new_err(text),
        _ => TiervecError::new_err(text),
    }
}

/// A wait in seconds: not negative and not NaN; a value too large for a `Duration` is a wait without a deadline.
fn timeout_of(seconds: f64) -> PyResult<Duration> {
    if seconds.is_nan() || seconds < 0.0 {
        return Err(PyValueError::new_err(format!(
            "timeout {seconds} must be a number of seconds, 0 or more"
        )));
    }
    Ok(Duration::try_from_secs_f64(seconds).unwrap_or(Duration::MAX))
}

fn metric_of(s: &str) -> PyResult<Metric> {
    match s.to_ascii_lowercase().as_str() {
        "cosine" => Ok(Metric::Cosine),
        "dot" => Ok(Metric::Dot),
        "l2" => Ok(Metric::L2),
        _ => Err(PyValueError::new_err(format!(
            "unknown metric {s:?}: use \"cosine\", \"dot\" or \"l2\""
        ))),
    }
}

fn metric_name(m: Metric) -> &'static str {
    match m {
        Metric::Cosine => "cosine",
        Metric::Dot => "dot",
        Metric::L2 => "l2",
    }
}

fn quant_of(s: &str) -> PyResult<Quant> {
    match s.to_ascii_lowercase().as_str() {
        "none" => Ok(Quant::None),
        "sq8" => Ok(Quant::Sq8),
        "binary" => Ok(Quant::Binary),
        _ => Err(PyValueError::new_err(format!(
            "unknown quant {s:?}: use \"none\", \"sq8\" or \"binary\""
        ))),
    }
}

fn sq8_of(s: &str) -> PyResult<Sq8Kernel> {
    match s.to_ascii_lowercase().as_str() {
        "i8" => Ok(Sq8Kernel::I8),
        "f8" => Ok(Sq8Kernel::F8),
        "f8x4" => Ok(Sq8Kernel::F8x4),
        "block" => Ok(Sq8Kernel::Block),
        _ => Err(PyValueError::new_err(format!(
            "unknown SQ8 kernel {s:?}: use \"i8\", \"f8\", \"f8x4\" or \"block\""
        ))),
    }
}

/// a vector from a buffer of float32, or from a sequence of floats
fn to_f32(obj: &Bound<'_, PyAny>) -> PyResult<Vec<f32>> {
    if let Ok(buf) = PyBuffer::<f32>::get(obj) {
        return buf.to_vec(obj.py());
    }
    obj.extract::<Vec<f32>>()
}

/// A Python callable as an allowed-id filter. An exception that the callable raises stops the answering (nothing more is allowed) and is
/// raised by the search.
struct PyFilter {
    f: Py<PyAny>,
    error: Mutex<Option<PyErr>>,
}

impl PyFilter {
    fn new(f: Py<PyAny>) -> PyFilter {
        PyFilter {
            f,
            error: Mutex::new(None),
        }
    }

    fn finish(&self) -> PyResult<()> {
        match self.error.lock().unwrap_or_else(|p| p.into_inner()).take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

impl IdFilter for PyFilter {
    fn allows(&self, id: i64) -> bool {
        if self
            .error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
        {
            return false;
        }
        Python::attach(
            |py| match self.f.call1(py, (id,)).and_then(|r| r.bind(py).is_truthy()) {
                Ok(b) => b,
                Err(e) => {
                    *self.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                    false
                }
            },
        )
    }
}

thread_local! {
    /// The indexes (by address) whose filter callback runs on this thread. A call into any tiervec index from there is refused: it could
    /// wait for a lock that a search holds, on this index or, crossed with another thread, on another one.
    static IN_FILTER: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Marks an index as inside a filter callback on this thread until it is dropped.
struct FilterScope(usize);

impl FilterScope {
    fn enter(addr: usize) -> FilterScope {
        IN_FILTER.with(|v| v.borrow_mut().push(addr));
        FilterScope(addr)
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

/// Raises a `TiervecError` when this thread is inside a filter callback of any index. A filter runs under the read lock of its index, so a call
/// into another index could wait for that index's write lock while a filter of the other one waits for this one (issue #676).
fn not_in_filter<T>(_addr: *const T) -> PyResult<()> {
    if IN_FILTER.with(|v| !v.borrow().is_empty()) {
        return Err(TiervecError::new_err(
            "an index cannot be used from inside a filter callback",
        ));
    }
    Ok(())
}

type Hits = Vec<(i64, f32)>;

fn pairs(hits: Vec<tiervec::Hit>) -> Hits {
    hits.into_iter().map(|h| (h.id, h.score)).collect()
}

fn config_of(config: Option<std::collections::BTreeMap<String, String>>) -> PyResult<Config> {
    match config {
        None => Ok(Config::defaults()),
        Some(m) => Config::from_map(m).map_err(err),
    }
}

/// A flat index: an exact scan, or a scan on SQ8 or binary codes with an fp32 rerank.
#[pyclass(frozen, module = "tiervec", name = "FlatIndex")]
struct FlatIndex_(FlatIndex);

#[pymethods]
impl FlatIndex_ {
    #[new]
    #[pyo3(signature = (dim, metric = "l2", quant = "none", rerank = 0, sq8 = "f8x4"))]
    fn new(dim: usize, metric: &str, quant: &str, rerank: usize, sq8: &str) -> PyResult<Self> {
        FlatIndex::with_options(
            dim,
            metric_of(metric)?,
            quant_of(quant)?,
            rerank,
            sq8_of(sq8)?,
            SumOrder::jvm_default(),
        )
        .map(FlatIndex_)
        .map_err(err)
    }

    #[getter]
    fn dim(&self) -> usize {
        self.0.dim()
    }

    #[getter]
    fn metric(&self) -> &'static str {
        metric_name(self.0.metric())
    }

    /// Adds a vector; the second add of an id replaces its vector.
    fn add(&self, py: Python<'_>, id: i64, vector: &Bound<'_, PyAny>) -> PyResult<()> {
        not_in_filter(&self.0)?;
        let v = to_f32(vector)?;
        py.detach(|| self.0.add(id, &v)).map_err(err)
    }

    /// Takes an id out; True when it was live.
    fn delete(&self, py: Python<'_>, id: i64) -> PyResult<bool> {
        not_in_filter(&self.0)?;
        Ok(py.detach(|| self.0.delete(id)))
    }

    /// The top `k`, best first, as `(id, score)`. `filter` is a callable `id -> bool`.
    #[pyo3(signature = (query, k, filter = None))]
    fn search(
        &self,
        py: Python<'_>,
        query: &Bound<'_, PyAny>,
        k: usize,
        filter: Option<Py<PyAny>>,
    ) -> PyResult<Hits> {
        not_in_filter(&self.0)?;
        let q = to_f32(query)?;
        let pf = filter.map(PyFilter::new);
        let hits = py
            .detach(|| {
                let _scope = FilterScope::enter(&self.0 as *const _ as usize);
                self.0
                    .search(&q, k, pf.as_ref().map(|f| f as &dyn IdFilter))
            })
            .map_err(err)?;
        if let Some(f) = &pf {
            f.finish()?;
        }
        Ok(pairs(hits))
    }

    /// Repacks the live vectors.
    fn compact(&self, py: Python<'_>) -> PyResult<()> {
        not_in_filter(&self.0)?;
        py.detach(|| self.0.compact());
        Ok(())
    }

    /// Writes the index in the file format of `FlatIndex.serialize` of the Java build.
    fn save(&self, py: Python<'_>, path: PathBuf) -> PyResult<()> {
        not_in_filter(&self.0)?;
        py.detach(|| {
            let file = std::fs::File::create(&path).map_err(|source| Error::Io {
                path: path.clone(),
                source,
            })?;
            self.0.serialize(std::io::BufWriter::new(file))
        })
        .map_err(err)
    }

    /// Reads a file that `save` or `FlatIndex.serialize` wrote.
    #[staticmethod]
    fn load(py: Python<'_>, path: PathBuf) -> PyResult<Self> {
        py.detach(|| {
            let file = std::fs::File::open(&path).map_err(|source| Error::Io {
                path: path.clone(),
                source,
            })?;
            FlatIndex::load(std::io::BufReader::new(file))
        })
        .map(FlatIndex_)
        .map_err(err)
    }

    fn __len__(&self, py: Python<'_>) -> PyResult<usize> {
        not_in_filter(&self.0)?;
        Ok(py.detach(|| self.0.size()))
    }
}

/// An IVF index: k-means centroids, one list per centroid, a search probes the nearest `nprobe` lists. It trains itself when the live
/// count reaches `train_at`.
#[pyclass(frozen, module = "tiervec", name = "IvfIndex")]
struct IvfIndex_(IvfIndex);

#[pymethods]
impl IvfIndex_ {
    #[new]
    #[pyo3(signature = (dim, metric = "l2", *, quant = "sq8", nlist = 0, nprobe = 0, train_at = 2000, rerank_factor = 5, overlap = 1, seed = 42, threads = 0))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        dim: usize,
        metric: &str,
        quant: &str,
        nlist: usize,
        nprobe: usize,
        train_at: usize,
        rerank_factor: usize,
        overlap: usize,
        seed: i64,
        threads: usize,
    ) -> PyResult<Self> {
        let mut p = IvfParams {
            nlist,
            nprobe,
            train_at,
            quant: quant_of(quant)?,
            rerank_factor,
            overlap,
            seed,
            ..IvfParams::default()
        };
        if threads > 0 {
            p.threads = threads;
        }
        IvfIndex::new(dim, metric_of(metric)?, p, SumOrder::jvm_default())
            .map(IvfIndex_)
            .map_err(err)
    }

    #[getter]
    fn dim(&self) -> usize {
        self.0.dim()
    }

    /// The number of lists (0 until the index is trained).
    #[getter]
    fn nlist(&self, py: Python<'_>) -> PyResult<usize> {
        not_in_filter(&self.0)?;
        Ok(py.detach(|| self.0.nlist()))
    }

    fn add(&self, py: Python<'_>, id: i64, vector: &Bound<'_, PyAny>) -> PyResult<()> {
        not_in_filter(&self.0)?;
        let v = to_f32(vector)?;
        py.detach(|| self.0.add(id, &v)).map_err(err)
    }

    fn delete(&self, py: Python<'_>, id: i64) -> PyResult<bool> {
        not_in_filter(&self.0)?;
        Ok(py.detach(|| self.0.delete(id)))
    }

    /// The top `k`, best first; `nprobe` 0 is the configured default.
    #[pyo3(signature = (query, k, filter = None, nprobe = 0))]
    fn search(
        &self,
        py: Python<'_>,
        query: &Bound<'_, PyAny>,
        k: usize,
        filter: Option<Py<PyAny>>,
        nprobe: usize,
    ) -> PyResult<Hits> {
        not_in_filter(&self.0)?;
        let q = to_f32(query)?;
        let pf = filter.map(PyFilter::new);
        let hits = py
            .detach(|| {
                let _scope = FilterScope::enter(&self.0 as *const _ as usize);
                self.0
                    .search(&q, k, pf.as_ref().map(|f| f as &dyn IdFilter), nprobe)
            })
            .map_err(err)?;
        if let Some(f) = &pf {
            f.finish()?;
        }
        Ok(pairs(hits))
    }

    /// Runs k-means again on the current vectors and publishes new lists.
    fn retrain(&self, py: Python<'_>) -> PyResult<()> {
        not_in_filter(&self.0)?;
        py.detach(|| self.0.retrain());
        Ok(())
    }

    fn compact(&self, py: Python<'_>) -> PyResult<()> {
        not_in_filter(&self.0)?;
        py.detach(|| self.0.compact());
        Ok(())
    }

    fn __len__(&self, py: Python<'_>) -> PyResult<usize> {
        not_in_filter(&self.0)?;
        Ok(py.detach(|| self.0.size()))
    }
}

/// A tiered index: a flat tail, graph segments, seal, merge and checkpoint, in the directory format of the Java build.
#[pyclass(frozen, module = "tiervec", name = "TieredIndex")]
struct TieredIndex_(Arc<TieredIndex>, Mutex<Option<MergeWorker>>);

/// How often the worker of a tier looks for due work when nothing wakes it: a write that fills the tail wakes it at once, so this only
/// bounds the delay of a tail that turns old and of a retry after a failed step.
const WORKER_PERIOD: Duration = Duration::from_millis(100);

impl TieredIndex_ {
    /// A standalone tier seals and merges only through its own worker thread, so every tier that the binding makes gets one.
    fn with_worker(tier: TieredIndex) -> Self {
        let tier = Arc::new(tier);
        let worker = tier.spawn_merge_worker(WORKER_PERIOD);
        TieredIndex_(tier, Mutex::new(Some(worker)))
    }

    /// Stops the worker, then closes the tier, without the GIL: a build that runs finishes while the tier still holds the lock of its
    /// directory. The worker lock is held across both, so a second call waits for the first. A worker that stops on purpose is not a
    /// failure of the tier.
    fn shut(&self, py: Python<'_>) {
        py.detach(|| {
            let mut worker = self.1.lock().unwrap_or_else(|e| e.into_inner());
            drop(worker.take());
            self.0.close();
        });
    }
}

impl Drop for TieredIndex_ {
    /// A tier that Python drops without `close`: the join of its worker waits for a build that runs, so it runs without the GIL. The
    /// tier itself (and the lock of its directory) goes after it.
    fn drop(&mut self) {
        let worker = self.1.get_mut().unwrap_or_else(|e| e.into_inner()).take();
        if worker.is_some() {
            Python::attach(|py| py.detach(|| drop(worker)));
        }
    }
}

#[pymethods]
impl TieredIndex_ {
    /// An empty tier in memory. `config` is a dict of the keys of the Java `Config` text form (`{"graph.efSearch": "100"}`).
    #[staticmethod]
    #[pyo3(signature = (dim, metric = "l2", config = None))]
    fn create(
        dim: usize,
        metric: &str,
        config: Option<std::collections::BTreeMap<String, String>>,
    ) -> PyResult<Self> {
        TieredIndex::create(dim, metric_of(metric)?, config_of(config)?)
            .map(TieredIndex_::with_worker)
            .map_err(err)
    }

    /// Opens the newest valid generation of a directory, taking its lock until `close`.
    #[staticmethod]
    #[pyo3(signature = (path, config = None))]
    fn open(
        py: Python<'_>,
        path: PathBuf,
        config: Option<std::collections::BTreeMap<String, String>>,
    ) -> PyResult<Self> {
        let cfg = config_of(config)?;
        py.detach(|| TieredIndex::open(path, cfg))
            .map(TieredIndex_::with_worker)
            .map_err(err)
    }

    #[getter]
    fn dim(&self) -> usize {
        self.0.dim()
    }

    #[getter]
    fn metric(&self) -> &'static str {
        metric_name(self.0.metric())
    }

    #[getter]
    fn segment_count(&self, py: Python<'_>) -> PyResult<usize> {
        not_in_filter(&self.0)?;
        Ok(py.detach(|| self.0.segment_count()))
    }

    fn add(&self, py: Python<'_>, id: i64, vector: &Bound<'_, PyAny>) -> PyResult<()> {
        not_in_filter(&self.0)?;
        let v = to_f32(vector)?;
        py.detach(|| self.0.add(id, &v)).map_err(err)
    }

    fn delete(&self, py: Python<'_>, id: i64) -> PyResult<bool> {
        not_in_filter(&self.0)?;
        py.detach(|| self.0.delete(id)).map_err(err)
    }

    /// The top `k` with a beam of `ef` (0: the beam of the configuration), best first.
    #[pyo3(signature = (query, k, ef = 0, filter = None))]
    fn search(
        &self,
        py: Python<'_>,
        query: &Bound<'_, PyAny>,
        k: usize,
        ef: usize,
        filter: Option<Py<PyAny>>,
    ) -> PyResult<Hits> {
        not_in_filter(&self.0)?;
        let q = to_f32(query)?;
        let pf = filter.map(PyFilter::new);
        let hits = py
            .detach(|| {
                let _scope = FilterScope::enter(&self.0 as *const _ as usize);
                let mut params = if ef == 0 {
                    self.0.default_params(k)
                } else {
                    SearchParams::new(k, ef)
                };
                if let Some(f) = pf.as_ref() {
                    params = params.filter(f as &dyn IdFilter);
                }
                self.0.search(&q, &params, &mut Scratch::new())
            })
            .map_err(err)?;
        if let Some(f) = &pf {
            f.finish()?;
        }
        Ok(pairs(hits))
    }

    /// Seals the active tail into a graph segment now; True when there was a tail to seal.
    fn seal_now(&self, py: Python<'_>) -> PyResult<bool> {
        not_in_filter(&self.0)?;
        py.detach(|| self.0.seal_now()).map_err(err)
    }

    /// Merges segments now; True when a merge ran.
    fn merge_now(&self, py: Python<'_>) -> PyResult<bool> {
        not_in_filter(&self.0)?;
        py.detach(|| self.0.merge_now()).map_err(err)
    }

    /// Writes a generation to `path` that the Java build can open.
    fn checkpoint(&self, py: Python<'_>, path: PathBuf) -> PyResult<()> {
        not_in_filter(&self.0)?;
        py.detach(|| self.0.checkpoint(path)).map_err(err)
    }

    /// How the background maintenance is doing: `"ok"`, `"degraded"` (a seal or merge failed 3 times in a row; it is retried) or `"failed"`
    /// (the maintenance cannot run).
    fn health(&self) -> PyResult<&'static str> {
        not_in_filter(&self.0)?;
        Ok(match self.0.health() {
            Health::Ok => "ok",
            Health::Degraded => "degraded",
            Health::Failed => "failed",
        })
    }

    /// The failure text of the last background step that failed, or None.
    fn last_error(&self) -> PyResult<Option<String>> {
        not_in_filter(&self.0)?;
        Ok(self.0.last_error())
    }

    /// Waits up to `timeout` seconds until no seal, change of layout or merge is due; True when the tier is idle. Releases the GIL.
    fn await_idle(&self, py: Python<'_>, timeout: f64) -> PyResult<bool> {
        not_in_filter(&self.0)?;
        let t = timeout_of(timeout)?;
        Ok(py.detach(|| self.0.await_idle(t)))
    }

    /// Waits up to `timeout` seconds until the active tail has room for a write; True when it has. Releases the GIL.
    fn await_capacity(&self, py: Python<'_>, timeout: f64) -> PyResult<bool> {
        not_in_filter(&self.0)?;
        let t = timeout_of(timeout)?;
        Ok(py.detach(|| self.0.await_capacity(t)))
    }

    /// Looks for due maintenance now and asks the worker to do it; it does not wait (use `await_idle` for that).
    fn maintain(&self, py: Python<'_>) -> PyResult<()> {
        not_in_filter(&self.0)?;
        // a standalone tier does its work on its worker: wake it (without the GIL, as a close may hold the worker lock while it joins)
        py.detach(|| {
            if let Some(worker) = self.1.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                worker.wake();
            }
        });
        Ok(())
    }

    /// The counters and gauges of the tier as a dict of the names of the Java build (`"tiervec.seals"`) to integers.
    fn metrics<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        not_in_filter(&self.0)?;
        let d = PyDict::new(py);
        for (name, value) in self.0.metrics() {
            d.set_item(name, value)?;
        }
        Ok(d)
    }

    /// Closes the tier and releases the lock of its directory; later calls raise `ClosedError`.
    fn close(&self, py: Python<'_>) -> PyResult<()> {
        not_in_filter(&self.0)?;
        self.shut(py);
        Ok(())
    }

    fn __len__(&self, py: Python<'_>) -> PyResult<usize> {
        not_in_filter(&self.0)?;
        Ok(py.detach(|| self.0.len()))
    }

    fn __enter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    #[pyo3(signature = (*_exc))]
    fn __exit__(&self, py: Python<'_>, _exc: &Bound<'_, pyo3::types::PyTuple>) -> PyResult<()> {
        not_in_filter(&self.0)?;
        self.shut(py);
        Ok(())
    }
}

#[pymodule]
fn _tiervec(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("TiervecError", py.get_type::<TiervecError>())?;
    m.add("ClosedError", py.get_type::<ClosedError>())?;
    m.add("LockedError", py.get_type::<LockedError>())?;
    m.add("CorruptError", py.get_type::<CorruptError>())?;
    m.add_class::<FlatIndex_>()?;
    m.add_class::<IvfIndex_>()?;
    m.add_class::<TieredIndex_>()?;
    Ok(())
}
