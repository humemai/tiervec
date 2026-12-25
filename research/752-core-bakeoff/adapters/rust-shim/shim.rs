//! The C boundary of include/bakeoff.h for the Rust adapters of Qdrant Edge and Lance (humemai/tiervec#752): argument checks, error text, `catch_unwind`, and
//! the set of live ids for BK_E_EXISTS and BK_E_NOT_FOUND. An adapter includes this file with `#[path]` as `mod shim`, implements [`Backend`] for one type
//! and calls [`export!`]. The shim never filters a search result: a removed id that the library returned reaches the driver.

use std::collections::HashSet;
use std::ffi::{CStr, CString, c_char, c_int};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::Ordering;

pub const OK: c_int = 0;
pub const E_ARG: c_int = -1;
pub const E_NOT_FOUND: c_int = -2;
pub const E_EXISTS: c_int = -3;
pub const E_STATE: c_int = -5;
pub const E_IO: c_int = -6;
pub const E_INTERNAL: c_int = -8;

pub type R<T> = Result<T, (c_int, String)>;
pub type Params = serde_json::Map<String, serde_json::Value>;

pub fn arg<T>(m: impl Into<String>) -> R<T> {
    Err((E_ARG, m.into()))
}
pub fn internal<E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> (c_int, String) + '_ {
    move |e| (E_INTERNAL, format!("{what}: {e}"))
}
pub fn num(o: &Params, k: &str, default: f64) -> R<f64> {
    match o.get(k) {
        None | Some(serde_json::Value::Null) => Ok(default),
        Some(serde_json::Value::Number(n)) => Ok(n.as_f64().unwrap_or(default)),
        _ => arg(format!("params: `{k}` must be a number")),
    }
}
pub fn text(o: &Params, k: &str, default: &str) -> R<String> {
    match o.get(k) {
        None | Some(serde_json::Value::Null) => Ok(default.to_string()),
        Some(serde_json::Value::String(s)) => Ok(s.clone()),
        _ => arg(format!("params: `{k}` must be a string")),
    }
}
pub fn flag(o: &Params, k: &str, default: bool) -> R<bool> {
    match o.get(k) {
        None | Some(serde_json::Value::Null) => Ok(default),
        Some(serde_json::Value::Bool(b)) => Ok(*b),
        _ => arg(format!("params: `{k}` must be true or false")),
    }
}

/// A new directory of this process under `TMPDIR` (or under `params.dir`), for a library that works in files. Removed when dropped, so that a failed
/// open or load leaves nothing behind.
pub struct WorkDir(std::path::PathBuf, bool);

