//! How long each write transaction holds SQLite's write lock, for every connection of the process, without a change to an engine.
//!
//! In WAL mode the write lock is byte 0 of the shared-memory locks. A VFS in front of the default one times the exclusive lock of that
//! byte (from `xShmLock` that grants it to the one that releases it), so it covers the engines' own connections, those of the harness,
//! and the one that DiskANN3's adapter opens for itself. A statement trace (registered for every new connection) says what the
//! transaction wrote, which names its kind. The checkpoint lock (byte 1) is timed too: a PASSIVE checkpoint holds it and not the write
//! lock. The automatic checkpoint runs after the commit has released the write lock.
//!
//! Each record also has its start, and the time and the bytes of the reads, writes, and syncs that its thread made in the files while it
//! held the lock. `waits` says for a wait of another thread which of these records held the lock during it.
use crate::Res;
use libsqlite3_sys as ffi;
use std::cell::Cell;
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering::SeqCst};
use std::time::Instant;

const HOST: u32 = 1;
const DKLOG_DEL: u32 = 2;
const IMG_INS: u32 = 4;
const IMG_DEL: u32 = 8;
const SEG_INS: u32 = 16;
const SEG_DEL: u32 = 32;
const RESERVE: u32 = 64;
const SETTLE: u32 = 128;

static ON: AtomicBool = AtomicBool::new(false);
static ORIG: AtomicPtr<ffi::sqlite3_vfs> = AtomicPtr::new(std::ptr::null_mut());
type ShmLock = unsafe extern "C" fn(*mut ffi::sqlite3_file, c_int, c_int, c_int) -> c_int;
static SHM_LOCK: AtomicUsize = AtomicUsize::new(0);
static PATCHED: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
static HELD: Mutex<Vec<Held>> = Mutex::new(Vec::new());
static READ: AtomicUsize = AtomicUsize::new(0);
static WRITE_AT: AtomicUsize = AtomicUsize::new(0);
static SYNC: AtomicUsize = AtomicUsize::new(0);
static TRUNCATE: AtomicUsize = AtomicUsize::new(0);
static EPOCH: OnceLock<Instant> = OnceLock::new();

/// the file calls of one thread while it held a lock
#[derive(Clone, Copy, Default)]
pub struct Io {
    pub read_us: u64,
    pub read_bytes: u64,
    pub write_us: u64,
    pub write_bytes: u64,
    pub sync_us: u64,
    pub syncs: u64,
    pub truncate_us: u64,
}

/// one hold of the write lock, or of the checkpoint lock
pub struct Held {
    pub kind: String,
    pub host: bool,
    pub checkpoint: bool,
    /// microseconds since `install`
    pub start_us: u64,
    pub us: u64,
    pub io: Io,
}

/// Microseconds since `install`.
pub fn now_us() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_micros() as u64
}

thread_local! {
    static ROLE: Cell<&'static str> = const { Cell::new("background") };
    static LAST: Cell<u32> = const { Cell::new(0) };
    static WRITE: Cell<Option<(u64, u32)>> = const { Cell::new(None) };
    static CKPT: Cell<Option<u64>> = const { Cell::new(None) };
    static IO: Cell<Io> = const { Cell::new(Io { read_us: 0, read_bytes: 0, write_us: 0, write_bytes: 0, sync_us: 0, syncs: 0, truncate_us: 0 }) };
}

/// Names the calling thread in the records.
pub fn role(r: &'static str) {
    ROLE.set(r);
}
pub fn record(on: bool) {
    ON.store(on, SeqCst);
}
pub fn take() -> Vec<Held> {
    std::mem::take(&mut HELD.lock().unwrap())
}

fn kind_of(bits: u32) -> String {
    let role = ROLE.get();
    let what = if bits & HOST != 0 {
        return "host write".into();
    } else if bits & DKLOG_DEL != 0 {
        return "log trim".into();
    } else if bits & SEG_DEL != 0 {
        "merge publish"
    } else if bits & SEG_INS != 0 {
        "seal publish"
    } else if bits & IMG_INS != 0 {
        "stage image part"
    } else if bits & IMG_DEL != 0 {
        "cleanup of images"
    } else if bits & RESERVE != 0 {
        "reserve segment ids"
    } else if bits & SETTLE != 0 {
        "settle"
    } else {
        "other"
    };
    format!("{what} ({role} thread)")
}

