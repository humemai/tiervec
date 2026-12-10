//! Background maintenance (phase 6 of docs/RUST-PARITY.md, issue #418): a tier seals by itself when its tail is full, on its own worker or on
//! the executor of a host, and reports `Health`, `await_idle` and `await_capacity`.

#![cfg(not(any(loom, shuttle)))]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tiervec::{
    BuildKind, Config, Health, HostEnv, Metric, Permit, SumOrder, Task, TieredIndex, standalone,
};

const DIM: usize = 8;

fn vector(id: i64) -> Vec<f32> {
    (0..DIM)
        .map(|d| ((id * 31 + d as i64 * 7) % 97) as f32 / 97.0)
        .collect()
}

fn config() -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.build_threads = 1;
    c.small_limit = 0;
    c.tail_limit = 40;
    c.tail_age_ms = 0;
    c.max_segments = 64;
    c.merge_fan = 64;
    c.merge_rate_per_sec = 0;
    c
}

/// A host whose executor runs a task on the calling thread, and that can refuse tasks or builds.
struct Host {
    refuse_tasks: AtomicBool,
    refuse_builds: AtomicBool,
    tasks: AtomicU64,
}

impl Host {
    fn new() -> Arc<Host> {
        Arc::new(Host {
            refuse_tasks: AtomicBool::new(false),
            refuse_builds: AtomicBool::new(false),
            tasks: AtomicU64::new(0),
        })
    }
}

impl HostEnv for Host {
    fn spawn(&self, task: Task) {
        task();
    }
    fn try_spawn(&self, task: Task) -> Result<(), Task> {
        if self.refuse_tasks.load(Ordering::SeqCst) {
            return Err(task);
        }
        self.tasks.fetch_add(1, Ordering::SeqCst);
        task();
        Ok(())
    }
    fn acquire_build(&self, _kind: BuildKind, _bytes: u64) -> Option<Permit> {
        if self.refuse_builds.load(Ordering::SeqCst) {
            None
        } else {
            Some(Permit::with_release(|| {}))
        }
    }
    fn schedule(&self, _task: Task, _delay: Duration) -> bool {
        false
    }
}

fn fill(t: &TieredIndex, from: i64, n: i64) {
    for id in from..from + n {
        t.add(id, &vector(id)).unwrap();
    }
}

fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_tier_on_a_host_seals_when_its_tail_is_full() {
    let host = Host::new();
    let t = TieredIndex::create_in(DIM, Metric::L2, config(), host.clone())
        .unwrap()
        .shared();
    fill(&t, 0, 100);
    assert!(host.tasks.load(Ordering::SeqCst) > 0);
    assert!(t.segment_count() >= 1, "the full tail was sealed");
    assert_eq!(t.len(), 100);
    assert_eq!(t.health(), Health::Ok);
    assert!(t.await_idle(Duration::from_secs(10)));
    assert!(!t.worker_alive(), "a tier on a host has no worker");
}

#[test]
fn a_refusing_executor_is_failed_until_it_accepts_again() {
    let host = Host::new();
    let t = TieredIndex::create_in(DIM, Metric::L2, config(), host.clone())
        .unwrap()
        .shared();
    host.refuse_tasks.store(true, Ordering::SeqCst);
    fill(&t, 0, 60);
    assert_eq!(t.health(), Health::Failed);
    assert!(t.last_error().is_some());
    assert_eq!(t.segment_count(), 0);
    host.refuse_tasks.store(false, Ordering::SeqCst);
    fill(&t, 100, 1);
    assert_eq!(t.health(), Health::Ok);
    assert!(
        t.last_error().is_some(),
        "as in Java the refusal stays the last error beside Ok"
    );
    assert!(t.segment_count() >= 1);
}

#[test]
fn a_refused_build_is_a_deferral_and_is_retried() {
    let host = Host::new();
    let t = TieredIndex::create_in(DIM, Metric::L2, config(), host.clone())
        .unwrap()
        .shared();
    host.refuse_builds.store(true, Ordering::SeqCst);
    fill(&t, 0, 50);
    assert_eq!(t.segment_count(), 0);
    assert_eq!(t.health(), Health::Ok, "a refusal is not a failure");
    host.refuse_builds.store(false, Ordering::SeqCst);
    until("the retry", || {
        t.maintain();
        t.segment_count() >= 1
    });
    assert_eq!(t.len(), 50);
}

