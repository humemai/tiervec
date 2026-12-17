//! The C interface of the tiervec Rust build.
//!
//! Opaque handles (`TvFlat`, `TvIvf`, `TvTier`), functions that return a status code (`TV_OK` is 0), and the text of the last error of the
//! calling thread in `tv_last_error`. No Rust panic crosses the boundary: a panic is caught and returned as `TV_ERR_PANIC`. Every function
//! that takes a pointer says what it may be; a null pointer where one is not allowed is `TV_ERR_NULL`, not undefined behavior. Strings are
//! NUL-terminated UTF-8. A vector is `len` floats; its length must equal the dimension of the index (`TV_ERR_ARGUMENT` otherwise).
//!
//! The header `include/tiervec.h` is generated from this file by cbindgen and checked in; `cargo test -p tiervec-c` fails when it is stale
//! (`TIERVEC_BLESS=1` rewrites it), so a change of the interface shows in review. `TV_API_VERSION_MAJOR` changes when a function or a
//! constant is removed or changes meaning, `TV_API_VERSION_MINOR` when one is added.
//!
//! Metrics: `TV_METRIC_COSINE` 0, `TV_METRIC_DOT` 1, `TV_METRIC_L2` 2 (the ordinals of the Java enum). Codes: `TV_QUANT_NONE` 0,
//! `TV_QUANT_SQ8` 1, `TV_QUANT_BINARY` 2 (flat index only). A score is higher for a better match under every metric.

// the whole file is the boundary: every function is `unsafe` for its pointers, and says so in its header comment
#![allow(clippy::missing_safety_doc)]

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};

use tiervec::{
    Config, Error, FlatIndex, IdFilter, IvfIndex, IvfParams, Metric, Quant, Scratch, SearchParams,
    Sq8Kernel, SumOrder, TieredIndex,
};

pub const TV_API_VERSION_MAJOR: u32 = 0;
pub const TV_API_VERSION_MINOR: u32 = 1;

pub const TV_OK: i32 = 0;
/// an argument is out of range, or a vector has the wrong length
pub const TV_ERR_ARGUMENT: i32 = 1;
/// the operating system refused a read or a write
pub const TV_ERR_IO: i32 = 2;
/// a checksum, a length or a structure check of a file failed
pub const TV_ERR_CORRUPT: i32 = 3;
/// a newer format, or something this build does not do yet
pub const TV_ERR_UNSUPPORTED: i32 = 4;
/// another process or tier holds the directory
pub const TV_ERR_LOCKED: i32 = 5;
/// the tier is closed
pub const TV_ERR_CLOSED: i32 = 6;
/// the files belong to another index definition
pub const TV_ERR_MISMATCH: i32 = 7;
/// the memory budget cannot hold a build
pub const TV_ERR_BUILD_REFUSED: i32 = 8;
/// the directory has no manifest
pub const TV_ERR_NO_MANIFEST: i32 = 9;
/// a Rust panic was caught at the boundary
pub const TV_ERR_PANIC: i32 = 10;
/// a pointer that must not be null was null
pub const TV_ERR_NULL: i32 = 11;
/// a search stopped because its context said so
pub const TV_ERR_SEARCH_CANCELLED: i32 = 12;

pub const TV_METRIC_COSINE: i32 = 0;
pub const TV_METRIC_DOT: i32 = 1;
pub const TV_METRIC_L2: i32 = 2;

pub const TV_QUANT_NONE: i32 = 0;
pub const TV_QUANT_SQ8: i32 = 1;
pub const TV_QUANT_BINARY: i32 = 2;

/// the scan of an SQ8 flat index: `TV_SQ8_I8` 0, `TV_SQ8_F8` 1, `TV_SQ8_F8X4` 2 (the default), `TV_SQ8_BLOCK` 3
pub const TV_SQ8_I8: i32 = 0;
pub const TV_SQ8_F8: i32 = 1;
pub const TV_SQ8_F8X4: i32 = 2;
pub const TV_SQ8_BLOCK: i32 = 3;

