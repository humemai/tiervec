//! Timed A/B of `hardTailFactor` (issue #645): one collection of N live rows, a writer that replaces rows at a fixed rate and is faster than
//! the seals, a searcher at a fixed rate, and a host executor that keeps the maintenance task until it is due. It is not part of the library.
//!
//! ```text
//! cargo build --release --locked --example churn645
//! churn645 run --data BASE.bin --queries Q.bin --metric cosine --n 10000 --writes 100000 --write-rate 5000 --search-rate 200 \
//!     --hard-tail-factor 4 --lag 20000 --threads 4 --label hf4 --round 1 --out DIR
//! ```
//!
//! The shape of the screen S44 (part `hard`, a10k) in Rust: the host's executor holds the maintenance task and runs it every `--lag`
//! written rows (20,000 in S44), or at once when the active tail has reached `hardTailFactor * max(tailLimit, smallLimit)` rows (a host that
//! waits for room runs the task, as S44 did; the executor looks every millisecond). No seal by age (`tailAgeMs` 0). Writes are replaces of a
//! uniformly drawn live id by the next row of the data file. Timing: operation i is scheduled at start + i / rate and its latency counts
//! from that instant, so a stall is not hidden; the load is unpaced and not measured. The output is one JSON object per line (`kind`:
//! `meta`, `result`) in `DIR/<label>-r<round>.jsonl`; the program exits 3 when nothing was scored.

// Unix only (`/proc`), and not under loom or shuttle, which replace the primitives of the library.
#[cfg(all(unix, not(any(loom, shuttle))))]
fn main() -> std::process::ExitCode {
    driver::main()
}

#[cfg(not(all(unix, not(any(loom, shuttle)))))]
fn main() {}

#[cfg(all(unix, not(any(loom, shuttle))))]
mod driver {
    use std::collections::HashMap;
    use std::fs::{self, File};
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::process::ExitCode;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Condvar, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use tiervec::{BuildKind, Config, HostEnv, Metric, Permit, Scratch, Task, TieredIndex};

    struct Host {
        queue: Mutex<Vec<Task>>,
        cv: Condvar,
        written: AtomicU64,
        last_run: AtomicU64,
        lag: AtomicU64,
        stop: AtomicBool,
        index: OnceLock<Arc<TieredIndex>>,
        hard_tail: usize,
        /// executor runs that the hard tail forced, and that the lag started
        forced: AtomicU64,
        lagged: AtomicU64,
        /// a task is running on the executor thread
        busy: AtomicBool,
    }

    impl HostEnv for Host {
        fn spawn(&self, task: Task) {
            self.queue.lock().unwrap().push(task);
            self.cv.notify_all();
        }
        fn acquire_build(&self, _kind: BuildKind, _estimated_peak_bytes: u64) -> Option<Permit> {
            Some(Permit::granted())
        }
    }

    impl Host {
        fn executor(self: &Arc<Host>) -> std::thread::JoinHandle<()> {
            let h = self.clone();
            std::thread::Builder::new()
                .name("executor".into())
                .spawn(move || {
                    loop {
                        let tasks: Vec<Task> = {
                            let mut q = h.queue.lock().unwrap();
                            loop {
                                if h.stop.load(Ordering::Acquire) {
                                    return;
                                }
                                if !q.is_empty() {
                                    let w = h.written.load(Ordering::Acquire);
                                    let due = w.saturating_sub(h.last_run.load(Ordering::Acquire))
                                        >= h.lag.load(Ordering::Acquire);
                                    let full = h
                                        .index
                                        .get()
                                        .is_some_and(|i| i.pending_tail() >= h.hard_tail);
                                    if due || full {
                                        if full && !due {
                                            h.forced.fetch_add(1, Ordering::Relaxed);
                                        } else {
                                            h.lagged.fetch_add(1, Ordering::Relaxed);
                                        }
                                        h.last_run.store(w, Ordering::Release);
                                        h.busy.store(true, Ordering::Release); // under the queue lock: no moment with an empty queue and no busy flag
                                        break std::mem::take(&mut *q);
                                    }
                                }
                                q = h.cv.wait_timeout(q, Duration::from_millis(1)).unwrap().0;
                            }
                        };
                        for t in tasks {
                            t();
                        }
                        h.busy.store(false, Ordering::Release);
                    }
                })
                .expect("executor thread")
        }
    }