impl WorkDir {
    pub fn new(o: &Params, prefix: &str) -> R<Self> {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let base = text(o, "dir", "")?;
        let base = if base.is_empty() {
            std::env::temp_dir()
        } else {
            base.into()
        };
        let io = |p: &Path, e: std::io::Error| (E_IO, format!("{}: {e}", p.display()));
        std::fs::create_dir_all(&base).map_err(|e| io(&base, e))?;
        // only a directory this call made is ever removed: one left by an earlier process with the same pid is passed over
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = base.join(format!("{prefix}-{}-{n}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(WorkDir(dir, false)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io(&dir, e)),
            }
        }
    }
    /// The caller's own folder: it stays.
    #[allow(dead_code)]
    pub fn kept(dir: &Path) -> Self {
        WorkDir(dir.to_path_buf(), true)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        if !self.1 {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// Bytes of the regular files under a directory, for the adapter's own stats.
pub fn dir_bytes(p: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(p) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_bytes(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// What one library needs to provide. All methods take `&self`: `maintain` runs on a second thread beside the others.
pub trait Backend: Send + Sync + Sized {
    const NAME: &'static str;
    fn capabilities() -> serde_json::Value;
    fn open(dim: usize, cosine: bool, params: &Params, threads: usize) -> R<Self>;
    /// Returns the index and its live ids.
    fn load(
        path: &Path,
        dim: usize,
        cosine: bool,
        params: &Params,
        threads: usize,
    ) -> R<(Self, Vec<u64>)>;
    fn build(&self, ids: &[u64], vectors: &[f32]) -> R<()>;
    fn add(&self, id: u64, v: &[f32]) -> R<()>;
    fn update(&self, id: u64, v: &[f32]) -> R<()>;
    fn remove(&self, id: u64) -> R<()>;
    /// Nearest first, at most `k`.
    fn search(&self, q: &[f32], k: usize, effort: usize) -> R<Vec<(u64, f32)>>;
    fn maintain(&self, budget_us: u64) -> R<bool>;
    fn stats(&self) -> serde_json::Value;
    fn save(&self, path: &Path) -> R<()>;
}

pub type RowsFn = unsafe extern "C" fn(*mut std::ffi::c_void, u64, u64) -> *const f32;

/// The rows of a `bk_build_from`, checked as `bk_build` checks them.
#[allow(dead_code)]
pub struct Source {
    rows: RowsFn,
    ctx: *mut std::ffi::c_void,
    pub dim: usize,
    cosine: bool,
    pub block: usize,
}
#[allow(dead_code)]
impl Source {
    /// Rows `first .. first + count` (count at most `block`), valid until the next call.
    pub fn rows(&mut self, first: usize, count: usize) -> R<&[f32]> {
        // SAFETY: the caller's reader (bakeoff.h); the borrow of `self` ends the slice before the next call
        let v = unsafe {
            let p = (self.rows)(self.ctx, first as u64, count as u64);
            if p.is_null() {
                return Err((E_INTERNAL, "bk_build_from: the rows cannot be read".into()));
            }
            std::slice::from_raw_parts(p, count * self.dim)
        };
        for r in v.chunks_exact(self.dim) {
            check(r, self.cosine)?;
        }
        Ok(v)
    }
}

/// The optional `bk_build_from` of include/bakeoff.h.
#[allow(dead_code)]
pub trait BySource: Backend {
    fn build_from(&self, ids: &[u64], rows: &mut Source) -> R<()>;
}

/// The optional `bk_build_tagged_from` of include/bakeoff.h.
#[allow(dead_code)]
pub trait FilteredBySource: Filtered {
    fn build_tagged_from(&self, ids: &[u64], tags: &[u32], rows: &mut Source) -> R<()>;
}

/// The optional folder form of include/bakeoff.h: `bk_open_dir`, `bk_flush`, `bk_ids`, `bk_vector`.
#[allow(dead_code)]
pub trait InDir: Backend {
    /// Returns the index of the folder (a new one when it holds none) and its live ids.
    fn open_dir(
        dir: &Path,
        dim: usize,
        cosine: bool,
        params: &Params,
        threads: usize,
    ) -> R<(Self, Vec<u64>)>;
    fn flush_now(&self) -> R<()>;
    fn ids(&self) -> R<Vec<u64>>;
    fn vector(&self, id: u64) -> R<Vec<f32>>;
}

#[allow(dead_code)]
pub unsafe fn open_dir<B: InDir>(
    path: *const c_char,
    dim: u32,
    metric: c_int,
    params: *const c_char,
    threads: u32,
    out: *mut *mut Handle<B>,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        put::<B>(out, || {
            let o = open_args(dim, metric, params, threads)?;
            let p = path_of(path)?;
            let (ix, ids) = B::open_dir(&p, o.dim, o.cosine, &o.params, o.threads)?;
            Ok((ix, o.dim, o.cosine, ids))
        })
    }
}

#[allow(dead_code)]
pub unsafe fn flush<B: InDir>(h: *mut Handle<B>) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe { with(h, |h| h.ix.flush_now()) }
}

#[allow(dead_code)]
pub unsafe fn ids<B: InDir>(h: *mut Handle<B>, out: *mut u64, cap: u64, n: *mut u64) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        with(h, |h| {
            if n.is_null() || (out.is_null() && cap > 0) {
                return arg("ids or n is NULL");
            }
            let all = h.ix.ids()?;
            *n = all.len() as u64;
            let m = all.len().min(cap as usize);
            if m > 0 {
                std::ptr::copy_nonoverlapping(all.as_ptr(), out, m);
            }
            Ok(())
        })
    }
}

#[allow(dead_code)]
pub unsafe fn vector<B: InDir>(h: *mut Handle<B>, id: u64, out: *mut f32) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        with(h, |h| {
            if out.is_null() {
                return arg("out is NULL");
            }
            let v = h.ix.vector(id)?;
            if v.len() != h.dim {
                return Err((E_INTERNAL, "a stored vector of another length".into()));
            }
            std::ptr::copy_nonoverlapping(v.as_ptr(), out, v.len());
            Ok(())
        })
    }
}

