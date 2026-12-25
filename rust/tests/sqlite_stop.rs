//! `stop_maintenance`: a seal, a merge, or a settle that is stopped at any phase returns `Stopped`, leaves the answers as they were, and runs
//! through once the flag is cleared. Run with `--features sqlite-bundled`.
#![cfg(feature = "sqlite")]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::limits::Limit;
use rusqlite::{Connection, params};
use tiervec::{Config, MergeMode, Metric, Scratch, SealPlan, SqliteError, SqliteIndex};

const DIM: usize = 32;
/// far more than a stop takes, so that a loaded machine cannot fail the test
const BOUND: Duration = Duration::from_secs(20);

fn vector(i: u64) -> Vec<f32> {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    (0..DIM)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            ((x >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        })
        .collect()
}

fn blob(i: u64) -> Vec<u8> {
    vector(i).iter().flat_map(|x| x.to_le_bytes()).collect()
}

type Run = Box<dyn FnOnce() + Send>;

/// the phase and the number of the check in it at which the hook sets the flag, and when it did
#[derive(Default)]
struct Trap {
    armed: Option<(&'static str, usize)>,
    fired: Option<Instant>,
    /// what the hook runs, once, at the first check of a phase
    then: Option<(&'static str, Run)>,
}

struct T {
    path: PathBuf,
    c: Connection,
    ix: Arc<SqliteIndex>,
    trap: Arc<Mutex<Trap>>,
}

impl Drop for T {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut p = self.path.clone().into_os_string();
            p.push(suffix);
            let _ = std::fs::remove_file(p);
        }
    }
}

fn config(mode: MergeMode, codes_only: bool) -> Config {
    let mut c = Config::defaults();
    c.graph.sq8 = true;
    c.graph.sq8_only = codes_only;
    c.merge_mode = mode;
    c.build_threads = 3;
    c.tail_limit = 1000;
    c
}

fn insert(c: &Connection, ids: std::ops::Range<i64>) {
    c.execute_batch("BEGIN").unwrap();
    for i in ids {
        c.execute("INSERT INTO h VALUES (?1, ?2)", params![i, blob(i as u64)])
            .unwrap();
    }
    c.execute_batch("COMMIT").unwrap();
}

impl T {
    /// an index over a host table of `rows` rows, all of them in the tail
    fn new(name: &str, mode: MergeMode, codes_only: bool, rows: i64) -> T {
        let path = std::env::temp_dir().join(format!(
            "tiervec-stop-{}-{name}-{codes_only}.db",
            std::process::id()
        ));
        let c = Connection::open(&path).unwrap();
        c.pragma_update(None, "journal_mode", "WAL").unwrap();
        // small values, so that an image has many parts and a staging can be stopped between two of them
        c.set_limit(Limit::SQLITE_LIMIT_LENGTH, 100_000).unwrap();
        c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
            .unwrap();
        insert(&c, 0..rows);
        let ix = Arc::new(
            SqliteIndex::create_over(&c, "i", "h", "v", DIM, Metric::L2, config(mode, codes_only))
                .unwrap(),
        );
        let trap = Arc::new(Mutex::new(Trap::default()));
        let (hooked, weak) = (Arc::clone(&trap), Arc::downgrade(&ix));
        ix.on_maintenance_check(move |at| {
            let then = hooked.lock().unwrap().then.take_if(|then| then.0 == at);
            if let Some((_, run)) = then {
                run();
            }
            let mut t = hooked.lock().unwrap();
            if let Some((phase, left)) = t.armed
                && phase == at
            {
                if left > 1 {
                    t.armed = Some((phase, left - 1));
                } else {
                    t.armed = None;
                    t.fired = Some(Instant::now());
                    weak.upgrade().unwrap().stop_maintenance(true);
                }
            }
        });
        T { path, c, ix, trap }
    }