    struct Fbin {
        f: File,
        rows: usize,
        dim: usize,
    }

    impl Fbin {
        fn open(p: &str) -> Result<Fbin, String> {
            let mut f = File::open(p).map_err(|e| format!("{p}: {e}"))?;
            let mut h = [0u8; 8];
            f.read_exact(&mut h).map_err(|e| e.to_string())?;
            let rows = u32::from_le_bytes(h[..4].try_into().unwrap()) as usize;
            let dim = u32::from_le_bytes(h[4..].try_into().unwrap()) as usize;
            if dim == 0 {
                return Err(format!("{p}: the header names dimension 0"));
            }
            let size = f.metadata().map_err(|e| e.to_string())?.len() as usize;
            Ok(Fbin {
                f,
                rows: rows.min((size - 8) / (dim * 4)),
                dim,
            })
        }
        fn read(&mut self, from: usize, n: usize) -> Result<Vec<f32>, String> {
            if from + n > self.rows {
                return Err(format!(
                    "rows {from}..{} are beyond the {} rows of the file",
                    from + n,
                    self.rows
                ));
            }
            let mut b = vec![0u8; n * self.dim * 4];
            self.f
                .seek(SeekFrom::Start(8 + (from * self.dim * 4) as u64))
                .map_err(|e| e.to_string())?;
            self.f.read_exact(&mut b).map_err(|e| e.to_string())?;
            Ok(b.as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect())
        }
    }

    fn opts(args: &[String]) -> Result<HashMap<String, String>, String> {
        let mut m = HashMap::new();
        let mut i = 1;
        while i < args.len() {
            let k = args[i].strip_prefix("--").ok_or("flags are --name value")?;
            m.insert(
                k.to_string(),
                args.get(i + 1).ok_or("a flag has no value")?.clone(),
            );
            i += 2;
        }
        Ok(m)
    }

    fn num<T: std::str::FromStr>(
        o: &HashMap<String, String>,
        k: &str,
        d: Option<T>,
    ) -> Result<T, String> {
        match o.get(k) {
            Some(s) => s.parse().map_err(|_| format!("--{k}: not a number: {s}")),
            None => d.ok_or_else(|| format!("--{k} is required")),
        }
    }

    fn pct(v: &mut [f64], p: f64) -> f64 {
        if v.is_empty() {
            return f64::NAN;
        }
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[(((v.len() - 1) as f64) * p).round() as usize]
    }

    /// utime + stime of this process in seconds (all threads), from /proc/self/stat
    fn cpu_seconds() -> f64 {
        let s = fs::read_to_string("/proc/self/stat").unwrap_or_default();
        let rest = s.rsplit_once(')').map_or("", |x| x.1);
        let f: Vec<&str> = rest.split_whitespace().collect();
        let t = |i: usize| f.get(i).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
        (t(11) + t(12)) / 100.0 // fields 14 and 15 of the line; index 11 and 12 after the state
    }

    fn norm(v: &mut [f32]) {
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if n > 0.0 {
            v.iter_mut().for_each(|x| *x /= n);
        }
    }