/// The optional `bk_add_batch` of include/bakeoff.h: the rows are checked, their ids are not live and are all different.
#[allow(dead_code)]
pub trait ByBatch: Backend {
    fn add_batch(&self, ids: &[u64], vectors: &[f32], tags: Option<&[u32]>) -> R<()>;
}

/// The optional filtered search of include/bakeoff.h, for a library with a filter of its own.
#[allow(dead_code)]
pub trait Filtered: Backend {
    fn build_tagged(&self, ids: &[u64], vectors: &[f32], tags: &[u32]) -> R<()>;
    fn add_tagged(&self, id: u64, v: &[f32], tag: u32) -> R<()>;
    /// Nearest first among the rows of `tag`, at most `k`.
    fn search_filtered(&self, q: &[f32], k: usize, effort: usize, tag: u32) -> R<Vec<(u64, f32)>>;
}

pub struct Handle<B: Backend> {
    pub ix: B,
    pub dim: usize,
    pub cosine: bool,
    live: Mutex<HashSet<u64>>,
    /// whether a row was ever added: bk_build is refused from then on, also when every row has been removed again
    used: std::sync::atomic::AtomicBool,
}

thread_local! {
    // the handle (0 for open and load) and the text of this thread's last failure: a search and a write may fail at the same time
    static TLS_ERR: std::cell::RefCell<(usize, CString)> = std::cell::RefCell::new((0, CString::default()));
}
pub fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', " ")).unwrap_or_default()
}
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn guard<B: Backend>(h: Option<&Handle<B>>, f: impl FnOnce() -> R<()>) -> c_int {
    let (code, msg) = match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => return OK,
        Ok(Err(e)) => e,
        Err(p) => {
            let m = p
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| p.downcast_ref::<&str>().copied());
            (
                E_INTERNAL,
                format!("{} adapter: panic: {}", B::NAME, m.unwrap_or("?")),
            )
        }
    };
    let at = h.map_or(0, |h| std::ptr::from_ref(h) as usize);
    TLS_ERR.with(|e| *e.borrow_mut() = (at, cstring(&msg)));
    code
}

/// # Safety
/// `h` is NULL or a handle that `open` returned and `close` has not destroyed.
unsafe fn with<B: Backend>(h: *mut Handle<B>, f: impl FnOnce(&Handle<B>) -> R<()>) -> c_int {
    // SAFETY: see above
    let h = unsafe { h.as_ref() };
    guard(h, || match h {
        Some(h) => f(h),
        None => arg("handle is NULL"),
    })
}

unsafe fn vec_of<'a>(p: *const f32, dim: usize, cosine: bool) -> R<&'a [f32]> {
    if p.is_null() {
        return arg("vector is NULL");
    }
    // SAFETY: the caller passes dim floats (header)
    let v = unsafe { std::slice::from_raw_parts(p, dim) };
    check(v, cosine)?;
    Ok(v)
}
fn check(v: &[f32], cosine: bool) -> R<()> {
    if v.iter().any(|x| !x.is_finite()) {
        return arg("a vector has a non-finite component");
    }
    if cosine && v.iter().all(|x| *x == 0.0) {
        return arg("a zero vector under cosine");
    }
    Ok(())
}
fn id_of(id: u64) -> R<u64> {
    if id >= 1 << 63 {
        return arg("an id is below 2^63");
    }
    Ok(id)
}