fn bits_of(sql: &str) -> u32 {
    let s = sql.trim_start().to_ascii_lowercase();
    let after = |p: &str| {
        s.strip_prefix(p).map(|r| {
            r.split(|c: char| c.is_whitespace() || c == '(')
                .next()
                .unwrap_or("")
        })
    };
    let ins = after("insert into ").or_else(|| after("insert or replace into "));
    let del = after("delete from ");
    let upd = after("update ");
    let host = |t: &str| t == "base" || t == "v";
    let mut b = 0;
    if let Some(t) = ins {
        if host(t) {
            b |= HOST;
        } else if t.contains("_tv_img") {
            b |= IMG_INS;
        } else if t.contains("_tv_seg") {
            b |= SEG_INS;
        }
    }
    if let Some(t) = del {
        if host(t) {
            b |= HOST;
        } else if t.contains("dk_log") {
            b |= DKLOG_DEL;
        } else if t.contains("_tv_img") {
            b |= IMG_DEL;
        } else if t.contains("_tv_seg") {
            b |= SEG_DEL;
        } else if t.contains("_tv_del") || t.contains("_tv_log") {
            b |= SETTLE;
        }
    }
    if let Some(t) = upd {
        if host(t) {
            b |= HOST;
        } else if t.contains("_tv_manifest")
            && s.contains("next_seg = next_seg +")
            && !s.contains("version")
        {
            b |= RESERVE;
        } else if t.contains("_tv_manifest")
            && s.contains("stamp = random()")
            && !s.contains("version")
        {
            b |= SETTLE;
        }
    }
    b
}

unsafe extern "C" fn trace(_: c_uint, _: *mut c_void, _: *mut c_void, x: *mut c_void) -> c_int {
    if ON.load(SeqCst) && !x.is_null() {
        // SAFETY: for SQLITE_TRACE_STMT, x is the text of the statement
        let sql = unsafe { CStr::from_ptr(x.cast::<c_char>()) }.to_string_lossy();
        if !sql.starts_with("--") {
            let b = bits_of(&sql);
            LAST.set(b);
            if let Some((t, was)) = WRITE.get() {
                WRITE.set(Some((t, was | b)));
            }
        }
    }
    0
}

unsafe extern "C" fn on_connection(
    db: *mut ffi::sqlite3,
    _: *mut *mut c_char,
    _: *const ffi::sqlite3_api_routines,
) -> c_int {
    // SAFETY: a connection that is being opened
    unsafe {
        ffi::sqlite3_trace_v2(
            db,
            ffi::SQLITE_TRACE_STMT,
            Some(trace),
            std::ptr::null_mut(),
        )
    }
}

unsafe extern "C" fn shm_lock(
    file: *mut ffi::sqlite3_file,
    offset: c_int,
    n: c_int,
    flags: c_int,
) -> c_int {
    // SAFETY: stored from the methods of the default VFS before this function was installed
    let orig: ShmLock = unsafe { std::mem::transmute::<usize, ShmLock>(SHM_LOCK.load(SeqCst)) };
    // SAFETY: the arguments of SQLite, passed on
    let rc = unsafe { orig(file, offset, n, flags) };
    if rc != ffi::SQLITE_OK || flags & ffi::SQLITE_SHM_EXCLUSIVE == 0 || !ON.load(SeqCst) {
        return rc;
    }
    let taken = flags & ffi::SQLITE_SHM_LOCK != 0;
    if offset == 0 {
        if taken {
            IO.set(Io::default());
            WRITE.set(Some((now_us(), LAST.get())));
        } else if let Some((start_us, b)) = WRITE.take() {
            let kind = kind_of(b);
            let host = kind == "host write";
            let us = now_us() - start_us;
            let held = Held {
                kind,
                host,
                checkpoint: false,
                start_us,
                us,
                io: IO.get(),
            };
            HELD.lock().unwrap().push(held);
        }
    } else if offset == 1 && n == 1 {
        if taken {
            IO.set(Io::default());
            CKPT.set(Some(now_us()));
        } else if let Some(start_us) = CKPT.take() {
            let kind = format!("checkpoint, not the write lock ({} thread)", ROLE.get());
            let us = now_us() - start_us;
            let held = Held {
                kind,
                host: false,
                checkpoint: true,
                start_us,
                us,
                io: IO.get(),
            };
            HELD.lock().unwrap().push(held);
        }
    }
    rc
}

type ReadWrite =
    unsafe extern "C" fn(*mut ffi::sqlite3_file, *mut c_void, c_int, ffi::sqlite3_int64) -> c_int;
type Write =
    unsafe extern "C" fn(*mut ffi::sqlite3_file, *const c_void, c_int, ffi::sqlite3_int64) -> c_int;
type Sync = unsafe extern "C" fn(*mut ffi::sqlite3_file, c_int) -> c_int;

/// whether this thread holds a lock that is timed
fn timing() -> bool {
    WRITE.get().is_some() || CKPT.get().is_some()
}

fn note(f: impl FnOnce(&mut Io)) {
    let mut io = IO.get();
    f(&mut io);
    IO.set(io);
}

unsafe extern "C" fn read(
    file: *mut ffi::sqlite3_file,
    buf: *mut c_void,
    n: c_int,
    at: ffi::sqlite3_int64,
) -> c_int {
    // SAFETY: stored from the methods of the default VFS before this function was installed
    let orig: ReadWrite = unsafe { std::mem::transmute::<usize, ReadWrite>(READ.load(SeqCst)) };
    let t = timing().then(Instant::now);
    // SAFETY: the arguments of SQLite, passed on
    let rc = unsafe { orig(file, buf, n, at) };
    if let Some(t) = t {
        note(|io| {
            io.read_us += t.elapsed().as_micros() as u64;
            io.read_bytes += n as u64;
        });
    }
    rc
}

