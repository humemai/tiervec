//! The host contract, first part (phase 6 of docs/RUST-PARITY.md, issues #418 and #449): `HostEnv` gives the budget and the build permits, `open`
//! chooses the layout of a directory by the budget, and the segment limit follows the budget when `maxSegmentRows` is not set.

#![cfg(not(any(loom, shuttle)))]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tiervec::{
    BuildKind, Config, Error, HostEnv, Metric, Permit, Scratch, SearchParams, SumOrder, Task,
    TieredIndex, VectorStorage, standalone,
};

const DIM: usize = 12;

fn vector(id: i64) -> Vec<f32> {
    fn mix(z: u64) -> u64 {
        let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    let mut state = (7u64 << 32).wrapping_add(id as u64);
    (0..DIM)
        .map(|_| {
            state = mix(state);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

fn config(storage: VectorStorage) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.build_threads = 1;
    c.small_limit = 0;
    c.max_segments = 2;
    c.merge_fan = 2;
    c.vector_storage = storage;
    c
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("tiervec-host-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A host that records what it is asked, and refuses while `refuse` is set.
struct Host {
    asked: Mutex<Vec<(BuildKind, u64)>>,
    refuse: AtomicBool,
    /// a permit of more bytes than this is refused
    limit: AtomicU64,
    budget: AtomicU64,
    open_permits: Arc<AtomicU64>,
}

impl Host {
    fn new(budget: u64) -> Arc<Host> {
        Arc::new(Host {
            asked: Mutex::new(Vec::new()),
            refuse: AtomicBool::new(false),
            limit: AtomicU64::new(u64::MAX),
            budget: AtomicU64::new(budget),
            open_permits: Arc::new(AtomicU64::new(0)),
        })
    }
}

impl HostEnv for Host {
    fn spawn(&self, task: Task) {
        task();
    }

    fn acquire_build(&self, kind: BuildKind, estimated_peak_bytes: u64) -> Option<Permit> {
        self.asked
            .lock()
            .unwrap()
            .push((kind, estimated_peak_bytes));
        if self.refuse.load(Ordering::SeqCst)
            || estimated_peak_bytes > self.limit.load(Ordering::SeqCst)
        {
            return None;
        }
        self.open_permits.fetch_add(1, Ordering::SeqCst);
        let n = Arc::clone(&self.open_permits);
        Some(Permit::with_release(move || {
            n.fetch_sub(1, Ordering::SeqCst);
        }))
    }

    fn memory_budget_bytes(&self) -> u64 {
        self.budget.load(Ordering::SeqCst)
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

#[test]
fn a_seal_and_a_merge_ask_the_host_and_give_the_permit_back() {
    let host = Host::new(u64::MAX);
    let t =
        TieredIndex::create_in(DIM, Metric::L2, config(VectorStorage::Heap), host.clone()).unwrap();
    fill(&t, 0, 200);
    assert!(t.seal_now().unwrap());
    fill(&t, 1000, 200);
    assert!(t.seal_now().unwrap());
    assert!(t.merge_now().unwrap());
    let asked = host.asked.lock().unwrap().clone();
    let kinds: Vec<BuildKind> = asked.iter().map(|a| a.0).collect();
    assert_eq!(kinds, [BuildKind::Seal, BuildKind::Seal, BuildKind::Merge]);
    assert!(asked.iter().all(|a| a.1 > 0));
    assert_eq!(
        host.open_permits.load(Ordering::SeqCst),
        0,
        "every permit is closed when its build has ended"
    );
}

#[test]
fn a_refused_seal_is_reported_and_leaves_the_rows_for_the_next_try() {
    let host = Host::new(u64::MAX);
    let t =
        TieredIndex::create_in(DIM, Metric::L2, config(VectorStorage::Heap), host.clone()).unwrap();
    fill(&t, 0, 300);
    host.refuse.store(true, Ordering::SeqCst);
    assert!(matches!(t.seal_now(), Err(Error::BuildRefused { .. })));
    assert_eq!(t.segment_count(), 0);
    assert_eq!(t.len(), 300);
    host.refuse.store(false, Ordering::SeqCst);
    assert!(t.seal_now().unwrap());
    assert_eq!(t.segment_count(), 1);
    assert_eq!(t.len(), 300);
}

#[test]
fn a_due_merge_waits_for_a_refused_permit_and_a_forced_one_reports_it() {
    let host = Host::new(u64::MAX);
    let mut cfg = config(VectorStorage::Heap);
    cfg.max_segments = 2;
    let t = TieredIndex::create_in(DIM, Metric::L2, cfg, host.clone()).unwrap();
    for round in 0..3 {
        fill(&t, round * 1000, 100);
        t.seal_now().unwrap();
    }
    host.refuse.store(true, Ordering::SeqCst);
    assert!(!t.merge_if_due().unwrap(), "a due merge waits");
    assert!(matches!(t.merge_now(), Err(Error::BuildRefused { .. })));
    assert_eq!(t.segment_count(), 3);
    host.refuse.store(false, Ordering::SeqCst);
    assert!(t.merge_if_due().unwrap());
    assert!(t.segment_count() < 3);
}

#[test]
fn the_budget_in_force_is_the_smaller_of_the_host_and_the_caller() {
    let host = Host::new(5_000_000);
    let t =
        TieredIndex::create_in(DIM, Metric::L2, config(VectorStorage::Auto), host.clone()).unwrap();
    assert_eq!(t.memory_budget(), 5_000_000);
    t.set_memory_budget(1_000_000);
    assert_eq!(t.memory_budget(), 1_000_000);
    t.set_memory_budget(u64::MAX);
    host.budget.store(2_000_000, Ordering::SeqCst);
    assert_eq!(
        t.memory_budget(),
        2_000_000,
        "the host is read at each decision"
    );
    let on_its_own = TieredIndex::create(DIM, Metric::L2, config(VectorStorage::Auto)).unwrap();
    assert_eq!(on_its_own.memory_budget(), u64::MAX);
}

#[test]
fn a_standalone_environment_is_the_tier_that_create_makes() {
    let t =
        TieredIndex::create_in(DIM, Metric::L2, config(VectorStorage::Heap), standalone()).unwrap();
    fill(&t, 0, 50);
    assert!(t.seal_now().unwrap());
    assert_eq!(
        t.effective_tail_limit(),
        2000,
        "a standalone tier keeps tailLimit"
    );
}

#[test]
fn a_hosted_tail_limit_shrinks_with_the_budget_down_to_64() {
    let per_row = 4 * DIM as u64 + 64;
    let cases = [
        (u64::MAX, 2000usize),
        (per_row * 8 * 10_000, 2000),
        (per_row * 8 * 500, 500),
        (per_row * 8 * 10, 64),
        (1, 64),
    ];
    for (budget, want) in cases {
        let host = Host::new(budget);
        let t = TieredIndex::create_in(DIM, Metric::L2, config(VectorStorage::Heap), host).unwrap();
        assert_eq!(t.effective_tail_limit(), want, "budget {budget}");
    }
}

#[test]
fn the_segment_limit_follows_the_budget_and_a_set_limit_wins() {
    // no setting, no budget: a segment holds what an array can hold
    let t = TieredIndex::create(DIM, Metric::L2, config(VectorStorage::Heap)).unwrap();
    assert!(t.segment_row_cap() > 10_000_000);
    // a budget: the build estimate of the limit is at most four sevenths of the room, but never below 100,000 rows
    let host = Host::new(2_000_000_000);
    let t =
        TieredIndex::create_in(DIM, Metric::L2, config(VectorStorage::Heap), host.clone()).unwrap();
    let big = t.segment_row_cap();
    assert!(big > 100_000 && big < 10_000_000, "{big}");
    host.budget.store(10_000_000, Ordering::SeqCst);
    assert_eq!(t.segment_row_cap(), 100_000, "the least automatic limit");
    // maxSegmentRows set: it wins over any budget
    let mut cfg = config(VectorStorage::Heap);
    cfg.max_segment_rows = 250;
    let t = TieredIndex::create_in(DIM, Metric::L2, cfg, host).unwrap();
    assert_eq!(t.segment_row_cap(), 250);
}

#[test]
fn a_seal_is_cut_into_segments_of_the_automatic_limit() {
    // a budget that leaves the least limit, 100,000 rows, would need a large tail; the limit is checked by arithmetic above, here the cut
    // of a set limit is seen on the segments
    let mut cfg = config(VectorStorage::Heap);
    cfg.max_segment_rows = 100;
    let t = TieredIndex::create_in(DIM, Metric::L2, cfg, Host::new(u64::MAX)).unwrap();
    fill(&t, 0, 250);
    assert!(t.seal_now().unwrap());
    assert_eq!(t.segment_count(), 3);
}

/// a directory of `rows` rows in two segments and a tail, written by a tier on its own
fn directory(name: &str, rows: i64, sq8: bool) -> std::path::PathBuf {
    let dir = temp(name);
    let mut cfg = config(VectorStorage::Auto);
    cfg.graph.sq8 = sq8;
    let t = TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap();
    t.checkpoint(&dir).unwrap();
    fill(&t, 0, rows / 2);
    t.seal_now().unwrap();
    fill(&t, 10_000, rows / 2);
    t.seal_now().unwrap();
    fill(&t, 20_000, 10);
    t.checkpoint(&dir).unwrap();
    t.close();
    dir
}

fn top(t: &TieredIndex, id: i64) -> Vec<i64> {
    let mut s = Scratch::new();
    t.search(&vector(id), &SearchParams::new(5, 100), &mut s)
        .unwrap()
        .iter()
        .map(|h| h.id)
        .collect()
}

#[test]
fn open_chooses_the_layout_of_a_directory_by_the_budget() {
    // 3,000 rows in fp32 plus one build take about 3.4 MB: half of 20 MB holds them, half of 6 MB does not
    for (budget, compact) in [(20_000_000u64, false), (6_000_000, true), (u64::MAX, false)] {
        let dir = directory(&format!("open-{budget}"), 3000, false);
        let host = Host::new(budget);
        let t =
            TieredIndex::open_in_with(&dir, config(VectorStorage::Auto), SumOrder::Scalar, host)
                .unwrap();
        assert_eq!(t.segments_mapped(), [compact, compact], "budget {budget}");
        assert_eq!(t.is_compact(), compact, "budget {budget}");
        assert_eq!(top(&t, 17)[0], 17);
        assert_eq!(top(&t, 10_900)[0], 10_900);
        assert_eq!(t.len(), 3010);
        t.close();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_compact_open_makes_the_codes_that_the_file_lacks_and_a_heap_open_drops_them() {
    let dir = directory("open-codes", 3000, false);
    let host = Host::new(6_000_000);
    let t = TieredIndex::open_in_with(&dir, config(VectorStorage::Auto), SumOrder::Scalar, host)
        .unwrap();
    // the segments walk on codes now: the bytes that they hold on the heap include the codes of 3,000 rows
    let compact_held = t.bytes_held();
    assert!(compact_held >= 3000 * (DIM as u64 + 12));
    t.close();
    let heap = TieredIndex::open_with(&dir, config(VectorStorage::Auto), SumOrder::Scalar).unwrap();
    assert_eq!(heap.segments_mapped(), [false, false]);
    assert!(
        heap.bytes_held() > compact_held,
        "fp32 on the heap holds more than the codes"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// the codes of a file that the tier does not ask for are dropped in place (#593): the segment reopens, checkpoints into its own directory
/// (the manifest reuses the file that still holds them) and into another one, and answers the same each time
#[test]
fn a_segment_whose_codes_were_dropped_at_open_reopens_and_checkpoints() {
    let dir = directory("open-drop-codes", 3000, true); // the files hold codes
    let other = temp("open-drop-codes-target");
    let ids = [17, 10_900, 20_003];
    let t = TieredIndex::open_with(&dir, config(VectorStorage::Auto), SumOrder::Scalar).unwrap();
    assert_eq!(
        t.segments_sq8(),
        [false, false],
        "the heap layout asks for none"
    );
    let want: Vec<Vec<i64>> = ids.iter().map(|&i| top(&t, i)).collect();
    assert_eq!(want[0][0], 17);
    t.checkpoint(&dir).unwrap();
    t.checkpoint(&other).unwrap();
    t.close();
    for d in [&dir, &other] {
        let again =
            TieredIndex::open_with(d, config(VectorStorage::Auto), SumOrder::Scalar).unwrap();
        assert_eq!(again.segments_sq8(), [false, false]);
        assert_eq!(again.len(), 3010);
        let got: Vec<Vec<i64>> = ids.iter().map(|&i| top(&again, i)).collect();
        assert_eq!(got, want);
        again.close();
    }
    // a third round: the directory that was checkpointed over itself opens, adds, checkpoints and opens once more
    let t = TieredIndex::open_with(&dir, config(VectorStorage::Auto), SumOrder::Scalar).unwrap();
    fill(&t, 30_000, 5);
    t.checkpoint(&dir).unwrap();
    t.close();
    let last = TieredIndex::open_with(&dir, config(VectorStorage::Auto), SumOrder::Scalar).unwrap();
    assert_eq!(last.len(), 3015);
    assert_eq!(top(&last, 17), want[0]);
    last.close();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&other);
}

/// the permit of a relayout is sized from what the segment holds, not from the file that still holds the dropped codes (#593): a host that
/// admits exactly the bytes of the shorter image admits the heap-to-compact relayout of a segment whose codes were dropped at open
#[test]
fn a_relayout_after_dropped_codes_is_sized_from_what_the_segment_holds() {
    // the conversion regenerates the codes that the open dropped, so the permit is about the length of the file (the segment without its codes,
    // then the codes again): a permit sized from the file plus the dropped codes asks for 1,500 rows of `DIM + 12` bytes (18,000 bytes) more
    let slack = 4096;
    let dir = directory("relayout-drop-limit", 3000, true);
    let host = Host::new(u64::MAX);
    let t = TieredIndex::open_in_with(
        &dir,
        config(VectorStorage::Auto),
        SumOrder::Scalar,
        host.clone(),
    )
    .unwrap();
    assert_eq!(t.segments_sq8(), [false, false], "the codes were dropped");
    host.budget.store(6_000_000, Ordering::SeqCst);
    let longest = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tvs"))
        .map(|e| e.metadata().unwrap().len())
        .max()
        .unwrap();
    let limit = longest + slack;
    host.limit.store(limit, Ordering::SeqCst);
    let admitted = t.relayout_now().unwrap();
    let asked = host.asked.lock().unwrap().clone();
    assert!(
        admitted,
        "{limit} bytes admit it, the permit asked {asked:?}"
    );
    t.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_compact_open_can_be_checkpointed_into_another_directory() {
    // the segments got their codes at open: the manifest of the new directory names the files that are written there, not the old lengths
    let dir = directory("open-codes-copy", 3000, false);
    let other = temp("open-codes-copy-target");
    let host = Host::new(6_000_000);
    let t = TieredIndex::open_in_with(&dir, config(VectorStorage::Auto), SumOrder::Scalar, host)
        .unwrap();
    assert_eq!(t.segments_mapped(), [true, true]);
    t.checkpoint(&other).unwrap();
    t.close();
    let again =
        TieredIndex::open_with(&other, config(VectorStorage::Auto), SumOrder::Scalar).unwrap();
    assert_eq!(again.len(), 3010);
    assert_eq!(top(&again, 17)[0], 17);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&other);
}

/// whether AUTO opens `dir` compact at `budget`, with the fp16 copy on or off in the configuration
fn opens_compact(dir: &std::path::Path, budget: u64, fp16: bool) -> bool {
    let mut cfg = config(VectorStorage::Auto);
    cfg.graph.fp16 = fp16;
    let t = TieredIndex::open_in_with(dir, cfg, SumOrder::Scalar, Host::new(budget)).unwrap();
    let compact = t.is_compact();
    t.close();
    compact
}

/// the least budget at which AUTO opens `dir` on the heap
fn heap_boundary(dir: &std::path::Path, fp16: bool) -> u64 {
    let (mut low, mut high) = (1_000_000u64, 20_000_000u64);
    assert!(opens_compact(dir, low, fp16) && !opens_compact(dir, high, fp16));
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        if opens_compact(dir, mid, fp16) {
            low = mid;
        } else {
            high = mid;
        }
    }
    high
}

/// the reopen layout prices a segment by the precision of its file: an fp32 directory opened with the fp16 output on still loads at 4 bytes
/// an element, so the fp16 setting moves the threshold only by what it changes in the builds (the estimate of a seal, `7/4` of it, in
/// half of the room), not by the 2 bytes an element of the 3,000 stored rows (CodeRabbit on #574)
#[test]
fn open_prices_a_segment_by_its_stored_precision_not_the_output_setting() {
    let dir = directory("open-stored-precision", 3000, false);
    let (fp32, fp16) = (heap_boundary(&dir, false), heap_boundary(&dir, true));
    let rows = 3010u64;
    let build_only = 2 * (rows * 2 * DIM as u64 * 7 / 4);
    assert!(
        fp32 - fp16 <= build_only + 600, // 600: the 10 tail rows are priced by the setting
        "fp32 {fp32}, fp16 output {fp16}: the stored rows were priced at 2 bytes an element"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// a mixed fp32/fp16 directory under `graph.fp16` without SQ8 that AUTO opens compact keeps no codes on its fp16 segments, and a relayout
/// has nothing to change, as in Java (#573)
#[test]
fn a_mixed_directory_opens_compact_without_codes_on_the_fp16_segments() {
    let dir = directory("open-mixed", 3000, false); // two fp32 segments and a tail
    let mut cfg = config(VectorStorage::Auto);
    cfg.max_segments = 8;
    cfg.graph.fp16 = true;
    let t = TieredIndex::open_with(&dir, cfg.clone(), SumOrder::Scalar).unwrap();
    fill(&t, 30_000, 1500);
    t.seal_now().unwrap();
    t.checkpoint(&dir).unwrap();
    t.close();
    let t = TieredIndex::open_in_with(&dir, cfg, SumOrder::Scalar, Host::new(1_000_000)).unwrap();
    assert_eq!(t.segments_mapped(), [true, true, false]);
    assert_eq!(t.segments_sq8(), [true, true, false]);
    assert!(!t.relayout_now().unwrap(), "open and relayout agree");
    t.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// issue #722: an unset `tailQuant` keeps codes only where the list can grow long enough to read them. A small budget seals a list of 768
/// dimensions below that size, so it keeps none, and its rows do not pay for them in the seal threshold.
#[test]
fn a_hosted_list_that_seals_before_its_codes_are_read_keeps_none() {
    const DIM: u64 = 768; // codes are read from 1,366 rows on
    let fp32 = 4 * DIM + 64;
    let coded = fp32 + DIM + 12; // cosine: the codes and three floats
    let mut cfg = config(VectorStorage::Heap);
    cfg.graph.sq8 = true;
    cfg.small_limit = 1000;
    for (budget, per_row) in [
        (16u64 << 20, fp32),
        (32 << 20, fp32),
        (48 << 20, coded),
        (u64::MAX, coded),
    ] {
        let t =
            TieredIndex::create_in(DIM as usize, Metric::Cosine, cfg.clone(), Host::new(budget))
                .unwrap();
        let want = (budget / 8 / per_row).min(2000) as usize;
        assert_eq!(t.effective_tail_limit(), want, "budget {budget}");
    }
}

/// The codes of a list are fixed when it is made: when the host's budget shrinks, the list that is filling seals by what its own rows take.
#[test]
fn a_living_list_seals_by_what_its_rows_hold() {
    const DIM: u64 = 768;
    let coded = 4 * DIM + 64 + DIM + 12;
    let mut cfg = config(VectorStorage::Heap);
    cfg.graph.sq8 = true;
    let host = Host::new(u64::MAX);
    let t = TieredIndex::create_in(DIM as usize, Metric::Cosine, cfg, host.clone()).unwrap();
    host.budget.store(32 << 20, Ordering::SeqCst);
    assert_eq!(t.effective_tail_limit(), ((32 << 20) / 8 / coded) as usize);
}

/// `smallLimit` above `tailLimit` lets the list grow past `tailLimit` before the first seal: it keeps codes, and reads them.
#[test]
fn a_list_that_small_limit_lets_grow_keeps_codes() {
    const DIM: usize = 4096; // codes are read from 256 rows on
    for tail_limit in [100, 200] {
        let mut cfg = config(VectorStorage::Heap);
        cfg.graph.sq8 = true;
        cfg.small_limit = 1000;
        cfg.tail_limit = tail_limit;
        let t = TieredIndex::create(DIM, Metric::Dot, cfg).unwrap();
        for id in 0..300i64 {
            let v: Vec<f32> = (0..DIM)
                .map(|j| ((id as usize * 31 + j * 17) % 101) as f32 / 101.0 - 0.5)
                .collect();
            t.add(id, &v).unwrap();
        }
        let q = vec![1.0f32; DIM];
        let r = t
            .search_result(&q, &SearchParams::new(5, 50), &mut Scratch::new())
            .unwrap();
        assert!(r.segments == 0 && r.tail_scanned == 300);
        assert!(!r.exact, "tailLimit {tail_limit}: the codes are read");
    }
}