struct Open {
    dim: usize,
    cosine: bool,
    params: Params,
    threads: usize,
}
unsafe fn open_args(dim: u32, metric: c_int, params: *const c_char, threads: u32) -> R<Open> {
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
    let text = if params.is_null() {
        String::new()
    } else {
        // SAFETY: a C string (header)
        unsafe { CStr::from_ptr(params) }
            .to_string_lossy()
            .into_owned()
    };
    let text = if text.trim().is_empty() {
        "{}".into()
    } else {
        text
    };
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| (E_ARG, format!("params is not JSON: {e}")))?;
    let serde_json::Value::Object(params) = v else {
        return arg("params is a JSON object");
    };
    Ok(Open {
        dim: dim as usize,
        cosine,
        params,
        threads: threads as usize,
    })
}

unsafe fn put<B: Backend>(
    out: *mut *mut Handle<B>,
    make: impl FnOnce() -> R<(B, usize, bool, Vec<u64>)>,
) -> c_int {
    guard::<B>(None, || {
        if out.is_null() {
            return arg("out is NULL");
        }
        // SAFETY: out is non-null and writable
        unsafe { *out = std::ptr::null_mut() };
        let (ix, dim, cosine, ids) = make()?;
        let h = Box::new(Handle {
            ix,
            dim,
            cosine,
            used: std::sync::atomic::AtomicBool::new(!ids.is_empty()),
            live: Mutex::new(ids.into_iter().collect()),
        });
        // SAFETY: out is writable
        unsafe { *out = Box::into_raw(h) };
        Ok(())
    })
}

pub unsafe fn open<B: Backend>(
    dim: u32,
    metric: c_int,
    params: *const c_char,
    threads: u32,
    out: *mut *mut Handle<B>,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        put::<B>(out, || {
            let o = open_args(dim, metric, params, threads)?;
            let ix = B::open(o.dim, o.cosine, &o.params, o.threads)?;
            Ok((ix, o.dim, o.cosine, Vec::new()))
        })
    }
}

pub unsafe fn load<B: Backend>(
    path: *const c_char,
    dim: u32,
    metric: c_int,
    params: *const c_char,
    threads: u32,
    out: *mut *mut Handle<B>,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        put::<B>(out, || {
            let o = open_args(dim, metric, params, threads)?;
            let p = path_of(path)?;
            if !p.exists() {
                return Err((E_IO, format!("{} does not exist", p.display())));
            }
            let (ix, ids) = B::load(&p, o.dim, o.cosine, &o.params, o.threads)?;
            Ok((ix, o.dim, o.cosine, ids))
        })
    }
}

unsafe fn path_of(path: *const c_char) -> R<std::path::PathBuf> {
    if path.is_null() {
        return arg("path is NULL");
    }
    // SAFETY: a C string (header)
    let s = unsafe { CStr::from_ptr(path) };
    Ok(s.to_str()
        .map_err(|e| (E_ARG, format!("path: {e}")))?
        .into())
}

unsafe fn build_with<B: Backend>(
    h: *mut Handle<B>,
    n: u64,
    ids: *const u64,
    vectors: *const f32,
    put: impl FnOnce(&B, &[u64], &[f32]) -> R<()>,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        with(h, |h| {
            let mut live = lock(&h.live);
            if h.used.load(Ordering::Relaxed) {
                return Err((E_STATE, "bk_build on an index that has had rows".into()));
            }
            if n == 0 {
                return Ok(());
            }
            if ids.is_null() || vectors.is_null() {
                return arg("ids or vectors is NULL");
            }
            let n = usize::try_from(n).map_err(|e| (E_ARG, format!("n: {e}")))?;
            let len = n.checked_mul(h.dim).ok_or((E_ARG, "n * dim".to_string()))?;
            let ids = std::slice::from_raw_parts(ids, n);
            let vectors = std::slice::from_raw_parts(vectors, len);
            let mut set = HashSet::with_capacity(n);
            for (id, v) in ids.iter().zip(vectors.chunks_exact(h.dim)) {
                check(v, h.cosine)?;
                if !set.insert(id_of(*id)?) {
                    return Err((E_EXISTS, format!("id {id} twice")));
                }
            }
            put(&h.ix, ids, vectors)?;
            *live = set;
            h.used.store(true, Ordering::Relaxed);
            Ok(())
        })
    }
}

