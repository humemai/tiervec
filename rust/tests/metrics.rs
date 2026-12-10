//! `metrics()` and `bind_metrics` (phase 6 of docs/RUST-PARITY.md, issue #418): the numbers of a tier as names and values, and their push form.

#![cfg(not(any(loom, shuttle)))]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tiervec::{
    BuildKind, Config, HostEnv, MergeMode, Metric, MetricSink, Permit, SumOrder, Task, TieredIndex,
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
    c.max_segments = 64;
    c.merge_fan = 2;
    c
}

fn get(m: &[(&'static str, u64)], name: &str) -> u64 {
    m.iter().find(|(n, _)| *n == name).unwrap().1
}

#[derive(Default)]
struct Sink {
    counters: Mutex<HashMap<String, Arc<AtomicU64>>>,
    gauges: Mutex<HashMap<String, Box<dyn Fn() -> u64 + Send + Sync>>>,
}

impl MetricSink for Sink {
    fn counter(&self, name: &str) -> Box<dyn Fn(u64) + Send + Sync> {
        let c = Arc::new(AtomicU64::new(0));
        self.counters
            .lock()
            .unwrap()
            .insert(name.to_string(), Arc::clone(&c));
        Box::new(move |n| {
            c.fetch_add(n, Ordering::SeqCst);
        })
    }
    fn gauge(&self, name: &str, value: Box<dyn Fn() -> u64 + Send + Sync>) {
        self.gauges.lock().unwrap().insert(name.to_string(), value);
    }
}

struct Panicking;

impl MetricSink for Panicking {
    fn counter(&self, _name: &str) -> Box<dyn Fn(u64) + Send + Sync> {
        Box::new(|_| panic!("a sink that fails"))
    }
    fn gauge(&self, _name: &str, _value: Box<dyn Fn() -> u64 + Send + Sync>) {}
}

struct Host(Arc<dyn MetricSink>);

impl HostEnv for Host {
    fn spawn(&self, task: Task) {
        task();
    }
    fn acquire_build(&self, _kind: BuildKind, _bytes: u64) -> Option<Permit> {
        Some(Permit::with_release(|| {}))
    }
    fn metrics(&self) -> Option<Arc<dyn MetricSink>> {
        Some(Arc::clone(&self.0))
    }
    fn schedule(&self, _task: Task, _delay: Duration) -> bool {
        false
    }
}

fn two_seals_and_a_merge(t: &TieredIndex) {
    for round in 0..2 {
        for id in 0..50 {
            t.add(round * 1000 + id, &vector(round * 1000 + id))
                .unwrap();
        }
        assert!(t.seal_now().unwrap());
    }
    assert!(t.merge_now().unwrap());
}

#[test]
fn metrics_count_the_work_of_the_tier() {
    let t = TieredIndex::create_with(DIM, Metric::L2, config(), SumOrder::Scalar).unwrap();
    let m = t.metrics();
    assert_eq!(get(&m, "tiervec.seals"), 0);
    assert_eq!(get(&m, "tiervec.health"), 0);
    two_seals_and_a_merge(&t);
    let m = t.metrics();
    assert_eq!(get(&m, "tiervec.seals"), 2);
    assert_eq!(get(&m, "tiervec.merges"), 1);
    assert_eq!(get(&m, "tiervec.sealedVectors"), 100);
    assert_eq!(get(&m, "tiervec.mergedVectors"), 100);
    assert_eq!(get(&m, "tiervec.adds"), 100);
    assert_eq!(get(&m, "tiervec.live"), 100);
    assert_eq!(get(&m, "tiervec.tailSize"), 0);
    assert_eq!(get(&m, "tiervec.segments"), 1);
    assert_eq!(get(&m, "tiervec.mergeWriteAmpThousandths"), 1000);
    assert_eq!(get(&m, "tiervec.totalWriteAmpThousandths"), 2000);
    assert!(get(&m, "tiervec.bytesHeld") > 0);
    let names: Vec<&str> = m.iter().map(|(n, _)| *n).collect();
    assert!(names.iter().all(|n| n.starts_with("tiervec.")));
    assert_eq!(names[0], "tiervec.seals");
}

#[test]
fn a_sink_gets_the_gauges_and_each_increment() {
    let sink = Arc::new(Sink::default());
    let host = Arc::new(Host(sink.clone()));
    let t = TieredIndex::create_in_with(DIM, Metric::L2, config(), SumOrder::Scalar, host)
        .unwrap()
        .shared();
    two_seals_and_a_merge(&t);
    let counters = sink.counters.lock().unwrap();
    let seen = |n: &str| counters[n].load(Ordering::SeqCst);
    assert_eq!(seen("tiervec.seals"), 2);
    assert_eq!(seen("tiervec.merges"), 1);
    assert_eq!(seen("tiervec.sealedVectors"), 100);
    let gauges = sink.gauges.lock().unwrap();
    assert_eq!(gauges["tiervec.live"](), 100);
    assert_eq!(gauges["tiervec.segments"](), 1);
}

#[test]
fn a_sink_that_panics_does_not_disturb_the_tier() {
    let host = Arc::new(Host(Arc::new(Panicking)));
    let t = TieredIndex::create_in_with(DIM, Metric::L2, config(), SumOrder::Scalar, host)
        .unwrap()
        .shared();
    two_seals_and_a_merge(&t);
    assert_eq!(get(&t.metrics(), "tiervec.seals"), 2);
}

#[test]
fn an_insert_merge_counts_the_inserted_rows_not_the_copied_base() {
    let mut c = config();
    c.merge_mode = MergeMode::Insert;
    let sink = Arc::new(Sink::default());
    let host = Arc::new(Host(sink.clone()));
    let t = TieredIndex::create_in_with(DIM, Metric::L2, c, SumOrder::Scalar, host)
        .unwrap()
        .shared();
    // the segments hold 50 rows each: the graph of one is copied and the 50 rows of the other are inserted (Java counts `built`)
    two_seals_and_a_merge(&t);
    let m = t.metrics();
    assert_eq!(get(&m, "tiervec.merges"), 1);
    assert_eq!(get(&m, "tiervec.mergedVectors"), 50);
    assert_eq!(get(&m, "tiervec.bigMergedVectors"), 50);
    assert_eq!(get(&m, "tiervec.mergeWriteAmpThousandths"), 500);
    assert_eq!(
        sink.counters.lock().unwrap()["tiervec.mergedVectors"].load(Ordering::SeqCst),
        50
    );
}

/// A counter callback that is still running holds nothing of the tier: a call that replaces the sink goes through meanwhile.
#[test]
fn a_slow_counter_callback_blocks_no_other_call() {
    use std::sync::mpsc::{Receiver, Sender, channel};
    struct Slow {
        entered: Mutex<Sender<()>>,
        release: Arc<Mutex<Receiver<()>>>,
    }
    impl MetricSink for Slow {
        fn counter(&self, name: &str) -> Box<dyn Fn(u64) + Send + Sync> {
            if name != "tiervec.seals" {
                return Box::new(|_| {});
            }
            let entered = self.entered.lock().unwrap().clone();
            let release = Arc::clone(&self.release);
            Box::new(move |_| {
                let _ = entered.send(());
                // held until the test lets go (at most 20 s, so that a failure ends and does not hang)
                let _ = release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(20));
            })
        }
        fn gauge(&self, _name: &str, _value: Box<dyn Fn() -> u64 + Send + Sync>) {}
    }
    let (entered_tx, entered_rx) = channel();
    let (release_tx, release_rx) = channel();
    let slow = Arc::new(Slow {
        entered: Mutex::new(entered_tx),
        release: Arc::new(Mutex::new(release_rx)),
    });
    let t = TieredIndex::create_in_with(
        DIM,
        Metric::L2,
        config(),
        SumOrder::Scalar,
        Arc::new(Host(slow)),
    )
    .unwrap()
    .shared();
    for id in 0..50 {
        t.add(id, &vector(id)).unwrap();
    }
    let sealer = {
        let t = Arc::clone(&t);
        std::thread::spawn(move || t.seal_now().unwrap())
    };
    entered_rx.recv_timeout(Duration::from_secs(20)).unwrap(); // the seal is inside the callback
    let (done_tx, done_rx) = channel();
    let rebinder = {
        let t = Arc::clone(&t);
        std::thread::spawn(move || {
            t.bind_metrics(&Sink::default());
            let _ = done_tx.send(());
        })
    };
    let passed = done_rx.recv_timeout(Duration::from_secs(5)).is_ok();
    release_tx.send(()).unwrap();
    sealer.join().unwrap();
    rebinder.join().unwrap();
    assert!(passed, "a call waited behind the callback of a counter");
}

#[test]
fn a_sink_that_panics_while_it_registers_is_ignored() {
    /// registers its gauges up to the one named `fail_at` and panics there
    struct Breaks {
        seen: Arc<AtomicU64>,
        fail_at: &'static str,
    }
    impl MetricSink for Breaks {
        fn counter(&self, _name: &str) -> Box<dyn Fn(u64) + Send + Sync> {
            let seen = Arc::clone(&self.seen);
            Box::new(move |n| {
                seen.fetch_add(n, Ordering::SeqCst);
            })
        }
        fn gauge(&self, name: &str, _value: Box<dyn Fn() -> u64 + Send + Sync>) {
            assert_ne!(name, self.fail_at, "a sink that fails to register");
        }
    }
    let breaks = |seen: &Arc<AtomicU64>| Breaks {
        seen: Arc::clone(seen),
        fail_at: "tiervec.tailLimit",
    };
    // at the making of the shared tier: the tier is made, and runs maintenance
    let first = Arc::new(AtomicU64::new(0));
    let host = Arc::new(Host(Arc::new(breaks(&first))));
    let t = TieredIndex::create_in_with(DIM, Metric::L2, config(), SumOrder::Scalar, host)
        .unwrap()
        .shared();
    two_seals_and_a_merge(&t);
    assert_eq!(get(&t.metrics(), "tiervec.seals"), 2);
    assert_eq!(
        first.load(Ordering::SeqCst),
        0,
        "no counter of a failed bind"
    );
    // an explicit bind that fails leaves the counters of the sink before it in place
    let good = Sink::default();
    assert!(t.bind_metrics(&good));
    let second = Arc::new(AtomicU64::new(0));
    assert!(!t.bind_metrics(&breaks(&second)));
    t.add(9999, &vector(9999)).unwrap();
    assert!(t.seal_now().unwrap());
    assert_eq!(
        good.counters.lock().unwrap()["tiervec.seals"].load(Ordering::SeqCst),
        1
    );
    assert_eq!(second.load(Ordering::SeqCst), 0);
}

/// A counter callback that calls back into the tier (a host that seals or merges from its metrics hook) does not wait for the work lock that
/// the seal or the merge that called it held.
#[test]
fn a_counter_callback_may_call_the_tier() {
    struct Reenter(Arc<Mutex<Option<Arc<TieredIndex>>>>);
    impl MetricSink for Reenter {
        fn counter(&self, name: &str) -> Box<dyn Fn(u64) + Send + Sync> {
            let tier = Arc::clone(&self.0);
            let name = name.to_string();
            Box::new(move |_| {
                let t = tier.lock().unwrap().clone();
                if let Some(t) = t {
                    match name.as_str() {
                        "tiervec.seals" => {
                            t.seal_now().unwrap();
                        }
                        "tiervec.merges" => {
                            t.merge_now().unwrap();
                        }
                        _ => {}
                    }
                }
            })
        }
        fn gauge(&self, _name: &str, _value: Box<dyn Fn() -> u64 + Send + Sync>) {}
    }
    let cell = Arc::new(Mutex::new(None));
    let host = Arc::new(Host(Arc::new(Reenter(Arc::clone(&cell)))));
    let t = TieredIndex::create_in_with(DIM, Metric::L2, config(), SumOrder::Scalar, host)
        .unwrap()
        .shared();
    *cell.lock().unwrap() = Some(Arc::clone(&t));
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let worker = Arc::clone(&t);
    std::thread::spawn(move || {
        two_seals_and_a_merge(&worker);
        let _ = done_tx.send(());
    });
    // on a deadlock the thread never ends: the test fails here and the process ends with it
    assert!(
        done_rx.recv_timeout(Duration::from_secs(20)).is_ok(),
        "a seal or a merge held the work lock while it called its counter"
    );
    *cell.lock().unwrap() = None;
    assert_eq!(get(&t.metrics(), "tiervec.seals"), 2);
}

/// A deferral counter whose callback calls `maintain_step` (a host that retries from its metrics hook) finds the backoff already set: the
/// refused seal is not retried inside the callback, which would call the callback again, without end, on a host that keeps refusing.
#[test]
fn a_deferral_callback_that_calls_maintain_step_does_not_recurse() {
    #[derive(Default)]
    struct Depth {
        tier: Mutex<Option<Arc<TieredIndex>>>,
        now: AtomicU64,
        max: AtomicU64,
    }
    struct Reenter(Arc<Depth>);
    impl MetricSink for Reenter {
        fn counter(&self, name: &str) -> Box<dyn Fn(u64) + Send + Sync> {
            let d = Arc::clone(&self.0);
            let deferrals = name == "tiervec.deferredBuilds";
            Box::new(move |_| {
                if !deferrals {
                    return;
                }
                let depth = d.now.fetch_add(1, Ordering::SeqCst) + 1;
                d.max.fetch_max(depth, Ordering::SeqCst);
                let t = d.tier.lock().unwrap().clone();
                // a cap, so that a regression fails the test instead of exhausting the stack
                if let (Some(t), true) = (t, depth < 8) {
                    let _ = t.maintain_step();
                }
                d.now.fetch_sub(1, Ordering::SeqCst);
            })
        }
        fn gauge(&self, _name: &str, _value: Box<dyn Fn() -> u64 + Send + Sync>) {}
    }
    struct Refusing(Arc<dyn MetricSink>);
    impl HostEnv for Refusing {
        fn spawn(&self, task: Task) {
            task();
        }
        fn acquire_build(&self, _kind: BuildKind, _bytes: u64) -> Option<Permit> {
            None
        }
        fn metrics(&self) -> Option<Arc<dyn MetricSink>> {
            Some(Arc::clone(&self.0))
        }
        fn schedule(&self, _task: Task, _delay: Duration) -> bool {
            false
        }
    }
    let depth = Arc::new(Depth::default());
    let host = Arc::new(Refusing(Arc::new(Reenter(Arc::clone(&depth)))));
    let mut c = config();
    c.tail_limit = 40;
    c.tail_age_ms = 0;
    let t = TieredIndex::create_in_with(DIM, Metric::L2, c, SumOrder::Scalar, host)
        .unwrap()
        .shared();
    *depth.tier.lock().unwrap() = Some(Arc::clone(&t));
    for id in 0..50 {
        t.add(id, &vector(id)).unwrap();
    }
    let _ = t.maintain_step();
    *depth.tier.lock().unwrap() = None;
    assert!(
        get(&t.metrics(), "tiervec.deferredBuilds") >= 1,
        "the seal was refused"
    );
    assert_eq!(
        depth.max.load(Ordering::SeqCst),
        1,
        "the callback retried the seal inside itself"
    );
}

/// A failure counter whose callback calls `maintain` (a host that retries from its metrics hook) on a host whose executor keeps refusing tasks
/// does not submit the same due work again from inside the callback, which would be refused and call the callback again without end.
#[test]
fn a_failure_callback_that_calls_maintain_does_not_resubmit() {
    #[derive(Default)]
    struct Depth {
        tier: Mutex<Option<Arc<TieredIndex>>>,
        now: AtomicU64,
        max: AtomicU64,
    }
    struct Reenter(Arc<Depth>);
    impl MetricSink for Reenter {
        fn counter(&self, name: &str) -> Box<dyn Fn(u64) + Send + Sync> {
            let d = Arc::clone(&self.0);
            let failures = name == "tiervec.failures";
            Box::new(move |_| {
                if !failures {
                    return;
                }
                let depth = d.now.fetch_add(1, Ordering::SeqCst) + 1;
                d.max.fetch_max(depth, Ordering::SeqCst);
                let t = d.tier.lock().unwrap().clone();
                // a cap, so that a regression fails the test instead of exhausting the stack
                if let (Some(t), true) = (t, depth < 8) {
                    t.maintain();
                }
                d.now.fetch_sub(1, Ordering::SeqCst);
            })
        }
        fn gauge(&self, _name: &str, _value: Box<dyn Fn() -> u64 + Send + Sync>) {}
    }
    struct Refusing(Arc<dyn MetricSink>);
    impl HostEnv for Refusing {
        fn spawn(&self, task: Task) {
            task();
        }
        fn try_spawn(&self, task: Task) -> Result<(), Task> {
            Err(task)
        }
        fn acquire_build(&self, _kind: BuildKind, _bytes: u64) -> Option<Permit> {
            Some(Permit::with_release(|| {}))
        }
        fn metrics(&self) -> Option<Arc<dyn MetricSink>> {
            Some(Arc::clone(&self.0))
        }
        fn schedule(&self, _task: Task, _delay: Duration) -> bool {
            false
        }
    }
    let depth = Arc::new(Depth::default());
    let host = Arc::new(Refusing(Arc::new(Reenter(Arc::clone(&depth)))));
    let mut c = config();
    c.tail_limit = 40;
    c.tail_age_ms = 0;
    let t = TieredIndex::create_in_with(DIM, Metric::L2, c, SumOrder::Scalar, host)
        .unwrap()
        .shared();
    *depth.tier.lock().unwrap() = Some(Arc::clone(&t));
    for id in 0..50 {
        t.add(id, &vector(id)).unwrap();
    }
    t.maintain();
    *depth.tier.lock().unwrap() = None;
    assert!(
        get(&t.metrics(), "tiervec.failures") >= 1,
        "the executor refused"
    );
    assert_eq!(
        depth.max.load(Ordering::SeqCst),
        1,
        "the callback submitted the refused work again inside itself"
    );
}

/// a sink whose counters take 300 ms
struct Slow;

impl MetricSink for Slow {
    fn counter(&self, _name: &str) -> Box<dyn Fn(u64) + Send + Sync> {
        Box::new(|_| std::thread::sleep(Duration::from_millis(300)))
    }
    fn gauge(&self, _name: &str, _value: Box<dyn Fn() -> u64 + Send + Sync>) {}
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs and sleeps")]
fn a_slow_sink_does_not_move_the_task_log() {
    let t = TieredIndex::create_in_with(
        DIM,
        Metric::L2,
        config(),
        SumOrder::Scalar,
        Arc::new(Host(Arc::new(Slow))),
    )
    .unwrap()
    .shared();
    for id in 0..50 {
        t.add(id, &vector(id)).unwrap();
    }
    assert!(t.seal_now().unwrap());
    let s = t.stats();
    assert_eq!(s.task_kinds, vec![1]);
    let (start, end) = (s.task_start_ns[0], s.task_end_ns[0]);
    assert!(
        end - start < 250_000_000,
        "the callbacks of the sink (2 x 300 ms) are not in the interval: {} ms",
        (end - start) / 1_000_000
    );
    assert!(start > 0, "the origin is set before the task starts");
}

// ---- the comparison with Java (`MetricsProbe.java`, rust/interop) ----

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;
use tiervec::{Freshness, IdFilter, Scratch, SegmentLayout, Stats};

const PROBE_DIM: usize = 16;

fn probe_vector(seed: i64, id: i64) -> Vec<f32> {
    fn mix(z: u64) -> u64 {
        let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    let mut state = ((seed as u64) << 32).wrapping_add(id as u64);
    (0..PROBE_DIM)
        .map(|_| {
            state = mix(state);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

fn probe_config(sq8: bool) -> Config {
    let mut c = Config::defaults();
    c.tail_limit = 40;
    c.tail_age_ms = 0;
    c.small_limit = 0;
    c.max_segments = 64;
    c.merge_fan = 64;
    c.dead_fraction = 0.3;
    c.merge_rate_per_sec = 0;
    c.hard_tail_factor = 4;
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.graph.sq8 = sq8;
    c.build_threads = 1;
    c.split_beam = false;
    c.merge_trigger_ratio = 0.0;
    c.merge_mode = MergeMode::Rebuild;
    c.vector_storage = if sq8 {
        tiervec::VectorStorage::Mapped
    } else {
        tiervec::VectorStorage::Heap
    };
    c
}

type Gauge = Box<dyn Fn() -> u64 + Send + Sync>;

/// a host whose tasks run on the calling thread, with a sink that writes down what it is given (the host of `MetricsProbe.java`)
#[derive(Default)]
struct ProbeHost {
    counter_names: Mutex<Vec<String>>,
    increments: Arc<Mutex<Vec<String>>>,
    gauges: Mutex<Vec<(String, Gauge)>>,
}

struct ProbeSink(Arc<ProbeHost>);

impl MetricSink for ProbeSink {
    fn counter(&self, name: &str) -> Box<dyn Fn(u64) + Send + Sync> {
        self.0.counter_names.lock().unwrap().push(name.to_string());
        let (log, name) = (Arc::clone(&self.0.increments), name.to_string());
        Box::new(move |n| log.lock().unwrap().push(format!("{name}+{n}")))
    }
    fn gauge(&self, name: &str, value: Box<dyn Fn() -> u64 + Send + Sync>) {
        let mut g = self.0.gauges.lock().unwrap();
        match g.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = value,
            None => g.push((name.to_string(), value)),
        }
    }
}

impl HostEnv for ProbeHost {
    fn spawn(&self, task: Task) {
        task();
    }
    fn acquire_build(&self, _kind: BuildKind, _bytes: u64) -> Option<Permit> {
        Some(Permit::with_release(|| {}))
    }
    fn schedule(&self, _task: Task, _delay: Duration) -> bool {
        false
    }
}

/// a host and the sink that it hands to the tier
struct SinkHost(Arc<ProbeHost>);

impl HostEnv for SinkHost {
    fn spawn(&self, task: Task) {
        task();
    }
    fn acquire_build(&self, kind: BuildKind, bytes: u64) -> Option<Permit> {
        self.0.acquire_build(kind, bytes)
    }
    fn metrics(&self) -> Option<Arc<dyn MetricSink>> {
        Some(Arc::new(ProbeSink(Arc::clone(&self.0))))
    }
    fn schedule(&self, _task: Task, _delay: Duration) -> bool {
        false
    }
}

struct Probe(Vec<(String, String)>);

impl Probe {
    fn obs(&mut self, step: &str, key: &str, value: impl std::fmt::Display) {
        self.0.push((format!("{step}\t{key}"), value.to_string()));
    }
}

/// the figures that depend on timing or on the JVM are written as their presence only
fn shown(name: &str, v: u64) -> String {
    match name {
        "tiervec.sealMillis"
        | "tiervec.mergeMillis"
        | "tiervec.maxSealMillis"
        | "tiervec.maxMergeMillis" => "ms:present".to_string(),
        "tiervec.bytesHeld" => "bytes".to_string(),
        "tiervec.segmentRowLimit" => if v > 0 { "positive" } else { "zero" }.to_string(),
        _ => v.to_string(),
    }
}

fn join<T: std::fmt::Display>(v: &[T]) -> String {
    v.iter().map(T::to_string).collect::<Vec<_>>().join(",")
}

fn probe_dump(p: &mut Probe, step: &str, t: &TieredIndex, host: &ProbeHost) {
    let m = t.metrics();
    p.obs(
        step,
        "metrics.names",
        m.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(","),
    );
    for (n, v) in &m {
        p.obs(step, &format!("metric.{n}"), shown(n, *v));
    }
    let s: Stats = t.stats();
    p.obs(step, "stats.seals", s.seals);
    p.obs(step, "stats.merges", s.merges);
    p.obs(step, "stats.tailSize", s.tail_size);
    p.obs(step, "stats.segments", s.segments);
    p.obs(step, "stats.bytesHeld", "bytes");
    p.obs(step, "stats.sealMillis", "ms:present");
    p.obs(step, "stats.mergeMillis", "ms:present");
    p.obs(step, "stats.floorEntries", s.floor_entries);
    p.obs(step, "stats.failures", s.failures);
    p.obs(step, "stats.live", s.live);
    p.obs(step, "stats.backpressureWaits", s.backpressure_waits);
    p.obs(step, "stats.sealedVectors", s.sealed_vectors);
    p.obs(step, "stats.mergedVectors", s.merged_vectors);
    p.obs(step, "stats.segmentSizes", join(&s.segment_sizes));
    p.obs(step, "stats.adds", s.adds);
    p.obs(
        step,
        "stats.mergeWriteAmp",
        format!("{:x}", s.merge_write_amp.to_bits()),
    );
    p.obs(
        step,
        "stats.totalWriteAmp",
        format!("{:x}", s.total_write_amp.to_bits()),
    );
    p.obs(step, "stats.maxSealMillis", "ms:present");
    p.obs(step, "stats.maxMergeMillis", "ms:present");
    p.obs(step, "stats.taskKinds", join(&s.task_kinds));
    let n = s.task_kinds.len();
    let stamps = s.task_start_ns.len() == n
        && s.task_end_ns.len() == n
        && s.task_start_ns
            .iter()
            .zip(&s.task_end_ns)
            .all(|(a, b)| b >= a);
    p.obs(
        step,
        "stats.taskStamps",
        if stamps {
            format!("ordered:{n}")
        } else {
            "broken".to_string()
        },
    );
    p.obs(step, "stats.taskRows", join(&s.task_rows));
    p.obs(step, "stats.taskDropped", s.task_dropped);
    p.obs(step, "stats.bigMerges", s.big_merges);
    p.obs(step, "stats.bigMergedVectors", s.big_merged_vectors);
    let lay: Vec<String> = t
        .segment_layouts()
        .iter()
        .map(|l: &SegmentLayout| format!("{}/{}/{}/{}", l.rows, l.hidden, l.mapped, l.sq8))
        .collect();
    p.obs(step, "layouts", lay.join(";"));
    p.obs(
        step,
        "sink.counters",
        host.counter_names.lock().unwrap().join(","),
    );
    let g = host.gauges.lock().unwrap();
    p.obs(
        step,
        "sink.gaugeNames",
        g.iter()
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>()
            .join(","),
    );
    p.obs(
        step,
        "sink.increments",
        host.increments.lock().unwrap().join(","),
    );
    let mut line = String::new();
    for (n, f) in g.iter() {
        if !line.is_empty() {
            line.push(',');
        }
        let _ = write!(line, "{n}={}", shown(n, f()));
    }
    p.obs(step, "sink.gauges", line);
}

struct Sized(BTreeSet<i64>);

impl IdFilter for Sized {
    fn allows(&self, id: i64) -> bool {
        self.0.contains(&id)
    }
    fn allowed_count(&self) -> Option<u64> {
        Some(self.0.len() as u64)
    }
}

fn probe_searches(p: &mut Probe, step: &str, t: &TieredIndex, host: &ProbeHost) {
    let few = Sized((0..140).step_by(14).collect());
    let third = |id: i64| id % 3 == 0;
    let rare = |id: i64| id % 97 == 0;
    let none: Option<&dyn IdFilter> = None;
    let filters: [(&str, Option<&dyn IdFilter>); 4] = [
        ("none", none),
        ("third", Some(&third)),
        ("rare", Some(&rare)),
        ("sized", Some(&few)),
    ];
    let mut scratch = Scratch::new();
    for (name, filter) in filters {
        for qi in 0..3 {
            let q = probe_vector(9, 100 + qi);
            for fresh in [Freshness::Fresh, Freshness::SealedOnly] {
                let mut params = t.default_params(10).freshness(fresh);
                if let Some(f) = filter {
                    params = params.filter(f);
                }
                t.search_result(&q, &params, &mut scratch).unwrap();
            }
        }
        probe_dump(p, &format!("{step}.{name}"), t, host);
    }
}

fn probe_tier(p: &mut Probe, name: &str, sq8: bool, dir: &Path) {
    let host = Arc::new(ProbeHost::default());
    let env = Arc::new(SinkHost(Arc::clone(&host)));
    let t = TieredIndex::create_in_with(
        PROBE_DIM,
        Metric::L2,
        probe_config(sq8),
        SumOrder::Scalar,
        env,
    )
    .unwrap()
    .shared();
    probe_dump(p, &format!("{name}.empty"), &t, &host);
    for id in 0..100 {
        t.add(id, &probe_vector(1, id)).unwrap();
    }
    probe_dump(p, &format!("{name}.filled"), &t, &host);
    t.delete(5).unwrap();
    t.delete(45).unwrap();
    t.add(7, &probe_vector(2, 7)).unwrap(); // a replace: the copy in the first segment is hidden
    t.delete(95).unwrap(); // a row of the tail
    probe_dump(p, &format!("{name}.deleted"), &t, &host);
    probe_searches(p, &format!("{name}.searched"), &t, &host);
    t.merge_now().unwrap();
    probe_dump(p, &format!("{name}.merged"), &t, &host);
    for id in 100..140 {
        t.add(id, &probe_vector(1, id)).unwrap();
    }
    t.delete(60).unwrap();
    probe_dump(p, &format!("{name}.sealedAgain"), &t, &host);
    t.merge_now().unwrap();
    probe_searches(p, &format!("{name}.searchedAgain"), &t, &host);
    t.checkpoint(dir).unwrap();
    t.close();
    probe_dump(p, &format!("{name}.closed"), &t, &host);
    drop(t);
    let again = Arc::new(ProbeHost::default());
    let t = TieredIndex::open_in_with(
        dir,
        probe_config(sq8),
        SumOrder::Scalar,
        Arc::new(SinkHost(Arc::clone(&again))),
    )
    .unwrap()
    .shared();
    probe_dump(p, &format!("{name}.reopened"), &t, &again);
    t.add(500, &probe_vector(1, 500)).unwrap();
    t.delete(3).unwrap();
    probe_searches(p, &format!("{name}.reopenSearched"), &t, &again);
    t.close();
}

/// `MetricsProbe.java` runs the script on the Java build in the scalar JVM, and this crate runs the same script: `metrics()` (names, order,
/// values), the 26 fields of `Stats`, `segment_layouts()` and what a bound sink receives must be equal line by line. The times, the bytes held
/// and the row limit of a segment depend on the clock or on the JVM, and are compared as present or positive only. CI sets
/// `TIERVEC_METRICS_PROBE` to the file of the JVM.
#[test]
#[cfg_attr(miri, ignore = "writes files and builds graphs")]
fn java_metrics_are_equal() {
    let Ok(path) = std::env::var("TIERVEC_METRICS_PROBE") else {
        return;
    };
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("metrics-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let mut p = Probe(Vec::new());
    for (name, sq8, sub) in [("S", false, "plain"), ("Q", true, "sq8")] {
        let dir = base.join(sub);
        std::fs::create_dir_all(&dir).unwrap();
        probe_tier(&mut p, name, sq8, &dir);
    }
    let _ = std::fs::remove_dir_all(&base);
    let java: Vec<(String, String)> = std::fs::read_to_string(&path)
        .expect("the probe file of the JVM")
        .lines()
        .map(|l| {
            let mut f = l.splitn(3, '\t');
            let (a, b, v) = (f.next().unwrap(), f.next().unwrap(), f.next().unwrap_or(""));
            (format!("{a}\t{b}"), v.to_string())
        })
        .collect();
    let mut wrong = Vec::new();
    for (i, ((jk, jv), (rk, rv))) in java.iter().zip(&p.0).enumerate() {
        if jk != rk {
            wrong.push(format!("line {i}: java {jk}, rust {rk}"));
            break;
        }
        if jv != rv {
            wrong.push(format!("{jk}: java {jv}, rust {rv}"));
        }
    }
    if java.len() != p.0.len() {
        wrong.push(format!("java has {} lines, rust {}", java.len(), p.0.len()));
    }
    assert!(
        wrong.is_empty(),
        "{} lines differ:\n{}",
        wrong.len(),
        wrong
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
