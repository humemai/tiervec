//! What the process holds, read from /proc: resident memory split into anonymous (the heap of the adapter and the driver) and file-backed
//! (the mapped pool and mapped index files), the peak of each in two phases (load, stream), and the share of the shared pool mapping.
//! Nothing is subtracted: the driver reports its own share beside the totals.
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Clone, Copy, Default)]
pub struct Now {
    pub anon_kib: u64,
    pub file_kib: u64,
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
        total_kib: get("VmRSS:"),
    }
}

/// Resident kB of the mappings that lie inside `[start, end)` (the pool file), from /proc/self/smaps.
pub fn mapping_rss_kib(start: usize, end: usize) -> u64 {
    let s = fs::read_to_string("/proc/self/smaps").unwrap_or_default();
    let (mut inside, mut sum) = (false, 0u64);
    for l in s.lines() {
        let first = l.split_whitespace().next().unwrap_or("");
        if let Some((a, b)) = first.split_once('-')
            && let (Ok(a), Ok(b)) = (usize::from_str_radix(a, 16), usize::from_str_radix(b, 16))
            && l.contains(' ')
        {
            inside = a >= start && a < end && b > a; // the last page of the mapping reaches past `end`
        } else if inside && l.starts_with("Rss:") {
            sum += l
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse().ok())
                .unwrap_or(0u64);
        }
    }
    sum
}

/// Resets the kernel's peak (VmHWM) of this process, so that a phase starts from what it holds now.
pub fn reset_hwm() {
    let _ = fs::write("/proc/self/clear_refs", "5");
}

#[derive(Default)]
struct Peaks {
    anon: AtomicU64,
    file: AtomicU64,
    total: AtomicU64,
}
/// A thread that reads the process every 20 ms and keeps the largest anonymous, file-backed and total resident size of each of three phases.
pub struct Sampler {
    stop: Arc<AtomicBool>,
    phase: Arc<AtomicUsize>,
    peaks: Arc<[Peaks; 3]>,
    h: Option<JoinHandle<()>>,
}
impl Sampler {
    pub fn start() -> Sampler {
        let stop = Arc::new(AtomicBool::new(false));
        let phase = Arc::new(AtomicUsize::new(0));
        let peaks: Arc<[Peaks; 3]> = Arc::new(Default::default());
        let (s, ph, pk) = (stop.clone(), phase.clone(), peaks.clone());
        let h = std::thread::spawn(move || {
            while !s.load(Relaxed) {
                let n = now();
                let p = &pk[ph.load(Relaxed).min(2)];
                p.anon.fetch_max(n.anon_kib, Relaxed);
                p.file.fetch_max(n.file_kib, Relaxed);
                p.total.fetch_max(n.total_kib, Relaxed);
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        Sampler {
            stop,
            phase,
            peaks,
            h: Some(h),
        }
    }
    /// 0 = load, 1 = save of the loaded index and effort sweep, 2 = stream
    pub fn set_phase(&self, p: usize) {
        self.phase.store(p, Relaxed);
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

/// Bytes of a file, or of everything under a directory.
pub fn size_under(p: &std::path::Path) -> u64 {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::read_dir(p)
            .map(|d| d.flatten().map(|e| size_under(&e.path())).sum())
            .unwrap_or(0),
        Ok(m) => m.len(),
        Err(_) => 0,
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
        let s = Sampler::start();
        let v = vec![1u8; 64 << 20];
        std::thread::sleep(Duration::from_millis(80));
        let (anon, _, _) = s.peak(0);
        assert!(
            anon >= 60 << 10,
            "anon peak {anon} kB should include the 64 MiB vector {}",
            v[5]
        );
    }
    #[test]
    fn cpu_list_parses_and_rejects() {
        assert!(pin_cpus("x").is_err());
        assert!(pin_cpus("5-2").is_err());
    }
}

#[cfg(test)]
mod map_tests {
    use super::*;
    #[test]
    fn mapped_file_pages_are_counted_with_a_length_that_is_not_a_page_multiple() {
        let path = std::env::temp_dir().join(format!("bk-memstat-{}", std::process::id()));
        std::fs::write(&path, vec![7u8; 5 * 4096 + 100]).unwrap();
        let f = std::fs::File::open(&path).unwrap();
        // SAFETY: a private file of this test, not changed while mapped
        let m = unsafe { memmap2::Mmap::map(&f) }.unwrap();
        let s: u64 = m.iter().map(|b| *b as u64).sum(); // touch every page
        assert!(s > 0);
        let start = m.as_ptr() as usize;
        let kib = mapping_rss_kib(start, start + m.len());
        std::fs::remove_file(&path).unwrap();
        assert!(kib >= 20, "{kib} kB resident of a 5-page mapping");
    }
}