pub unsafe fn build<B: Backend>(
    h: *mut Handle<B>,
    n: u64,
    ids: *const u64,
    vectors: *const f32,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        build_with(h, n, ids, vectors, |ix, ids, vectors| {
            ix.build(ids, vectors)
        })
    }
}

#[allow(dead_code)]
unsafe fn source_build<B: Backend>(
    h: *mut Handle<B>,
    n: u64,
    ids: *const u64,
    rows: Option<RowsFn>,
    ctx: *mut std::ffi::c_void,
    block: u64,
    put: impl FnOnce(&B, &[u64], &mut Source) -> R<()>,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        with(h, |h| {
            let mut live = lock(&h.live);
            if h.used.load(Ordering::Relaxed) {
                return Err((E_STATE, "bk_build on an index that has had rows".into()));
            }
            if n == 0 {
                return Ok(());
            }
            let (false, Some(rows)) = (ids.is_null(), rows) else {
                return arg("ids or rows is NULL");
            };
            let n = usize::try_from(n).map_err(|e| (E_ARG, format!("n: {e}")))?;
            let ids = std::slice::from_raw_parts(ids, n);
            let mut set = HashSet::with_capacity(n);
            for id in ids {
                if !set.insert(id_of(*id)?) {
                    return Err((E_EXISTS, format!("id {id} twice")));
                }
            }
            let mut source = Source {
                rows,
                ctx,
                dim: h.dim,
                cosine: h.cosine,
                block: (block as usize).clamp(1, n),
            };
            put(&h.ix, ids, &mut source)?;
            *live = set;
            h.used.store(true, Ordering::Relaxed);
            Ok(())
        })
    }
}

#[allow(dead_code)]
pub unsafe fn build_from<B: BySource>(
    h: *mut Handle<B>,
    n: u64,
    ids: *const u64,
    rows: Option<RowsFn>,
    ctx: *mut std::ffi::c_void,
    block: u64,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        source_build(h, n, ids, rows, ctx, block, |ix, ids, source| {
            ix.build_from(ids, source)
        })
    }
}

#[allow(dead_code)] // only an adapter with a filter and bk_build_from exports this
pub unsafe fn build_tagged_from<B: FilteredBySource>(
    h: *mut Handle<B>,
    n: u64,
    ids: *const u64,
    tags: *const u32,
    rows: Option<RowsFn>,
    ctx: *mut std::ffi::c_void,
    block: u64,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        source_build(h, n, ids, rows, ctx, block, |ix, ids, source| {
            if tags.is_null() {
                return arg("tags is NULL");
            }
            ix.build_tagged_from(ids, std::slice::from_raw_parts(tags, ids.len()), source)
        })
    }
}

#[allow(dead_code)]
pub unsafe fn add_batch<B: ByBatch>(
    h: *mut Handle<B>,
    n: u64,
    ids: *const u64,
    vectors: *const f32,
    tags: *const u32,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        with(h, |h| {
            if n == 0 {
                return Ok(());
            }
            if ids.is_null() || vectors.is_null() {
                return arg("ids or vectors is NULL");
            }
            let n = usize::try_from(n).map_err(|e| (E_ARG, format!("n: {e}")))?;
            let ids = std::slice::from_raw_parts(ids, n);
            let vectors = std::slice::from_raw_parts(vectors, n * h.dim);
            let tags = (!tags.is_null()).then(|| std::slice::from_raw_parts(tags, n));
            for v in vectors.chunks_exact(h.dim) {
                check(v, h.cosine)?;
            }
            let mut set = HashSet::with_capacity(n);
            for id in ids {
                if !set.insert(id_of(*id)?) || lock(&h.live).contains(id) {
                    return Err((E_EXISTS, format!("id {id} is live or comes twice")));
                }
            }
            h.ix.add_batch(ids, vectors, tags)?;
            lock(&h.live).extend(ids.iter().copied());
            h.used.store(true, Ordering::Relaxed);
            Ok(())
        })
    }
}

