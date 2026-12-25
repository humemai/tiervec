//! tiervec's own core behind the C interface of include/bakeoff.h (humemai/tiervec#752). Reference adapter, Rust.
//!
//! It uses the library API of the crate `tiervec` with its default features: the in-memory `TieredIndex` (flat tail, sealed graph segments,
//! merges), no SQLite. Writes are `add` and `delete` (an update is a replace: `add` of a live id hides the old row). `bk_maintain` is one
//! `maintain_step` (a seal, a change of layout or a merge), which the library is built to run on a second thread beside writes and searches.
//! The adapter keeps the set of live ids, because the library replaces on `add` and the interface says BK_E_EXISTS; the set is saved beside the index
//! (`live.ids`), because the library has no call that lists the ids. The settings are the Java names of `Config::to_map` in `params`
//! (`{"graph.sq8": true}`, `{"graph.codes": "rabitq4"}`, `{"graph.fp16": true}`, `{"tailLimit": 4000}`).
//!
//! `mappedDir` (a directory, not a key of the library; humemai/tiervec#646) keeps the full-precision vectors on disk: it sets `vectorStorage`
//! to `MAPPED` and gives each index of this process a new directory under `mappedDir` from the start, because a tier cannot map a segment
//! before it has a directory. The segments are written there and mapped; `bk_close` removes that directory. `bk_save` records the tier in its
//! own directory and copies the files to the save path, so the tier stays in its directory. An index that `bk_load` opens maps the saved files
//! in place.
#![allow(non_camel_case_types, clippy::missing_safety_doc)]

#[path = "../../rust-shim/cpu.rs"]
mod cpu;
use std::collections::{BTreeMap, HashSet};
use std::ffi::{CStr, CString, c_char, c_int};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};
use tiervec::{
    Config, Error, IdFilter, IdVector, Metric, Scratch, SearchParams, TieredIndex, Work,
};

#[path = "../../rust-shim/tags.rs"]
mod tags;
use tags::Tags;

/// The library's own filter (`SearchParams::filter`, rust/src/graph.rs): it says which ids may be returned, and how many there are, which the
/// library uses to scan instead of walking when they are few.
struct Owner<'a> {
    tags: &'a Tags,
    tag: u32,
}
impl IdFilter for Owner<'_> {
    fn allows(&self, id: i64) -> bool {
        self.tags.get(id as u64) == self.tag
    }
    fn allowed_count(&self) -> Option<u64> {
        Some(self.tags.rows(self.tag))
    }
}

const OK: c_int = 0;
const E_ARG: c_int = -1;
const E_NOT_FOUND: c_int = -2;
const E_EXISTS: c_int = -3;
const E_UNSUPPORTED: c_int = -4;
const E_STATE: c_int = -5;
const E_IO: c_int = -6;
const E_INTERNAL: c_int = -8;

const COMMIT: &str = env!("TIERVEC_COMMIT");

#[repr(C)]
struct Timespec {
    s: i64,
    n: i64,
}
unsafe extern "C" {
    fn clock_gettime(clock: i32, t: *mut Timespec) -> i32;
    fn pthread_self() -> usize;
    fn pthread_getcpuclockid(thread: usize, clock: *mut i32) -> i32;
}
const CLOCK_PROCESS_CPUTIME_ID: i32 = 2;

fn cpu_us(clock: i32) -> u64 {
    let mut t = Timespec { s: 0, n: 0 };
    // SAFETY: room for one timespec
    if unsafe { clock_gettime(clock, &mut t) } != 0 {
        return 0;
    }
    t.s as u64 * 1_000_000 + t.n as u64 / 1000
}

fn opener() -> (std::thread::ThreadId, Option<i32>) {
    let mut clock = 0;
    // SAFETY: the calling thread, and room for one clock id
    let ok = unsafe { pthread_getcpuclockid(pthread_self(), &mut clock) } == 0;
    (std::thread::current().id(), ok.then_some(clock))
}

pub struct bk_index {
    dim: usize,
    cosine: bool,
    tier: TieredIndex,
    /// the big merges that `bk_maintain` ran: how many the library had counted at the last one, and their wall and CPU time
    big_seen: AtomicU64,
    cleanup_us: AtomicU64,
    cleanup_cpu_us: AtomicU64,
    /// the thread that opened the index (the driver's) and its CPU clock
    opener: (std::thread::ThreadId, Option<i32>),
    live: Mutex<HashSet<u64>>,
    /// for the filtered search
    tags: RwLock<Tags>,
    /// one scratch space per search that runs: two searches do not wait for each other
    scratch: Mutex<Vec<Scratch>>,
    touched: AtomicBool,
    threads: u32,
    params: String,
    /// bytes per component of the full vectors that a sealed segment writes: 4, 2 (`graph.fp16`), or 0 (`graph.sq8Only`)
    sealed_full_width: u64,
    /// the directory that this index made under `mappedDir`, `None` without one (and for a loaded index, whose home is the saved path)
    home: Option<PathBuf>,
}