#[test]
fn the_worker_seals_a_full_tail_and_health_follows_it() {
    let t =
        Arc::new(TieredIndex::create_with(DIM, Metric::L2, config(), SumOrder::Scalar).unwrap());
    assert!(!t.worker_alive());
    let worker = t.spawn_merge_worker(Duration::from_millis(10));
    until("the worker starts", || t.worker_alive());
    fill(&t, 0, 200);
    assert!(t.await_idle(Duration::from_secs(20)));
    assert!(t.segment_count() >= 1);
    assert_eq!(t.len(), 200);
    assert_eq!(t.health(), Health::Ok);
    assert!(t.await_capacity(Duration::from_secs(1)));
    drop(worker);
    assert!(!t.worker_alive());
    assert_eq!(
        t.health(),
        Health::Ok,
        "a worker that was stopped is not a failure"
    );
}

#[test]
fn a_tier_without_maintenance_does_not_wait_for_capacity() {
    let t = TieredIndex::create_with(DIM, Metric::L2, config(), SumOrder::Scalar).unwrap();
    fill(&t, 0, 160); // the hard limit: 4 * 40 rows
    assert!(t.seal_due());
    let started = Instant::now();
    assert!(
        !t.await_capacity(Duration::from_secs(10)),
        "nothing makes room"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "it does not wait for a maintenance that is not there: {:?}",
        started.elapsed()
    );
    assert!(!t.await_idle(Duration::from_millis(50)), "nothing seals it");
    t.seal_now().unwrap();
    assert!(t.await_idle(Duration::from_millis(50)));
    let _ = standalone();
}

/// A host that queues its tasks (the executor of a host that runs them later) or runs them at once, and that can refuse tasks or builds: the host
/// of `MaintainProbe.java` (rust/interop).
struct ProbeHost {
    refuse_tasks: AtomicBool,
    refuse_builds: AtomicBool,
    queueing: AtomicBool,
    tasks: AtomicU64,
    queue: std::sync::Mutex<std::collections::VecDeque<Task>>,
    timed: AtomicBool,
    kinds: std::sync::Mutex<Vec<String>>,
    released: Arc<AtomicU64>,
    delays_ms: std::sync::Mutex<Vec<u64>>,
    timer: std::sync::Mutex<Vec<Task>>,
    counter_names: std::sync::Mutex<Vec<String>>,
    gauge_names: std::sync::Mutex<Vec<String>>,
    counted: Arc<std::sync::Mutex<std::collections::BTreeMap<String, Arc<AtomicU64>>>>,
}

/// the sink of `ProbeHost`: it writes down the names that it is asked for and adds up the increments
struct ProbeSink(Arc<ProbeHost>);

impl tiervec::MetricSink for ProbeSink {
    fn counter(&self, name: &str) -> Box<dyn Fn(u64) + Send + Sync> {
        self.0.counter_names.lock().unwrap().push(name.to_string());
        let cell = self
            .0
            .counted
            .lock()
            .unwrap()
            .entry(name.to_string())
            .or_default()
            .clone();
        Box::new(move |n| {
            cell.fetch_add(n, Ordering::SeqCst);
        })
    }
    fn gauge(&self, name: &str, _value: Box<dyn Fn() -> u64 + Send + Sync>) {
        self.0.gauge_names.lock().unwrap().push(name.to_string());
    }
}

