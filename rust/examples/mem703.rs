//! Memory of one build of a tier at rest and at its peak (issue #703). The program of the kit research/703-memory: the tier as a library
//! user gets it (`Config::defaults()` with 4 build threads, no host), a checkpoint of the empty tier (the segments of a seal are files), rows
//! added one after another, one `seal_now`, settled with `await_idle`. One line `MEM703` gives the numbers, each from where it is measured:
//! `peakAnonMiB` and `settledAnonMiB` (`RssAnon`, the peak sampled every 20 ms), `peakLiveMiB` and `settledLiveMiB` (bytes that the program
//! has allocated and not freed, by a counting allocator), `settledFreeMiB` (bytes that glibc keeps free in its arenas, `mallinfo2`) and
//! `settledMappedMiB` (its mapped blocks). Rows are generated unit vectors (a hash of the row number), so that every build gets the same.
//! Usage: `mem703 <label> <rows> <dim> <workdir> [merge]`. With `merge` the rows are sealed as two segments and a merge of them follows; its peaks are a second line,
//! `MERGE703`, with the peaks counted from the start of the merge. glibc on Linux only; elsewhere the program says so and exits 2.

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod run {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    use std::time::{Duration, Instant};

    use tiervec::{Config, Metric, TieredIndex};

    static LIVE: AtomicI64 = AtomicI64::new(0);
    static PEAK_LIVE: AtomicI64 = AtomicI64::new(0);
    static PEAK_ANON: AtomicI64 = AtomicI64::new(0);

    struct Counting;

    fn bump(d: i64) {
        LIVE.fetch_add(d, Ordering::Relaxed);
        PEAK_LIVE.fetch_max(live(), Ordering::Relaxed);
    }

    /// the bytes of the allocator and of the tails' mapped arrays
    fn live() -> i64 {
        LIVE.load(Ordering::Relaxed) + tiervec::tail_mapped_bytes() as i64
    }

    // SAFETY: every call goes to the system allocator; the counters are atomics.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            bump(l.size() as i64);
            unsafe { System.alloc(l) }
        }
        unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
            bump(l.size() as i64);
            unsafe { System.alloc_zeroed(l) }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            bump(-(l.size() as i64));
            unsafe { System.dealloc(p, l) }
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            bump(n as i64 - l.size() as i64);
            unsafe { System.realloc(p, l, n) }
        }
    }

    #[global_allocator]
    static COUNTING: Counting = Counting;

    fn anon_kb() -> i64 {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("RssAnon"))
                    .and_then(|l| l.split_whitespace().nth(1).and_then(|v| v.parse().ok()))
            })
            .unwrap_or(-1)
    }

    fn mib(bytes: i64) -> f64 {
        bytes as f64 / 1048576.0
    }

    fn mix(mut z: u64) -> u64 {
        z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn main() -> std::process::ExitCode {
        let a: Vec<String> = std::env::args().collect();
        if a.len() != 5 && !(a.len() == 6 && a[5] == "merge") {
            eprintln!("usage: mem703 <label> <rows> <dim> <workdir> [merge]");
            return std::process::ExitCode::from(2);
        }
        let merge = a.len() == 6;
        let (label, dir) = (&a[1], std::path::PathBuf::from(&a[4]).join("index"));
        let (n, dim): (usize, usize) = (a[2].parse().expect("rows"), a[3].parse().expect("dim"));
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let sampler = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    PEAK_ANON.fetch_max(anon_kb(), Ordering::Relaxed);
                    PEAK_LIVE.fetch_max(live(), Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(20));
                }
            })
        };
        let mut cfg = Config::defaults();
        cfg.build_threads = 4;
        if merge {
            cfg.merge_trigger_ratio = 0.0; // nothing merges by itself: the merge below is the one that is measured
            cfg.max_segments = 8;
        }
        let t = TieredIndex::create(dim, Metric::Dot, cfg)
            .expect("create")
            .shared();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("workdir");
        t.checkpoint(&dir).expect("checkpoint");
        let mut v = vec![0f32; dim];
        let t0 = Instant::now();
        let half = if merge { n / 2 } else { n };
        for i in 0..n {
            if merge && i == half {
                t.seal_now().expect("seal");
            }
            let mut s = i as u64;
            let mut norm = 0f32;
            for x in v.iter_mut() {
                s = mix(s);
                *x = ((s >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32;
                norm += *x * *x;
            }
            let norm = norm.sqrt();
            v.iter_mut().for_each(|x| *x /= norm);
            t.add(i as i64, &v).expect("add");
        }
        let add_s = t0.elapsed().as_secs_f64();
        let added_anon = anon_kb();
        t.seal_now().expect("seal");
        while !t.await_idle(Duration::from_millis(1000)) {}
        let build_s = t0.elapsed().as_secs_f64();
        std::thread::sleep(Duration::from_secs(2));
        // SAFETY: `mallinfo2` only reads the counters of the allocator.
        let mi = unsafe { libc::mallinfo2() };
        let anon = anon_kb();
        PEAK_ANON.fetch_max(anon, Ordering::Relaxed);
        println!(
            "MEM703 label={label} rows={n} dim={dim} segments={} addSeconds={add_s:.1} buildSeconds={build_s:.1} peakAnonMiB={:.0} addedAnonMiB={:.0} settledAnonMiB={:.0} peakLiveMiB={:.0} settledLiveMiB={:.0} settledFreeMiB={:.0} settledMappedMiB={:.0}",
            t.segment_count(),
            PEAK_ANON.load(Ordering::Relaxed) as f64 / 1024.0,
            added_anon as f64 / 1024.0,
            anon as f64 / 1024.0,
            mib(PEAK_LIVE.load(Ordering::Relaxed)),
            mib(live()),
            mi.fordblks as f64 / 1048576.0,
            mi.hblkhd as f64 / 1048576.0,
        );
        // the peaks of the merge are counted from its start, after the line of the build has its own
        if merge {
            let (anon0, live0) = (anon_kb(), live());
            PEAK_ANON.store(anon0, Ordering::Relaxed);
            PEAK_LIVE.store(live0, Ordering::Relaxed);
            let m0 = Instant::now();
            assert!(t.merge_now().expect("merge"), "no merge was due");
            while !t.await_idle(Duration::from_millis(1000)) {}
            let merge_s = m0.elapsed().as_secs_f64();
            std::thread::sleep(Duration::from_secs(2));
            println!(
                "MERGE703 label={label} rows={n} dim={dim} segments={} mergeSeconds={merge_s:.1} startAnonMiB={:.0} peakAnonMiB={:.0} settledAnonMiB={:.0} startLiveMiB={:.0} peakLiveMiB={:.0} settledLiveMiB={:.0}",
                t.segment_count(),
                anon0 as f64 / 1024.0,
                PEAK_ANON.load(Ordering::Relaxed).max(anon_kb()) as f64 / 1024.0,
                anon_kb() as f64 / 1024.0,
                mib(live0),
                mib(PEAK_LIVE.load(Ordering::Relaxed)),
                mib(live()),
            );
        }
        stop.store(true, Ordering::Relaxed);
        let _ = sampler.join();
        std::process::ExitCode::SUCCESS
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn main() -> std::process::ExitCode {
    run::main()
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn main() -> std::process::ExitCode {
    eprintln!("mem703 needs glibc on Linux (mallinfo2)");
    std::process::ExitCode::from(2)
}
