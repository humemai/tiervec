//! DiskANN3 (Microsoft, MIT) behind the C interface of include/bakeoff.h (humemai/tiervec#752). Rust adapter, pure in memory, no SQLite.
//!
//! Library: the crate `diskann-inmem` of https://github.com/microsoft/DiskANN at the commit in `PIN` (`main` changed its interface after the release
//! 0.64.0 under the same version number, so the commit is the pin). `diskann_inmem::Index<R, u64>` is the library's own public in-memory provider:
//! a fixed-capacity slot store with the graph inside, a map from our `u64` id to its `u32` slot (so the adapter keeps no id map), insert
//! (`Write::insert`), the library's own in-place delete (`Write::delete`: two-hop repair with 3 replacements, hard coded in the library), and
//! search (`Read::search`). Futures are polled on the calling thread; there is no runtime.
//!
//! Choices:
//! - The graph is built, updated and searched with the library's code only. The adapter keeps one set of live ids, for the error codes of the
//!   interface (BK_E_EXISTS, BK_E_NOT_FOUND). It never filters a search result: a removed id that the library returned would reach the driver.
//! - `native_update` is false (the library has insert and delete, no replace): the driver calls remove and add.
//! - The capacity is fixed when the index is made (`capacity_hint` of the driver, or `params.capacity`). A deleted slot is reusable only after the
//!   library's epoch advances (`Index::try_reclaim`); that is `bk_maintain`. A live `Read` or `Write` guard blocks it, so every call here holds
//!   its guard for one operation only.
//! - The public API of `diskann-inmem` has no consolidation sweep: the dangling edges that two-hop delete leaves are not removed by anything that
//!   the adapter can call (`diskann::graph::algorithms::consolidate` needs the crate-private accessors). `bk_maintain` therefore only reclaims
//!   slots, and may run beside searches and writes (the library says: "called with some regularity on a non-critical thread", index/mod.rs).
//! - Representations through `params` (all `repr` values train on `train_rows` rows spread over the rows of `bk_build`, so they need a build first):
//!   `full` (float32, no training, `add_before_build` works), `scalar` (`bits` 1, 2, 4, 8; mean and standard deviations from the data),
//!   `spherical` (`bits` 1, 2, 4; a random Hadamard rotation, no data-dependent codebook), `product` (`pq_chunks` x 8 bits, k-means).
//!   `rerank` is `f16` (a float16 copy in RAM, used to rank the candidates of a search) or `none`.
//! - Cosine: the adapter normalizes every vector and query (the stream is not unit length) and uses the library's normalized-cosine forms.
//! - The effort is the search list size L (the library's `Knn::new(L, beam)`); L is at least k.
//! - Persistence: the library has none for this provider, so `persist` is false.
#![allow(non_camel_case_types, clippy::missing_safety_doc)]

#[path = "../../rust-shim/cpu.rs"]
mod cpu;
use diskann::graph::search::Knn;
use diskann::graph::search::filtered::{AdaptiveL, InlineFilterSearch};
use diskann::graph::search_output_buffer::IdDistance;
use diskann::graph::{self, SearchOutputBuffer};
use diskann_inmem::Index;
use diskann_inmem::num::{Capacity, MaxDegree};
use diskann_inmem::repr::Full;
use diskann_inmem::repr::quantized::{self, Backend, Quantized, Rerank};
use diskann_utils::sampling::medoid::ComputeMedoid;
use diskann_utils::views::rowmajor;
use diskann_vector::distance::Metric as VMetric;
use std::collections::HashSet;
use std::ffi::{CStr, CString, c_char, c_int};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};

#[path = "../../rust-shim/tags.rs"]
mod tags;
use tags::Tags;

const OK: c_int = 0;
const E_ARG: c_int = -1;
const E_NOT_FOUND: c_int = -2;
const E_EXISTS: c_int = -3;
const E_UNSUPPORTED: c_int = -4;
const E_STATE: c_int = -5;
const E_FULL: c_int = -7;
const E_INTERNAL: c_int = -8;

const COMMIT: &str = env!("DISKANN_COMMIT");

type R<T> = Result<T, (c_int, String)>;
fn arg<T>(m: &str) -> R<T> {
    Err((E_ARG, m.into()))
}

/// What the adapter needs of one index type; implemented for `Index<Full<f32>, u64>` and `Index<Quantized, u64>`.
trait Core: Send + Sync {
    fn insert(&self, v: &[f32], id: u64) -> Result<(), String>;
    fn delete(&self, id: u64) -> Result<(), String>;
    fn search(&self, q: &[f32], knn: Knn, ids: &mut [u64], d: &mut [f32]) -> Result<usize, String>;
    /// None: the epoch could not move.
    fn reclaim(&self) -> Option<usize>;
    /// The library's own filtered search: `Read::filtered` with a predicate over the ids, then `inline_filtered`, with the adaptive beam at
    /// the values of the library's integration benchmarks (100 samples, at most 16 times L).
    fn search_filtered(
        &self,
        q: &[f32],
        knn: Knn,
        allows: &dyn Fn(u64) -> bool,
        ids: &mut [u64],
        d: &mut [f32],
    ) -> Result<usize, String>;
}

macro_rules! impl_core {
    ($r:ty) => {
        impl Core for Index<$r, u64> {
            fn insert(&self, v: &[f32], id: u64) -> Result<(), String> {
                let w = self.write().map_err(|e| e.to_string())?;
                w.insert(v, id).map_err(|e| e.to_string())
            }
            fn delete(&self, id: u64) -> Result<(), String> {
                let w = self.write().map_err(|e| e.to_string())?;
                w.delete(&id).map_err(|e| e.to_string())
            }
            fn search(
                &self,
                q: &[f32],
                knn: Knn,
                ids: &mut [u64],
                d: &mut [f32],
            ) -> Result<usize, String> {
                let r = self.read().map_err(|e| e.to_string())?;
                let mut out = IdDistance::new(ids, d);
                r.search(q, knn, &mut out).map_err(|e| e.to_string())?;
                Ok(out.current_len())
            }
            fn search_filtered(
                &self,
                q: &[f32],
                knn: Knn,
                allows: &dyn Fn(u64) -> bool,
                ids: &mut [u64],
                d: &mut [f32],
            ) -> Result<usize, String> {
                let r = self.read().map_err(|e| e.to_string())?;
                let mut f = r.filtered(q, |id| allows(*id)).map_err(|e| e.to_string())?;
                let adaptive = AdaptiveL::new(100, 16.0).map_err(|e| e.to_string())?;
                let mut out = IdDistance::new(ids, d);
                f.inline_filtered(InlineFilterSearch::new(knn, Some(adaptive)), &mut out)
                    .map_err(|e| e.to_string())?;
                Ok(out.current_len())
            }
            fn reclaim(&self) -> Option<usize> {
                self.try_reclaim()
            }
        }
    };
}
impl_core!(Full<f32>);
impl_core!(Quantized);

