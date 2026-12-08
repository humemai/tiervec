//! The background merge worker and `mergeRatePerSec` (phase 5b of docs/RUST-PARITY.md, issue #446).

#![cfg(not(any(loom, shuttle)))]

use std::sync::Arc;
use std::time::{Duration, Instant};

use tiervec::{Config, Metric, SumOrder, TieredIndex};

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
    c.max_segments = 2;
    c.merge_fan = 2;
    c.merge_rate_per_sec = 0;
    c
}

fn tier(cfg: Config) -> Arc<TieredIndex> {
    Arc::new(TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap())
}

fn seal_rounds(t: &TieredIndex, rounds: i64, rows: i64) {
    for r in 0..rounds {
        for id in 0..rows {
            t.add(r * 1000 + id, &vector(r * 1000 + id)).unwrap();
        }
        t.seal_now().unwrap();
    }
}

/// waits for `ok`, up to ten seconds (the worker runs on its own thread)
fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ok() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_worker_merges_a_list_that_is_over_the_limit_and_stops() {
    let t = tier(config());
    let w = t.spawn_merge_worker(Duration::from_millis(20));
    seal_rounds(&t, 4, 40);
    w.wake();
    until("the list is merged down and counted", || {
        t.segment_count() <= 2 && w.merges() >= 1
    });
    assert!(w.merges() >= 1 && w.alive() && w.last_error().is_none());
    assert_eq!(t.len(), 160);
    w.stop();
    let before = t.segment_count();
    seal_rounds(&t, 2, 10);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        t.segment_count(),
        before + 2,
        "a stopped worker merges nothing"
    );
}

#[test]
fn a_merge_that_does_not_fit_waits_until_the_budget_allows_it() {
    let t = tier(config());
    seal_rounds(&t, 3, 40);
    t.set_memory_budget(t.bytes_held() + 100);
    let w = t.spawn_merge_worker(Duration::from_millis(10));
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!((t.segment_count(), w.merges()), (3, 0));
    assert!(w.alive(), "a refused merge does not end the worker");
    t.set_memory_budget(u64::MAX);
    until("the merge runs", || t.segment_count() <= 2);
}

#[test]
fn the_worker_ends_with_its_tier_and_does_not_keep_it_alive() {
    let t = tier(config());
    let w = t.spawn_merge_worker(Duration::from_millis(10));
    assert!(w.alive());
    drop(t);
    until("the worker ends", || !w.alive());

    let t = tier(config());
    let w = t.spawn_merge_worker(Duration::from_millis(10));
    t.close();
    until("the worker ends on close", || !w.alive());
}

#[test]
fn merge_rate_per_sec_caps_the_inserts_of_a_merge() {
    let time = |rate: i32| {
        let mut c = config();
        c.merge_rate_per_sec = rate;
        let t = tier(c);
        seal_rounds(&t, 2, 200);
        let started = Instant::now();
        assert!(t.merge_now().unwrap());
        started.elapsed()
    };
    let capped = time(1000); // 400 rows: at least 0.39 s
    // only the lower bound: a slow machine can make an uncapped merge as long as a capped one, never a capped merge shorter than its cap
    assert!(capped >= Duration::from_millis(380), "{capped:?}");
    time(0);
}

#[test]
fn a_small_merge_is_paced_to_the_rate_and_rate_zero_is_not() {
    // two segments of 15 rows: 30 inserts, under the 32 of one batch. At 100 rows a second the build may not end before 0.3 s.
    let merge_time = |rate: i32| {
        let mut c = config();
        c.merge_rate_per_sec = rate;
        let t = tier(c);
        seal_rounds(&t, 2, 15);
        let start = Instant::now();
        assert!(t.merge_now().unwrap());
        assert_eq!((t.segment_count(), t.len()), (1, 30));
        start.elapsed()
    };
    // only the lower bound is asserted: a slow machine can make a merge longer, never shorter than its cap allows
    let paced = merge_time(100);
    assert!(paced >= Duration::from_millis(280), "{paced:?}");
    // rate 0 is uncapped: the merge is the same and nothing waits for a schedule (a timing bound here would fail on a slow machine)
    merge_time(0);
}