/// A flat index (exact, SQ8 or binary scan). Free it with `tv_flat_free`.
pub struct TvFlat(FlatIndex);

/// An IVF index. Free it with `tv_ivf_free`.
pub struct TvIvf(IvfIndex);

/// A tiered index: tail, segments, seal, merge, checkpoint. Free it with `tv_tier_free`, which closes it first.
pub struct TvTier(TieredIndex);

/// An allowed-id filter for a search: `allow(ctx, id)` is called for the ids that the search looks at and returns whether the id may be
/// returned. A null `allow` is no filter. The function must not call back into the index and must not unwind.
#[repr(C)]
pub struct TvFilter {
    pub allow: Option<unsafe extern "C" fn(ctx: *mut c_void, id: i64) -> bool>,
    pub ctx: *mut c_void,
}

struct CFilter<'a>(&'a TvFilter);

impl IdFilter for CFilter<'_> {
    fn allows(&self, id: i64) -> bool {
        match self.0.allow {
            // SAFETY: the caller of the search promised that the function and its context are valid for the call
            Some(f) => unsafe { f(self.0.ctx, id) },
            None => true,
        }
    }
}

thread_local! {
    static LAST_ERROR: RefCell<CString> = RefCell::new(CString::default());
}

fn set_error(message: &str) {
    let text = CString::new(message.replace('\0', " ")).unwrap_or_default();
    LAST_ERROR.with(|e| *e.borrow_mut() = text);
}

/// The text of the last error of the calling thread, NUL-terminated. The pointer is valid until the next call of this library on the same
/// thread. Empty when there was none. Do not free it.
#[unsafe(no_mangle)]
pub extern "C" fn tv_last_error() -> *const c_char {
    LAST_ERROR.with(|e| e.borrow().as_ptr())
}

/// The version of this interface, `major << 16 | minor`.
#[unsafe(no_mangle)]
pub extern "C" fn tv_api_version() -> u32 {
    (TV_API_VERSION_MAJOR << 16) | TV_API_VERSION_MINOR
}

fn code(e: &Error) -> i32 {
    match e {
        Error::Io { .. } => TV_ERR_IO,
        Error::Corrupt { .. } => TV_ERR_CORRUPT,
        Error::Unsupported(_) => TV_ERR_UNSUPPORTED,
        Error::NoManifest(_) => TV_ERR_NO_MANIFEST,
        Error::Argument(_) => TV_ERR_ARGUMENT,
        Error::Locked(_) => TV_ERR_LOCKED,
        Error::Closed => TV_ERR_CLOSED,
        Error::Mismatch(_) => TV_ERR_MISMATCH,
        Error::BuildRefused { .. } => TV_ERR_BUILD_REFUSED,
        Error::SearchCancelled { .. } => TV_ERR_SEARCH_CANCELLED,
    }
}

/// runs `f`, turns its error into a code and the thread's last error, and a panic into `TV_ERR_PANIC`
fn run(f: impl FnOnce() -> Result<(), Error>) -> i32 {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => TV_OK,
        Ok(Err(e)) => {
            set_error(&e.to_string());
            code(&e)
        }
        Err(_) => {
            set_error("a panic was caught at the C boundary");
            TV_ERR_PANIC
        }
    }
}

fn null(what: &str) -> Error {
    Error::Argument(format!("{what} is null"))
}

/// a status for `run` that is `TV_ERR_NULL`: a null pointer is its own code
fn run_ptrs(ok: bool, what: &str, f: impl FnOnce() -> Result<(), Error>) -> i32 {
    if !ok {
        set_error(&format!("{what} is null"));
        return TV_ERR_NULL;
    }
    run(f)
}

fn metric_of(m: i32) -> Result<Metric, Error> {
    match m {
        TV_METRIC_COSINE => Ok(Metric::Cosine),
        TV_METRIC_DOT => Ok(Metric::Dot),
        TV_METRIC_L2 => Ok(Metric::L2),
        _ => Err(Error::Argument(format!("unknown metric {m}"))),
    }
}

