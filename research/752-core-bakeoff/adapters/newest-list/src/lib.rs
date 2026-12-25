//! `newest-list`: the C interface of include/bakeoff.h in front of another adapter that has it. New and changed rows go to an exact float32
//! list; a search scans the list, asks the inner library, and merges; `bk_maintain` moves rows into the inner library one at a time. README.md
//! states the rules. Lock order: `gate` before `list`.
#[path = "../../rust-shim/cpu.rs"]
mod cpu;
#[path = "../../../src/ffi.rs"]
#[allow(dead_code)]
mod ffi;
mod file;
mod list;
#[path = "../../rust-shim/shim.rs"]
#[allow(dead_code)]
mod shim;

use ffi::{Adapter, BkError, Index};
use list::List;
use parking_lot::{Mutex, MutexGuard, RwLock};
use shim::{Backend, E_ARG, E_IO, E_STATE, Params, R, arg};
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const E_UNSUPPORTED: c_int = -4;
const E_FULL: c_int = -7;
/// tiervec's tail holds this many rows by default
const LIST_LIMIT: usize = 500;

// ---- the adapter inside ----------------------------------------------------------------------------------------------------------------

#[repr(C)]
struct DlInfo {
    file: *const c_char,
    base: *mut c_void,
    symbol: *const c_char,
    address: *mut c_void,
}
unsafe extern "C" {
    fn dladdr(address: *const c_void, info: *mut DlInfo) -> c_int;
    fn dlopen(file: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// The path of this shared library.
fn own_path() -> Option<PathBuf> {
    let mut info = DlInfo {
        file: std::ptr::null(),
        base: std::ptr::null_mut(),
        symbol: std::ptr::null(),
        address: std::ptr::null_mut(),
    };
    // SAFETY: an address inside this library and a struct of the layout of Dl_info
    if unsafe { dladdr(own_path as *const c_void, &mut info) } == 0 || info.file.is_null() {
        return None;
    }
    // SAFETY: dladdr gave a C string that lives as long as the library
    let s = unsafe { CStr::from_ptr(info.file) };
    Some(PathBuf::from(s.to_str().ok()?))
}

/// Whether the library at `path`, which is loaded already, exports `name`. (Asked here and not of the loader, so that this crate also
/// compiles beside a driver that does not know `bk_build_from`.)
fn exports(path: &CStr, name: &CStr) -> bool {
    const RTLD_NOW: c_int = 2;
    // SAFETY: C strings; a library that is loaded already is not loaded again
    let lib = unsafe { dlopen(path.as_ptr(), RTLD_NOW) };
    // SAFETY: a handle from dlopen
    !lib.is_null() && !unsafe { dlsym(lib, name.as_ptr()) }.is_null()
}

/// The inner adapter is named by the file `<this library>.inner`: its path, absolute or relative to that file's folder.
fn load_inner() -> Result<Arc<Adapter>, String> {
    let own = own_path().ok_or("cannot find the path of this library")?;
    let mut side = own.clone().into_os_string();
    side.push(".inner");
    let side = PathBuf::from(side);
    let text = std::fs::read_to_string(&side)
        .map_err(|e| format!("{} (the adapter inside, see wrap.sh): {e}", side.display()))?;
    let named = Path::new(text.trim());
    let inner = if named.is_absolute() {
        named.to_path_buf()
    } else {
        side.parent().unwrap_or(Path::new(".")).join(named)
    };
    let inner_path = inner.to_str().ok_or("the inner path is not UTF-8")?;
    let a = Adapter::load(inner_path)?;
    let by_source = exports(
        &CString::new(inner_path).map_err(|e| e.to_string())?,
        c"bk_build_from",
    );
    if a.tagged.is_some() != cfg!(feature = "filtered") || by_source != cfg!(feature = "by-source")
    {
        return Err(format!(
            "{}: it has filtered search {} and bk_build_from {}; this build of newest-list must have the same (features filtered, by-source)",
            inner.display(),
            a.tagged.is_some(),
            by_source
        ));
    }
    Ok(a)
}

fn inner_adapter() -> &'static Result<Arc<Adapter>, String> {
    static INNER: OnceLock<Result<Arc<Adapter>, String>> = OnceLock::new();
    INNER.get_or_init(load_inner)
}

fn from_inner(e: BkError) -> (c_int, String) {
    (e.code, format!("inner: {}", e.msg))
}

// ---- the index --------------------------------------------------------------------------------------------------------------------------

/// What the writers own. Its mutex is the gate: whoever holds it is the only caller of the inner `bk_add` and `bk_remove`.
struct State {
    /// the rows the inner library holds, with the tag of those that have one
    inner: HashMap<u64, Option<u32>>,
    /// for an inner library that borrows vectors: every vector a move gave it, kept until the handle closes
    kept: HashMap<u64, Box<[f32]>>,
    /// rows whose move did not finish and could not be undone: the library may hold them although `inner` does not name them
    unsure: HashSet<u64>,
}

#[derive(Default)]
struct Counters {
    moved_by_maintain: AtomicU64,
    moved_by_writer: AtomicU64,
    move_errors: AtomicU64,
    results_from_list: AtomicU64,
    results_from_inner: AtomicU64,
}

pub struct Newest {
    inner: Index,
    a: Arc<Adapter>,
    dim: usize,
    cosine: bool,
    limit: usize,
    keep: usize,
    list: RwLock<List>,
    gate: Mutex<State>,
    /// one inner `bk_maintain` at a time: the maintenance thread's, or a writer's on a full library. Taken after `gate`.
    maintenance: Mutex<()>,
    /// rows in the inner library; raised before a moved row leaves the list, so a search that misses it in the list sees it here
    in_inner: AtomicUsize,
    built: AtomicBool,
    counters: Counters,
    #[cfg(feature = "test-panic")]
    panic_in: String,
}

struct Config {
    limit: usize,
    keep: usize,
    /// the params without the keys of the list, for the inner adapter
    inner: String,
}

fn list_fits(dim: usize, limit: usize) -> R<()> {
    if dim.saturating_mul(limit) > 1 << 26 {
        return arg("params: list_limit times dim is at most 2^26 numbers (256 MB of float32)");
    }
    Ok(())
}

fn config(params: &Params) -> R<Config> {
    let count = |k: &str, default: f64| -> R<usize> {
        let x = shim::num(params, k, default)?;
        if x < 0.0 || x.fract() != 0.0 || x > f64::from(1u32 << 24) {
            return arg(format!("params: `{k}` is a whole number up to 2^24"));
        }
        Ok(x as usize)
    };
    let limit = count("list_limit", LIST_LIMIT as f64)?;
    let keep = count("list_keep", 0.0)?;
    if limit == 0 || keep > limit {
        return arg("params: list_limit is at least 1 and list_keep at most list_limit");
    }
    if shim::flag(params, "log", false)? {
        return arg(
            "params: `log` (a redo log of the library) is not supported: after a reopen it would run ahead of the list",
        );
    }
    let mut rest = params.clone();
    for k in ["list_limit", "list_keep", "list_test_panic"] {
        rest.remove(k);
    }
    Ok(Config {
        limit,
        keep,
        inner: serde_json::Value::Object(rest).to_string(),
    })
}

impl Newest {
    fn new(
        a: Arc<Adapter>,
        inner: Index,
        dim: usize,
        cosine: bool,
        c: &Config,
        _params: &Params,
    ) -> R<Self> {
        Ok(Newest {
            inner,
            a,
            dim,
            cosine,
            limit: c.limit,
            keep: c.keep,
            list: RwLock::new(List::new(dim, cosine, c.limit)),
            gate: Mutex::new(State {
                inner: HashMap::new(),
                kept: HashMap::new(),
                unsure: HashSet::new(),
            }),
            maintenance: Mutex::new(()),
            in_inner: AtomicUsize::new(0),
            built: AtomicBool::new(false),
            counters: Counters::default(),
            #[cfg(feature = "test-panic")]
            panic_in: shim::text(_params, "list_test_panic", "")?,
        })
    }

    fn test_panic(&self, _at: &str) {
        #[cfg(feature = "test-panic")]
        assert!(self.panic_in != _at, "test panic in {_at}");
    }

    /// The oldest row of the list goes into the inner library. It stays in the list until the inner add has returned, so a search beside
    /// the move finds it in one of the two. False: the list is empty.
    fn move_one(&self, s: &mut State) -> R<bool> {
        let Some((row, v)) = self.list.read().oldest() else {
            return Ok(false);
        };
        self.test_panic("move");
        let State { kept, unsure, .. } = s;
        let v: &[f32] = if self.a.caps.borrows_vectors {
            // a box does not move: the library may keep the pointer
            kept.entry(row.seq).or_insert(v)
        } else {
            &v
        };
        // until the add has returned, also through a panic, the library may hold the row
        unsure.insert(row.id);
        let put = || match row.tag {
            Some(tag) => self.inner.add_tagged(row.id, v, tag),
            None => self.inner.add(row.id, v),
        };
        let mut done = put();
        if done.as_ref().is_err_and(|e| e.code == ffi::E_EXISTS) {
            // a copy of an earlier move that did not finish, maybe of an older vector
            done = self.inner.remove(row.id).and_then(|()| put());
        }
        if let Err(e) = done {
            // the library may hold the row all the same: it is taken out, or else remembered for the delete
            if match self.inner.remove(row.id) {
                Ok(()) => true,
                Err(e) => e.code == ffi::E_NOT_FOUND,
            } {
                unsure.remove(&row.id);
            }
            self.counters.move_errors.fetch_add(1, Ordering::Relaxed);
            return Err(from_inner(e));
        }
        s.unsure.remove(&row.id);
        if s.inner.insert(row.id, row.tag).is_none() {
            self.in_inner.fetch_add(1, Ordering::Release);
        }
        self.list.write().remove(row.id);
        Ok(true)
    }

    /// The rule of the limit: a writer that needs a slot and finds none moves the oldest row itself, one row, then takes its slot.
    fn make_room(&self, s: &mut State) -> R<()> {
        let mut tries = 0;
        while self.list.read().full() {
            match self.move_one(s) {
                Ok(moved) => {
                    if moved {
                        self.counters
                            .moved_by_writer
                            .fetch_add(1, Ordering::Relaxed);
                    }
                }
                // slots of deleted rows come back in the library's maintenance only
                Err((E_FULL, m)) if self.a.caps.maintain && tries < 3 => {
                    tries += 1;
                    let _one = self.maintenance.lock();
                    if !self.inner.maintain(1000).map_err(from_inner)? {
                        return Err((E_FULL, m));
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn put_new(&self, id: u64, v: &[f32], tag: Option<u32>) -> R<()> {
        if !self.a.caps.add_before_build && !self.built.load(Ordering::Relaxed) {
            return Err((E_STATE, "this index needs bk_build before bk_add".into()));
        }
        {
            // the gate is not taken: a new row does not wait for a move
            let mut list = self.list.write();
            if !list.full() {
                list.put(id, v, tag);
                return Ok(());
            }
        }
        let mut s = self.gate.lock();
        self.make_room(&mut s)?;
        self.list.write().put(id, v, tag);
        Ok(())
    }

    fn forget_inner(&self, s: &mut State, id: u64) -> R<()> {
        self.inner.remove(id).map_err(from_inner)?;
        if s.inner.remove(&id).is_some() {
            self.in_inner.fetch_sub(1, Ordering::Release);
        }
        Ok(())
    }

    fn take_out_unsure(&self, s: &mut State, id: u64) -> R<()> {
        match self.inner.remove(id) {
            Err(e) if e.code != ffi::E_NOT_FOUND => return Err(from_inner(e)),
            _ => {}
        }
        s.unsure.remove(&id);
        Ok(())
    }

    /// The inner library's filtered search, with its distances (the driver's loader drops them).
    fn inner_filtered(
        &self,
        q: &[f32],
        k: usize,
        effort: usize,
        tag: u32,
    ) -> R<(Vec<u64>, Vec<f32>)> {
        let Some(tagged) = &self.a.tagged else {
            return Err((
                E_UNSUPPORTED,
                "the inner adapter has no filtered search".into(),
            ));
        };
        let mut ids = vec![0u64; k];
        let mut d = vec![0.0f32; k];
        let mut n = 0u32;
        // SAFETY: the handle is live, buffers of k entries each
        let rc = unsafe {
            (tagged.search)(
                self.inner.raw(),
                q.as_ptr(),
                k as u32,
                effort as f64,
                tag,
                ids.as_mut_ptr(),
                d.as_mut_ptr(),
                &mut n,
            )
        };
        if rc != ffi::OK {
            // SAFETY: a handle of this adapter; the text is valid until this thread's next failure
            let m = unsafe { (self.a.f.last_error)(self.inner.raw()) };
            let m = if m.is_null() {
                String::new()
            } else {
                // SAFETY: a C string
                unsafe { CStr::from_ptr(m) }.to_string_lossy().into_owned()
            };
            return Err((rc, format!("inner: {m}")));
        }
        ids.truncate((n as usize).min(k));
        d.truncate(ids.len());
        Ok((ids, d))
    }

    /// The list's `k` nearest by exact float32 distance and the inner library's `k` nearest by its own distance, merged. An id that the
    /// list holds is taken from the list only. No inner row is lost by that: a list row that is not among the list's `k` nearest is behind
    /// `k` better ones.
    fn find(&self, q: &[f32], k: usize, effort: usize, tag: Option<u32>) -> R<Vec<(u64, f32)>> {
        self.test_panic("search");
        // an inner library that cannot search beside a write: the search waits for a running move, and no move starts during it
        let _gate = (!searches_beside(&self.a)).then(|| self.gate.lock());
        // the list first, then the inner library: a row that is moved between the two is in both, never in neither
        let (mut found, listed) = {
            let list = self.list.read();
            (list.nearest(q, k, tag), list.ids())
        };
        let from_list = found.len();
        if self.in_inner.load(Ordering::Acquire) > 0 {
            let (ids, d) = match tag {
                Some(tag) => self.inner_filtered(q, k, effort, tag)?,
                None => self.inner.search(q, k, effort as f64).map_err(from_inner)?,
            };
            found.extend(
                ids.into_iter()
                    .zip(d)
                    .filter(|(id, _)| listed.binary_search(id).is_err())
                    .map(|(id, d)| (d, id)),
            );
        }
        let mut marked: Vec<((f32, u64), bool)> = found
            .into_iter()
            .enumerate()
            .map(|(i, x)| (x, i < from_list))
            .collect();
        marked.sort_by(|a, b| list::order(&a.0, &b.0));
        marked.truncate(k);
        let l = marked.iter().filter(|x| x.1).count() as u64;
        self.counters
            .results_from_list
            .fetch_add(l, Ordering::Relaxed);
        self.counters
            .results_from_inner
            .fetch_add(marked.len() as u64 - l, Ordering::Relaxed);
        Ok(marked.into_iter().map(|((d, id), _)| (id, d)).collect())
    }

    fn set_built(&self, s: &mut State, ids: &[u64], tags: Option<&[u32]>) {
        s.inner = ids
            .iter()
            .enumerate()
            .map(|(i, id)| (*id, tags.map(|t| t[i])))
            .collect();
        self.in_inner.store(s.inner.len(), Ordering::Release);
        self.built.store(true, Ordering::Relaxed);
    }
}

/// The inner search may run beside a write AND beside the inner maintenance: then it runs outside the gate.
fn searches_beside(a: &Adapter) -> bool {
    a.caps.search_beside_write && a.caps.maintain_concurrent
}

fn capabilities_of(a: &Adapter) -> serde_json::Value {
    let mut c = a.caps.raw.clone();
    let commit = format!(
        "{}+newest-list {}",
        c["commit"].as_str().unwrap_or("?"),
        env!("LIST_COMMIT")
    );
    c["name"] = format!("{}-list", a.caps.name).into();
    c["commit"] = commit.into();
    // the list scan is this crate's code: a build of it below or above the common CPU level is what the level check must see
    let own = cpu::cpu_features();
    if own[0] == "x86_64"
        && (!own.contains(&"avx2")
            || own
                .iter()
                .any(|f| *f == "avxvnni" || f.starts_with("avx512")))
    {
        c["cpu_features"] = own.clone().into();
    }
    c["list_cpu_features"] = own.into();
    c["search_beside_write"] = searches_beside(a).into();
    // the C boundary of this crate takes an effort of 1 or more only
    c["effort_auto"] = false.into();
    c["maintain"] = true.into();
    c["maintain_concurrent"] = true.into();
    c["list_note"] = "newest-list: new and changed rows sit in an exact float32 list (500 by default), moved into the library by bk_maintain or, when the list is full, one row by the writer; a search merges exact list distances with the library's own".into();
    c
}

impl Backend for Newest {
    const NAME: &'static str = "newest-list";

    fn capabilities() -> serde_json::Value {
        match inner_adapter() {
            Ok(a) => capabilities_of(a),
            // a loader refuses this before it calls bk_open, so the reason is also written out here
            Err(e) => {
                eprintln!("newest-list: {e}");
                serde_json::json!({ "name": "newest-list", "error": e })
            }
        }
    }

    fn open(dim: usize, cosine: bool, params: &Params, threads: usize) -> R<Self> {
        let a = inner_adapter().as_ref().map_err(|e| (E_STATE, e.clone()))?;
        let c = config(params)?;
        list_fits(dim, c.limit)?;
        let inner = a
            .open(dim as u32, i32::from(cosine), &c.inner, threads as u32)
            .map_err(from_inner)?;
        Newest::new(a.clone(), inner, dim, cosine, &c, params)
    }

    fn load(
        path: &Path,
        dim: usize,
        cosine: bool,
        params: &Params,
        threads: usize,
    ) -> R<(Self, Vec<u64>)> {
        let a = inner_adapter().as_ref().map_err(|e| (E_STATE, e.clone()))?;
        let c = config(params)?;
        list_fits(dim, c.limit)?;
        let saved = file::Saved::read(&path.join("list")).map_err(|e| (E_IO, e))?;
        if saved.dim != dim || saved.cosine != cosine {
            return arg("the saved index has another dimension or metric");
        }
        if saved.list.len() > c.limit {
            return arg("the saved list holds more rows than list_limit");
        }
        let inner_path = path.join("inner");
        let inner = a
            .load_index(
                inner_path
                    .to_str()
                    .ok_or((E_ARG, "path is not UTF-8".into()))?,
                dim as u32,
                i32::from(cosine),
                &c.inner,
                threads as u32,
            )
            .map_err(from_inner)?;
        let ix = Newest::new(a.clone(), inner, dim, cosine, &c, params)?;
        let mut ids: Vec<u64> = saved.inner.iter().map(|x| x.0).collect();
        {
            let mut s = ix.gate.lock();
            s.inner = saved.inner.into_iter().collect();
            ix.in_inner.store(s.inner.len(), Ordering::Release);
            let mut list = ix.list.write();
            for (id, tag, v) in saved.list {
                if list.contains(id) || s.inner.contains_key(&id) {
                    return Err((E_IO, format!("list file: id {id} twice")));
                }
                list.put(id, &v, tag);
                ids.push(id);
            }
        }
        ix.built.store(saved.built, Ordering::Relaxed);
        Ok((ix, ids))
    }

    fn build(&self, ids: &[u64], vectors: &[f32]) -> R<()> {
        let mut s = self.gate.lock();
        self.inner.build(ids, vectors).map_err(from_inner)?;
        self.set_built(&mut s, ids, None);
        Ok(())
    }

    fn add(&self, id: u64, v: &[f32]) -> R<()> {
        self.put_new(id, v, None)
    }

    fn update(&self, id: u64, v: &[f32]) -> R<()> {
        if !self.a.caps.native_update {
            return Err((
                E_UNSUPPORTED,
                "no library update: the driver calls remove and add".into(),
            ));
        }
        let mut s = self.gate.lock();
        {
            let mut list = self.list.write();
            if list.contains(id) {
                let tag = list.tag_of(id);
                list.put(id, v, tag);
                return Ok(());
            }
        }
        // the row is in the library: it needs a slot
        self.make_room(&mut s)?;
        let tag = s.inner.get(&id).copied().flatten();
        // the new version is visible in the list before the old one leaves the library, which hides it there
        self.list.write().put(id, v, tag);
        if let Err(e) = self.forget_inner(&mut s, id) {
            self.list.write().remove(id);
            return Err(e);
        }
        Ok(())
    }

    fn remove(&self, id: u64) -> R<()> {
        // the gate: a move of this row that is running ends first, so the delete cannot be undone by it
        let mut s = self.gate.lock();
        // first the copy that a move may have left, so that the delete fails as a whole if the library cannot take it out
        if s.unsure.contains(&id) {
            self.take_out_unsure(&mut s, id)?;
        }
        if self.list.write().remove(id) && !s.inner.contains_key(&id) {
            return Ok(());
        }
        self.forget_inner(&mut s, id)
    }

    fn search(&self, q: &[f32], k: usize, effort: usize) -> R<Vec<(u64, f32)>> {
        self.find(q, k, effort, None)
    }

    fn maintain(&self, budget_us: u64) -> R<bool> {
        let start = Instant::now();
        let budget = Duration::from_micros(budget_us);
        // half of the budget is left to the library's own maintenance, however many rows wait
        let moves = if self.a.caps.maintain {
            budget / 2
        } else {
            budget
        };
        let mut moved = false;
        let mut failed = None;
        loop {
            let mut s = self.gate.lock();
            if self.list.read().len() <= self.keep {
                break;
            }
            match self.move_one(&mut s) {
                Ok(true) => {
                    moved = true;
                    self.counters
                        .moved_by_maintain
                        .fetch_add(1, Ordering::Relaxed);
                }
                Ok(false) => {}
                // the library's maintenance runs all the same: it may be what makes room
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
            // fair: a writer or search that waits for the gate goes before the next move
            MutexGuard::unlock_fair(s);
            if start.elapsed() >= moves {
                break;
            }
        }
        let mut inner = false;
        if self.a.caps.maintain {
            let _gate = (!self.a.caps.maintain_concurrent).then(|| self.gate.lock());
            let _one = self.maintenance.lock();
            let left = budget.saturating_sub(start.elapsed()).max(budget / 2);
            inner = self
                .inner
                .maintain((left.as_micros() as u64).max(1))
                .map_err(from_inner)?;
        }
        match failed {
            Some(e) if !inner => Err(e),
            _ => Ok(moved || inner),
        }
    }

    fn stats(&self) -> serde_json::Value {
        let s = self.gate.lock();
        let mut v = self
            .inner
            .stats()
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .filter(serde_json::Value::is_object)
            .unwrap_or_else(|| serde_json::json!({}));
        let (rows, held) = {
            let list = self.list.read();
            (list.len(), list.bytes())
        };
        // the id map of the wrapper and the vectors it keeps for a borrowing library
        let held = held + s.inner.capacity() * 17 + s.kept.len() * (self.dim * 4 + 24);
        let full = (rows * self.dim * 4) as u64;
        if let Some(b) = v["bytes_held"].as_f64() {
            v["bytes_held"] = (b as u64 + held as u64).into();
        }
        if let Some(b) = v["saved_full_vector_bytes"].as_u64() {
            v["saved_full_vector_bytes"] = (b + full).into();
        }
        v["list_rows"] = rows.into();
        v["list_limit"] = self.limit.into();
        v["list_keep"] = self.keep.into();
        v["list_bytes"] = (held as u64).into();
        let c = &self.counters;
        for (k, n) in [
            ("list_moved_by_maintain", &c.moved_by_maintain),
            ("list_moved_by_writer", &c.moved_by_writer),
            ("list_move_errors", &c.move_errors),
            ("results_from_list", &c.results_from_list),
            ("results_from_inner", &c.results_from_inner),
        ] {
            v[k] = n.load(Ordering::Relaxed).into();
        }
        v["merge"] = "exact float32 distances of the list with the library's own distances".into();
        v
    }

    fn save(&self, path: &Path) -> R<()> {
        if !self.a.caps.persist {
            return Err((E_UNSUPPORTED, "the inner adapter cannot save".into()));
        }
        let mut s = self.gate.lock();
        for id in s.unsure.clone() {
            self.take_out_unsure(&mut s, id)?;
        }
        let io = |e: std::io::Error| (E_IO, format!("{}: {e}", path.display()));
        std::fs::create_dir(path).map_err(io)?;
        let done = (|| {
            let inner = path.join("inner");
            self.inner
                .save(
                    inner
                        .to_str()
                        .ok_or((E_ARG, "path is not UTF-8".to_string()))?,
                )
                .map_err(from_inner)?;
            let list = self.list.read();
            file::Saved {
                dim: self.dim,
                cosine: self.cosine,
                built: self.built.load(Ordering::Relaxed),
                inner: s.inner.iter().map(|(id, tag)| (*id, *tag)).collect(),
                list: list
                    .by_age()
                    .map(|(row, v)| (row.id, row.tag, v.to_vec()))
                    .collect(),
            }
            .write(&path.join("list"))
            .map_err(io)
        })();
        if done.is_err() {
            // only the directory this call made
            let _ = std::fs::remove_dir_all(path);
        }
        done
    }
}

export!(Newest);

export_by_batch!();

impl shim::ByBatch for Newest {
    fn add_batch(&self, ids: &[u64], vectors: &[f32], tags: Option<&[u32]>) -> R<()> {
        let n = ids.len();
        let older = n.saturating_sub(self.limit);
        if older > 0 {
            let mut s = self.gate.lock();
            self.inner
                .add_batch(
                    &ids[..older],
                    &vectors[..older * self.dim],
                    tags.map(|t| &t[..older]),
                )
                .map_err(from_inner)?;
            for (i, id) in ids[..older].iter().enumerate() {
                if s.inner.insert(*id, tags.map(|t| t[i])).is_none() {
                    self.in_inner.fetch_add(1, Ordering::Release);
                }
            }
        }
        for i in older..n {
            let v = &vectors[i * self.dim..(i + 1) * self.dim];
            self.put_new(ids[i], v, tags.map(|t| t[i]))?;
        }
        Ok(())
    }
}

#[cfg(feature = "filtered")]
impl shim::Filtered for Newest {
    fn build_tagged(&self, ids: &[u64], vectors: &[f32], tags: &[u32]) -> R<()> {
        let mut s = self.gate.lock();
        self.inner
            .build_tagged(ids, vectors, tags)
            .map_err(from_inner)?;
        self.set_built(&mut s, ids, Some(tags));
        Ok(())
    }
    fn add_tagged(&self, id: u64, v: &[f32], tag: u32) -> R<()> {
        self.put_new(id, v, Some(tag))
    }
    fn search_filtered(&self, q: &[f32], k: usize, effort: usize, tag: u32) -> R<Vec<(u64, f32)>> {
        self.find(q, k, effort, Some(tag))
    }
}
#[cfg(feature = "filtered")]
export_filtered!();

/// What the inner `bk_build_from` reads from: the caller's rows, and what was wrong with them.
#[cfg(feature = "by-source")]
struct Rows<'a> {
    source: &'a mut shim::Source,
    failed: Option<(c_int, String)>,
}

#[cfg(feature = "by-source")]
unsafe extern "C" fn rows_of(ctx: *mut c_void, first: u64, count: u64) -> *const f32 {
    // SAFETY: ctx is the Rows of the running build_from, used by one call at a time
    let rows = unsafe { &mut *ctx.cast::<Rows>() };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        match rows.source.rows(first as usize, count as usize) {
            Ok(v) => v.as_ptr(),
            Err(e) => {
                rows.failed = Some(e);
                std::ptr::null()
            }
        }
    }))
    .unwrap_or(std::ptr::null())
}
#[cfg(feature = "by-source")]
impl shim::BySource for Newest {
    fn build_from(&self, ids: &[u64], source: &mut shim::Source) -> R<()> {
        let mut s = self.gate.lock();
        let block = source.block as u64;
        let mut rows = Rows {
            source,
            failed: None,
        };
        // SAFETY: rows_of gives `count` checked rows that stay until its next call, or null
        let built = unsafe {
            self.inner
                .build_from(ids, rows_of, std::ptr::from_mut(&mut rows).cast(), block)
        };
        if let Some(e) = rows.failed {
            return Err(e);
        }
        built.map_err(from_inner)?;
        self.set_built(&mut s, ids, None);
        Ok(())
    }
}
#[cfg(feature = "by-source")]
export_by_source!();

#[cfg(all(feature = "filtered", feature = "by-source"))]
impl shim::FilteredBySource for Newest {
    fn build_tagged_from(&self, ids: &[u64], tags: &[u32], source: &mut shim::Source) -> R<()> {
        let mut s = self.gate.lock();
        let block = source.block as u64;
        let mut rows = Rows {
            source,
            failed: None,
        };
        // SAFETY: rows_of gives `count` checked rows that stay until its next call, or null
        let built = unsafe {
            let ctx = std::ptr::from_mut(&mut rows).cast();
            self.inner.build_tagged_from(ids, tags, rows_of, ctx, block)
        };
        if let Some(e) = rows.failed {
            return Err(e);
        }
        built.map_err(from_inner)?;
        self.set_built(&mut s, ids, Some(tags));
        Ok(())
    }
}
#[cfg(all(feature = "filtered", feature = "by-source"))]
export_filtered_by_source!();
