//! The seal hooks and `sealRatePerSec` (row `seal-auto` of docs/RUST-PARITY.md, issue #418). The first test is `testSwapInstantHooks` of
//! `TierTests.java`: the hooks run at the instant of the swap, a vector is found just before it and just after it.

#![cfg(not(any(loom, shuttle)))]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use tiervec::{Config, Freshness, Metric, SearchParams, SumOrder, TieredIndex};

const DIM: usize = 8;

fn vector(id: i64) -> Vec<f32> {
    (0..DIM)
        .map(|d| ((id * 31 + d as i64 * 7) % 97) as f32 / 97.0)
        .collect()
}

fn config() -> Config {
    let mut c = Config::defaults();
    c.tail_limit = 100;
    c.small_limit = 50;
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.build_threads = 1;
    c
}

fn tier() -> Arc<TieredIndex> {
    Arc::new(TieredIndex::create_with(DIM, Metric::Cosine, config(), SumOrder::Scalar).unwrap())
}

fn misses(t: &TieredIndex, n: i64, freshness: Freshness) -> usize {
    let mut scratch = tiervec::Scratch::new();
    (0..n)
        .filter(|&id| {
            let p = SearchParams::new(3, 50).freshness(freshness);
            let hits = t.search(&vector(id), &p, &mut scratch).unwrap();
            !hits.iter().any(|h| h.id == id)
        })
        .count()
}

#[test]
fn the_hooks_run_at_the_instant_of_the_swap() {
    let t = tier();
    for id in 0..60 {
        t.add(id, &vector(id)).unwrap();
    }
    assert_eq!(t.segment_count(), 0, "60 vectors stay in the tail");
    let ran = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let hook = |weak: Weak<TieredIndex>| {
        let (ran, seen) = (Arc::clone(&ran), Arc::clone(&seen));
        Arc::new(move || {
            let t = weak.upgrade().unwrap();
            seen.lock().unwrap().push((
                t.pending_tail(),
                t.segment_count(),
                misses(&t, 60, Freshness::Fresh),
            ));
            ran.fetch_add(1, Ordering::SeqCst);
        }) as tiervec::SealHook
    };
    t.set_seal_hooks(
        Some(hook(Arc::downgrade(&t))),
        Some(hook(Arc::downgrade(&t))),
    );
    assert!(t.seal_now().unwrap());
    assert_eq!(ran.load(Ordering::SeqCst), 2, "both hooks ran");
    // before the swap the frozen tail still serves; after it the segment does
    assert_eq!(*seen.lock().unwrap(), [(60, 0, 0), (0, 1, 0)]);
    assert_eq!(t.segment_count(), 1);
    assert_eq!(
        misses(&t, 60, Freshness::SealedOnly),
        0,
        "sealed-only finds all 60"
    );
    // a hook that is taken away does not run again
    t.set_seal_hooks(None, None);
    for id in 100..160 {
        t.add(id, &vector(id)).unwrap();
    }
    assert!(t.seal_now().unwrap());
    assert_eq!(ran.load(Ordering::SeqCst), 2);
}

#[test]
fn the_seal_rate_caps_the_graph_build_of_a_seal() {
    let t = tier();
    assert_eq!(t.seal_rate_per_sec(), 0, "no cap by default");
    t.set_seal_rate_per_sec(-5);
    assert_eq!(t.seal_rate_per_sec(), 0, "below 0 is no cap");
    for id in 0..200 {
        t.add(id, &vector(id)).unwrap();
    }
    t.set_seal_rate_per_sec(1000);
    assert_eq!(t.seal_rate_per_sec(), 1000);
    let started = Instant::now();
    assert!(t.seal_now().unwrap());
    // 200 rows at 1000 a second: at least 0.2 s (a margin for the clock)
    assert!(
        started.elapsed() >= Duration::from_millis(190),
        "the seal took {:?}",
        started.elapsed()
    );
    t.set_seal_rate_per_sec(0);
    for id in 200..400 {
        t.add(id, &vector(id)).unwrap();
    }
    let started = Instant::now();
    assert!(t.seal_now().unwrap());
    assert!(
        started.elapsed() < Duration::from_millis(190),
        "an uncapped seal of 200 rows"
    );
}