/// a new directory under `parent` for one index
fn new_home(parent: &Path) -> R<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::fs::create_dir_all(parent).map_err(|e| (E_IO, format!("mappedDir: {e}")))?;
    let dir = parent.join(format!(
        "tiervec-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    // fails when it is there: what is removed at close is only what was made here
    std::fs::create_dir(&dir).map_err(|e| (E_IO, format!("{}: {e}", dir.display())))?;
    Ok(dir)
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
fn guard(h: *const bk_index, f: impl FnOnce() -> Result<(), (c_int, String)>) -> c_int {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => OK,
        Ok(Err((code, msg))) => fail(h, code, &msg),
        Err(_) => fail(h, E_INTERNAL, "tiervec adapter: panic"),
    }
}
type R<T> = Result<T, (c_int, String)>;
fn arg<T>(m: &str) -> R<T> {
    Err((E_ARG, m.into()))
}
fn lib_err(e: Error) -> (c_int, String) {
    let code = match e {
        Error::Argument(_) => E_ARG,
        Error::Io { .. } | Error::NoManifest(_) | Error::Corrupt { .. } | Error::Locked(_) => E_IO,
        Error::Mismatch(_) => E_ARG,
        _ => E_INTERNAL,
    };
    (code, e.to_string())
}
fn handle<'a>(h: *mut bk_index) -> R<&'a bk_index> {
    // SAFETY: the header says a handle is one that bk_open or bk_load returned and bk_close has not destroyed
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
fn check_cos(h: &bk_index, v: &[f32]) -> R<()> {
    if h.cosine && v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() <= 0.0 {
        return arg("a zero vector under cosine");
    }
    Ok(())
}

fn config_of(params: *const c_char, threads: u32) -> R<(Config, String, Option<PathBuf>)> {
    let text = if params.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(params) }
            .to_string_lossy()
            .into_owned()
    };
    let v: serde_json::Value = if text.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(&text).map_err(|e| (E_ARG, format!("params is not JSON: {e}")))?
    };
    let Some(obj) = v.as_object() else {
        return arg("params is a JSON object");
    };
    let mut map: BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, val) in obj {
        if !map.contains_key(k) {
            continue; // capacity_hint and keys of other libraries
        }
        let s = match val {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            _ => return arg(&format!("params: `{k}` must be a string, number or bool")),
        };
        map.insert(k.clone(), s);
    }
    map.insert("buildThreads".into(), threads.to_string());
    let mapped_dir = match obj.get("mappedDir") {
        None => None,
        Some(serde_json::Value::String(s)) if !s.is_empty() => Some(PathBuf::from(s)),
        Some(_) => return arg("params: `mappedDir` is the path of a directory"),
    };
    if mapped_dir.is_some() {
        map.insert("vectorStorage".into(), "MAPPED".into());
    }
    let cfg = Config::from_map(map).map_err(lib_err)?;
    Ok((cfg, text, mapped_dir))
}

fn metric_of(m: c_int) -> R<(Metric, bool)> {
    match m {
        0 => Ok((Metric::L2, false)),
        1 => Ok((Metric::Cosine, true)),
        _ => arg("unknown metric"),
    }
}