impl ProbeHost {
    fn new(queueing: bool) -> Arc<ProbeHost> {
        Arc::new(ProbeHost {
            refuse_tasks: AtomicBool::new(false),
            refuse_builds: AtomicBool::new(false),
            queueing: AtomicBool::new(queueing),
            tasks: AtomicU64::new(0),
            queue: std::sync::Mutex::new(std::collections::VecDeque::new()),
            timed: AtomicBool::new(false),
            kinds: std::sync::Mutex::new(Vec::new()),
            released: Arc::new(AtomicU64::new(0)),
            delays_ms: std::sync::Mutex::new(Vec::new()),
            timer: std::sync::Mutex::new(Vec::new()),
            counter_names: std::sync::Mutex::new(Vec::new()),
            gauge_names: std::sync::Mutex::new(Vec::new()),
            counted: Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::new())),
        })
    }

    fn queued(&self) -> usize {
        self.queue.lock().unwrap().len()
    }

    /// runs the oldest queued task and no other: what it queues meanwhile stays queued
    fn run_one(&self) -> bool {
        let next = self.queue.lock().unwrap().pop_front();
        match next {
            Some(task) => {
                task();
                true
            }
            None => false,
        }
    }

    fn run_queued(&self) {
        loop {
            // the lock is let go before the task runs: a task may queue another
            let next = self.queue.lock().unwrap().pop_front();
            let Some(task) = next else { break };
            task();
        }
    }
}

impl HostEnv for ProbeHost {
    fn spawn(&self, task: Task) {
        let _ = self.try_spawn(task);
    }
    fn try_spawn(&self, task: Task) -> Result<(), Task> {
        if self.refuse_tasks.load(Ordering::SeqCst) {
            return Err(task);
        }
        self.tasks.fetch_add(1, Ordering::SeqCst);
        if self.queueing.load(Ordering::SeqCst) {
            self.queue.lock().unwrap().push_back(task);
        } else {
            task();
        }
        Ok(())
    }
    fn acquire_build(&self, kind: BuildKind, _bytes: u64) -> Option<Permit> {
        if self.refuse_builds.load(Ordering::SeqCst) {
            return None;
        }
        self.kinds
            .lock()
            .unwrap()
            .push(format!("{kind:?}").to_uppercase());
        let released = self.released.clone();
        Some(Permit::with_release(move || {
            released.fetch_add(1, Ordering::SeqCst);
        }))
    }
    fn schedule(&self, task: Task, delay: Duration) -> bool {
        if !self.timed.load(Ordering::SeqCst) {
            return false;
        }
        self.delays_ms
            .lock()
            .unwrap()
            .push(delay.as_millis() as u64);
        self.timer.lock().unwrap().push(task);
        true
    }
}

