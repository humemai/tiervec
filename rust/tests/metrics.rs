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
