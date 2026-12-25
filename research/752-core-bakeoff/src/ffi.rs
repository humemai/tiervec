//! The adapter: a shared library that exports the functions of include/bakeoff.h, loaded with dlopen, and a safe handle over it.
use serde_json::Value;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::fmt;
use std::sync::Arc;

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(file: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}
const RTLD_NOW: c_int = 2;
const RTLD_LOCAL: c_int = 0;

pub const BK_ABI_VERSION: u32 = 1;
pub const OK: c_int = 0;
pub const E_ARG: c_int = -1;
pub const E_NOT_FOUND: c_int = -2;
pub const E_EXISTS: c_int = -3;
pub const E_UNSUPPORTED: c_int = -4;
pub const E_STATE: c_int = -5;

type Handle = *mut c_void;
/// The entry points, as the header declares them.
pub struct Fns {
    pub abi_version: unsafe extern "C" fn() -> u32,
    pub capabilities: unsafe extern "C" fn() -> *const c_char,
    pub open: unsafe extern "C" fn(u32, c_int, *const c_char, u32, *mut Handle) -> c_int,
    pub load:
        unsafe extern "C" fn(*const c_char, u32, c_int, *const c_char, u32, *mut Handle) -> c_int,
    pub build: unsafe extern "C" fn(Handle, u64, *const u64, *const f32) -> c_int,
    pub add: unsafe extern "C" fn(Handle, u64, *const f32) -> c_int,
    pub update: unsafe extern "C" fn(Handle, u64, *const f32) -> c_int,
    pub remove: unsafe extern "C" fn(Handle, u64) -> c_int,
    pub search:
        unsafe extern "C" fn(Handle, *const f32, u32, f64, *mut u64, *mut f32, *mut u32) -> c_int,
    pub maintain: unsafe extern "C" fn(Handle, u64, *mut u32) -> c_int,
    pub stats: unsafe extern "C" fn(Handle, *mut c_char, usize, *mut usize) -> c_int,
    pub save: unsafe extern "C" fn(Handle, *const c_char) -> c_int,
    pub last_error: unsafe extern "C" fn(Handle) -> *const c_char,
    pub close: unsafe extern "C" fn(Handle) -> c_int,
}

/// Reads rows `first .. first + count` for `bk_build_from`.
pub type RowsFn = unsafe extern "C" fn(*mut std::ffi::c_void, u64, u64) -> *const f32;
/// `bk_build_from` (bakeoff.h, optional).
pub type BuildFrom =
    unsafe extern "C" fn(Handle, u64, *const u64, RowsFn, *mut std::ffi::c_void, u64) -> c_int;

/// `bk_build_tagged_from` (bakeoff.h, optional).
pub type BuildTaggedFrom = unsafe extern "C" fn(
    Handle,
    u64,
    *const u64,
    *const u32,
    RowsFn,
    *mut std::ffi::c_void,
    u64,
) -> c_int;

/// `bk_add_batch` (bakeoff.h, optional).
pub type AddBatch = unsafe extern "C" fn(Handle, u64, *const u64, *const f32, *const u32) -> c_int;

/// The folder form (bakeoff.h, optional): all four or none.
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub struct InDir {
    open: unsafe extern "C" fn(*const c_char, u32, c_int, *const c_char, u32, *mut Handle) -> c_int,
    flush: unsafe extern "C" fn(Handle) -> c_int,
    ids: unsafe extern "C" fn(Handle, *mut u64, u64, *mut u64) -> c_int,
    vector: unsafe extern "C" fn(Handle, u64, *mut f32) -> c_int,
}

/// The optional entry points of a filtered search (bakeoff.h): all three or none.
pub struct Tagged {
    pub build: unsafe extern "C" fn(Handle, u64, *const u64, *const f32, *const u32) -> c_int,
    pub add: unsafe extern "C" fn(Handle, u64, *const f32, u32) -> c_int,
    pub search: unsafe extern "C" fn(
        Handle,
        *const f32,
        u32,
        f64,
        u32,
        *mut u64,
        *mut f32,
        *mut u32,
    ) -> c_int,
}