unsafe fn add_with<B: Backend>(
    h: *mut Handle<B>,
    id: u64,
    v: *const f32,
    put: impl FnOnce(&B, u64, &[f32]) -> R<()>,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        with(h, |h| {
            let id = id_of(id)?;
            let v = vec_of(v, h.dim, h.cosine)?;
            if lock(&h.live).contains(&id) {
                return Err((E_EXISTS, format!("id {id} is live")));
            }
            put(&h.ix, id, v)?;
            lock(&h.live).insert(id);
            h.used.store(true, Ordering::Relaxed);
            Ok(())
        })
    }
}

pub unsafe fn add<B: Backend>(h: *mut Handle<B>, id: u64, v: *const f32) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe { add_with(h, id, v, |ix, id, v| ix.add(id, v)) }
}

#[allow(dead_code)] // only an adapter with a filter exports these
pub unsafe fn build_tagged<B: Filtered>(
    h: *mut Handle<B>,
    n: u64,
    ids: *const u64,
    vectors: *const f32,
    tags: *const u32,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        build_with(h, n, ids, vectors, |ix, ids, vectors| {
            if tags.is_null() {
                return arg("tags is NULL");
            }
            ix.build_tagged(ids, vectors, std::slice::from_raw_parts(tags, ids.len()))
        })
    }
}

#[allow(dead_code)]
pub unsafe fn add_tagged<B: Filtered>(
    h: *mut Handle<B>,
    id: u64,
    v: *const f32,
    tag: u32,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe { add_with(h, id, v, |ix, id, v| ix.add_tagged(id, v, tag)) }
}

pub unsafe fn update<B: Backend>(h: *mut Handle<B>, id: u64, v: *const f32) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        with(h, |h| {
            let id = id_of(id)?;
            let v = vec_of(v, h.dim, h.cosine)?;
            if !lock(&h.live).contains(&id) {
                return Err((E_NOT_FOUND, format!("id {id} is not live")));
            }
            h.ix.update(id, v)
        })
    }
}

pub unsafe fn remove<B: Backend>(h: *mut Handle<B>, id: u64) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        with(h, |h| {
            let id = id_of(id)?;
            if !lock(&h.live).contains(&id) {
                return Err((E_NOT_FOUND, format!("id {id} is not live")));
            }
            h.ix.remove(id)?;
            lock(&h.live).remove(&id);
            Ok(())
        })
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn search_with<B: Backend>(
    h: *mut Handle<B>,
    query: *const f32,
    k: u32,
    effort: f64,
    out_ids: *mut u64,
    out_distances: *mut f32,
    out_n: *mut u32,
    run: impl FnOnce(&B, &[f32], usize, usize) -> R<Vec<(u64, f32)>>,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        with(h, |h| {
            if out_ids.is_null() || out_distances.is_null() || out_n.is_null() {
                return arg("an output pointer is NULL");
            }
            *out_n = 0;
            let q = vec_of(query, h.dim, h.cosine)?;
            if k == 0 {
                return arg("k must be >= 1");
            }
            if !effort.is_finite() || effort < 1.0 {
                return arg("effort is a positive number (no automatic effort)");
            }
            if lock(&h.live).is_empty() {
                return Ok(());
            }
            let got = run(&h.ix, q, k as usize, effort as usize)?;
            let n = got.len().min(k as usize);
            for (i, (id, d)) in got.into_iter().take(n).enumerate() {
                *out_ids.add(i) = id;
                *out_distances.add(i) = d;
            }
            *out_n = n as u32;
            Ok(())
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn search<B: Backend>(
    h: *mut Handle<B>,
    query: *const f32,
    k: u32,
    effort: f64,
    out_ids: *mut u64,
    out_distances: *mut f32,
    out_n: *mut u32,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        search_with(
            h,
            query,
            k,
            effort,
            out_ids,
            out_distances,
            out_n,
            |ix, q, k, ef| ix.search(q, k, ef),
        )
    }
}

#[allow(dead_code, clippy::too_many_arguments)]
pub unsafe fn search_filtered<B: Filtered>(
    h: *mut Handle<B>,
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
        search_with(
            h,
            query,
            k,
            effort,
            out_ids,
            out_distances,
            out_n,
            |ix, q, k, ef| ix.search_filtered(q, k, ef, tag),
        )
    }
}

pub unsafe fn maintain<B: Backend>(h: *mut Handle<B>, budget_us: u64, did_work: *mut u32) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        with(h, |h| {
            if did_work.is_null() {
                return arg("did_work is NULL");
            }
            *did_work = 0;
            *did_work = u32::from(h.ix.maintain(budget_us)?);
            Ok(())
        })
    }
}

