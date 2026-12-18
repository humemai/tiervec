//! The release gates of issue #321 for the Rust build: the same gates, the same bars, the same data files, and the same result files as the
//! Java program `ai.humem.tiervec.ScaleGate` (`java/src/bench/java/ai/humem/tiervec/ScaleGate.java`), so that one scoring reads both. It is
//! not part of the library.
//!
//! ```text
//! cargo build --release --locked --example scale_gate
//! scale_gate gate --data BASE.bin --queries Q.bin [--truth GT] --metric dot|l2|cosine --n N --memory-budget-gb G \
//!     --only-run 1 --dir EMPTY_DIR --host-label NAME --repo REPO_ROOT [--gates FILE] [--threads T] [--merge-fan F]
//! ```
//!
//! `gate` runs on the library's defaults, with only the memory budget and the thread count given as a host gives them: every other option of
//! the Java `study` mode (`--set`, `-D`) is refused (`--merge-fan F`, for the study of #704, sets only the group size of the merge; 0 is the default), and `gen` and `study` are not ported. The gates file is `results/321/gates.properties`
//! under `--repo`, as in Java. `--data` and `--queries` are `.fbin` files of big-ann-benchmarks (uint32 rows, uint32 dimension, float32 values,
//! also a downloaded prefix, read up to its last whole row), several separated by commas, `part@r` skipping the first `r` rows; they are read
//! with direct I/O where the file system allows it. The multi-vector file of Caselaw and the prepared sets (`RealData`) are not read.
//!
//! The result is `result.txt` (tagged lines of `key=value` pairs) and `gates.tsv` (`run gate check value op bar status`) in `--dir`, with
//! the same check names, bars, gate names, and summary lines as the Java program. Where Java measures the heap, this program measures the
//! resident set of the process: the check `memory peakAnonGiB` is the peak of `RssAnon` plus `VmSwap` (sampled every 100 ms, like Java) and
//! `MEM` lines say `kind=rss`; there is no JVM heap, so `heapUsedGiB`, `heapCommittedGiB` and `gcCount` are absent or 0, and `MEM-PEAK` gives
//! `VmHWM` beside it. At the end of the load and at every change of phase (never inside a timed window) an `ALLOC` line gives what the allocator
//! says (glibc only): the bytes in use, and the freed bytes that it keeps, which are in `RssAnon` too (issue #703). Exit code 0: every gate passed; 1: a check failed or was not measured; 2: a wrong option.

// Unix only (direct I/O, signals), and not under loom or shuttle, which replace the primitives of the library and remove the merge worker.
#[cfg(all(unix, not(any(loom, shuttle))))]
#[cfg_attr(test, allow(dead_code))]
fn main() -> std::process::ExitCode {
    gate::main()
}

#[cfg(not(all(unix, not(any(loom, shuttle)))))]
fn main() {}

#[cfg(all(unix, not(any(loom, shuttle))))]
mod gate {
    use std::cell::RefCell;
    use std::collections::{BTreeMap, HashMap};
    use std::fs::{self, File};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::{FileExt, MetadataExt};
    use std::os::unix::process::ExitStatusExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitCode, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use sha2::{Digest, Sha256};
    use tiervec::{
        BuildKind, Config, Health, Hit, HostEnv, Metric, Permit, Scratch, SearchParams, Stats,
        TieredIndex,
    };

    type Res<T> = Result<T, String>;
    type Timers = Arc<(Mutex<Vec<(Instant, tiervec::Task)>>, Condvar)>;

    fn e<T: std::fmt::Display>(x: T) -> String {
        x.to_string()
    }

    const POSTED: &str = "results/321/gates.properties";
    const GATES: [&str; 8] = [
        "ingest", "memory", "recall", "filtered", "latency", "writes", "restart", "crash",
    ];
    const GATE_KEYS: [&str; 34] = [
        "runs",
        "k",
        "queries",
        "recall.min",
        "filtered.shares",
        "filtered.recallMin",
        "filtered.p99MaxMs",
        "latency.passes",
        "latency.p50MaxMs",
        "latency.p99MaxMs",
        "churn.replaceShare",
        "churn.deleteShare",
        "writes.seconds",
        "writes.idleSeconds",
        "writes.addsPerSecond",
        "writes.deletesPerSecond",
        "writes.searchesPerSecond",
        "writes.p99MaxRatio",
        "writes.addMaxMs",
        "writes.minPaceShare",
        "ingest.maxHours",
        "ingest.abortHours",
        "memory.peakAnonMaxGiB",
        "memory.heldRows",
        "memory.heldMaxFactor",
        "memory.maxInputCachedShare",
        "restart.maxSeconds",
        "restart.maxResidentShare",
        "crash.minKills",
        "crash.minPerPhase",
        "crash.maxAttempts",
        "crash.batchRows",
        "crash.changeRows",
        "crash.phaseWaitSeconds",
    ];
    const HELD: &str = "memory.heldGB.";
    const SEED: u64 = 42;
    const FILTER_SEED: u64 = SEED ^ 0x7A11E5;
    /// ids per exact search of the check of the whole index
    const SCAN: usize = 1 << 16;
    const PHASES: [&str; 3] = ["seal", "merge", "checkpoint"];
    const OPTIONS: [&str; 17] = [
        "data",
        "queries",
        "truth",
        "n",
        "metric",
        "dir",
        "memory-budget-gb",
        "threads",
        "gates",
        "repo",
        "host-label",
        "mode",
        "run-dir",
        "attempt",
        "only-run",
        "in-flight",
        "merge-fan",
    ];

    // ------------------------------------------------------------------------------------------------ output

    static PHASE: Mutex<String> = Mutex::new(String::new());

    fn phase() -> String {
        PHASE.lock().unwrap().clone()
    }

    /// a line that the starting process can read as soon as this returns: a kill takes what is still in the buffer of the stream
    fn say(line: impl AsRef<str>) {
        let line = line.as_ref();
        if let Some(p) = line.strip_prefix("PHASE ") {
            *PHASE.lock().unwrap() = p.to_string();
        }
        {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
        }
        if line.starts_with("PHASE ") || line.starts_with("LOADED ") {
            alloc_line();
        }
    }