    pub fn main() -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let r = (|| -> Result<u8, String> {
            if args.first().map(String::as_str) != Some("run") {
                return Err(
                    "use: run --data F --queries F ... (see the top of examples/churn645.rs)"
                        .into(),
                );
            }
            run(&opts(&args)?)
        })();
        match r {
            Ok(0) => ExitCode::SUCCESS,
            Ok(c) => ExitCode::from(c),
            Err(e) => {
                eprintln!("churn645: {e}");
                ExitCode::FAILURE
            }
        }
    }

    fn run(o: &HashMap<String, String>) -> Result<u8, String> {
        let n: usize = num(o, "n", None)?;
        let writes: usize = num(o, "writes", None)?;
        let wrate: f64 = num(o, "write-rate", None)?;
        let srate: f64 = num(o, "search-rate", None)?;
        let hf: u32 = num(o, "hard-tail-factor", None)?;
        let lag: u64 = num(o, "lag", Some(20_000))?;
        let threads: u32 = num(o, "threads", Some(4))?;
        let nq: usize = num(o, "queries-n", Some(100))?;
        let round: u32 = num(o, "round", Some(1))?;
        let label = o.get("label").ok_or("--label is required")?.clone();
        let out = o.get("out").ok_or("--out is required")?;
        let metric = match o.get("metric").map(String::as_str) {
            Some("cosine") => Metric::Cosine,
            Some("dot") => Metric::Dot,
            Some("l2") => Metric::L2,
            _ => return Err("--metric is cosine, dot or l2".into()),
        };
        if n < 10
            || writes == 0
            || nq == 0
            || !(wrate.is_finite() && wrate > 0.0 && srate.is_finite() && srate > 0.0)
        {
            return Err(
                "--n at least 10, --writes and --queries-n at least 1, and both rates above 0"
                    .into(),
            );
        }
        if label.is_empty()
            || !label
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err("--label is letters, digits, - and _ only".into());
        }
        let mut data = Fbin::open(o.get("data").ok_or("--data is required")?)?;
        let mut qf = Fbin::open(o.get("queries").ok_or("--queries is required")?)?;
        let dim = data.dim;
        if qf.dim != dim {
            return Err(format!(
                "the queries have dimension {}, the data {dim}",
                qf.dim
            ));
        }
        let base = data.read(0, n)?;
        let repl = data.read(n, writes)?;
        let queries = qf.read(0, nq)?;

        let mut cfg = Config::defaults();
        cfg.tail_age_ms = 0;
        cfg.hard_tail_factor = hf;
        cfg.build_threads = threads;
        cfg.validate().map_err(|e| e.to_string())?;
        let hard = hf as usize * (cfg.tail_limit.max(cfg.small_limit) as usize);
        let host = Arc::new(Host {
            queue: Mutex::new(Vec::new()),
            cv: Condvar::new(),
            written: AtomicU64::new(0),
            last_run: AtomicU64::new(0),
            lag: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            index: OnceLock::new(),
            hard_tail: hard,
            forced: AtomicU64::new(0),
            lagged: AtomicU64::new(0),
            busy: AtomicBool::new(false),
        });
        let ex = host.executor();
        let t = TieredIndex::create_in(dim, metric, cfg, host.clone())
            .map_err(|e| e.to_string())?
            .shared();
        let _ = host.index.set(t.clone());

        // load: unpaced, not measured, the executor runs every task at once (lag 0); then it settles
        for i in 0..n {
            t.add(i as i64, &base[i * dim..(i + 1) * dim])
                .map_err(|e| e.to_string())?;
        }
        let mut last = (0, 0, 0);
        let mut calm = 0;
        while calm < 5 {
            t.maintain();
            std::thread::sleep(Duration::from_millis(200));
            let s = t.stats();
            let now = (s.seals, s.merges, s.tail_size as u64);
            calm = if now == last
                && !host.busy.load(Ordering::Acquire)
                && host.queue.lock().unwrap().is_empty()
            {
                calm + 1
            } else {
                0
            };
            last = now;
        }
        host.lag.store(lag, Ordering::Release);
        host.written.store(0, Ordering::Release);
        host.last_run.store(0, Ordering::Release);
        let before = t.stats();
        let (forced0, lagged0) = (
            host.forced.load(Ordering::Relaxed),
            host.lagged.load(Ordering::Relaxed),
        );

        // window
        let mut held: Vec<i64> = vec![-1; n]; // index into repl (-1: the base row)
        let stop = Arc::new(AtomicBool::new(false));
        let cpu0 = cpu_seconds();
        let t0 = Instant::now();
        let searcher = {
            let (t, stop, queries) = (t.clone(), stop.clone(), queries.clone());
            std::thread::spawn(move || {
                let mut sc = Scratch::new();
                let params = t.default_params(10);
                let mut lat = Vec::new();
                let mut i = 0u64;
                while !stop.load(Ordering::Acquire) {
                    let at = t0 + Duration::from_secs_f64(i as f64 / srate);
                    let now = Instant::now();
                    let mut left = at.saturating_duration_since(now);
                    while !left.is_zero() && !stop.load(Ordering::Acquire) {
                        std::thread::sleep(left.min(Duration::from_millis(20)));
                        left = at.saturating_duration_since(Instant::now());
                    }
                    if stop.load(Ordering::Acquire) {
                        break; // a search scheduled after the window is not counted
                    }
                    let qi = (i as usize) % nq;
                    let hits = t.search(&queries[qi * dim..(qi + 1) * dim], &params, &mut sc);
                    let ok = hits.map(|h| !h.is_empty()).unwrap_or(false);
                    lat.push((at.elapsed().as_secs_f64() * 1e3, ok));
                    i += 1;
                }
                lat
            })
        };
        let mut rng = 0x9e37_79b9_7f4a_7c15u64 ^ (writes as u64);
        let mut add_ms = Vec::with_capacity(writes); // from the scheduled start
        let mut svc_ms = Vec::with_capacity(writes); // the call alone
        let mut stall_ms = 0.0f64;
        let mut peak_tail = 0usize;
        for w in 0..writes {
            let at = t0 + Duration::from_secs_f64(w as f64 / wrate);
            let now = Instant::now();
            if at > now {
                std::thread::sleep(at - now);
            }
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            let id = (rng % n as u64) as usize;
            let s = Instant::now();
            t.add(id as i64, &repl[w * dim..(w + 1) * dim])
                .map_err(|e| e.to_string())?;
            let d = s.elapsed().as_secs_f64() * 1e3;
            svc_ms.push(d);
            if d > 5.0 {
                stall_ms += d;
            }
            add_ms.push(at.elapsed().as_secs_f64() * 1e3);
            peak_tail = peak_tail.max(t.pending_tail());
            held[id] = w as i64;
            host.written.fetch_add(1, Ordering::AcqRel);
        }
        let wall = t0.elapsed().as_secs_f64();
        stop.store(true, Ordering::Release);
        // the counters and the CPU of the window end here, before the searcher is joined and before the exact recall is scored
        let cpu = cpu_seconds() - cpu0;
        let after = t.stats();
        let (forced, lagged) = (
            host.forced.load(Ordering::Relaxed) - forced0,
            host.lagged.load(Ordering::Relaxed) - lagged0,
        );
        let peak_tail_now = t.pending_tail();
        let lat = searcher.join().map_err(|_| "searcher panicked")?;

        // recall@10 against exact, after the window, over the live rows
        let row = |id: usize| -> Vec<f32> {
            let mut v = if held[id] < 0 {
                base[id * dim..(id + 1) * dim].to_vec()
            } else {
                let w = held[id] as usize;
                repl[w * dim..(w + 1) * dim].to_vec()
            };
            if matches!(metric, Metric::Cosine) {
                norm(&mut v);
            }
            v
        };
        let rows: Vec<Vec<f32>> = (0..n).map(row).collect();
        let mut sc = Scratch::new();
        let params = t.default_params(10);
        let (mut hit, mut tot) = (0usize, 0usize);
        for qi in 0..nq {
            let mut q = queries[qi * dim..(qi + 1) * dim].to_vec();
            if matches!(metric, Metric::Cosine) {
                norm(&mut q);
            }
            let mut sc_ids: Vec<(f32, usize)> = rows
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let d: f32 = q.iter().zip(v).map(|(a, b)| a * b).sum();
                    let s = match metric {
                        Metric::L2 => -q.iter().zip(v).map(|(a, b)| (a - b) * (a - b)).sum::<f32>(),
                        _ => d,
                    };
                    (s, i)
                })
                .collect();
            sc_ids.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
            let truth: std::collections::HashSet<i64> =
                sc_ids[..10].iter().map(|x| x.1 as i64).collect();
            let got = t
                .search(&queries[qi * dim..(qi + 1) * dim], &params, &mut sc)
                .map_err(|e| e.to_string())?;
            hit += got.iter().filter(|h| truth.contains(&h.id)).count();
            tot += 10;
        }
        host.stop.store(true, Ordering::Release);
        host.cv.notify_all();
        let _ = ex.join();
        t.close();

        let mut sl: Vec<f64> = lat.iter().map(|x| x.0).collect();
        let scored = lat.iter().filter(|x| x.1).count();
        let mut al = add_ms.clone();
        let mut sv = svc_ms.clone();
        let built = (after.sealed_vectors - before.sealed_vectors)
            + (after.merged_vectors - before.merged_vectors);
        let adds = after.adds - before.adds;
        let line = format!(
            "{{\"kind\":\"result\",\"label\":\"{label}\",\"round\":{round},\"hard_tail_factor\":{hf},\"n\":{n},\"writes\":{writes},\
\"write_rate\":{wrate},\"search_rate\":{srate},\"lag\":{lag},\"threads\":{threads},\"wall_s\":{wall:.3},\
\"searches\":{},\"searches_scheduled\":{},\"searches_scored\":{scored},\"search_p50_ms\":{:.4},\"search_p99_ms\":{:.4},\"search_max_ms\":{:.4},\
\"add_p50_ms\":{:.4},\"add_p99_ms\":{:.4},\"add_max_ms\":{:.4},\"add_service_p99_ms\":{:.4},\"stall_ms_total\":{stall_ms:.3},\
\"backpressure_waits\":{},\"seals\":{},\"merges\":{},\"rows_built\":{built},\"adds\":{adds},\"rows_built_per_row_written\":{:.4},\
\"seal_ms\":{},\"merge_ms\":{},\"cpu_s\":{cpu:.3},\"cpu_s_per_1000_writes\":{:.4},\"forced_runs\":{},\"lag_runs\":{},\
\"peak_tail_rows\":{peak_tail},\"tail_at_end\":{peak_tail_now},\"recall_at_10\":{:.4},\"segments\":{},\"failures\":{}}}",
            sl.len(),
            (wall * srate).floor() as u64,
            pct(&mut sl, 0.5),
            pct(&mut sl.clone(), 0.99),
            pct(&mut sl.clone(), 1.0),
            pct(&mut al, 0.5),
            pct(&mut al.clone(), 0.99),
            pct(&mut al.clone(), 1.0),
            pct(&mut sv, 0.99),
            after.backpressure_waits - before.backpressure_waits,
            after.seals - before.seals,
            after.merges - before.merges,
            built as f64 / adds.max(1) as f64,
            after.seal_millis - before.seal_millis,
            after.merge_millis - before.merge_millis,
            cpu / (writes as f64 / 1000.0),
            forced,
            lagged,
            hit as f64 / tot.max(1) as f64,
            after.segments,
            after.failures - before.failures,
        );
        fs::create_dir_all(out).map_err(|e| e.to_string())?;
        let p = format!("{out}/{label}-r{round}.jsonl");
        let mut f = File::create(&p).map_err(|e| e.to_string())?;
        writeln!(f, "{line}").map_err(|e| e.to_string())?;
        println!("{line}");
        Ok(if scored == 0 || hit == 0 { 3 } else { 0 })
    }
}