fn quant_of(q: i32) -> Result<Quant, Error> {
    match q {
        TV_QUANT_NONE => Ok(Quant::None),
        TV_QUANT_SQ8 => Ok(Quant::Sq8),
        TV_QUANT_BINARY => Ok(Quant::Binary),
        _ => Err(Error::Argument(format!("unknown quant {q}"))),
    }
}

fn sq8_of(k: i32) -> Result<Sq8Kernel, Error> {
    match k {
        TV_SQ8_I8 => Ok(Sq8Kernel::I8),
        TV_SQ8_F8 => Ok(Sq8Kernel::F8),
        TV_SQ8_F8X4 => Ok(Sq8Kernel::F8x4),
        TV_SQ8_BLOCK => Ok(Sq8Kernel::Block),
        _ => Err(Error::Argument(format!("unknown SQ8 kernel {k}"))),
    }
}

unsafe fn text<'a>(p: *const c_char, what: &str) -> Result<&'a str, Error> {
    if p.is_null() {
        return Err(null(what));
    }
    // SAFETY: the caller passes a NUL-terminated string
    unsafe { CStr::from_ptr(p) }
        .to_str()
        .map_err(|_| Error::Argument(format!("{what} is not UTF-8")))
}

unsafe fn floats<'a>(p: *const f32, len: usize, what: &str) -> Result<&'a [f32], Error> {
    if p.is_null() {
        return Err(null(what));
    }
    // SAFETY: the caller passes `len` readable floats
    Ok(unsafe { std::slice::from_raw_parts(p, len) })
}

/// the settings of a tier, as text: lines `key=value`, the keys of `Config.toMap` of the Java build (`NULL` or empty: the defaults)
unsafe fn config_of(p: *const c_char) -> Result<Config, Error> {
    if p.is_null() {
        return Ok(Config::defaults());
    }
    // SAFETY: as `text`
    let t = unsafe { text(p, "config")? };
    let mut pairs = Vec::new();
    for line in t.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (k, v) = line
            .split_once('=')
            .ok_or_else(|| Error::Argument(format!("config line without '=': {line}")))?;
        pairs.push((k.trim().to_string(), v.trim().to_string()));
    }
    Config::from_map(pairs)
}

/// the results of a search: `k` slots are written at `out_ids` and `out_scores`, and `*out_n` is how many are valid (best first)
unsafe fn emit(hits: &[tiervec::Hit], out_ids: *mut i64, out_scores: *mut f32, out_n: *mut usize) {
    for (i, h) in hits.iter().enumerate() {
        // SAFETY: the caller passes room for `k` results, and `hits.len() <= k`
        unsafe {
            *out_ids.add(i) = h.id;
            *out_scores.add(i) = h.score;
        }
    }
    // SAFETY: checked non-null by the caller of `emit`
    unsafe { *out_n = hits.len() };
}

// ---------------------------------------------------------------------------------------------------------------------- flat index

/// Creates a flat index. `rerank` 0 is the default (SQ8 5, binary 10); `sq8` is a `TV_SQ8_*` code. On success `*out` is the handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_flat_new(
    dim: usize,
    metric: i32,
    quant: i32,
    rerank: usize,
    sq8: i32,
    out: *mut *mut TvFlat,
) -> i32 {
    run_ptrs(!out.is_null(), "out", || {
        let f = FlatIndex::with_options(
            dim,
            metric_of(metric)?,
            quant_of(quant)?,
            rerank,
            sq8_of(sq8)?,
            SumOrder::jvm_default(),
        )?;
        // SAFETY: `out` is non-null
        unsafe { *out = Box::into_raw(Box::new(TvFlat(f))) };
        Ok(())
    })
}

