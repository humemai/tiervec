//! What one phase costs, read from the kernel and the same for every engine: the resident memory of the whole process (anonymous, mapped
//! files, shared memory), the CPU time of its control group (every thread), and the bytes written. The kernel keeps the two peaks
//! (`VmHWM`, `memory.peak`), so a short one is not missed; the parts are sampled every 5 ms. See ../README.md, "How things are counted".
use crate::memstat::{DiskIo, reset_hwm};
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Seek, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

static LIVE: OnceLock<std::path::PathBuf> = OnceLock::new();
/// The folder of the database and every file an engine keeps: its largest allocated size is taken every 200 ms of a phase.
pub fn live_dir(p: &std::path::Path) {
    let _ = LIVE.set(p.to_path_buf());
}
fn field(s: &str, k: &str) -> u64 {
    s.lines()
        .find_map(|l| l.strip_prefix(k)?.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}
/// (anonymous, mapped files, shared memory) resident now, kB
pub fn resident() -> [u64; 3] {
    let s = fs::read_to_string("/proc/self/status").unwrap_or_default();
    [
        field(&s, "RssAnon:"),
        field(&s, "RssFile:"),
        field(&s, "RssShmem:"),
    ]
}
pub fn cgroup() -> String {
    let s = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    let p = s.lines().find_map(|l| l.strip_prefix("0::")).unwrap_or("/");
    format!("/sys/fs/cgroup{}", p.trim_end())
}
/// (user, system) CPU seconds of the control group
fn cg_cpu() -> (f64, f64) {
    let s = fs::read_to_string(format!("{}/cpu.stat", cgroup())).unwrap_or_default();
    (
        field(&s, "user_usec ") as f64 / 1e6,
        field(&s, "system_usec ") as f64 / 1e6,
    )
}
/// CPU seconds of the calling thread: what the benchmark's own checks cost, to be named beside the group's total
pub fn thread_cpu_s() -> f64 {
    let s = fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
    s.split_whitespace()
        .next()
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(0.0)
        / 1e9
}
/// Major page faults of the process so far, every thread (`getrusage`)
pub fn majflt() -> u64 {
    unsafe extern "C" {
        fn getrusage(who: i32, usage: *mut [i64; 18]) -> i32;
    }
    let mut u = [0i64; 18];
    // SAFETY: the size of `struct rusage` on 64-bit Linux: two timevals and 14 longs; `ru_majflt` is the tenth
    unsafe { getrusage(0, &mut u) };
    u[9] as u64
}
/// Bytes that the process has had read from the disk so far (mapped pages and `pread` alike)
pub fn read_bytes() -> u64 {
    field(
        &fs::read_to_string("/proc/self/io").unwrap_or_default(),
        "read_bytes:",
    )
}
/// bytes SQLite holds (its page cache included)
fn sqlite_bytes() -> u64 {
    // SAFETY: no precondition, thread safe
    unsafe { rusqlite::ffi::sqlite3_memory_used() as u64 }
}
fn mb(kib: u64) -> f64 {
    (kib as f64 / 102.4).round() / 10.0
}

#[derive(Default)]
struct Max {
    anon: AtomicU64,
    file: AtomicU64,
    shmem: AtomicU64,
    sqlite: AtomicU64,
    live: AtomicU64,
    /// the sampler's own CPU, microseconds: taken out of the phase's CPU
    sampler_us: AtomicU64,
}
impl Max {
    fn look(&self) {
        let [a, f, s] = resident();
        self.anon.fetch_max(a, Relaxed);
        self.file.fetch_max(f, Relaxed);
        self.shmem.fetch_max(s, Relaxed);
        self.sqlite.fetch_max(sqlite_bytes() / 1024, Relaxed);
    }
}

pub struct Meter {
    t: Instant,
    cpu: (f64, f64),
    io: Option<DiskIo>,
    read: u64,
    peak_file: Option<fs::File>,
    max: Arc<Max>,
    stop: Arc<AtomicBool>,
    h: Option<JoinHandle<()>>,
}
impl Meter {
    pub fn start() -> Meter {
        reset_hwm();
        // a write resets the peak for this file descriptor only (kernel 6.12 and later); on an older one the figure is left out
        let peak_file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!("{}/memory.peak", cgroup()))
            .ok()
            .and_then(|mut f| f.write_all(b"1").ok().map(|()| f));
        let (max, stop) = (Arc::new(Max::default()), Arc::new(AtomicBool::new(false)));
        let (m, s) = (max.clone(), stop.clone());
        let h = std::thread::spawn(move || {
            let mut turn = 0u32;
            while !s.load(Relaxed) {
                m.look();
                if turn.is_multiple_of(40)
                    && let Some(d) = LIVE.get()
                {
                    m.live
                        .fetch_max(crate::memstat::size_under(d).allocated, Relaxed);
                }
                turn = turn.wrapping_add(1);
                m.sampler_us.store((thread_cpu_s() * 1e6) as u64, Relaxed);
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        Meter {
            t: Instant::now(),
            cpu: cg_cpu(),
            io: DiskIo::read(),
            read: read_bytes(),
            peak_file,
            max,
            stop,
            h: Some(h),
        }
    }
    /// `checks_cpu_s`: the benchmark's own checks inside this phase (on the calling thread), part of the CPU totals.
    pub fn end(mut self, checks_cpu_s: f64) -> Value {
        self.max.look();
        let cpu = cg_cpu();
        let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
        let group_peak = self.peak_file.as_mut().and_then(|f| {
            let mut s = String::new();
            f.rewind().ok()?;
            f.read_to_string(&mut s).ok()?;
            s.trim().parse::<u64>().ok()
        });
        let written = match (self.io, DiskIo::read()) {
            (Some(a), Some(b)) => Some(b.since(a).write_bytes),
            _ => None,
        };
        let m = &self.max;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        json!({"end_unix_s": now, "seconds": self.t.elapsed().as_secs_f64(),
            "rss_peak_mb": mb(field(&status, "VmHWM:")), "anon_peak_mb": mb(m.anon.load(Relaxed)), "file_peak_mb": mb(m.file.load(Relaxed)),
            "shmem_peak_mb": mb(m.shmem.load(Relaxed)), "sqlite_peak_mb": mb(m.sqlite.load(Relaxed)),
            "cgroup_peak_mb": group_peak.map(|b| mb(b / 1024)),
            "cpu_user_s": cpu.0 - self.cpu.0, "cpu_system_s": cpu.1 - self.cpu.1, "cpu_checks_s": checks_cpu_s, "cpu_sampler_s": m.sampler_us.load(Relaxed) as f64 / 1e6,
            "live_peak_bytes": m.live.load(Relaxed), "write_bytes": written, "read_bytes": read_bytes().saturating_sub(self.read)})
    }
}
impl Drop for Meter {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(h) = self.h.take() {
            let _ = h.join();
        }
    }
}

/// What the process holds now, after the allocator has given back what it can.
pub fn at_rest() -> Value {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    // SAFETY: no precondition
    unsafe { malloc_trim(0) };
    let [a, f, s] = resident();
    json!({"anon_mb": mb(a), "file_mb": mb(f), "shmem_mb": mb(s), "rss_mb": mb(a + f + s), "sqlite_mb": mb(sqlite_bytes() / 1024)})
}

/// A hash of a file's bytes (FNV-1a), to tell one adapter build from another
pub fn file_hash(p: &str) -> String {
    let h = fs::read(p)
        .unwrap_or_default()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
        });
    format!("{h:016x}")
}