#[derive(Debug, Clone)]
pub struct BkError {
    pub code: i32,
    pub msg: String,
}
impl fmt::Display for BkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "code {}: {}", self.code, self.msg)
    }
}
impl std::error::Error for BkError {}
pub type BkRes<T> = Result<T, BkError>;

pub struct Caps {
    pub raw: Value,
    pub name: String,
    pub metrics: Vec<String>,
    pub native_update: bool,
    pub maintain: bool,
    pub maintain_concurrent: bool,
    pub persist: bool,
    pub borrows_vectors: bool,
    pub add_before_build: bool,
    /// bk_search may run beside one write and beside another search (optional in the capabilities, default false)
    pub search_beside_write: bool,
    /// the library works on threads of its own outside the calls (optional in the capabilities, default false)
    pub background_work: bool,
    /// bk_search works on threads of the library's own (optional in the capabilities, default false)
    pub search_threads_own: bool,
    /// a `bk_maintain` call that finds nothing to do still costs what cannot be told from maintenance
    pub poll_is_maintenance: bool,
    pub effort_auto: bool,
    pub effort_grid: Vec<f64>,
}
impl Caps {
    fn parse(text: &str) -> Result<Caps, String> {
        let v: Value =
            serde_json::from_str(text).map_err(|e| format!("capabilities are not JSON: {e}"))?;
        let b = |k: &str| {
            v[k].as_bool()
                .ok_or(format!("capabilities: `{k}` is missing or not a bool"))
        };
        let s = |k: &str| {
            v[k].as_str()
                .map(str::to_string)
                .ok_or(format!("capabilities: `{k}` is missing or not a string"))
        };
        for k in [
            "version",
            "commit",
            "license",
            "language",
            "rerank",
            "vectors",
            "effort_name",
        ] {
            s(k)?;
        }
        for k in ["native_delete", "filters"] {
            b(k)?;
        }
        let grid: Vec<f64> = v["effort_grid"]
            .as_array()
            .ok_or("capabilities: `effort_grid` is missing")?
            .iter()
            .filter_map(Value::as_f64)
            .collect();
        if grid.is_empty() || grid.windows(2).any(|w| w[0] >= w[1]) || grid[0] <= 0.0 {
            return Err(
                "capabilities: `effort_grid` must be positive numbers in ascending order".into(),
            );
        }
        if v["code_widths"].as_array().is_none_or(|a| a.is_empty()) {
            return Err("capabilities: `code_widths` is missing".into());
        }
        let metrics: Vec<String> = v["metrics"]
            .as_array()
            .ok_or("capabilities: `metrics` is missing")?
            .iter()
            .filter_map(|m| m.as_str().map(str::to_string))
            .collect();
        if metrics.is_empty() || metrics.iter().any(|m| m != "l2" && m != "cosine") {
            return Err("capabilities: `metrics` is a non-empty subset of l2, cosine".into());
        }
        if v["abi"].as_u64() != Some(BK_ABI_VERSION as u64) {
            return Err("capabilities: `abi` is not the ABI version of this driver".into());
        }
        Ok(Caps {
            name: s("name")?,
            metrics,
            native_update: b("native_update")?,
            maintain: b("maintain")?,
            maintain_concurrent: b("maintain_concurrent")?,
            persist: b("persist")?,
            borrows_vectors: b("borrows_vectors")?,
            add_before_build: v["add_before_build"].as_bool().unwrap_or(true),
            search_beside_write: v["search_beside_write"].as_bool().unwrap_or(false),
            background_work: v["background_work"].as_bool().unwrap_or(false),
            search_threads_own: v["search_threads_own"].as_bool().unwrap_or(false),
            poll_is_maintenance: v["poll_is_maintenance"].as_bool().unwrap_or(false),
            effort_auto: b("effort_auto")?,
            effort_grid: grid,
            raw: v,
        })
    }
}

