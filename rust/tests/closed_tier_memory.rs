//! A closed tier holds no memory through the tasks that wait outside it (issue #711). This binary has one test and its own counting
//! allocator, so that no other test allocates while the count is read.
//!
//! The tier asks the host's timer for a seal by age (`tail_age_ms`, 60 s by default) and binds gauges to the host's metric sink. Both used to
//! hold a `Weak` of the tier, which keeps the allocation of the whole tier struct (about 1.6 KB) until the task runs or the sink is dropped.

#![cfg(not(any(loom, shuttle)))]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tiervec::{
    BuildKind, Config, HostEnv, Metric, MetricSink, Permit, SumOrder, Task, TieredIndex,
};

struct Counting(AtomicI64);

// SAFETY: every call goes to the system allocator with the arguments it was given; the count is a side effect only.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            self.0.fetch_add(l.size() as i64, Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        self.0.fetch_sub(l.size() as i64, Ordering::Relaxed);
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, new) };
        if !q.is_null() {
            self.0
                .fetch_add(new as i64 - l.size() as i64, Ordering::Relaxed);
        }
        q
    }
}

#[global_allocator]
static ALLOC: Counting = Counting(AtomicI64::new(0));

fn live() -> i64 {
    ALLOC.0.load(Ordering::Relaxed)
}

/// A host with a timer that keeps its tasks (a long delay: none runs by itself), runs `spawn` inline, and keeps the gauges that it is given.
struct Host {
    timers: Mutex<Vec<(Task, Duration)>>,
    gauges: Mutex<Vec<Box<dyn Fn() -> u64 + Send + Sync>>>,
}

struct Sink(Arc<Host>);

impl MetricSink for Sink {
    fn counter(&self, _name: &str) -> Box<dyn Fn(u64) + Send + Sync> {
        Box::new(|_| {})
    }

    fn gauge(&self, _name: &str, value: Box<dyn Fn() -> u64 + Send + Sync>) {
        self.0.gauges.lock().unwrap().push(value);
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

/// the host and a second handle that serves as its sink
struct WithSink(Arc<Host>);

impl HostEnv for WithSink {
    fn spawn(&self, task: Task) {
        self.0.spawn(task);
    }

    fn acquire_build(&self, kind: BuildKind, bytes: u64) -> Option<Permit> {
        self.0.acquire_build(kind, bytes)
    }

    fn schedule(&self, task: Task, delay: Duration) -> bool {
        self.0.schedule(task, delay)
    }

    fn metrics(&self) -> Option<Arc<dyn MetricSink>> {
        Some(Arc::new(Sink(Arc::clone(&self.0))))
    }
}

#[test]
fn a_closed_tier_keeps_no_memory_in_the_timer_or_the_gauges() {
    const N: usize = 400;
    let host = Arc::new(Host {
        timers: Mutex::new(Vec::new()),
        gauges: Mutex::new(Vec::new()),
    });
    let env: Arc<dyn HostEnv> = Arc::new(WithSink(Arc::clone(&host)));
    let mut cfg = Config::defaults();
    cfg.small_limit = 1000; // no seal: only the age timer and the gauges hold anything
    cfg.build_threads = 1;
    let warm = |_: ()| {
        let t = TieredIndex::create_in_with(
            4,
            Metric::L2,
            cfg.clone(),
            SumOrder::Scalar,
            Arc::clone(&env),
        )
        .unwrap()
        .shared();
        t.add(1, &[1.0, 0.0, 0.0, 0.0]).unwrap();
        t.close();
    };
    warm(()); // one-off state of the first tier (thread-local, lazy statics) is not charged to the tiers that follow
    let base = live();
    for _ in 0..N {
        warm(());
    }
    let per_tier = (live() - base) as f64 / N as f64;
    let pending = host.timers.lock().unwrap().len();
    let gauges = host.gauges.lock().unwrap().len();
    assert!(
        pending >= N,
        "the tiers asked the timer for their age seals ({pending})"
    );
    assert!(
        gauges >= N,
        "the tiers bound their gauges to the sink ({gauges})"
    );
    // what the host itself keeps for a tier: its queue entry, its box, the cell of the tier's reference, and 11 gauges of the sink, none of which
    // is a tier struct (the struct alone is 1.6 KB: the old code was above 2 KB a tier with the gauges and the timer task)
    let struct_size = std::mem::size_of::<TieredIndex>() as f64;
    assert!(
        per_tier < struct_size / 2.0,
        "{per_tier:.0} bytes a closed tier; the struct is {struct_size:.0}"
    );
    // when the host has run its tasks and dropped its gauges, nothing is left of the tiers
    let due: Vec<_> = std::mem::take(&mut *host.timers.lock().unwrap());
    for (task, _) in due {
        task();
    }
    host.gauges.lock().unwrap().clear();
    host.timers.lock().unwrap().shrink_to_fit();
    host.gauges.lock().unwrap().shrink_to_fit();
    let left = (live() - base) as f64 / N as f64;
    assert!(left < 64.0, "{left:.0} bytes a tier after the host let go");

    // a sink bound after the tier is closed gets gauges that hold nothing of it either
    let plain: Arc<dyn HostEnv> = host.clone();
    let sink = Sink(Arc::clone(&host));
    let base = live();
    for _ in 0..N {
        let t = TieredIndex::create_in_with(
            4,
            Metric::L2,
            cfg.clone(),
            SumOrder::Scalar,
            Arc::clone(&plain),
        )
        .unwrap()
        .shared();
        t.close();
        assert!(t.bind_metrics(&sink));
    }
    host.timers.lock().unwrap().clear();
    let per_tier = (live() - base) as f64 / N as f64;
    assert!(
        per_tier < struct_size / 2.0,
        "{per_tier:.0} bytes a tier bound after close; the struct is {struct_size:.0}"
    );
}
