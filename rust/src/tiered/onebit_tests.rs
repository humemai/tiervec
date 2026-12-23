//! Issue #803: the walk on 1-bit records answers with 8-bit scores, keeps the promises of the walk on the codes, and its records are made,
//! kept, left out and dropped when they should be.

use super::onebit::{MIN_DIM, MIN_ROWS};
use super::*;
use crate::config::MergeMode;
use crate::context::SearchContext;
use crate::rabitq::records::{OneBit, OneBitPlan};
use std::collections::{BTreeMap, BTreeSet};

const DIM: usize = MIN_DIM;
const N: i64 = MIN_ROWS as i64 + 1_000;

fn noise(x: &mut u64) -> f32 {
    *x ^= *x << 13;
    *x ^= *x >> 7;
    *x ^= *x << 17;
    (*x >> 40) as f32 / (1u64 << 24) as f32 - 0.5
}

/// a row of one of 40 clusters
fn vector(id: i64) -> Vec<f32> {
    let mut center = (id as u64 % 40).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    let mut own = (id as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ 0x94D0_49BB_1331_11EB;
    (0..DIM)
        .map(|_| noise(&mut center) + 0.7 * noise(&mut own))
        .collect()
}

fn config(walk: bool) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 12;
    c.graph.ef_construction = 80;
    c.graph.sq8 = true;
    c.graph.sq8_only = true;
    c.build_threads = 2;
    c.small_limit = 0;
    c.tail_limit = 1_000_000;
    c.tail_age_ms = 0;
    c.merge_trigger_ratio = 0.0;
    c.max_segments = 1;
    c.one_bit_walk = walk;
    c
}

fn fill(t: &TieredIndex, ids: std::ops::Range<i64>) {
    for id in ids {
        t.add(id, &vector(id)).unwrap();
    }
    assert!(t.seal_now().unwrap());
}

fn tier(metric: Metric, walk: bool) -> TieredIndex {
    let t = TieredIndex::create(DIM, metric, config(walk)).unwrap();
    fill(&t, 0..N);
    t
}

/// per segment, whether it has records
fn has_records(t: &TieredIndex) -> Vec<bool> {
    let w = lock(&t.write);
    w.segs
        .iter()
        .map(|p| p.segment.one_bit.load().is_some())
        .collect()
}

fn queries() -> Vec<Vec<f32>> {
    (0..40).map(|q| vector(1_000_000 + q)).collect()
}

/// the score of the 8-bit codes of `id`, as the walk on the codes computes it
fn code_score(t: &TieredIndex, query: &[f32], id: i64) -> f32 {
    let view = t.view().unwrap();
    let seg = view
        .segments()
        .into_iter()
        .find(|s| s.row_of(id).is_some())
        .unwrap();
    let mut s = Scratch::new();
    let only = move |x: i64| x == id;
    let p = SearchParams::new(1, 16).filter(&only);
    crate::graph::scan(seg, query, &p, None, &mut s)[0].score
}