pub unsafe fn stats<B: Backend>(
    h: *mut Handle<B>,
    buf: *mut c_char,
    cap: usize,
    needed: *mut usize,
) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        with(h, |h| {
            let mut v = h.ix.stats();
            v["live"] = lock(&h.live).len().into();
            let s = cstring(&v.to_string());
            let b = s.as_bytes_with_nul();
            if !needed.is_null() {
                *needed = b.len();
            }
            if buf.is_null() || cap < b.len() {
                return arg("the stats buffer is too small");
            }
            std::ptr::copy_nonoverlapping(b.as_ptr(), buf.cast(), b.len());
            Ok(())
        })
    }
}

pub unsafe fn save<B: Backend>(h: *mut Handle<B>, path: *const c_char) -> c_int {
    // SAFETY: the pointers follow the header
    unsafe {
        with(h, |h| {
            let p = path_of(path)?;
            if p.exists() {
                return Err((E_IO, format!("{} exists", p.display())));
            }
            h.ix.save(&p)
        })
    }
}

pub unsafe fn last_error<B: Backend>(h: *mut Handle<B>) -> *const c_char {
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

pub unsafe fn close<B: Backend>(h: *mut Handle<B>) -> c_int {
    if !h.is_null() {
        // SAFETY: a handle that open returned, closed once
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(h) })));
    }
    OK
}