fn make(
    dim: u32,
    metric: c_int,
    params: *const c_char,
    threads: u32,
    out: *mut *mut bk_index,
    load: Option<&Path>,
) -> R<()> {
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
    let (metric, cosine) = metric_of(metric)?;
    let (cfg, text, mapped_dir) = config_of(params, threads)?;
    let sealed_full_width = match (cfg.graph.sq8_only, cfg.graph.fp16) {
        (true, _) => 0,
        (false, true) => 2,
        (false, false) => 4,
    };
    let mut home = None;
    let (tier, live) = match load {
        None => {
            let tier = TieredIndex::create(dim as usize, metric, cfg).map_err(lib_err)?;
            if let Some(parent) = &mapped_dir {
                let dir = new_home(parent)?;
                tier.checkpoint(&dir).map_err(lib_err)?;
                home = Some(dir);
            }
            (tier, HashSet::new())
        }
        Some(p) => {
            let t = TieredIndex::open(p.join("index"), cfg).map_err(lib_err)?;
            if t.dim() != dim as usize || t.metric() != metric {
                return arg("the saved index has another dimension or metric");
            }
            let raw =
                std::fs::read(p.join("live.ids")).map_err(|e| (E_IO, format!("live.ids: {e}")))?;
            if raw.len() % 8 != 0 {
                return Err((E_IO, "live.ids is truncated".into()));
            }
            let ids: HashSet<u64> = raw
                .as_chunks::<8>()
                .0
                .iter()
                .map(|c| u64::from_le_bytes(*c))
                .collect();
            if ids.len() != t.len() {
                return Err((
                    E_IO,
                    format!(
                        "live.ids holds {} ids, the index {} rows",
                        ids.len(),
                        t.len()
                    ),
                ));
            }
            (t, ids)
        }
    };
    let h = Box::new(bk_index {
        dim: dim as usize,
        cosine,
        tier,
        big_seen: AtomicU64::new(0),
        cleanup_us: AtomicU64::new(0),
        cleanup_cpu_us: AtomicU64::new(0),
        opener: opener(),
        touched: AtomicBool::new(load.is_some()),
        live: Mutex::new(live),
        tags: RwLock::new(Tags::default()),
        scratch: Mutex::new(Vec::new()),
        threads,
        params: text,
        sealed_full_width,
        home,
    });
    // SAFETY: out is writable
    unsafe { *out = Box::into_raw(h) };
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn bk_abi_version() -> u32 {
    1
}

#[unsafe(no_mangle)]
pub extern "C" fn bk_capabilities() -> *const c_char {
    static CAPS: std::sync::OnceLock<CString> = std::sync::OnceLock::new();
    CAPS.get_or_init(|| {
        let v = serde_json::json!({
            "cpu_features": cpu::cpu_features(),
            "library_simd": [tiervec::rabitq_kernel_name()],
            "name": "tiervec", "version": env!("CARGO_PKG_VERSION"), "commit": COMMIT, "license": "Apache-2.0", "language": "rust",
            "metrics": ["l2", "cosine"], "code_widths": [32, 8, 4, 2, 1],
            "code_note": "default: float32 graph, no codes; params graph.sq8=true (8 bit), graph.codes=rabitq1|rabitq2|rabitq4, graph.fp16=true (fp16 vectors), graph.sq8Only=true, mappedDir=<dir> (vectors on disk, mapped)",
            "rerank": "fp32 (or fp16) vectors of the segment, in RAM or mapped (vectorStorage AUTO)",
            "vectors": "ram", "borrows_vectors": false,
            "native_update": false, "native_delete": true,
            "delete_note": "delete hides the row with a tombstone mark at once; space comes back when the segment is merged or compacted (deadFraction)",
            // the library's own words, rust/src/tiered.rs (module documentation): "A search takes no lock and never waits for a writer";
            // rust/README.md, "How it works": a search takes the view that is there, a write stores the next one
            "search_beside_write": true,
            "filters": true, "maintain": true, "maintain_concurrent": true, "persist": true,
            "effort_name": "ef (beam of a segment search; compact beam equal)",
            "effort_grid": [20, 40, 80, 120, 160, 240, 320, 480, 640], "effort_auto": true, "abi": 1
        });
        CString::new(v.to_string()).unwrap()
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
        make(dim, metric, params_json, threads, out, None)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bk_load(
    path: *const c_char,
    dim: u32,
    metric: c_int,
    params_json: *const c_char,
    threads: u32,
    out: *mut *mut bk_index,
) -> c_int {
    guard(std::ptr::null(), || {
        if path.is_null() {
            return arg("path is NULL");
        }
        // SAFETY: a C string (header)
        let p = unsafe { CStr::from_ptr(path) }
            .to_string_lossy()
            .into_owned();
        if !Path::new(&p).join("index").is_dir() {
            return Err((E_IO, format!("{p}: no saved index here")));
        }
        make(dim, metric, params_json, threads, out, Some(Path::new(&p)))
    })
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
        if ix.touched.load(Ordering::Acquire) || !ix.tier.is_empty() {
            return Err((E_STATE, "bk_build needs an empty index".into()));
        }
        if n == 0 {
            return Ok(());
        }
        let n = n as usize;
        // SAFETY: n ids (header)
        let ids = unsafe { std::slice::from_raw_parts(ids, n) };
        let mut seen = HashSet::with_capacity(ids.len());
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
            for v in vs.chunks_exact(dim) {
                check_cos(ix, v)?;
            }
            if vs.iter().any(|x| !x.is_finite()) {
                return arg("a vector has a non-finite component");
            }
        }
        // one segment from all rows (the library's rebuild from records), not n adds
        let mut failed = None;
        let mut part: &[f32] = &[];
        let recs = ids.iter().enumerate().map_while(|(i, id)| {
            let j = i % block;
            if j == 0 {
                // SAFETY: the row copied from the part before is a copy
                match unsafe { src.rows(i, block.min(n - i), dim) } {
                    Ok(v) => part = v,
                    Err(e) => {
                        failed = Some(e);
                        return None;
                    }
                }
            }
            Some(IdVector {
                id: *id as i64,
                v: part[j * dim..(j + 1) * dim].to_vec(),
            })
        });
        ix.tier.rebuild_from(recs).map_err(lib_err)?;
        if let Some(e) = failed {
            return Err(e);
        }
        {
            let mut t = ix.tags.write().unwrap_or_else(|e| e.into_inner());
            for (i, id) in ids.iter().enumerate() {
                // SAFETY: one tag per row (header)
                let tag = if tags.is_null() {
                    0
                } else {
                    unsafe { *tags.add(i) }
                };
                t.add(*id, tag);
            }
        }
        *ix.live.lock().unwrap_or_else(|e| e.into_inner()) = seen;
        ix.touched.store(true, Ordering::Release);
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
        check_cos(ix, v)?;
        if id > i64::MAX as u64 {
            return arg("ids above 2^63 - 1 are not supported");
        }
        let mut live = ix.live.lock().unwrap_or_else(|e| e.into_inner());
        if live.contains(&id) {
            return Err((E_EXISTS, "id is live".into()));
        }
        // before the row is there for a search to find
        ix.tags
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .add(id, tag);
        if let Err(e) = ix.tier.add(id as i64, v) {
            ix.tags
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(id);
            return Err(lib_err(e));
        }
        live.insert(id);
        ix.touched.store(true, Ordering::Release);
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
        ix.tier.delete(id as i64).map_err(lib_err)?;
        ix.tags
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        live.remove(&id);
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
        if effort.is_nan() || effort.is_infinite() {
            return arg("effort must be a number");
        }
        // SAFETY: out_n is writable
        unsafe { *out_n = 0 };
        check_cos(ix, q)?;
        let params = if effort <= 0.0 {
            ix.tier.default_params(k as usize) // the library's own choice (effort_auto)
        } else {
            let ef = effort as usize;
            SearchParams::new(k as usize, ef).compact_ef(ef)
        };
        let pool = || ix.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let mut sc = pool().pop().unwrap_or_default();
        let hits = match tag {
            None => ix.tier.search(q, &params, &mut sc),
            Some(tag) => {
                let tags = ix.tags.read().unwrap_or_else(|e| e.into_inner());
                let owner = Owner { tags: &tags, tag };
                ix.tier.search(q, &params.filter(&owner), &mut sc)
            }
        };
        pool().push(sc);
        let hits = hits.map_err(lib_err)?;
        let mut n = 0usize;
        // no filter here: the library hides a deleted row itself, and a row that it should not return has to be seen by the driver
        for hit in hits.iter().take(k as usize) {
            let d = if ix.cosine {
                1.0 - hit.score
            } else {
                -hit.score
            };
            // SAFETY: room for k entries each (header)
            unsafe {
                *out_ids.add(n) = hit.id as u64;
                *out_distances.add(n) = d.max(0.0);
            }
            n += 1;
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
        // three clock reads a step, and the library's counters only after a merge: nothing is added to a timed call
        let t = std::time::Instant::now();
        let driver = ix
            .opener
            .1
            .filter(|_| ix.opener.0 != std::thread::current().id());
        let (p0, o0) = (cpu_us(CLOCK_PROCESS_CPUTIME_ID), driver.map_or(0, cpu_us));
        let step = ix.tier.maintain_step();
        if let Ok(Some(Work::Merge)) = step {
            let cpu = (cpu_us(CLOCK_PROCESS_CPUTIME_ID) - p0)
                .saturating_sub(driver.map_or(0, cpu_us).saturating_sub(o0));
            let big = ix.tier.stats().big_merges;
            if ix.big_seen.swap(big, Ordering::SeqCst) < big {
                ix.cleanup_us
                    .fetch_add(t.elapsed().as_micros() as u64, Ordering::SeqCst);
                ix.cleanup_cpu_us.fetch_add(cpu, Ordering::SeqCst);
            }
        }
        match step {
            Ok(Some(_)) => unsafe { *did_work = 1 },
            Ok(None) | Err(Error::BuildRefused { .. }) | Err(Error::Closed) => {}
            Err(e) => return Err(lib_err(e)),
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
        let st = ix.tier.stats();
        let sq8 = ix.tier.segments_sq8().iter().filter(|b| **b).count();
        // what a checkpoint writes as full vectors, from the row counts: the sealed rows (hidden ones too) in fp32 or fp16, none with
        // graph.sq8Only, and the rows of the tail in fp32 (docs/SEGMENT-FORMAT.md)
        let sealed: u64 = st.segment_sizes.iter().map(|n| *n as u64).sum();
        let saved_full =
            sealed * ix.dim as u64 * ix.sealed_full_width + st.tail_size as u64 * ix.dim as u64 * 4;
        let v = serde_json::json!({
            "saved_full_vector_bytes": saved_full,
            // the big merges are its full cleanups (CPU: the process less the driver's thread during them, an upper bound beside searches);
            // the dead rows are those that the segments still hold hidden
            "full_cleanups": st.big_merges, "full_cleanup_ms": ix.cleanup_us.load(Ordering::SeqCst) / 1000,
            "full_cleanup_cpu_ms": ix.cleanup_cpu_us.load(Ordering::SeqCst) / 1000, "dead_rows": st.floor_entries,
            "bytes_held": st.bytes_held, "live": st.live, "segments": st.segments, "segment_sizes": st.segment_sizes, "tail_size": st.tail_size,
            "seals": st.seals, "merges": st.merges, "big_merges": st.big_merges, "seal_ms": st.seal_millis, "merge_ms": st.merge_millis,
            "max_seal_ms": st.max_seal_millis, "max_merge_ms": st.max_merge_millis, "floor_entries": st.floor_entries, "failures": st.failures,
            "backpressure_waits": st.backpressure_waits, "total_write_amp": st.total_write_amp, "sq8_segments": sq8,
            "mapped_segments": ix.tier.segments_mapped().iter().filter(|b| **b).count(),
            "measured_efforts": ix.tier.segments_measured().iter().map(|(rows, e)| serde_json::json!([rows, e])).collect::<Vec<_>>(),
            "build_threads": ix.threads, "params": ix.params,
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
pub unsafe extern "C" fn bk_save(h: *mut bk_index, path: *const c_char) -> c_int {
    guard(h, || {
        let ix = handle(h)?;
        if path.is_null() {
            return arg("path is NULL");
        }
        // SAFETY: a C string (header)
        let p = std::path::PathBuf::from(
            unsafe { CStr::from_ptr(path) }
                .to_string_lossy()
                .into_owned(),
        );
        if p.exists() {
            return Err((E_IO, format!("{}: exists already", p.display())));
        }
        std::fs::create_dir_all(&p).map_err(|e| (E_IO, e.to_string()))?;
        match &ix.home {
            None => ix.tier.checkpoint(p.join("index")).map_err(lib_err)?,
            Some(home) => {
                // a checkpoint elsewhere would move the tier there, and the driver removes the saved directory
                ix.tier.checkpoint(home).map_err(lib_err)?;
                copy_files(home, &p.join("index")).map_err(|e| (E_IO, e.to_string()))?;
            }
        }
        let live = ix.live.lock().unwrap_or_else(|e| e.into_inner());
        let mut bytes = Vec::with_capacity(live.len() * 8);
        for id in live.iter() {
            bytes.extend_from_slice(&id.to_le_bytes());
        }
        std::fs::write(p.join("live.ids"), bytes).map_err(|e| (E_IO, e.to_string()))?;
        Ok(())
    })
}

/// the files of a checkpointed directory, without its lock file
fn copy_files(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_name() == "LOCK" {
            continue;
        }
        match std::fs::copy(entry.path(), to.join(entry.file_name())) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {} // removed by a merge since it was listed
            done => {
                done?;
            }
        }
    }
    Ok(())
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
        let _ = catch_unwind(AssertUnwindSafe(|| {
            b.tier.close();
            let home = b.home.clone();
            drop(b);
            if let Some(dir) = home {
                let _ = std::fs::remove_dir_all(dir);
            }
        }));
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
}
