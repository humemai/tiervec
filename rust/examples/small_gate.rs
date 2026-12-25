//! The small-memory release gates of issue #331 for the Rust build: thousands of small collections on one machine, one `TieredIndex` per
//! collection, one `HostEnv` for all, the library's defaults, and no call of `seal_now` except by the crash gate's child. It is the program
//! of the Java `ai.humem.tiervec.SmallMemoryGate` (removed with the Java build, #651; `git show a178fa60^:java/src/bench/java/ai/humem/tiervec/SmallMemoryGate.java`),
//! with the same eleven gates, the same bars (`results/331/bars.properties`, read, never copied into the program), and the same check names.
//! It is not part of the library.
//!
//! ```text
//! cargo build --release --locked --example small_gate
//! small_gate gate --dim 768 --scale 100 --dir EMPTY_DIR [--drop-cache 'SHELL COMMAND'] [--repo REPO_ROOT] [--bars FILE] [--threads 4]
//!     [--memory-budget-gb 48] [--host-timer true|false] [--mixed-seconds 3600] [--kills 20] [--crash-collections 100]
//!     [--no-mixed] [--no-crash] [--host-label NAME]
//! small_gate gate --smoke --dim 128 --dir EMPTY_DIR     # 11 collections, 8 s of mixed load, 3 kills: a check of the program
//! ```
//!
//! `--scale S` is the mix of the issue in steps of 100 collections: 80 of 20 rows, 15 of 200, 4.5 of 2,000, and 0.5 of 20,000 per step, so
//! `--scale 100` is the 10,000 collections of the gate (8,000, 1,500, 450, and 50: 2.36 million rows) and `--scale 10` the rehearsal of
//! 1,000. The scale must be even (4.5 collections do not exist). The Java program used 4 and 1 per step (400 of 2,000 rows and 100 of
//! 20,000: 3.26 million rows), which is not the mix of the issue and not the raw size of its "7.25 GB at 768" (docs/BENCHMARKS.md).
//!
//! What "heap" is here. The Java program read the live heap after full collections. This one counts the bytes that the process has asked of
//! its global allocator and not yet freed (the program installs a counting allocator): the arrays of the segments, the tails, the tasks,
//! the locks, everything the library owns on the heap, exactly, to the byte. Files that the library maps into memory are not on the heap and
//! are not counted, as in Java (a mapped segment's fp32 file is not heap there either). Memory that the allocator keeps from the system
//! after a free is not counted either: the check `peakAnonymousGiB` is the peak of `RssAnon` plus `VmSwap` of the process (sampled every
//! 200 ms), which does count it. The data are generated (clustered unit vectors, seeded, `data=generated` on every result line); their
//! random stream is not that of the JVM (`nextGaussian` of `SplittableRandom` is not ported), so the rows are not the same numbers as the
//! Java rows, only the same construction.
//!
//! Every check prints a line `GATE gate=G check=NAME value=V op=<= bar=B status=PASS|FAIL|NOT-MEASURED|NOT-RUN|REPORTED` as it is made, and
//! `gates.tsv` (`gate check value op bar status note`) and `result.txt` are written to `--dir`. Exit code 0: every check passed; 1: a check
//! failed; 2: a wrong option; 3: nothing failed but a check was not measured or a gate was not run; 4: the program itself failed (a
//! collection did not open, a thread died). A gate that cannot run says so (`NOT-RUN`), and is never counted as passed.

// Unix only (/proc, signals), and not under loom or shuttle, which replace the primitives of the library and remove the merge worker.
#[cfg(all(unix, not(any(loom, shuttle))))]
#[cfg_attr(test, allow(dead_code))]
fn main() -> std::process::ExitCode {
    gate::main()
}

#[cfg(not(all(unix, not(any(loom, shuttle)))))]
fn main() {}

// the parts that the gate programs share (also `scale_gate.rs`)
#[cfg(all(unix, not(any(loom, shuttle))))]
#[path = "gate_common/mod.rs"]
mod gate_common;

