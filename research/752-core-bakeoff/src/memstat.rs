//! What the process holds, read from /proc: resident memory split into anonymous (the heap of the adapter and the driver) and file-backed
//! (an adapter's mapped index files and code), the peak of each by phase.
//! Nothing is subtracted: the driver reports its own share beside the totals.
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Clone, Copy, Default)]
pub struct Now {
    pub anon_kib: u64,
    pub file_kib: u64,
    pub shmem_kib: u64,
    pub total_kib: u64,
}
pub fn now() -> Now {
    let s = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let get = |k: &str| {
        s.lines()
            .find(|l| l.starts_with(k))
            .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
            .unwrap_or(0u64)
    };
    Now {
        anon_kib: get("RssAnon:"),
        file_kib: get("RssFile:"),
        shmem_kib: get("RssShmem:"),
        total_kib: get("VmRSS:"),
    }
}

/// Gives what glibc's allocator holds after frees back to the kernel, so that the next reading is what is in use. It changes the state for
/// what follows, so it is called only before the first reading and before the final one. A library with its own allocator is not reached.
pub fn trim_heap() {
    #[cfg(target_env = "gnu")]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: no pointers; glibc allows the call from any thread at any time
        unsafe { malloc_trim(0) };
    }
}

/// The CPU clock of one thread, readable from any thread.
#[derive(Clone, Copy)]
pub struct ThreadClock(i32);
#[repr(C)]
struct Ts {
    s: i64,
    n: i64,
}
unsafe extern "C" {
    fn clock_gettime(c: i32, t: *mut Ts) -> i32;
    fn pthread_self() -> usize;
    fn pthread_getcpuclockid(thread: usize, clock: *mut i32) -> i32;
}
/// CLOCK_THREAD_CPUTIME_ID
const THIS_THREAD: i32 = 3;
impl ThreadClock {
    /// The clock of the calling thread; it may be read while that thread lives.
    pub fn of_this_thread() -> ThreadClock {
        let mut c = THIS_THREAD;
        // SAFETY: the calling thread, and room for one clock id
        if unsafe { pthread_getcpuclockid(pthread_self(), &mut c) } != 0 {
            c = THIS_THREAD;
        }
        ThreadClock(c)
    }
    /// CPU seconds of the thread so far.
    pub fn s(&self) -> f64 {
        let mut t = Ts { s: 0, n: 0 };
        // SAFETY: t is a valid timespec
        unsafe { clock_gettime(self.0, &mut t) };
        t.s as f64 + t.n as f64 * 1e-9
    }
}

/// Resets the kernel's peak (VmHWM) of this process, so that a phase starts from what it holds now.
pub fn reset_hwm() {
    let _ = fs::write("/proc/self/clear_refs", "5");
}

/// One phase's peaks, kB: anonymous, file-backed and total as sampled, and the kernel's high-water mark of the total.
#[derive(Clone, Copy, Default, Debug)]
pub struct Peak {
    pub anon: u64,
    pub file: u64,
    pub sampled: u64,
    pub hwm: u64,
}
impl Peak {
    /// The peaks of two phases as one.
    pub fn max(self, o: Peak) -> Peak {
        Peak {
            anon: self.anon.max(o.anon),
            file: self.file.max(o.file),
            sampled: self.sampled.max(o.sampled),
            hwm: self.hwm.max(o.hwm),
        }
    }
}

#[derive(Default)]
struct Peaks {
    anon: AtomicU64,
    file: AtomicU64,
    total: AtomicU64,
}
/// The phases of a run: open and load, the save after it, the effort sweep and first checkpoint, the stream with its drain, and the end
/// (its readings and the last save).
pub const PHASES: usize = 5;
/// The live folder is measured every this many samples (200 ms).
const LIVE_EVERY: u32 = 10;

/// The peak resident size (VmHWM) since the last `reset_hwm`, kB. The kernel keeps it, so no peak is too short for it.
pub fn hwm_kib() -> u64 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines().find_map(|l| {
                l.strip_prefix("VmHWM:")?
                    .split_whitespace()
                    .next()?
                    .parse()
                    .ok()
            })
        })
        .unwrap_or(0)
}

