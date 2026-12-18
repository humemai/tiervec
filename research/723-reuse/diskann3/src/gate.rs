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
}
#[derive(Default)]
pub struct Gate {
    st: Mutex<State>,
    cv: Condvar,
    stats: Mutex<Stats>,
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
        Arc::new(Gate::default())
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
        format!(
            "\"holds\":{n},\"hold_p50_us\":{},\"hold_p99_us\":{},\"hold_max_us\":{},\"hold_total_us\":{},\"refused_tries\":{refused}",
            at(0.5),
            at(0.99),
            st.holds.last().copied().unwrap_or(0),
            st.holds.iter().sum::<u64>()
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
        self.gate.stats.lock().unwrap().holds.push(us);
        self.gate.st.lock().unwrap().bg_in = false;
        self.gate.cv.notify_all();
    }
}