/// Frees a flat index; null is allowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_flat_free(h: *mut TvFlat) {
    if !h.is_null() {
        // SAFETY: the handle came from `tv_flat_new` or `tv_flat_load` and is freed once
        drop(catch_unwind(AssertUnwindSafe(|| {
            drop(unsafe { Box::from_raw(h) })
        })));
    }
}

/// Adds a vector of `len` floats; the second add of an id replaces its vector.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_flat_add(h: *mut TvFlat, id: i64, v: *const f32, len: usize) -> i32 {
    run_ptrs(!h.is_null() && !v.is_null(), "handle or vector", || {
        // SAFETY: non-null handle from this library; `v` as documented
        unsafe { (*h).0.add(id, floats(v, len, "vector")?) }
    })
}

/// Takes an id out; `*deleted` is whether it was live (`deleted` may be null).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_flat_delete(h: *mut TvFlat, id: i64, deleted: *mut bool) -> i32 {
    run_ptrs(!h.is_null(), "handle", || {
        // SAFETY: as above
        let was = unsafe { (*h).0.delete(id) };
        if !deleted.is_null() {
            // SAFETY: non-null and writable
            unsafe { *deleted = was };
        }
        Ok(())
    })
}

/// The top `k` of a query of `len` floats, best first. `filter` may be null. `out_ids` and `out_scores` have room for `k` entries;
/// `*out_n` is how many were written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_flat_search(
    h: *mut TvFlat,
    q: *const f32,
    len: usize,
    k: usize,
    filter: *const TvFilter,
    out_ids: *mut i64,
    out_scores: *mut f32,
    out_n: *mut usize,
) -> i32 {
    let ok = !h.is_null()
        && !q.is_null()
        && !out_ids.is_null()
        && !out_scores.is_null()
        && !out_n.is_null();
    run_ptrs(ok, "handle, query, out_ids, out_scores or out_n", || {
        // SAFETY: non-null handle from this library; `q` and `filter` as documented
        unsafe {
            let q = floats(q, len, "query")?;
            let cf = (!filter.is_null()).then(|| CFilter(&*filter));
            let hits = (*h)
                .0
                .search(q, k, cf.as_ref().map(|f| f as &dyn IdFilter))?;
            emit(&hits, out_ids, out_scores, out_n);
        }
        Ok(())
    })
}

/// The number of live vectors (0 for a null handle).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_flat_size(h: *const TvFlat) -> usize {
    // SAFETY: a handle from this library
    catch_unwind(|| {
        if h.is_null() {
            0
        } else {
            unsafe { (*h).0.size() }
        }
    })
    .unwrap_or(0)
}

/// Repacks the live vectors.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_flat_compact(h: *mut TvFlat) -> i32 {
    run_ptrs(!h.is_null(), "handle", || {
        // SAFETY: as above
        unsafe { (*h).0.compact() };
        Ok(())
    })
}

/// Writes the index to a file in the format of `FlatIndex.serialize` of the Java build.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_flat_save(h: *mut TvFlat, path: *const c_char) -> i32 {
    run_ptrs(!h.is_null() && !path.is_null(), "handle or path", || {
        // SAFETY: as above
        let path = unsafe { text(path, "path")? };
        let file = std::fs::File::create(path).map_err(|source| Error::Io {
            path: path.into(),
            source,
        })?;
        unsafe { (*h).0.serialize(std::io::BufWriter::new(file)) }
    })
}

/// Reads a file that `tv_flat_save` or `FlatIndex.serialize` wrote.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_flat_load(path: *const c_char, out: *mut *mut TvFlat) -> i32 {
    run_ptrs(!out.is_null() && !path.is_null(), "out or path", || {
        // SAFETY: a NUL-terminated string
        let path = unsafe { text(path, "path")? };
        let file = std::fs::File::open(path).map_err(|source| Error::Io {
            path: path.into(),
            source,
        })?;
        let f = FlatIndex::load(std::io::BufReader::new(file))?;
        // SAFETY: `out` is non-null
        unsafe { *out = Box::into_raw(Box::new(TvFlat(f))) };
        Ok(())
    })
}