/// A thread that reads the process every 20 ms and keeps the largest anonymous, file-backed and total resident size of each phase. The peaks
/// that count are the kernel's (`hwm_kib`); these split them and give the curve.
pub struct Sampler {
    stop: Arc<AtomicBool>,
    phase: Arc<AtomicUsize>,
    peaks: Arc<[Peaks; PHASES]>,
    clock: Arc<OnceLock<ThreadClock>>,
    live_peak: Arc<AtomicU64>,
    h: Option<JoinHandle<()>>,
}
impl Sampler {
    /// `live`: the folder of the adapter's own files, measured beside the memory.
    pub fn start(live: Option<std::path::PathBuf>) -> Sampler {
        let stop = Arc::new(AtomicBool::new(false));
        let phase = Arc::new(AtomicUsize::new(0));
        let peaks: Arc<[Peaks; PHASES]> = Arc::new(Default::default());
        let clock = Arc::new(OnceLock::new());
        let live_peak = Arc::new(AtomicU64::new(0));
        let (s, ph, pk) = (stop.clone(), phase.clone(), peaks.clone());
        let (ck, lp) = (clock.clone(), live_peak.clone());
        let h = std::thread::spawn(move || {
            let _ = ck.set(ThreadClock::of_this_thread());
            let mut i = 0u32;
            while !s.load(Relaxed) {
                let at = ph.load(Relaxed).min(PHASES - 1);
                let n = now();
                // a reading that a phase change overtook belongs to neither
                if ph.load(Relaxed).min(PHASES - 1) == at {
                    let p = &pk[at];
                    p.anon.fetch_max(n.anon_kib, Relaxed);
                    p.file.fetch_max(n.file_kib, Relaxed);
                    p.total.fetch_max(n.total_kib, Relaxed);
                }
                if let Some(d) = live.as_deref().filter(|_| i.is_multiple_of(LIVE_EVERY)) {
                    lp.fetch_max(size_under(d).allocated, Relaxed);
                }
                i = i.wrapping_add(1);
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        while clock.get().is_none() {
            std::thread::yield_now();
        }
        Sampler {
            stop,
            phase,
            peaks,
            clock,
            live_peak,
            h: Some(h),
        }
    }
    /// CPU seconds of the sampler's thread so far: the driver's, not the library's.
    pub fn cpu_s(&self) -> f64 {
        self.clock.get().map_or(0.0, ThreadClock::s)
    }
    /// The largest size of the live folder that a sample saw, bytes in blocks.
    pub fn live_peak(&self) -> u64 {
        self.live_peak.load(Relaxed)
    }
    /// 0 = open and load, 1 = save, 2 = effort sweep and first checkpoint, 3 = stream and drain, 4 = end
    pub fn set_phase(&self, p: usize) {
        self.phase.store(p, Relaxed);
    }
    /// Ends phase `p`: its sampled peaks and the kernel's, then the kernel's is reset and phase `p + 1` begins. `before_reset` runs between
    /// the reading and the reset (memory of the driver's that goes back there is in this phase and not in the next).
    pub fn close(&self, p: usize, before_reset: impl FnOnce()) -> Peak {
        let (anon, file, total) = self.peak(p);
        let hwm = hwm_kib();
        before_reset();
        reset_hwm();
        self.set_phase(p + 1);
        Peak {
            anon,
            file,
            sampled: total,
            hwm,
        }
    }
    /// (peak anon, peak file, peak total) of a phase, kB, with a reading taken now.
    pub fn peak(&self, phase: usize) -> (u64, u64, u64) {
        let p = &self.peaks[phase];
        let (mut a, mut f, mut t) = (
            p.anon.load(Relaxed),
            p.file.load(Relaxed),
            p.total.load(Relaxed),
        );
        // the reading taken now belongs to the phase that is running, never to a finished one
        if self.phase.load(Relaxed) == phase {
            let n = now();
            a = a.max(n.anon_kib);
            f = f.max(n.file_kib);
            t = t.max(n.total_kib);
        }
        (a, f, t)
    }
}
impl Drop for Sampler {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(h) = self.h.take() {
            let _ = h.join();
        }
    }
}

/// What the process (all its threads) has caused to be written to storage so far, from /proc/self/io: `write_bytes` counts a page when it is
/// dirtied, `cancelled_write_bytes` the dirtied bytes that never reached the disk because the file was truncated or removed first. Writes to a
/// memory file system are not counted, so the work directory has to be on a disk.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DiskIo {
    pub write_bytes: u64,
    pub cancelled_write_bytes: u64,
}
impl DiskIo {
    /// `None` when the kernel does not give the figures.
    pub fn read() -> Option<DiskIo> {
        DiskIo::parse(&fs::read_to_string("/proc/self/io").ok()?)
    }
    fn parse(s: &str) -> Option<DiskIo> {
        let get = |k: &str| {
            s.lines()
                .find_map(|l| l.strip_prefix(k)?.trim().parse::<u64>().ok())
        };
        Some(DiskIo {
            write_bytes: get("write_bytes:")?,
            cancelled_write_bytes: get("cancelled_write_bytes:")?,
        })
    }
    pub fn since(self, start: DiskIo) -> DiskIo {
        DiskIo {
            write_bytes: self.write_bytes.saturating_sub(start.write_bytes),
            cancelled_write_bytes: self
                .cancelled_write_bytes
                .saturating_sub(start.cancelled_write_bytes),
        }
    }
    pub fn plus(self, o: DiskIo) -> DiskIo {
        DiskIo {
            write_bytes: self.write_bytes + o.write_bytes,
            cancelled_write_bytes: self.cancelled_write_bytes + o.cancelled_write_bytes,
        }
    }
}

/// Major page faults of the process (all its threads) so far.
pub fn major_faults() -> Option<u64> {
    let s = fs::read_to_string("/proc/self/stat").ok()?;
    // the fields after the command name, which may hold spaces: the state is field 3, majflt field 12
    s.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(9)?
        .parse()
        .ok()
}

/// The process's control group (version 2) as the kernel counts it, or null. It holds every process of the group, not only this one.
pub fn cgroup() -> Value {
    let Some(rel) = fs::read_to_string("/proc/self/cgroup").ok().and_then(|s| {
        s.lines()
            .find_map(|l| l.strip_prefix("0::").map(str::to_string))
    }) else {
        return Value::Null;
    };
    let dir = format!("/sys/fs/cgroup{}", rel.trim_end_matches('/'));
    let read = |f: &str| fs::read_to_string(format!("{dir}/{f}")).ok();
    let fields = |f: &str, keys: Option<&[&str]>| {
        read(f).map_or(Value::Null, |s| {
            Value::Object(
                s.lines()
                    .filter_map(|l| l.split_once(' '))
                    .filter(|(k, _)| keys.is_none_or(|w| w.contains(k)))
                    .filter_map(|(k, v)| {
                        Some((k.to_string(), json!(v.trim().parse::<u64>().ok()?)))
                    })
                    .collect(),
            )
        })
    };
    json!({
        "path": rel,
        "memory_stat_bytes": fields("memory.stat", Some(&["anon", "file", "file_mapped", "shmem", "kernel"])),
        "memory_peak_bytes": read("memory.peak").and_then(|s| s.trim().parse::<u64>().ok()),
        "cpu_stat": fields("cpu.stat", None),
    })
}

/// The size of a file, or of everything under a directory.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    /// the blocks the files take on the file system (`st_blocks * 512`): what the disk holds
    pub allocated: u64,
    /// the files' lengths, holes and unused preallocation included
    pub apparent: u64,
}