#[cfg(all(unix, not(any(loom, shuttle))))]
mod gate {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::collections::{BTreeMap, HashMap, HashSet};
    use std::fs::{self, File, OpenOptions};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::FileExt;
    use std::os::unix::process::ExitStatusExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitCode, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, OnceLock, RwLock, RwLockReadGuard, TryLockError};
    use std::time::{Duration, Instant};

    use tiervec::{
        Batch, Config, Health, Hit, HostEnv, IdVector, Metric, Scratch, SearchParams, TieredIndex,
    };

    use super::gate_common::{Host, Res, Splittable, e, num, read_props, say};

    const POSTED: &str = "results/331/bars.properties";
    const K: usize = 10;
    const ID_BITS: u32 = 20;
    const TOPICS: i32 = 8;
    /// rows of the four sizes of the mix
    const SIZES: [usize; 4] = [20, 200, 2000, 20000];
    /// collections of each size in 10,000 (the issue: 8,000 of 20 rows, 1,500 of 200, 450 of 2,000, and 50 of 20,000)
    const MIX_10K: [usize; 4] = [8000, 1500, 450, 50];
    const SEED: u64 = 331;
    const PASS: &str = "PASS";
    const FAIL: &str = "FAIL";
    const NOT_MEASURED: &str = "NOT-MEASURED";
    const NOT_RUN: &str = "NOT-RUN";
    const REPORTED: &str = "REPORTED";

    /// every key of the bars file that this program reads: a file that lacks one is refused before anything runs
    const BAR_KEYS: [&str; 31] = [
        "closed.maxHeapBytesPerCollection",
        "closed.maxOpenFiles",
        "empty.maxHeapBytes",
        "idle.heapFactor",
        "idle.slackBytes",
        "active.heapFactor",
        "active.slackBytes",
        "memory.heldFactor",
        "memory.slackBytesPerCollection",
        "memory.peakAnonMaxGiB",
        "open.small.p50MaxMs",
        "open.small.p99MaxMs",
        "open.large.p50MaxMs",
        "open.large.p99MaxMs",
        "unload.p50MaxMs",
        "unload.p99MaxMs",
        "recall.min",
        "threads.maxAdded",
        "files.maxPerCollection",
        "mixed.searchesPerSec",
        "mixed.addsPerSec",
        "mixed.deletesPerSec",
        "mixed.activeShare",
        "mixed.searchP50MaxMs",
        "mixed.searchP99MaxMs",
        "mixed.openExtraMs",
        "mixed.addP99MaxMs",
        "mixed.addMaxMs",
        "mixed.failedMaintenance",
        "mixed.operationsDoneMin",
        "crash.minKills",
    ];

    const OPTIONS: [&str; 25] = [
        "dim",
        "scale",
        "threads",
        "memory-budget-gb",
        "drop-cache",
        "dir",
        "bars",
        "repo",
        "host-label",
        "smoke",
        "host-timer",
        "mixed-seconds",
        "kills",
        "crash-collections",
        "no-mixed",
        "no-crash",
        "seed",
        "collections",
        "mode",
        "data",
        "queries",
        "data-name",
        "held-from",
        "allow-short",
        "timer-drain-seconds",
    ];
    const FLAGS: [&str; 4] = ["smoke", "no-mixed", "no-crash", "allow-short"];

    // ------------------------------------------------------------------------------------------------ the heap

    /// The global allocator of this program: the system allocator, and a count of the bytes that are allocated and not yet freed. The count is the
    /// field of the value, so that a test can make an allocator of its own and read a count that no other thread touches (`ALLOC` is the program's).
    pub struct Counting {
        live: AtomicI64,
    }

    impl Counting {
        pub const fn new() -> Counting {
            Counting {
                live: AtomicI64::new(0),
            }
        }

        fn live(&self) -> i64 {
            self.live.load(Ordering::Relaxed)
        }
    }

    // SAFETY: every call is forwarded to the system allocator with the arguments it was given; the count is a side effect only.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            let p = unsafe { System.alloc(l) };
            if !p.is_null() {
                self.live.fetch_add(l.size() as i64, Ordering::Relaxed);
            }
            p
        }

        unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
            let p = unsafe { System.alloc_zeroed(l) };
            if !p.is_null() {
                self.live.fetch_add(l.size() as i64, Ordering::Relaxed);
            }
            p
        }

        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            unsafe { System.dealloc(p, l) };
            self.live.fetch_sub(l.size() as i64, Ordering::Relaxed);
        }

        unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
            let q = unsafe { System.realloc(p, l, new) };
            if !q.is_null() {
                self.live
                    .fetch_add(new as i64 - l.size() as i64, Ordering::Relaxed);
            }
            q
        }
    }

    #[global_allocator]
    static ALLOC: Counting = Counting::new();

    /// The bytes on the heap, once the background tasks of the hosted tiers have settled: two readings 50 ms apart that agree (at most 40 tries).
    fn heap_used() -> i64 {
        std::thread::sleep(Duration::from_millis(100));
        let mut last = ALLOC.live();
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(50));
            let now = ALLOC.live();
            if now == last {
                break;
            }
            last = now;
        }
        ALLOC.live()
    }

    /// Raises the soft limit of open files to the hard limit, as a host that keeps thousands of collections open does (every open collection
    /// holds the lock file of its directory); returns {soft, hard} after the call.
    fn raise_nofile() -> (u64, u64) {
        let mut l = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `l` is a valid rlimit that the calls read and write.
        unsafe {
            if libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) == 0 {
                l.rlim_cur = l.rlim_max;
                libc::setrlimit(libc::RLIMIT_NOFILE, &l);
                libc::getrlimit(libc::RLIMIT_NOFILE, &mut l);
            }
        }
        #[allow(clippy::unnecessary_cast)]
        // the fields are u64 on Linux and a different type on other Unixes
        (l.rlim_cur as u64, l.rlim_max as u64)
    }

    /// The threads of this process (/proc/self/task), or -1.
    fn thread_count() -> i64 {
        fs::read_dir("/proc/self/task").map_or(-1, |d| d.count() as i64)
    }

    /// The open file descriptors of this process that point below `dir`.
    fn fds_under(dir: &Path) -> Res<usize> {
        let real = dir.canonicalize().map_err(e)?;
        let mut n = 0;
        for x in fs::read_dir("/proc/self/fd").map_err(e)? {
            let Ok(x) = x else { continue };
            // the descriptor of the listing itself, or one that closed meanwhile, has no target
            if let Ok(t) = fs::read_link(x.path())
                && t.starts_with(&real)
            {
                n += 1;
            }
        }
        Ok(n)
    }

    /// The peak of the anonymous resident memory and swap of this process, sampled every 200 ms; -1 where /proc does not say.
    fn start_peak_sampler() -> Arc<AtomicI64> {
        let peak = Arc::new(AtomicI64::new(-1));
        let p = Arc::clone(&peak);
        std::thread::Builder::new()
            .name("gate-sampler".into())
            .spawn(move || {
                loop {
                    sample(&p);
                    std::thread::sleep(Duration::from_millis(200));
                }
            })
            .expect("thread");
        peak
    }

    fn sample(peak: &AtomicI64) {
        // one reading of the file, so that RssAnon and VmSwap are of the same moment
        let text = fs::read_to_string("/proc/self/status").unwrap_or_default();
        let field = |key: &str| -> Option<i64> {
            text.lines()
                .find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix(':')))
                .and_then(|r| r.trim().trim_end_matches("kB").trim().parse().ok())
        };
        if let Some(anon) = field("RssAnon") {
            peak.fetch_max(anon + field("VmSwap").unwrap_or(0).max(0), Ordering::AcqRel);
        }
    }

    // ------------------------------------------------------------------------------------------------ the data

    /// The vectors of a published set (`--data`, an `.fbin` file of big-ann-benchmarks: uint32 rows, uint32 dimension, float32 values). Collection
    /// `c` of the mix takes one contiguous slice of the file in collection order, and slices do not overlap. A row that no collection holds
    /// (rows added by the mixed load and the crash gate, the crash gate's own collections, the warm-up) comes from the held-out rows that follow
    /// the last slice, so it is never a row of a collection. Queries are the rows of `--queries` when that file has enough of them, else held-out
    /// rows from the end of the data file (kept out of the rows that the adds take). Rows are read with `pread`, one at a time: the file is not
    /// copied into the process, so neither the heap figures nor the anonymous memory count it (the page cache does not count as anonymous).
    struct Real {
        name: String,
        data: File,
        dim: usize,
        starts: Vec<usize>,
        lens: Vec<usize>,
        held_from: usize,
        pool: usize,
        queries: Option<(File, usize)>,
        tail_from: usize,
        tail: usize,
        queries_from: &'static str,
    }

    static REAL: OnceLock<Real> = OnceLock::new();
    static SMOKE: AtomicBool = AtomicBool::new(false);

    /// held-out queries: the rows at the end of the file, when the query file has fewer than this many rows
    const QUERY_MIN: usize = 2000;
    const TAIL_RESERVE: usize = 5000;
    /// vector keys of the crash gate's own collections: they must not read the slices of the mix
    const CRASH_KEY: usize = 1 << 20;

    fn fbin_layout(path: &Path, dim: usize) -> Res<(File, usize)> {
        let f = File::open(path).map_err(|x| format!("{}: {x}", path.display()))?;
        let mut h = [0u8; 8];
        f.read_exact_at(&mut h, 0)
            .map_err(|x| format!("{}: no header: {x}", path.display()))?;
        let head = u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as u64;
        let d = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
        if d != dim {
            return Err(format!(
                "{}: dimension {d}, the run has --dim {dim}",
                path.display()
            ));
        }
        let size = f.metadata().map_err(e)?.len();
        let whole = (size.saturating_sub(8)) / (dim as u64 * 4);
        Ok((f, head.min(whole) as usize))
    }

    impl Real {
        fn open(
            data: &Path,
            queries: Option<&Path>,
            name: &str,
            dim: usize,
            lens: &[usize],
            held_from: usize,
            allow_short: bool,
        ) -> Res<Real> {
            let (file, rows) = fbin_layout(data, dim)?;
            let total: usize = lens.iter().sum();
            if !lens.is_empty() && rows < total {
                return Err(format!(
                    "{} holds {rows} rows, the run needs {total}: refused",
                    data.display()
                ));
            }
            let mut starts = Vec::with_capacity(lens.len());
            let mut at = 0;
            for l in lens {
                starts.push(at);
                at += l;
            }
            let queries = match queries {
                Some(q) => {
                    let (qf, qn) = fbin_layout(q, dim)?;
                    (qn >= QUERY_MIN).then_some((qf, qn))
                }
                None => None,
            };
            let tail = if queries.is_some() {
                0
            } else {
                TAIL_RESERVE.min(rows / 4)
            };
            let held_from = if lens.is_empty() { held_from } else { total };
            if rows < held_from + tail + 1 {
                return Err(format!(
                    "{} holds {rows} rows: no row is left after the {held_from} rows of the collections and {tail} of queries",
                    data.display()
                ));
            }
            if rows < held_from + tail + 100_000 && !allow_short {
                return Err(format!(
                    "{} holds {rows} rows: after the {held_from} rows of the collections and {tail} of queries, fewer than 100,000 are left to add (--allow-short only for a smoke)",
                    data.display()
                ));
            }
            let pool = rows - held_from - tail;
            Ok(Real {
                name: name.into(),
                data: file,
                dim,
                starts,
                lens: lens.to_vec(),
                held_from,
                pool,
                queries_from: if queries.is_some() {
                    "query-file"
                } else {
                    "held-out-rows"
                },
                queries,
                tail_from: rows - tail,
                tail,
            })
        }

        /// the unit vector of file row `idx` (the index measures by cosine; unit rows make the dot product the cosine)
        fn read(file: &File, hdr: usize, dim: usize, idx: usize) -> Vec<f32> {
            let mut raw = vec![0u8; dim * 4];
            file.read_exact_at(&mut raw, hdr as u64 + idx as u64 * dim as u64 * 4)
                .unwrap_or_else(|x| panic!("reading vector row {idx}: {x}"));
            let mut v: Vec<f32> = raw
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            let n = v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
            if n > 0.0 {
                let inv = (1.0 / n) as f32;
                v.iter_mut().for_each(|x| *x *= inv);
            }
            v
        }

        fn row(&self, c: usize, i: usize) -> Vec<f32> {
            let idx = if c < self.starts.len() && i < self.lens[c] {
                self.starts[c] + i
            } else {
                let off = if c < self.lens.len() {
                    i - self.lens[c]
                } else {
                    i
                };
                self.held_from + (mix3(c as u64, 0, 11) as usize % self.pool + off) % self.pool
            };
            Real::read(&self.data, 8, self.dim, idx)
        }

        fn query(&self, c: usize, j: usize) -> Vec<f32> {
            let m = mix3(c as u64, j as u64, 3) as usize;
            match &self.queries {
                Some((f, n)) => Real::read(f, 8, self.dim, m % n),
                None => Real::read(&self.data, 8, self.dim, self.tail_from + m % self.tail),
            }
        }
    }

    fn data_name() -> &'static str {
        REAL.get().map_or("generated", |r| r.name.as_str())
    }

    /// the data set of a run is the file's folder name unless `--data-name` says
    fn init_real(o: &Opts, dim: usize, lens: &[usize], held_from: usize) -> Res<()> {
        let d = o.get("data", "");
        if d.is_empty() {
            return Ok(());
        }
        let path = PathBuf::from(&d);
        let name = o.get(
            "data-name",
            path.parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("data"),
        );
        let q = o.get("queries", "");
        let r = Real::open(
            &path,
            (!q.is_empty()).then(|| Path::new(&q)),
            &name,
            dim,
            lens,
            held_from,
            o.flag("allow-short"),
        )?;
        info(format!(
            "SMALLGATE-DATA name={} file={} dim={dim} rows={} slices={} heldOutFrom={} heldOutRows={} queries={} data={}",
            r.name,
            path.display(),
            r.tail_from + r.tail,
            r.starts.len(),
            r.held_from,
            r.pool,
            r.queries_from,
            r.name
        ));
        REAL.set(r)
            .map_err(|_| "the data are set twice".to_string())
    }

    fn mix3(a: u64, b: u64, c: u64) -> u64 {
        let mut z = SEED.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(a);
        z = (z ^ (z >> 30))
            .wrapping_mul(0xBF58_476D_1CE4_E5B9)
            .wrapping_add(b);
        z = (z ^ (z >> 27))
            .wrapping_mul(0x94D0_49BB_1331_11EB)
            .wrapping_add(c);
        z ^ (z >> 31)
    }

    fn id(c: usize, i: usize) -> i64 {
        ((c as i64) << ID_BITS) | i as i64
    }

    /// normal numbers from the seeded stream (Box and Muller), two for every two uniform numbers
    struct Gauss {
        r: Splittable,
        spare: Option<f64>,
    }

    impl Gauss {
        fn new(r: Splittable) -> Gauss {
            Gauss { r, spare: None }
        }

        fn next(&mut self) -> f64 {
            if let Some(x) = self.spare.take() {
                return x;
            }
            let u1 = 1.0 - self.r.next_double(); // in (0, 1]
            let u2 = self.r.next_double();
            let radius = (-2.0 * u1.ln()).sqrt();
            let (s, c) = (2.0 * std::f64::consts::PI * u2).sin_cos();
            self.spare = Some(radius * s);
            radius * c
        }
    }

    /// The vector of row `i` of collection `c`: a point around one of 8 topic centres of the collection, as a unit vector.
    fn vec(c: usize, i: usize, dim: usize) -> Vec<f32> {
        if let Some(r) = REAL.get() {
            return r.row(c, i);
        }
        let mut r = Splittable(mix3(c as u64, i as u64, 1));
        let topic = r.next_int_bound(TOPICS);
        let mut g = Gauss::new(r);
        let mut cg = Gauss::new(Splittable(mix3(c as u64, topic as u64, 7)));
        let center: Vec<f64> = (0..dim).map(|_| cg.next()).collect();
        let cn = center.iter().map(|x| x * x).sum::<f64>().sqrt();
        let sd = (dim as f64).sqrt();
        let mut vn = 0.0;
        let mut v: Vec<f32> = center
            .iter()
            .map(|x| {
                let y = x / cn + (0.5 * g.next()) / sd;
                vn += y * y;
                y as f32
            })
            .collect();
        let inv = (1.0 / vn.sqrt()) as f32;
        v.iter_mut().for_each(|x| *x *= inv);
        v
    }

    /// A query: a new point near a random row of collection `c`.
    fn query(c: usize, rows: usize, j: usize, dim: usize) -> Vec<f32> {
        if let Some(r) = REAL.get() {
            return r.query(c, j);
        }
        let mut r = Splittable(mix3(c as u64, j as u64, 3));
        let row = r.next_int_bound(rows as i32) as usize;
        let mut v = vec(c, row, dim);
        let mut g = Gauss::new(r);
        let sd = (dim as f64).sqrt();
        let mut n = 0.0f64;
        for x in v.iter_mut() {
            *x += ((0.2 * g.next()) / sd) as f32;
            n += f64::from(*x) * f64::from(*x);
        }
        let inv = (1.0 / n.sqrt()) as f32;
        v.iter_mut().for_each(|x| *x *= inv);
        v
    }

    /// The ids of the exact top `k` by dot product (the vectors are unit length) over the rows of `flat` (rows of `dim` values), of collection `c`.
    fn exact(c: usize, flat: &[f32], q: &[f32], dim: usize, k: usize) -> Vec<i64> {
        let mut top: Vec<(f64, usize)> = Vec::with_capacity(k + 1);
        for (i, row) in flat.chunks_exact(dim).enumerate() {
            let s: f64 = row
                .iter()
                .zip(q)
                .map(|(a, b)| f64::from(*a) * f64::from(*b))
                .sum();
            if top.len() < k {
                top.push((s, i));
            } else {
                let (worst, w) = top
                    .iter()
                    .enumerate()
                    .min_by(|a, b| a.1.0.total_cmp(&b.1.0))
                    .map(|(w, x)| (x.0, w))
                    .expect("k is above 0");
                if s > worst {
                    top[w] = (s, i);
                }
            }
        }
        top.into_iter().map(|(_, i)| id(c, i)).collect()
    }

    fn overlap(truth: &[i64], hits: &[Hit]) -> f64 {
        if truth.is_empty() {
            return 1.0;
        }
        truth
            .iter()
            .filter(|t| hits.iter().any(|h| h.id == **t))
            .count() as f64
            / truth.len() as f64
    }

    fn shuffle<T>(v: &mut [T], r: &mut Splittable) {
        for i in (1..v.len()).rev() {
            let j = r.next_int_bound(i as i32 + 1) as usize;
            v.swap(i, j);
        }
    }

    /// The collections of each size: the mix of the issue scaled by `scale` (100 gives the 10,000 collections), or the smoke mix.
    fn counts(scale: usize, smoke: bool) -> Res<[usize; 4]> {
        if smoke {
            return Ok([8, 2, 1, 0]);
        }
        if scale == 0 || !scale.is_multiple_of(2) {
            return Err(format!(
                "--scale must be an even number above 0 (steps of 100 collections with 4.5 of the 2,000 rows), not {scale}"
            ));
        }
        Ok(MIX_10K.map(|m| m * scale / 100))
    }

    /// The rows of each collection, in a seeded order.
    fn shape(counts: &[usize; 4]) -> Vec<usize> {
        let mut l: Vec<usize> = Vec::new();
        for (s, n) in counts.iter().enumerate() {
            l.extend(std::iter::repeat_n(SIZES[s], *n));
        }
        shuffle(&mut l, &mut Splittable(SEED));
        l
    }

    fn size_class(rows: usize) -> usize {
        SIZES
            .iter()
            .position(|s| *s == rows)
            .expect("a size of the mix")
    }

    /// The `p` quantile of a sorted list by the nearest rank, or NaN when it is empty.
    fn percentile(sorted: &[u64], p: f64) -> f64 {
        if sorted.is_empty() {
            return f64::NAN;
        }
        let k = (p * sorted.len() as f64).ceil() as i64 - 1;
        sorted[k.clamp(0, sorted.len() as i64 - 1) as usize] as f64
    }

    fn sorted(mut v: Vec<u64>) -> Vec<u64> {
        v.sort_unstable();
        v
    }

    fn tier_dir(root: &Path, c: usize) -> PathBuf {
        root.join(format!("t{c:05}"))
    }

    // ------------------------------------------------------------------------------------------------ bars and results

    struct Bars(BTreeMap<String, String>);

    impl Bars {
        fn read(path: &Path) -> Res<Bars> {
            let m = read_props(path)?;
            for k in BAR_KEYS {
                if !m.contains_key(k) {
                    return Err(format!("the bars file {} has no key {k}", path.display()));
                }
            }
            for k in BAR_KEYS {
                match m[k].parse::<f64>() {
                    Ok(v) if v.is_finite() => {}
                    _ => {
                        return Err(format!(
                            "the bar {k} of {} is not a finite number: {}",
                            path.display(),
                            m[k]
                        ));
                    }
                }
            }
            for k in [
                "mixed.searchesPerSec",
                "mixed.addsPerSec",
                "mixed.deletesPerSec",
            ] {
                if m[k].parse::<f64>().is_ok_and(|v| v <= 0.0) {
                    return Err(format!("the bar {k} of {} must be above 0", path.display()));
                }
            }
            Ok(Bars(m))
        }

        fn d(&self, key: &str) -> f64 {
            self.0[key]
                .parse()
                .unwrap_or_else(|_| panic!("the bar {key} is not a number"))
        }
    }

    struct Check {
        gate: String,
        name: String,
        value: String,
        op: &'static str,
        bar: String,
        status: &'static str,
        note: String,
    }

    static CHECKS: Mutex<Vec<Check>> = Mutex::new(Vec::new());
    static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// a line of the result besides the checks: printed now, and kept for `result.txt`
    fn info(line: String) {
        let line = if line.contains(" data=") {
            line
        } else {
            format!("{line} data={}", data_name())
        };
        say(&line);
        LINES.lock().unwrap().push(line);
    }

    fn push(c: Check) {
        say(format!(
            "GATE gate={} check={} value={} op={} bar={} status={}{} data={}",
            c.gate,
            c.name,
            c.value,
            c.op,
            c.bar,
            c.status,
            if c.note.is_empty() {
                String::new()
            } else {
                format!(" note={}", c.note.replace(' ', "_"))
            },
            data_name()
        ));
        CHECKS.lock().unwrap().push(c);
    }

    /// the value as the shortest text that reads back as the same number, so that a reader of the file reaches the verdict that the program did
    fn exact_text(v: f64) -> String {
        if v.is_nan() {
            "NaN".into()
        } else if v == v.round() && v.abs() < 1e15 {
            format!("{}", v as i64)
        } else {
            format!("{v}")
        }
    }

    fn check(gate: &str, name: &str, value: f64, op: &'static str, bar: f64) {
        // a smoke judges the plumbing (rows, counts, bytes, kills), not the clock of a host that may be busy: its timing bars are reported, with the bar and the
        // value in the row, and never fail it. A run that is not a smoke keeps every bar.
        let smoke_timing = SMOKE.load(Ordering::Acquire) && is_timing(name);
        let ok = !value.is_nan()
            && if op == "<=" {
                value <= bar
            } else {
                value >= bar
            };
        push(Check {
            gate: gate.into(),
            name: name.into(),
            value: exact_text(value),
            op,
            bar: exact_text(bar),
            status: if smoke_timing {
                REPORTED
            } else if ok {
                PASS
            } else {
                FAIL
            },
            note: if smoke_timing {
                "smoke:_timing_reported_only".into()
            } else {
                String::new()
            },
        });
    }

    /// a bar of time or of pace (a check of milliseconds, or of operations done of offered)
    fn is_timing(name: &str) -> bool {
        name.contains("Ms") || name.contains("DoneOfOffered")
    }

    /// a check that passes when value <= bar
    fn le(gate: &str, name: &str, value: f64, bar: f64) {
        check(gate, name, value, "<=", bar);
    }

    /// a check that passes when value >= bar
    fn ge(gate: &str, name: &str, value: f64, bar: f64) {
        check(gate, name, value, ">=", bar);
    }

    /// a check that did not run, was not measured, or has no bar
    fn note(gate: &str, name: &str, value: f64, why: &str, status: &'static str) {
        push(Check {
            gate: gate.into(),
            name: name.into(),
            value: num(value),
            op: "none",
            bar: "NaN".into(),
            status,
            note: why.into(),
        });
    }

    /// 0 when every check passed, 1 when one failed, 3 when none failed and one did not run or was not measured; writes the files when `dir` is given
    fn finish(dir: Option<&Path>, harness_error: bool) -> Res<i32> {
        let checks = CHECKS.lock().unwrap();
        let (mut failed, mut missing) = (0, 0);
        let mut tsv = String::from("gate\tcheck\tvalue\top\tbar\tstatus\tnote\n");
        for c in checks.iter() {
            tsv.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                c.gate, c.name, c.value, c.op, c.bar, c.status, c.note
            ));
            match c.status {
                FAIL => failed += 1,
                PASS | REPORTED => {}
                _ => missing += 1,
            }
        }
        // data that the program made up are a rehearsal: the gate is run on the published vectors, and a rehearsal never counts as passed
        let rehearsal = data_name() == "generated" && !SMOKE.load(Ordering::Acquire);
        if rehearsal {
            missing += 1;
        }
        let verdict = if harness_error {
            "ERROR"
        } else if failed > 0 {
            "FAIL"
        } else if missing > 0 {
            "INCOMPLETE"
        } else {
            "PASS"
        };
        if rehearsal {
            info(
                "SMALLGATE-NOTE generated data: a rehearsal, not the gate (use --data)".to_string(),
            );
        }
        let summary = format!(
            "SMALLGATE-SUMMARY checks={} failed={failed} notMeasuredOrNotRun={missing} verdict={verdict} data={}",
            checks.len(),
            data_name()
        );
        say(&summary);
        if let Some(d) = dir {
            fs::write(d.join("gates.tsv"), tsv).map_err(e)?;
            let mut text = LINES.lock().unwrap().join("\n");
            text.push('\n');
            text.push_str(&summary);
            text.push('\n');
            fs::write(d.join("result.txt"), text).map_err(e)?;
        }
        Ok(if failed > 0 {
            1
        } else if missing > 0 {
            3
        } else {
            0
        })
    }

    // ------------------------------------------------------------------------------------------------ options

    struct Opts(HashMap<String, String>);

    impl Opts {
        fn parse(args: &[String]) -> Result<Opts, String> {
            let mut m = HashMap::new();
            let mut i = 0;
            while i < args.len() {
                let Some(k) = args[i].strip_prefix("--") else {
                    return Err(format!("not an option: {}", args[i]));
                };
                if !OPTIONS.contains(&k) {
                    return Err(format!("unknown option --{k}"));
                }
                if FLAGS.contains(&k) {
                    m.insert(k.to_string(), "true".to_string());
                    i += 1;
                } else if let Some(v) = args.get(i + 1) {
                    m.insert(k.to_string(), v.clone());
                    i += 2;
                } else {
                    return Err(format!("option {} needs a value", args[i]));
                }
            }
            Ok(Opts(m))
        }

        fn get(&self, k: &str, def: &str) -> String {
            self.0.get(k).cloned().unwrap_or_else(|| def.to_string())
        }

        fn num<T: std::str::FromStr>(&self, k: &str, def: &str) -> Result<T, String> {
            self.get(k, def)
                .parse()
                .map_err(|_| format!("--{k} is not a number: {}", self.get(k, def)))
        }

        fn flag(&self, k: &str) -> bool {
            self.0.contains_key(k)
        }
    }

    // ------------------------------------------------------------------------------------------------ the tiers

    /// A tier that runs on the host is shared (`shared()`): without it the tier cannot hand itself to the host's tasks, and no seal ever runs.
    type Tier = Arc<TieredIndex>;

    fn open(dir: &Path, cfg: &Config, env: &Arc<dyn HostEnv>) -> Res<Tier> {
        TieredIndex::open_in(dir, cfg.clone(), Arc::clone(env))
            .map(TieredIndex::shared)
            .map_err(|x| format!("open {}: {x}", dir.display()))
    }

    fn create(dim: usize, cfg: &Config, env: &Arc<dyn HostEnv>) -> Res<Tier> {
        TieredIndex::create_in(dim, Metric::Cosine, cfg.clone(), Arc::clone(env))
            .map(TieredIndex::shared)
            .map_err(e)
    }

    fn idle(t: &TieredIndex, what: &str) -> Res<()> {
        let start = Instant::now();
        // a host without a timer (`--host-timer false`) is the one that calls `maintain()`; with one it does nothing that the tier did not ask for
        t.maintain();
        while !t.await_idle(Duration::from_secs(10)) {
            t.maintain();
            let st = t.stats();
            say(format!(
                "WAIT {what} seconds={} seals={} merges={} tail={} segments={} failures={} health={:?} lastError={:?}",
                start.elapsed().as_secs(),
                st.seals,
                st.merges,
                st.tail_size,
                st.segments,
                st.failures,
                t.health(),
                t.last_error()
            ));
            if start.elapsed() > Duration::from_secs(600) {
                return Err(format!("{what} did not become idle"));
            }
        }
        Ok(())
    }

    fn params(cfg: &Config) -> SearchParams<'static> {
        // the parameters of `TieredIndex::default_params`, made once from the settings that the tiers were given (that call takes the write lock)
        SearchParams::new(K, cfg.graph.ef_search as usize)
            .compact_ef(cfg.compact_ef_search as usize)
    }

    fn search(t: &TieredIndex, q: &[f32], p: &SearchParams<'_>, sc: &mut Scratch) -> Res<Vec<Hit>> {
        t.search(q, p, sc).map_err(e)
    }

    /// adds `rows` rows with the ids of collection `c`, and the vectors of key `vk` (the crash gate's collections use a key of their own)
    fn build(t: &TieredIndex, c: usize, vk: usize, rows: usize, dim: usize) -> Res<()> {
        let mut adds: Vec<IdVector> = Vec::with_capacity(500);
        for i in 0..rows {
            adds.push(IdVector {
                id: id(c, i),
                v: vec(vk, i, dim),
            });
            if adds.len() == 500 || i + 1 == rows {
                t.apply(&Batch::new(std::mem::take(&mut adds), Vec::new()))
                    .map_err(e)?;
            }
        }
        idle(t, &format!("tier {c}"))
    }

    fn metric(t: &TieredIndex, name: &str) -> u64 {
        t.metrics()
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(0, |(_, v)| *v)
    }

    fn us(a: Instant) -> u64 {
        a.elapsed().as_micros() as u64
    }

    // ------------------------------------------------------------------------------------------------ the gates

    fn run_gates(o: &Opts, root: &Path, bars: &Bars) -> Res<()> {
        let dim: usize = o.num("dim", "768")?;
        let scale: usize = o.num("scale", "2")?;
        let smoke = o.flag("smoke");
        SMOKE.store(smoke, Ordering::Release);
        let threads: usize = o.num("threads", "4")?;
        if threads == 0 {
            return Err("--threads must be at least 1".into());
        }
        let budget_gib: f64 = o.num("memory-budget-gb", "48")?;
        let drop_cmd = o.get("drop-cache", "");
        let host_timer = o.get("host-timer", "true") != "false";
        let per_class = counts(scale, smoke)?;
        let rows = shape(&per_class);
        let n = rows.len();
        let total_rows: usize = rows.iter().sum();
        init_real(o, dim, &rows, 0)?;
        let data = root.join("data");
        fs::create_dir_all(&data).map_err(e)?;
        let host = Host::with_timers(
            (budget_gib * (1u64 << 30) as f64) as u64,
            threads,
            host_timer,
        );
        let env: Arc<dyn HostEnv> = host.clone();
        let cfg = Config::defaults();
        let p = params(&cfg);
        info(format!(
            "SMALLGATE-START dim={dim} collections={n} rows={total_rows} perSize={per_class:?} data={} hostTimer={host_timer} host={} heap=allocator-count smoke={smoke}",
            data_name(),
            o.get("host-label", "unlabelled")
        ));
        let (soft, hard) = raise_nofile();
        info(format!("SMALLGATE-NOFILE soft={soft} hard={hard}"));
        let peak = start_peak_sampler();

        // the paths of every gate below ran once, so that the baseline holds what they leave on the heap for good (thread-local state, lazy statics)
        for r in [30usize, 1200] {
            let d = root.join(format!("warm{r}"));
            let t = create(dim, &cfg, &env)?;
            build(&t, n, n, r, dim)?;
            let mut sc = Scratch::new();
            search(&t, &vec(n, 1, dim), &p, &mut sc)?;
            t.checkpoint(&d).map_err(e)?;
            t.close();
            drop(t);
            let u = open(&d, &cfg, &env)?;
            search(&u, &vec(n, 2, dim), &p, &mut sc)?;
            u.checkpoint(&d).map_err(e)?;
            u.close();
            drop(u);
            fs::remove_dir_all(&d).map_err(e)?;
        }
        std::thread::sleep(Duration::from_millis(500));
        let heap0 = heap_used();
        let threads0 = thread_count();

        // gate 2: an empty open collection
        say("PHASE empty");
        let ne = n.min(1000);
        let mut empty = Vec::with_capacity(ne);
        for _ in 0..ne {
            empty.push(create(dim, &cfg, &env)?);
        }
        let heap_empty = heap_used();
        for t in &empty {
            t.close();
        }
        drop(empty);
        le(
            "2",
            "emptyHeapBytesPerCollection",
            (heap_empty - heap0) as f64 / ne as f64,
            bars.d("empty.maxHeapBytes"),
        );

        // build every collection, checkpoint it, close it
        say("PHASE build");
        let t0 = Instant::now();
        let half = n / 2;
        let mut heap_half = -1;
        for (c, &r) in rows.iter().enumerate() {
            let t = create(dim, &cfg, &env)?;
            build(&t, c, c, r, dim)?;
            t.checkpoint(tier_dir(&data, c)).map_err(e)?;
            t.close();
            drop(t);
            if c + 1 == half && half >= 1 {
                heap_half = heap_used();
            }
        }
        info(format!(
            "SMALLGATE-BUILD seconds={:.1}",
            t0.elapsed().as_secs_f64()
        ));
        let heap_closed = heap_used();
        // a closed collection leaves what a task of the host's timer holds (the library asks for a seal by age, 60 s, and the task holds a
        // `Weak` of the tier, which keeps the memory of the tier struct): the number of tasks that wait is the part of the figure that is not ours
        info(format!(
            "SMALLGATE-TIMERS pending={} closed={n}",
            host.pending_timers()
        ));
        let drain: u64 = o.num("timer-drain-seconds", "0")?;
        let mut drained = None;
        if drain > 0 {
            // a diagnosis, not a gate: after the tasks of the timer have run, the tiers they pointed at are gone for good
            std::thread::sleep(Duration::from_secs(drain));
            let after = heap_used();
            info(format!(
                "SMALLGATE-TIMERS-DRAINED waitedSeconds={drain} pending={} heapBytesPerClosedCollectionBefore={:.1} after={:.1}",
                host.pending_timers(),
                (heap_closed - heap0) as f64 / n as f64,
                (after - heap0) as f64 / n as f64
            ));
            drained = Some(after);
        }
        // the slope over the second half: what one more closed collection leaves behind, without the one-off state of the first that the
        // baseline does not hold
        let per_closed = if heap_half >= 0 && n > half {
            (heap_closed - heap_half) as f64 / (n - half) as f64
        } else {
            (heap_closed - heap0) as f64 / n as f64
        };
        if smoke {
            // a figure per collection over 11 collections divides the fixed cost of the process by 11: a smoke is not a measurement of it
            note(
                "1",
                "closedHeapBytesPerCollection",
                per_closed,
                "smoke:_a_few_collections,_reported_only",
                REPORTED,
            );
        } else {
            le(
                "1",
                "closedHeapBytesPerCollection",
                per_closed,
                bars.d("closed.maxHeapBytesPerCollection"),
            );
        }
        le(
            "1",
            "openFilesAfterClose",
            fds_under(&data)? as f64,
            bars.d("closed.maxOpenFiles"),
        );
        // gate 5 starts from the heap that the closed collections leave once the diagnosis has waited for the timer (the same value when it did not)
        let heap_closed = drained.unwrap_or(heap_closed);

        // gates 3 and 5: every collection open and idle
        say("PHASE idle");
        let mut tiers: Vec<Option<Tier>> = (0..n).map(|_| None).collect();
        let mut idle_avg = [0.0f64; 4];
        let (mut idle_sum, mut bar_sum) = (0.0f64, 0.0f64);
        for s in 0..SIZES.len() {
            if per_class[s] == 0 {
                continue;
            }
            let before = heap_used();
            for c in 0..n {
                if rows[c] == SIZES[s] {
                    tiers[c] = Some(open(&tier_dir(&data, c), &cfg, &env)?);
                }
            }
            for c in 0..n {
                if rows[c] == SIZES[s] {
                    idle(tiers[c].as_ref().expect("open"), "an opened tier")?;
                }
            }
            let after = heap_used();
            idle_avg[s] = (after - before) as f64 / per_class[s] as f64;
            let raw = SIZES[s] as f64 * dim as f64 * 4.0;
            let bar = bars.d("idle.heapFactor") * raw + bars.d("idle.slackBytes");
            idle_sum += (after - before) as f64;
            bar_sum += bar * per_class[s] as f64;
            le(
                "3",
                &format!("idleHeapBytes.rows{}", SIZES[s]),
                idle_avg[s],
                bar,
            );
        }
        let heap_open = heap_used();
        let held: f64 = tiers.iter().flatten().map(|t| t.bytes_held() as f64).sum();
        let threads1 = thread_count();
        let fds_open = fds_under(&data)?;
        le("3", "idleHeapBytesAllOpen", idle_sum, bar_sum);
        info(format!(
            "SMALLGATE-HELD collections={n} heapOpenMinusClosedBytes={} bytesHeldSum={}",
            heap_open - heap_closed,
            held as i64
        ));
        le(
            "5",
            "usedHeapOverHeld",
            (heap_open - heap_closed) as f64,
            bars.d("memory.heldFactor") * held
                + bars.d("memory.slackBytesPerCollection") * n as f64,
        );
        if threads0 < 0 || threads1 < 0 {
            note(
                "10",
                "threadsAdded",
                f64::NAN,
                "/proc/self/task cannot be read",
                NOT_MEASURED,
            );
        } else {
            le(
                "10",
                "threadsAdded",
                (threads1 - threads0) as f64,
                bars.d("threads.maxAdded"),
            );
        }
        le(
            "10",
            "openFilesPerCollection",
            fds_open as f64 / n as f64,
            bars.d("files.maxPerCollection"),
        );

        // gate 4: collections that take writes
        say("PHASE active");
        let mut changed = vec![false; n];
        let mut written = vec![0usize; n];
        let mut sc = Scratch::new();
        for s in 0..SIZES.len() {
            if per_class[s] == 0 {
                continue;
            }
            let want = (per_class[s] / 2).clamp(1, 5);
            let pick: Vec<usize> = (0..n).filter(|c| rows[*c] == SIZES[s]).take(want).collect();
            let before = heap_used();
            for &c in &pick {
                let t = tiers[c].as_ref().expect("open");
                let extra = (SIZES[s] / 20).max(1);
                let adds: Vec<IdVector> = (0..extra)
                    .map(|i| IdVector {
                        id: id(c, rows[c] + i),
                        v: vec(c, rows[c] + i, dim),
                    })
                    .collect();
                t.apply(&Batch::new(adds, Vec::new())).map_err(e)?;
                for j in 0..3 {
                    search(t, &query(c, rows[c], j, dim), &p, &mut sc)?;
                }
                idle(t, "a written tier")?;
                changed[c] = true;
                written[c] = extra;
            }
            let after = heap_used();
            let active = idle_avg[s] + (after - before) as f64 / pick.len() as f64;
            let raw = SIZES[s] as f64 * dim as f64 * 4.0;
            le(
                "4",
                &format!("activeHeapBytes.rows{}", SIZES[s]),
                active,
                bars.d("active.heapFactor") * raw + bars.d("active.slackBytes"),
            );
        }

        // gate 9: recall on collections that were not written to, and no hit from another collection
        say("PHASE recall");
        let mut foreign = 0u64;
        for size in SIZES {
            let (mut class_sum, mut class_n, mut taken) = (0.0f64, 0usize, 0usize);
            for c in (0..n).rev() {
                if taken >= 20 {
                    break;
                }
                if rows[c] != size || changed[c] {
                    continue;
                }
                taken += 1;
                // the rows of the collection once, for the exact answers of its five queries
                let flat: Vec<f32> = (0..rows[c]).flat_map(|i| vec(c, i, dim)).collect();
                let t = tiers[c].as_ref().expect("open");
                for j in 0..5 {
                    let q = query(c, rows[c], 10 + j, dim);
                    let h = search(t, &q, &p, &mut sc)?;
                    foreign += h.iter().filter(|x| (x.id >> ID_BITS) as usize != c).count() as u64;
                    class_sum += overlap(&exact(c, &flat, &q, dim, K), &h);
                    class_n += 1;
                }
            }
            if class_n > 0 {
                ge(
                    "9",
                    &format!("recallAt10.rows{}", size),
                    class_sum / class_n as f64,
                    bars.d("recall.min"),
                );
            }
        }
        le("9", "hitsFromOtherCollections", foreign as f64, 0.0);

        // gate 7, unchanged: checkpoint and close of a collection that has not changed since it was opened
        say("PHASE unload");
        let mut unchanged: [Vec<u64>; 4] = Default::default();
        let mut changed_us: [Vec<u64>; 4] = Default::default();
        // the collections that gate 4 wrote 5 percent more rows to: not the "one more vector" of the changed figure
        let mut written_us: [Vec<u64>; 4] = Default::default();
        let mut cold: [Vec<u64>; 4] = Default::default();
        for c in 0..n {
            let t = tiers[c].take().expect("open");
            let a = Instant::now();
            t.checkpoint(tier_dir(&data, c)).map_err(e)?;
            t.close();
            let took = us(a);
            drop(t); // the release of the memory is not part of the unload that the gate times (checkpoint and close)
            let bucket = if changed[c] {
                &mut written_us
            } else {
                &mut unchanged
            };
            bucket[size_class(rows[c])].push(took);
        }

        // gate 6: open and first search with a cold file cache
        say("PHASE cold");
        let mut dropped = false;
        if !drop_cmd.is_empty() {
            let st = Command::new("sh")
                .arg("-c")
                .arg(&drop_cmd)
                .status()
                .map_err(e)?;
            if !st.success() {
                return Err(format!("the cache drop command failed: {drop_cmd}"));
            }
            dropped = true;
        }
        let mut order: Vec<usize> = (0..n).collect();
        shuffle(&mut order, &mut Splittable(SEED + 1));
        for c in order {
            let q = query(c, rows[c], 99, dim);
            let a = Instant::now();
            let t = open(&tier_dir(&data, c), &cfg, &env)?;
            let h = search(&t, &q, &p, &mut sc)?;
            let took = us(a);
            if h.is_empty() {
                return Err(format!("the first search of collection {c} found nothing"));
            }
            tiers[c] = Some(t);
            cold[size_class(rows[c])].push(took);
        }

        // gate 7, changed: add one vector, then checkpoint and close
        for c in 0..n {
            let t = tiers[c].take().expect("open");
            t.add(id(c, 1_000_000), &vec(c, 1_000_000, dim))
                .map_err(e)?;
            let a = Instant::now();
            t.checkpoint(tier_dir(&data, c)).map_err(e)?;
            t.close();
            let took = us(a);
            drop(t);
            changed_us[size_class(rows[c])].push(took);
        }
        for s in 0..SIZES.len() {
            let (u, ch, wr, co) = (
                sorted(std::mem::take(&mut unchanged[s])),
                sorted(std::mem::take(&mut changed_us[s])),
                sorted(std::mem::take(&mut written_us[s])),
                sorted(std::mem::take(&mut cold[s])),
            );
            let large = SIZES[s] >= 20000;
            let sz = format!(".rows{}", SIZES[s]);
            if !co.is_empty() {
                if dropped {
                    le(
                        "6",
                        &format!("coldOpenFirstSearchP50Ms{sz}"),
                        percentile(&co, 0.5) / 1000.0,
                        bars.d(if large {
                            "open.large.p50MaxMs"
                        } else {
                            "open.small.p50MaxMs"
                        }),
                    );
                    le(
                        "6",
                        &format!("coldOpenFirstSearchP99Ms{sz}"),
                        percentile(&co, 0.99) / 1000.0,
                        bars.d(if large {
                            "open.large.p99MaxMs"
                        } else {
                            "open.small.p99MaxMs"
                        }),
                    );
                } else {
                    note(
                        "6",
                        &format!("coldOpenFirstSearchP50Ms{sz}"),
                        percentile(&co, 0.5) / 1000.0,
                        "no --drop-cache command: the file cache was warm",
                        NOT_MEASURED,
                    );
                }
            }
            if !u.is_empty() {
                le(
                    "7",
                    &format!("unloadUnchangedP50Ms{sz}"),
                    percentile(&u, 0.5) / 1000.0,
                    bars.d("unload.p50MaxMs"),
                );
                le(
                    "7",
                    &format!("unloadUnchangedP99Ms{sz}"),
                    percentile(&u, 0.99) / 1000.0,
                    bars.d("unload.p99MaxMs"),
                );
            }
            if !wr.is_empty() {
                le(
                    "7",
                    &format!("unloadWrittenP50Ms{sz}"),
                    percentile(&wr, 0.5) / 1000.0,
                    bars.d("unload.p50MaxMs"),
                );
                le(
                    "7",
                    &format!("unloadWrittenP99Ms{sz}"),
                    percentile(&wr, 0.99) / 1000.0,
                    bars.d("unload.p99MaxMs"),
                );
            }
            if !ch.is_empty() {
                le(
                    "7",
                    &format!("unloadChangedP50Ms{sz}"),
                    percentile(&ch, 0.5) / 1000.0,
                    bars.d("unload.p50MaxMs"),
                );
                le(
                    "7",
                    &format!("unloadChangedP99Ms{sz}"),
                    percentile(&ch, 0.99) / 1000.0,
                    bars.d("unload.p99MaxMs"),
                );
            }
        }

        // gate 8: one hour of mixed load
        if o.flag("no-mixed") {
            note(
                "8",
                "mixedLoadOneHour",
                f64::NAN,
                "skipped by --no-mixed",
                NOT_RUN,
            );
        } else {
            let secs: u64 = o.num("mixed-seconds", if smoke { "8" } else { "3600" })?;
            say("PHASE mixed");
            mixed_load(bars, &data, &rows, dim, &cfg, &env, &written, secs)?;
        }
        sample(&peak);
        let p_kb = peak.load(Ordering::Acquire);
        if p_kb < 0 {
            note(
                "5",
                "peakAnonymousGiB",
                f64::NAN,
                "/proc/self/status has no RssAnon",
                NOT_MEASURED,
            );
        } else {
            le(
                "5",
                "peakAnonymousGiB",
                p_kb as f64 / 1_048_576.0,
                bars.d("memory.peakAnonMaxGiB"),
            );
        }
        drop(env);
        drop(host);

        // gate 11: SIGKILLs across many collections
        if o.flag("no-crash") {
            note(
                "11",
                "crashSafetyManyCollections",
                f64::NAN,
                "skipped by --no-crash",
                NOT_RUN,
            );
        } else {
            say("PHASE crash");
            let kills: usize = o.num("kills", if smoke { "3" } else { "20" })?;
            let ncol: usize = o.num("crash-collections", if smoke { "10" } else { "100" })?;
            crash_gate(
                o,
                bars,
                root,
                dim,
                ncol,
                kills,
                if smoke { (400, 900) } else { (300, 2500) },
                smoke,
            )?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------------------------------------ gate 8: one hour of mixed load

    struct Slot {
        lock: RwLock<Option<Tier>>,
        last_use: AtomicU64,
        open: AtomicBool,
        dirty: AtomicBool,
        /// the rows added after the first load: written by the one writing thread only
        extra: AtomicU32,
    }

    #[derive(Default)]
    struct Lat(Mutex<Vec<u64>>);

    impl Lat {
        fn add(&self, v: u64) {
            self.0.lock().unwrap().push(v);
        }

        fn sorted(&self) -> Vec<u64> {
            sorted(self.0.lock().unwrap().clone())
        }
    }

    struct Mixed<'a> {
        data: &'a Path,
        rows: &'a [usize],
        dim: usize,
        cfg: &'a Config,
        env: &'a Arc<dyn HostEnv>,
        slots: Vec<Slot>,
        act: Vec<usize>,
        rest: Vec<usize>,
        base: Instant,
        open: AtomicI64,
        stop: AtomicBool,
        errors: AtomicU64,
        failed_maintenance: AtomicU64,
        first_error: Mutex<Option<String>>,
        search_warm: Lat,
        search_open_small: Lat,
        search_open_large: Lat,
        add: Lat,
        del: Lat,
        unload: Lat,
        searches: AtomicU64,
        adds: AtomicU64,
        dels: AtomicU64,
        opens: AtomicU64,
        /// operations that ended after the window: their latency counts, "done of offered" does not count them
        late_searches: AtomicU64,
        late_adds: AtomicU64,
        late_dels: AtomicU64,
        /// deletes that found no live row: not counted as deletes
        noop_dels: AtomicU64,
    }

    fn lock_poisoned<T>(r: std::sync::LockResult<T>) -> T {
        r.unwrap_or_else(|p| p.into_inner())
    }

    impl<'a> Mixed<'a> {
        fn fail(&self, what: String) {
            self.errors.fetch_add(1, Ordering::AcqRel);
            let mut f = self.first_error.lock().unwrap();
            if f.is_none() {
                *f = Some(what);
            }
        }

        /// 90 percent of the operations go to the active set, 10 percent to a collection drawn uniformly from the others
        fn pick(&self, r: &mut Splittable, active_share: f64) -> usize {
            if self.rest.is_empty() || r.next_double() < active_share {
                self.act[r.next_int_bound(self.act.len() as i32) as usize]
            } else {
                self.rest[r.next_int_bound(self.rest.len() as i32) as usize]
            }
        }

        /// Returns with the read lock of the slot held and the tier open, and whether this call had to open it.
        fn acquire(&self, c: usize) -> Res<(RwLockReadGuard<'_, Option<Tier>>, bool)> {
            let s = &self.slots[c];
            let mut opened = false;
            loop {
                // a read that has to wait is waiting for an open (a writer holds the slot): its latency holds that open
                let g = match s.lock.try_read() {
                    Ok(g) => g,
                    Err(TryLockError::Poisoned(p)) => p.into_inner(),
                    Err(TryLockError::WouldBlock) => {
                        opened = true;
                        lock_poisoned(s.lock.read())
                    }
                };
                if g.is_some() {
                    return Ok((g, opened));
                }
                drop(g);
                // this call waits for the open, its own or another thread's: either way its latency holds the open
                opened = true;
                let mut w = lock_poisoned(s.lock.write());
                if w.is_none() {
                    *w = Some(open(&tier_dir(self.data, c), self.cfg, self.env)?);
                    s.open.store(true, Ordering::Release);
                    self.open.fetch_add(1, Ordering::AcqRel);
                    self.opens.fetch_add(1, Ordering::AcqRel);
                }
            }
        }

        fn release(&self, c: usize, g: RwLockReadGuard<'_, Option<Tier>>) {
            self.slots[c]
                .last_use
                .store(self.base.elapsed().as_nanos() as u64, Ordering::Release);
            drop(g);
        }

        /// the unloader: keeps at most `limit` collections open and unloads the least recently used one, on its own thread
        fn unloader(&self, limit: i64) {
            while !self.stop.load(Ordering::Acquire) {
                if self.open.load(Ordering::Acquire) <= limit {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                let victim = self
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.open.load(Ordering::Acquire))
                    .min_by_key(|(_, s)| s.last_use.load(Ordering::Acquire))
                    .map(|(c, _)| c);
                let Some(v) = victim else {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                };
                match self.unload_one(v, false) {
                    Ok(true) => {}
                    Ok(false) => std::thread::sleep(Duration::from_millis(1)), // the victim is busy: give it a moment
                    Err(x) => self.fail(x),
                }
            }
        }

        /// `checkpoint` (if it took a write) and `close` of one collection; false when it was busy (`wait` false) or already closed
        fn unload_one(&self, c: usize, wait: bool) -> Res<bool> {
            let s = &self.slots[c];
            let mut w = if wait {
                lock_poisoned(s.lock.write())
            } else {
                match s.lock.try_write() {
                    Ok(g) => g,
                    Err(TryLockError::Poisoned(p)) => p.into_inner(),
                    Err(TryLockError::WouldBlock) => return Ok(false),
                }
            };
            let Some(t) = w.take() else { return Ok(false) };
            self.failed_maintenance.fetch_add(
                metric(&t, "tiervec.failures") + u64::from(t.health() != Health::Ok),
                Ordering::AcqRel,
            );
            let a = Instant::now();
            let r = if s.dirty.load(Ordering::Acquire) {
                t.checkpoint(tier_dir(self.data, c)).map_err(e)
            } else {
                Ok(())
            };
            if let Err(x) = r {
                // the checkpoint failed: the tier still holds the rows that no checkpoint has, so it stays open and dirty (the next unload tries
                // again), and the failure is counted as an error of the run
                *w = Some(t);
                return Err(x);
            }
            t.close();
            self.unload.add(us(a));
            drop(t);
            s.dirty.store(false, Ordering::Release);
            s.open.store(false, Ordering::Release);
            self.open.fetch_sub(1, Ordering::AcqRel);
            Ok(true)
        }

        fn searcher(&self, per_sec: f64, active_share: f64, end: Instant) {
            let p = &params(self.cfg);
            let mut r = Splittable(SEED + 3);
            let mut sc = Scratch::new();
            let period = Duration::from_secs_f64(1.0 / per_sec);
            let start = Instant::now();
            let mut c = self.pick(&mut r, active_share);
            let mut q = query(c, self.rows[c], r.next_int_bound(1000) as usize, self.dim);
            let mut i = 0u32;
            while !self.stop.load(Ordering::Acquire) {
                let due = start + period * i;
                i += 1;
                if due >= end {
                    break;
                }
                sleep_until(due);
                let one = (|| -> Res<()> {
                    let (g, opened) = self.acquire(c)?;
                    let res = g.as_ref().expect("open").search(&q, p, &mut sc).map_err(e);
                    self.release(c, g);
                    res?;
                    let l = us(due);
                    if !opened {
                        self.search_warm.add(l);
                    } else if self.rows[c] >= SIZES[3] {
                        self.search_open_large.add(l);
                    } else {
                        self.search_open_small.add(l);
                    }
                    self.searches.fetch_add(1, Ordering::AcqRel);
                    if Instant::now() > end {
                        self.late_searches.fetch_add(1, Ordering::AcqRel);
                    }
                    Ok(())
                })();
                if let Err(x) = one {
                    self.fail(x);
                }
                c = self.pick(&mut r, active_share);
                q = query(c, self.rows[c], r.next_int_bound(1000) as usize, self.dim);
            }
        }

        fn writer(&self, adds_per_sec: f64, dels_per_sec: f64, active_share: f64, end: Instant) {
            let mut r = Splittable(SEED + 4);
            let add_period = Duration::from_secs_f64(1.0 / adds_per_sec);
            let del_period = Duration::from_secs_f64(1.0 / dels_per_sec);
            let start = Instant::now();
            let (mut ia, mut id_) = (0u32, 0u32);
            // the rows that this thread, the only one that deletes, has deleted: (collection, row)
            let mut gone: HashSet<(usize, usize)> = HashSet::new();
            while !self.stop.load(Ordering::Acquire) {
                // two schedules in one thread: whichever operation is due first goes first, each counted from its own scheduled start
                let (due_add, due_del) = (start + add_period * ia, start + del_period * id_);
                let is_del = due_del < due_add;
                let due = if is_del { due_del } else { due_add };
                if due >= end {
                    break;
                }
                if is_del {
                    id_ += 1;
                } else {
                    ia += 1;
                }
                let c = self.pick(&mut r, active_share);
                let s = &self.slots[c];
                let extra = s.extra.load(Ordering::Acquire) as usize;
                // whether the row is one that the collection should still hold
                let mut expected = false;
                let row = if is_del {
                    // a row that the mixed load added, else one of the first rows; a row that is gone already is passed over, so that the
                    // delete deletes something
                    let drawn = if extra > 0 {
                        self.rows[c] + r.next_int_bound(extra as i32) as usize
                    } else {
                        r.next_int_bound(self.rows[c] as i32) as usize
                    };
                    let live = |row: usize| !gone.contains(&(c, row));
                    let found = live_victim(drawn, self.rows[c], extra, live).or_else(|| {
                        // a draw of its own: one of the added rows would always start this search at the first row
                        let first = r.next_int_bound(self.rows[c] as i32) as usize;
                        live_victim(first, 0, self.rows[c], live)
                    });
                    expected = found.is_some();
                    found.unwrap_or(drawn)
                } else {
                    self.rows[c] + extra
                };
                let rid = id(c, row);
                let v = if is_del {
                    None
                } else {
                    Some(vec(c, self.rows[c] + extra, self.dim))
                };
                sleep_until(due);
                let one = (|| -> Res<()> {
                    let (g, _) = self.acquire(c)?;
                    let t = g.as_ref().expect("open");
                    // Ok(false): a delete that found no row
                    let res = match &v {
                        None => t.delete(rid).map_err(e),
                        Some(v) => t.add(rid, v).map(|()| true).map_err(e),
                    };
                    if matches!(res, Ok(true)) {
                        if !is_del {
                            s.extra.fetch_add(1, Ordering::AcqRel);
                        }
                        s.dirty.store(true, Ordering::Release);
                    }
                    self.release(c, g);
                    if !res? {
                        if expected {
                            return Err(format!(
                                "row {row} of collection {c} was gone before its delete"
                            ));
                        }
                        self.noop_dels.fetch_add(1, Ordering::AcqRel);
                        return Ok(());
                    }
                    let l = us(due);
                    let late = u64::from(Instant::now() > end);
                    if is_del {
                        gone.insert((c, row));
                        self.del.add(l);
                        self.dels.fetch_add(1, Ordering::AcqRel);
                        self.late_dels.fetch_add(late, Ordering::AcqRel);
                    } else {
                        self.add.add(l);
                        self.adds.fetch_add(1, Ordering::AcqRel);
                        self.late_adds.fetch_add(late, Ordering::AcqRel);
                    }
                    Ok(())
                })();
                if let Err(x) = one {
                    self.fail(x);
                }
            }
        }
    }

    /// The first row of `lo..lo + n` that is `live`, looking from `drawn` on and around, or from `lo` when `drawn` is outside; none when no
    /// row is live.
    fn live_victim(
        drawn: usize,
        lo: usize,
        n: usize,
        live: impl Fn(usize) -> bool,
    ) -> Option<usize> {
        let from = if (lo..lo + n).contains(&drawn) {
            drawn - lo
        } else {
            0
        };
        (0..n).map(|k| lo + (from + k) % n).find(|&row| live(row))
    }

    fn sleep_until(due: Instant) {
        loop {
            let now = Instant::now();
            if now >= due {
                return;
            }
            std::thread::sleep(due - now);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn mixed_load(
        bars: &Bars,
        data: &Path,
        rows: &[usize],
        dim: usize,
        cfg: &Config,
        env: &Arc<dyn HostEnv>,
        written: &[usize],
        seconds: u64,
    ) -> Res<()> {
        let active = (rows.len() / 10).max(1);
        let (s_per, a_per, d_per) = (
            bars.d("mixed.searchesPerSec"),
            bars.d("mixed.addsPerSec"),
            bars.d("mixed.deletesPerSec"),
        );
        let share = bars.d("mixed.activeShare");
        let mut perm: Vec<usize> = (0..rows.len()).collect();
        shuffle(&mut perm, &mut Splittable(SEED + 2));
        let m = Mixed {
            data,
            rows,
            dim,
            cfg,
            env,
            slots: (0..rows.len())
                .map(|c| Slot {
                    lock: RwLock::new(None),
                    last_use: AtomicU64::new(0),
                    open: AtomicBool::new(false),
                    dirty: AtomicBool::new(false),
                    // the rows that gate 4 added are in the directory: the mixed load adds after them, and does not replace them
                    extra: AtomicU32::new(written[c] as u32),
                })
                .collect(),
            act: perm[..active].to_vec(),
            rest: perm[active..].to_vec(),
            base: Instant::now(),
            open: AtomicI64::new(0),
            stop: AtomicBool::new(false),
            errors: AtomicU64::new(0),
            failed_maintenance: AtomicU64::new(0),
            first_error: Mutex::new(None),
            search_warm: Lat::default(),
            search_open_small: Lat::default(),
            search_open_large: Lat::default(),
            add: Lat::default(),
            del: Lat::default(),
            unload: Lat::default(),
            searches: AtomicU64::new(0),
            adds: AtomicU64::new(0),
            dels: AtomicU64::new(0),
            opens: AtomicU64::new(0),
            late_searches: AtomicU64::new(0),
            late_adds: AtomicU64::new(0),
            late_dels: AtomicU64::new(0),
            noop_dels: AtomicU64::new(0),
        };
        let end = Instant::now() + Duration::from_secs(seconds);
        std::thread::scope(|sc| {
            let un = sc.spawn(|| m.unloader(active as i64));
            let se = sc.spawn(|| m.searcher(s_per, share, end));
            let wr = sc.spawn(|| m.writer(a_per, d_per, share, end));
            let mut joined = vec![("searcher", se.join()), ("writer", wr.join())];
            m.stop.store(true, Ordering::Release);
            joined.push(("unloader", un.join()));
            for (who, r) in joined {
                if r.is_err() {
                    m.fail(format!("the {who} thread of the mixed load panicked"));
                }
            }
        });
        for c in 0..rows.len() {
            if let Err(x) = m.unload_one(c, true) {
                m.fail(x); // the result is still written
            }
        }
        let (w, os, ol, ad, dl, ul) = (
            m.search_warm.sorted(),
            m.search_open_small.sorted(),
            m.search_open_large.sorted(),
            m.add.sorted(),
            m.del.sorted(),
            m.unload.sorted(),
        );
        info(format!(
            "SMALLGATE-MIXED seconds={seconds} active={active} searches={} adds={} deletes={} opens={} unloads={} errors={} lateSearches={} lateAdds={} lateDeletes={} noopDeletes={}",
            m.searches.load(Ordering::Acquire),
            m.adds.load(Ordering::Acquire),
            m.dels.load(Ordering::Acquire),
            m.opens.load(Ordering::Acquire),
            ul.len(),
            m.errors.load(Ordering::Acquire),
            m.late_searches.load(Ordering::Acquire),
            m.late_adds.load(Ordering::Acquire),
            m.late_dels.load(Ordering::Acquire),
            m.noop_dels.load(Ordering::Acquire)
        ));
        if let Some(x) = m.first_error.lock().unwrap().as_ref() {
            info(format!(
                "SMALLGATE-MIXED-FIRST-ERROR {}",
                x.replace('\n', " ")
            ));
        }
        if !w.is_empty() {
            le(
                "8",
                "mixedSearchOpenP50Ms",
                percentile(&w, 0.5) / 1000.0,
                bars.d("mixed.searchP50MaxMs"),
            );
            le(
                "8",
                "mixedSearchOpenP99Ms",
                percentile(&w, 0.99) / 1000.0,
                bars.d("mixed.searchP99MaxMs"),
            );
        }
        if !os.is_empty() {
            le(
                "8",
                "mixedSearchThatOpensP99Ms.small",
                percentile(&os, 0.99) / 1000.0,
                bars.d("open.small.p99MaxMs") + bars.d("mixed.openExtraMs"),
            );
        }
        if !ol.is_empty() {
            le(
                "8",
                "mixedSearchThatOpensP99Ms.large",
                percentile(&ol, 0.99) / 1000.0,
                bars.d("open.large.p99MaxMs") + bars.d("mixed.openExtraMs"),
            );
        }
        if !ad.is_empty() {
            le(
                "8",
                "mixedAddP99Ms",
                percentile(&ad, 0.99) / 1000.0,
                bars.d("mixed.addP99MaxMs"),
            );
            le(
                "8",
                "mixedAddMaxMs",
                ad[ad.len() - 1] as f64 / 1000.0,
                bars.d("mixed.addMaxMs"),
            );
        }
        if !dl.is_empty() {
            note(
                "8",
                "mixedDeleteP99Ms",
                percentile(&dl, 0.99) / 1000.0,
                "reported, no bar",
                REPORTED,
            );
            le(
                "8",
                "mixedDeleteMaxMs",
                dl[dl.len() - 1] as f64 / 1000.0,
                bars.d("mixed.addMaxMs"),
            );
        }
        if !ul.is_empty() {
            note(
                "8",
                "mixedUnloadP99Ms",
                percentile(&ul, 0.99) / 1000.0,
                "reported, no bar",
                REPORTED,
            );
        }
        le(
            "8",
            "mixedFailedSealsOrMerges",
            m.failed_maintenance.load(Ordering::Acquire) as f64,
            bars.d("mixed.failedMaintenance"),
        );
        le(
            "8",
            "mixedErrors",
            m.errors.load(Ordering::Acquire) as f64,
            0.0,
        );
        let secs = seconds as f64;
        ge(
            "8",
            "mixedSearchesDoneOfOffered",
            (m.searches.load(Ordering::Acquire) - m.late_searches.load(Ordering::Acquire)) as f64
                / (s_per * secs),
            bars.d("mixed.operationsDoneMin"),
        );
        ge(
            "8",
            "mixedAddsDoneOfOffered",
            (m.adds.load(Ordering::Acquire) - m.late_adds.load(Ordering::Acquire)) as f64
                / (a_per * secs),
            bars.d("mixed.operationsDoneMin"),
        );
        ge(
            "8",
            "mixedDeletesDoneOfOffered",
            (m.dels.load(Ordering::Acquire) - m.late_dels.load(Ordering::Acquire)) as f64
                / (d_per * secs),
            bars.d("mixed.operationsDoneMin"),
        );
        Ok(())
    }

    // ------------------------------------------------------------------------------------------------ gate 11: SIGKILLs across many collections

    /// Ledger lines are `c high delHigh`: after a checkpoint of collection `c` returned, ids below `high` were added and the ids `i` below
    /// `del_high` with `i % 5 == 2` were deleted. A record counts only with its newline: a kill can cut the last one.
    fn parse_ledger(content: &str, ncol: usize) -> Vec<[usize; 2]> {
        let mut st = vec![[0usize; 2]; ncol];
        let whole = content.rfind('\n').map_or(0, |i| i + 1);
        for l in content[..whole].split('\n') {
            let p: Vec<&str> = l.trim().split(' ').collect();
            if p.len() != 3 {
                continue; // a line cut by the kill
            }
            if let (Ok(c), Ok(h), Ok(d)) = (p[0].parse::<usize>(), p[1].parse(), p[2].parse())
                && c < ncol
            {
                st[c] = [h, d];
            }
        }
        st
    }

    fn is_deleted_kind(i: usize) -> bool {
        i % 5 == 2
    }

    /// the collections of the crash gate: every fifth is large enough to seal, the others stay in the tail
    fn crash_rows(c: usize) -> usize {
        if c % 5 == 4 { 1500 } else { 50 }
    }

    /// The child of the crash gate: opens collections, adds and deletes, seals the large ones, checkpoints, and unloads, until it is killed. It
    /// appends `collection high delHigh` to the ledger after each checkpoint that returned with rows that no record covered yet.
    fn crash_child(o: &Opts) -> Res<i32> {
        let dim: usize = o.num("dim", "768")?;
        let ncol: usize = o.num("collections", "10")?;
        let seed: u64 = o.num("seed", "1")?;
        init_real(o, dim, &[], o.num("held-from", "0")?)?;
        let dir = PathBuf::from(o.get("dir", ""));
        let ledger_path = dir.join("ledger.log");
        let text = fs::read_to_string(&ledger_path).map_err(e)?;
        let mut st = parse_ledger(&text, ncol);
        let mut r = Splittable(seed);
        let host = Host::new(8 << 30, 2);
        let env: Arc<dyn HostEnv> = host;
        let cfg = Config::defaults();
        let mut open_tiers: Vec<(usize, Tier)> = Vec::new();
        // a record cut by the earlier kill is dropped, so that the next record does not join it
        let whole = text.rfind('\n').map_or(0, |i| i + 1);
        OpenOptions::new()
            .write(true)
            .open(&ledger_path)
            .map_err(e)?
            .set_len(whole as u64)
            .map_err(e)?;
        let mut ledger = OpenOptions::new()
            .append(true)
            .open(&ledger_path)
            .map_err(e)?;
        // per collection the `high` of the rows that were applied and that no record of the ledger covers yet
        let mut pending: Vec<Option<usize>> = vec![None; ncol];
        say("READY");
        loop {
            let c = r.next_int_bound(ncol as i32) as usize;
            let at = match open_tiers.iter().position(|(k, _)| *k == c) {
                Some(at) => at,
                None => {
                    open_tiers.push((c, open(&tier_dir(&dir, c), &cfg, &env)?));
                    open_tiers.len() - 1
                }
            };
            let action = r.next_int_bound(10);
            let high = st[c][0].max(crash_rows(c));
            let del_high = st[c][1];
            let t = &open_tiers[at].1;
            if action < 8 {
                let nh = high + 10;
                let adds: Vec<IdVector> = (high..nh)
                    .map(|i| IdVector {
                        id: id(c, i),
                        v: vec(CRASH_KEY + c, i, dim),
                    })
                    .collect();
                let dels: Vec<i64> = (del_high..nh)
                    .filter(|i| is_deleted_kind(*i))
                    .map(|i| id(c, i))
                    .collect();
                t.apply(&Batch::new(adds, dels)).map_err(e)?;
                pending[c] = Some(nh);
                if action < 6 {
                    if crash_rows(c) >= 1000 && r.next_int_bound(4) == 0 {
                        t.seal_now().map_err(e)?;
                    }
                    t.checkpoint(tier_dir(&dir, c)).map_err(e)?;
                    record(&mut ledger, &mut st, &mut pending, c)?;
                }
            } else {
                t.checkpoint(tier_dir(&dir, c)).map_err(e)?;
                record(&mut ledger, &mut st, &mut pending, c)?;
                t.close();
                open_tiers.remove(at);
            }
            while open_tiers.len() > 12 {
                let (victim, v) = open_tiers.remove(0);
                v.checkpoint(tier_dir(&dir, victim)).map_err(e)?;
                record(&mut ledger, &mut st, &mut pending, victim)?;
                v.close();
            }
        }
    }

    /// After a checkpoint of collection `c` returned: the rows that it covers and no record did, if any, go into the ledger.
    fn record(
        ledger: &mut impl Write,
        st: &mut [[usize; 2]],
        pending: &mut [Option<usize>],
        c: usize,
    ) -> Res<()> {
        if let Some(nh) = pending[c].take() {
            ledger
                .write_all(format!("{c} {nh} {nh}\n").as_bytes())
                .map_err(e)?;
            st[c] = [nh, nh];
        }
        Ok(())
    }

    /// Whether `t` holds `rid`. The crate has no lookup of an id, so this is a search that allows that id alone and scans exactly (the
    /// sample of the scan-first plan is taken before any walk, and every share is at or below 1).
    fn holds(t: &Tier, rid: i64, q: &[f32], sc: &mut Scratch) -> Res<bool> {
        let only = |x: i64| x == rid;
        let p = SearchParams::new(1, 1)
            .filter(&only)
            .scan_below(1.0)
            .walk_first(false);
        Ok(!search(t, q, &p, sc)?.is_empty())
    }

    /// Returns {rows lost, deleted ids returned, collections that did not open} for every collection against the ledger.
    fn crash_verify(
        dir: &Path,
        dim: usize,
        ncol: usize,
        cfg: &Config,
        env: &Arc<dyn HostEnv>,
        notes: &mut Vec<String>,
    ) -> Res<[u64; 3]> {
        let st = parse_ledger(
            &fs::read_to_string(dir.join("ledger.log")).map_err(e)?,
            ncol,
        );
        let (mut lost, mut deleted, mut open_fail) = (0u64, 0u64, 0u64);
        let mut sc = Scratch::new();
        for (c, &[high, del_high]) in st.iter().enumerate() {
            let t = match open(&tier_dir(dir, c), cfg, env) {
                Ok(t) => t,
                Err(x) => {
                    open_fail += 1;
                    notes.push(format!("open of {c} failed: {x}"));
                    continue;
                }
            };
            let base = crash_rows(c);
            // A row that must be there is looked for by its own vector, which also checks the vector and the graph around it. `ef` is above
            // every row that the collection can hold (the rows below `high`, and the 10 of a batch that the kill cut). A miss of this
            // search can only fail the gate, never pass it; a row that must be gone is looked for exactly (`holds`).
            let p = SearchParams::new(K, high.max(base) + 100);
            // everything below the initial rows (never deleted before the first checkpoint) and below high is required, except the deleted kind
            let top = high.max(base);
            let step_req = (top / 200).max(1);
            for i in (0..top).step_by(step_req) {
                if is_deleted_kind(i) {
                    continue;
                }
                if !search(&t, &vec(CRASH_KEY + c, i, dim), &p, &mut sc)?
                    .iter()
                    .any(|h| h.id == id(c, i))
                {
                    lost += 1;
                }
            }
            let step_del = (del_high / 100).max(1);
            for i in (0..del_high).step_by(step_del) {
                let j = i - (i % 5) + 2;
                if j >= del_high {
                    continue;
                }
                deleted += u64::from(holds(&t, id(c, j), &vec(CRASH_KEY + c, j, dim), &mut sc)?);
            }
            t.close();
        }
        Ok([lost, deleted, open_fail])
    }

    #[allow(clippy::too_many_arguments)]
    fn crash_gate(
        o: &Opts,
        bars: &Bars,
        root: &Path,
        dim: usize,
        ncol: usize,
        kills: usize,
        delays_ms: (u64, u64),
        smoke: bool,
    ) -> Res<()> {
        let dir = root.join("crash");
        fs::create_dir_all(&dir).map_err(e)?;
        let host = Host::new(8 << 30, 2);
        let env: Arc<dyn HostEnv> = host;
        let cfg = Config::defaults();
        {
            let mut ledger = fs::File::create(dir.join("ledger.log")).map_err(e)?;
            for c in 0..ncol {
                let t = create(dim, &cfg, &env)?;
                build(&t, c, CRASH_KEY + c, crash_rows(c), dim)?;
                t.checkpoint(tier_dir(&dir, c)).map_err(e)?;
                t.close();
                drop(t);
                ledger
                    .write_all(format!("{c} {} 0\n", crash_rows(c)).as_bytes())
                    .map_err(e)?;
            }
        }
        let mut r = Splittable(SEED + 5);
        let (mut done, mut lost, mut deleted, mut open_fail, mut early) =
            (0u64, 0u64, 0u64, 0u64, 0u64);
        let mut notes: Vec<String> = Vec::new();
        for k in 0..kills {
            let args = [
                "crash-child".to_string(),
                "--dir".into(),
                dir.display().to_string(),
                "--dim".into(),
                dim.to_string(),
                "--collections".into(),
                ncol.to_string(),
                "--seed".into(),
                (SEED + 100 + k as u64).to_string(),
            ];
            let mut args = args.to_vec();
            if let Some(r) = REAL.get() {
                // the child reads the same set: the same file, the same queries file, the rows after the slices as held-out rows
                args.extend([
                    "--data".into(),
                    o.get("data", ""),
                    "--data-name".into(),
                    r.name.clone(),
                    "--held-from".into(),
                    r.held_from.to_string(),
                ]);
                if !o.get("queries", "").is_empty() {
                    args.extend(["--queries".into(), o.get("queries", "")]);
                }
                if o.flag("allow-short") {
                    args.push("--allow-short".into());
                }
            }
            let exe = std::env::current_exe().map_err(e)?;
            let mut cmd = Command::new(exe);
            if cfg!(test) {
                cmd.args(["--exact", "gate::tests::child_entry", "--nocapture"])
                    .env("SMALL_GATE_ARGS", args.join("\u{1f}"));
            } else {
                cmd.args(&args);
            }
            let mut child = cmd.stdout(Stdio::piped()).spawn().map_err(e)?;
            let mut out = BufReader::new(child.stdout.take().expect("piped"));
            let mut ready = false;
            let mut first = String::new();
            loop {
                let mut line = String::new();
                if out.read_line(&mut line).map_err(e)? == 0 {
                    break;
                }
                let line = line.trim().to_string();
                if line.ends_with("READY") {
                    ready = true;
                    break;
                }
                if first.is_empty() {
                    first = line; // the harness of a test prints its own lines before the child's
                }
            }
            if !ready {
                early += 1;
                notes.push(format!("child {k} did not start: {first}"));
                let _ = child.kill();
                let _ = child.wait();
                continue;
            }
            let span = delays_ms.1.saturating_sub(delays_ms.0).max(1) as i32;
            std::thread::sleep(Duration::from_millis(
                delays_ms.0 + r.next_int_bound(span) as u64,
            ));
            child.kill().map_err(e)?; // SIGKILL
            let st = child.wait().map_err(e)?;
            if st.signal() != Some(9) {
                // the child ended by the signal; another end means it had exited by itself
                early += 1;
                notes.push(format!("child {k} had exited before the kill: {st}"));
                continue;
            }
            done += 1;
            let v = crash_verify(&dir, dim, ncol, &cfg, &env, &mut notes)?;
            lost += v[0];
            deleted += v[1];
            open_fail += v[2];
        }
        for s in &notes {
            info(format!("SMALLGATE-CRASH-NOTE {}", s.replace('\n', " ")));
        }
        info(format!(
            "SMALLGATE-CRASH kills={done} collections={ncol} lost={lost} deletedReturned={deleted} openFailures={open_fail} earlyExits={early} requested={kills}"
        ));
        // only the smoke asks for all of its own kills
        let min_kills = if smoke {
            bars.d("crash.minKills").min(kills as f64)
        } else {
            bars.d("crash.minKills")
        };
        ge("11", "crashKills", done as f64, min_kills);
        le("11", "crashOpenFailures", open_fail as f64, 0.0);
        le("11", "crashCheckpointedRowsLost", lost as f64, 0.0);
        le("11", "crashDeletedIdsReturned", deleted as f64, 0.0);
        le("11", "crashChildEarlyExits", early as f64, 0.0);
        Ok(())
    }

    // ------------------------------------------------------------------------------------------------ main

    pub fn main() -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        ExitCode::from(run_args(&args) as u8)
    }

    pub fn run_args(args: &[String]) -> i32 {
        let command = args.first().map_or("", String::as_str);
        let wrong = |m: String| {
            eprintln!("SMALLGATE-USAGE {m}");
            2
        };
        if command != "gate" && command != "crash-child" {
            return wrong(format!(
                "the first argument is gate or crash-child, not '{command}'"
            ));
        }
        let o = match Opts::parse(&args[1..]) {
            Ok(o) => o,
            Err(m) => return wrong(m),
        };
        if command == "crash-child" {
            return match crash_child(&o) {
                Ok(c) => c,
                Err(m) => {
                    eprintln!("SMALLGATE-CRASH-CHILD {m}");
                    3
                }
            };
        }
        let dir = o.get("dir", "");
        if dir.is_empty() {
            return wrong("--dir is required".into());
        }
        let root = PathBuf::from(&dir);
        let bars_path = match o.get("bars", "") {
            b if b.is_empty() => Path::new(&o.get("repo", ".")).join(POSTED),
            b => PathBuf::from(b),
        };
        let bars = match Bars::read(&bars_path) {
            Ok(b) => b,
            Err(m) => return wrong(m),
        };
        if let Err(m) = counts(o.get("scale", "2").parse().unwrap_or(0), o.flag("smoke")) {
            return wrong(m);
        }
        if let Err(m) = fs::create_dir_all(&root) {
            return wrong(format!("{dir}: {m}"));
        }
        if !fs::read_dir(&root).is_ok_and(|mut d| d.next().is_none()) {
            return wrong(format!("--dir must be empty: {dir}"));
        }
        let root = root.canonicalize().unwrap_or(root);
        match run_gates(&o, &root, &bars) {
            Ok(()) => finish(Some(&root), false).unwrap_or_else(|m| {
                say(format!("FAIL {m}"));
                4
            }),
            Err(m) => {
                say(format!("FAIL harness error: {m}"));
                let _ = finish(Some(&root), true);
                4
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// the entry of the child processes of the tiny test: the driver runs the test binary with this test and the arguments in the environment
        #[test]
        fn child_entry() {
            let Ok(a) = std::env::var("SMALL_GATE_ARGS") else {
                return;
            };
            let args: Vec<String> = a.split('\u{1f}').map(str::to_string).collect();
            let code = run_args(&args);
            std::process::exit(code);
        }

        #[test]
        fn the_mix_is_the_one_of_the_issue() {
            assert_eq!(counts(100, false).unwrap(), [8000, 1500, 450, 50]);
            assert_eq!(counts(10, false).unwrap(), [800, 150, 45, 5]);
            assert_eq!(counts(1, true).unwrap(), [8, 2, 1, 0]);
            assert!(counts(5, false).is_err() && counts(0, false).is_err());
            let c = counts(100, false).unwrap();
            let rows = shape(&c);
            assert_eq!(rows.len(), 10_000);
            // the issue: 2.36 million rows, and 7.25 GB of raw vectors at 768 dimensions
            assert_eq!(rows.iter().sum::<usize>(), 2_360_000);
            assert_eq!(rows.iter().sum::<usize>() * 768 * 4, 7_249_920_000);
            assert_eq!(shape(&c), rows, "a seeded order");
        }

        /// a file of `rows` rows of `dim` values in the layout of `.fbin`: row `i` holds `i + 1` in its first value and 1 in the others
        fn write_fbin(path: &Path, rows: usize, dim: usize) {
            let mut b = Vec::with_capacity(8 + rows * dim * 4);
            b.extend((rows as u32).to_le_bytes());
            b.extend((dim as u32).to_le_bytes());
            for i in 0..rows {
                for d in 0..dim {
                    b.extend((if d == 0 { (i + 1) as f32 } else { 1.0 }).to_le_bytes());
                }
            }
            fs::write(path, b).unwrap();
        }

        #[test]
        fn the_real_rows_are_one_slice_each_and_the_added_rows_are_held_out() {
            let dir = std::env::temp_dir().join(format!("small-gate-real-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            let (data, queries) = (dir.join("base.bin"), dir.join("q.bin"));
            let dim = 4;
            write_fbin(&data, 1000, dim);
            write_fbin(&queries, 10, dim); // too few to be the queries: held-out rows of the data file are
            let lens = [20usize, 200, 20, 200];
            let total: usize = lens.iter().sum();
            assert!(
                Real::open(&data, None, "t", dim, &lens, 0, false).is_err(),
                "100,000 held-out rows are needed"
            );
            assert!(
                Real::open(&data, None, "t", dim, &[2000], 0, true).is_err(),
                "a file with too few rows is refused"
            );
            assert!(
                Real::open(&data, None, "t", dim + 1, &lens, 0, true).is_err(),
                "another dimension is refused"
            );
            let r = Real::open(&data, Some(&queries), "t", dim, &lens, 0, true).unwrap();
            assert_eq!(r.queries_from, "held-out-rows");
            // the row of file index `k` normalised: its first value says which row it was
            let which = |v: &[f32]| {
                let n = (v[0] / v[1]).round() as usize; // (k + 1) / 1
                n - 1
            };
            let mut seen = std::collections::HashSet::new();
            let mut at = 0;
            for (c, l) in lens.iter().enumerate() {
                for i in 0..*l {
                    let k = which(&r.row(c, i));
                    assert_eq!(k, at + i, "one contiguous slice for each collection");
                    assert!(seen.insert(k), "slices do not overlap");
                }
                at += l;
            }
            assert_eq!(at, total);
            // rows beyond a collection's own, and rows of a collection that the mix does not have, are never a row of a slice
            for c in [0usize, 3, 4, 77, CRASH_KEY + 5] {
                for i in [lens.get(c).copied().unwrap_or(0), 1000, 1001, 5] {
                    if c < lens.len() && i < lens[c] {
                        continue;
                    }
                    let k = which(&r.row(c, i));
                    assert!(
                        k >= total,
                        "held-out row {k} (collection {c}, row {i}) is inside the slices"
                    );
                }
            }
            // the queries are held-out rows too, from the end of the file
            for j in 0..50 {
                let k = which(&r.query(1, j));
                assert!(k >= total && k >= 1000 - 250, "{k}");
            }
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn percentiles_ledgers_and_vectors() {
            let a: Vec<u64> = (1..=10).collect();
            assert!(
                percentile(&a, 0.5) == 5.0
                    && percentile(&a, 0.99) == 10.0
                    && percentile(&[7], 0.99) == 7.0
            );
            assert!(percentile(&[], 0.5).is_nan());
            let led = parse_ledger("0 70 70\n1 60 0\n0 80 80\n1 6", 3);
            assert!(
                led[0] == [80, 80] && led[1] == [60, 0] && led[2] == [0, 0],
                "{led:?}"
            );
            assert_eq!(parse_ledger("0 100 1", 1)[0], [0, 0]);
            assert_eq!(parse_ledger("0 100 100\n0 120 1", 1)[0], [100, 100]);
            assert!(
                is_deleted_kind(7)
                    && !is_deleted_kind(8)
                    && crash_rows(4) == 1500
                    && crash_rows(3) == 50
            );
            let v = vec(3, 4, 64);
            let n: f64 = v.iter().map(|x| f64::from(*x) * f64::from(*x)).sum();
            assert!((n - 1.0).abs() < 1e-5, "unit length");
            assert!(v == vec(3, 4, 64) && v != vec(3, 5, 64), "seeded rows");
            let flat: Vec<f32> = (0..50).flat_map(|i| vec(2, i, 64)).collect();
            let ex = exact(2, &flat, &vec(2, 7, 64), 64, 5);
            assert!(
                ex.len() == 5 && ex.contains(&id(2, 7)),
                "exact finds the row itself"
            );
        }

        #[test]
        fn a_delete_takes_a_live_row() {
            let gone = |row: usize| row != 11 && row != 12;
            assert_eq!(live_victim(12, 10, 4, gone), Some(13));
            assert_eq!(live_victim(13, 10, 4, gone), Some(13));
            assert_eq!(live_victim(11, 10, 3, |row| row == 10), Some(10), "around");
            assert_eq!(live_victim(10, 10, 4, |_| false), None);
            assert_eq!(live_victim(3, 10, 0, |_| true), None, "no rows");
        }

        #[test]
        fn the_ledger_records_what_a_later_checkpoint_covers() {
            let (mut out, mut st, mut pending) = (Vec::new(), [[0, 0]; 2], [None, Some(70)]);
            record(&mut out, &mut st, &mut pending, 0).unwrap();
            assert!(out.is_empty());
            record(&mut out, &mut st, &mut pending, 1).unwrap();
            record(&mut out, &mut st, &mut pending, 1).unwrap();
            assert_eq!(out, b"1 70 70\n");
            assert_eq!((st[1], pending[1]), ([70, 70], None));
        }

        #[test]
        fn the_counting_allocator_counts() {
            // an allocator of the test's own: the program's `ALLOC` is counted by every test that runs at the same time
            let c = Counting::new();
            let l = Layout::from_size_align(1 << 20, 8).unwrap();
            // SAFETY: each pointer comes from `c` with the layout it is given back with, and is freed once
            unsafe {
                let p = c.alloc(l);
                assert!(!p.is_null());
                assert_eq!(c.live(), 1 << 20);
                let q = c.realloc(p, l, 3 << 19);
                assert_eq!(c.live(), 3 << 19);
                c.dealloc(q, Layout::from_size_align(3 << 19, 8).unwrap());
                assert_eq!(c.live(), 0);
                let z = c.alloc_zeroed(l);
                assert_eq!(c.live(), 1 << 20);
                c.dealloc(z, l);
                assert_eq!(c.live(), 0);
            }
        }

        // the program reads /proc: its smoke test runs on Linux
        #[cfg(target_os = "linux")]
        #[test]
        fn the_gates_run_at_smoke_scale() {
            let tmp = std::env::temp_dir().join(format!("small-gate-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&tmp);
            fs::create_dir_all(&tmp).unwrap();
            let out = tmp.join("out");
            let args: Vec<String> = [
                "gate",
                "--smoke",
                "--dim",
                "32",
                "--mixed-seconds",
                "2",
                "--kills",
                "2",
                "--crash-collections",
                "6",
                "--repo",
                concat!(env!("CARGO_MANIFEST_DIR"), "/.."),
                "--drop-cache",
                "true",
                "--dir",
            ]
            .iter()
            .map(|x| x.to_string())
            .chain([out.display().to_string()])
            .collect();
            let code = run_args(&args);
            // a tiny shared host may miss a timing or a memory bar (exit 1); the program must not fail itself, and the correctness checks must pass
            assert!(code == 0 || code == 1, "exit code {code}");
            let tsv = fs::read_to_string(out.join("gates.tsv")).expect("gates.tsv");
            let result = fs::read_to_string(out.join("result.txt")).expect("result.txt");
            let status = |name: &str| {
                tsv.lines()
                    .map(|l| l.split('\t').collect::<Vec<_>>())
                    .find(|c| c.get(1) == Some(&name))
                    .map(|c| c[5].to_string())
                    .unwrap_or_else(|| panic!("no row {name} in\n{tsv}"))
            };
            for name in [
                "openFilesAfterClose",
                "hitsFromOtherCollections",
                "mixedErrors",
                "mixedFailedSealsOrMerges",
                "crashOpenFailures",
                "crashCheckpointedRowsLost",
                "crashDeletedIdsReturned",
                "crashChildEarlyExits",
                "crashKills",
                "recallAt10.rows20",
                "recallAt10.rows200",
            ] {
                assert_eq!(status(name), "PASS", "{name}\n{tsv}");
            }
            for g in ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11"] {
                assert!(
                    tsv.lines().any(|l| l.split('\t').next() == Some(g)),
                    "no row of gate {g}\n{tsv}"
                );
            }
            assert!(
                result.contains("SMALLGATE-START dim=32 collections=11"),
                "{result}"
            );
            assert!(result.contains("SMALLGATE-SUMMARY"), "{result}");
            let _ = fs::remove_dir_all(&tmp);
        }
    }
}
