//! `bk_maintain` as `run` calls it: on a second thread beside the stream (`maintain_concurrent`) or after each write, held back while a
//! checkpoint is scored, and drained after the last operation, with the CPU and time of the calls that did work.
use crate::driver::MaintThread;
use crate::ffi::Index;
use crate::memstat::ThreadClock;
use bakeoff_stream::proc::cpu_s;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// An idle process: less than a tenth of a core over a window.
const IDLE_WINDOW: Duration = Duration::from_millis(500);
const IDLE_CPU_S: f64 = 0.05;

#[derive(Default)]
struct Shared {
    stop: Arc<AtomicBool>,
    /// no new call starts while this is set (a call that is running goes on)
    hold: AtomicBool,
    /// a call is running on the maintenance thread
    active: AtomicBool,
    calls: AtomicU64,
    /// polls that had nothing to do, and the CPU of the calling thread in them
    idle_polls: AtomicU64,
    idle_ns: AtomicU64,
    /// the calling thread's own CPU in calls that did work
    work_own_ns: AtomicU64,
    busy_us: AtomicU64,
    cpu_us: AtomicU64,
    max_us: AtomicU64,
    error: Mutex<Option<String>>,
    /// the CPU clock of the maintenance thread
    clock: std::sync::OnceLock<ThreadClock>,
}
impl Shared {
    /// One call. `other` reads the CPU of the driver thread when the call runs beside it: the call's CPU is that of the whole process without
    /// it, so that worker threads of a rebuild count; so do any other threads at work during the call, which makes the figure an upper bound.
    fn call(&self, idx: &Index, other: Option<&ThreadClock>) -> Option<bool> {
        let t = Instant::now();
        let own = ThreadClock::of_this_thread();
        let (p0, o0, c0) = (cpu_s(), other.map_or(0.0, ThreadClock::s), own.s());
        match idx.maintain(20_000) {
            Ok(true) => {
                let cpu = (cpu_s() - p0) - (other.map_or(0.0, ThreadClock::s) - o0);
                let us = t.elapsed().as_micros() as u64;
                self.calls.fetch_add(1, SeqCst);
                self.busy_us.fetch_add(us, SeqCst);
                self.cpu_us.fetch_add((cpu.max(0.0) * 1e6) as u64, SeqCst);
                self.work_own_ns
                    .fetch_add(((own.s() - c0).max(0.0) * 1e9) as u64, SeqCst);
                self.max_us.fetch_max(us, SeqCst);
                Some(true)
            }
            Ok(false) => {
                self.idle_polls.fetch_add(1, SeqCst);
                self.idle_ns
                    .fetch_add(((own.s() - c0).max(0.0) * 1e9) as u64, SeqCst);
                Some(false)
            }
            Err(e) => {
                *self.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.to_string());
                None
            }
        }
    }
}

/// What the drain at the end of the stream took.
#[derive(Default)]
pub struct Drain {
    pub wall_s: f64,
    pub cpu_s: f64,
    pub calls_with_work: u64,
    /// false when the adapter still had work after `--max-drain-s`
    pub complete: bool,
}

pub struct Maint {
    idx: Arc<Index>,
    on: bool,
    concurrent: bool,
    s: Arc<Shared>,
    thread: Option<MaintThread>,
}