pub struct Adapter {
    pub path: String,
    pub f: Fns,
    pub tagged: Option<Tagged>,
    pub build_from: Option<BuildFrom>,
    #[allow(dead_code)]
    pub build_tagged_from: Option<BuildTaggedFrom>,
    #[allow(dead_code)]
    pub add_batch: Option<AddBatch>,
    #[allow(dead_code)]
    pub in_dir: Option<InDir>,
    pub caps: Caps,
}

impl Adapter {
    pub fn load(path: &str) -> Result<Arc<Adapter>, String> {
        let c = CString::new(path).map_err(|e| e.to_string())?;
        // SAFETY: a valid C string; dlopen has no other precondition
        let lib = unsafe { dlopen(c.as_ptr(), RTLD_NOW | RTLD_LOCAL) };
        if lib.is_null() {
            return Err(format!("dlopen {path}: {}", dl_error()));
        }
        macro_rules! sym {
            ($n:literal) => {
                get(lib, $n).map_err(|e| format!("{path}: {e}"))?
            };
        }
        let f = Fns {
            abi_version: sym!("bk_abi_version"),
            capabilities: sym!("bk_capabilities"),
            open: sym!("bk_open"),
            load: sym!("bk_load"),
            build: sym!("bk_build"),
            add: sym!("bk_add"),
            update: sym!("bk_update"),
            remove: sym!("bk_remove"),
            search: sym!("bk_search"),
            maintain: sym!("bk_maintain"),
            stats: sym!("bk_stats"),
            save: sym!("bk_save"),
            last_error: sym!("bk_last_error"),
            close: sym!("bk_close"),
        };
        // SAFETY: the adapter exports these as the header says
        let v = unsafe { (f.abi_version)() };
        if v != BK_ABI_VERSION {
            return Err(format!(
                "{path}: ABI version {v}, the driver speaks {BK_ABI_VERSION}"
            ));
        }
        let text = unsafe { cstr((f.capabilities)()) };
        let caps = Caps::parse(&text).map_err(|e| format!("{path}: {e}"))?;
        let tagged = match (
            get(lib, "bk_build_tagged").ok(),
            get(lib, "bk_add_tagged").ok(),
            get(lib, "bk_search_filtered").ok(),
        ) {
            (Some(build), Some(add), Some(search)) => Some(Tagged { build, add, search }),
            (None, None, None) => None,
            _ => {
                return Err(format!(
                    "{path}: bk_build_tagged, bk_add_tagged and bk_search_filtered come together or not at all"
                ));
            }
        };
        let build_from = get(lib, "bk_build_from").ok();
        let build_tagged_from = get(lib, "bk_build_tagged_from").ok();
        let add_batch = get(lib, "bk_add_batch").ok();
        let in_dir = match (
            get(lib, "bk_open_dir"),
            get(lib, "bk_flush"),
            get(lib, "bk_ids"),
            get(lib, "bk_vector"),
        ) {
            (Ok(open), Ok(flush), Ok(ids), Ok(vector)) => Some(InDir {
                open,
                flush,
                ids,
                vector,
            }),
            _ => None,
        };
        Ok(Arc::new(Adapter {
            path: path.to_string(),
            f,
            build_from,
            build_tagged_from,
            add_batch,
            in_dir,
            tagged,
            caps,
        }))
    }

    fn err(&self, h: Handle, code: c_int) -> BkError {
        // SAFETY: bk_last_error accepts a handle or NULL
        let msg = unsafe { cstr((self.f.last_error)(h)) };
        BkError { code, msg }
    }
    fn check(&self, h: Handle, code: c_int) -> BkRes<()> {
        if code == OK {
            Ok(())
        } else {
            Err(self.err(h, code))
        }
    }