unsafe extern "C" fn write(
    file: *mut ffi::sqlite3_file,
    buf: *const c_void,
    n: c_int,
    at: ffi::sqlite3_int64,
) -> c_int {
    // SAFETY: stored from the methods of the default VFS before this function was installed
    let orig: Write = unsafe { std::mem::transmute::<usize, Write>(WRITE_AT.load(SeqCst)) };
    let t = timing().then(Instant::now);
    // SAFETY: the arguments of SQLite, passed on
    let rc = unsafe { orig(file, buf, n, at) };
    if let Some(t) = t {
        note(|io| {
            io.write_us += t.elapsed().as_micros() as u64;
            io.write_bytes += n as u64;
        });
    }
    rc
}

unsafe extern "C" fn sync(file: *mut ffi::sqlite3_file, flags: c_int) -> c_int {
    // SAFETY: stored from the methods of the default VFS before this function was installed
    let orig: Sync = unsafe { std::mem::transmute::<usize, Sync>(SYNC.load(SeqCst)) };
    let t = timing().then(Instant::now);
    // SAFETY: the arguments of SQLite, passed on
    let rc = unsafe { orig(file, flags) };
    if let Some(t) = t {
        note(|io| {
            io.sync_us += t.elapsed().as_micros() as u64;
            io.syncs += 1;
        });
    }
    rc
}

type Truncate = unsafe extern "C" fn(*mut ffi::sqlite3_file, ffi::sqlite3_int64) -> c_int;

unsafe extern "C" fn truncate(file: *mut ffi::sqlite3_file, size: ffi::sqlite3_int64) -> c_int {
    // SAFETY: stored from the methods of the default VFS before this function was installed
    let orig: Truncate = unsafe { std::mem::transmute::<usize, Truncate>(TRUNCATE.load(SeqCst)) };
    let t = timing().then(Instant::now);
    // SAFETY: the arguments of SQLite, passed on
    let rc = unsafe { orig(file, size) };
    if let Some(t) = t {
        note(|io| io.truncate_us += t.elapsed().as_micros() as u64);
    }
    rc
}

unsafe extern "C" fn open(
    _: *mut ffi::sqlite3_vfs,
    name: ffi::sqlite3_filename,
    file: *mut ffi::sqlite3_file,
    flags: c_int,
    out: *mut c_int,
) -> c_int {
    let orig = ORIG.load(SeqCst);
    // SAFETY: the default VFS, its own xOpen, and the buffer of the size that it asked for
    unsafe {
        let rc = (*orig).xOpen.unwrap()(orig, name, file, flags, out);
        let methods = (*file).pMethods;
        if !methods.is_null() && (*methods).iVersion >= 2 && (*methods).xShmLock.is_some() {
            let mut patched = PATCHED.lock().unwrap();
            let mine = match patched.iter().find(|p| p.0 == methods as usize) {
                Some(p) => p.1,
                None => {
                    let mut copy: ffi::sqlite3_io_methods = *methods;
                    SHM_LOCK.store((*methods).xShmLock.unwrap() as usize, SeqCst);
                    copy.xShmLock = Some(shm_lock);
                    READ.store((*methods).xRead.unwrap() as usize, SeqCst);
                    WRITE_AT.store((*methods).xWrite.unwrap() as usize, SeqCst);
                    SYNC.store((*methods).xSync.unwrap() as usize, SeqCst);
                    copy.xRead = Some(read);
                    copy.xWrite = Some(write);
                    copy.xSync = Some(sync);
                    TRUNCATE.store((*methods).xTruncate.unwrap() as usize, SeqCst);
                    copy.xTruncate = Some(truncate);
                    let p = Box::into_raw(Box::new(copy)) as usize;
                    patched.push((methods as usize, p));
                    p
                }
            };
            (*file).pMethods = mine as *const ffi::sqlite3_io_methods;
        }
        rc
    }
}

/// Call before the first connection of the process.
pub fn install() -> Res<()> {
    now_us();
    // SAFETY: registration of a copy of the default VFS that lives as long as the process
    unsafe {
        let orig = ffi::sqlite3_vfs_find(std::ptr::null());
        if orig.is_null() {
            return Err("no default VFS".into());
        }
        ORIG.store(orig, SeqCst);
        let mut vfs: ffi::sqlite3_vfs = *orig;
        vfs.zName = c"hn-timed".as_ptr();
        vfs.xOpen = Some(open);
        vfs.pNext = std::ptr::null_mut();
        if ffi::sqlite3_vfs_register(Box::into_raw(Box::new(vfs)), 1) != ffi::SQLITE_OK {
            return Err("the VFS was not registered".into());
        }
        type Entry = unsafe extern "C" fn(
            *mut ffi::sqlite3,
            *mut *mut c_char,
            *const ffi::sqlite3_api_routines,
        ) -> c_int;
        if ffi::sqlite3_auto_extension(Some(on_connection as Entry)) != ffi::SQLITE_OK {
            return Err("the trace was not registered".into());
        }
    }
    Ok(())
}