    /// what the allocator holds beside `RssAnon`: freed memory that it keeps is not a leak (issue #703). It walks the free lists of the allocator,
    /// so it is called between the timed windows only.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    fn alloc_line() {
        let g = 1073741824.0;
        // SAFETY: mallinfo2 has no precondition; it locks each arena while it reads it
        let m = unsafe { libc::mallinfo2() };
        say(format!(
            "ALLOC kind=glibc phase={} inUseGiB={:.2} keptFreeGiB={:.2} rssAnonGiB={:.2}",
            phase(),
            (m.uordblks + m.hblkhd) as f64 / g,
            m.fordblks as f64 / g,
            status_kb("RssAnon") as f64 / 1048576.0
        ));
    }

    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    fn alloc_line() {}

    fn num(v: f64) -> String {
        if v.is_nan() {
            "NaN".into()
        } else if v == v.round() && v.abs() < 1e15 {
            format!("{}", v as i64)
        } else {
            format!("{v:.6}")
        }
    }

    /// one check of one gate: it passes when the value is at most (`<=`) or at least (`>=`) the bar; NaN never passes
    fn gate(g: &str, check: &str, value: f64, op: &str, bar: f64) {
        let ok = if op == "<=" {
            value <= bar
        } else {
            value >= bar
        };
        say(format!(
            "GATE gate={g} check={check} value={} op={op} bar={} status={}",
            num(value),
            num(bar),
            if ok { "PASS" } else { "FAIL" }
        ));
    }

    fn not_measured(g: &str, check: &str) {
        say(format!(
            "GATE gate={g} check={check} value=NaN op=none bar=NaN status=NOT_MEASURED"
        ));
    }

    fn pairs<K: std::fmt::Display, V: std::fmt::Display>(
        m: impl IntoIterator<Item = (K, V)>,
    ) -> String {
        m.into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn utc_of(t: SystemTime) -> String {
        let ms = t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64;
        let secs = ms.div_euclid(1000);
        let days = secs.div_euclid(86400);
        let sod = secs.rem_euclid(86400);
        // civil date from days since 1970-01-01 (H. Hinnant)
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        format!(
            "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
            sod / 3600,
            sod % 3600 / 60,
            sod % 60,
            ms.rem_euclid(1000)
        )
    }

    /// the UTC wall time of an `Instant` of this process
    fn utc(i: Instant) -> String {
        let ago = Instant::now().saturating_duration_since(i);
        utc_of(SystemTime::now() - ago)
    }

    fn park_until(deadline: Instant) {
        loop {
            let now = Instant::now();
            if now >= deadline {
                return;
            }
            std::thread::sleep(deadline - now);
        }
    }

    // ------------------------------------------------------------------------------------------------ /proc, files, and the host

    fn read_lines(p: &str) -> Vec<String> {
        fs::read_to_string(p)
            .map(|s| s.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// a field of /proc/self/status in kB, or -1
    fn status_kb(key: &str) -> i64 {
        for l in read_lines("/proc/self/status") {
            if let Some(rest) = l.strip_prefix(key).and_then(|r| r.strip_prefix(':')) {
                return rest
                    .trim()
                    .trim_end_matches("kB")
                    .trim()
                    .parse()
                    .unwrap_or(-1);
            }
        }
        -1
    }

    /// the bytes that this process has had fetched from storage (/proc/self/io), or -1
    fn storage_bytes_read() -> i64 {
        for l in read_lines("/proc/self/io") {
            if let Some(v) = l.strip_prefix("read_bytes:") {
                return v.trim().parse().unwrap_or(-1);
            }
        }
        -1
    }

    /// the major page faults of this process (/proc/self/stat), or -1
    fn major_faults() -> i64 {
        let stat = read_lines("/proc/self/stat")
            .into_iter()
            .next()
            .unwrap_or_default();
        stat.rfind(')')
            .and_then(|i| stat[i + 2..].split(' ').nth(9).and_then(|v| v.parse().ok()))
            .unwrap_or(-1)
    }

    /// the memory limit of the control group of this process (cgroup v2), "unknown" without one
    fn cgroup_memory_max() -> String {
        for l in read_lines("/proc/self/cgroup") {
            if let Some(p) = l.strip_prefix("0::") {
                return read_lines(&format!("/sys/fs/cgroup{p}/memory.max"))
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| "unknown".into());
            }
        }
        "unknown".into()
    }

    fn sh(cmd: &str, args: &[&str]) -> Option<String> {
        let o = Command::new(cmd).args(args).output().ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
    }

    fn files_in(dir: &Path) -> Res<Vec<PathBuf>> {
        let mut v = Vec::new();
        for x in fs::read_dir(dir).map_err(e)? {
            let p = x.map_err(e)?.path();
            if p.is_file() {
                v.push(p);
            }
        }
        v.sort();
        Ok(v)
    }

    /// asks the kernel to drop the cached pages of whole files: sync first (a dirty page stays), then GNU dd with nocache and no block
    fn evict(files: &[PathBuf]) {
        for f in files {
            let s = f.to_string_lossy();
            sh("sync", &[&s]);
            sh(
                "dd",
                &[
                    &format!("if={s}"),
                    "iflag=nocache",
                    "count=0",
                    "status=none",
                ],
            );
        }
    }

    /// {bytes of the files, bytes of them in the page cache as fincore (util-linux) says, or -1 when it cannot say}
    fn residency(files: &[PathBuf]) -> Res<(u64, i64)> {
        let (mut bytes, mut resident) = (0u64, 0i64);
        for f in files {
            // a segment file that a merge replaced is removed when the last view of it is dropped, which can be after the directory was listed
            // (10M x 768 run d768-10m-bd-r1: the search phase failed with a bare ENOENT): a file that is gone is no vector file any more
            match fs::metadata(f) {
                Ok(m) => bytes += m.len(),
                Err(x) if x.kind() == std::io::ErrorKind::NotFound => continue,
                Err(x) => return Err(format!("{}: {x}", f.display())),
            }
            match sh(
                "fincore",
                &[
                    "--bytes",
                    "--noheadings",
                    "--output",
                    "RES",
                    &f.to_string_lossy(),
                ],
            ) {
                Some(r) if resident >= 0 => resident += r.trim().parse::<i64>().unwrap_or(-1),
                _ => resident = -1,
            }
        }
        Ok((bytes, resident))
    }

    fn share(r: (u64, i64)) -> String {
        if r.0 == 0 || r.1 < 0 {
            "unknown".into()
        } else {
            format!("{:.4}", r.1 as f64 / r.0 as f64)
        }
    }

    /// the peak of the anonymous resident memory and swap of this process, sampled every 100 ms; -1 where /proc does not say. This is the RSS of
    /// the process (no JVM heap exists here): the label `kind=rss` is on every line that carries it.
    struct Mem {
        peak_kb: Arc<AtomicI64>,
    }

    impl Mem {
        fn new() -> Mem {
            let peak = Arc::new(AtomicI64::new(-1));
            let p = Arc::clone(&peak);
            std::thread::spawn(move || {
                let mut last_line = Instant::now();
                loop {
                    sample(&p);
                    std::thread::sleep(Duration::from_millis(100));
                    if last_line.elapsed() >= Duration::from_secs(60) {
                        last_line = Instant::now();
                        say(Mem::line());
                    }
                }
            });
            Mem { peak_kb: peak }
        }

        fn line() -> String {
            let g = 1048576.0;
            format!(
                "MEM kind=rss phase={} rssAnonGiB={:.2} swapGiB={:.2} vmRssGiB={:.2} vmHwmGiB={:.2}",
                phase(),
                status_kb("RssAnon") as f64 / g,
                status_kb("VmSwap").max(0) as f64 / g,
                status_kb("VmRSS") as f64 / g,
                status_kb("VmHWM") as f64 / g
            )
        }

        fn gate(&self, check: &str, max_gib: f64) {
            sample(&self.peak_kb);
            let p = self.peak_kb.load(Ordering::Acquire);
            say(format!(
                "MEM-PEAK kind=rss peakRssAnonPlusSwapGiB={:.3} vmHwmGiB={:.3} (resident set of the process; no heap in this build)",
                p as f64 / 1048576.0,
                status_kb("VmHWM") as f64 / 1048576.0
            ));
            if p < 0 {
                not_measured("memory", check);
            } else {
                gate("memory", check, p as f64 / 1048576.0, "<=", max_gib);
            }
        }
    }

    fn sample(peak: &AtomicI64) {
        let anon = status_kb("RssAnon");
        if anon >= 0 {
            peak.fetch_max(anon + status_kb("VmSwap").max(0), Ordering::AcqRel);
        }
    }

    /// the host of the tier: a fixed pool of threads, a timer, a memory budget, and every build permitted except while it holds builds back
    struct Host {
        budget: u64,
        threads: usize,
        /// true while the answers before and after a restart are taken: a seal or a merge between two of them would change them
        hold: AtomicBool,
        tx: Mutex<Sender<tiervec::Task>>,
        timer: Timers,
    }

    impl Host {
        fn new(budget: u64, threads: usize) -> Arc<Host> {
            let (tx, rx) = channel::<tiervec::Task>();
            let rx: Arc<Mutex<Receiver<tiervec::Task>>> = Arc::new(Mutex::new(rx));
            for _ in 0..threads {
                let rx = Arc::clone(&rx);
                std::thread::Builder::new()
                    .name("gate-host".into())
                    .spawn(move || {
                        loop {
                            let task = rx.lock().unwrap().recv();
                            match task {
                                Ok(t) => t(),
                                Err(_) => return,
                            }
                        }
                    })
                    .expect("thread");
            }
            let timer: Timers = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
            let tm = Arc::clone(&timer);
            std::thread::Builder::new()
                .name("gate-timer".into())
                .spawn(move || {
                    let (lock, cv) = &*tm;
                    let mut q = lock.lock().unwrap();
                    loop {
                        let now = Instant::now();
                        if let Some(i) = q.iter().position(|(at, _)| *at <= now) {
                            let (_, task) = q.swap_remove(i);
                            drop(q);
                            task();
                            q = lock.lock().unwrap();
                            continue;
                        }
                        let next = q.iter().map(|(at, _)| *at).min();
                        q = match next {
                            Some(at) => cv.wait_timeout(q, at - now).unwrap().0,
                            None => cv.wait(q).unwrap(),
                        };
                    }
                })
                .expect("thread");
            Arc::new(Host {
                budget,
                threads,
                hold: AtomicBool::new(false),
                tx: Mutex::new(tx),
                timer,
            })
        }
    }

    impl HostEnv for Host {
        fn spawn(&self, task: tiervec::Task) {
            let _ = self.tx.lock().unwrap().send(task);
        }

        fn acquire_build(&self, _kind: BuildKind, _estimated_peak_bytes: u64) -> Option<Permit> {
            if self.hold.load(Ordering::Acquire) {
                None
            } else {
                Some(Permit::granted())
            }
        }

        fn memory_budget_bytes(&self) -> u64 {
            self.budget
        }

        fn schedule(&self, task: tiervec::Task, delay: Duration) -> bool {
            let (lock, cv) = &*self.timer;
            lock.lock().unwrap().push((Instant::now() + delay, task));
            cv.notify_all();
            true
        }
    }

    // ------------------------------------------------------------------------------------------------ random numbers, scores, exact answers

    /// `java.util.SplittableRandom`, so that the churn order and the writer's choices are those of the Java program
    struct Splittable(u64);

    impl Splittable {
        const GAMMA: u64 = 0x9e37_79b9_7f4a_7c15;

        fn next_seed(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(Self::GAMMA);
            self.0
        }

        fn mix64(mut z: u64) -> u64 {
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn mix32(mut z: u64) -> u32 {
            z = (z ^ (z >> 33)).wrapping_mul(0x62a9_d9ed_7997_05f5);
            (((z ^ (z >> 28)).wrapping_mul(0xcb24_d0a5_c88c_35b3)) >> 32) as u32
        }

        fn next_int_bound(&mut self, bound: i32) -> i32 {
            let m = bound - 1;
            let mut r = Self::mix32(self.next_seed()) as i32;
            if bound & m == 0 {
                r &= m;
            } else {
                let mut u = ((r as u32) >> 1) as i32;
                loop {
                    r = u % bound;
                    if u.wrapping_add(m).wrapping_sub(r) >= 0 {
                        break;
                    }
                    u = (Self::mix32(self.next_seed()) >> 1) as i32;
                }
            }
            r
        }

        fn next_long_bound(&mut self, bound: i64) -> i64 {
            let m = bound - 1;
            let mut r = Self::mix64(self.next_seed()) as i64;
            if bound & m == 0 {
                r &= m;
            } else {
                let mut u = ((r as u64) >> 1) as i64;
                loop {
                    r = u % bound;
                    if u.wrapping_add(m).wrapping_sub(r) >= 0 {
                        break;
                    }
                    u = (Self::mix64(self.next_seed()) >> 1) as i64;
                }
            }
            r
        }
    }

    fn mix(z: u64) -> u64 {
        let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// a number in [0, 1) that depends on the id and the seed only
    fn unit(id: i64, seed: u64) -> f64 {
        (mix((id as u64) ^ seed.wrapping_mul(0x2545_F491_4F6C_DD1D)) >> 11) as f64
            * (1.0 / (1u64 << 53) as f64)
    }

    fn dot(a: &[f32], b: &[f32]) -> f32 {
        let (mut s0, mut s1, mut s2, mut s3) = (0f32, 0f32, 0f32, 0f32);
        let mut i = 0;
        while i + 4 <= a.len() {
            s0 += a[i] * b[i];
            s1 += a[i + 1] * b[i + 1];
            s2 += a[i + 2] * b[i + 2];
            s3 += a[i + 3] * b[i + 3];
            i += 4;
        }
        while i < a.len() {
            s0 += a[i] * b[i];
            i += 1;
        }
        s0 + s1 + (s2 + s3)
    }

    /// the score of the metric with the harness's own scalar code, higher is better: the dot product, or minus the squared distance
    fn score(metric: Metric, a: &[f32], b: &[f32]) -> f32 {
        if metric != Metric::L2 {
            return dot(a, b);
        }
        let (mut s0, mut s1, mut s2, mut s3) = (0f32, 0f32, 0f32, 0f32);
        let mut i = 0;
        while i + 4 <= a.len() {
            let (d0, d1, d2, d3) = (
                a[i] - b[i],
                a[i + 1] - b[i + 1],
                a[i + 2] - b[i + 2],
                a[i + 3] - b[i + 3],
            );
            s0 += d0 * d0;
            s1 += d1 * d1;
            s2 += d2 * d2;
            s3 += d3 * d3;
            i += 4;
        }
        while i < a.len() {
            let d = a[i] - b[i];
            s0 += d * d;
            i += 1;
        }
        -(s0 + s1 + (s2 + s3))
    }

    struct Top {
        s: Vec<f32>,
        id: Vec<i64>,
        k: usize,
        n: usize,
    }

    impl Top {
        fn new(k: usize) -> Top {
            Top {
                s: vec![0.0; k],
                id: vec![0; k],
                k,
                n: 0,
            }
        }

        fn offer(&mut self, score: f32, i: i64) {
            if self.n == self.k {
                if score <= self.s[self.k - 1] {
                    return;
                }
                self.n -= 1;
            }
            let mut p = self.n;
            while p > 0 && self.s[p - 1] < score {
                self.s[p] = self.s[p - 1];
                self.id[p] = self.id[p - 1];
                p -= 1;
            }
            self.s[p] = score;
            self.id[p] = i;
            self.n += 1;
        }
    }

    struct ExactArgs<'a> {
        metric: Metric,
        dim: usize,
        ids: Option<&'a [i64]>,
        count: usize,
        qs: &'a [Vec<f32>],
        k: usize,
        shares: &'a [f64],
        threads: usize,
    }

    /// Exact top-k of every query over `count` rows by the score of the metric. Group 0 is unfiltered, group g the ids with unit(id) below
    /// shares[g - 1]. The id of row i is ids[i], or i. Result: [group][query] ids, best first.
    fn exact(row: &(dyn Fn(usize, &mut [f32]) + Sync), a: &ExactArgs) -> Vec<Vec<Vec<i64>>> {
        let (nq, groups, tn) = (a.qs.len(), 1 + a.shares.len(), a.threads.max(1));
        assert!(a.shares.len() <= 30);
        let parts: Vec<Vec<Vec<Top>>> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..tn)
                .map(|t| {
                    let (lo, hi) = (a.count * t / tn, a.count * (t + 1) / tn);
                    sc.spawn(move || {
                        let mut top: Vec<Vec<Top>> = (0..groups)
                            .map(|_| (0..nq).map(|_| Top::new(a.k)).collect())
                            .collect();
                        let block = 64;
                        let mut mask = vec![0u32; block];
                        let mut vecs = vec![vec![0f32; a.dim]; block];
                        let mut b = lo;
                        while b < hi {
                            let end = (b + block).min(hi);
                            for i in b..end {
                                let id = a.ids.map_or(i as i64, |x| x[i]);
                                let mut mk = 0;
                                for (g, s) in a.shares.iter().enumerate() {
                                    if unit(id, FILTER_SEED) < *s {
                                        mk |= 1 << g;
                                    }
                                }
                                mask[i - b] = mk;
                                row(i, &mut vecs[i - b]);
                            }
                            for (q, qv) in a.qs.iter().enumerate() {
                                for i in b..end {
                                    let sc = score(a.metric, qv, &vecs[i - b]);
                                    let id = a.ids.map_or(i as i64, |x| x[i]);
                                    top[0][q].offer(sc, id);
                                    let mut mk = mask[i - b];
                                    while mk != 0 {
                                        let g = mk.trailing_zeros() as usize;
                                        mk &= mk - 1;
                                        top[1 + g][q].offer(sc, id);
                                    }
                                }
                            }
                            b = end;
                        }
                        top
                    })
                })
                .collect();
            hs.into_iter()
                .map(|h| h.join().expect("exact scan thread"))
                .collect()
        });
        (0..groups)
            .map(|g| {
                (0..nq)
                    .map(|q| {
                        let mut all = Top::new(a.k);
                        for p in &parts {
                            let p = &p[g][q];
                            for j in 0..p.n {
                                all.offer(p.s[j], p.id[j]);
                            }
                        }
                        all.id[..all.n].to_vec()
                    })
                    .collect()
            })
            .collect()
    }

    fn pct(sorted: &[u64], p: f64) -> u64 {
        if sorted.is_empty() {
            0
        } else {
            sorted[((p * sorted.len() as f64).floor() as usize).min(sorted.len() - 1)]
        }
    }

    fn overlap(a: &[i64], b: &[i64]) -> f64 {
        if b.is_empty() {
            return 1.0;
        }
        b.iter().filter(|x| a.contains(x)).count() as f64 / b.len() as f64
    }

    /// null when the answer is well formed: at most k hits, scores not increasing, no id twice
    fn malformed(h: &[Hit], k: usize) -> bool {
        if h.len() > k {
            return true;
        }
        for j in 0..h.len() {
            if j > 0 && h[j].score > h[j - 1].score {
                return true;
            }
            if h[..j].iter().any(|x| x.id == h[j].id) {
                return true;
            }
        }
        false
    }

    // ------------------------------------------------------------------------------------------------ the input rows

    static NEXT_INPUT: AtomicU64 = AtomicU64::new(1);

    struct Part {
        file: File,
        offset: u64,
        first: usize,
    }

    /// one aligned piece of a file in a buffer of the reading thread
    struct Window {
        buf: Vec<u8>,
        off: usize,
        cap: usize,
        part: Option<usize>,
        from: u64,
        to: u64,
    }

    impl Window {
        fn new(bytes: usize, align: usize) -> Window {
            let buf = vec![0u8; bytes + align];
            let off = buf.as_ptr().align_offset(align);
            Window {
                buf,
                off,
                cap: bytes,
                part: None,
                from: 0,
                to: 0,
            }
        }

        fn holds(&self, p: usize, at: u64, len: usize) -> bool {
            self.part == Some(p) && at >= self.from && at + len as u64 <= self.to
        }

        fn read(
            &mut self,
            pi: usize,
            f: &File,
            at: u64,
            len: usize,
            at_least: usize,
            align: usize,
        ) -> Res<()> {
            let start = at / align as u64 * align as u64;
            let want =
                self.cap.min(at_least.max(
                    ((at + len as u64 - start).div_ceil(align as u64) * align as u64) as usize,
                ));
            self.part = None;
            let mut got = 0usize;
            while start + (got as u64) < at + len as u64 {
                let n = f
                    .read_at(
                        &mut self.buf[self.off + got..self.off + want],
                        start + got as u64,
                    )
                    .map_err(e)?;
                if n == 0 {
                    return Err(format!(
                        "a vector file ends early at byte {}",
                        start + got as u64
                    ));
                }
                got += n;
            }
            self.part = Some(pi);
            self.from = start;
            self.to = start + got as u64;
            Ok(())
        }

        fn slice(&self, at: u64, len: usize) -> &[u8] {
            let s = self.off + (at - self.from) as usize;
            &self.buf[s..s + len]
        }
    }

    /// a large window for rows that are read in order, and a small one, so that a row out of order does not throw the large one away
    struct Reader {
        stream: Window,
        single: Window,
        large: usize,
        next_single: i64,
    }

    thread_local! {
        static READERS: RefCell<HashMap<u64, Reader>> = RefCell::new(HashMap::new());
    }

    /// The input rows of the gates, read from their files with direct I/O, so that millions of vectors take no memory and no page cache
    /// beside the index that is measured. Where a file system has no direct I/O the files are read through the page cache, and the caller
    /// measures what stayed in it. `get` may be called from any thread.
    struct Input {
        id: u64,
        dim: usize,
        rows: usize,
        files: Vec<PathBuf>,
        direct: bool,
        parts: Vec<Part>,
        align: usize,
    }

    impl Input {
        fn open(spec: &str) -> Res<Input> {
            let (mut total, mut d, mut all) = (0usize, 0usize, true);
            let mut inp = Input {
                id: NEXT_INPUT.fetch_add(1, Ordering::Relaxed),
                dim: 0,
                rows: 0,
                files: Vec::new(),
                direct: false,
                parts: Vec::new(),
                align: 4096,
            };
            for item in spec.split(',') {
                let (path, skip) = match item.rfind('@') {
                    Some(at) => (&item[..at], item[at + 1..].parse::<u64>().map_err(e)?),
                    None => (item, 0),
                };
                let path = PathBuf::from(path);
                let (dim, rows) = layout(&path)?;
                if d != 0 && dim != d {
                    return Err(format!(
                        "{} has dimension {dim}, the parts before it {d}",
                        path.display()
                    ));
                }
                d = dim;
                let take = rows.saturating_sub(skip);
                if take < 1 {
                    return Err(format!("{item}: {} holds {rows} rows", path.display()));
                }
                inp.align = inp.align.max(
                    fs::metadata(&path)
                        .map_err(|x| format!("{}: {x}", path.display()))?
                        .blksize() as usize,
                );
                let file = match open_direct(&path, inp.align) {
                    Some(f) => f,
                    None => {
                        all = false;
                        File::open(&path).map_err(|x| format!("{}: {x}", path.display()))?
                    }
                };
                inp.parts.push(Part {
                    file,
                    offset: 8 + skip * dim as u64 * 4,
                    first: total,
                });
                inp.files.push(path);
                total += take as usize;
            }
            inp.dim = d;
            inp.rows = total;
            inp.direct = all;
            Ok(inp)
        }

        /// copies row `row` into `into` (length `dim`)
        fn get(&self, row: usize, into: &mut [f32]) {
            assert!(row < self.rows, "row {row} of {}", self.rows);
            let mut p = self.parts.len() - 1;
            while self.parts[p].first > row {
                p -= 1;
            }
            let part = &self.parts[p];
            let len = self.dim * 4;
            let at = part.offset + (row - part.first) as u64 * len as u64;
            READERS.with(|r| {
                let mut r = r.borrow_mut();
                let rd = r.entry(self.id).or_insert_with(|| {
                    let large = (4usize << 20).max((len / self.align + 2) * self.align);
                    Reader {
                        stream: Window::new(large, self.align),
                        single: Window::new((len / self.align + 2) * self.align, self.align),
                        large,
                        next_single: -1,
                    }
                });
                let w = if rd.stream.holds(p, at, len) {
                    &rd.stream
                } else {
                    // forward from the large window, or the second row in a row of a new place: read ahead there
                    let forward = rd.stream.part.is_none()
                        || (rd.stream.part == Some(p)
                            && at >= rd.stream.from
                            && at < rd.stream.to + rd.large as u64)
                        || at as i64 == rd.next_single;
                    if forward {
                        let large = rd.large;
                        rd.stream
                            .read(p, &part.file, at, len, large, self.align)
                            .expect("read the input");
                        &rd.stream
                    } else {
                        if !rd.single.holds(p, at, len) {
                            rd.single
                                .read(p, &part.file, at, len, 0, self.align)
                                .expect("read the input");
                        }
                        rd.next_single = (at + len as u64) as i64;
                        &rd.single
                    }
                };
                for (x, c) in into.iter_mut().zip(w.slice(at, len).as_chunks::<4>().0) {
                    *x = f32::from_le_bytes(*c);
                }
            });
        }
    }

    /// a file that bypasses the page cache, or None where the platform has no O_DIRECT (macOS: the gate runs on Linux)
    #[cfg(not(target_os = "linux"))]
    fn open_direct(_path: &Path, _align: usize) -> Option<File> {
        None
    }

    /// a file that bypasses the page cache, or None where the file system refuses it
    #[cfg(target_os = "linux")]
    fn open_direct(path: &Path, align: usize) -> Option<File> {
        use std::os::unix::fs::OpenOptionsExt;
        let f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECT)
            .open(path)
            .ok()?;
        let mut buf = vec![0u8; 2 * align];
        let off = buf.as_ptr().align_offset(align);
        f.read_at(&mut buf[off..off + align], 0).ok()?;
        Some(f)
    }

    /// (dimension, whole rows) of a `.fbin` file: a prefix is read up to its last whole row
    fn layout(path: &Path) -> Res<(usize, u64)> {
        let mut head = [0u8; 8];
        File::open(path)
            .map_err(|x| format!("{}: {x}", path.display()))?
            .read_exact_at(&mut head, 0)
            .map_err(|x| format!("{}: {x}", path.display()))?;
        let a = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as u64;
        let dim = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
        let size = fs::metadata(path)
            .map_err(|x| format!("{}: {x}", path.display()))?
            .len();
        if a < 1 || !(1..=1 << 16).contains(&dim) {
            return Err(format!(
                "{}: not a vector file (header: {a}, {dim})",
                path.display()
            ));
        }
        Ok((dim as usize, a.min((size - 8) / (dim * 4))))
    }

    /// The published exact answers of a big-ann-benchmarks ground truth file: uint32 queries, uint32 k, then queries x k uint32 ids, best first,
    /// then (optionally) as many float32 scores, which are not read. Every id must be below `rows`.
    fn read_truth(file: &Path, nq: usize, k: usize, rows: usize) -> Res<Vec<Vec<i64>>> {
        let f = File::open(file).map_err(|x| format!("{}: {x}", file.display()))?;
        let size = fs::metadata(file)
            .map_err(|x| format!("{}: {x}", file.display()))?
            .len();
        let mut h = [0u8; 8];
        f.read_exact_at(&mut h, 0)
            .map_err(|_| format!("{} has no header", file.display()))?;
        let have = u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as u64;
        let width = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as u64;
        let ids = have * width * 4;
        if nq as u64 > have || k as u64 > width || (size != 8 + ids && size != 8 + 2 * ids) {
            return Err(format!(
                "{}: {have} queries x {width} answers in {size} bytes, the run needs {nq} x {k}",
                file.display()
            ));
        }
        let mut t = vec![vec![0i64; k]; nq];
        let mut row = vec![0u8; k * 4];
        for (q, tq) in t.iter_mut().enumerate() {
            f.read_exact_at(&mut row, 8 + q as u64 * width * 4)
                .map_err(e)?;
            for (j, c) in row.as_chunks::<4>().0.iter().enumerate() {
                tq[j] = u32::from_le_bytes(*c) as i64;
                if tq[j] >= rows as i64 {
                    return Err(format!(
                        "{}: query {q} has the id {}, the run loads {rows} rows",
                        file.display(),
                        tq[j]
                    ));
                }
            }
        }
        Ok(t)
    }

    // ------------------------------------------------------------------------------------------------ the state, the options, and the data

    /// which row of the data file each id holds, -1 for an id that is not live: what the index must serve
    #[derive(Clone)]
    struct State {
        row: Vec<i32>,
        ids: usize,
    }

    impl State {
        fn new(capacity: usize) -> State {
            State {
                row: vec![-1; capacity],
                ids: 0,
            }
        }

        fn put(&mut self, id: usize, r: i32) {
            if id >= self.row.len() {
                let n = (id + 1).max(self.row.len() + self.row.len() / 2);
                self.row.resize(n, -1);
            }
            self.row[id] = r;
            self.ids = self.ids.max(id + 1);
        }

        fn row_of(&self, id: i64) -> i32 {
            if id >= 0 && (id as usize) < self.ids {
                self.row[id as usize]
            } else {
                -1
            }
        }

        fn live_ids(&self) -> Vec<i64> {
            (0..self.ids)
                .filter(|&i| self.row[i] >= 0)
                .map(|i| i as i64)
                .collect()
        }

        fn save(&self, file: &Path) -> Res<()> {
            let mut b = Vec::with_capacity(4 + 4 * self.ids);
            b.extend_from_slice(&(self.ids as i32).to_le_bytes());
            for r in &self.row[..self.ids] {
                b.extend_from_slice(&r.to_le_bytes());
            }
            let tmp = file.with_extension("bin.tmp");
            fs::write(&tmp, b).map_err(e)?;
            fs::rename(&tmp, file).map_err(e)
        }

        fn load(file: &Path) -> Res<State> {
            let b = fs::read(file).map_err(e)?;
            let ids = i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
            let mut s = State::new(ids.max(1));
            for i in 0..ids {
                let c = &b[4 + 4 * i..8 + 4 * i];
                s.row[i] = i32::from_le_bytes([c[0], c[1], c[2], c[3]]);
            }
            s.ids = ids;
            Ok(s)
        }
    }

    struct Cell {
        recall: f64,
        wrong: usize,
        lat: Vec<u64>,
    }

    struct Paced {
        lat: Vec<u64>,
        bad: usize,
        seconds: f64,
        start: Instant,
    }

    impl Paced {
        fn describe(&self) -> String {
            format!(
                "searches={} seconds={:.1} p50Ms={:.3} p99Ms={:.3} maxMs={:.3}",
                self.lat.len(),
                self.seconds,
                pct(&self.lat, 0.5) as f64 / 1e6,
                pct(&self.lat, 0.99) as f64 / 1e6,
                pct(&self.lat, 1.0) as f64 / 1e6
            )
        }
    }

    fn read_props(path: &Path) -> Res<BTreeMap<String, String>> {
        let mut m = BTreeMap::new();
        for l in fs::read_to_string(path)
            .map_err(|x| format!("{}: {x}", path.display()))?
            .lines()
        {
            let l = l.trim();
            if l.is_empty() || l.starts_with('#') || l.starts_with('!') {
                continue;
            }
            let at = l
                .find(['=', ':'])
                .ok_or_else(|| format!("{}: no = in '{l}'", path.display()))?;
            m.insert(l[..at].trim().to_string(), l[at + 1..].trim().to_string());
        }
        Ok(m)
    }

    struct Setup {
        o: HashMap<String, String>,
        gates: BTreeMap<String, String>,
        gates_file: PathBuf,
        base: Input,
        qs: Vec<Vec<f32>>,
        warm: Vec<Vec<f32>>,
        published: Option<Vec<Vec<i64>>>,
        metric: Metric,
        n: usize,
        dim: usize,
        k: usize,
        threads: usize,
        replaced: usize,
        deleted: usize,
        write_adds: usize,
        write_deletes: usize,
        budget: u64,
        config: Config,
    }

    impl Setup {
        fn new(o: HashMap<String, String>) -> Res<Setup> {
            let gb: f64 = o["memory-budget-gb"].parse().map_err(e)?;
            if gb.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                return Err(
                    "gate needs --memory-budget-gb, the budget that the host gives the library"
                        .into(),
                );
            }
            let budget = (gb * (1u64 << 30) as f64) as u64;
            let gates_file = PathBuf::from(if o["gates"].is_empty() {
                format!("{}/{POSTED}", o["repo"])
            } else {
                o["gates"].clone()
            });
            let gates = read_props(&gates_file)?;
            let named: std::collections::BTreeSet<&str> = gates
                .keys()
                .filter(|k| !k.starts_with(HELD))
                .map(String::as_str)
                .collect();
            if named != GATE_KEYS.iter().copied().collect() {
                return Err(format!(
                    "{} must hold the keys {GATE_KEYS:?} and {HELD}<dim>, and no other; it holds {:?}",
                    gates_file.display(),
                    gates.keys().collect::<Vec<_>>()
                ));
            }
            let mut s = Setup {
                o,
                gates,
                gates_file,
                base: Input {
                    id: 0,
                    dim: 0,
                    rows: 0,
                    files: vec![],
                    direct: false,
                    parts: vec![],
                    align: 4096,
                },
                qs: vec![],
                warm: vec![],
                published: None,
                metric: Metric::Dot,
                n: 0,
                dim: 0,
                k: 0,
                threads: 0,
                replaced: 0,
                deleted: 0,
                write_adds: 0,
                write_deletes: 0,
                budget,
                config: Config::defaults(),
            };
            for key in s.gates.keys().cloned().collect::<Vec<_>>() {
                if key != "filtered.shares" {
                    s.g(&key)?;
                }
            }
            s.shares()?;
            if s.o["data"].is_empty() {
                return Err("--data is required".into());
            }
            s.n = s.o["n"].parse().map_err(e)?;
            s.k = s.g("k")? as usize;
            s.metric = match s.o["metric"].as_str() {
                "" | "dot" => Metric::Dot,
                "cosine" => Metric::Cosine,
                "l2" => Metric::L2,
                _ => return Err("--metric is dot, cosine, or l2".into()),
            };
            s.base = Input::open(&s.o["data"])?;
            if s.o["queries"].is_empty() {
                return Err("--queries is required".into());
            }
            let q = Input::open(&s.o["queries"])?;
            if q.dim != s.base.dim {
                return Err(format!(
                    "the queries have dimension {}, the data {}",
                    q.dim, s.base.dim
                ));
            }
            let nq = s.g("queries")? as usize;
            let all: Vec<Vec<f32>> = (0..(2 * nq).min(q.rows))
                .map(|i| {
                    let mut v = vec![0f32; q.dim];
                    q.get(i, &mut v);
                    v
                })
                .collect();
            if all.len() < 2 {
                return Err(
                    "the run needs at least 2 queries: one to measure, one to warm up".into(),
                );
            }
            let measured = nq.min(all.len() / 2);
            s.qs = all[..measured].to_vec();
            s.warm = all[measured..].to_vec();
            s.published = if s.o["truth"].is_empty() {
                None
            } else {
                Some(read_truth(Path::new(&s.o["truth"]), s.qs.len(), s.k, s.n)?)
            };
            s.dim = s.base.dim;
            s.replaced = (s.n as f64 * s.g("churn.replaceShare")?).round() as usize;
            s.deleted = (s.n as f64 * s.g("churn.deleteShare")?).round() as usize;
            s.write_adds = (s.g("writes.addsPerSecond")? * s.g("writes.seconds")?).round() as usize;
            s.write_deletes =
                (s.g("writes.deletesPerSecond")? * s.g("writes.seconds")?).round() as usize;
            let fresh = s.replaced + s.write_adds;
            if s.n < s.k || s.n > s.base.rows {
                return Err(format!(
                    "--n {} is {} to the {} rows that {} holds",
                    s.n, s.k, s.base.rows, s.o["data"]
                ));
            }
            if fresh > (s.base.rows - s.n) + s.replaced + s.deleted {
                return Err(format!(
                    "--n {} needs {fresh} new vectors for the churn and the writes; {} holds {} rows after it and the churn replaces and deletes {}",
                    s.n,
                    s.o["data"],
                    s.base.rows - s.n,
                    s.replaced + s.deleted
                ));
            }
            if s.replaced + s.deleted + s.write_deletes > s.n {
                return Err(format!(
                    "--n {} is below the {} rows that the churn and the writes replace or delete",
                    s.n,
                    s.replaced + s.deleted + s.write_deletes
                ));
            }
            let t: usize = s.o["threads"].parse().map_err(e)?;
            if t > 0 {
                s.config.build_threads = t as u32;
            }
            // a study of the merge rule (#704) sets the group size of the merge; 0 is the library default, which every gate run uses
            let fan: u32 = s.o["merge-fan"].parse().map_err(e)?;
            if fan > 0 {
                s.config.merge_fan = fan;
            }
            s.threads = if t > 0 {
                t
            } else {
                s.config.build_threads as usize
            };
            Ok(s)
        }

        fn g(&self, key: &str) -> Res<f64> {
            self.gates
                .get(key)
                .ok_or_else(|| format!("{}: {key} is missing", self.gates_file.display()))?
                .parse()
                .map_err(|_| {
                    format!(
                        "{}: {key}={} is not a number",
                        self.gates_file.display(),
                        self.gates[key]
                    )
                })
        }

        fn shares(&self) -> Res<Vec<f64>> {
            self.gates["filtered.shares"]
                .split(',')
                .map(|x| x.trim().parse().map_err(e))
                .collect()
        }

        fn dir(&self) -> PathBuf {
            PathBuf::from(&self.o["run-dir"])
        }

        /// the order in which the churn picks ids: a seeded permutation, the same in every process of a run
        fn order(&self) -> Vec<i32> {
            let mut order: Vec<i32> = (0..self.n as i32).collect();
            let mut r = Splittable(SEED);
            for i in (1..self.n).rev() {
                let j = r.next_int_bound(i as i32 + 1) as usize;
                order.swap(i, j);
            }
            order
        }

        /// how many different new vectors there are: the rows after the loaded ones, then those of the replaced and the deleted rows
        fn fresh_pool(&self) -> i64 {
            (self.base.rows - self.n + self.replaced + self.deleted) as i64
        }

        /// The row of the `j`-th new vector (at fresh_pool() it starts again): the rows after the loaded ones while they last, then the row of the
        /// replaced or deleted id `order[j - rows after]`, whose old vector leaves the index in the churn, so that a vector comes back under another id.
        fn fresh_row(&self, j: i64, order: &[i32]) -> i32 {
            let after = (self.base.rows - self.n) as i64;
            let j = j % self.fresh_pool();
            if j < after {
                (self.n as i64 + j) as i32
            } else {
                order[(j - after) as usize]
            }
        }

        /// every setting that is in effect, as the index and its host report it
        fn settings(&self, t: &TieredIndex, h: &Host) {
            say(format!(
                "HOST memoryBudgetBytes={} threads={} executor=fixed-pool timer=true buildPermits=always-but-during-the-restart-answers",
                if h.budget == u64::MAX {
                    "none".to_string()
                } else {
                    h.budget.to_string()
                },
                h.threads
            ));
            say(format!("CONFIG {}", pairs(t.config().to_map())));
            say(format!(
                "EFFECTIVE filterScanBelow=library-default walkFirst=library-default tailLimit={} segmentRowCap={} sealRatePerSec={} maxHeapBytes=none cgroupMemoryMax={} runtime=rust",
                t.effective_tail_limit(),
                t.segment_row_cap(),
                t.seal_rate_per_sec(),
                cgroup_memory_max()
            ));
        }

        /// the exact answers over the live ids of the state: group 0 unfiltered, group g the ids of share g - 1
        fn exact_live(&self, s: &State, shares: &[f64]) -> Vec<Vec<Vec<i64>>> {
            let ids = s.live_ids();
            let rows: Vec<i32> = ids.iter().map(|&i| s.row[i as usize]).collect();
            let f = |i: usize, into: &mut [f32]| self.base.get(rows[i] as usize, into);
            exact(
                &f,
                &ExactArgs {
                    metric: self.metric,
                    dim: self.dim,
                    ids: Some(&ids),
                    count: ids.len(),
                    qs: &self.qs,
                    k: self.k,
                    shares,
                    threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
                },
            )
        }

        /// true when the score of a hit is the score of the vector that its id holds
        fn scored(&self, q: &[f32], h: &Hit, row: i32, buf: &mut [f32]) -> bool {
            self.base.get(row as usize, buf);
            let want = score(self.metric, q, buf);
            (h.score - want).abs() <= 1e-4 * (1.0 + want.abs())
        }

        /// Recall of one answer by score: a hit counts when it scores no worse, within the tolerance, than the last of the exact answers. The
        /// published answers swap near-tied neighbours between sizes (issue #345), and a vector that comes back under another id ties with its
        /// old row, so a match by id would cost recall that no index can earn.
        fn recall_by_score(
            &self,
            q: &[f32],
            got: &[Hit],
            truth: &[i64],
            s: &State,
            buf: &mut [f32],
        ) -> f64 {
            if truth.is_empty() {
                return 1.0;
            }
            let row = s.row_of(truth[truth.len() - 1]);
            if row < 0 {
                return truth
                    .iter()
                    .filter(|t| got.iter().any(|h| h.id == **t))
                    .count() as f64
                    / truth.len() as f64;
            }
            self.base.get(row as usize, buf);
            let bar = score(self.metric, q, buf);
            let floor = bar - 1e-4 * (1.0 + bar.abs());
            let hits = got.iter().filter(|h| h.score >= floor).count();
            (hits as f64 / truth.len() as f64).min(1.0)
        }

        /// hits that are malformed, not live, not allowed, or scored with another vector
        fn wrong(
            &self,
            q: &[f32],
            hits: &[Hit],
            s: &State,
            allow: Option<f64>,
            buf: &mut [f32],
        ) -> usize {
            let mut bad = usize::from(malformed(hits, self.k));
            for h in hits {
                let row = s.row_of(h.id);
                if row < 0
                    || allow.is_some_and(|sh| unit(h.id, FILTER_SEED) >= sh)
                    || !self.scored(q, h, row, buf)
                {
                    bad += 1;
                }
            }
            bad
        }

        /// One pass of the other queries to warm up, then `latency.passes` timed passes of the measured queries. Recall and the checks of the
        /// answers come from the first timed pass; the checks run after it, so that they read no input between two timed searches.
        fn cell(
            &self,
            kind: &str,
            t: &TieredIndex,
            s: &State,
            truth: &[Vec<i64>],
            allow: Option<f64>,
        ) -> Res<Cell> {
            let mut sc = Scratch::new();
            let base = t.default_params(self.k);
            let f = |id: i64| allow.is_none_or(|sh| unit(id, FILTER_SEED) < sh);
            let params = if allow.is_some() {
                base.filter(&f)
            } else {
                base
            };
            for q in &self.warm {
                t.search(q, &params, &mut sc).map_err(e)?;
            }
            let mut first: Vec<Vec<Hit>> = Vec::with_capacity(self.qs.len());
            let passes = (self.g("latency.passes")? as usize).max(1);
            let mut lat = vec![0u64; passes * self.qs.len()];
            let (read, faults, rows_before) = (
                storage_bytes_read(),
                major_faults(),
                metric(t, "tiervec.fp32RowsRead"),
            );
            for (i, l) in lat.iter_mut().enumerate() {
                let a = Instant::now();
                let h = t
                    .search(&self.qs[i % self.qs.len()], &params, &mut sc)
                    .map_err(e)?;
                *l = a.elapsed().as_nanos() as u64;
                if i < self.qs.len() {
                    first.push(h);
                }
            }
            reads(
                kind,
                lat.len(),
                read,
                faults,
                metric(t, "tiervec.fp32RowsRead") - rows_before,
            );
            let mut buf = vec![0f32; self.dim];
            let (mut recall, mut wrong) = (0.0, 0);
            for q in 0..self.qs.len() {
                recall += self.recall_by_score(&self.qs[q], &first[q], &truth[q], s, &mut buf);
                wrong += self.wrong(&self.qs[q], &first[q], s, allow, &mut buf);
            }
            lat.sort_unstable();
            Ok(Cell {
                recall: recall / self.qs.len() as f64,
                wrong,
                lat,
            })
        }

        fn answers(&self, t: &TieredIndex) -> Res<Vec<String>> {
            let mut lines = Vec::new();
            let shares = self.shares()?;
            let mut sc = Scratch::new();
            let base = t.default_params(self.k);
            for group in 0..=shares.len() {
                let sh = (group > 0).then(|| shares[group - 1]);
                let f = |id: i64| sh.is_none_or(|x| unit(id, FILTER_SEED) < x);
                let params = if sh.is_some() { base.filter(&f) } else { base };
                for (q, qv) in self.qs.iter().enumerate() {
                    let mut l = format!("{group} {q}");
                    for h in t.search(qv, &params, &mut sc).map_err(e)? {
                        l.push_str(&format!(" {}:{}", h.id, h.score.to_bits() as i32));
                    }
                    lines.push(l);
                }
            }
            Ok(lines)
        }

        /// waits until no seal or merge is due, and gives up when the maintenance keeps failing or the time is over
        fn idle(&self, t: &TieredIndex, timeout_ms: u64, when: &str) -> Res<()> {
            let (start, mut line) = (Instant::now(), Instant::now());
            while !t.await_idle(Duration::from_millis(1000)) {
                healthy(t, when)?;
                if start.elapsed() > Duration::from_millis(timeout_ms) {
                    return Err(format!(
                        "the tier was not idle {when} within {} s",
                        timeout_ms / 1000
                    ));
                }
                if line.elapsed() > Duration::from_secs(60) {
                    line = Instant::now();
                    say(format!("WAIT {}", stats_line(&t.stats())));
                }
            }
            healthy(t, when)
        }
    }

    fn healthy(t: &TieredIndex, when: &str) -> Res<()> {
        match t.health() {
            Health::Ok => Ok(()),
            h => Err(format!(
                "the maintenance is {h:?} {when}: {:?}",
                t.last_error()
            )),
        }
    }

    fn metric(t: &TieredIndex, name: &str) -> u64 {
        t.metrics()
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(0, |(_, v)| *v)
    }

    /// what the searches of a series read from storage: 4 KiB pages and major page faults of this process, per search
    fn reads(kind: &str, searches: usize, bytes_before: i64, faults_before: i64, fp32_rows: u64) {
        let (bytes, faults) = (storage_bytes_read(), major_faults());
        say(format!(
            "READS kind={kind} searches={searches} storagePagesPerSearch={} majorFaultsPerSearch={} fp32RowsPerSearch={:.2}",
            if bytes < 0 {
                "unknown".into()
            } else {
                format!(
                    "{:.2}",
                    (bytes - bytes_before) as f64 / 4096.0 / searches as f64
                )
            },
            if faults < 0 {
                "unknown".into()
            } else {
                format!("{:.3}", (faults - faults_before) as f64 / searches as f64)
            },
            fp32_rows as f64 / searches as f64
        ));
    }

    fn stats_line(s: &Stats) -> String {
        format!(
            "seals={} merges={} tail={} segments={} segmentSizes={:?} bytesHeldMB={:.1} sealMs={} mergeMs={} maxSealMs={} maxMergeMs={} backpressureWaits={} failures={} live={} floorEntries={} totalWriteAmp={:.2}",
            s.seals,
            s.merges,
            s.tail_size,
            s.segments,
            s.segment_sizes,
            s.bytes_held as f64 / 1e6,
            s.seal_millis,
            s.merge_millis,
            s.max_seal_millis,
            s.max_merge_millis,
            s.backpressure_waits,
            s.failures,
            s.live,
            s.floor_entries,
            s.total_write_amp
        )
    }

    // ------------------------------------------------------------------------------------------------ run: load, search, churn, writes, checkpoint

    /// the tier of a run with the instant that its task log counts from (the log's origin is set when the tier is made)
    struct Tier {
        t: Arc<TieredIndex>,
        origin: Instant,
    }

    impl Setup {
        fn run(&self) -> Res<i32> {
            // the inputs leave the page cache before the run; they are read with direct I/O, so they should still be out of it at the end
            evict(&self.base.files);
            say(format!(
                "INPUT files={} rows={} directIo={}",
                self.base.files.len(),
                self.base.rows,
                self.base.direct
            ));
            let mem = Mem::new();
            let abort_ms = (self.g("ingest.abortHours")? * 3_600_000.0) as u64;
            let mut s = State::new(self.n + self.write_adds);
            for i in 0..self.n {
                s.put(i, i as i32);
            }
            let shares = self.shares()?;
            say("PHASE truth");
            let t0 = Instant::now();
            let mut truth = self.exact_live(&s, &shares);
            say(format!(
                "TRUTH rows={} queries={} computeSeconds={:.1}",
                self.n,
                self.qs.len(),
                t0.elapsed().as_secs_f64()
            ));
            if let Some(p) = &self.published {
                let ov: f64 = (0..self.qs.len())
                    .map(|q| overlap(&truth[0][q], &p[q]))
                    .sum::<f64>()
                    / self.qs.len() as f64;
                say(format!("TRUTH-CHECK publishedVsExactScanOverlap={ov:.4}"));
                if ov < 0.98 {
                    return Err(
                        "the published answers do not belong to these rows or this metric".into(),
                    );
                }
                truth[0] = p.clone();
            }
            let host = Host::new(self.budget, self.threads);
            let origin = Instant::now();
            let t =
                TieredIndex::create_in(self.dim, self.metric, self.config.clone(), host.clone())
                    .map_err(e)?
                    .shared();
            let tier = Tier { t, origin };
            let t = &tier.t;
            // a checkpoint of the empty tier gives it its directory, as a host that persists would have done before the first write
            let index = self.dir().join("index");
            t.checkpoint(&index).map_err(e)?;
            self.settings(t, &host);

            say("PHASE load");
            let mut buf = vec![0f32; self.dim];
            let t0 = Instant::now();
            let mut line = t0;
            for i in 0..self.n {
                self.base.get(i, &mut buf);
                t.add(i as i64, &buf).map_err(e)?;
                if i & 1023 == 0 {
                    let now = Instant::now();
                    if now - t0 > Duration::from_millis(abort_ms) {
                        return Err(format!(
                            "the load passed ingest.abortHours after {} adds",
                            i + 1
                        ));
                    }
                    healthy(t, "during the load")?;
                    if now - line > Duration::from_secs(60) {
                        line = now;
                        say(format!(
                            "LOAD added={} seconds={:.0} {}",
                            i + 1,
                            (now - t0).as_secs_f64(),
                            stats_line(&t.stats())
                        ));
                    }
                }
            }
            let add_s = t0.elapsed().as_secs_f64();
            self.idle(
                t,
                1.max(abort_ms.saturating_sub((add_s * 1000.0) as u64)),
                "after the load",
            )?;
            let settled_s = t0.elapsed().as_secs_f64();
            say(format!(
                "LOADED rows={} addSeconds={add_s:.1} settledSeconds={settled_s:.1} {}",
                self.n,
                stats_line(&t.stats())
            ));
            gate(
                "ingest",
                "settleHours",
                settled_s / 3600.0,
                "<=",
                self.g("ingest.maxHours")?,
            );
            let per = t
                .segment_layouts()
                .iter()
                .map(|l| {
                    format!(
                        "{}/{}/{}/{}",
                        l.rows,
                        l.hidden,
                        u8::from(l.mapped),
                        u8::from(l.sq8)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            say(format!(
                "LAYOUT segments={} segmentsMapped={} segmentsSq8={} segmentRowLimit={} tailLimit={} perSegment(rows/hidden/mapped/sq8)={per}",
                metric(t, "tiervec.segments"),
                metric(t, "tiervec.segmentsMapped"),
                metric(t, "tiervec.segmentsSq8"),
                metric(t, "tiervec.segmentRowLimit"),
                metric(t, "tiervec.tailLimit")
            ));
            let held_key = format!("{HELD}{}", self.dim);
            if self.gates.contains_key(&held_key) {
                let expected =
                    self.g(&held_key)? * 1e9 * self.n as f64 / self.g("memory.heldRows")?;
                say(format!(
                    "HELD bytesHeld={} expectedBytes={}",
                    t.bytes_held(),
                    num(expected)
                ));
                gate(
                    "memory",
                    "bytesHeldOverExpected",
                    t.bytes_held() as f64 / expected,
                    "<=",
                    self.g("memory.heldMaxFactor")?,
                );
            } else {
                say(format!(
                    "HELD bytesHeld={} expectedBytes=none-for-dim-{}",
                    t.bytes_held(),
                    self.dim
                ));
                not_measured("memory", "bytesHeldOverExpected");
            }

            say("PHASE search");
            // the segment files that a search could read: none while every vector is on the heap and no checkpoint has written one
            let segments: Vec<PathBuf> = files_in(&index)?
                .into_iter()
                .filter(|f| f.extension().is_some_and(|x| x == "tvs"))
                .collect();
            let cached = residency(&segments)?;
            say(format!(
                "VECTORFILES files={} bytes={} residentBytes={} cachedShare={}",
                segments.len(),
                cached.0,
                cached.1,
                share(cached)
            ));
            let c = self.cell("idle", t, &s, &truth[0], None)?;
            say(format!(
                "RECALL ef={} queries={} warmUpQueries={}",
                t.config().graph.ef_search,
                self.qs.len(),
                self.warm.len()
            ));
            gate("recall", "afterLoad", c.recall, ">=", self.g("recall.min")?);
            gate("recall", "afterLoadWrongHits", c.wrong as f64, "<=", 0.0);
            say(format!(
                "LATENCY kind=idle searchThreads=1 samples={} p999Ms={}",
                c.lat.len(),
                num(pct(&c.lat, 0.999) as f64 / 1e6)
            ));
            gate(
                "latency",
                "p50Ms",
                pct(&c.lat, 0.5) as f64 / 1e6,
                "<=",
                self.g("latency.p50MaxMs")?,
            );
            gate(
                "latency",
                "p99Ms",
                pct(&c.lat, 0.99) as f64 / 1e6,
                "<=",
                self.g("latency.p99MaxMs")?,
            );
            for (i, sh) in shares.iter().enumerate() {
                let helped = metric(t, "tiervec.scanJobsOnHelpers");
                let together = metric(t, "tiervec.searchesWithParallelScan");
                let fc = self.cell(&format!("filtered-{sh}"), t, &s, &truth[1 + i], Some(*sh))?;
                // the exact scans of one search run on the host's executor and on the calling thread: a search is one caller (searchThreads=1 of
                // the idle series); the scans use up to hostThreads helpers beside it, so up to hostThreads + 1 threads
                say(format!(
                    "FILTERED-THREADS share={sh} searchThreads=1 hostThreads={} scanThreadsMax={} segments={} searchesWithParallelScan={} scanJobsOnHelpers={}",
                    self.threads,
                    self.threads + 1,
                    t.segment_count(),
                    metric(t, "tiervec.searchesWithParallelScan") - together,
                    metric(t, "tiervec.scanJobsOnHelpers") - helped
                ));
                let least = truth[1 + i].iter().map(Vec::len).min().unwrap_or(0);
                say(format!(
                    "FILTERED share={sh} filter=predicate minTruthSize={least} p50Ms={}",
                    num(pct(&fc.lat, 0.5) as f64 / 1e6)
                ));
                gate(
                    "filtered",
                    &format!("recall@{sh}"),
                    fc.recall,
                    ">=",
                    self.g("filtered.recallMin")?,
                );
                gate(
                    "filtered",
                    &format!("p99Ms@{sh}"),
                    pct(&fc.lat, 0.99) as f64 / 1e6,
                    "<=",
                    self.g("filtered.p99MaxMs")?,
                );
                gate(
                    "filtered",
                    &format!("wrongHits@{sh}"),
                    fc.wrong as f64,
                    "<=",
                    0.0,
                );
            }

            say("PHASE churn");
            let order = self.order();
            for i in 0..self.replaced {
                let row = self.fresh_row(i as i64, &order);
                self.base.get(row as usize, &mut buf);
                t.add(order[i] as i64, &buf).map_err(e)?;
                s.put(order[i] as usize, row);
            }
            for &id in &order[self.replaced..self.replaced + self.deleted] {
                if !t.delete(id as i64).map_err(e)? {
                    return Err(format!("delete of the live id {id} said it was not there"));
                }
                s.row[id as usize] = -1;
            }
            self.idle(t, abort_ms, "after the churn")?;
            say(format!(
                "CHURNED replaced={} deleted={} {}",
                self.replaced,
                self.deleted,
                stats_line(&t.stats())
            ));
            let after = self.exact_live(&s, &[]);
            let c = self.cell("afterChurn", t, &s, &after[0], None)?;
            gate(
                "recall",
                "afterChurn",
                c.recall,
                ">=",
                self.g("recall.min")?,
            );
            gate("recall", "afterChurnWrongHits", c.wrong as f64, "<=", 0.0);

            let writes_from = self.writes(&tier, &mut s, &order)?;

            say("PHASE checkpoint");
            let mut answers;
            let mut attempt = 1;
            loop {
                self.idle(t, abort_ms, "before the checkpoint")?;
                // the TASK lines of the writes phase, after its gates and outside the measured searches; the idle has waited for the tasks that outlived the streams
                if attempt == 1 {
                    task_lines(&tier, writes_from, "writes");
                }
                host.hold.store(true, Ordering::Release);
                let builds = t.stats().seals + t.stats().merges;
                answers = self.answers(t)?;
                let a = Instant::now();
                t.checkpoint(&index).map_err(e)?;
                host.hold.store(false, Ordering::Release);
                say(format!(
                    "CHECKPOINT seconds={:.2} live={} {}",
                    a.elapsed().as_secs_f64(),
                    t.len(),
                    stats_line(&t.stats())
                ));
                // the answers belong to the checkpoint only when no seal or merge ran between them
                if t.stats().seals + t.stats().merges == builds {
                    break;
                }
                if attempt == 5 {
                    return Err(
                        "a seal or a merge ran between the answers and the checkpoint, 5 times"
                            .into(),
                    );
                }
                attempt += 1;
            }
            fs::write(self.dir().join("answers.txt"), answers.join("\n") + "\n").map_err(e)?;
            s.save(&self.dir().join("state.bin"))?;
            let last = t.last_error();
            if let Some(l) = &last {
                say(format!("LAST-ERROR {l}"));
            }
            gate(
                "writes",
                "failedSealsOrMerges",
                (t.stats().failures + u64::from(last.is_some())) as f64,
                "<=",
                0.0,
            );
            // a process that runs out of memory is killed, and the driver records its exit code as a failed check of the gate "harness"
            gate("memory", "outOfMemory", 0.0, "<=", 0.0);
            mem.gate("peakAnonGiB", self.g("memory.peakAnonMaxGiB")?);
            let input = residency(&self.base.files)?;
            say(format!(
                "INPUT-CACHE bytes={} residentBytes={}",
                input.0, input.1
            ));
            if input.1 < 0 {
                not_measured("memory", "inputCachedShare");
            } else {
                gate(
                    "memory",
                    "inputCachedShare",
                    input.1 as f64 / input.0 as f64,
                    "<=",
                    self.g("memory.maxInputCachedShare")?,
                );
            }
            t.close();
            Ok(0)
        }

        /// paced searches of the idle index, then the same pace beside a thread that adds and a thread that deletes at their rates
        fn writes(&self, tier: &Tier, s: &mut State, order: &[i32]) -> Res<Instant> {
            let t = &tier.t;
            say("PHASE writes");
            let (rate, add_rate, delete_rate) = (
                self.g("writes.searchesPerSecond")?,
                self.g("writes.addsPerSecond")?,
                self.g("writes.deletesPerSecond")?,
            );
            let quiet = self.searches(
                tier,
                (rate * self.g("writes.idleSeconds")?).round() as usize,
                rate,
                &|| false,
            )?;
            say(format!("PACED phase=idle {}", quiet.describe()));
            let state = Mutex::new(std::mem::replace(s, State::new(1)));
            let error: Mutex<Option<String>> = Mutex::new(None);
            let max_add_ns = AtomicU64::new(0);
            let done = [AtomicU64::new(0), AtomicU64::new(0)];
            let (adder_alive, deleter_alive) = (AtomicBool::new(true), AtomicBool::new(true));
            let t0 = Instant::now();
            let busy = std::thread::scope(|sc| -> Res<Paced> {
                sc.spawn(|| {
                    let mut buf = vec![0f32; self.dim];
                    for i in 0..self.write_adds {
                        park_until(t0 + Duration::from_secs_f64(i as f64 / add_rate));
                        let row = self.fresh_row((self.replaced + i) as i64, order);
                        self.base.get(row as usize, &mut buf);
                        let a = Instant::now();
                        if let Err(x) = t.add((self.n + i) as i64, &buf) {
                            *error.lock().unwrap() = Some(e(x));
                            break;
                        }
                        max_add_ns.fetch_max(a.elapsed().as_nanos() as u64, Ordering::AcqRel);
                        state.lock().unwrap().put(self.n + i, row);
                    }
                    done[0].store(t0.elapsed().as_nanos() as u64, Ordering::Release);
                    adder_alive.store(false, Ordering::Release);
                });
                sc.spawn(|| {
                    for i in 0..self.write_deletes {
                        park_until(t0 + Duration::from_secs_f64(i as f64 / delete_rate));
                        let id = order[self.replaced + self.deleted + i] as usize;
                        match t.delete(id as i64) {
                            Ok(true) => state.lock().unwrap().row[id] = -1,
                            Ok(false) => {
                                *error.lock().unwrap() = Some(format!(
                                    "delete of the live id {id} said it was not there"
                                ));
                                break;
                            }
                            Err(x) => {
                                *error.lock().unwrap() = Some(e(x));
                                break;
                            }
                        }
                    }
                    done[1].store(t0.elapsed().as_nanos() as u64, Ordering::Release);
                    deleter_alive.store(false, Ordering::Release);
                });
                let more =
                    || adder_alive.load(Ordering::Acquire) || deleter_alive.load(Ordering::Acquire);
                self.searches(
                    tier,
                    (rate * self.g("writes.seconds")?).round() as usize,
                    rate,
                    &more,
                )
            })?;
            *s = state.into_inner().unwrap();
            if let Some(x) = error.into_inner().unwrap() {
                return Err(format!("a writer failed: {x}"));
            }
            say(format!("PACED phase=writes {}", busy.describe()));
            let (add_s, del_s) = (
                done[0].load(Ordering::Acquire) as f64 / 1e9,
                done[1].load(Ordering::Acquire) as f64 / 1e9,
            );
            say(format!(
                "WRITES adds={} deletes={} addSeconds={add_s:.1} deleteSeconds={del_s:.1} {}",
                self.write_adds,
                self.write_deletes,
                stats_line(&t.stats())
            ));
            gate(
                "writes",
                "p99OverIdleP99",
                pct(&busy.lat, 0.99) as f64 / pct(&quiet.lat, 0.99) as f64,
                "<=",
                self.g("writes.p99MaxRatio")?,
            );
            gate(
                "writes",
                "maxAddMs",
                max_add_ns.load(Ordering::Acquire) as f64 / 1e6,
                "<=",
                self.g("writes.addMaxMs")?,
            );
            gate(
                "writes",
                "wrongAnswers",
                (quiet.bad + busy.bad) as f64,
                "<=",
                0.0,
            );
            // the share of the asked pace that was held: the time the stream should take over the time it took, at most 1
            let least = self.g("writes.minPaceShare")?;
            gate(
                "writes",
                "addPaceShare",
                (self.write_adds as f64 / add_rate / add_s).min(1.0),
                ">=",
                least,
            );
            gate(
                "writes",
                "deletePaceShare",
                (self.write_deletes as f64 / delete_rate / del_s).min(1.0),
                ">=",
                least,
            );
            gate(
                "writes",
                "searchPaceShare",
                (busy.lat.len() as f64 / rate / busy.seconds).min(1.0),
                ">=",
                least,
            );
            Ok(quiet.start)
        }

        fn searches(
            &self,
            tier: &Tier,
            planned: usize,
            rate: f64,
            more: &dyn Fn() -> bool,
        ) -> Res<Paced> {
            let t = &tier.t;
            let mut sc = Scratch::new();
            let params = t.default_params(self.k);
            let mut lat: Vec<u64> = Vec::new();
            let mut bad = 0;
            let t0 = Instant::now();
            let (mut last_win, mut last_end) = (t0, t0);
            let mut win_from = 0;
            let mut i = 0usize;
            while i < planned || more() {
                park_until(t0 + Duration::from_secs_f64(i as f64 / rate));
                let a = Instant::now();
                let h = t
                    .search(&self.qs[i % self.qs.len()], &params, &mut sc)
                    .map_err(e)?;
                last_end = Instant::now();
                lat.push((last_end - a).as_nanos() as u64);
                if malformed(&h, self.k) {
                    bad += 1;
                }
                if last_win.elapsed() >= Duration::from_secs(60) {
                    let win_end = Instant::now();
                    say(window(
                        tier,
                        &lat[win_from..],
                        (win_end - t0).as_secs_f64(),
                        last_win,
                        win_end,
                    ));
                    win_from = lat.len();
                    last_win = win_end;
                }
                i += 1;
            }
            // the stream's duration ends with its last search, not with the last WINDOW line; the TASK lines come later, see task_lines
            let seconds = (last_end - t0).as_secs_f64();
            lat.sort_unstable();
            Ok(Paced {
                lat,
                bad,
                seconds,
                start: t0,
            })
        }
    }

    /// the WINDOW line of a paced search series, once a minute: the searches of the last minute (count, p50, p99), the segments that the tier
    /// holds and the seals and merges that have ended, cumulative, and the major faults of the process. `gcCount` and `gcMs` are 0: this build
    /// has no collector. Appended fields: endUtc (the UTC wall time of the window's end), maxSealDoneMs and maxMergeDoneMs (the longest seal and
    /// merge that finished in the window), droppedTasks.
    fn window(tier: &Tier, lat: &[u64], since_start_s: f64, ws: Instant, we: Instant) -> String {
        let mut w = lat.to_vec();
        w.sort_unstable();
        let st = tier.t.stats();
        let ns = |i: Instant| i.duration_since(tier.origin).as_nanos() as i128;
        let (mut seal_ms, mut merge_ms) = (0u64, 0u64);
        for i in 0..st.task_kinds.len() {
            let end = st.task_end_ns[i] as i128;
            if end - ns(ws) <= 0 || end - ns(we) > 0 {
                continue;
            }
            let ms = (st.task_end_ns[i] - st.task_start_ns[i]) / 1_000_000;
            if st.task_kinds[i] == 1 {
                seal_ms = seal_ms.max(ms);
            } else {
                merge_ms = merge_ms.max(ms);
            }
        }
        format!(
            "WINDOW phase={} second={:.0} searches={} p50Ms={:.3} p99Ms={:.3} segments={} tail={} seals={} merges={} gcCount=0 gcMs=0 majorFaults={} endUtc={} maxSealDoneMs={seal_ms} maxMergeDoneMs={merge_ms} droppedTasks={}",
            phase(),
            since_start_s,
            w.len(),
            pct(&w, 0.5) as f64 / 1e6,
            pct(&w, 0.99) as f64 / 1e6,
            st.segments,
            st.tail_size,
            st.seals,
            st.merges,
            major_faults(),
            utc(we),
            st.task_dropped
        )
    }

    /// after the paced series, the writes gates and the idle that waits for the tasks still running: one TASK line per seal or merge that ended after
    /// the first series began, so that a slow minute is matched to the task that ran in it, also one that ended after the streams
    fn task_lines(tier: &Tier, from: Instant, phase: &str) {
        let st = tier.t.stats();
        let from_ns = from.duration_since(tier.origin).as_nanos() as i128;
        let at = |ns: u64| tier.origin + Duration::from_nanos(ns);
        for i in 0..st.task_kinds.len() {
            if (st.task_end_ns[i] as i128) - from_ns < 0 {
                continue;
            }
            say(format!(
                "TASK phase={phase} kind={} startUtc={} endUtc={} ms={} rows={}",
                if st.task_kinds[i] == 1 {
                    "seal"
                } else {
                    "merge"
                },
                utc(at(st.task_start_ns[i])),
                utc(at(st.task_end_ns[i])),
                (st.task_end_ns[i] - st.task_start_ns[i]) / 1_000_000,
                st.task_rows[i]
            ));
        }
        if st.task_dropped > 0 {
            say(format!(
                "TASK phase={phase} dropped={} (the task log holds 4096)",
                st.task_dropped
            ));
        }
    }

    // ------------------------------------------------------------------------------------------------ reopen, writer, verify

    impl Setup {
        /// a fresh process, the index files out of the page cache
        fn reopen(&self) -> Res<i32> {
            let mem = Mem::new();
            let index = self.dir().join("index");
            let before: Vec<String> = fs::read_to_string(self.dir().join("answers.txt"))
                .map_err(e)?
                .lines()
                .map(str::to_string)
                .collect();
            let files = files_in(&index)?;
            evict(&files);
            let mut cache = residency(&files)?;
            // a page that a dying process still maps or that is under writeback survives one evict: try again, bounded, and say each try
            let max_share = self.g("restart.maxResidentShare")?;
            let mut attempt = 1;
            while attempt <= 5 && cache.1 >= 0 && cache.1 as f64 / cache.0 as f64 > max_share {
                say(format!(
                    "RESTART evictRetry attempt={attempt} residentShare={}",
                    share(cache)
                ));
                std::thread::sleep(Duration::from_secs(2));
                evict(&files);
                cache = residency(&files)?;
                attempt += 1;
            }
            let host = Host::new(self.budget, self.threads);
            host.hold.store(true, Ordering::Release);
            let t0 = Instant::now();
            let t = TieredIndex::open_in(&index, self.config.clone(), host.clone())
                .map_err(e)?
                .shared();
            let opened = Instant::now();
            let mut sc = Scratch::new();
            let params = t.default_params(self.k);
            t.search(&self.qs[0], &params, &mut sc).map_err(e)?;
            let first = Instant::now();
            self.settings(&t, &host);
            say(format!(
                "RESTART files={} bytes={} residentBytesBeforeOpen={} openSeconds={:.3} firstSearchSeconds={:.3} {}",
                files.len(),
                cache.0,
                cache.1,
                (opened - t0).as_secs_f64(),
                (first - opened).as_secs_f64(),
                stats_line(&t.stats())
            ));
            gate(
                "restart",
                "openPlusFirstSearchSeconds",
                (first - t0).as_secs_f64(),
                "<=",
                self.g("restart.maxSeconds")?,
            );
            if cache.1 < 0 {
                not_measured("restart", "residentShareBeforeOpen");
            } else {
                gate(
                    "restart",
                    "residentShareBeforeOpen",
                    cache.1 as f64 / cache.0 as f64,
                    "<=",
                    max_share,
                );
            }
            gate(
                "restart",
                "rebuilt",
                f64::from(u8::from(t.open_fallback_cause().is_some())),
                "<=",
                0.0,
            );
            let after = self.answers(&t)?;
            let mut changed = after.len().abs_diff(before.len());
            for (a, b) in after.iter().zip(&before) {
                if a != b {
                    changed += 1;
                }
            }
            gate("restart", "changedAnswers", changed as f64, "<=", 0.0);
            // a series from a cold page cache, reported and not judged; what open read or still maps may stay cached, so the share is stated
            evict(&files);
            let cold = residency(&files)?;
            let mut lat = vec![0u64; self.qs.len()];
            let (read, faults, rows_before) = (
                storage_bytes_read(),
                major_faults(),
                metric(&t, "tiervec.fp32RowsRead"),
            );
            for (q, l) in lat.iter_mut().enumerate() {
                let a = Instant::now();
                t.search(&self.qs[q], &params, &mut sc).map_err(e)?;
                *l = a.elapsed().as_nanos() as u64;
            }
            reads(
                "cold",
                self.qs.len(),
                read,
                faults,
                metric(&t, "tiervec.fp32RowsRead") - rows_before,
            );
            lat.sort_unstable();
            say(format!(
                "LATENCY kind=cold cachedShareBefore={} samples={} p50Ms={} p99Ms={}",
                share(cold),
                lat.len(),
                num(pct(&lat, 0.5) as f64 / 1e6),
                num(pct(&lat, 0.99) as f64 / 1e6)
            ));
            mem.gate("peakAnonReopenGiB", self.g("memory.peakAnonMaxGiB")?);
            t.close();
            Ok(0)
        }

        /// Opens the index and then adds, replaces, and deletes rows, seals, and checkpoints until the driver kills it. It prints a line when a
        /// seal or a merge starts or ends and around every checkpoint. Before a checkpoint it saves the state that the new generation must serve as
        /// `pending.bin`, and after it returns that file becomes `state.bin`.
        fn writer(&self) -> Res<i32> {
            let index = self.dir().join("index");
            let (state_file, pending) =
                (self.dir().join("state.bin"), self.dir().join("pending.bin"));
            let mut s = State::load(&state_file)?;
            let host = Host::new(self.budget, self.threads);
            let t = TieredIndex::open_in(&index, self.config.clone(), host)
                .map_err(e)?
                .shared();
            let watch = Arc::clone(&t);
            std::thread::spawn(move || {
                let mut last = 0;
                loop {
                    let now = watch.activity();
                    if now != last {
                        say(format!("KILLER activity={now}"));
                    }
                    last = now;
                    std::thread::sleep(Duration::from_micros(200));
                }
            });
            say("KILLER ready");
            let attempt: u64 = self.o["attempt"].parse().map_err(e)?;
            let mut r = Splittable(SEED + 1000 * attempt);
            let mut buf = vec![0f32; self.dim];
            let (batch, changes) = (
                self.g("crash.batchRows")? as usize,
                self.g("crash.changeRows")? as usize,
            );
            let order = self.order();
            // a writer that nobody kills stops by itself, after the longest wait of the driver and an hour
            let end = Instant::now()
                + Duration::from_secs_f64(self.g("crash.phaseWaitSeconds")? + 3600.0);
            let mut cycle = 1;
            while Instant::now() < end {
                for _ in 0..batch {
                    let id = s.ids;
                    let row = self.fresh_row(id as i64, &order);
                    self.base.get(row as usize, &mut buf);
                    t.add(id as i64, &buf).map_err(e)?;
                    s.put(id, row);
                }
                for i in 0..2 * changes {
                    let id = r.next_int_bound(s.ids as i32) as usize;
                    if s.row[id] < 0 {
                        continue;
                    }
                    if i % 2 == 0 {
                        if !t.delete(id as i64).map_err(e)? {
                            return Err(format!(
                                "delete of the live id {id} said it was not there"
                            ));
                        }
                        s.row[id] = -1;
                    } else {
                        let row = self.fresh_row(r.next_long_bound(self.fresh_pool()), &order);
                        self.base.get(row as usize, &mut buf);
                        t.add(id as i64, &buf).map_err(e)?;
                        s.put(id, row);
                    }
                }
                t.seal_now().map_err(e)?;
                if t.stats().failures > 0 || t.last_error().is_some() {
                    say(format!("KILLER failure={:?}", t.last_error()));
                }
                s.save(&pending)?;
                say(format!("KILLER checkpoint=begin cycle={cycle}"));
                t.checkpoint(&index).map_err(e)?;
                fs::rename(&pending, &state_file).map_err(e)?;
                say(format!("KILLER checkpoint=end cycle={cycle}"));
                cycle += 1;
            }
            t.close();
            Ok(0)
        }

        /// Opens the directory, with no source to rebuild from, and compares every live id and the vector it is scored with against the last
        /// state whose checkpoint returned, or, when the kill came during a checkpoint, against that state or the new one. The state that
        /// matched is the base of the next writer.
        fn verify(&self) -> Res<i32> {
            let index = self.dir().join("index");
            let (state_file, pending) =
                (self.dir().join("state.bin"), self.dir().join("pending.bin"));
            let mut names = vec!["state"];
            let mut states = vec![State::load(&state_file)?];
            if self.o["in-flight"] == "true" && pending.exists() {
                names.push("pending");
                states.push(State::load(&pending)?);
            }
            let host = Host::new(self.budget, self.threads);
            let t0 = Instant::now();
            let t = TieredIndex::open_in(&index, self.config.clone(), host)
                .map_err(e)?
                .shared();
            let open_s = t0.elapsed().as_secs_f64();
            let batch = self.g("crash.batchRows")? as usize;
            let mut range = 2 * batch;
            for s in &states {
                range = range.max(s.ids + 2 * batch);
            }
            let ids = range;
            // exact searches over ranges of ids that return every live id of the range: a filter that allows at most k ids is scanned
            let chunks = ids.div_ceil(SCAN);
            let tn = self.threads.min(chunks).max(1);
            let found: Vec<Vec<(i64, f32)>> = std::thread::scope(|sc| {
                let hs: Vec<_> = (0..tn)
                    .map(|w| {
                        let (lo, hi) = (chunks * w / tn, chunks * (w + 1) / tn);
                        let (t, q) = (&t, &self.qs[0]);
                        sc.spawn(move || {
                            let mut out = Vec::new();
                            let mut scratch = Scratch::new();
                            for chunk in lo..hi {
                                let (from, to) =
                                    ((chunk * SCAN) as i64, ((chunk + 1) * SCAN) as i64);
                                let f = Sized { from, to };
                                let p = SearchParams::new(SCAN, SCAN).compact_ef(SCAN).filter(&f);
                                for h in t.search(q, &p, &mut scratch).expect("verify search") {
                                    out.push((h.id, h.score));
                                }
                            }
                            out
                        })
                    })
                    .collect();
                hs.into_iter()
                    .map(|h| h.join().expect("verify thread"))
                    .collect()
            });
            let mut score_of = vec![0f32; ids];
            let mut present = vec![false; ids];
            for (id, sc) in found.into_iter().flatten() {
                if (id as usize) < ids {
                    present[id as usize] = true;
                    score_of[id as usize] = sc;
                }
            }
            let mut buf = vec![0f32; self.dim];
            let mut best: Option<[u64; 4]> = None;
            let mut matched: Option<usize> = None;
            for (c, s) in states.iter().enumerate() {
                if matched.is_some() {
                    break;
                }
                let (mut lost, mut resurrected, mut wrong, mut live) = (0u64, 0u64, 0u64, 0u64);
                for id in 0..ids {
                    let row = s.row_of(id as i64);
                    if row >= 0 {
                        live += 1;
                    }
                    if row >= 0 && !present[id] {
                        lost += 1;
                    } else if row < 0 && present[id] {
                        resurrected += 1;
                    } else if row >= 0
                        && !self.scored(
                            &self.qs[0],
                            &Hit {
                                id: id as i64,
                                score: score_of[id],
                            },
                            row,
                            &mut buf,
                        )
                    {
                        wrong += 1;
                    }
                }
                let f = [lost, resurrected, wrong, (t.len() as u64).abs_diff(live)];
                if best.is_none_or(|b| f.iter().sum::<u64>() < b.iter().sum::<u64>()) {
                    best = Some(f);
                }
                if f.iter().sum::<u64>() == 0 {
                    matched = Some(c);
                }
            }
            let best = best.unwrap_or([0; 4]);
            let last = t.last_error();
            say(format!(
                "VERIFY matched={} lost={} resurrected={} wrongVector={} sizeDelta={} live={} openSeconds={open_s:.3} rebuilt={} failures={}",
                matched.map_or("none", |m| names[m]),
                best[0],
                best[1],
                best[2],
                best[3],
                t.len(),
                t.open_fallback_cause().is_some(),
                t.stats().failures + u64::from(last.is_some())
            ));
            t.close();
            let Some(m) = matched else { return Ok(1) };
            if names[m] == "pending" {
                fs::rename(&pending, &state_file).map_err(e)?;
            } else {
                let _ = fs::remove_file(&pending);
            }
            Ok(0)
        }
    }

    /// the ids [from, to), with their number known, so that a search over them scans
    struct Sized {
        from: i64,
        to: i64,
    }

    impl tiervec::IdFilter for Sized {
        fn allows(&self, id: i64) -> bool {
            id >= self.from && id < self.to
        }

        fn allowed_count(&self) -> Option<u64> {
            Some(SCAN as u64)
        }
    }

    // ------------------------------------------------------------------------------------------------ the driver

    struct Out {
        f: File,
    }

    impl Out {
        fn line(&mut self, l: &str) {
            let _ = writeln!(self.f, "{l}");
            let _ = self.f.flush();
        }
    }

    fn fields(line: &str) -> BTreeMap<String, String> {
        line.split(' ')
            .filter_map(|p| {
                p.find('=')
                    .filter(|&i| i > 0)
                    .map(|i| (p[..i].to_string(), p[i + 1..].to_string()))
            })
            .collect()
    }

    /// what the lines of a writer say it is doing: 0 a seal, 1 a merge, 2 a checkpoint (waiting for neither), -1 none of them
    struct Watch {
        activity: i64,
        phase: i64,
        ready: bool,
        in_flight: bool,
        failed: bool,
        since: Instant,
        nanos: [u64; 3],
    }

    impl Watch {
        fn line(&mut self, line: &str, at: Instant) {
            if line == "KILLER ready" {
                self.ready = true;
            } else if let Some(a) = line.strip_prefix("KILLER activity=") {
                self.activity = a.trim().parse().unwrap_or(0);
            } else if line.starts_with("KILLER checkpoint=begin") {
                self.in_flight = true;
            } else if line.starts_with("KILLER checkpoint=end") {
                self.in_flight = false;
            } else if line.starts_with("KILLER failure=") {
                self.failed = true;
            }
            let now = if self.activity > 0 {
                self.activity - 1
            } else if self.in_flight {
                2
            } else {
                -1
            };
            if now != self.phase {
                if self.phase >= 0 {
                    self.nanos[self.phase as usize] = (at - self.since).as_nanos() as u64;
                }
                self.phase = now;
                self.since = at;
            }
        }
    }

    struct Driver<'a> {
        s: &'a Setup,
        args: Vec<String>,
        rows: Vec<String>,
        status: BTreeMap<String, Vec<String>>,
        out: Out,
        run: usize,
    }

    impl Driver<'_> {
        fn take(&mut self, line: &str) {
            self.out.line(line);
            if !line.starts_with("GATE ") {
                return;
            }
            let m = fields(line);
            let get = |k: &str| m.get(k).cloned().unwrap_or_default();
            self.rows.push(
                [
                    self.run.to_string(),
                    get("gate"),
                    get("check"),
                    get("value"),
                    get("op"),
                    get("bar"),
                    get("status"),
                ]
                .join("\t"),
            );
            self.status
                .entry(format!("{} {}", self.run, get("gate")))
                .or_default()
                .push(get("status"));
        }

        fn drive(&mut self) -> Res<i32> {
            if self.s.o["dir"].is_empty() {
                return Err("--dir is required".into());
            }
            let dir = PathBuf::from(&self.s.o["dir"]);
            let runs = self.s.g("runs")? as usize;
            let only: usize = self.s.o["only-run"].parse().map_err(e)?;
            if only > runs {
                return Err(format!(
                    "--only-run {only} is not one of the {runs} runs of the gates file (0 runs all of them)"
                ));
            }
            let (first, last) = if only == 0 { (1, runs) } else { (only, only) };
            fs::create_dir_all(&dir).map_err(e)?;
            if fs::read_dir(&dir).map_err(e)?.next().is_some() {
                return Err(format!("--dir {} is not empty", dir.display()));
            }
            let t0 = Instant::now();
            let bars = if self.s.o["gates"].is_empty() {
                "posted"
            } else {
                "custom"
            };
            self.out = Out {
                f: File::create(dir.join("result.txt")).map_err(e)?,
            };
            self.out.line(&format!(
                "SCALEGATE-RESULT format=1 harness=scale_gate.rs lang=rust mode=gate bars={bars}"
            ));
            machine(&mut self.out, &self.s.o);
            let s = self.s;
            self.out.line(&format!(
                "DATA files={} rows={} loaded={} dim={} metric={} queries={} warmUpQueries={} published={} directIo={}",
                s.o["data"],
                s.base.rows,
                s.n,
                s.dim,
                format!("{:?}", s.metric).to_uppercase(),
                s.qs.len(),
                s.warm.len(),
                s.published.is_some(),
                s.base.direct
            ));
            let sum = Sha256::digest(fs::read(&s.gates_file).map_err(e)?);
            let hex: String = sum.iter().map(|b| format!("{b:02x}")).collect();
            self.out.line(&format!(
                "GATES file={} sha256={hex} {}",
                s.gates_file.display(),
                pairs(&s.gates)
            ));
            // a study option (--merge-fan, #704) is a tuning: the run is not a gate run on the library's defaults
            let fan = s.config.merge_fan;
            if s.o["merge-fan"] == "0" {
                self.out.line("TUNING none");
            } else {
                self.out.line(&format!("TUNING mergeFan={fan}"));
            }
            for run in first..=last {
                self.run = run;
                let run_dir = dir.join(format!("run-{run}"));
                fs::create_dir_all(&run_dir).map_err(e)?;
                self.out.line(&format!("RUN-BEGIN run={run}"));
                if self.child("run", &run_dir)? == 0 {
                    self.child("reopen", &run_dir)?;
                    self.crash(&run_dir)?;
                }
            }
            let mut tsv = vec!["run\tgate\tcheck\tvalue\top\tbar\tstatus".to_string()];
            tsv.extend(self.rows.iter().cloned());
            fs::write(dir.join("gates.tsv"), tsv.join("\n") + "\n").map_err(e)?;
            let mut pass = true;
            for g in GATES {
                // a gate passes when every run has checks of it and all of them passed
                let mut verdict = "PASS";
                for r in first..=last {
                    let of = self
                        .status
                        .get(&format!("{r} {g}"))
                        .cloned()
                        .unwrap_or_default();
                    if of.iter().any(|x| x == "FAIL") {
                        verdict = "FAIL";
                    } else if (of.is_empty() || of.iter().any(|x| x == "NOT_MEASURED"))
                        && verdict != "FAIL"
                    {
                        verdict = "NOT_MEASURED";
                    }
                }
                pass &= verdict == "PASS";
                self.out.line(&format!(
                    "GATE-SUMMARY gate={g} runs={} status={verdict}",
                    last - first + 1
                ));
            }
            // a child that did not finish has a row of its own under the gate "harness"
            if self.status.keys().any(|k| k.ends_with(" harness")) {
                pass = false;
            }
            self.out.line(&format!(
                "SCALEGATE-SUMMARY mode=gate bars={bars} rows={} dim={} of={runs} first={first} runs={} verdict={} wallSeconds={:.0}",
                s.n,
                s.dim,
                last - first + 1,
                if pass { "PASS" } else { "FAIL" },
                t0.elapsed().as_secs_f64()
            ));
            Ok(i32::from(!pass))
        }

        /// the command of a child process: this program, with the options of this call; the child's error output goes to its standard output
        fn command(&self, name: &str, run_dir: &Path, more: &[String]) -> Res<Command> {
            let mut args = vec![name.to_string()];
            args.extend(self.args.iter().cloned());
            args.extend([
                "--mode".into(),
                "gate".into(),
                "--run-dir".into(),
                run_dir.display().to_string(),
            ]);
            args.extend(more.iter().cloned());
            let exe = std::env::current_exe().map_err(e)?;
            let mut c = Command::new("sh");
            c.arg("-c").arg(r#"exec "$0" "$@" 2>&1"#).arg(exe);
            if cfg!(test) {
                c.args(["--exact", "gate::tests::child_entry", "--nocapture"])
                    .env("SCALE_GATE_ARGS", args.join("\u{1f}"));
            } else {
                c.args(args);
            }
            c.stdout(Stdio::piped());
            Ok(c)
        }

        fn child(&mut self, name: &str, run_dir: &Path) -> Res<i32> {
            let mut p = self.command(name, run_dir, &[])?.spawn().map_err(e)?;
            for line in BufReader::new(p.stdout.take().expect("piped")).lines() {
                let line = line.unwrap_or_default();
                self.take(&line);
            }
            let st = p.wait().map_err(e)?;
            let code = st.code().unwrap_or_else(|| 128 + st.signal().unwrap_or(0));
            if code != 0 {
                self.take(&format!(
                    "GATE gate=harness check={name}ExitCode value={code} op=<= bar=0 status=FAIL"
                ));
                // the gates whose checks this process takes are not complete, whatever passed before it ended
                let gates: &[&str] = if name == "run" {
                    &GATES
                } else {
                    &["restart", "memory"]
                };
                for g in gates {
                    self.status
                        .entry(format!("{} {g}", self.run))
                        .or_default()
                        .push("NOT_MEASURED".into());
                }
            }
            Ok(code)
        }

        /// Kills a writer at a time inside a seal, a merge, or a checkpoint, the one with the fewest kills first, and verifies the directory
        /// after every kill, until enough kills landed inside one of the three and each of them has its share.
        fn crash(&mut self, run_dir: &Path) -> Res<()> {
            let s = self.s;
            let (min, per_phase, attempts) = (
                s.g("crash.minKills")? as usize,
                s.g("crash.minPerPhase")? as usize,
                s.g("crash.maxAttempts")? as usize,
            );
            let wait = Duration::from_secs_f64(s.g("crash.phaseWaitSeconds")?);
            let mut landed = [0usize; 3];
            let mut last_nanos = [0u64; 3];
            let (mut lost, mut resurrected, mut wrong, mut size_delta) = (0u64, 0u64, 0u64, 0u64);
            let (mut open_failures, mut writer_failures, mut total) = (0u64, 0u64, 0usize);
            let mut r = Splittable(SEED);
            let mut attempt = 1;
            while attempt <= attempts
                && (landed.iter().sum::<usize>() < min
                    || landed.iter().min().copied().unwrap_or(0) < per_phase)
            {
                let mut target = attempt % 3;
                for i in 0..3 {
                    if landed[i] < landed[target] {
                        target = i;
                    }
                }
                let mut p = self
                    .command(
                        "writer",
                        run_dir,
                        &["--attempt".into(), attempt.to_string()],
                    )?
                    .spawn()
                    .map_err(e)?;
                let (tx, rx) = channel::<(String, Instant)>();
                let stdout = p.stdout.take().expect("piped");
                let pump = std::thread::spawn(move || {
                    for line in BufReader::new(stdout).lines() {
                        match line {
                            Ok(l) => {
                                let _ = tx.send((l, Instant::now()));
                            }
                            Err(x) => {
                                let _ = tx.send((
                                    format!("the output of the writer ended with {x}"),
                                    Instant::now(),
                                ));
                                break;
                            }
                        }
                    }
                });
                let mut w = Watch {
                    activity: 0,
                    phase: -1,
                    ready: false,
                    in_flight: false,
                    failed: false,
                    since: Instant::now(),
                    nanos: last_nanos,
                };
                let deadline = Instant::now() + wait;
                while Instant::now() < deadline
                    && p.try_wait().map_err(e)?.is_none()
                    && !(w.ready && w.phase == target as i64)
                {
                    // every line that is waiting, so that the phase is the one the writer is in now
                    if let Ok((l, at)) = rx.recv_timeout(Duration::from_millis(10)) {
                        self.out.line(&l);
                        w.line(&l, at);
                        while let Ok((l, at)) = rx.try_recv() {
                            self.out.line(&l);
                            w.line(&l, at);
                        }
                    }
                }
                // a moment inside the phase, up to the time it last took
                let span = w.nanos[target];
                let pause = if span > 0 {
                    r.next_long_bound(span as i64) as u64
                } else {
                    0
                };
                park_until(Instant::now() + Duration::from_nanos(pause));
                let alive = p.try_wait().map_err(e)?.is_none();
                let _ = p.kill(); // SIGKILL
                let st = p.wait().map_err(e)?;
                let code = st.code().unwrap_or_else(|| 128 + st.signal().unwrap_or(0));
                let _ = pump.join();
                while let Ok((l, at)) = rx.try_recv() {
                    self.out.line(&l);
                    w.line(&l, at);
                }
                last_nanos = w.nanos;
                total += 1;
                let killed = alive && code == 128 + 9 && w.ready;
                if !w.ready {
                    open_failures += 1;
                }
                if !killed || w.failed {
                    writer_failures += 1;
                }
                if killed && w.phase >= 0 {
                    landed[w.phase as usize] += 1;
                }
                self.out.line(&format!(
                    "KILL attempt={attempt} target={} landed={} exit={code} checkpointInFlight={}",
                    PHASES[target],
                    if w.phase < 0 {
                        "none"
                    } else {
                        PHASES[w.phase as usize]
                    },
                    w.in_flight
                ));
                let mut v = self
                    .command(
                        "verify",
                        run_dir,
                        &["--in-flight".into(), w.in_flight.to_string()],
                    )?
                    .spawn()
                    .map_err(e)?;
                let mut found = None;
                for line in BufReader::new(v.stdout.take().expect("piped")).lines() {
                    let line = line.unwrap_or_default();
                    self.out.line(&line);
                    if line.starts_with("VERIFY ") {
                        found = Some(fields(&line));
                    }
                }
                let verified = v.wait().map_err(e)?.code().unwrap_or(-1);
                let Some(f) = found else {
                    open_failures += 1;
                    break;
                };
                let n = |k: &str| f.get(k).and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
                lost += n("lost");
                resurrected += n("resurrected");
                wrong += n("wrongVector");
                size_delta += n("sizeDelta");
                if f.get("rebuilt").is_some_and(|x| x == "true") {
                    open_failures += 1;
                }
                if f.get("failures").is_some_and(|x| x != "0") {
                    writer_failures += 1;
                }
                if verified != 0 || writer_failures > 0 {
                    break; // what is on disk or in the state file cannot be the base of another writer
                }
                attempt += 1;
            }
            let sum = landed.iter().sum::<usize>();
            self.take(&format!(
                "GATE gate=crash check=killsInAPhase value={sum} op=>= bar={min} status={}",
                if sum >= min { "PASS" } else { "FAIL" }
            ));
            for i in 0..3 {
                self.take(&format!(
                    "GATE gate=crash check=killsDuring-{} value={} op=>= bar={per_phase} status={}",
                    PHASES[i],
                    landed[i],
                    if landed[i] >= per_phase {
                        "PASS"
                    } else {
                        "FAIL"
                    }
                ));
            }
            let names = [
                "lost",
                "resurrected",
                "wrongVector",
                "sizeDelta",
                "openFailures",
                "writerFailures",
            ];
            let values = [
                lost,
                resurrected,
                wrong,
                size_delta,
                open_failures,
                writer_failures,
            ];
            for (nm, v) in names.iter().zip(values) {
                self.take(&format!(
                    "GATE gate=crash check={nm} value={v} op=<= bar=0 status={}",
                    if v == 0 { "PASS" } else { "FAIL" }
                ));
            }
            self.out.line(&format!("CRASH kills={total}"));
            Ok(())
        }
    }

    /// the machine, the build, and the options of the run (the lines of `MergeGenerations.machine` of the Java program)
    fn machine(out: &mut Out, o: &HashMap<String, String>) {
        out.line(&format!(
            "RUN started={} host={}",
            utc_of(SystemTime::now()),
            o["host-label"]
        ));
        let commit = fs::read_to_string(format!("{}/COMMIT", o["repo"]))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "unknown".into());
        out.line(&format!("COMMIT sha={commit}"));
        let cpu = read_lines("/proc/cpuinfo")
            .into_iter()
            .find(|l| l.starts_with("model name"))
            .and_then(|l| l.split(':').nth(1).map(|x| x.trim().to_string()))
            .unwrap_or_else(|| "unknown".into());
        let allowed = read_lines("/proc/self/status")
            .into_iter()
            .find_map(|l| {
                l.strip_prefix("Cpus_allowed_list:")
                    .map(|x| x.trim().to_string())
            })
            .unwrap_or_else(|| "unknown".into());
        out.line(&format!("CPU model=\"{cpu}\" cpusAllowedList={allowed}"));
        let first = |p: &str| {
            read_lines(p)
                .into_iter()
                .next()
                .unwrap_or_else(|| "unknown".into())
        };
        out.line(&format!(
            "CPUFREQ governor={} noTurbo={}",
            first("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor"),
            first("/sys/devices/system/cpu/intel_pstate/no_turbo")
        ));
        let mem = |k: &str| {
            read_lines("/proc/meminfo")
                .into_iter()
                .find_map(|l| {
                    l.strip_prefix(k)
                        .and_then(|r| r.strip_prefix(':'))
                        .map(|x| x.trim().trim_end_matches("kB").trim().to_string())
                })
                .unwrap_or_else(|| "unknown".into())
        };
        out.line(&format!(
            "RAM totalKiB={} availableKiB={}",
            mem("MemTotal"),
            mem("MemAvailable")
        ));
        out.line(&format!(
            "BUILD runtime=rust crate=tiervec version={} profile={} debugAssertions={} (no JVM: JDK, JVM and VECTORAPI lines do not exist; memory is the resident set)",
            env!("CARGO_PKG_VERSION"),
            if cfg!(debug_assertions) { "debug" } else { "release" },
            cfg!(debug_assertions)
        ));
        let mut keys: Vec<_> = o.iter().collect();
        keys.sort();
        out.line(&format!("PARAMS {}", pairs(keys)));
    }

    // ------------------------------------------------------------------------------------------------ main

    pub fn main() -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        ExitCode::from(run_args(&args) as u8)
    }

    pub fn run_args(args: &[String]) -> i32 {
        let command = args.first().cloned().unwrap_or_default();
        match dispatch(&command, args) {
            Ok(code) => code,
            Err(m) if m.starts_with("usage: ") => {
                eprintln!("{}", &m[7..]);
                2
            }
            Err(m) => {
                say(format!("FAIL {m}"));
                3
            }
        }
    }

    fn dispatch(command: &str, args: &[String]) -> Res<i32> {
        let mut o: HashMap<String, String> = OPTIONS
            .iter()
            .map(|k| {
                let d = match *k {
                    "n" | "threads" | "attempt" | "only-run" | "memory-budget-gb" | "merge-fan" => {
                        "0"
                    }
                    "mode" => "gate",
                    "repo" => ".",
                    "in-flight" => "false",
                    _ => "",
                };
                (k.to_string(), d.to_string())
            })
            .collect();
        let mut i = 1;
        while i < args.len() {
            let key = args[i].strip_prefix("--").filter(|k| OPTIONS.contains(k));
            match (key, args.get(i + 1)) {
                (Some(k), Some(v)) => {
                    o.insert(k.to_string(), v.clone());
                }
                _ => {
                    return Err(format!(
                        "usage: bad option {} (options are --key value pairs: {OPTIONS:?}; gate runs on the library's defaults and takes no --set)",
                        args[i]
                    ));
                }
            }
            i += 2;
        }
        let usage = |m: String| format!("usage: {m}");
        match command {
            "gate" | "run" | "reopen" | "writer" | "verify" => {}
            _ => {
                return Err(usage(format!(
                    "the first argument is gate, not '{command}' (gen and study are not ported)"
                )));
            }
        }
        let s = Setup::new(o).map_err(|m| if command == "gate" { usage(m) } else { m })?;
        match command {
            "gate" => {
                let mut d = Driver {
                    s: &s,
                    args: args[1..].to_vec(),
                    rows: vec![],
                    status: BTreeMap::new(),
                    out: Out {
                        f: File::open("/dev/null").map_err(e)?,
                    },
                    run: 0,
                };
                d.drive()
                    .map_err(|m| if m.starts_with("--") { usage(m) } else { m })
            }
            "run" => s.run(),
            "reopen" => s.reopen(),
            "writer" => s.writer(),
            _ => s.verify(),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// the entry of the child processes of the tiny test: the driver runs the test binary with this test and the arguments in the environment
        #[test]
        fn child_entry() {
            let Ok(a) = std::env::var("SCALE_GATE_ARGS") else {
                return;
            };
            let args: Vec<String> = a.split('\u{1f}').map(str::to_string).collect();
            let code = run_args(&args);
            std::process::exit(code);
        }

        fn fbin(path: &Path, rows: usize, dim: usize, seed: u64) {
            let mut b = Vec::new();
            b.extend_from_slice(&(rows as u32).to_le_bytes());
            b.extend_from_slice(&(dim as u32).to_le_bytes());
            let mut r = Splittable(seed);
            for _ in 0..rows {
                let mut v: Vec<f32> = (0..dim)
                    .map(|_| (r.next_int_bound(2001) - 1000) as f32 / 1000.0)
                    .collect();
                let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
                v.iter_mut().for_each(|x| *x /= n);
                for x in v {
                    b.extend_from_slice(&x.to_le_bytes());
                }
            }
            fs::write(path, b).unwrap();
        }

        #[test]
        fn residency_skips_a_file_that_was_removed_after_the_listing_and_names_other_failures() {
            let dir =
                std::env::temp_dir().join(format!("scale-gate-residency-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let kept = dir.join("seg-000001.tvs");
            let gone = dir.join("seg-000002.tvs");
            fs::write(&kept, [7u8; 100]).unwrap();
            fs::write(&gone, [7u8; 50]).unwrap();
            let listed = files_in(&dir).unwrap();
            assert_eq!(listed.len(), 2);
            // a merge's cleanup removes the file between the listing and the measurement
            fs::remove_file(&gone).unwrap();
            let (bytes, _) = residency(&listed).expect("a vanished file is not an error");
            assert_eq!(bytes, 100);
            // any other failure names the file
            let blocked = dir.join("not-a-dir").join("x");
            fs::write(dir.join("not-a-dir"), b"f").unwrap();
            let err = residency(std::slice::from_ref(&blocked)).unwrap_err();
            assert!(err.contains(&blocked.display().to_string()), "{err}");
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn splittable_random_is_the_one_of_java() {
            // values of java.util.SplittableRandom(42) on JDK 25: nextInt(10) x5, nextLong(1000) x3, nextInt(2001) x3, nextInt(7000001) x3
            let mut r = Splittable(42);
            assert_eq!(
                (0..5).map(|_| r.next_int_bound(10)).collect::<Vec<_>>(),
                [1, 6, 1, 2, 1]
            );
            assert_eq!(
                (0..3).map(|_| r.next_long_bound(1000)).collect::<Vec<_>>(),
                [531, 462, 954]
            );
            assert_eq!(
                (0..3).map(|_| r.next_int_bound(2001)).collect::<Vec<_>>(),
                [1965, 1593, 1356]
            );
            assert_eq!(
                (0..3)
                    .map(|_| r.next_int_bound(7_000_001))
                    .collect::<Vec<_>>(),
                [2_148_871, 4_239_854, 5_603_591]
            );
            assert_eq!(
                utc_of(UNIX_EPOCH + Duration::from_millis(1_766_000_000_123)),
                "2025-12-17T19:33:20.123Z"
            );
        }

        #[test]
        fn the_gates_run_at_tiny_scale() {
            let dir = std::env::temp_dir().join(format!("scale-gate-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            fbin(&dir.join("base.bin"), 3000, 16, 7);
            fbin(&dir.join("q.bin"), 40, 16, 8);
            // the posted file with the sizes of a tiny run: the same keys, bars that a tiny index can meet, and the write phase in seconds
            let mut p = read_props(
                &Path::new(env!("CARGO_MANIFEST_DIR")).join("../results/321/gates.properties"),
            )
            .unwrap();
            for (k, v) in [
                ("runs", "1"),
                ("queries", "20"),
                ("writes.seconds", "4"),
                ("writes.idleSeconds", "1"),
                ("writes.addsPerSecond", "50"),
                ("writes.deletesPerSecond", "10"),
                ("writes.searchesPerSecond", "50"),
                ("crash.minKills", "2"),
                ("crash.minPerPhase", "0"),
                ("crash.maxAttempts", "3"),
                ("crash.batchRows", "200"),
                ("crash.changeRows", "10"),
                ("crash.phaseWaitSeconds", "5"),
                ("memory.heldRows", "3000"),
                ("restart.maxResidentShare", "1"),
                ("memory.maxInputCachedShare", "1"),
            ] {
                p.insert(k.into(), v.into());
            }
            p.insert("memory.heldGB.16".into(), "1".into());
            let text: String = p.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
            fs::write(dir.join("gates.properties"), text).unwrap();
            let out = dir.join("out");
            let args: Vec<String> = [
                "gate",
                "--data",
                "base.bin",
                "--queries",
                "q.bin",
                "--metric",
                "dot",
                "--n",
                "2600",
                "--memory-budget-gb",
                "1",
                "--only-run",
                "1",
                "--host-label",
                "test",
                "--gates",
                "gates.properties",
                "--threads",
                "2",
            ]
            .iter()
            .map(|x| x.to_string())
            .collect();
            let mut full = args.clone();
            full[2] = dir.join("base.bin").display().to_string();
            full[4] = dir.join("q.bin").display().to_string();
            full[16] = dir.join("gates.properties").display().to_string();
            full.extend(["--dir".into(), out.display().to_string()]);
            let code = run_args(&full);
            let tsv = fs::read_to_string(out.join("gates.tsv")).expect("gates.tsv");
            let result = fs::read_to_string(out.join("result.txt")).expect("result.txt");
            let _ = code; // tiny hosts may miss a timing bar; the correctness checks must pass
            let status = |gate: &str, check: &str| {
                tsv.lines()
                    .map(|l| l.split('\t').collect::<Vec<_>>())
                    .find(|c| c.get(1) == Some(&gate) && c.get(2) == Some(&check))
                    .map(|c| c[6].to_string())
                    .unwrap_or_else(|| panic!("no row {gate} {check} in\n{tsv}"))
            };
            for (g, c) in [
                ("recall", "afterLoad"),
                ("recall", "afterLoadWrongHits"),
                ("recall", "afterChurn"),
                ("recall", "afterChurnWrongHits"),
                ("filtered", "wrongHits@0.5"),
                ("writes", "wrongAnswers"),
                ("writes", "failedSealsOrMerges"),
                ("restart", "rebuilt"),
                ("restart", "changedAnswers"),
                ("crash", "lost"),
                ("crash", "resurrected"),
                ("crash", "wrongVector"),
                ("crash", "sizeDelta"),
                ("crash", "openFailures"),
            ] {
                assert_eq!(status(g, c), "PASS", "{g} {c}\n{tsv}");
            }
            assert!(
                result.contains("SCALEGATE-SUMMARY mode=gate bars=custom rows=2600 dim=16"),
                "{result}"
            );
            assert!(result.contains("WINDOW") || result.contains("PACED phase=writes"));
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            for p in ["load", "search", "churn", "writes"] {
                let want = format!("ALLOC kind=glibc phase={p} inUseGiB=");
                assert!(result.contains(&want), "{want}\n{result}");
            }
            if std::env::var_os("SCALE_GATE_KEEP").is_some() {
                eprintln!("kept {}", dir.display());
            } else {
                let _ = fs::remove_dir_all(&dir);
            }
        }
    }
}