/// The script of `MaintainProbe.java`, step for step, with the same observations.
fn probe_script() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut obs = |scenario: &str, key: &str, value: String| {
        out.push((format!("{scenario}\t{key}"), value));
    };
    let mut cfg = config();
    cfg.vector_storage = tiervec::VectorStorage::Heap;
    let health = |h: Health| {
        match h {
            Health::Ok => "OK",
            Health::Degraded => "DEGRADED",
            Health::Failed => "FAILED",
        }
        .to_string()
    };
    let state = |obs: &mut dyn FnMut(&str, &str, String),
                 s: &str,
                 step: &str,
                 t: &TieredIndex,
                 host: &ProbeHost| {
        let m: std::collections::HashMap<&str, u64> = t.metrics().into_iter().collect();
        let k = |key: &str| format!("{step}.{key}");
        obs(s, &k("segments"), t.segment_count().to_string());
        obs(s, &k("tail"), t.pending_tail().to_string());
        obs(s, &k("live"), t.len().to_string());
        obs(s, &k("health"), health(t.health()));
        obs(s, &k("workerAlive"), t.worker_alive().to_string());
        obs(s, &k("activity"), t.activity().to_string());
        obs(s, &k("hasError"), t.last_error().is_some().to_string());
        obs(
            s,
            &k("tasks"),
            (host.tasks.load(Ordering::SeqCst) > 0).to_string(),
        );
        obs(s, &k("seals"), m["tiervec.seals"].to_string());
        obs(s, &k("failures"), m["tiervec.failures"].to_string());
        obs(
            s,
            &k("deferrals"),
            (m["tiervec.deferredBuilds"] > 0).to_string(),
        );
        obs(
            s,
            &k("backpressure"),
            (m["tiervec.backpressureWaits"] > 0).to_string(),
        );
    };
    let make = |host: &Arc<ProbeHost>| {
        TieredIndex::create_in(DIM, Metric::L2, cfg.clone(), host.clone())
            .unwrap()
            .shared()
    };
    let make_aged = |host: &Arc<ProbeHost>| {
        let mut aged = cfg.clone();
        aged.tail_age_ms = 1000;
        TieredIndex::create_in(DIM, Metric::L2, aged, host.clone())
            .unwrap()
            .shared()
    };
    let wait = |ms: u64| Duration::from_millis(ms);
    {
        let host = ProbeHost::new(false);
        let t = make(&host);
        state(&mut obs, "A", "empty", &t, &host);
        obs("A", "empty.idle", t.await_idle(wait(50)).to_string());
        obs(
            "A",
            "empty.capacity",
            t.await_capacity(wait(50)).to_string(),
        );
        host.refuse_builds.store(true, Ordering::SeqCst);
        fill(&t, 0, 50);
        state(&mut obs, "A", "refusedBuild", &t, &host);
        host.refuse_builds.store(false, Ordering::SeqCst);
        let end = Instant::now() + Duration::from_secs(20);
        while t.segment_count() < 1 && Instant::now() < end {
            t.maintain();
            std::thread::sleep(wait(5));
        }
        state(&mut obs, "A", "retried", &t, &host);
        obs("A", "retried.idle", t.await_idle(wait(2000)).to_string());
        host.refuse_tasks.store(true, Ordering::SeqCst);
        fill(&t, 100, 60);
        state(&mut obs, "A", "refusedTask", &t, &host);
        host.refuse_tasks.store(false, Ordering::SeqCst);
        fill(&t, 200, 1);
        state(&mut obs, "A", "acceptedAgain", &t, &host);
        obs(
            "A",
            "acceptedAgain.idle",
            t.await_idle(wait(2000)).to_string(),
        );
    }
    {
        let host = ProbeHost::new(true);
        let t = make(&host);
        fill(&t, 0, 160);
        state(&mut obs, "B", "full", &t, &host);
        obs("B", "full.queued", host.queued().to_string());
        obs("B", "full.idle", t.await_idle(wait(50)).to_string());
        obs("B", "full.capacity", t.await_capacity(wait(50)).to_string());
        state(&mut obs, "B", "waited", &t, &host);
        host.run_queued();
        state(&mut obs, "B", "ran", &t, &host);
        obs(
            "B",
            "ran.capacity",
            t.await_capacity(wait(1000)).to_string(),
        );
        obs("B", "ran.idle", t.await_idle(wait(2000)).to_string());
    }
    {
        let host = ProbeHost::new(true);
        let t = make(&host);
        fill(&t, 0, 10);
        t.close();
        obs("C", "small.health", health(t.health()));
        obs("C", "small.idle", t.await_idle(wait(50)).to_string());
        obs(
            "C",
            "small.capacity",
            t.await_capacity(wait(50)).to_string(),
        );
        let host2 = ProbeHost::new(true);
        let u = make(&host2);
        fill(&u, 0, 45);
        u.close();
        obs("C", "due.health", health(u.health()));
        obs("C", "due.idle", u.await_idle(wait(50)).to_string());
        obs("C", "due.capacity", u.await_capacity(wait(50)).to_string());
        obs("C", "due.maintainDoesNothing", host2.queued().to_string());
        let host3 = ProbeHost::new(true);
        let w = make(&host3);
        fill(&w, 0, 160);
        w.close();
        obs("C", "full.capacity", w.await_capacity(wait(50)).to_string());
    }
    // D: the timer of the host
    {
        let host = ProbeHost::new(false);
        host.timed.store(true, Ordering::SeqCst);
        let t = make_aged(&host);
        let delays = |host: &ProbeHost| host.delays_ms.lock().unwrap().clone();
        fill(&t, 0, 1);
        obs("D", "age.calls", delays(&host).len().to_string());
        let first = delays(&host).first().copied().unwrap_or(0);
        obs(
            "D",
            "age.delayWithinAge",
            (1..=1000).contains(&first).to_string(),
        );
        fill(&t, 1, 1);
        obs("D", "sameTail.calls", delays(&host).len().to_string());
        // a tier without a seal by age, so that the only timer calls are the retries of a refused build
        let refusing = ProbeHost::new(false);
        refusing.timed.store(true, Ordering::SeqCst);
        refusing.refuse_builds.store(true, Ordering::SeqCst);
        refusing.queueing.store(true, Ordering::SeqCst);
        let t = make(&refusing);
        // the executor only queues: the row that makes the tail full queues one task, and nothing runs until the script runs it, one task for each
        // attempt, so that no pause can add an attempt. What a run queues stays queued (the timer task of the retry, below)
        fill(&t, 0, 40);
        obs("D", "fill.queued", refusing.queued().to_string());
        let list = |now: &[u64]| now.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
        obs("D", "fill.delays", list(&delays(&refusing)));
        for round in 0..4 {
            obs(
                "D",
                &format!("retry{round}.ran"),
                refusing.run_one().to_string(),
            );
            let now = delays(&refusing);
            obs("D", &format!("retry{round}.delays"), list(&now));
            obs(
                "D",
                &format!("retry{round}.queued"),
                refusing.queued().to_string(),
            );
            // the host's timer calls the task when the delay is over: a wait of at least the delay opens the back-off, and a longer one changes nothing
            std::thread::sleep(Duration::from_millis(now.last().copied().unwrap() + 10));
            let task = refusing.timer.lock().unwrap().pop().expect("a timer task");
            task();
            obs(
                "D",
                &format!("retry{round}.timerQueued"),
                refusing.queued().to_string(),
            );
        }
        let m: std::collections::HashMap<&str, u64> = t.metrics().into_iter().collect();
        obs(
            "D",
            "deferrals",
            (m["tiervec.deferredBuilds"] >= 3).to_string(),
        );
    }
    // E: the sink of the host
    {
        let host = ProbeHost::new(false);
        let t = make(&host);
        t.bind_metrics(&ProbeSink(host.clone()));
        obs(
            "E",
            "counters",
            host.counter_names.lock().unwrap().join(","),
        );
        obs("E", "gauges", host.gauge_names.lock().unwrap().join(","));
        fill(&t, 0, 45);
        let counted = |name: &str| {
            host.counted.lock().unwrap()[name]
                .load(Ordering::SeqCst)
                .to_string()
        };
        obs("E", "seals", counted("tiervec.seals"));
        obs("E", "sealedVectors", counted("tiervec.sealedVectors"));
        obs(
            "E",
            "backpressureWaits",
            counted("tiervec.backpressureWaits"),
        );
    }
    // F: a permit for each build
    {
        let host = ProbeHost::new(false);
        let t = make(&host);
        fill(&t, 0, 41);
        fill(&t, 100, 41);
        t.merge_now().unwrap();
        let kinds = host.kinds.lock().unwrap().clone();
        obs("F", "kinds", kinds.join(","));
        obs("F", "granted", kinds.len().to_string());
        obs(
            "F",
            "released",
            host.released.load(Ordering::SeqCst).to_string(),
        );
        obs("F", "segments", t.segment_count().to_string());
    }
    out
}