// ---------------------------------------------------------------------------------------------------------------------- IVF index

/// Creates an IVF index. `nlist` 0 is `round(4 sqrt(n))` at train time, `nprobe` 0 is `max(8, nlist / 16)`, `train_at` is the live count
/// that starts the training (Java default 2000), `quant` is `TV_QUANT_NONE` or `TV_QUANT_SQ8`, `rerank` is the SQ8 rerank factor (5),
/// `overlap` is 1 or 2, `seed` the seed of k-means (42), `threads` the threads of k-means (0: up to 4).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_ivf_new(
    dim: usize,
    metric: i32,
    quant: i32,
    nlist: usize,
    nprobe: usize,
    train_at: usize,
    rerank: usize,
    overlap: usize,
    seed: i64,
    threads: usize,
    out: *mut *mut TvIvf,
) -> i32 {
    run_ptrs(!out.is_null(), "out", || {
        let mut p = IvfParams {
            nlist,
            nprobe,
            train_at,
            quant: quant_of(quant)?,
            rerank_factor: rerank,
            overlap,
            seed,
            ..IvfParams::default()
        };
        if threads > 0 {
            p.threads = threads;
        }
        let x = IvfIndex::new(dim, metric_of(metric)?, p, SumOrder::jvm_default())?;
        // SAFETY: `out` is non-null
        unsafe { *out = Box::into_raw(Box::new(TvIvf(x))) };
        Ok(())
    })
}

/// Frees an IVF index; null is allowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_ivf_free(h: *mut TvIvf) {
    if !h.is_null() {
        // SAFETY: the handle came from `tv_ivf_new` and is freed once
        drop(catch_unwind(AssertUnwindSafe(|| {
            drop(unsafe { Box::from_raw(h) })
        })));
    }
}

/// Adds a vector of `len` floats (all finite); the second add of an id replaces it. The index trains itself when the live count reaches
/// `train_at`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_ivf_add(h: *mut TvIvf, id: i64, v: *const f32, len: usize) -> i32 {
    run_ptrs(!h.is_null() && !v.is_null(), "handle or vector", || {
        // SAFETY: as in `tv_flat_add`
        unsafe { (*h).0.add(id, floats(v, len, "vector")?) }
    })
}

/// Takes an id out; `*deleted` is whether it was live (`deleted` may be null).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_ivf_delete(h: *mut TvIvf, id: i64, deleted: *mut bool) -> i32 {
    run_ptrs(!h.is_null(), "handle", || {
        // SAFETY: as in `tv_flat_delete`
        let was = unsafe { (*h).0.delete(id) };
        if !deleted.is_null() {
            // SAFETY: non-null and writable
            unsafe { *deleted = was };
        }
        Ok(())
    })
}

/// The top `k`; `nprobe` 0 is the configured default. Output as in `tv_flat_search`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_ivf_search(
    h: *mut TvIvf,
    q: *const f32,
    len: usize,
    k: usize,
    nprobe: usize,
    filter: *const TvFilter,
    out_ids: *mut i64,
    out_scores: *mut f32,
    out_n: *mut usize,
) -> i32 {
    let ok = !h.is_null()
        && !q.is_null()
        && !out_ids.is_null()
        && !out_scores.is_null()
        && !out_n.is_null();
    run_ptrs(ok, "handle, query, out_ids, out_scores or out_n", || {
        // SAFETY: as in `tv_flat_search`
        unsafe {
            let q = floats(q, len, "query")?;
            let cf = (!filter.is_null()).then(|| CFilter(&*filter));
            let hits = (*h)
                .0
                .search(q, k, cf.as_ref().map(|f| f as &dyn IdFilter), nprobe)?;
            emit(&hits, out_ids, out_scores, out_n);
        }
        Ok(())
    })
}