    pub fn open(
        self: &Arc<Self>,
        dim: u32,
        metric: i32,
        params: &str,
        threads: u32,
    ) -> BkRes<Index> {
        let p = CString::new(params).unwrap_or_default();
        let mut h: Handle = std::ptr::null_mut();
        // SAFETY: valid pointers for the duration of the call
        let rc = unsafe { (self.f.open)(dim, metric, p.as_ptr(), threads, &mut h) };
        self.check(std::ptr::null_mut(), rc)?;
        Ok(Index {
            a: self.clone(),
            h,
            dim: dim as usize,
        })
    }
    /// `bk_open_dir`: the index of the folder `dir`.
    #[allow(dead_code)]
    pub fn open_dir(
        self: &Arc<Self>,
        dir: &str,
        dim: u32,
        metric: i32,
        params: &str,
        threads: u32,
    ) -> BkRes<Index> {
        let Some(f) = self.in_dir else {
            return Err(BkError {
                code: E_UNSUPPORTED,
                msg: "the adapter has no folder form".into(),
            });
        };
        let (c, p) = (
            CString::new(dir).unwrap_or_default(),
            CString::new(params).unwrap_or_default(),
        );
        let mut h: Handle = std::ptr::null_mut();
        // SAFETY: valid pointers for the duration of the call
        let rc = unsafe { (f.open)(c.as_ptr(), dim, metric, p.as_ptr(), threads, &mut h) };
        self.check(std::ptr::null_mut(), rc)?;
        Ok(Index {
            a: self.clone(),
            h,
            dim: dim as usize,
        })
    }
    pub fn load_index(
        self: &Arc<Self>,
        path: &str,
        dim: u32,
        metric: i32,
        params: &str,
        threads: u32,
    ) -> BkRes<Index> {
        let (c, p) = (
            CString::new(path).unwrap_or_default(),
            CString::new(params).unwrap_or_default(),
        );
        let mut h: Handle = std::ptr::null_mut();
        // SAFETY: valid pointers for the duration of the call
        let rc = unsafe { (self.f.load)(c.as_ptr(), dim, metric, p.as_ptr(), threads, &mut h) };
        self.check(std::ptr::null_mut(), rc)?;
        Ok(Index {
            a: self.clone(),
            h,
            dim: dim as usize,
        })
    }
}

/// The function pointer `name` of the library, as type `T` (a `unsafe extern "C" fn` of the header's signature).
fn get<T: Copy>(lib: *mut c_void, name: &str) -> Result<T, String> {
    assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<*mut c_void>());
    let c = CString::new(name).unwrap();
    // SAFETY: lib is a live handle from dlopen
    let p = unsafe { dlsym(lib, c.as_ptr()) };
    if p.is_null() {
        return Err(format!("symbol {name} is missing: {}", dl_error()));
    }
    // SAFETY: T is a function pointer type of the size of p; the adapter is built against the header that declares it
    Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
}

fn dl_error() -> String {
    // SAFETY: dlerror returns NULL or a C string
    unsafe { cstr(dlerror()) }
}
/// # Safety
/// `p` is NULL or a NUL-terminated string.
unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

/// One handle. The rules of the header decide who may call what from which thread; the driver keeps to them, so the handle is Send and Sync.
pub struct Index {
    a: Arc<Adapter>,
    h: Handle,
    pub dim: usize,
}
// SAFETY: bakeoff.h: calls on one handle are serialized by the driver, except what the capabilities allow: bk_maintain on a second thread
// ("maintain_concurrent") and bk_search beside a write and beside another search ("search_beside_write"; else `beside::Gate` serializes)
unsafe impl Send for Index {}
unsafe impl Sync for Index {}

impl Index {
    pub fn caps(&self) -> &Caps {
        &self.a.caps
    }
    pub fn raw(&self) -> Handle {
        self.h
    }
    fn rc(&self, rc: c_int) -> BkRes<()> {
        self.a.check(self.h, rc)
    }
    /// `bk_build_from`: `rows` is called with `ctx` for at most `block` rows at a time.
    ///
    /// # Safety
    /// `rows(ctx, first, count)` returns `count` rows of this index's dimension that stay until its next call, or null.
    pub unsafe fn build_from(
        &self,
        ids: &[u64],
        rows: RowsFn,
        ctx: *mut std::ffi::c_void,
        block: u64,
    ) -> BkRes<()> {
        let f = self
            .a
            .build_from
            .expect("the caller checked that the adapter has bk_build_from");
        // SAFETY: the caller's promise about `rows`; the ids live for the call
        self.rc(unsafe { f(self.h, ids.len() as u64, ids.as_ptr(), rows, ctx, block) })
    }