#[derive(Clone, Debug)]
struct Params {
    repr: String,
    bits: usize,
    rerank_f16: bool,
    pq_chunks: usize,
    degree: usize,
    max_degree: Option<usize>,
    l_build: usize,
    alpha: f32,
    train_rows: usize,
    capacity: Option<usize>,
    scalar_std: f64,
    beam: usize,
    seed: u64,
}

fn num(o: &serde_json::Map<String, serde_json::Value>, k: &str) -> R<Option<f64>> {
    match o.get(k) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::Number(n)) => Ok(n.as_f64()),
        _ => arg(&format!("params: `{k}` must be a number")),
    }
}

fn parse_params(text: &str) -> R<Params> {
    let v: serde_json::Value = if text.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(text).map_err(|e| (E_ARG, format!("params is not JSON: {e}")))?
    };
    let Some(o) = v.as_object() else {
        return arg("params is a JSON object");
    };
    let repr = match o.get("repr") {
        None => "full".to_string(),
        Some(serde_json::Value::String(s)) => s.clone(),
        _ => return arg("params: `repr` must be a string"),
    };
    let rerank = match o.get("rerank") {
        None => None,
        Some(serde_json::Value::String(s)) if s == "f16" => Some(true),
        Some(serde_json::Value::String(s)) if s == "none" => Some(false),
        _ => return arg("params: `rerank` is \"f16\" or \"none\""),
    };
    let p = Params {
        bits: num(o, "bits")?.map_or(if repr == "spherical" { 4 } else { 8 }, |x| x as usize),
        rerank_f16: rerank.unwrap_or(true),
        pq_chunks: num(o, "pq_chunks")?.map_or(96, |x| x as usize),
        degree: num(o, "R")?.map_or(64, |x| x as usize),
        max_degree: num(o, "max_degree")?.map(|x| x as usize),
        l_build: num(o, "L_build")?.map_or(100, |x| x as usize),
        alpha: num(o, "alpha")?.map_or(1.2, |x| x as f32),
        train_rows: num(o, "train_rows")?.map_or(25_000, |x| x as usize),
        capacity: num(o, "capacity")?
            .or(num(o, "capacity_hint")?)
            .map(|x| x as usize),
        scalar_std: num(o, "scalar_std")?.unwrap_or(1.5),
        beam: num(o, "beam")?.map_or(1, |x| x as usize),
        seed: num(o, "seed")?.map_or(0xc0ff33, |x| x as u64),
        repr,
    };
    match (p.repr.as_str(), p.bits) {
        ("full" | "product", _) | ("scalar", 1 | 2 | 4 | 8) | ("spherical", 1 | 2 | 4) => {}
        ("scalar" | "spherical", _) => {
            return arg("params: `bits` is 1, 2, 4 or 8 for scalar and 1, 2 or 4 for spherical");
        }
        _ => return arg("params: `repr` is full, scalar, spherical or product"),
    }
    if p.degree == 0 || p.l_build == 0 || p.train_rows == 0 || p.beam == 0 || p.pq_chunks == 0 {
        return arg("params: R, L_build, train_rows, beam and pq_chunks must be positive");
    }
    Ok(p)
}

pub struct bk_index {
    dim: usize,
    cosine: bool,
    params: Params,
    threads: usize,
    core: OnceLock<Box<dyn Core>>,
    capacity: AtomicUsize,
    live: Mutex<HashSet<u64>>,
    /// for the filtered search
    tags: RwLock<Tags>,
    reclaimed: AtomicUsize,
    removed: AtomicUsize,
    /// for `dead_rows`: removes known to be free because the epoch then moved `RECLAIM_ROUNDS` times with nothing left to reclaim
    settled: AtomicUsize,
    /// those rounds so far, and `removed` as it was when they began
    quiet: Mutex<(usize, usize)>,
    /// adds that found no free slot and waited for retired ones
    slot_waits: AtomicUsize,
    params_text: String,
}

/// How long an add waits for retired slots before it says that the index is full: longer than any search holds its guard.
const SLOT_WAIT: std::time::Duration = std::time::Duration::from_millis(200);
/// The library's `Registry::RECLAIM_DEPTH`: a retired slot is free after that many moves of the epoch.
const RECLAIM_ROUNDS: usize = 3;
/// The library's error when `insert` finds no free slot (it leaves nothing behind then).
const NO_SLOT: &str = "could not allocate a new slot";

/// glibc keeps freed memory resident; the build frees its workers' scratch and the training sample.
fn trim_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: glibc's own call, no pointers
        unsafe { malloc_trim(0) };
    }
}

thread_local! {
    // the handle (0 for open and load) and the text of this thread's last failure: a search and a write may fail at the same time
    static TLS_ERR: std::cell::RefCell<(usize, CString)> = std::cell::RefCell::new((0, CString::default()));
}
fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', " ")).unwrap_or_default()
}
fn fail(h: *const bk_index, code: c_int, msg: &str) -> c_int {
    TLS_ERR.with(|e| *e.borrow_mut() = (h as usize, cstring(msg)));
    code
}
fn guard(h: *const bk_index, f: impl FnOnce() -> R<()>) -> c_int {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => OK,
        Ok(Err((code, msg))) => fail(h, code, &msg),
        Err(_) => fail(h, E_INTERNAL, "diskann3 adapter: panic"),
    }
}
fn handle<'a>(h: *mut bk_index) -> R<&'a bk_index> {
    // SAFETY: the header says a handle is one that bk_open returned and bk_close has not destroyed
    unsafe { h.as_ref() }.ok_or((E_ARG, "handle is NULL".to_string()))
}
unsafe fn vec_of<'a>(p: *const f32, dim: usize) -> R<&'a [f32]> {
    if p.is_null() {
        return arg("vector is NULL");
    }
    // SAFETY: the caller passes dim floats (header)
    let v = unsafe { std::slice::from_raw_parts(p, dim) };
    if v.iter().any(|x| !x.is_finite()) {
        return arg("a vector has a non-finite component");
    }
    Ok(v)
}