/// The number of live vectors (0 for a null handle).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_ivf_size(h: *const TvIvf) -> usize {
    // SAFETY: a handle from this library
    catch_unwind(|| {
        if h.is_null() {
            0
        } else {
            unsafe { (*h).0.size() }
        }
    })
    .unwrap_or(0)
}

/// The number of lists (0 until the index is trained).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_ivf_nlist(h: *const TvIvf) -> usize {
    // SAFETY: a handle from this library
    catch_unwind(|| {
        if h.is_null() {
            0
        } else {
            unsafe { (*h).0.nlist() }
        }
    })
    .unwrap_or(0)
}

/// Runs k-means again on the current vectors and publishes new lists; searches and writes go on meanwhile.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_ivf_retrain(h: *mut TvIvf) -> i32 {
    run_ptrs(!h.is_null(), "handle", || {
        // SAFETY: as above
        unsafe { (*h).0.retrain() };
        Ok(())
    })
}

/// Compacts every list that has deleted slots.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_ivf_compact(h: *mut TvIvf) -> i32 {
    run_ptrs(!h.is_null(), "handle", || {
        // SAFETY: as above
        unsafe { (*h).0.compact() };
        Ok(())
    })
}

// ---------------------------------------------------------------------------------------------------------------------- tiered index

/// Creates an empty tiered index in memory. `config` is `NULL` (the defaults) or lines `key=value` with the keys of the Java `Config`
/// text form (`graph.efSearch=100`, `maxSegmentRows=100000`, ...).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_tier_create(
    dim: usize,
    metric: i32,
    config: *const c_char,
    out: *mut *mut TvTier,
) -> i32 {
    run_ptrs(!out.is_null(), "out", || {
        // SAFETY: `config` is NULL or a NUL-terminated string
        let cfg = unsafe { config_of(config)? };
        let t = TieredIndex::create(dim, metric_of(metric)?, cfg)?;
        // SAFETY: `out` is non-null
        unsafe { *out = Box::into_raw(Box::new(TvTier(t))) };
        Ok(())
    })
}

/// Opens the newest valid generation of a directory that this library or the Java build wrote. It takes the lock of the directory and keeps
/// it until `tv_tier_close` or `tv_tier_free`. `config` as in `tv_tier_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_tier_open(
    dir: *const c_char,
    config: *const c_char,
    out: *mut *mut TvTier,
) -> i32 {
    run_ptrs(!out.is_null() && !dir.is_null(), "out or dir", || {
        // SAFETY: NUL-terminated strings
        let (dir, cfg) = unsafe { (text(dir, "dir")?, config_of(config)?) };
        let t = TieredIndex::open(dir, cfg)?;
        // SAFETY: `out` is non-null
        unsafe { *out = Box::into_raw(Box::new(TvTier(t))) };
        Ok(())
    })
}

/// Closes the tier (releasing the lock of its directory) and frees the handle; null is allowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_tier_free(h: *mut TvTier) {
    if !h.is_null() {
        // SAFETY: the handle came from `tv_tier_create` or `tv_tier_open` and is freed once
        drop(catch_unwind(AssertUnwindSafe(|| {
            let t = unsafe { Box::from_raw(h) };
            t.0.close();
        })));
    }
}

/// Closes the tier: later calls return `TV_ERR_CLOSED`, and the lock of the directory is released. The handle still has to be freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_tier_close(h: *mut TvTier) -> i32 {
    run_ptrs(!h.is_null(), "handle", || {
        // SAFETY: as above
        unsafe { (*h).0.close() };
        Ok(())
    })
}

/// Adds a vector of `len` floats; the second add of an id replaces it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_tier_add(h: *mut TvTier, id: i64, v: *const f32, len: usize) -> i32 {
    run_ptrs(!h.is_null() && !v.is_null(), "handle or vector", || {
        // SAFETY: as in `tv_flat_add`
        unsafe { (*h).0.add(id, floats(v, len, "vector")?) }
    })
}

