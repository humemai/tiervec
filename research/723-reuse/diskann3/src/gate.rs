//! The write gate of one arm: the main thread (the operations of the stream) and the background thread of the arm (the sweep of dangling
//! edges of DiskANN3, the publishes of tiervec's maintenance) share one in-process writer lease, as a host with one writer (HumemDB) has.
//! The main thread has priority: the background thread takes the gate only when the main thread neither holds it nor waits for it, and it
//! holds it for one bounded slice (the caller sizes the slice, see `arms::run_sweeper`). The main thread's wait for the gate and for SQLite's own
//! write lock is recorded apart from its work.
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

#[derive(Default)]
struct State {
    main_waiting: u32,
    main_in: bool,
    bg_in: bool,
}
#[derive(Default)]
struct Stats {
    /// how long the background thread held the gate, one entry per hold (microseconds)
    holds: Vec<u64>,
    /// tries of the background thread that found the main thread waiting or inside
    refused: u64,
    /// one entry per hold: (start in microseconds since the gate was made, hold, part before the commit, the commit with its checkpoint)
    detail: Vec<(u64, u64, u64, u64)>,
    /// the stalls of the disk probe (see `Gate::probe_disk`): (start in microseconds since the gate was made, the time of a small durable write)
    stalls: Vec<(u64, u64)>,
    disk_max_us: u64,
    disk_samples: u64,
}
#[derive(Default)]
pub struct Gate {
    st: Mutex<State>,
    cv: Condvar,
    stats: Mutex<Stats>,
    born: Option<Instant>,
    /// the parts of the hold in progress, set by `note` before the guard is dropped
    parts: Mutex<(u64, u64)>,
}
pub struct MainGuard<'a> {
    gate: &'a Gate,
    /// microseconds the main thread waited for the gate
    pub waited_us: u64,
}
pub struct BgGuard<'a> {
    gate: &'a Gate,
    t0: Instant,
}

impl Gate {
    pub fn new() -> Arc<Gate> {
        Arc::new(Gate {
            born: Some(Instant::now()),
            ..Gate::default()
        })
    }
    fn since_birth_us(&self, t: Instant) -> u64 {
        self.born
            .map_or(0, |b| t.saturating_duration_since(b).as_micros() as u64)
    }
    /// the background thread tells how the hold in progress divides: the part before the commit, and the commit (which holds the checkpoint
    /// that SQLite runs after it)
    pub fn note(&self, body_us: u64, commit_us: u64) {
        *self.parts.lock().unwrap() = (body_us, commit_us);
    }
    /// A probe of the disk of the database, to tell a stall of the disk from work of ours: every 50 ms it writes 4 KiB to a file next to the
    /// database and syncs it, and the time of the call is recorded. A call over 100 ms is kept with its time, so a long hold can be matched to
    /// a stall of the disk at that moment (same clock as the holds).
    pub fn probe_disk(
        self: &Arc<Gate>,
        dir: &std::path::Path,
        stop: Arc<std::sync::atomic::AtomicBool>,
    ) -> std::thread::JoinHandle<()> {
        use std::io::{Seek, SeekFrom, Write};
        let gate = self.clone();
        let path = dir.join("disk-probe.tmp");
        std::thread::spawn(move || {
            let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&path)
            else {
                return;
            };
            let buf = [7u8; 4096];
            while !stop.load(std::sync::atomic::Ordering::Acquire) {
                let t = Instant::now();
                let ok = f.seek(SeekFrom::Start(0)).is_ok()
                    && f.write_all(&buf).is_ok()
                    && f.sync_data().is_ok();
                let us = t.elapsed().as_micros() as u64;
                if ok {
                    let mut st = gate.stats.lock().unwrap();
                    st.disk_samples += 1;
                    st.disk_max_us = st.disk_max_us.max(us);
                    if us > 100_000 && st.stalls.len() < 40 {
                        let at = gate.since_birth_us(t);
                        st.stalls.push((at, us));
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let _ = std::fs::remove_file(&path);
        })
    }
    /// the main thread enters: it waits for a background hold that is in progress (bounded by the slice), never for another main thread
    pub fn main(&self) -> MainGuard<'_> {
        let t = Instant::now();
        let mut s = self.st.lock().unwrap();
        s.main_waiting += 1;
        while s.bg_in {
            s = self.cv.wait(s).unwrap();
        }
        s.main_waiting -= 1;
        s.main_in = true;
        MainGuard {
            gate: self,
            waited_us: t.elapsed().as_micros() as u64,
        }
    }
    /// the background thread tries once: `None` when the main thread waits or holds, or another background hold is open
    pub fn try_bg(&self) -> Option<BgGuard<'_>> {
        let mut s = self.st.lock().unwrap();
        if s.main_waiting > 0 || s.main_in || s.bg_in {
            drop(s);
            self.stats.lock().unwrap().refused += 1;
            return None;
        }
        s.bg_in = true;
        *self.parts.lock().unwrap() = (0, 0);
        Some(BgGuard {
            gate: self,
            t0: Instant::now(),
        })
    }
    /// the holds of the background thread: count, p50, p99, max, total, and the refused tries
    pub fn json(&self) -> String {
        let mut st = self.stats.lock().unwrap();
        let refused = st.refused;
        st.holds.sort_unstable();
        let n = st.holds.len();
        let at = |p: f64| {
            if n == 0 {
                0
            } else {
                st.holds[((n - 1) as f64 * p).round() as usize]
            }
        };
        let mut top = st.detail.clone();
        top.sort_unstable_by_key(|d| std::cmp::Reverse(d.1));
        let top: Vec<String> = top
            .iter()
            .take(6)
            .map(|d| format!("[{},{},{},{}]", d.0, d.1, d.2, d.3))
            .collect();
        let stalls: Vec<String> = st
            .stalls
            .iter()
            .map(|d| format!("[{},{}]", d.0, d.1))
            .collect();
        format!(
            "\"holds\":{n},\"hold_p50_us\":{},\"hold_p99_us\":{},\"hold_max_us\":{},\"hold_total_us\":{},\"refused_tries\":{refused},\"hold_top_at_us_hold_body_commit\":[{}],\"disk_probe_samples\":{},\"disk_probe_max_us\":{},\"disk_stalls_at_us_dur\":[{}]",
            at(0.5),
            at(0.99),
            st.holds.last().copied().unwrap_or(0),
            st.holds.iter().sum::<u64>(),
            top.join(","),
            st.disk_samples,
            st.disk_max_us,
            stalls.join(",")
        )
    }
}
impl Drop for MainGuard<'_> {
    fn drop(&mut self) {
        self.gate.st.lock().unwrap().main_in = false;
        self.gate.cv.notify_all();
    }
}
impl Drop for BgGuard<'_> {
    fn drop(&mut self) {
        let us = self.t0.elapsed().as_micros() as u64;
        let (body, commit) = *self.gate.parts.lock().unwrap();
        let at = self.gate.since_birth_us(self.t0);
        let mut st = self.gate.stats.lock().unwrap();
        st.holds.push(us);
        st.detail.push((at, us, body, commit));
        drop(st);
        self.gate.st.lock().unwrap().bg_in = false;
        self.gate.cv.notify_all();
    }
}