/// `MaintainProbe.java` runs the script on the Java build and writes what it saw; this crate runs the same script and must see the same. The
/// differences that are by design are listed here and in docs/RUST-PARITY.md (`host-health`): the figures that the Rust build does not keep
/// the way Java does are left out of the comparison, each with its reason. CI sets `TIERVEC_MAINTAIN_PROBE` to the file.
#[test]
fn java_maintenance_is_equal() {
    let Ok(path) = std::env::var("TIERVEC_MAINTAIN_PROBE") else {
        return;
    };
    let java: Vec<(String, String)> = std::fs::read_to_string(&path)
        .expect("the probe file of the JVM")
        .lines()
        .filter(|l| !l.starts_with("G\t")) // the heap accounting: tests/heap_share.rs
        .map(|l| {
            let (k, v) = l.rsplit_once('\t').unwrap();
            (k.to_string(), v.to_string())
        })
        .collect();
    let rust = probe_script();
    let mut wrong = Vec::new();
    let known: [&str; 0] = [];
    assert_eq!(java.len(), rust.len(), "the scripts have the same steps");
    for ((jk, jv), (rk, rv)) in java.iter().zip(&rust) {
        assert_eq!(jk, rk, "the same line");
        if jv != rv && !known.contains(&jk.as_str()) {
            wrong.push(format!("{jk}: java {jv}, rust {rv}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} lines differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