pub fn size_under(p: &std::path::Path) -> Size {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::read_dir(p)
            .map(|d| {
                d.flatten()
                    .map(|e| size_under(&e.path()))
                    .fold(Size::default(), |a, b| Size {
                        allocated: a.allocated + b.allocated,
                        apparent: a.apparent + b.apparent,
                    })
            })
            .unwrap_or_default(),
        Ok(m) => Size {
            allocated: m.blocks() * 512,
            apparent: m.len(),
        },
        Err(_) => Size::default(),
    }
}

/// Pins the process to a CPU set such as "0-5,8" (every thread started later inherits it). The set is recorded by the caller.
pub fn pin_cpus(spec: &str) -> Result<(), String> {
    let mut mask = [0u64; 16];
    for part in spec.split(',').filter(|p| !p.is_empty()) {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b): (usize, usize) = (
            a.trim()
                .parse()
                .map_err(|_| format!("--cpus {spec}: not a CPU list"))?,
            b.trim()
                .parse()
                .map_err(|_| format!("--cpus {spec}: not a CPU list"))?,
        );
        if a > b || b >= 1024 {
            return Err(format!("--cpus {spec}: bad range"));
        }
        for c in a..=b {
            mask[c / 64] |= 1 << (c % 64);
        }
    }
    unsafe extern "C" {
        fn sched_setaffinity(pid: i32, size: usize, mask: *const u64) -> i32;
    }
    // SAFETY: mask is 128 bytes, the size passed
    if unsafe { sched_setaffinity(0, 128, mask.as_ptr()) } != 0 {
        return Err(format!("sched_setaffinity {spec} failed"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_this_process() {
        let n = now();
        assert!(n.total_kib > 0 && n.anon_kib > 0);
        let s = Sampler::start(None);
        let v = vec![1u8; 64 << 20];
        std::thread::sleep(Duration::from_millis(80));
        let (anon, _, _) = s.peak(0);
        assert!(
            anon >= 60 << 10,
            "anon peak {anon} kB should include the 64 MiB vector {}",
            v[5]
        );
    }
    #[cfg(target_env = "gnu")]
    #[test]
    fn trimming_returns_freed_memory() {
        // small blocks come from the heap, not from mappings of their own; the last one stays, so the top of the heap cannot shrink
        let mut v: Vec<Vec<u8>> = (0..200_000).map(|_| vec![1u8; 1024]).collect();
        let last = v.pop().unwrap();
        drop(v);
        let before = now().anon_kib;
        trim_heap();
        let after = now().anon_kib;
        assert!(
            after + (100 << 10) < before,
            "{before} kB before, {after} kB after the trim, {}",
            last[0]
        );
    }
    #[test]
    fn disk_io_reads_and_subtracts() {
        let a = DiskIo::parse("rchar: 9\nwrite_bytes: 100\ncancelled_write_bytes: 40\n").unwrap();
        let b = DiskIo::parse("write_bytes: 350\ncancelled_write_bytes: 40\n").unwrap();
        assert_eq!(
            b.since(a),
            DiskIo {
                write_bytes: 250,
                cancelled_write_bytes: 0
            }
        );
        assert_eq!(a.plus(a).write_bytes, 200);
        assert_eq!(DiskIo::parse("rchar: 9\n"), None);
    }
    #[test]
    fn size_counts_blocks_and_keeps_the_length() {
        let d = std::env::temp_dir().join(format!("bk-size-{}", std::process::id()));
        fs::create_dir_all(d.join("sub")).unwrap();
        // a sparse file: 64 MiB long, nothing written
        fs::File::create(d.join("sparse"))
            .unwrap()
            .set_len(64 << 20)
            .unwrap();
        fs::write(d.join("sub/dense"), vec![1u8; 1 << 20]).unwrap();
        let s = size_under(&d);
        fs::remove_dir_all(&d).unwrap();
        assert_eq!(s.apparent, (64 << 20) + (1 << 20));
        assert!(s.allocated >= 1 << 20 && s.allocated < 2 << 20, "{s:?}");
    }
    #[test]
    fn cpu_list_parses_and_rejects() {
        assert!(pin_cpus("x").is_err());
        assert!(pin_cpus("5-2").is_err());
    }
}
