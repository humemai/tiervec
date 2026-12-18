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

fn files_of(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// issue #496: a merge that is paced at one row a second is cut short by `close`, which waits for it before the lock of the directory goes: no
/// segment file is left, the directory can be opened at once, and the stop is not a failure
#[test]
fn close_cuts_a_paced_merge_short_and_leaves_no_file() {
    let dir = std::env::temp_dir().join(format!("tiervec-worker-496-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut cfg = config();
    cfg.vector_storage = tiervec::VectorStorage::Mapped;
    cfg.max_segments = 1; // the second seal makes a merge due
    cfg.merge_rate_per_sec = 1; // two segments of 4 rows would take about 8 s
    let t = tier(cfg.clone());
    for id in 0..4 {
        t.add(id, &vector(id)).unwrap();
    }
    t.checkpoint(&dir).unwrap();
    t.seal_now().unwrap();
    for id in 10..14 {
        t.add(id, &vector(id)).unwrap();
    }
    let w = t.spawn_merge_worker(Duration::from_millis(10));
    t.seal_now().unwrap();
    w.wake();
    until("the merge is running", || t.activity() == 2);
    // the marker is set before the worker has taken the write lock: give it time to pass the admission and start the build, which at one row a
    // second is then asleep in its pacing for seconds. A merge that ended instead (closed early, or not paced) would no longer be at 2.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(t.activity(), 2, "the merge ended before it was paced");
    let before = files_of(&dir);
    let started = Instant::now();
    t.close();
    assert_eq!(t.activity(), 0, "close returned while the build still ran");
    assert_eq!(files_of(&dir), before, "the build left a file");
    w.stop();
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "close and the stop waited for the paced merge: {:?}",
        started.elapsed()
    );
    let failures = t
        .metrics()
        .into_iter()
        .find(|m| m.0 == "tiervec.failures")
        .unwrap()
        .1;
    assert_eq!(failures, 0, "a close is not a failure");
    assert_eq!(t.health(), tiervec::Health::Ok);
    assert!(t.last_error().is_none());
    // reopen while the closed tier is still alive: only `close` can have released the lock of the directory (a drop would release it too)
    TieredIndex::open(&dir, cfg).unwrap().close();
    drop(t);
    let _ = std::fs::remove_dir_all(&dir);
}

/// issue #687: a seal runs while a merge runs. The merge holds the work lock for its whole build, and a seal waited for it: a writer that
/// filled the hard tail waited for the merge to end (the 0.2.0 gate: an add waited the ten-second cap while a merge rebuilt for 16 minutes).
/// The merge here is paced at 20 rows a second, so its build takes about four seconds; the hard tail is 32 rows (`tail_limit` 8, factor 4).
#[test]
fn a_seal_runs_while_a_merge_runs_and_a_writer_does_not_wait_for_the_merge() {
    let mut cfg = config();
    cfg.tail_limit = 8;
    cfg.hard_tail_factor = 4;
    cfg.max_segments = 1; // the second segment makes a merge due
    cfg.merge_rate_per_sec = 20;
    let t = tier(cfg);
    for id in 0..40 {
        t.add(id, &vector(id)).unwrap();
    }
    t.seal_now().unwrap();
    for id in 100..140 {
        t.add(id, &vector(id)).unwrap();
    }
    t.seal_now().unwrap(); // two segments of 40 rows: one merge of 80 rows, about four seconds
    let w = t.spawn_merge_worker(Duration::from_millis(10)); // after the seal: a merge that ran first would hold the lock against it
    w.wake();
    until("the merge is running", || t.activity() == 2);
    let before = t.segment_count();
    // 60 rows are more than the hard tail of 32: the writer needs a seal, which must come from the thread of the merge's build
    let started = Instant::now();
    for id in 1000..1060 {
        t.add(id, &vector(id)).unwrap();
    }
    assert_eq!(t.stats().merges, 0, "the merge ended before the adds did");
    assert_eq!(t.activity(), 2, "the merge ended before the adds did");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "the adds waited for the merge: {:?}",
        started.elapsed()
    );
    // the writer goes on once the tail is frozen; the segment is published a moment later, still while the merge builds
    until("a seal ran beside the merge", || t.segment_count() > before);
    assert_eq!(t.activity(), 2, "the merge ended before the seal published");
    // the seals beside a merge are counted after the merge has let go of its lock, so both counters are waited for
    until("the merge and the seals beside it are counted", || {
        t.stats().merges == 1 && t.stats().seals >= 3
    });
    // the seals beside the merge are counted, none failed, and every row is still found
    assert!(t.stats().seals >= 3, "seals counted: {}", t.stats().seals);
    assert_eq!(t.health(), tiervec::Health::Ok);
    let mut scratch = tiervec::Scratch::new();
    for id in [0, 139, 1000, 1059] {
        let found = t
            .search(
                &vector(id),
                &tiervec::SearchParams::new(8, 64),
                &mut scratch,
            )
            .unwrap();
        // the vectors of ids 97 apart are equal, so the id is one of the first hits
        assert!(found.iter().any(|h| h.id == id), "id {id} not found");
    }
    w.stop();
}
