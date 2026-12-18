//! The parts that the gate programs of the release gates have in common (`scale_gate.rs`, issue #321, and `small_gate.rs`, issue #331): the
//! output line, the readers of /proc, the host of the tier, the random numbers of `java.util.SplittableRandom`, the percentile, and the reader
//! of a bars file. It is included with `#[path]`; it is not part of the library, and each program uses a part of it.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tiervec::{BuildKind, HostEnv, Permit};

pub type Res<T> = Result<T, String>;
pub type Timers = Arc<(Mutex<Vec<(Instant, tiervec::Task)>>, Condvar)>;

pub fn e<T: std::fmt::Display>(x: T) -> String {
    x.to_string()
}

pub static PHASE: Mutex<String> = Mutex::new(String::new());

pub fn phase() -> String {
    PHASE.lock().unwrap().clone()
}

/// a line that the starting process can read as soon as this returns: a kill takes what is still in the buffer of the stream
pub fn say(line: impl AsRef<str>) {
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

pub fn num(v: f64) -> String {
    if v.is_nan() {
        "NaN".into()
    } else if v == v.round() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v:.6}")
    }
}

pub fn utc_of(t: SystemTime) -> String {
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
pub fn utc(i: Instant) -> String {
    let ago = Instant::now().saturating_duration_since(i);
    utc_of(SystemTime::now() - ago)
}

pub fn read_lines(p: &str) -> Vec<String> {
    fs::read_to_string(p)
        .map(|s| s.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// a field of /proc/self/status in kB, or -1
pub fn status_kb(key: &str) -> i64 {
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

pub fn sh(cmd: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(cmd).args(args).output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// the host of the tier: a fixed pool of threads, a timer, a memory budget, and every build permitted except while it holds builds back
pub struct Host {
    pub budget: u64,
    pub threads: usize,
    /// false: the host has no timer, `schedule` refuses and the library asks for `maintain()` calls instead
    timers: bool,
    /// true while the answers before and after a restart are taken: a seal or a merge between two of them would change them
    pub hold: AtomicBool,
    tx: Mutex<Sender<tiervec::Task>>,
    timer: Timers,
}

impl Host {
    pub fn new(budget: u64, threads: usize) -> Arc<Host> {
        Host::with_timers(budget, threads, true)
    }

    pub fn with_timers(budget: u64, threads: usize, timers: bool) -> Arc<Host> {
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
        if timers {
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
        }
        Arc::new(Host {
            budget,
            threads,
            timers,
            hold: AtomicBool::new(false),
            tx: Mutex::new(tx),
            timer,
        })
    }
}

impl Host {
    /// the tasks that wait in the timer (each holds what the tier that asked for it put in its closure)
    pub fn pending_timers(&self) -> usize {
        self.timer.0.lock().unwrap().len()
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
        if !self.timers {
            return false;
        }
        let (lock, cv) = &*self.timer;
        lock.lock().unwrap().push((Instant::now() + delay, task));
        cv.notify_all();
        true
    }
}

/// `java.util.SplittableRandom`, so that the churn order and the writer's choices are those of the Java program
pub struct Splittable(pub u64);

impl Splittable {
    pub const GAMMA: u64 = 0x9e37_79b9_7f4a_7c15;

    pub fn next_seed(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(Self::GAMMA);
        self.0
    }

    pub fn mix64(mut z: u64) -> u64 {
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn mix32(mut z: u64) -> u32 {
        z = (z ^ (z >> 33)).wrapping_mul(0x62a9_d9ed_7997_05f5);
        (((z ^ (z >> 28)).wrapping_mul(0xcb24_d0a5_c88c_35b3)) >> 32) as u32
    }

    pub fn next_long(&mut self) -> u64 {
        let s = self.next_seed();
        Self::mix64(s)
    }

    /// `java.util.SplittableRandom.nextDouble`: 53 random bits, in [0, 1)
    pub fn next_double(&mut self) -> f64 {
        (self.next_long() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    pub fn next_int_bound(&mut self, bound: i32) -> i32 {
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

    pub fn next_long_bound(&mut self, bound: i64) -> i64 {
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

pub fn pct(sorted: &[u64], p: f64) -> u64 {
    if sorted.is_empty() {
        0
    } else {
        sorted[((p * sorted.len() as f64).floor() as usize).min(sorted.len() - 1)]
    }
}

pub fn read_props(path: &Path) -> Res<BTreeMap<String, String>> {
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