    /// `bk_build_tagged_from`: `build_from` with one tag per row.
    ///
    /// # Safety
    /// As `build_from`.
    #[allow(dead_code)]
    pub unsafe fn build_tagged_from(
        &self,
        ids: &[u64],
        tags: &[u32],
        rows: RowsFn,
        ctx: *mut std::ffi::c_void,
        block: u64,
    ) -> BkRes<()> {
        assert_eq!(tags.len(), ids.len());
        let Some(f) = self.a.build_tagged_from else {
            return Err(BkError {
                code: E_UNSUPPORTED,
                msg: "the adapter has no bk_build_tagged_from".into(),
            });
        };
        let n = ids.len() as u64;
        // SAFETY: the caller's promise about `rows`; the ids and tags live for the call
        self.rc(unsafe { f(self.h, n, ids.as_ptr(), tags.as_ptr(), rows, ctx, block) })
    }

    pub fn build(&self, ids: &[u64], vectors: &[f32]) -> BkRes<()> {
        assert_eq!(vectors.len(), ids.len() * self.dim);
        // SAFETY: the slices are valid for the call (and, for a borrowing adapter, for the life of the handle: the caller's promise)
        self.rc(unsafe {
            (self.a.f.build)(self.h, ids.len() as u64, ids.as_ptr(), vectors.as_ptr())
        })
    }
    pub fn add(&self, id: u64, v: &[f32]) -> BkRes<()> {
        // SAFETY: see build
        self.rc(unsafe { (self.a.f.add)(self.h, id, v.as_ptr()) })
    }
    /// `bk_add_batch`; BK_E_UNSUPPORTED, and nothing added, when the adapter has none.
    #[allow(dead_code)]
    pub fn add_batch(&self, ids: &[u64], vectors: &[f32], tags: Option<&[u32]>) -> BkRes<()> {
        assert_eq!(vectors.len(), ids.len() * self.dim);
        assert!(tags.is_none_or(|t| t.len() == ids.len()));
        let Some(f) = self.a.add_batch else {
            return Err(BkError {
                code: E_UNSUPPORTED,
                msg: "the adapter has no bk_add_batch".into(),
            });
        };
        let n = ids.len() as u64;
        let tags = tags.map_or(std::ptr::null(), <[u32]>::as_ptr);
        // SAFETY: see build
        self.rc(unsafe { f(self.h, n, ids.as_ptr(), vectors.as_ptr(), tags) })
    }
    /// `bk_flush`.
    #[allow(dead_code)]
    pub fn flush(&self) -> BkRes<()> {
        let f = self.in_dir()?.flush;
        // SAFETY: see build
        self.rc(unsafe { f(self.h) })
    }
    /// `bk_ids`, all of them.
    #[allow(dead_code)]
    pub fn ids(&self) -> BkRes<Vec<u64>> {
        let f = self.in_dir()?.ids;
        let mut n = 0;
        // SAFETY: see build; NULL with cap 0 asks for the number
        self.rc(unsafe { f(self.h, std::ptr::null_mut(), 0, &mut n) })?;
        let mut all = vec![0; n as usize];
        // SAFETY: room for n ids
        self.rc(unsafe { f(self.h, all.as_mut_ptr(), all.len() as u64, &mut n) })?;
        all.truncate(n as usize);
        Ok(all)
    }
    /// `bk_vector`.
    #[allow(dead_code)]
    pub fn vector(&self, id: u64) -> BkRes<Vec<f32>> {
        let f = self.in_dir()?.vector;
        let mut v = vec![0.0; self.dim];
        // SAFETY: room for dim floats
        self.rc(unsafe { f(self.h, id, v.as_mut_ptr()) })?;
        Ok(v)
    }
    #[allow(dead_code)]
    fn in_dir(&self) -> BkRes<InDir> {
        self.a.in_dir.ok_or_else(|| BkError {
            code: E_UNSUPPORTED,
            msg: "the adapter has no folder form".into(),
        })
    }
    pub fn update(&self, id: u64, v: &[f32]) -> BkRes<()> {
        // SAFETY: see build
        self.rc(unsafe { (self.a.f.update)(self.h, id, v.as_ptr()) })
    }
    pub fn remove(&self, id: u64) -> BkRes<()> {
        // SAFETY: plain values
        self.rc(unsafe { (self.a.f.remove)(self.h, id) })
    }
    /// Nearest first: (ids, distances).
    pub fn search(&self, q: &[f32], k: usize, effort: f64) -> BkRes<(Vec<u64>, Vec<f32>)> {
        let mut ids = vec![0u64; k];
        let mut d = vec![0f32; k];
        let mut n = 0u32;
        // SAFETY: buffers of k entries each
        self.rc(unsafe {
            (self.a.f.search)(
                self.h,
                q.as_ptr(),
                k as u32,
                effort,
                ids.as_mut_ptr(),
                d.as_mut_ptr(),
                &mut n,
            )
        })?;
        let n = (n as usize).min(k);
        ids.truncate(n);
        d.truncate(n);
        Ok((ids, d))
    }
    fn tagged(&self) -> BkRes<&Tagged> {
        self.a.tagged.as_ref().ok_or_else(|| BkError {
            code: E_UNSUPPORTED,
            msg: "the adapter has no filtered search".into(),
        })
    }
    pub fn build_tagged(&self, ids: &[u64], vectors: &[f32], tags: &[u32]) -> BkRes<()> {
        assert_eq!(vectors.len(), ids.len() * self.dim);
        assert_eq!(tags.len(), ids.len());
        let f = self.tagged()?.build;
        let n = ids.len() as u64;
        // SAFETY: see build
        self.rc(unsafe { f(self.h, n, ids.as_ptr(), vectors.as_ptr(), tags.as_ptr()) })
    }
    pub fn add_tagged(&self, id: u64, v: &[f32], tag: u32) -> BkRes<()> {
        let f = self.tagged()?.add;
        // SAFETY: see build
        self.rc(unsafe { f(self.h, id, v.as_ptr(), tag) })
    }
    /// Nearest first among the rows of `tag`.
    pub fn search_filtered(&self, q: &[f32], k: usize, effort: f64, tag: u32) -> BkRes<Vec<u64>> {
        let f = self.tagged()?.search;
        let mut ids = vec![0u64; k];
        let mut d = vec![0f32; k];
        let mut n = 0u32;
        let (out, dist) = (ids.as_mut_ptr(), d.as_mut_ptr());
        // SAFETY: buffers of k entries each
        self.rc(unsafe { f(self.h, q.as_ptr(), k as u32, effort, tag, out, dist, &mut n) })?;
        ids.truncate((n as usize).min(k));
        Ok(ids)
    }
    /// True if the call did work.
    pub fn maintain(&self, budget_us: u64) -> BkRes<bool> {
        let mut w = 0u32;
        // SAFETY: valid out pointer
        self.rc(unsafe { (self.a.f.maintain)(self.h, budget_us, &mut w) })?;
        Ok(w != 0)
    }
    pub fn stats(&self) -> BkRes<String> {
        let mut buf = vec![0u8; 8192];
        let mut need = 0usize;
        // SAFETY: buffer of the stated capacity
        let mut rc = unsafe {
            (self.a.f.stats)(
                self.h,
                buf.as_mut_ptr() as *mut c_char,
                buf.len(),
                &mut need,
            )
        };
        if rc == E_ARG && need > buf.len() {
            buf = vec![0u8; need];
            rc = unsafe {
                (self.a.f.stats)(
                    self.h,
                    buf.as_mut_ptr() as *mut c_char,
                    buf.len(),
                    &mut need,
                )
            };
        }
        self.rc(rc)?;
        let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
        Ok(String::from_utf8_lossy(&buf[..end]).into_owned())
    }
    pub fn save(&self, path: &str) -> BkRes<()> {
        let c = CString::new(path).unwrap_or_default();
        // SAFETY: valid C string
        self.rc(unsafe { (self.a.f.save)(self.h, c.as_ptr()) })
    }
}
impl Drop for Index {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and closed once
        unsafe { (self.a.f.close)(self.h) };
    }
}
