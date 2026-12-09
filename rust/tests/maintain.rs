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
        t.last_error().is_none(),
        "the refusal is not the last error once the executor works"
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