/// The vector the library sees: as given for L2, unit length for cosine (zero vector: BK_E_ARG).
fn prepared<'a>(ix: &bk_index, v: &'a [f32], buf: &'a mut Vec<f32>) -> R<&'a [f32]> {
    if !ix.cosine {
        return Ok(v);
    }
    let n = v
        .iter()
        .map(|x| (*x as f64) * (*x as f64))
        .sum::<f64>()
        .sqrt();
    if n <= 0.0 || !n.is_normal() {
        return arg("a zero vector under cosine");
    }
    buf.clear();
    buf.extend(v.iter().map(|x| (*x as f64 / n) as f32));
    Ok(buf)
}

fn graph_config(p: &Params, metric: VMetric) -> R<graph::Config> {
    let md = match p.max_degree {
        Some(m) => graph::config::MaxDegree::new(m),
        None => graph::config::MaxDegree::default_slack(),
    };
    let mut b = graph::config::Builder::new(p.degree, md, p.l_build, metric.into());
    b.alpha(p.alpha);
    b.build().map_err(|e| (E_ARG, format!("graph config: {e}")))
}

fn lib<E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> (c_int, String) + '_ {
    move |e| (E_ARG, format!("{what}: {e}"))
}

/// Builds the index. `sample` is the training sample (unit length for cosine), rows x dim; empty only for `full` (then the start point is a fixed vector).
fn make_core(ix: &bk_index, sample: &[f32], capacity: usize) -> R<Box<dyn Core>> {
    let p = &ix.params;
    let dim = ix.dim;
    let rows = sample.len() / dim;
    let cap = Capacity::new(capacity);
    let view = if rows > 0 {
        Some(
            rowmajor::Ref::try_from_data(sample, rows, dim)
                .map_err(|e| (E_ARG, format!("sample: {e}")))?,
        )
    } else {
        None
    };
    // the start point is the data row nearest to the mean (what the library's own tests use); with no data it is the first axis
    let start: Vec<f32> = match view {
        Some(v) => <f32 as ComputeMedoid>::compute_medoid(v),
        None => {
            let mut s = vec![0.0f32; dim];
            s[0] = 1.0;
            s
        }
    };
    let start_point = rowmajor::Owned::row_vector(start.into_boxed_slice());
    let max_degree_of = |g: &graph::Config| MaxDegree::new(g.max_degree().get());
    // the metric of the graph and of the codes: cosine runs on unit vectors, as the library's normalized forms expect
    let gm = if ix.cosine {
        VMetric::CosineNormalized
    } else {
        VMetric::L2
    };
    let g = graph_config(p, gm)?;
    if p.repr == "full" {
        let cfg =
            Full::config(cap, max_degree_of(&g), gm, start_point).map_err(lib("full config"))?;
        let index = Index::<Full<f32>, u64>::new(cfg, g).map_err(lib("index"))?;
        return Ok(Box::new(index));
    }
    let Some(view) = view else {
        return Err((
            E_STATE,
            format!("repr {} trains on data: bk_build comes first", p.repr),
        ));
    };
    let rerank = if p.rerank_f16 {
        Rerank::F16 {
            metric: if ix.cosine {
                quantized::Metric::Cosine
            } else {
                quantized::Metric::SquaredL2
            },
        }
    } else {
        Rerank::None
    };
    let backend = match p.repr.as_str() {
        "scalar" => {
            use diskann_inmem::repr::quantized::scalar::{Metric, Scalar};
            use diskann_quantization::{num::Positive, scalar as qs};
            let std = Positive::<f64>::new(p.scalar_std).map_err(lib("scalar_std"))?;
            let q = qs::train::ScalarQuantizationParameters::new(std).train(view);
            let m = if ix.cosine {
                Metric::CosineNormalized
            } else {
                Metric::SquaredL2
            };
            match p.bits {
                1 => Backend::new(Scalar::<1>::new(q, m)),
                2 => Backend::new(Scalar::<2>::new(q, m)),
                4 => Backend::new(Scalar::<4>::new(q, m)),
                _ => Backend::new(Scalar::<8>::new(q, m)),
            }
        }
        "spherical" => {
            use diskann_inmem::repr::quantized::spherical::Spherical;
            use diskann_quantization::{
                algorithms::transforms,
                alloc::GlobalAllocator,
                spherical::{PreScale, SphericalQuantizer},
            };
            use rand::SeedableRng;
            let m = if ix.cosine {
                VMetric::Cosine
            } else {
                VMetric::L2
            };
            let q = SphericalQuantizer::train(
                view,
                transforms::TransformKind::DoubleHadamard {
                    target_dim: transforms::TargetDim::Same,
                },
                m.try_into()
                    .map_err(|_| (E_ARG, "metric not supported by spherical".to_string()))?,
                PreScale::ReciprocalMeanNorm,
                &mut rand::rngs::StdRng::seed_from_u64(p.seed),
                GlobalAllocator,
            )
            .map_err(lib("spherical training"))?;
            let be = |r: Result<_, _>| -> R<Backend> { r.map_err(lib("spherical quantizer")) };
            match p.bits {
                1 => be(q
                    .as_quantizer_impl::<1>()
                    .map(|x| Backend::new(Spherical::new(x))))?,
                2 => be(q
                    .as_quantizer_impl::<2>()
                    .map(|x| Backend::new(Spherical::new(x))))?,
                _ => be(q
                    .as_quantizer_impl::<4>()
                    .map(|x| Backend::new(Spherical::new(x))))?,
            }
        }
        _ => {
            use diskann_quantization::{
                Parallelism,
                cancel::DontCancel,
                product::{self, train::TrainQuantizer},
                random,
                views::ChunkOffsets,
            };
            let d = std::num::NonZeroUsize::new(dim).ok_or((E_ARG, "dim 0".to_string()))?;
            let chunks = std::num::NonZeroUsize::new(p.pq_chunks)
                .ok_or((E_ARG, "pq_chunks 0".to_string()))?;
            let table = product::train::LightPQTrainingParameters::new(256, 2)
                .train(
                    view,
                    ChunkOffsets::partition(d, chunks)
                        .map_err(lib("pq_chunks"))?
                        .as_view(),
                    Parallelism::Sequential,
                    &random::StdRngBuilder::new(p.seed),
                    &DontCancel,
                )
                .map_err(lib("product training"))?;
            let m = if ix.cosine {
                quantized::product::Metric::Cosine
            } else {
                quantized::product::Metric::SquaredL2
            };
            Backend::new(quantized::product::Product::new(table, m, None).map_err(lib("product"))?)
        }
    };
    let cfg = Quantized::config(backend, cap, max_degree_of(&g), start_point, rerank)
        .map_err(lib("quantized config"))?;
    let index = Index::<Quantized, u64>::new(cfg, g).map_err(lib("index"))?;
    Ok(Box::new(index))
}