    fn answers(&self) -> Vec<Vec<(i64, u32)>> {
        let mut scratch = Scratch::new();
        (0..20u64)
            .map(|q| {
                let query = vector(1_000_000 + q);
                let params = self.ix.default_params(10);
                let hits = self.ix.search(&self.c, &query, &params, &mut scratch);
                hits.unwrap()
                    .iter()
                    .map(|h| (h.id, h.score.to_bits()))
                    .collect()
            })
            .collect()
    }

    fn segments(&self) -> usize {
        self.ix.segment_count(&self.c).unwrap()
    }

    fn whole(&self) {
        let ok: String = self
            .c
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ok, "ok");
    }

    /// runs `call` with the flag set at check number `nth` of `phase`: it says `Stopped`, soon, and changes nothing that a search sees
    fn stop_at<R>(
        &self,
        phase: &'static str,
        nth: usize,
        call: impl FnOnce() -> Result<R, SqliteError>,
    ) {
        let (answers, segments) = (self.answers(), self.segments());
        *self.trap.lock().unwrap() = Trap {
            armed: Some((phase, nth)),
            ..Trap::default()
        };
        let result = call();
        let fired = self.trap.lock().unwrap().fired;
        let fired = fired.unwrap_or_else(|| panic!("check {nth} of `{phase}` was never reached"));
        assert!(
            matches!(result, Err(SqliteError::Stopped)),
            "stopped at check {nth} of `{phase}`"
        );
        assert!(fired.elapsed() < BOUND, "{phase}: {:?}", fired.elapsed());
        self.ix.stop_maintenance(false);
        assert_eq!(self.segments(), segments, "{phase}");
        assert_eq!(self.answers(), answers, "{phase}");
        self.whole();
    }

    fn seal(&self) {
        let mut plan = self.ix.prepare_seal(&self.c).unwrap().unwrap();
        self.ix.stage_seal(&self.c, &mut plan).unwrap();
        assert!(self.ix.publish(&self.c, &plan).unwrap());
    }

    /// two segments with rows that were updated and deleted since: a merge of them leaves hidden rows out
    fn two_segments(&self, rows: i64) {
        self.seal();
        insert(&self.c, rows..rows + rows / 4);
        self.c
            .execute_batch(&format!(
                "DELETE FROM h WHERE id % 10 = 5 AND id < {rows}; UPDATE h SET v = zeroblob(length(v)) WHERE id % 97 = 1"
            ))
            .unwrap();
        self.seal();
        assert_eq!(self.segments(), 2);
    }

    /// arms the hook for a call that is to succeed; `fired` says whether the flag was set
    fn set_at(&self, phase: &'static str, nth: usize) {
        *self.trap.lock().unwrap() = Trap {
            armed: Some((phase, nth)),
            ..Trap::default()
        };
    }

    fn fired(&self) -> bool {
        self.trap.lock().unwrap().fired.is_some()
    }

    /// the image parts and the parts of chunks of no segment
    fn staged_rows(&self) -> i64 {
        self.c
            .query_row(
                "SELECT (SELECT count(*) FROM i_tv_img WHERE seg NOT IN (SELECT id FROM i_tv_seg)) + (SELECT count(*) FROM i_tv_chunk WHERE id NOT IN (SELECT chunk FROM i_tv_ref WHERE seg IN (SELECT id FROM i_tv_seg)))",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn unnamed_images(&self) -> i64 {
        self.c
            .query_row(
                "SELECT count(*) FROM i_tv_img WHERE seg NOT IN (SELECT id FROM i_tv_seg)",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }
}

#[test]
fn every_maintenance_call_refuses_while_the_flag_is_set_and_the_rest_goes_on() {
    let t = T::new("flag", MergeMode::Insert, true, 1500);
    t.two_segments(1500);
    insert(&t.c, 5000..5100);
    let mut seal = t.ix.prepare_seal(&t.c).unwrap().unwrap();
    let mut merge = t.ix.prepare_merge(&t.c, true).unwrap().unwrap();
    t.ix.stop_maintenance(true);
    let stopped = |r: Result<(), SqliteError>| assert!(matches!(r, Err(SqliteError::Stopped)));
    stopped(t.ix.prepare_seal(&t.c).map(drop));
    stopped(t.ix.prepare_merge(&t.c, true).map(drop));
    stopped(t.ix.stage_seal(&t.c, &mut seal).map(drop));
    stopped(t.ix.stage_merge(&t.c, &mut merge).map(drop));
    stopped(t.ix.seal(&t.c).map(drop));
    stopped(t.ix.merge(&t.c).map(drop));
    stopped(t.ix.merge_now(&t.c).map(drop));
    stopped(t.ix.settle(&t.c).map(drop));
    stopped(t.ix.maintain(&t.c).map(drop));
    // the publishes, the writes, and the search are not stopped: the plans that were built before still publish
    t.c.execute(
        "INSERT INTO h VALUES (?1, ?2)",
        params![9000, blob(1_000_000)],
    )
    .unwrap();
    assert_eq!(t.answers()[0][0].0, 9000);
    assert!(t.ix.publish(&t.c, &seal).unwrap());
    assert!(t.ix.publish_merge(&t.c, &merge).unwrap());
    t.c.execute("DELETE FROM h WHERE id = 9000", []).unwrap();
    assert_ne!(t.answers()[0][0].0, 9000);
    t.ix.stop_maintenance(false);
    t.ix.maintain(&t.c).unwrap();
    insert(&t.c, 9100..9101);
    assert!(t.ix.seal(&t.c).unwrap());
    t.whole();
}

#[test]
fn a_seal_that_is_stopped_leaves_the_tail_as_it_was() {
    for codes_only in [true, false] {
        let t = T::new("seal", MergeMode::Insert, codes_only, 3000);
        for (phase, nth) in [("start", 1), ("read", 3), ("build", 1), ("build", 20)] {
            t.stop_at(phase, nth, || t.ix.prepare_seal(&t.c).map(drop));
        }
        t.stop_at("finish", 1, || t.ix.prepare_seal(&t.c).map(drop));
        t.stop_at("start", 1, || t.ix.maintain(&t.c));
        t.seal();
        assert_eq!(t.segments(), 1);
        assert_eq!(t.ix.tail_rows(&t.c).unwrap(), 0);
        t.whole();
    }
}

#[test]
fn a_staging_that_is_stopped_leaves_parts_that_the_next_one_deletes() {
    let t = T::new("stage", MergeMode::Insert, true, 20_000);
    let mut plan = t.ix.prepare_seal(&t.c).unwrap().unwrap();
    // the first check of the staging is that of the cleanup, then one comes before each part of the chunk of codes and of the image
    t.stop_at("stage", 5, || t.ix.stage_seal(&t.c, &mut plan));
    // parts of the chunks of codes that no segment names yet, and after them parts of the image
    assert!(t.staged_rows() >= 2, "{}", t.staged_rows());
    assert!(t.ix.stage_seal(&t.c, &mut plan).unwrap());
    assert!(t.ix.publish(&t.c, &plan).unwrap());
    assert_eq!(t.unnamed_images(), 0);
    t.whole();
}

fn stopped_merge(mode: MergeMode, codes_only: bool) {
    let name = format!("merge-{mode:?}");
    let t = T::new(&name, mode, codes_only, 3000);
    t.two_segments(3000);
    for (phase, nth) in [
        ("start", 1),
        ("load", 1),
        ("read", 2),
        ("build", 1),
        ("build", 10),
        ("finish", 1),
    ] {
        t.stop_at(phase, nth, || t.ix.prepare_merge(&t.c, true).map(drop));
    }
    let mut plan = t.ix.prepare_merge(&t.c, true).unwrap().unwrap();
    assert_eq!(plan.inserted().is_some(), mode == MergeMode::Insert);
    t.stop_at("stage", 3, || t.ix.stage_merge(&t.c, &mut plan));
    assert!(t.ix.stage_merge(&t.c, &mut plan).unwrap());
    assert!(t.ix.publish_merge(&t.c, &plan).unwrap());
    assert_eq!(t.segments(), 1);
    assert_eq!(t.unnamed_images(), 0);
    t.whole();
}

#[test]
fn an_insert_merge_that_is_stopped_leaves_its_inputs() {
    stopped_merge(MergeMode::Insert, true);
    stopped_merge(MergeMode::Insert, false);
}

#[test]
fn a_rebuild_merge_that_is_stopped_leaves_its_inputs() {
    stopped_merge(MergeMode::Rebuild, true);
    stopped_merge(MergeMode::Rebuild, false);
}

#[test]
fn a_settle_that_is_stopped_keeps_the_marks() {
    let t = T::new("settle", MergeMode::Insert, true, 3000);
    t.seal();
    t.c.execute_batch("DELETE FROM h WHERE id % 3 = 0").unwrap();
    let marks = || -> i64 {
        t.c.query_row("SELECT count(*) FROM i_tv_del WHERE seg = 0", [], |r| {
            r.get(0)
        })
        .unwrap()
    };
    let before = marks();
    // before the lock, inside it, between two rows, and before the commit
    for nth in [1, 2, 6, 17] {
        t.stop_at("settle", nth, || t.ix.settle(&t.c));
        assert_eq!(marks(), before, "check {nth}");
    }
    assert!(t.ix.settle(&t.c).unwrap());
    assert_eq!(marks(), 0);
    t.whole();
}

/// A segment of 50,000 rows measures its effort after the build.
#[test]
#[cfg_attr(debug_assertions, ignore = "a build of 50,000 rows: release only")]
fn an_effort_measurement_that_is_stopped_drops_the_plan() {
    for codes_only in [true, false] {
        let t = T::new("effort", MergeMode::Insert, codes_only, 50_000);
        for nth in [1, 2, 40, 300] {
            t.stop_at("effort", nth, || t.ix.prepare_seal(&t.c).map(drop));
        }
        t.seal();
        assert!(t.ix.segments_measured(&t.c).unwrap()[0].1 > 0);
        t.whole();
    }
}

/// A merge whose cleanup was stopped leaves images behind. A host that only calls `seal`, `merge`, and `merge_now` stages nothing: the
/// cleanup of its next merge takes them.
#[test]
fn a_later_merge_deletes_the_images_that_a_stopped_cleanup_left() {
    for stopped_from_the_start in [false, true] {
        let name = format!("cleanup-{stopped_from_the_start}");
        let t = T::new(&name, MergeMode::Insert, true, 3000);
        t.two_segments(3000);
        if stopped_from_the_start {
            let plan = t.ix.prepare_merge(&t.c, true).unwrap().unwrap();
            t.ix.stop_maintenance(true);
            assert!(t.ix.publish_merge(&t.c, &plan).unwrap());
        } else {
            t.set_at("cleanup", 2);
            assert!(t.ix.merge_now(&t.c).unwrap());
            assert!(t.fired());
        }
        assert_eq!(t.segments(), 1);
        assert!(t.unnamed_images() > 0);
        t.ix.stop_maintenance(false);
        insert(&t.c, 10_000..10_500);
        assert!(t.ix.seal(&t.c).unwrap());
        assert!(t.ix.merge_now(&t.c).unwrap());
        assert_eq!(t.unnamed_images(), 0);
        t.whole();
    }
}

/// The cleanup of a merge leaves the image that a plan of the handle has staged and not published yet.
#[test]
fn the_cleanup_of_a_merge_keeps_a_staged_image() {
    let t = T::new("keeps", MergeMode::Insert, true, 3000);
    t.two_segments(3000);
    let merge = t.ix.prepare_merge(&t.c, true).unwrap().unwrap();
    insert(&t.c, 10_000..11_000);
    let mut seal = t.ix.prepare_seal(&t.c).unwrap().unwrap();
    assert!(t.ix.stage_seal(&t.c, &mut seal).unwrap());
    let staged = t.unnamed_images();
    assert!(staged > 0);
    assert!(t.ix.publish_merge(&t.c, &merge).unwrap());
    // the inputs of the merge are gone and the staged image of the seal is not
    assert_eq!(t.unnamed_images(), staged);
    t.whole();
}

/// A merge on one handle leaves the image that another handle stages while the merge cleans up.
#[test]
fn a_merge_keeps_the_image_that_another_handle_is_staging() {
    let t = T::new("other", MergeMode::Insert, true, 3000);
    t.two_segments(3000);
    let merge = t.ix.prepare_merge(&t.c, true).unwrap().unwrap();
    insert(&t.c, 10_000..11_000);
    let other = Connection::open(&t.path).unwrap();
    other
        .set_limit(Limit::SQLITE_LIMIT_LENGTH, 100_000)
        .unwrap();
    let ix = SqliteIndex::open(&other, "i", config(MergeMode::Insert, true)).unwrap();
    let staged: Arc<Mutex<Option<SealPlan>>> = Arc::default();
    let b = Arc::new((Mutex::new(other), ix));
    let (b_hook, staged_hook) = (Arc::clone(&b), Arc::clone(&staged));
    let stage = move || {
        let c = b_hook.0.lock().unwrap();
        let mut plan = b_hook.1.prepare_seal(&c).unwrap().unwrap();
        assert!(b_hook.1.stage_seal(&c, &mut plan).unwrap());
        *staged_hook.lock().unwrap() = Some(plan);
    };
    t.trap.lock().unwrap().then = Some(("cleanup-start", Box::new(stage)));
    assert!(t.ix.publish_merge(&t.c, &merge).unwrap());
    let plan = staged
        .lock()
        .unwrap()
        .take()
        .expect("the other handle staged");
    assert!(b.1.publish(&b.0.lock().unwrap(), &plan).unwrap());
    t.whole();
}

/// A stop that comes when only the checkpoint is left is a success.
#[test]
fn a_stop_after_the_work_is_done_changes_nothing_but_the_checkpoint() {
    let t = T::new("done", MergeMode::Insert, true, 3000);
    t.seal();
    insert(&t.c, 3000..3600);
    let mut seal = t.ix.prepare_seal(&t.c).unwrap().unwrap();
    t.set_at("checkpoint", 1);
    assert!(t.ix.stage_seal(&t.c, &mut seal).unwrap());
    assert!(t.fired());
    t.ix.stop_maintenance(false);
    assert!(t.ix.publish(&t.c, &seal).unwrap());

    let mut merge = t.ix.prepare_merge(&t.c, true).unwrap().unwrap();
    t.set_at("checkpoint", 1);
    assert!(t.ix.stage_merge(&t.c, &mut merge).unwrap());
    assert!(t.fired());
    t.ix.stop_maintenance(false);
    assert!(t.ix.publish_merge(&t.c, &merge).unwrap());

    insert(&t.c, 4000..5000);
    // the last check of `maintain`, before its own checkpoint
    t.set_at("maintained", 1);
    let done = t.ix.maintain(&t.c).unwrap();
    assert!(t.fired());
    assert_eq!(done.sealed, 1);
    t.whole();
}

/// A stop after `maintain` has published returns what it published.
#[test]
fn maintain_returns_what_it_had_published_before_the_stop() {
    let t = T::new("counts", MergeMode::Insert, true, 3000);
    t.set_at("settle", 1);
    let done = t.ix.maintain(&t.c).unwrap();
    assert!(t.fired());
    assert_eq!((done.sealed, done.settled), (1, 0));
    assert_eq!(t.ix.tail_rows(&t.c).unwrap(), 0);
    // with nothing published yet it is `Stopped`
    assert!(matches!(t.ix.maintain(&t.c), Err(SqliteError::Stopped)));
    t.ix.stop_maintenance(false);
    t.whole();
}