/// Takes an id out; `*deleted` is whether it was live (`deleted` may be null).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_tier_delete(h: *mut TvTier, id: i64, deleted: *mut bool) -> i32 {
    run_ptrs(!h.is_null(), "handle", || {
        // SAFETY: as in `tv_flat_delete`
        let was = unsafe { (*h).0.delete(id)? };
        if !deleted.is_null() {
            // SAFETY: non-null and writable
            unsafe { *deleted = was };
        }
        Ok(())
    })
}

/// The top `k` with a beam of `ef` (0: the beam of the configuration), best first. Output as in `tv_flat_search`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_tier_search(
    h: *mut TvTier,
    q: *const f32,
    len: usize,
    k: usize,
    ef: usize,
    filter: *const TvFilter,
    out_ids: *mut i64,
    out_scores: *mut f32,
    out_n: *mut usize,
) -> i32 {
    let ok = !h.is_null()
        && !q.is_null()
        && !out_ids.is_null()
        && !out_scores.is_null()
        && !out_n.is_null();
    run_ptrs(ok, "handle, query, out_ids, out_scores or out_n", || {
        // SAFETY: as in `tv_flat_search`
        unsafe {
            let q = floats(q, len, "query")?;
            let tier = &(*h).0;
            let cf = (!filter.is_null()).then(|| CFilter(&*filter));
            let mut params = if ef == 0 {
                tier.default_params(k)
            } else {
                SearchParams::new(k, ef)
            };
            if let Some(f) = cf.as_ref() {
                params = params.filter(f as &dyn IdFilter);
            }
            let hits = tier.search(q, &params, &mut Scratch::new())?;
            emit(&hits, out_ids, out_scores, out_n);
        }
        Ok(())
    })
}

/// Seals the active tail into a graph segment now; `*sealed` is whether there was a tail to seal (`sealed` may be null).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_tier_seal_now(h: *mut TvTier, sealed: *mut bool) -> i32 {
    run_ptrs(!h.is_null(), "handle", || {
        // SAFETY: as above
        let did = unsafe { (*h).0.seal_now()? };
        if !sealed.is_null() {
            // SAFETY: non-null and writable
            unsafe { *sealed = did };
        }
        Ok(())
    })
}

/// Merges segments now (the policy of the configuration); `*merged` is whether a merge ran (`merged` may be null).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_tier_merge_now(h: *mut TvTier, merged: *mut bool) -> i32 {
    run_ptrs(!h.is_null(), "handle", || {
        // SAFETY: as above
        let did = unsafe { (*h).0.merge_now()? };
        if !merged.is_null() {
            // SAFETY: non-null and writable
            unsafe { *merged = did };
        }
        Ok(())
    })
}

/// Writes a generation to `dir` (segments, hidden rows, tail, manifest) that the Java build can open.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_tier_checkpoint(h: *mut TvTier, dir: *const c_char) -> i32 {
    run_ptrs(!h.is_null() && !dir.is_null(), "handle or dir", || {
        // SAFETY: as above
        unsafe { (*h).0.checkpoint(text(dir, "dir")?) }
    })
}

/// The number of live vectors (0 for a null handle).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_tier_len(h: *const TvTier) -> usize {
    // SAFETY: a handle from this library
    // the tier holds the host's `dyn HostEnv`, which is not `RefUnwindSafe`; a getter only reads, so a panic leaves nothing half-done
    catch_unwind(AssertUnwindSafe(|| {
        if h.is_null() {
            0
        } else {
            unsafe { (*h).0.len() }
        }
    }))
    .unwrap_or(0)
}

/// The number of sealed segments (0 for a null handle).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_tier_segment_count(h: *const TvTier) -> usize {
    // SAFETY: a handle from this library
    // the tier holds the host's `dyn HostEnv`, which is not `RefUnwindSafe`; a getter only reads, so a panic leaves nothing half-done
    catch_unwind(AssertUnwindSafe(|| {
        if h.is_null() {
            0
        } else {
            unsafe { (*h).0.segment_count() }
        }
    }))
    .unwrap_or(0)
}
