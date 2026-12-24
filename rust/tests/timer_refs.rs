//! What a task that waits in the host's timer may do (issue #711): a tier that stays open still gets its seal by age, a task that fires after
//! `close` does nothing, and `close` racing a firing task is safe. `loom` and `shuttle` have no weak pointers (a tier is not hosted there), so
//! the race is run on real threads, many times.

#![cfg(not(any(loom, shuttle)))]

use std::sync::{Arc, Barrier, Mutex};
use std::time::Duration;

use tiervec::{
    Batch, BuildKind, Config, HostEnv, IdVector, Metric, Permit, SumOrder, Task, TieredIndex,
};

/// a host with a timer that keeps its tasks until the test runs them, and runs `spawn` inline
struct Host {
    timers: Mutex<Vec<(Task, Duration)>>,
}

impl Host {
    fn new() -> Arc<Host> {
        Arc::new(Host {
            timers: Mutex::new(Vec::new()),
        })
    }

    fn run_timers(&self) -> usize {
        let due: Vec<_> = std::mem::take(&mut *self.timers.lock().unwrap());
        let n = due.len();
        for (task, _) in due {
            task();
        }
        n
    }
}

impl HostEnv for Host {
    fn spawn(&self, task: Task) {
        task();
    }

    fn acquire_build(&self, _kind: BuildKind, _bytes: u64) -> Option<Permit> {
        Some(Permit::granted())
    }

    fn schedule(&self, task: Task, delay: Duration) -> bool {
        self.timers.lock().unwrap().push((task, delay));
        true
    }
}

fn config(age_ms: i64) -> Config {
    let mut c = Config::defaults();
    c.small_limit = 2;
    c.tail_limit = 100_000;
    c.tail_age_ms = age_ms;
    c.build_threads = 1;
    c.graph.m = 8;
    c.graph.ef_construction = 32;
    c
}

fn tier(host: &Arc<Host>, age_ms: i64) -> Arc<TieredIndex> {
    let env: Arc<dyn HostEnv> = host.clone();
    TieredIndex::create_in_with(2, Metric::L2, config(age_ms), SumOrder::Scalar, env)
        .unwrap()
        .shared()
}

#[test]
#[cfg_attr(miri, ignore = "sleeps and builds a graph")]
fn a_tier_that_stays_open_is_sealed_by_age_through_the_timer() {
    let host = Host::new();
    let t = tier(&host, 10);
    // one batch: a write that comes after the age (a pause of the test thread) could seal the tail in the host's inline task, and the
    // assertion below would fail with nothing wrong; the commit path of a batch starts no seal
    let rows: Vec<IdVector> = (0..4)
        .map(|i| IdVector {
            id: i,
            v: vec![i as f32, 1.0],
        })
        .collect();
    t.apply(&Batch::new(rows, vec![])).unwrap();
    assert_eq!(t.segment_count(), 0);
    assert!(
        !host.timers.lock().unwrap().is_empty(),
        "the age timer was asked for"
    );
    std::thread::sleep(Duration::from_millis(40));
    assert!(host.run_timers() >= 1);
    assert_eq!(t.segment_count(), 1, "the timer task sealed the aged tail");
    assert_eq!(t.len(), 4);
}

#[test]
#[cfg_attr(miri, ignore = "sleeps and builds a graph")]
fn a_timer_task_that_fires_after_close_does_nothing_and_holds_no_tier() {
    let host = Host::new();
    let t = tier(&host, 10);
    for i in 0..4 {
        t.add(i, &[i as f32, 1.0]).unwrap();
    }
    t.close();
    let weak = Arc::downgrade(&t);
    drop(t);
    assert!(!host.timers.lock().unwrap().is_empty());
    assert_eq!(
        weak.strong_count(),
        0,
        "a waiting task is not a strong pointer"
    );
    std::thread::sleep(Duration::from_millis(40));
    host.run_timers(); // finds nothing to upgrade
    assert!(weak.upgrade().is_none());
}

#[test]
fn close_racing_a_firing_timer_task_is_safe() {
    for round in 0..300 {
        let host = Host::new();
        let t = tier(&host, 1);
        t.add(1, &[1.0, 1.0]).unwrap();
        t.add(2, &[2.0, 1.0]).unwrap();
        let tasks: Vec<_> = std::mem::take(&mut *host.timers.lock().unwrap());
        assert!(!tasks.is_empty());
        let gate = Arc::new(Barrier::new(2));
        let g = Arc::clone(&gate);
        let firing = std::thread::spawn(move || {
            g.wait();
            for (task, _) in tasks {
                task();
            }
        });
        gate.wait();
        if round % 2 == 0 {
            std::thread::yield_now();
        }
        t.close();
        firing.join().unwrap();
        drop(t);
    }
}