fn text_of(params: *const c_char) -> String {
    if params.is_null() {
        String::new()
    } else {
        // SAFETY: a C string (header)
        unsafe { CStr::from_ptr(params) }
            .to_string_lossy()
            .into_owned()
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bk_abi_version() -> u32 {
    1
}

#[unsafe(no_mangle)]
pub extern "C" fn bk_capabilities() -> *const c_char {
    static CAPS: OnceLock<CString> = OnceLock::new();
    CAPS.get_or_init(|| {
        let v = serde_json::json!({
            "cpu_features": cpu::cpu_features(),
            "name": "diskann3", "version": "0.64.0+main", "commit": COMMIT, "license": "MIT", "language": "rust",
            "metrics": ["l2", "cosine"], "code_widths": [32, 16, 8, 4, 2, 1],
            "code_note": "params repr=full (float32 graph, vectors float32 in RAM), scalar (bits 1,2,4,8), spherical (bits 1,2,4; rotation, no data-dependent codebook), product (pq_chunks x 8 bits, trained k-means); rerank=f16 keeps a float16 copy in RAM that ranks the candidates, none ranks by code distance; scalar, spherical and product train on the rows of bk_build and answer a bk_add before it with BK_E_STATE (add_before_build is true for the default repr full)",
            "rerank": "fp32 in ram (repr full); fp16 in ram (quantized, rerank f16); codes (rerank none)",
            "vectors": "ram", "borrows_vectors": false,
            "native_update": false, "native_delete": true,
            "delete_note": "Write::delete: the library's in-place two-hop repair with 3 replacements, the slot is retired at once and reusable after an epoch advance (bk_maintain = Index::try_reclaim); edges into a deleted slot that the repair did not reach stay (diskann-inmem has no public consolidation sweep); capacity is fixed at open",
            // the library's own words at the pinned commit, diskann-inmem/src/epoch.rs: epoch-based reclamation implements "read-heavy algorithms
            // with a moderate level of concurrent writes", and "Many threads can use this interface concurrently" (read_guard and write_guard)
            "search_beside_write": true,
            "filters": true, "add_before_build": true, "maintain": true, "maintain_concurrent": true, "persist": false,
            "effort_name": "search_L (Knn::new(L, beam=1); at least k)",
            "effort_grid": [10, 16, 24, 32, 48, 64, 96, 128, 192, 256, 384, 512, 768], "effort_auto": false, "abi": 1
        });
        CString::new(v.to_string()).unwrap_or_default()
    })
    .as_ptr()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_open(
    dim: u32,
    metric: c_int,
    params_json: *const c_char,
    threads: u32,
    out: *mut *mut bk_index,
) -> c_int {
    guard(std::ptr::null(), || {
        if out.is_null() {
            return arg("out is NULL");
        }
        // SAFETY: out is non-null and writable
        unsafe { *out = std::ptr::null_mut() };
        if dim == 0 || dim > 65_536 {
            return arg("dim must be 1..65536");
        }
        if threads == 0 {
            return arg("threads must be >= 1");
        }
        let cosine = match metric {
            0 => false,
            1 => true,
            _ => return arg("unknown metric"),
        };
        let text = text_of(params_json);
        let params = parse_params(&text)?;
        let h = Box::new(bk_index {
            dim: dim as usize,
            cosine,
            threads: threads as usize,
            capacity: AtomicUsize::new(params.capacity.unwrap_or(0)),
            params,
            core: OnceLock::new(),
            live: Mutex::new(HashSet::new()),
            tags: RwLock::new(Tags::default()),
            reclaimed: AtomicUsize::new(0),
            removed: AtomicUsize::new(0),
            settled: AtomicUsize::new(0),
            quiet: Mutex::new((0, 0)),
            slot_waits: AtomicUsize::new(0),
            params_text: text,
        });
        // SAFETY: out is writable
        unsafe { *out = Box::into_raw(h) };
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_load(
    _path: *const c_char,
    _dim: u32,
    _metric: c_int,
    _params_json: *const c_char,
    _threads: u32,
    out: *mut *mut bk_index,
) -> c_int {
    guard(std::ptr::null(), || {
        if !out.is_null() {
            // SAFETY: writable
            unsafe { *out = std::ptr::null_mut() };
        }
        Err((E_UNSUPPORTED, "diskann-inmem has no save and load".into()))
    })
}

fn ensure_capacity(ix: &bk_index, rows: usize) -> usize {
    let c = ix.capacity.load(Ordering::Relaxed);
    if c > 0 {
        // a build larger than the capacity asked for: the library is made for the rows, and that is what is full
        ix.capacity.store(c.max(rows), Ordering::Relaxed);
        return c.max(rows);
    }
    // no hint: room for the rows and some growth
    let c = rows + rows / 2 + 1024;
    ix.capacity.store(c, Ordering::Relaxed);
    c
}

/// Where the rows of a build come from: all of them at one address (bk_build), or read a block at a time (bk_build_from).
#[derive(Clone, Copy)]
enum Src {
    All(*const f32),
    From(
        unsafe extern "C" fn(*mut std::ffi::c_void, u64, u64) -> *const f32,
        *mut std::ffi::c_void,
        usize,
    ),
}
impl Src {
    /// The most rows of one `rows` call.
    fn block(&self, n: usize) -> usize {
        match self {
            Src::All(_) => n,
            Src::From(_, _, b) => (*b).clamp(1, n),
        }
    }
    /// Rows `first .. first + count`, valid until the next call.
    ///
    /// # Safety
    /// The caller's pointer or reader holds those rows (bakeoff.h), and no earlier slice is used after this call.
    unsafe fn rows<'a>(&self, first: usize, count: usize, dim: usize) -> R<&'a [f32]> {
        // SAFETY: the caller's promise
        unsafe {
            let p = match *self {
                Src::All(p) => p.add(first * dim),
                Src::From(f, ctx, _) => f(ctx, first as u64, count as u64),
            };
            if p.is_null() {
                return Err((E_INTERNAL, "bk_build_from: the rows cannot be read".into()));
            }
            Ok(std::slice::from_raw_parts(p, count * dim))
        }
    }
}

/// `tags` is NULL or one tag per row (all 0).
unsafe fn build_rows(
    h: *mut bk_index,
    n: u64,
    ids: *const u64,
    src: Src,
    tags: *const u32,
) -> c_int {
    guard(h, || {
        let ix = handle(h)?;
        if n > 0 && (ids.is_null() || matches!(src, Src::All(p) if p.is_null())) {
            return arg("ids or vectors is NULL");
        }
        if ix.core.get().is_some() {
            return Err((E_STATE, "bk_build needs an empty index".into()));
        }
        if n == 0 {
            return Ok(());
        }
        let n = n as usize;
        // SAFETY: n ids (header)
        let ids = unsafe { std::slice::from_raw_parts(ids, n) };
        let mut seen = HashSet::with_capacity(n);
        for id in ids {
            if *id > i64::MAX as u64 {
                return arg("ids above 2^63 - 1 are not supported");
            }
            if !seen.insert(*id) {
                return arg("duplicate id in bk_build");
            }
        }
        let (dim, block) = (ix.dim, src.block(n));
        for at in (0..n).step_by(block) {
            // SAFETY: rows of the build; the slice of the block before is done with
            let vs = unsafe { src.rows(at, block.min(n - at), dim)? };
            if vs.iter().any(|x| !x.is_finite()) {
                return arg("a vector has a non-finite component");
            }
            // every row, not only the sampled ones: a zero row found by a worker would end as BK_E_INTERNAL
            if ix.cosine && vs.chunks_exact(dim).any(|r| r.iter().all(|x| *x == 0.0)) {
                return arg("a zero vector under cosine");
            }
        }
        // training sample: train_rows rows spread evenly over the build rows (all of them when there are no more), unit length for cosine.
        // It is a copy of ours and counts in the peak memory of the load.
        let m = n.min(ix.params.train_rows.max(1));
        let mut sample = Vec::with_capacity(m * dim);
        let mut buf = Vec::new();
        for k in 0..m {
            let i = (k as u128 * n as u128 / m as u128) as usize;
            // SAFETY: one row, copied before the next call
            let v = unsafe { src.rows(i, 1, dim)? };
            sample.extend_from_slice(prepared(ix, v, &mut buf)?);
        }
        let core = make_core(ix, &sample, ensure_capacity(ix, n))?;
        drop(sample);
        // the adds: `threads` workers, each its own `Write` for a short run of rows (the library is built for concurrent inserts)
        let failed: Mutex<Option<String>> = Mutex::new(None);
        for at in (0..n).step_by(block) {
            let count = block.min(n - at);
            // SAFETY: the workers of the part before have ended
            let vs = unsafe { src.rows(at, count, dim)? };
            let next = AtomicUsize::new(0);
            std::thread::scope(|s| {
                for _ in 0..ix.threads.min(count).max(1) {
                    s.spawn(|| {
                        let mut buf = Vec::new();
                        loop {
                            let i = next.fetch_add(1, Ordering::Relaxed);
                            if i >= count || failed.lock().map(|f| f.is_some()).unwrap_or(true) {
                                return;
                            }
                            let r = prepared(ix, &vs[i * dim..(i + 1) * dim], &mut buf)
                                .map_err(|e| e.1)
                                .and_then(|v| core.insert(v, ids[at + i]));
                            if let Err(e) = r {
                                if let Ok(mut f) = failed.lock() {
                                    f.get_or_insert(e);
                                }
                                return;
                            }
                        }
                    });
                }
            });
        }
        if let Some(e) = failed.into_inner().ok().flatten() {
            return Err((E_INTERNAL, format!("build: {e}")));
        }
        *ix.live.lock().unwrap_or_else(|e| e.into_inner()) = seen;
        ix.core
            .set(core)
            .map_err(|_| (E_STATE, "bk_build needs an empty index".to_string()))?;
        let mut t = ix.tags.write().unwrap_or_else(|e| e.into_inner());
        // SAFETY: n ids and, when not NULL, n tags (header)
        for (i, id) in ids.iter().enumerate() {
            let tag = if tags.is_null() {
                0
            } else {
                unsafe { *tags.add(i) }
            };
            t.add(*id, tag);
        }
        trim_heap();
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_build(
    h: *mut bk_index,
    n: u64,
    ids: *const u64,
    vectors: *const f32,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe { build_rows(h, n, ids, Src::All(vectors), std::ptr::null()) }
}

unsafe fn add_row(h: *mut bk_index, id: u64, vector: *const f32, tag: u32) -> c_int {
    guard(h, || {
        let ix = handle(h)?;
        // SAFETY: dim floats (header)
        let v = unsafe { vec_of(vector, ix.dim)? };
        let mut buf = Vec::new();
        let v = prepared(ix, v, &mut buf)?;
        if id > i64::MAX as u64 {
            return arg("ids above 2^63 - 1 are not supported");
        }
        let mut live = ix.live.lock().unwrap_or_else(|e| e.into_inner());
        if live.contains(&id) {
            return Err((E_EXISTS, "id is live".into()));
        }
        if ix.core.get().is_none() {
            // an add before any build: only float32 needs no training
            let core = make_core(ix, &[], ensure_capacity(ix, 0))?;
            let _ = ix.core.set(core);
        }
        let core = ix.core.get().ok_or((E_STATE, "no index".to_string()))?;
        // before the row is there for a search to find
        ix.tags
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .add(id, tag);
        let mut inserted = core.insert(v, id);
        // Fewer live rows than slots and still no room: removed rows hold slots until the library's epoch has moved on (bk_maintain does that,
        // and so does this). A refused insert leaves nothing behind, so it is tried again.
        let cap = ix.capacity.load(Ordering::Relaxed);
        let no_slot = |r: &Result<(), String>| matches!(r, Err(e) if e.contains(NO_SLOT));
        if no_slot(&inserted) && live.len() < cap {
            ix.slot_waits.fetch_add(1, Ordering::Relaxed);
            let t = std::time::Instant::now();
            loop {
                for _ in 0..RECLAIM_ROUNDS {
                    ix.reclaimed
                        .fetch_add(core.reclaim().unwrap_or(0), Ordering::Relaxed);
                }
                inserted = core.insert(v, id);
                if !no_slot(&inserted) || t.elapsed() >= SLOT_WAIT {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        inserted.map_err(|e| {
            ix.tags
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(id);
            // the library's message when its slots are used up
            if live.len() >= cap || e.contains(NO_SLOT) {
                (
                    E_FULL,
                    format!("insert: the index is full ({} live rows, capacity {cap}): {e}", live.len()),
                )
            } else {
                (E_INTERNAL, format!("insert: {e}"))
            }
        })?;
        live.insert(id);
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_add(h: *mut bk_index, id: u64, vector: *const f32) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe { add_row(h, id, vector, 0) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_build_from(
    h: *mut bk_index,
    n: u64,
    ids: *const u64,
    rows: Option<unsafe extern "C" fn(*mut std::ffi::c_void, u64, u64) -> *const f32>,
    ctx: *mut std::ffi::c_void,
    block: u64,
) -> c_int {
    let Some(rows) = rows else {
        return fail(h, E_ARG, "rows is NULL");
    };
    // SAFETY: the pointers follow the header
    unsafe {
        build_rows(
            h,
            n,
            ids,
            Src::From(rows, ctx, block as usize),
            std::ptr::null(),
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_build_tagged_from(
    h: *mut bk_index,
    n: u64,
    ids: *const u64,
    tags: *const u32,
    rows: Option<unsafe extern "C" fn(*mut std::ffi::c_void, u64, u64) -> *const f32>,
    ctx: *mut std::ffi::c_void,
    block: u64,
) -> c_int {
    let Some(rows) = rows else {
        return fail(h, E_ARG, "rows is NULL");
    };
    if n > 0 && tags.is_null() {
        return fail(h, E_ARG, "tags is NULL");
    }
    // SAFETY: the pointers follow the header
    unsafe { build_rows(h, n, ids, Src::From(rows, ctx, block as usize), tags) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_build_tagged(
    h: *mut bk_index,
    n: u64,
    ids: *const u64,
    vectors: *const f32,
    tags: *const u32,
) -> c_int {
    if n > 0 && tags.is_null() {
        return fail(h, E_ARG, "tags is NULL");
    }
    // SAFETY: the pointers follow the header
    unsafe { build_rows(h, n, ids, Src::All(vectors), tags) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_add_tagged(
    h: *mut bk_index,
    id: u64,
    vector: *const f32,
    tag: u32,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe { add_row(h, id, vector, tag) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_update(h: *mut bk_index, _id: u64, vector: *const f32) -> c_int {
    guard(h, || {
        let ix = handle(h)?;
        // SAFETY: dim floats (header)
        unsafe { vec_of(vector, ix.dim)? };
        Err((
            E_UNSUPPORTED,
            "no library update: the driver calls remove and add".into(),
        ))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_remove(h: *mut bk_index, id: u64) -> c_int {
    guard(h, || {
        let ix = handle(h)?;
        let mut live = ix.live.lock().unwrap_or_else(|e| e.into_inner());
        if !live.contains(&id) {
            return Err((E_NOT_FOUND, "id is not live".into()));
        }
        let core = ix.core.get().ok_or((E_STATE, "no index".to_string()))?;
        core.delete(id)
            .map_err(|e| (E_INTERNAL, format!("delete: {e}")))?;
        ix.tags
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        live.remove(&id);
        ix.removed.fetch_add(1, Ordering::Relaxed);
        Ok(())
    })
}

/// `tag`: only the rows of that owner.
#[allow(clippy::too_many_arguments)]
unsafe fn search_rows(
    h: *mut bk_index,
    query: *const f32,
    k: u32,
    effort: f64,
    tag: Option<u32>,
    out_ids: *mut u64,
    out_distances: *mut f32,
    out_n: *mut u32,
) -> c_int {
    guard(h, || {
        let ix = handle(h)?;
        if out_ids.is_null() || out_distances.is_null() || out_n.is_null() {
            return arg("NULL argument");
        }
        // SAFETY: dim floats (header)
        let q = unsafe { vec_of(query, ix.dim)? };
        if k == 0 {
            return arg("k must be >= 1");
        }
        if !(effort.is_finite() && effort > 0.0) {
            return arg("effort must be a positive number (no default: effort_auto is false)");
        }
        // SAFETY: out_n is writable
        unsafe { *out_n = 0 };
        let mut buf = Vec::new();
        let q = prepared(ix, q, &mut buf)?;
        let Some(core) = ix.core.get() else {
            return Ok(());
        };
        let k = k as usize;
        let l = (effort as usize).max(k);
        let knn = Knn::new(l, Some(ix.params.beam)).map_err(lib("search"))?;
        // SAFETY: room for k entries each (header)
        let (ids, ds) = unsafe {
            (
                std::slice::from_raw_parts_mut(out_ids, k),
                std::slice::from_raw_parts_mut(out_distances, k),
            )
        };
        // no filter here: the library hides a deleted row itself, and a row that it should not return has to be seen by the driver
        let n = match tag {
            None => core.search(q, knn, ids, ds),
            Some(tag) => {
                let tags = ix.tags.read().unwrap_or_else(|e| e.into_inner());
                core.search_filtered(q, knn, &|id| tags.get(id) == tag, ids, ds)
            }
        }
        .map_err(|e| (E_INTERNAL, format!("search: {e}")))?;
        for d in ds.iter_mut().take(n) {
            if ix.cosine {
                // the library's normalized cosine distance is 1 - cos already; keep it non-negative
                *d = d.max(0.0);
            }
        }
        // SAFETY: out_n is writable
        unsafe { *out_n = n as u32 };
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_search(
    h: *mut bk_index,
    query: *const f32,
    k: u32,
    effort: f64,
    out_ids: *mut u64,
    out_distances: *mut f32,
    out_n: *mut u32,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe { search_rows(h, query, k, effort, None, out_ids, out_distances, out_n) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_search_filtered(
    h: *mut bk_index,
    query: *const f32,
    k: u32,
    effort: f64,
    tag: u32,
    out_ids: *mut u64,
    out_distances: *mut f32,
    out_n: *mut u32,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        search_rows(
            h,
            query,
            k,
            effort,
            Some(tag),
            out_ids,
            out_distances,
            out_n,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_maintain(
    h: *mut bk_index,
    _budget_us: u64,
    did_work: *mut u32,
) -> c_int {
    guard(h, || {
        let ix = handle(h)?;
        if did_work.is_null() {
            return arg("did_work is NULL");
        }
        // SAFETY: writable
        unsafe { *did_work = 0 };
        if let Some(core) = ix.core.get() {
            let before = ix.removed.load(Ordering::Relaxed);
            let moved = core.reclaim();
            let n = moved.unwrap_or(0);
            let mut quiet = ix.quiet.lock().unwrap_or_else(|e| e.into_inner());
            match moved {
                Some(0) => {
                    if quiet.0 == 0 {
                        quiet.1 = before;
                    }
                    quiet.0 += 1;
                    if quiet.0 >= RECLAIM_ROUNDS {
                        ix.settled.fetch_max(quiet.1, Ordering::Relaxed);
                        quiet.0 = 0;
                    }
                }
                Some(_) => quiet.0 = 0,
                None => {}
            }
            // removed rows not yet known to be free, and the epoch moved: that is work too, so that a drain goes on until they are (at most
            // `RECLAIM_ROUNDS` quiet calls, then `settled` has caught up)
            let pending = moved.is_some()
                && ix.removed.load(Ordering::Relaxed)
                    > ix.reclaimed
                        .load(Ordering::Relaxed)
                        .saturating_add(n)
                        .max(ix.settled.load(Ordering::Relaxed));
            drop(quiet);
            if pending {
                // SAFETY: writable
                unsafe { *did_work = 1 };
            }
            if n > 0 {
                ix.reclaimed.fetch_add(n, Ordering::Relaxed);
                // SAFETY: writable
                unsafe { *did_work = 1 };
            }
        }
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_stats(
    h: *mut bk_index,
    buf: *mut c_char,
    cap: usize,
    needed: *mut usize,
) -> c_int {
    guard(h, || {
        let ix = handle(h)?;
        let live = ix.live.lock().unwrap_or_else(|e| e.into_inner()).len();
        let p = &ix.params;
        // retired slots that are not yet free: an upper bound until the epoch has moved with nothing left, because an add that drains the
        // library's queue itself is not counted by us.
        let dead = ix
            .removed
            .load(Ordering::Relaxed)
            .saturating_sub(
                ix.reclaimed
                    .load(Ordering::Relaxed)
                    .max(ix.settled.load(Ordering::Relaxed)),
            )
            .min(ix.capacity.load(Ordering::Relaxed).saturating_sub(live));
        let v = serde_json::json!({
            "dead_rows": dead, "slot_waits": ix.slot_waits.load(Ordering::Relaxed),
            "live": live, "capacity": ix.capacity.load(Ordering::Relaxed), "reclaimed_slots": ix.reclaimed.load(Ordering::Relaxed),
            "repr": p.repr, "bits": p.bits, "rerank_f16": p.rerank_f16, "R": p.degree, "max_degree": p.max_degree,
            "L_build": p.l_build, "alpha": p.alpha, "build_threads": ix.threads, "params": ix.params_text, "train_rows": p.train_rows, "commit": COMMIT,
            "search_threads": 1,
        })
        .to_string();
        if !needed.is_null() {
            // SAFETY: writable
            unsafe { *needed = v.len() + 1 };
        }
        if buf.is_null() || cap < v.len() + 1 {
            return arg("stats buffer too small");
        }
        // SAFETY: cap bytes at buf, v.len() + 1 <= cap
        unsafe {
            std::ptr::copy_nonoverlapping(v.as_ptr(), buf as *mut u8, v.len());
            *buf.add(v.len()) = 0;
        }
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_save(h: *mut bk_index, _path: *const c_char) -> c_int {
    guard(h, || {
        handle(h)?;
        Err((E_UNSUPPORTED, "diskann-inmem has no save and load".into()))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_last_error(h: *mut bk_index) -> *const c_char {
    TLS_ERR.with(|e| {
        let e = e.borrow();
        // valid until the next failure on this thread
        if e.0 == h as usize {
            e.1.as_ptr()
        } else {
            c"".as_ptr()
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_close(h: *mut bk_index) -> c_int {
    if !h.is_null() {
        // SAFETY: the handle came from Box::into_raw and is closed once
        let b = unsafe { Box::from_raw(h) };
        let _ = catch_unwind(AssertUnwindSafe(|| drop(b)));
    }
    OK
}

#[cfg(test)]
mod tests {
    #[test]
    fn capabilities_are_json() {
        let c = unsafe { std::ffi::CStr::from_ptr(super::bk_capabilities()) }
            .to_str()
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(c).unwrap();
        assert_eq!(v["abi"], 1);
    }
    #[test]
    fn params_are_checked() {
        assert!(super::parse_params(r#"{"repr":"scalar","bits":8}"#).is_ok());
        assert!(super::parse_params(r#"{"repr":"scalar","bits":3}"#).is_err());
        assert!(super::parse_params(r#"{"repr":"spherical","bits":8}"#).is_err());
        assert!(super::parse_params(r#"{"repr":"nope"}"#).is_err());
        assert!(super::parse_params("").is_ok());
    }

    // a small end-to-end check of every representation through the C functions (the shared conformance test runs the default params only)
    fn run_repr(params: &str, cosine: bool) {
        use super::*;
        let dim = 32usize;
        let n = 1500usize;
        let mut x = 12345u64;
        let mut rnd = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            ((x >> 11) as f64 / (1u64 << 53) as f64) as f32 - 0.5
        };
        let data: Vec<f32> = (0..(n + 100) * dim).map(|_| rnd()).collect();
        let ids: Vec<u64> = (1..=n as u64).collect();
        let text = CString::new(params).unwrap();
        let mut h: *mut bk_index = std::ptr::null_mut();
        unsafe {
            assert_eq!(
                bk_open(dim as u32, cosine as c_int, text.as_ptr(), 2, &mut h),
                0
            );
            assert_eq!(
                bk_build(h, n as u64, ids.as_ptr(), data.as_ptr()),
                0,
                "{params}"
            );
            let (mut oi, mut od, mut on) = ([0u64; 10], [0f32; 10], 0u32);
            // every stored vector finds itself with a wide search
            let mut hit = 0;
            for i in (0..n).step_by(15) {
                assert_eq!(
                    bk_search(
                        h,
                        data.as_ptr().add(i * dim),
                        10,
                        256.0,
                        oi.as_mut_ptr(),
                        od.as_mut_ptr(),
                        &mut on
                    ),
                    0
                );
                hit += (on > 0 && oi[0] == ids[i]) as usize;
            }
            assert!(hit >= 95, "{params}: only {hit} of 100 found themselves");
            // remove a third, never returned afterwards
            for id in ids.iter().step_by(3) {
                assert_eq!(bk_remove(h, *id), 0);
            }
            let mut m = 0u32;
            for _ in 0..50 {
                bk_maintain(h, 1000, &mut m);
            }
            for i in (0..n).step_by(7) {
                assert_eq!(
                    bk_search(
                        h,
                        data.as_ptr().add(i * dim),
                        10,
                        64.0,
                        oi.as_mut_ptr(),
                        od.as_mut_ptr(),
                        &mut on
                    ),
                    0
                );
                for id in oi.iter().take(on as usize) {
                    assert!(
                        *id % 3 != 1 || *id > n as u64,
                        "{params}: a removed id came back: {id}"
                    );
                }
            }
            // a new row is found at once; a removed id can come back
            assert_eq!(bk_add(h, 9001, data.as_ptr().add(n * dim)), 0);
            assert_eq!(
                bk_search(
                    h,
                    data.as_ptr().add(n * dim),
                    1,
                    128.0,
                    oi.as_mut_ptr(),
                    od.as_mut_ptr(),
                    &mut on
                ),
                0
            );
            assert!(
                on == 1 && oi[0] == 9001,
                "{params}: the new row is not found"
            );
            assert_eq!(bk_add(h, 9001, data.as_ptr().add(n * dim)), E_EXISTS);
            assert_eq!(bk_remove(h, 9002), E_NOT_FOUND);
            assert_eq!(bk_close(h), 0);
        }
    }
    /// capacity = the rows of the build plus `margin`: the streams' remove and add, one thread, with and without bk_maintain beside it.
    fn churn_at(margin: usize, maintain: bool) {
        use super::*;
        let (dim, n) = (32usize, 3000usize);
        let data: Vec<f32> = (0..(4 * n) * dim)
            .map(|i| ((i as u64).wrapping_mul(2654435761) % 1009) as f32 - 504.0)
            .collect();
        let ids: Vec<u64> = (1..=n as u64).collect();
        let text = CString::new(format!(
            r#"{{"repr":"scalar","bits":8,"rerank":"none","capacity":{}}}"#,
            n + margin
        ))
        .unwrap();
        let mut h: *mut bk_index = std::ptr::null_mut();
        unsafe {
            assert_eq!(bk_open(dim as u32, 0, text.as_ptr(), 2, &mut h), 0);
            assert_eq!(bk_build(h, n as u64, ids.as_ptr(), data.as_ptr()), 0);
            let stop = std::sync::atomic::AtomicBool::new(false);
            let addr = h as usize;
            std::thread::scope(|s| {
                // also when an assertion fails: the scope waits for the maintenance loop
                struct Stop<'a>(&'a std::sync::atomic::AtomicBool);
                impl Drop for Stop<'_> {
                    fn drop(&mut self) {
                        self.0.store(true, Ordering::Relaxed);
                    }
                }
                let _stop = Stop(&stop);
                if maintain {
                    s.spawn(|| {
                        let mut did = 0u32;
                        while !stop.load(Ordering::Relaxed) {
                            bk_maintain(addr as *mut bk_index, 1000, &mut did);
                        }
                    });
                }
                for i in 0..3 * n {
                    assert_eq!(bk_remove(h, i as u64 + 1), 0);
                    let v = data.as_ptr().add((n + i) * dim);
                    assert_eq!(bk_add(h, (n + i) as u64 + 1, v), 0, "row {i}, margin {margin}");
                }
            });
            // the drain, as the driver calls it: after it no removed row is left
            let mut did = 1u32;
            for _ in 0..1000 {
                if did == 0 {
                    break;
                }
                assert_eq!(bk_maintain(h, 1000, &mut did), 0);
            }
            assert_eq!(did, 0, "the drain does not end, margin {margin}");
            let ix = handle(h).unwrap();
            assert!(
                ix.removed.load(Ordering::Relaxed)
                    <= ix.reclaimed.load(Ordering::Relaxed).max(ix.settled.load(Ordering::Relaxed)),
                "removed rows left after the drain, margin {margin}"
            );
            // full: margin more rows fit, the next one is refused with BK_E_FULL, and a remove makes room again
            let v = data.as_ptr();
            for i in 0..margin {
                assert_eq!(bk_add(h, 100_000 + i as u64, v.add(i * dim)), 0);
            }
            assert_eq!(bk_add(h, 200_000, v), E_FULL);
            assert_eq!(bk_remove(h, 3 * n as u64 + 1), 0);
            assert_eq!(bk_add(h, 200_000, v), 0);
            assert_eq!(bk_close(h), 0);
        }
    }
    #[test]
    fn full_index_waits_for_retired_slots_and_refuses_beyond() {
        for maintain in [false, true] {
            churn_at(0, maintain);
            churn_at(16, maintain);
        }
    }
    #[test]
    fn every_representation_works() {
        for cosine in [false, true] {
            for p in [
                r#"{"repr":"full","capacity":3000}"#,
                r#"{"repr":"scalar","bits":8,"capacity":3000}"#,
                r#"{"repr":"scalar","bits":4,"rerank":"none","capacity":3000}"#,
                r#"{"repr":"spherical","bits":4,"capacity":3000}"#,
                r#"{"repr":"spherical","bits":1,"capacity":3000}"#,
                r#"{"repr":"product","pq_chunks":8,"capacity":3000}"#,
                // fewer training rows than rows: the spread sample
                r#"{"repr":"scalar","bits":8,"train_rows":500,"capacity":3000}"#,
            ] {
                run_repr(p, cosine);
            }
        }
    }
}