/// Defines the `bk_*` functions of include/bakeoff.h for one [`Backend`].
#[macro_export]
macro_rules! export {
    ($b:ty) => {
        #[allow(non_camel_case_types)]
        pub type bk_index = shim::Handle<$b>;

        #[unsafe(no_mangle)]
        pub extern "C" fn bk_abi_version() -> u32 {
            1
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn bk_capabilities() -> *const std::ffi::c_char {
            static CAPS: std::sync::OnceLock<std::ffi::CString> = std::sync::OnceLock::new();
            CAPS.get_or_init(|| shim::cstring(&<$b as shim::Backend>::capabilities().to_string()))
                .as_ptr()
        }
        $crate::export_fn!(bk_open, open, (dim: u32, metric: std::ffi::c_int, params: *const std::ffi::c_char, threads: u32, out: *mut *mut bk_index));
        $crate::export_fn!(bk_load, load, (path: *const std::ffi::c_char, dim: u32, metric: std::ffi::c_int, params: *const std::ffi::c_char, threads: u32, out: *mut *mut bk_index));
        $crate::export_fn!(bk_build, build, (h: *mut bk_index, n: u64, ids: *const u64, vectors: *const f32));
        $crate::export_fn!(bk_add, add, (h: *mut bk_index, id: u64, v: *const f32));
        $crate::export_fn!(bk_update, update, (h: *mut bk_index, id: u64, v: *const f32));
        $crate::export_fn!(bk_remove, remove, (h: *mut bk_index, id: u64));
        $crate::export_fn!(bk_search, search, (h: *mut bk_index, q: *const f32, k: u32, effort: f64, ids: *mut u64, d: *mut f32, n: *mut u32));
        $crate::export_fn!(bk_maintain, maintain, (h: *mut bk_index, budget_us: u64, did_work: *mut u32));
        $crate::export_fn!(bk_stats, stats, (h: *mut bk_index, buf: *mut std::ffi::c_char, cap: usize, needed: *mut usize));
        $crate::export_fn!(bk_save, save, (h: *mut bk_index, path: *const std::ffi::c_char));
        $crate::export_fn!(bk_close, close, (h: *mut bk_index));

        /// # Safety
        /// NULL or a live handle (include/bakeoff.h).
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn bk_last_error(h: *mut bk_index) -> *const std::ffi::c_char {
            // SAFETY: passed through
            unsafe { shim::last_error(h) }
        }
    };
}

#[macro_export]
macro_rules! export_fn {
    ($name:ident, $f:ident, ($($a:ident : $t:ty),*)) => {
        /// # Safety
        /// The pointers follow include/bakeoff.h.
        #[unsafe(no_mangle)]
        #[allow(clippy::too_many_arguments)]
        pub unsafe extern "C" fn $name($($a: $t),*) -> std::ffi::c_int {
            // SAFETY: passed through
            unsafe { shim::$f($($a),*) }
        }
    };
}

/// Defines `bk_build_from`, for one [`BySource`] adapter (after `export!`).
#[macro_export]
macro_rules! export_by_source {
    () => {
        $crate::export_fn!(bk_build_from, build_from, (h: *mut bk_index, n: u64, ids: *const u64, rows: Option<$crate::shim::RowsFn>, ctx: *mut std::ffi::c_void, block: u64));
    };
}

/// Defines the three functions of the filtered search, for one [`Filtered`] adapter (after `export!`).
#[macro_export]
macro_rules! export_filtered {
    () => {
        $crate::export_fn!(bk_build_tagged, build_tagged, (h: *mut bk_index, n: u64, ids: *const u64, vectors: *const f32, tags: *const u32));
        $crate::export_fn!(bk_add_tagged, add_tagged, (h: *mut bk_index, id: u64, v: *const f32, tag: u32));
        $crate::export_fn!(bk_search_filtered, search_filtered, (h: *mut bk_index, q: *const f32, k: u32, effort: f64, tag: u32, ids: *mut u64, d: *mut f32, n: *mut u32));
    };
}

/// Defines `bk_build_tagged_from`, for one [`FilteredBySource`] adapter (after `export!`).
#[macro_export]
macro_rules! export_filtered_by_source {
    () => {
        $crate::export_fn!(bk_build_tagged_from, build_tagged_from, (h: *mut bk_index, n: u64, ids: *const u64, tags: *const u32, rows: Option<$crate::shim::RowsFn>, ctx: *mut std::ffi::c_void, block: u64));
    };
}

/// Defines `bk_add_batch`, for one [`ByBatch`] adapter (after `export!`).
#[macro_export]
macro_rules! export_by_batch {
    () => {
        $crate::export_fn!(bk_add_batch, add_batch, (h: *mut bk_index, n: u64, ids: *const u64, vectors: *const f32, tags: *const u32));
    };
}

/// Defines the four functions of the folder form, for one [`InDir`] adapter (after `export!`).
#[macro_export]
macro_rules! export_in_dir {
    () => {
        $crate::export_fn!(bk_open_dir, open_dir, (path: *const std::ffi::c_char, dim: u32, metric: std::ffi::c_int, params: *const std::ffi::c_char, threads: u32, out: *mut *mut bk_index));
        $crate::export_fn!(bk_flush, flush, (h: *mut bk_index));
        $crate::export_fn!(bk_ids, ids, (h: *mut bk_index, out: *mut u64, cap: u64, n: *mut u64));
        $crate::export_fn!(bk_vector, vector, (h: *mut bk_index, id: u64, out: *mut f32));
    };
}