impl Maint {
    pub fn start(idx: Arc<Index>) -> Maint {
        let caps = idx.caps();
        let (on, concurrent) = (caps.maintain, caps.maintain && caps.maintain_concurrent);
        let s = Arc::new(Shared::default());
        let thread = concurrent.then(|| {
            let (idx, s2) = (idx.clone(), s.clone());
            let driver = ThreadClock::of_this_thread();
            MaintThread::start(s.stop.clone(), move || {
                let _ = s2.clock.set(ThreadClock::of_this_thread());
                while !s2.stop.load(SeqCst) {
                    if s2.hold.load(SeqCst) {
                        std::thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    s2.active.store(true, SeqCst);
                    // the driver sets `hold` and then reads `active`: one of the two sees the other
                    let did = if s2.hold.load(SeqCst) {
                        Some(false)
                    } else {
                        s2.call(&idx, Some(&driver))
                    };
                    s2.active.store(false, SeqCst);
                    match did {
                        Some(true) => {}
                        Some(false) => std::thread::sleep(Duration::from_millis(1)),
                        None => return,
                    }
                }
            })
        });
        while concurrent && s.clock.get().is_none() {
            std::thread::yield_now();
        }
        Maint {
            idx,
            on,
            concurrent,
            s,
            thread,
        }
    }
    /// After a write, when the adapter's maintenance does not run beside the driver.
    pub fn inline_after_write(&self) -> bool {
        if self.on && !self.concurrent {
            loop {
                match self.s.call(&self.idx, None) {
                    Some(true) => {}
                    Some(false) => break,
                    None => return false,
                }
            }
        }
        true
    }
    pub fn hold(&self, on: bool) {
        self.s.hold.store(on, SeqCst);
    }
    /// True when no maintenance can be running now or start before `hold(false)`: the CPU of the process is then the driver's own work.
    pub fn quiet(&self) -> bool {
        !self.concurrent || (self.s.hold.load(SeqCst) && !self.s.active.load(SeqCst))
    }
    /// The wait for an adapter's own threads alone, before there is a maintenance thread. Seconds waited, and whether they came to rest.
    pub fn wait_idle(idx: &Index, max: Duration) -> (f64, bool) {
        let t = Instant::now();
        while idx.caps().background_work {
            let p = cpu_s();
            std::thread::sleep(IDLE_WINDOW);
            if cpu_s() - p < IDLE_CPU_S {
                break;
            }
            if t.elapsed() >= max {
                return (t.elapsed().as_secs_f64(), false);
            }
        }
        (t.elapsed().as_secs_f64(), true)
    }
    /// After `hold(true)`: waits, at most `max`, until no maintenance runs: the call that was running has ended, and an adapter with threads
    /// of its own (`background_work`) leaves the process idle. Returns the seconds waited and whether it ended.
    pub fn wait_quiet(&self, max: Duration) -> (f64, bool) {
        let t = Instant::now();
        while self.concurrent && self.s.active.load(SeqCst) {
            if t.elapsed() >= max {
                return (t.elapsed().as_secs_f64(), false);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let ended = Maint::wait_idle(&self.idx, max.saturating_sub(t.elapsed())).1;
        (t.elapsed().as_secs_f64(), ended)
    }
    pub fn idle_polls(&self) -> u64 {
        self.s.idle_polls.load(SeqCst)
    }
    pub fn idle_cpu_s(&self) -> f64 {
        self.s.idle_ns.load(SeqCst) as f64 / 1e9
    }
    /// The CPU of the calling thread in the calls that did work, seconds.
    pub fn work_thread_cpu_s(&self) -> f64 {
        self.s.work_own_ns.load(SeqCst) as f64 / 1e9
    }
    /// CPU seconds of the maintenance thread so far (0 without one); readable while the thread lives, so before `drain`.
    pub fn thread_cpu_s(&self) -> f64 {
        self.s.clock.get().map_or(0.0, ThreadClock::s)
    }
    /// Stops the thread (its running call ends first) and calls `bk_maintain` until it has no more work.
    pub fn drain(&mut self, max: Duration) -> Drain {
        let t = Instant::now();
        let p0 = cpu_s();
        let before = self.s.calls.load(SeqCst);
        if let Some(th) = self.thread.take() {
            th.stop_and_join();
        }
        let mut complete = true;
        if self.on && self.error().is_none() {
            while self.s.call(&self.idx, None) == Some(true) {
                if t.elapsed() > max {
                    complete = false;
                    break;
                }
            }
        }
        // threads of the library's own may still be at what the last calls started: wait until the process is idle
        while self.idx.caps().background_work && complete {
            let p = cpu_s();
            std::thread::sleep(IDLE_WINDOW);
            if cpu_s() - p < IDLE_CPU_S {
                break;
            }
            complete = t.elapsed() <= max;
        }
        Drain {
            wall_s: t.elapsed().as_secs_f64(),
            cpu_s: cpu_s() - p0,
            calls_with_work: self.s.calls.load(SeqCst) - before,
            complete,
        }
    }
    pub fn error(&self) -> Option<String> {
        self.s
            .error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
    pub fn calls(&self) -> u64 {
        self.s.calls.load(SeqCst)
    }
    pub fn busy_ms(&self) -> u64 {
        self.s.busy_us.load(SeqCst) / 1000
    }
    pub fn cpu_s(&self) -> f64 {
        self.s.cpu_us.load(SeqCst) as f64 / 1e6
    }
    pub fn longest_call_ms(&self) -> u64 {
        self.s.max_us.load(SeqCst) / 1000
    }
}
