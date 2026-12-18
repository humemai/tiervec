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
    bytes: u64,
    cnt: [u64; 3],
    slow: Vec<(u64, usize)>,
}
impl Lat {
    fn push(&mut self, us: u64, sch: u64, idx: usize) {
        self.us.push(us);
        self.sch.push(sch);
        self.slow.push((sch, idx));
        if self.slow.len() > 64 {
            self.slow.sort_unstable_by(|a, b| b.cmp(a));
            self.slow.truncate(5);
        }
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
        self.slow.sort_unstable_by(|a, b| b.cmp(a));
        let slow: Vec<String> = self
            .slow
            .iter()
            .take(3)
            .map(|(u, i)| format!("[{u},{i}]"))
            .collect();
        format!(
            "{{\"n\":{n},\"mean_us\":{mean:.1},\"p50_us\":{},\"p99_us\":{},\"max_us\":{},\"sched_p50_us\":{},\"sched_p99_us\":{},\"sched_max_us\":{},\"over_100ms\":{over100},\"over_1s\":{over1000},\"slowest\":[{}],\"bytes_per_op\":{:.0},\"nbr_reads_per_op\":{:.1},\"nbr_writes_per_op\":{:.1},\"vec_reads_per_op\":{:.1}}}",
            pct(&mut self.us, 0.5),
            pct(&mut self.us, 0.99),
            self.us.iter().max().copied().unwrap_or(0),
            pct(&mut self.sch, 0.5),
            pct(&mut self.sch, 0.99),
            self.sch.iter().max().copied().unwrap_or(0),
            slow.join(","),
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
    Ok((recall(&got, truth), lat))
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
    let load1 = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let mut w = Workload::new(seed, n, 5000, &mix);

    // the slow loads (DiskANN3 inserts one row at a time) are done once and copied: `--template` names the folder of the copies
    let tpl = a
        .get("template")
        .map(|d| Path::new(&d).join(format!("{kind}-{n}.base.db")));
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

    // the static part: recall and latency per setting at checkpoint 0, and the setting for the stream
    let mut sw = String::new();
    let mut chosen = None;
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
        if r > best_r {
            (best, best_r) = (s, r);
        }
        if chosen.is_none() && r >= target {
            chosen = Some(s);
        }
    }
    let setting = fixed.or(chosen).unwrap_or(best);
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
        let k0 = diskann3_sqlite_proto::counters();
        let t = Instant::now();
        let (c, probe): (usize, Option<(u32, usize)>) = match op {
            Op::Search(qi) => {
                let r = arm.search(&qs[qi])?;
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
        cls[c].push(us, sch, i);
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
            let (r, mut lat) = sweep(arm.as_mut(), &qs, &truth[c])?;
            let live = w.len();
            let (db_b, wal_b) = (fsize(&db, ""), fsize(&db, "-wal"));
            let _ = write!(
                ck,
                "{}{{\"ckpt\":{c},\"op\":{i},\"live\":{live},\"written_over_n\":{:.3},\"recall\":{r:.4},\"idle_p50_us\":{},\"idle_p99_us\":{},\"db_bytes\":{db_b},\"wal_bytes\":{wal_b}}}",
                if ck.is_empty() { "" } else { "," },
                written as f64 / n as f64,
                pct(&mut lat, 0.5),
                pct(&mut lat, 0.99)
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
    let load2 = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let [s, ad, up, de] = &mut cls;
    let line = format!(
        "{{\"arm\":\"{label}\",\"metric\":\"{}\",\"kind\":\"{kind}\",\"aborted_at_op\":{aborted},\"ops_done\":{done},\"cpu_s_per_1000_ops\":{cpu_per_1k:.2},\"bytes_written_per_changed_row\":{bytes_per_write:.0},\"mix\":\"{mix}\",\"rate\":{rate},\"n\":{n},\"ops\":{ops},\"seed\":{seed},\"rep\":{rep},\"setting\":{setting},\"target\":{target},\"load_s\":{load_s:.2},\"size_after_load\":{size0},\"size_end\":{size_end},\"live_end\":{},\"stream_s\":{stream_s:.1},\"achieved_ops_s\":{:.1},\"violations_deleted_returned\":{viol},\"probe_checked\":{checked},\"probe_not_found\":{notfound},\"vmhwm_load_kib\":{hwm_load},\"vmhwm_end_kib\":{},\"rss_max_stream_kib\":{rss_max},\"rss_anon_end_kib\":{},\"rss_file_end_kib\":{},\"loadavg_start\":\"{}\",\"loadavg_end\":\"{}\",\"sweep\":[{sw}],\"checkpoints\":[{ck}],\"search\":{},\"add\":{},\"update\":{},\"delete\":{}}}",
        if crate::arms::is_l2() { "l2" } else { "cos" },
        w.len(),
        done as f64 / (stream_s - shift.as_secs_f64()).max(1e-9),
        status("VmHWM:"),
        status("RssAnon:"),
        status("RssFile:"),
        load1.trim(),
        load2.trim(),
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
