//! `stream`: one run of one arm. Load, pick the search setting that reaches the target recall at checkpoint 0, then replay the seeded
//! stream (one transaction per write, searches in between) and write one JSON line with per-operation latency, the slowest
//! operations, recall at each checkpoint against the exact answers of `gen`, file size, bytes written, and memory.
use crate::arms::{Arm, make};
use crate::data::{Bin, K, NCK, Op, Workload, read_queries, read_truth};
use crate::{Args, Res};
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

fn status(k: &str) -> u64 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(k))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}
fn cpu_s() -> f64 {
    #[repr(C)]
    struct Ts {
        s: i64,
        n: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(c: i32, t: *mut Ts) -> i32;
    }
    let mut t = Ts { s: 0, n: 0 };
    // SAFETY: t is a valid timespec; 2 is CLOCK_PROCESS_CPUTIME_ID
    unsafe { clock_gettime(2, &mut t) };
    t.s as f64 + t.n as f64 * 1e-9
}
fn wchar() -> u64 {
    fs::read_to_string("/proc/self/io")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("wchar:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}
fn fsize(p: &Path, ext: &str) -> u64 {
    fs::metadata(format!("{}{ext}", p.display()))
        .map(|m| m.len())
        .unwrap_or(0)
}
fn pct(v: &mut [u64], p: f64) -> u64 {
    if v.is_empty() {
        return 0;
    }
    v.sort_unstable();
    v[((v.len() - 1) as f64 * p).round() as usize]
}
#[derive(Default)]
struct Lat {
    us: Vec<u64>,
    /// latency from the scheduled start (service time plus the wait behind late operations)
    sch: Vec<u64>,
    /// the index (1-based) of each operation in the stream, parallel to `us`
    at: Vec<u32>,
    /// the time of each operation that went into waiting for the write gate and for SQLite's write lock (microseconds), and the sums of the two
    wait: Vec<u64>,
    wait_gate: u64,
    wait_lock: u64,
    bytes: u64,
    cnt: [u64; 3],
    slow: Vec<(u64, usize)>,
}
impl Lat {
    fn push(&mut self, us: u64, sch: u64, idx: usize, wg: u64, wl: u64) {
        self.wait.push(wg + wl);
        self.wait_gate += wg;
        self.wait_lock += wl;
        self.us.push(us);
        self.sch.push(sch);
        self.at.push(idx as u32);
        self.slow.push((sch, idx));
        if self.slow.len() > 64 {
            self.slow.sort_unstable_by(|a, b| b.cmp(a));
            self.slow.truncate(5);
        }
    }
    /// latency of these operations in each tenth of the operations that were done (also when the run stopped early): n, p50 and p99 of the
    /// service time and of the time from the schedule, so a slow growth shows
    fn by_tenth(&self, done: usize) -> String {
        let mut parts = Vec::new();
        for t in 0..10usize {
            let (mut us, mut sch) = (Vec::new(), Vec::new());
            for k in 0..self.at.len() {
                if (self.at[k] as usize - 1) * 10 / done.max(1) == t {
                    us.push(self.us[k]);
                    sch.push(self.sch[k]);
                }
            }
            parts.push(format!(
                "{{\"tenth\":{},\"n\":{},\"p50_us\":{},\"p99_us\":{},\"sched_p50_us\":{},\"sched_p99_us\":{}}}",
                t + 1,
                us.len(),
                pct(&mut us, 0.5),
                pct(&mut us, 0.99),
                pct(&mut sch, 0.5),
                pct(&mut sch, 0.99)
            ));
        }
        format!("[{}]", parts.join(","))
    }
    fn json(&mut self) -> String {
        let n = self.us.len();
        let mean = if n == 0 {
            0.0
        } else {
            self.us.iter().sum::<u64>() as f64 / n as f64
        };
        let (over100, over1000) = (
            self.sch.iter().filter(|x| **x > 100_000).count(),
            self.sch.iter().filter(|x| **x > 1_000_000).count(),
        );
        // the work of an operation: its service time without the waits
        let work: Vec<u64> = self
            .us
            .iter()
            .zip(&self.wait)
            .map(|(u, w)| u.saturating_sub(*w))
            .collect();
        self.slow.sort_unstable_by(|a, b| b.cmp(a));
        let slow: Vec<String> = self
            .slow
            .iter()
            .take(3)
            .map(|(u, i)| format!("[{u},{i}]"))
            .collect();
        format!(
            "{{\"n\":{n},\"mean_us\":{mean:.1},\"p50_us\":{},\"p99_us\":{},\"max_us\":{},\"sched_p50_us\":{},\"sched_p99_us\":{},\"sched_max_us\":{},\"over_100ms\":{over100},\"over_1s\":{over1000},\"slowest\":[{}],\"wait_p50_us\":{},\"wait_p99_us\":{},\"wait_max_us\":{},\"wait_gate_sum_us\":{},\"wait_lock_sum_us\":{},\"work_p50_us\":{},\"work_p99_us\":{},\"work_max_us\":{},\"bytes_per_op\":{:.0},\"nbr_reads_per_op\":{:.1},\"nbr_writes_per_op\":{:.1},\"vec_reads_per_op\":{:.1}}}",
            pct(&mut self.us, 0.5),
            pct(&mut self.us, 0.99),
            self.us.iter().max().copied().unwrap_or(0),
            pct(&mut self.sch, 0.5),
            pct(&mut self.sch, 0.99),
            self.sch.iter().max().copied().unwrap_or(0),
            slow.join(","),
            pct(&mut self.wait.clone(), 0.5),
            pct(&mut self.wait.clone(), 0.99),
            self.wait.iter().max().copied().unwrap_or(0),
            self.wait_gate,
            self.wait_lock,
            pct(&mut work.clone(), 0.5),
            pct(&mut work.clone(), 0.99),
            work.iter().max().copied().unwrap_or(0),
            if n == 0 {
                0.0
            } else {
                self.bytes as f64 / n as f64
            },
            self.cnt[0] as f64 / n.max(1) as f64,
            self.cnt[1] as f64 / n.max(1) as f64,
            self.cnt[2] as f64 / n.max(1) as f64
        )
    }
}

fn recall(got: &[Vec<u32>], truth: &[Vec<u32>]) -> f64 {
    let mut hit = 0usize;
    for (g, t) in got.iter().zip(truth) {
        hit += g.iter().take(K).filter(|x| t.contains(x)).count();
    }
    hit as f64 / (got.len() * K) as f64
}
fn sweep(arm: &mut dyn Arm, qs: &[Vec<f32>], truth: &[Vec<u32>]) -> Res<(f64, Vec<u64>)> {
    sweep_work(arm, qs, truth).map(|(r, l, _)| (r, l))
}
/// `sweep`, and the distances that one search computed (mean of the three passes)
fn sweep_work(arm: &mut dyn Arm, qs: &[Vec<f32>], truth: &[Vec<u32>]) -> Res<(f64, Vec<u64>, f64)> {
    let w0 = arm.work();
    let mut lat = Vec::new();
    let mut got = Vec::new();
    for pass in 0..3 {
        got.clear();
        for q in &qs[..NCK] {
            let t = Instant::now();
            let r = arm.search(q)?;
            if pass > 0 {
                lat.push(t.elapsed().as_micros() as u64);
            }
            got.push(r);
        }
    }
    let work = (arm.work() - w0) as f64 / (3 * NCK) as f64;
    Ok((recall(&got, truth), lat, work))
}

pub fn stream_cmd(a: &Args) -> Res<()> {
    let (kind, n, ops): (String, usize, usize) =
        (a.req("arm"), a.num("n", None), a.num("ops", None));
    let (seed, rep): (u64, usize) = (a.num("seed", Some(1)), a.num("rep", Some(1)));
    let target: f64 = a.num("target", Some(0.95));
    let (mix, rate): (String, f64) = (a.req("mix"), a.num("rate", Some(200.0)));
    let max_lag_s: f64 = a.num("max-lag-s", Some(30.0)); // stop a run that is more than this far behind its schedule
    let fixed: Option<f64> = a.get("fix").map(|v| v.parse().expect("--fix"));
    let bin = Bin::open(&a.req("pool"))?;
    let qs = read_queries(&a.req("queries"), 5000)?;
    let truth = if a.get("build-only").is_some() {
        vec![]
    } else {
        read_truth(&a.req("truth"))?
    };
    let label0 = match a.get("fix") {
        Some(f) => format!("{kind}@{f}"),
        None => kind.clone(),
    };
    {
        let rows = (fs::metadata(a.req("pool"))?.len().saturating_sub(8)) as usize / (bin.d * 4);
        if n + ops > rows && n + (ops as f64 * 0.72) as usize > rows {
            return Err(format!("the pool file holds {rows} rows: {n} to load and up to {ops} fresh vectors to write do not fit").into());
        }
    }
    let db = Path::new(&a.req("work")).join(format!("{label0}-{mix}-{n}-r{rep}.db"));
    for e in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{e}", db.display()));
    }
    let mut arm = make(&kind, &db, n)?;
    let (kernel, kernel_ok) = crate::arms::kernel_of(&kind);
    if !kernel_ok {
        return Err(format!("{kind} runs on kernel `{kernel}` but this CPU has AVX2 and FMA: refusing to measure a slower build").into());
    }
    let cpus_allowed = fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines().find_map(|l| {
                l.strip_prefix("Cpus_allowed_list:")
                    .map(|v| v.trim().to_string())
            })
        })
        .unwrap_or_default();
    let load1 = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let mut w = Workload::new(seed, n, 5000, &mix);

    // the slow loads (DiskANN3 inserts one row at a time) are done once and copied: `--template` names the folder of the copies
    let tpl = a.get("template").map(|d| {
        Path::new(&d).join(format!(
            "{}-{n}.base.db",
            if kind == "dkn" { "dk" } else { kind.as_str() }
        ))
    });
    let t0 = Instant::now();
    let mut load_s;
    match tpl.as_ref().filter(|p| p.exists()) {
        Some(p) => {
            drop(arm);
            fs::copy(p, &db)?;
            arm = make(&kind, &db, n)?;
            arm.reopen()?;
            load_s = fs::read_to_string(format!("{}.load_s", p.display()))?
                .trim()
                .parse()?;
        }
        None => {
            arm.load(&bin, &w.initial())?;
            load_s = t0.elapsed().as_secs_f64();
            arm.conn()
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
            if let Some(p) = &tpl {
                fs::copy(&db, p)?;
                fs::write(format!("{}.load_s", p.display()), format!("{load_s}"))?;
            }
        }
    }
    let _ = &mut load_s;
    if a.get("build-only").is_some() {
        println!("{kind} n={n}: built in {load_s:.0}s");
        return Ok(());
    }
    arm.conn()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    let size0 = fsize(&db, "") + fsize(&db, "-wal");
    let hwm_load = status("VmHWM:");
    // the memory record: RssAnon of the process and the page cache of every connection, read outside the timed operations
    let memrec = |arm: &dyn Arm| {
        format!(
            "{{\"rss_anon_kib\":{},{}}}",
            status("RssAnon:"),
            arm.mem_json()
        )
    };
    let mem_load = memrec(arm.as_ref());
    let sampler = crate::memprobe::start();
    if sampler.is_some() {
        eprintln!("MEMPROBE {}", crate::memprobe::report("load", false));
    }

    // the static part: recall and latency per setting at checkpoint 0, and the setting for the stream
    let mut sw = String::new();
    let mut chosen = None;
    let mut recalls: Vec<(f64, f64)> = Vec::new();
    let (mut best, mut best_r) = (arm.settings()[0], -1.0);
    for s in arm.settings() {
        arm.set(s);
        let (r, mut lat) = sweep(arm.as_mut(), &qs, &truth[0])?;
        let _ = write!(
            sw,
            "{}{{\"setting\":{s},\"recall\":{r:.4},\"p50_us\":{},\"p99_us\":{}}}",
            if sw.is_empty() { "" } else { "," },
            pct(&mut lat, 0.5),
            pct(&mut lat, 0.99)
        );
        recalls.push((s, r));
        if r > best_r {
            (best, best_r) = (s, r);
        }
        if chosen.is_none() && r >= target {
            chosen = Some(s);
        }
    }
    let setting = fixed.or(chosen).unwrap_or(best);
    if let Some(f) = fixed
        && !recalls.iter().any(|(s, _)| *s == f)
    {
        // a fixed setting outside the list (vec1a, vec1b): measure it, so that `target_met` is a fact and the 10 s of this is untimed
        arm.set(f);
        let (r, _) = sweep(arm.as_mut(), &qs, &truth[0])?;
        recalls.push((f, r));
    }
    let target_met = recalls.iter().any(|(s, r)| *s == setting && *r >= target);
    let label = if fixed.is_some() {
        format!("{kind}@{setting}")
    } else {
        kind.clone()
    };
    arm.set(setting);

    let mut cls: [Lat; 4] = Default::default(); // search, add, update, delete
    let (mut viol, mut notfound, mut checked, mut written) = (0u64, 0u64, 0u64, 0usize);
    let (mut rss_max, mut ck) = (status("VmRSS:"), String::new());
    let step = (ops / 10).max(1);
    arm.start_background()?;
    arm.profile_reset();
    let (t1, cpu0, wc0) = (Instant::now(), cpu_s(), wchar());
    let (mut aborted, mut done) = (0usize, 0usize);
    let mut shift = std::time::Duration::ZERO; // untimed work (probes, checkpoints) moves the schedule
    for i in 1..=ops {
        let op = w.next_op();
        let sched = if rate > 0.0 {
            std::time::Duration::from_secs_f64(i as f64 / rate) + shift
        } else {
            std::time::Duration::ZERO
        };
        if rate > 0.0
            && let Some(wait) = (t1 + sched).checked_duration_since(Instant::now())
        {
            std::thread::sleep(wait);
        }
        let w0 = wchar();
        let (wg0, wl0) = (
            crate::arms::WAIT_GATE_US.load(std::sync::atomic::Ordering::Relaxed),
            crate::arms::WAIT_LOCK_US.load(std::sync::atomic::Ordering::Relaxed),
        );
        let k0 = diskann3_sqlite_proto::counters();
        let t = Instant::now();
        let (c, probe): (usize, Option<(u32, usize)>) = match op {
            Op::Search(qi) => {
                let r = arm.search(&qs[qi])?;
                arm.profile_commit();
                viol += r.iter().filter(|id| !w.map.contains_key(id)).count() as u64;
                (0, None)
            }
            Op::Add(id, pi) => {
                arm.add(id, &bin.row(pi))?;
                (1, Some((id, pi)))
            }
            Op::Update(id, pi) => {
                arm.update(id, &bin.row(pi))?;
                (2, Some((id, pi)))
            }
            Op::Delete(id) => {
                arm.delete(id)?;
                (3, None)
            }
        };
        let us = t.elapsed().as_micros() as u64;
        let sch = if rate > 0.0 {
            t1.elapsed().saturating_sub(sched).as_micros() as u64
        } else {
            us
        };
        let (wg, wl) = (
            crate::arms::WAIT_GATE_US.load(std::sync::atomic::Ordering::Relaxed) - wg0,
            crate::arms::WAIT_LOCK_US.load(std::sync::atomic::Ordering::Relaxed) - wl0,
        );
        cls[c].push(us, sch, i, wg, wl);
        done = i;
        if rate > 0.0 && sch as f64 > max_lag_s * 1e6 {
            aborted = i;
            break;
        }
        cls[c].bytes += wchar() - w0;
        let k1 = diskann3_sqlite_proto::counters();
        for j in 0..3 {
            cls[c].cnt[j] += k1[j] - k0[j];
        }
        if c == 1 || c == 2 {
            written += 1;
        }
        let u0 = Instant::now();
        if let Some((id, pi)) = probe.filter(|_| i % 20 == 0) {
            // untimed: a row must be found right after its write (the vector queried is its own)
            checked += 1;
            if !arm.search(&bin.row(pi))?.contains(&id) {
                notfound += 1;
            }
        }
        if i % 500 == 0 {
            rss_max = rss_max.max(status("VmRSS:"));
        }
        if i % step == 0 && a.get("no-ckpt").is_none() {
            let c = i / step;
            let (r, mut lat, work) = sweep_work(arm.as_mut(), &qs, &truth[c])?;
            let live = w.len();
            let (db_b, wal_b) = (fsize(&db, ""), fsize(&db, "-wal"));
            let _ = write!(
                ck,
                "{}{{\"ckpt\":{c},\"op\":{i},\"live\":{live},\"written_over_n\":{:.3},\"recall\":{r:.4},\"work_per_search\":{work:.0},\"shape\":{},\"idle_p50_us\":{},\"idle_p99_us\":{},\"db_bytes\":{db_b},\"wal_bytes\":{wal_b},\"mem\":{}}}",
                if ck.is_empty() { "" } else { "," },
                written as f64 / n as f64,
                arm.shape(),
                pct(&mut lat, 0.5),
                pct(&mut lat, 0.99),
                memrec(arm.as_ref())
            );
            rss_max = rss_max.max(status("VmRSS:"));
        }
        shift += u0.elapsed();
    }
    let stream_s = t1.elapsed().as_secs_f64();
    let bytes_per_write = (wchar() - wc0) as f64 / written.max(1) as f64;
    let cpu_per_1k = (cpu_s() - cpu0) / done.max(1) as f64 * 1000.0;
    arm.conn()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    let size_end = fsize(&db, "") + fsize(&db, "-wal");
    let mem_end = memrec(arm.as_ref());
    let probe_end = if std::env::var("TV_MEMPROBE").is_ok() {
        let r = crate::memprobe::report("end", true);
        eprintln!("MEMPROBE {r}");
        r
    } else {
        String::new()
    };
    let _ = &probe_end;
    let load2 = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let [s, ad, up, de] = &mut cls;
    let line = format!(
        "{{\"arm\":\"{label}\",\"metric\":\"{}\",\"kind\":\"{kind}\",\"aborted_at_op\":{aborted},\"ops_done\":{done},\"cpu_s_per_1000_ops\":{cpu_per_1k:.2},\"bytes_written_per_changed_row\":{bytes_per_write:.0},\"mix\":\"{mix}\",\"rate\":{rate},\"n\":{n},\"ops\":{ops},\"seed\":{seed},\"rep\":{rep},\"setting\":{setting},\"target_met\":{},\"target\":{target},\"load_s\":{load_s:.2},\"size_after_load\":{size0},\"size_end\":{size_end},\"live_end\":{},\"stream_s\":{stream_s:.1},\"achieved_ops_s\":{:.1},\"violations_deleted_returned\":{viol},\"probe_checked\":{checked},\"probe_not_found\":{notfound},\"vmhwm_load_kib\":{hwm_load},\"vmhwm_end_kib\":{},\"rss_max_stream_kib\":{rss_max},\"rss_anon_end_kib\":{},\"rss_file_end_kib\":{},\"loadavg_start\":\"{}\",\"loadavg_end\":\"{}\",\"sweep\":[{sw}],\"checkpoints\":[{ck}],\"pin\":\"{}\",\"bg\":{},\"mem_load\":{mem_load},\"mem_end\":{mem_end},\"kernel\":\"{kernel}\",\"cpus_allowed\":\"{cpus_allowed}\",\"mmap_mib\":{},\"cache_mib\":{},\"search_by_tenth\":{},\"profile\":{},\"search\":{},\"add\":{},\"update\":{},\"delete\":{}}}",
        if crate::arms::is_l2() { "l2" } else { "cos" },
        target_met,
        w.len(),
        done as f64 / (stream_s - shift.as_secs_f64()).max(1e-9),
        status("VmHWM:"),
        status("RssAnon:"),
        status("RssFile:"),
        load1.trim(),
        load2.trim(),
        crate::PIN,
        arm.bg_json(),
        crate::arms::mmap_mib(),
        crate::arms::cache_mib(),
        s.by_tenth(done),
        arm.profile_json(),
        s.json(),
        ad.json(),
        up.json(),
        de.json()
    );
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(a.req("out"))?;
    writeln!(f, "{line}")?;
    println!(
        "{label} n={n} rep={rep}: load {load_s:.1}s, stream {stream_s:.1}s, setting {setting}"
    );
    Ok(())
}