fn found(t: &TieredIndex, p: &SearchParams<'_>, truth: &dyn Fn(i64) -> bool) -> f64 {
    let mut s = Scratch::new();
    let metric = t.metric();
    let mut found = 0;
    for q in queries() {
        let near = |v: &[f32]| -> f32 {
            let dot: f32 = v.iter().zip(&q).map(|(a, b)| a * b).sum();
            match metric {
                Metric::Dot => -dot,
                Metric::Cosine => {
                    -dot / v
                        .iter()
                        .map(|x| x * x)
                        .sum::<f32>()
                        .sqrt()
                        .max(f32::MIN_POSITIVE)
                }
                Metric::L2 => v.iter().zip(&q).map(|(a, b)| (a - b) * (a - b)).sum(),
            }
        };
        let mut all: Vec<(f32, i64)> = (0..N)
            .filter(|&id| truth(id))
            .map(|id| (near(&vector(id)), id))
            .collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let want: BTreeSet<i64> = all[..10].iter().map(|x| x.1).collect();
        let hits = t.search(&q, p, &mut s).unwrap();
        assert_eq!(hits.len(), 10);
        assert!(hits.iter().all(|h| truth(h.id)), "a row that must not pass");
        let ids: BTreeSet<i64> = hits.iter().map(|h| h.id).collect();
        assert_eq!(ids.len(), 10, "a row twice");
        found += ids.intersection(&want).count();
    }
    found as f64 / (10 * queries().len()) as f64
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn recall_and_scores_are_those_of_the_codes_under_every_metric() {
    for metric in [Metric::Cosine, Metric::Dot, Metric::L2] {
        let (old, new) = (tier(metric, false), tier(metric, true));
        assert_eq!(has_records(&old), [false]);
        assert_eq!(has_records(&new), [true]);
        let extra = new.bytes_held() - old.bytes_held();
        let record = crate::rabitq::records::record_bytes(DIM) as u64;
        assert!(extra >= record * N as u64 && extra < (record + 8) * N as u64);
        let mut s = Scratch::new();
        for q in queries().iter().take(5) {
            for h in new.search(q, &new.default_params(10), &mut s).unwrap() {
                assert_eq!(
                    h.score.to_bits(),
                    code_score(&old, q, h.id).to_bits(),
                    "{metric:?}"
                );
            }
        }
        let (a, b) = (
            found(&old, &old.default_params(10), &|_| true),
            found(&new, &new.default_params(10), &|_| true),
        );
        assert!(b >= a - 0.01, "{metric:?}: {b} against {a}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_very_long_list_finds_the_nearest_rows_and_the_estimate_follows_the_setting() {
    let t = tier(Metric::Cosine, true);
    // an `ef` above the length that the sorted list takes
    let share = found(&t, &SearchParams::new(10, 2_000), &|_| true);
    assert!(share >= 0.95, "{share}");
    let records = N as u64 * crate::rabitq::records::record_bytes(DIM) as u64;
    let n = N as usize;
    assert_eq!(
        t.estimate_build_bytes(n, &config(true)) - t.estimate_build_bytes(n, &config(false)),
        records
    );
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn no_hidden_or_filtered_row_is_returned() {
    let (old, new) = (tier(Metric::Cosine, false), tier(Metric::Cosine, true));
    let deleted = |id: i64| id % 5 == 0;
    for id in (0..N).filter(|&id| deleted(id)) {
        old.delete(id).unwrap();
        new.delete(id).unwrap();
    }
    // no filter, half, a tenth, and 3% (above the share that is scanned), each with a fifth of the rows hidden
    for every in [1, 2, 10, 33] {
        let allow = move |id: i64| id % every == 1 || every == 1;
        let truth = |id: i64| allow(id) && !deleted(id);
        let (mut a, mut b) = (old.default_params(10), new.default_params(10));
        if every > 1 {
            (a, b) = (a.filter(&allow), b.filter(&allow));
        }
        let (a, b) = (found(&old, &a, &truth), found(&new, &b, &truth));
        assert!(b >= a - 0.01, "one row in {every}: {b} against {a}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_stopped_search_is_cancelled_and_its_partial_hits_are_whole_sources() {
    struct After(std::sync::atomic::AtomicUsize);
    impl SearchContext for After {
        fn expired(&self) -> bool {
            let left = self.0.load(Ordering::Relaxed);
            self.0.store(left.saturating_sub(1), Ordering::Relaxed);
            left == 0
        }
        fn partial_wanted(&self) -> bool {
            true
        }
    }
    let t = tier(Metric::Cosine, true);
    let mut s = Scratch::new();
    let q = vector(1_000_000);
    let whole = t.search(&q, &t.default_params(10), &mut s).unwrap();
    for polls in [0, 1, 2, 3] {
        let context = After(polls.into());
        let p = t.default_params(10).context(&context);
        match t.search(&q, &p, &mut s) {
            // the one segment was not read to the end, so it is not in the partial result
            Err(Error::SearchCancelled { partial }) => assert!(partial.is_empty()),
            Ok(hits) => assert_eq!(hits, whole),
            Err(e) => panic!("{e}"),
        }
    }
    // the scratch of a stopped search serves the next one
    assert_eq!(t.search(&q, &t.default_params(10), &mut s).unwrap(), whole);
}

/// the records of each segment by id
fn records(t: &TieredIndex) -> (BTreeMap<i64, Vec<u8>>, Vec<f32>) {
    let w = lock(&t.write);
    assert_eq!(w.segs.len(), 1);
    let seg = &w.segs[0].segment;
    let guard = seg.one_bit.load();
    let one = guard.as_ref().as_ref().unwrap();
    let rows = seg
        .ids
        .iter()
        .enumerate()
        .map(|(r, &id)| (id, one.rows.row(r).to_vec()))
        .collect();
    (rows, one.rq.centroid().to_vec())
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_merge_that_keeps_the_graph_has_the_records_of_coding_from_nothing() {
    for metric in [Metric::Cosine, Metric::Dot] {
        let mut c = config(true);
        c.merge_mode = MergeMode::Insert;
        let t = TieredIndex::create(DIM, metric, c).unwrap();
        fill(&t, 0..N);
        let (before, centroid) = records(&t);
        for id in (0..N).step_by(9) {
            t.delete(id).unwrap();
        }
        fill(&t, N..N + 500);
        assert!(t.merge_now().unwrap());
        let (after, kept) = records(&t);
        assert_eq!(kept, centroid, "{metric:?}: the centroid of the large one");
        assert!(before.iter().all(|(id, r)| id % 9 == 0 || after[id] == *r));
        let w = lock(&t.write);
        let seg = &w.segs[0].segment;
        let guard = seg.one_bit.load();
        let one = guard.as_ref().as_ref().unwrap();
        let plan = OneBitPlan {
            threads: 1,
            base: None,
        };
        let q = seg.sq8.as_ref().unwrap();
        let fresh = OneBit::make(q, DIM, metric, plan, &|| false).unwrap();
        // codes about a mean are coded about it again; without one, a fresh coding takes the mean of the rows that are there now
        if !q.mean.is_empty() {
            assert!(one.rows == fresh.rows, "{metric:?}");
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_tight_budget_leaves_the_records_out_and_answers_as_without_them() {
    let old = tier(Metric::Cosine, false);
    let tight = TieredIndex::create(DIM, Metric::Cosine, config(true)).unwrap();
    tight.set_memory_budget(1 << 20); // a seal is never refused
    fill(&tight, 0..N);
    assert_eq!(has_records(&tight), [false]);
    let bare = tight.bytes_held();
    let records = (N as u64) * crate::rabitq::records::record_bytes(DIM) as u64;
    tight.maintain_step().unwrap();
    assert_eq!(has_records(&tight), [false]);
    let mut s = Scratch::new();
    for q in queries() {
        assert_eq!(
            tight.search(&q, &tight.default_params(10), &mut s).unwrap(),
            old.search(&q, &old.default_params(10), &mut s).unwrap()
        );
    }
    // room again: a maintenance step makes them; and it drops them when the room goes
    tight.set_memory_budget(u64::MAX);
    tight.maintain_step().unwrap();
    assert_eq!(has_records(&tight), [true]);
    let with = tight.bytes_held();
    assert!(with >= bare + records, "{with} {bare} {records}");
    tight.set_memory_budget(with - 1);
    tight.maintain_step().unwrap();
    assert_eq!(has_records(&tight), [false]);
    assert!(with - tight.bytes_held() >= records);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn after_open_a_maintenance_step_makes_the_records_and_no_search_does() {
    let dir = std::env::temp_dir().join(format!("tv803-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let t = tier(Metric::Cosine, true);
    let (made, _) = records(&t);
    t.checkpoint(&dir).unwrap();
    t.close();
    let t = TieredIndex::open(&dir, config(true)).unwrap();
    assert_eq!(has_records(&t), [false]);
    let mut s = Scratch::new();
    let q = vector(1_000_000);
    let p = t.default_params(10);
    let before = t.search(&q, &p, &mut s).unwrap();
    assert_eq!(has_records(&t), [false]);
    t.maintain_step().unwrap();
    assert_eq!(has_records(&t), [true]);
    assert_eq!(records(&t).0, made);
    assert!(found(&t, &p, &|_| true) >= 0.9);
    let after = t.search(&q, &p, &mut s).unwrap();
    assert!(before.iter().filter(|h| after.contains(h)).count() >= 9);
    t.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// refuses the first permit that it is asked for, and every one while `refuse` is set
#[derive(Default)]
struct RefusesFirst {
    asked: std::sync::Mutex<Vec<u64>>,
    refuse: std::sync::atomic::AtomicBool,
}

impl HostEnv for RefusesFirst {
    fn spawn(&self, task: crate::host::Task) {
        task();
    }
    fn acquire_build(&self, _: BuildKind, estimated: u64) -> Option<Permit> {
        let mut asked = lock(&self.asked);
        asked.push(estimated);
        (asked.len() > 1 && !self.refuse.load(Ordering::Acquire)).then(Permit::granted)
    }
    fn memory_budget_bytes(&self) -> u64 {
        u64::MAX
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_host_that_refuses_the_records_still_gets_its_seal_without_them() {
    let env = std::sync::Arc::new(RefusesFirst::default());
    let t = TieredIndex::create_in(DIM, Metric::Cosine, config(true), env.clone()).unwrap();
    fill(&t, 0..N); // `fill` asserts that the seal ran
    let asked = lock(&env.asked).clone();
    let records = N as u64 * crate::rabitq::records::record_bytes(DIM) as u64;
    assert_eq!(asked, [asked[1] + records, asked[1]]);
    assert_eq!(has_records(&t), [false]);
    // maintenance asks for the bytes of the records too; refused, it waits instead of asking at every step
    env.refuse.store(true, Ordering::Release);
    let start = std::time::Instant::now();
    assert_eq!(t.maintain_step().unwrap(), None);
    assert_eq!(lock(&env.asked)[2..], [records]);
    assert_eq!(t.maintain_step().unwrap(), None);
    let asked_again = lock(&env.asked).len() > 3;
    // the first wait is 50 ms: a machine that stood still for longer may ask again
    assert!(!asked_again || start.elapsed() >= std::time::Duration::from_millis(50));
    assert_eq!(has_records(&t), [false]);
    env.refuse.store(false, Ordering::Release);
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(t.maintain_step().unwrap(), Some(Work::Records));
    assert_eq!(has_records(&t), [true]);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_budget_that_fits_without_the_records_drops_them_once() {
    let mut c = config(true);
    c.max_segments = 8;
    let t = TieredIndex::create(DIM, Metric::Cosine, c).unwrap();
    fill(&t, 0..N);
    assert_eq!(has_records(&t), [true]);
    t.set_memory_budget(t.bytes_held());
    for k in 0..3 {
        fill(&t, N + k * 100..N + (k + 1) * 100);
        assert_ne!(t.maintain_step().unwrap(), Some(Work::Records));
        assert!(has_records(&t).iter().all(|&r| !r), "seal {k}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_due_seal_goes_before_the_records_of_a_second_segment() {
    let mut c = config(true);
    c.max_segments = 8;
    c.tail_limit = 3_500;
    let t = TieredIndex::create(DIM, Metric::Cosine, c).unwrap();
    t.set_memory_budget(1 << 20); // the seals leave the records out
    fill(&t, 0..N);
    fill(&t, N..2 * N);
    assert_eq!(has_records(&t), [false, false]);
    t.set_memory_budget(u64::MAX);
    assert_eq!(t.maintain_step().unwrap(), Some(Work::Records));
    assert_eq!(has_records(&t), [true, false]);
    for id in 2 * N..2 * N + 3_500 {
        t.add(id, &vector(id)).unwrap();
    }
    assert_eq!(t.maintain_step().unwrap(), Some(Work::Seal));
    assert_eq!(has_records(&t), [true, false, true]);
    assert_eq!(t.maintain_step().unwrap(), Some(Work::Records));
    assert_eq!(has_records(&t), [true, true, true]);
}
