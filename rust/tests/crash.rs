//! Crash safety and the directory lock of `checkpoint` and `open` (phase 4 of docs/RUST-PARITY.md, issue #434). The checks mirror the Java tests
//! `ManifestCrashTest`, `TierHaltTest`, `SimulatedFsCrashTest` and `TierKillLongTest`, and ask the same of every directory that a cut can leave:
//! it opens as the generation before the publish or as the new one, never as a mixture, and then
//!
//! - nothing is lost: every id that the generation holds is found, with its own vector (`lost`);
//! - nothing comes back: a deleted id, and the old vector of a replaced id, are not found (`resurrected`, `wrongVector`);
//! - the number of live rows is the model's (`sizeDelta`);
//! - the files left are exactly those of that generation, and the next checkpoint works.
//!
//! The cuts: an error from the hook after each of the seven steps of a publish (a kill with the page cache kept); an error from the file
//! system at each of its operations, with the last write torn; a model of a power cut that drops the data and the names that no flush has made
//! durable, in every order that the flushes allow; a child process that aborts at each step; and a child process that is killed at random
//! moments while it publishes in a loop (`kill_loop`, slow: `TIERVEC_KILL_ROUNDS`).

#![cfg(not(any(loom, shuttle)))]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use tiervec::{
    Config, Error, Fs, Metric, Scratch, SearchParams, StdFs, Step, SumOrder, TieredIndex,
};

const DIM: usize = 6;

/// `TIERVEC_CRASH_STORAGE=mapped`: a seal writes and flushes its segment file before the checkpoint starts, so the checkpoint records the
/// generation file, its flush, the rename, the directory flush and the removal of the old manifest, and not the segment's operations as well
fn mapped_storage() -> bool {
    std::env::var("TIERVEC_CRASH_STORAGE").is_ok_and(|v| v == "mapped")
}

fn vector(seed: i64, id: i64) -> Vec<f32> {
    fn mix(z: u64) -> u64 {
        let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    let mut state = ((seed as u64) << 32).wrapping_add(id as u64);
    (0..DIM)
        .map(|_| {
            state = mix(state);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

fn config() -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.build_threads = 1;
    c.split_beam = false;
    // TIERVEC_CRASH_STORAGE=mapped runs every test of this file with `vectorStorage MAPPED` (phase 5b): the segments that a seal or a merge builds
    // after the first checkpoint are written at build time and named by the next one. CI runs both.
    if std::env::var("TIERVEC_CRASH_STORAGE").is_ok_and(|v| v == "mapped") {
        c.vector_storage = tiervec::VectorStorage::Mapped;
    }
    // TIERVEC_CRASH_CODES=rabitq2 runs every test of this file with RaBitQ codes in the segments (`graph.codes`, issue #74), as CI does
    if std::env::var("TIERVEC_CRASH_CODES").is_ok_and(|v| v == "rabitq2") {
        c.graph.rabitq_bits = 2;
    }
    c
}

fn work(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("crash")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// The live rows of a generation, and every vector that was ever written (the vector of an id at each of its versions).
#[derive(Clone, Default)]
struct Model {
    live: BTreeMap<i64, Vec<f32>>,
}

#[derive(Default)]
struct Ever(Vec<(i64, Vec<f32>)>);

/// A tier and its model: every operation is applied to both.
struct Rig {
    tier: TieredIndex,
    model: Model,
    ever: Ever,
}

impl Rig {
    fn new() -> Rig {
        Rig::with(config())
    }
    fn with(cfg: Config) -> Rig {
        Rig {
            tier: TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap(),
            model: Model::default(),
            ever: Ever::default(),
        }
    }
    fn add(&mut self, id: i64, seed: i64) {
        let v = vector(seed, id);
        self.tier.add(id, &v).unwrap();
        self.ever.0.push((id, v.clone()));
        self.model.live.insert(id, v);
    }
    fn delete(&mut self, id: i64) {
        self.tier.delete(id).unwrap();
        self.model.live.remove(&id);
    }
}

/// The generation before the cut (rows in two segments' worth: one sealed, a tail, deletes and a replace) and the writes after it.
fn first_generation(dir: &Path) -> Rig {
    first_generation_with(dir, config())
}

fn first_generation_with(dir: &Path, cfg: Config) -> Rig {
    let mut r = Rig::with(cfg);
    for id in 0..50 {
        r.add(id, 11);
    }
    r.tier.seal_now().unwrap();
    for id in 50..65 {
        r.add(id, 11);
    }
    r.delete(3);
    r.delete(55);
    r.add(7, 12); // a replace of a sealed row
    r.tier.checkpoint(dir).unwrap();
    r
}

/// the writes of the second generation: a new segment, more rows in the tail, deletes of sealed and tail rows, a replace, an id that returns
fn second_writes(r: &mut Rig) {
    for id in 65..80 {
        r.add(id, 13);
    }
    r.tier.seal_now().unwrap();
    for id in 80..90 {
        r.add(id, 13);
    }
    r.delete(10);
    r.delete(70);
    r.delete(85);
    r.add(20, 14);
    r.add(3, 15);
}

/// What `lost`, `resurrected`, `wrongVector` and `sizeDelta` of the Java tests ask of an opened tier.
fn check(t: &TieredIndex, model: &Model, ever: &Ever) -> Result<(), String> {
    if t.len() != model.live.len() {
        return Err(format!(
            "sizeDelta {}: {} live rows, the model has {}",
            t.len() as i64 - model.live.len() as i64,
            t.len(),
            model.live.len()
        ));
    }
    let mut scratch = Scratch::new();
    let mut top = |v: &[f32]| {
        t.search(v, &SearchParams::new(1, 200), &mut scratch)
            .map_err(|e| e.to_string())
    };
    for (id, v) in &model.live {
        let hit = top(v)?;
        if hit.first().map(|h| (h.id, h.score)) != Some((*id, 0.0)) {
            return Err(format!(
                "lost or wrongVector: id {id} is not found as itself, got {hit:?}"
            ));
        }
    }
    for (id, v) in &ever.0 {
        let hit = top(v)?;
        let found = hit.first().is_some_and(|h| h.id == *id && h.score == 0.0);
        if found && model.live.get(id) != Some(v) {
            return Err(format!(
                "resurrected: id {id} is found with a vector that it no longer has"
            ));
        }
    }
    Ok(())
}

/// the names that a generation leaves in a directory after an open: its generation file (manifest, tombstones and tail rows in one), its segments
fn files_of(dir: &Path) -> BTreeSet<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "LOCK")
        .collect()
}

fn single_generation(dir: &Path) -> Result<(), String> {
    let names = files_of(dir);
    let kinds = |p: &str| names.iter().filter(|n| n.starts_with(p)).count();
    if names.iter().any(|n| n.ends_with(".tmp"))
        || kinds("manifest-") != 1
        || kinds("tomb-") != 0
        || kinds("tail-") != 0
    {
        return Err(format!(
            "the files of more than one generation are left: {names:?}"
        ));
    }
    Ok(())
}

/// Opens the directory and says which of the models it is. The tier is closed again.
fn which(dir: &Path, models: &[&Rig]) -> Result<usize, String> {
    let t = TieredIndex::open_with(dir, config(), SumOrder::Scalar)
        .map_err(|e| format!("open: {e}"))?;
    let mut why = Vec::new();
    for (i, r) in models.iter().enumerate() {
        match check(&t, &r.model, &r.ever) {
            Ok(()) => {
                single_generation(dir).map_err(|e| format!("generation {i}: {e}"))?;
                // the next checkpoint works, and a further open gives the same
                t.add(1_000_000, &vector(99, 1))
                    .map_err(|e| e.to_string())?;
                t.checkpoint(dir)
                    .map_err(|e| format!("the next checkpoint: {e}"))?;
                t.close();
                let again = TieredIndex::open_with(dir, config(), SumOrder::Scalar)
                    .map_err(|e| format!("reopen: {e}"))?;
                if again.len() != r.model.live.len() + 1 {
                    return Err("the next checkpoint did not keep its row".into());
                }
                return Ok(i);
            }
            Err(e) => why.push(format!("generation {i}: {e}")),
        }
    }
    Err(why.join("; "))
}

/// the steps at which the hook cuts the publish
fn cut_at(step: Step) -> impl Fn(Step) -> io::Result<()> {
    move |s| {
        if s == step {
            Err(io::Error::other(format!("cut after {step:?}")))
        } else {
            Ok(())
        }
    }
}

#[test]
fn a_cut_after_each_step_leaves_the_generation_before_or_the_one_after() {
    cut_each_step("step", second_writes);
}

/// The same cut after a merge: the second generation holds one merged segment (new file, no hidden rows) where the first held two, so the
/// cleanup that follows the manifest removes the files of the inputs, and a cut before the rename leaves them where they were.
#[test]
fn a_cut_after_each_step_of_a_checkpoint_that_follows_a_merge_leaves_one_generation() {
    cut_each_step("merged", |r| {
        second_writes(r);
        assert!(r.tier.merge_now().unwrap(), "the merge ran");
        assert_eq!(r.tier.segment_count(), 1);
        // under TIERVEC_CRASH_STORAGE=mapped the merge result was written at build time and mapped (the tier has had a directory since the
        // first generation), and the checkpoint that is cut names that file
        let mapped = std::env::var("TIERVEC_CRASH_STORAGE").is_ok_and(|v| v == "mapped");
        assert_eq!(r.tier.segments_mapped(), [mapped]);
    });
}

fn cut_each_step(tag: &str, writes: fn(&mut Rig)) {
    for step in Step::ALL {
        let dir = work(&format!("{tag}-{step:?}"));
        let before = first_generation(&dir);
        let mut after = Rig {
            tier: TieredIndex::create_with(DIM, Metric::L2, config(), SumOrder::Scalar).unwrap(),
            model: before.model.clone(),
            ever: Ever(before.ever.0.clone()),
        };
        drop(after.tier);
        let mut r = before;
        let m1 = Rig {
            tier: TieredIndex::create(DIM, Metric::L2, config()).unwrap(),
            model: r.model.clone(),
            ever: Ever(r.ever.0.clone()),
        };
        writes(&mut r);
        after = Rig {
            tier: TieredIndex::create(DIM, Metric::L2, config()).unwrap(),
            model: r.model.clone(),
            ever: Ever(r.ever.0.clone()),
        };
        let err = r
            .tier
            .checkpoint_with(&dir, &StdFs, &cut_at(step))
            .unwrap_err();
        assert!(err.to_string().contains("cut after"), "{err}");
        r.tier.close(); // a killed process holds no lock
        let got = which(&dir, &[&m1, &after]).unwrap_or_else(|e| panic!("{step:?}: {e}"));
        let renamed = step >= Step::ManifestRenamed;
        assert_eq!(got, usize::from(renamed), "{step:?}: generation {got}");
    }
}

#[test]
fn an_uncut_checkpoint_gives_the_new_generation_and_a_second_one_writes_nothing() {
    let dir = work("uncut");
    let mut r = first_generation(&dir);
    assert_eq!(r.tier.persisted_generation(), Some(1));
    second_writes(&mut r);
    r.tier.checkpoint(&dir).unwrap();
    assert_eq!(r.tier.persisted_generation(), Some(2));
    let names = files_of(&dir);
    // nothing changed: no generation, the same files
    r.tier.checkpoint(&dir).unwrap();
    assert_eq!(r.tier.persisted_generation(), Some(2));
    assert_eq!(files_of(&dir), names);
    r.tier.add(500, &vector(1, 500)).unwrap();
    r.tier.checkpoint(&dir).unwrap();
    assert_eq!(r.tier.persisted_generation(), Some(3));
}

/// the flushes that a recorder saw, in order
fn flushes(rec: &Recorder) -> Vec<String> {
    rec.events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            Event::Sync { name } => Some(format!("file {name}")),
            Event::SyncDir => Some("directory".to_string()),
            _ => None,
        })
        .collect()
}

fn recorder() -> Recorder {
    Recorder {
        events: Mutex::new(Vec::new()),
    }
}

/// [`Recorder`] whose first `sync_dir` after a rename fails (the flush of the directory after the rename): the flush did not happen as far as
/// the model of the disk goes
struct FailsDirSync {
    rec: Recorder,
    failed: AtomicUsize,
}

impl FailsDirSync {
    fn new() -> FailsDirSync {
        FailsDirSync {
            rec: recorder(),
            failed: AtomicUsize::new(0),
        }
    }
}

impl Fs for FailsDirSync {
    fn write_file(&self, path: &Path, bytes: &[u8], fresh: bool) -> io::Result<()> {
        self.rec.write_file(path, bytes, fresh)
    }
    fn write_at(&self, path: &Path, offset: u64, bytes: &[u8]) -> io::Result<()> {
        self.rec.write_at(path, offset, bytes)
    }
    fn sync_file(&self, path: &Path) -> io::Result<()> {
        self.rec.sync_file(path)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.rec.rename(from, to)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        let renamed = self
            .rec
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, Event::Rename { .. }));
        if renamed && self.failed.fetch_add(1, Ordering::SeqCst) == 0 {
            Err(broken())
        } else {
            self.rec.sync_dir(dir)
        }
    }
    fn remove(&self, path: &Path) -> io::Result<bool> {
        self.rec.remove(path)
    }
    fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.rec.create_dir(path)
    }
}

/// #331 (gate 7): the flushes of a checkpoint. After the tier's own successful publish a changed checkpoint flushes twice (the generation file
/// and the directory after the rename) and one that finds nothing to record flushes nothing. The directory is flushed once more before the
/// rename when the tier does not know that the generation it replaces is durable: the first generation of a directory, the first checkpoint after
/// an open, and a retry after a failed publish. Segments that the generation reuses are not flushed again.
#[test]
fn a_changed_checkpoint_flushes_twice_and_an_unchanged_one_not_at_all() {
    let tmp = |g: u32| format!("file manifest-{g:020}.tvm.tmp");
    let dir = work("flush-count");
    let r = first_generation(&dir);
    // after its own publish: 2
    r.tier.add(500, &vector(1, 500)).unwrap();
    let rec = recorder();
    r.tier.checkpoint_with(&dir, &rec, &|_| Ok(())).unwrap();
    assert_eq!(r.tier.persisted_generation(), Some(2));
    assert_eq!(flushes(&rec), vec![tmp(2), "directory".to_string()]);
    // nothing changed: 0
    let rec = recorder();
    r.tier.checkpoint_with(&dir, &rec, &|_| Ok(())).unwrap();
    assert_eq!(r.tier.persisted_generation(), Some(2));
    assert_eq!(flushes(&rec), Vec::<String>::new());
    // the first checkpoint after an open: 3
    r.tier.close();
    let t = TieredIndex::open_with(&dir, config(), SumOrder::Scalar).unwrap();
    t.add(501, &vector(1, 501)).unwrap();
    let rec = recorder();
    t.checkpoint_with(&dir, &rec, &|_| Ok(())).unwrap();
    assert_eq!(t.persisted_generation(), Some(3));
    assert_eq!(
        flushes(&rec),
        vec![tmp(3), "directory".to_string(), "directory".to_string()]
    );
    // and the next one is 2 again
    t.add(502, &vector(1, 502)).unwrap();
    let rec = recorder();
    t.checkpoint_with(&dir, &rec, &|_| Ok(())).unwrap();
    assert_eq!(flushes(&rec), vec![tmp(4), "directory".to_string()]);
    // a failure of the flush after the rename: the retry flushes the directory before its rename (3)
    t.add(503, &vector(1, 503)).unwrap();
    let failing = FailsDirSync::new();
    assert!(t.checkpoint_with(&dir, &failing, &|_| Ok(())).is_err());
    let rec = recorder();
    t.checkpoint_with(&dir, &rec, &|_| Ok(())).unwrap();
    let seen = flushes(&rec);
    assert_eq!(
        seen[seen.len() - 3..],
        [tmp(6), "directory".to_string(), "directory".to_string()]
    );
    // the first generation of a directory: 3
    let first = work("flush-count-first");
    let mut r = Rig::new();
    for id in 0..10 {
        r.add(id, 5);
    }
    let rec = recorder();
    r.tier.checkpoint_with(&first, &rec, &|_| Ok(())).unwrap();
    // a directory that did not exist is made durable first (one more flush of a directory), then the three of the generation
    let seen = flushes(&rec);
    assert_eq!(seen.len(), 4, "{seen:?}");
    assert_eq!(
        seen[1..],
        [tmp(1), "directory".to_string(), "directory".to_string()]
    );
}

/// A first checkpoint whose flush of the directory after the rename fails, then the retry (a generation of its own, above the renamed one): a
/// power cut anywhere in the two leaves no directory, or a generation that opens. Without the flush before the rename of the retry, the retry's
/// rename could survive while the first generation's rename and the names of the retry's segment files are lost.
#[test]
fn a_failed_first_checkpoint_and_its_retry_leave_nothing_or_a_generation() {
    let dir = work("first-retry");
    let mut r = Rig::new();
    for id in 0..40 {
        r.add(id, 21);
    }
    r.tier.seal_now().unwrap();
    for id in 40..50 {
        r.add(id, 21);
    }
    r.delete(5);
    let m = Rig {
        tier: Rig::new().tier,
        model: r.model.clone(),
        ever: Ever(r.ever.0.clone()),
    };
    let base = work("first-retry-base");
    let target = dir.join("index");
    let fs = FailsDirSync::new();
    assert!(r.tier.checkpoint_with(&target, &fs, &|_| Ok(())).is_err());
    r.tier.checkpoint_with(&target, &fs, &|_| Ok(())).unwrap();
    let events = fs.rec.events.into_inner().unwrap();
    let out = work("first-retry-state");
    let mut generations = 0;
    for upto in 0..=events.len() {
        crash_states(
            &base,
            &events,
            upto,
            true, // every subset of the unflushed name changes: the loss that the flush before the rename guards against is one of them
            &out,
            &mut |d, what| match TieredIndex::open_with(d, config(), SumOrder::Scalar) {
                Err(Error::NoManifest(_)) => {}
                Err(e) => panic!("{what}: {e}"),
                Ok(t) => {
                    generations += 1;
                    check(&t, &m.model, &m.ever).unwrap_or_else(|e| panic!("{what}: {e}"));
                }
            },
        );
    }
    assert!(generations > 0);
}

// ------------------------------------------------------------------------------------------------------------- errors from the file system

/// The file system fails at its n-th operation (counting from 0). A write is torn first: half of its bytes reach the file.
struct Failing {
    at: usize,
    count: AtomicUsize,
}

impl Failing {
    fn new(at: usize) -> Failing {
        Failing {
            at,
            count: AtomicUsize::new(0),
        }
    }
    fn tick(&self) -> bool {
        self.count.fetch_add(1, Ordering::SeqCst) == self.at
    }
    fn ops(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }
}

fn broken() -> io::Error {
    io::Error::other("injected fault")
}

impl Fs for Failing {
    fn write_file(&self, path: &Path, bytes: &[u8], fresh: bool) -> io::Result<()> {
        if self.tick() {
            StdFs.write_file(path, &bytes[..bytes.len() / 2], fresh)?;
            return Err(broken());
        }
        StdFs.write_file(path, bytes, fresh)
    }
    fn write_at(&self, path: &Path, offset: u64, bytes: &[u8]) -> io::Result<()> {
        if self.tick() {
            StdFs.write_at(path, offset, &bytes[..bytes.len() / 2])?;
            return Err(broken());
        }
        StdFs.write_at(path, offset, bytes)
    }
    fn sync_file(&self, path: &Path) -> io::Result<()> {
        if self.tick() {
            Err(broken())
        } else {
            StdFs.sync_file(path)
        }
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.tick() {
            Err(broken())
        } else {
            StdFs.rename(from, to)
        }
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        if self.tick() {
            Err(broken())
        } else {
            StdFs.sync_dir(dir)
        }
    }
    fn remove(&self, path: &Path) -> io::Result<bool> {
        if self.tick() {
            Err(broken())
        } else {
            StdFs.remove(path)
        }
    }
    fn create_dir(&self, path: &Path) -> io::Result<()> {
        if self.tick() {
            Err(broken())
        } else {
            StdFs.create_dir(path)
        }
    }
}

fn copy_dir(from: &Path, to: &Path) {
    let _ = fs::remove_dir_all(to);
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        fs::copy(e.path(), to.join(e.file_name())).unwrap();
    }
}

#[test]
fn an_error_at_any_file_operation_leaves_a_generation_and_the_retry_works() {
    // the number of operations of the checkpoint
    let total = {
        let dir = work("ops-count");
        let mut r = first_generation(&dir);
        second_writes(&mut r);
        let counting = Failing::new(usize::MAX);
        r.tier
            .checkpoint_with(&dir, &counting, &|_| Ok(()))
            .unwrap();
        counting.ops()
    };
    assert!(
        total >= if mapped_storage() { 5 } else { 7 },
        "{total} operations"
    );
    for at in 0..total {
        let dir = work(&format!("fault-{at}"));
        let mut r = first_generation(&dir);
        let m1 = Rig {
            tier: Rig::new().tier,
            model: r.model.clone(),
            ever: Ever(r.ever.0.clone()),
        };
        second_writes(&mut r);
        let m2 = Rig {
            tier: Rig::new().tier,
            model: r.model.clone(),
            ever: Ever(r.ever.0.clone()),
        };
        let fs = Failing::new(at);
        assert!(
            r.tier.checkpoint_with(&dir, &fs, &|_| Ok(())).is_err(),
            "operation {at} did not fail the call"
        );
        // the directory as the failure left it, opened by another process
        let copy = work(&format!("fault-{at}-copy"));
        copy_dir(&dir, &copy);
        which(&copy, &[&m1, &m2]).unwrap_or_else(|e| panic!("error at operation {at}: {e}"));
        // the tier is still alive: the same call again writes the new generation
        r.tier
            .checkpoint(&dir)
            .unwrap_or_else(|e| panic!("retry after operation {at}: {e}"));
        r.tier.close();
        assert_eq!(
            which(&dir, &[&m2]),
            Ok(0),
            "after the retry of operation {at}"
        );
    }
}

// ------------------------------------------------------------------------------------------------------------- a power cut

/// One change that [`Recorder`] saw.
#[derive(Clone, Debug)]
enum Event {
    Write {
        name: String,
        bytes: Vec<u8>,
    },
    WriteAt {
        name: String,
        offset: u64,
        bytes: Vec<u8>,
    },
    Sync {
        name: String,
    },
    Rename {
        from: String,
        to: String,
    },
    SyncDir,
    Remove {
        name: String,
    },
}

/// [`StdFs`] that remembers every operation, for the model of a power cut.
struct Recorder {
    events: Mutex<Vec<Event>>,
}

impl Recorder {
    fn push(&self, e: Event) {
        self.events.lock().unwrap().push(e);
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().unwrap().to_string_lossy().into_owned()
}

impl Fs for Recorder {
    fn write_at(&self, path: &Path, offset: u64, bytes: &[u8]) -> io::Result<()> {
        StdFs.write_at(path, offset, bytes)?;
        self.push(Event::WriteAt {
            name: name_of(path),
            offset,
            bytes: bytes.to_vec(),
        });
        Ok(())
    }
    fn write_file(&self, path: &Path, bytes: &[u8], fresh: bool) -> io::Result<()> {
        StdFs.write_file(path, bytes, fresh)?;
        self.push(Event::Write {
            name: name_of(path),
            bytes: bytes.to_vec(),
        });
        Ok(())
    }
    fn sync_file(&self, path: &Path) -> io::Result<()> {
        StdFs.sync_file(path)?;
        self.push(Event::Sync {
            name: name_of(path),
        });
        Ok(())
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        StdFs.rename(from, to)?;
        self.push(Event::Rename {
            from: name_of(from),
            to: name_of(to),
        });
        Ok(())
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        StdFs.sync_dir(dir)?;
        self.push(Event::SyncDir);
        Ok(())
    }
    fn remove(&self, path: &Path) -> io::Result<bool> {
        let was = StdFs.remove(path)?;
        if was {
            self.push(Event::Remove {
                name: name_of(path),
            });
        }
        Ok(was)
    }
    fn create_dir(&self, path: &Path) -> io::Result<()> {
        StdFs.create_dir(path)
    }
}

/// a file as the model of the file system knows it: the bytes that were written, and whether they were flushed
#[derive(Clone)]
struct Node {
    bytes: Vec<u8>,
    synced: bool,
}

type Names = BTreeMap<String, usize>;

/// The effect of an event on the files and the names; false when it cannot apply (a rename whose source is gone). `latest` is the file that each
/// name was last created for, whether or not its name survives the cut: a write into a file, and the flush of it, belong to the file and not to
/// its name. `named` says whether the name changes of this event (a create, a rename, a remove) happen in the state being built.
fn apply(
    names: &mut Names,
    latest: &mut Names,
    files: &mut Vec<Node>,
    e: &Event,
    named: bool,
) -> bool {
    match e {
        Event::Write { name, bytes } => {
            files.push(Node {
                bytes: bytes.clone(),
                synced: false,
            });
            latest.insert(name.clone(), files.len() - 1);
            if named {
                names.insert(name.clone(), files.len() - 1);
            }
            true
        }
        Event::WriteAt {
            name,
            offset,
            bytes,
        } => match latest.get(name) {
            Some(&f) => {
                let data = &mut files[f].bytes;
                let end = *offset as usize + bytes.len();
                if data.len() < end {
                    data.resize(end, 0);
                }
                data[*offset as usize..end].copy_from_slice(bytes);
                true
            }
            None => false,
        },
        Event::Sync { name } => {
            if let Some(&f) = latest.get(name) {
                files[f].synced = true;
            }
            true
        }
        Event::Rename { from, to } => {
            if !named {
                return false;
            }
            match names.remove(from) {
                Some(f) => {
                    names.insert(to.clone(), f);
                    latest.insert(to.clone(), f);
                    true
                }
                None => false,
            }
        }
        Event::SyncDir => true,
        Event::Remove { name } => named && names.remove(name).is_some(),
    }
}

/// How much of a file that was not flushed survives a power cut
#[derive(Clone, Copy, Debug)]
enum Keep {
    None,
    Half,
    All,
}

/// Every directory that a power cut can leave after the first `upto` events: the names that the last flush of the directory made durable, plus
/// any subset of the name changes since (`subsets` limits how many: all of them when small), and each file that was not flushed keeps none,
/// half or all of its bytes.
fn crash_states(
    base: &Path,
    events: &[Event],
    upto: usize,
    full: bool,
    out: &Path,
    visit: &mut dyn FnMut(&Path, String),
) {
    let load = || {
        let mut names = Names::new();
        let mut files = Vec::new();
        for e in fs::read_dir(base).unwrap() {
            let e = e.unwrap();
            let n = e.file_name().to_string_lossy().into_owned();
            files.push(Node {
                bytes: fs::read(e.path()).unwrap(),
                synced: true,
            });
            names.insert(n, files.len() - 1);
        }
        (names, files)
    };
    let is_name_change = |e: &Event| {
        matches!(
            e,
            Event::Write { .. } | Event::Rename { .. } | Event::Remove { .. }
        )
    };
    // durable names: replay up to the last SyncDir at or before `upto`, the rest is pending
    let last_sync = events[..upto]
        .iter()
        .rposition(|e| matches!(e, Event::SyncDir));
    let (durable_end, pending) = match last_sync {
        Some(i) => (i + 1, &events[i + 1..upto]),
        None => (0, &events[..upto]),
    };
    let (mut names, mut files) = load();
    let mut latest = names.clone();
    for e in &events[..durable_end] {
        apply(&mut names, &mut latest, &mut files, e, true);
    }
    // the data of the files that were written: a Sync event anywhere in `..upto` made its file durable
    // the subsets are of the name changes only: the bytes that a file got before a flush of it survive with its name, whatever the other names do
    let changes: Vec<usize> = (0..pending.len())
        .filter(|&k| is_name_change(&pending[k]))
        .collect();
    let n = changes.len();
    let masks: Vec<u32> = if full || n <= 4 {
        (0..1u32 << n.min(10)).collect()
    } else {
        let mut m: Vec<u32> = (0..=n as u32).map(|k| (1u32 << k) - 1).collect(); // every prefix
        m.extend((0..n).map(|k| 1u32 << k));
        m
    };
    for mask in masks {
        let (mut names, mut latest, mut files) = (names.clone(), latest.clone(), files.clone());
        for (k, e) in pending.iter().enumerate() {
            let named = changes
                .iter()
                .position(|&c| c == k)
                .is_none_or(|bit| mask >> bit & 1 == 1);
            apply(&mut names, &mut latest, &mut files, e, named);
        }
        // a sync that happened after the name event but before the crash flushes the file, whichever name it has now
        for keep in [Keep::None, Keep::Half, Keep::All] {
            let _ = fs::remove_dir_all(out);
            fs::create_dir_all(out).unwrap();
            for (name, &f) in &names {
                let node = &files[f];
                let cut = if node.synced {
                    node.bytes.len()
                } else {
                    match keep {
                        Keep::None => 0,
                        Keep::Half => node.bytes.len() / 2,
                        Keep::All => node.bytes.len(),
                    }
                };
                fs::write(out.join(name), &node.bytes[..cut]).unwrap();
            }
            visit(
                out,
                format!(
                    "after {upto} of {} events, names {mask:b}, unflushed data {keep:?}",
                    events.len()
                ),
            );
        }
    }
}

fn power_cut_run(full: bool) {
    let dir = work("power");
    let mut r = first_generation(&dir);
    let m1 = Rig {
        tier: Rig::new().tier,
        model: r.model.clone(),
        ever: Ever(r.ever.0.clone()),
    };
    second_writes(&mut r);
    let m2 = Rig {
        tier: Rig::new().tier,
        model: r.model.clone(),
        ever: Ever(r.ever.0.clone()),
    };
    let base = work("power-base");
    copy_dir(&dir, &base);
    let rec = Recorder {
        events: Mutex::new(Vec::new()),
    };
    r.tier.checkpoint_with(&dir, &rec, &|_| Ok(())).unwrap();
    let events = rec.events.into_inner().unwrap();
    assert!(
        events.len() >= if mapped_storage() { 5 } else { 7 },
        "{} events",
        events.len()
    );
    let out = work("power-state");
    let mut states = 0;
    for upto in 0..=events.len() {
        crash_states(&base, &events, upto, full, &out, &mut |d, what| {
            states += 1;
            // the lock file is not an event of the publish
            which(d, &[&m1, &m2]).unwrap_or_else(|e| panic!("{what}: {e}"));
        });
    }
    println!(
        "power cut: {} events, {states} directories, every one opens as a generation",
        events.len()
    );
    assert!(
        states > if mapped_storage() { 30 } else { 100 },
        "{states} directories"
    );
}

#[test]
fn a_power_cut_leaves_one_generation() {
    power_cut_run(false);
}

#[test]
#[ignore = "slow tier: every subset of the unflushed name changes"]
fn a_power_cut_in_every_order_of_the_names() {
    power_cut_run(true);
}

#[test]
fn the_first_publish_into_a_directory_leaves_nothing_or_the_generation() {
    let dir = work("first");
    let mut r = Rig::new();
    for id in 0..40 {
        r.add(id, 21);
    }
    r.tier.seal_now().unwrap();
    for id in 40..50 {
        r.add(id, 21);
    }
    r.delete(5);
    let m = Rig {
        tier: Rig::new().tier,
        model: r.model.clone(),
        ever: Ever(r.ever.0.clone()),
    };
    let base = work("first-base");
    let target = dir.join("index");
    let rec = Recorder {
        events: Mutex::new(Vec::new()),
    };
    r.tier.checkpoint_with(&target, &rec, &|_| Ok(())).unwrap();
    let events = rec.events.into_inner().unwrap();
    let out = work("first-state");
    for upto in 0..=events.len() {
        crash_states(
            &base,
            &events,
            upto,
            false,
            &out,
            &mut |d, what| match TieredIndex::open_with(d, config(), SumOrder::Scalar) {
                Err(Error::NoManifest(_)) => {}
                Err(e) => panic!("{what}: {e}"),
                Ok(t) => {
                    check(&t, &m.model, &m.ever).unwrap_or_else(|e| panic!("{what}: {e}"));
                }
            },
        );
    }
}

// ------------------------------------------------------------------------------------------------------------- real processes

/// the child of the next two tests: it writes the generations of the scenario and ends the process (a signal, no destructor, no flush) when told
#[test]
#[ignore = "run by the tests that start a child process"]
fn child_publishes() {
    let dir = PathBuf::from(std::env::var("TIERVEC_CHILD_DIR").unwrap());
    let abort_at: usize = std::env::var("TIERVEC_CHILD_STEP")
        .unwrap()
        .parse()
        .unwrap();
    let mut r = first_generation(&dir);
    second_writes(&mut r);
    let hook = move |s: Step| {
        if Step::ALL.iter().position(|x| *x == s) == Some(abort_at) {
            std::process::abort();
        }
        Ok(())
    };
    r.tier.checkpoint_with(&dir, &StdFs, &hook).unwrap();
}

fn run_child(test: &str, vars: &[(&str, String)]) -> std::process::Child {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", test, "--ignored", "--nocapture"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (k, v) in vars {
        cmd.env(k, v);
    }
    cmd.spawn().unwrap()
}

#[test]
fn a_process_that_aborts_at_each_step_leaves_a_generation() {
    for (i, step) in Step::ALL.iter().enumerate() {
        let dir = work(&format!("abort-{i}"));
        let mut child = run_child(
            "child_publishes",
            &[
                ("TIERVEC_CHILD_DIR", dir.display().to_string()),
                ("TIERVEC_CHILD_STEP", i.to_string()),
            ],
        );
        let status = child.wait().unwrap();
        assert!(!status.success(), "{step:?}: the child was to abort");
        // the models, built here in the same way
        let scratch = work(&format!("abort-{i}-model"));
        let before = first_generation(&scratch);
        let m1 = Rig {
            tier: Rig::new().tier,
            model: before.model.clone(),
            ever: Ever(before.ever.0.clone()),
        };
        let mut after = before;
        second_writes(&mut after);
        let got = which(&dir, &[&m1, &after]).unwrap_or_else(|e| panic!("{step:?}: {e}"));
        assert_eq!(got, usize::from(*step >= Step::ManifestRenamed), "{step:?}");
    }
}

/// the rows that a round writes: ids `10 r .. 10 r + 10`, and a delete of an id of the round before; every third round seals, every fourth merges
fn round(t: &TieredIndex, r: i64, live: &mut BTreeSet<i64>, worker: bool) {
    for id in 10 * r..10 * r + 10 {
        t.add(id, &vector(31, id)).unwrap();
        live.insert(id);
    }
    if r > 0 {
        t.delete(10 * r - 5).unwrap();
        live.remove(&(10 * r - 5));
    }
    // with the background worker the merges are its: a seal every second round gives it segments to merge beside the checkpoints
    if (worker && r % 2 == 1) || (!worker && r % 3 == 2) {
        t.seal_now().unwrap();
    }
    if !worker && r % 4 == 3 {
        t.merge_now().unwrap(); // the segments that the seals made, without the rows that the deletes hid
    }
}

/// the settings of a tier whose worker merges as soon as there are two segments
fn worker_config() -> Config {
    let mut c = config();
    c.max_segments = 1;
    c.merge_fan = 2;
    c.small_limit = 0;
    c
}

/// the child of `kill_loop`: it goes on from the directory, which holds the rounds below `TIERVEC_CHILD_FIRST`, writes rounds with a checkpoint
/// each, and says each round that is durable
#[test]
#[ignore = "run by the tests that start a child process"]
fn child_loops() {
    let dir = PathBuf::from(std::env::var("TIERVEC_CHILD_DIR").unwrap());
    let first: i64 = std::env::var("TIERVEC_CHILD_FIRST")
        .unwrap()
        .parse()
        .unwrap();
    let worker = std::env::var("TIERVEC_CHILD_WORKER").is_ok();
    let cfg = if worker { worker_config() } else { config() };
    let t = if first == 0 {
        TieredIndex::create_with(DIM, Metric::L2, cfg, SumOrder::Scalar).unwrap()
    } else {
        TieredIndex::open_with(&dir, cfg, SumOrder::Scalar).unwrap()
    };
    let t = std::sync::Arc::new(t);
    // the worker runs beside the rounds and their checkpoints, and is killed with the process
    let _worker = worker.then(|| t.spawn_merge_worker(std::time::Duration::from_millis(2)));
    for r in first..i64::MAX {
        round(&t, r, &mut BTreeSet::new(), worker);
        t.checkpoint(&dir).unwrap();
        println!("durable {r}");
    }
}

fn expected(rounds: i64) -> BTreeSet<i64> {
    let mut live = BTreeSet::new();
    for r in 0..rounds {
        for id in 10 * r..10 * r + 10 {
            live.insert(id);
        }
        if r > 0 {
            live.remove(&(10 * r - 5));
        }
    }
    live
}

fn kill_rounds(n: usize, worker: bool) {
    use std::io::BufRead;
    // one directory for each call: the fast test and the slow loop may run together
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let dir = work(&format!(
        "kill-loop{}-{}-{}",
        if worker { "-worker" } else { "" },
        std::process::id(),
        CALLS.fetch_add(1, Ordering::Relaxed)
    ));
    let mut durable = 0i64; // rounds that were reported durable, across the children
    let began = std::time::Instant::now();
    // a wall-clock bound, so that a fast disk (more rounds per kill) cannot run the job into its limit: the kills so far were all checked
    let budget = std::time::Duration::from_secs(
        std::env::var("TIERVEC_KILL_SECONDS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(900),
    );
    for k in 0..n {
        if began.elapsed() > budget {
            eprintln!(
                "stopped after {k} of {n} kills: {} s used",
                began.elapsed().as_secs()
            );
            break;
        }
        let mut vars = vec![
            ("TIERVEC_CHILD_DIR", dir.display().to_string()),
            ("TIERVEC_CHILD_FIRST", durable.to_string()),
        ];
        if worker {
            vars.push(("TIERVEC_CHILD_WORKER", "1".into()));
        }
        let mut child = run_child("child_loops", &vars);
        let out = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in io::BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(r) = line.strip_prefix("durable ") {
                    let _ = tx.send(r.parse::<i64>().unwrap());
                }
            }
        });
        // the child needs about a second to start and open; kill it at a moment that moves from round to round
        std::thread::sleep(std::time::Duration::from_millis(
            250 + (k as u64 * 37) % 400,
        ));
        child.kill().unwrap();
        child.wait().unwrap();
        while let Ok(r) = rx.try_recv() {
            durable = durable.max(r + 1);
        }
        // the directory holds `durable` rounds, or one more (the kill came after the rename and before the report)
        let t = match TieredIndex::open_with(&dir, config(), SumOrder::Scalar) {
            Ok(t) => t,
            Err(Error::NoManifest(_) | Error::Io { .. }) if durable == 0 => continue,
            Err(e) => panic!("kill {k}: open after {durable} durable rounds: {e}"),
        };
        // only these two are allowed; looking at every smaller count is quadratic in the rounds (it ran 29 minutes in CI, issue #442)
        let held = [durable, durable + 1].into_iter().find(|&n| {
            expected(n).len() == t.len() && {
                let mut s = Scratch::new();
                expected(n).iter().all(|id| {
                    t.search(&vector(31, *id), &SearchParams::new(1, 100), &mut s)
                        .unwrap()
                        .first()
                        .map(|h| h.id)
                        == Some(*id)
                })
            }
        });
        match held {
            Some(n) => {
                assert!(
                    n >= durable && n <= durable + 1,
                    "kill {k}: {n} rounds, {durable} were durable (lost)"
                );
                durable = n;
            }
            None => {
                panic!("kill {k}: the directory is none of the generations after {durable} rounds")
            }
        }
        t.close();
        eprintln!(
            "kill {k}: {durable} rounds durable, {} ms since the start",
            began.elapsed().as_millis()
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_process_killed_at_random_moments_while_it_publishes_loses_nothing_that_it_reported() {
    kill_rounds(6, false);
}

/// the same with the background merge worker of the child running beside its rounds and checkpoints (#447): a kill may come while the worker
/// builds a merge or swaps it in, while a checkpoint names the segments
#[test]
fn a_process_killed_while_its_merge_worker_runs_loses_nothing_that_it_reported() {
    kill_rounds(6, true);
}

/// A cut after each step of a checkpoint while the merge worker runs: the worker merges the segments that the writes made, and its swap may come
/// before, during or after the publish; the generation that the cut leaves is the one before or the one after, with the rows of the model.
#[test]
fn a_cut_after_each_step_with_the_merge_worker_running_leaves_one_generation() {
    for step in Step::ALL {
        let dir = work(&format!("worker-{step:?}"));
        let mut r = first_generation_with(&dir, worker_config());
        let m1 = Rig {
            tier: Rig::new().tier,
            model: r.model.clone(),
            ever: Ever(r.ever.0.clone()),
        };
        second_writes(&mut r);
        let after = Rig {
            tier: Rig::new().tier,
            model: r.model.clone(),
            ever: Ever(r.ever.0.clone()),
        };
        let tier = std::sync::Arc::new(r.tier);
        let w = tier.spawn_merge_worker(std::time::Duration::from_millis(1));
        w.wake();
        let err = tier
            .checkpoint_with(&dir, &StdFs, &cut_at(step))
            .unwrap_err();
        assert!(err.to_string().contains("cut after"), "{err}");
        // a killed process runs nothing more: close first, so that a merge of the worker that waited for the lock cannot swap in a segment
        // and drop the file that the cut manifest names (under TIERVEC_CRASH_STORAGE=mapped), then join the worker
        tier.close();
        w.stop();
        let got = which(&dir, &[&m1, &after]).unwrap_or_else(|e| panic!("{step:?}: {e}"));
        assert_eq!(got, usize::from(step >= Step::ManifestRenamed), "{step:?}");
    }
}

#[test]
#[ignore = "slow tier: many kills; TIERVEC_KILL_ROUNDS sets how many"]
fn kill_loop() {
    let n = std::env::var("TIERVEC_KILL_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100);
    kill_rounds(n, false);
}

#[test]
#[ignore = "slow tier: many kills with the merge worker running; TIERVEC_KILL_ROUNDS sets how many"]
fn kill_loop_worker() {
    let n = std::env::var("TIERVEC_KILL_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100);
    kill_rounds(n, true);
}

// ------------------------------------------------------------------------------------------------------------- the directory lock

#[test]
fn a_second_open_or_checkpoint_of_a_directory_in_use_is_refused_in_the_process() {
    let dir = work("lock");
    let r = first_generation(&dir);
    let before = files_of(&dir);
    // the first tier still holds the lock of its directory
    let refused = TieredIndex::open_with(&dir, config(), SumOrder::Scalar)
        .err()
        .expect("a second open is refused");
    assert!(matches!(refused, Error::Locked(_)), "{refused}");
    assert!(refused.to_string().contains("is in use"), "{refused}");
    let other = Rig::new();
    other.tier.add(1, &vector(1, 1)).unwrap();
    assert!(matches!(other.tier.checkpoint(&dir), Err(Error::Locked(_))));
    assert_eq!(files_of(&dir), before, "a refused call changes nothing");
    // the tier that failed to checkpoint holds no lock and can write elsewhere
    other.tier.checkpoint(dir.join("elsewhere")).unwrap();
    // close releases it
    r.tier.close();
    let t = TieredIndex::open_with(&dir, config(), SumOrder::Scalar).unwrap();
    assert!(matches!(
        TieredIndex::open_with(&dir, config(), SumOrder::Scalar),
        Err(Error::Locked(_))
    ));
    drop(t); // so does a drop
    TieredIndex::open_with(&dir, config(), SumOrder::Scalar).unwrap();
    // an open that fails releases the lock
    let bad = work("lock-bad");
    assert!(matches!(
        TieredIndex::open_with(&bad, config(), SumOrder::Scalar),
        Err(Error::NoManifest(_))
    ));
    fs::write(
        bad.join("manifest-00000000000000000001.tvm"),
        b"not a manifest",
    )
    .unwrap();
    assert!(matches!(
        TieredIndex::open_with(&bad, config(), SumOrder::Scalar),
        Err(Error::Corrupt { .. })
    ));
    assert!(
        tiervec::DirectoryLock::try_acquire(&bad).is_ok(),
        "the failed open released the lock"
    );
}

/// the child of the next test: it opens the directory and holds it until its standard input is closed
#[test]
#[ignore = "run by the tests that start a child process"]
fn child_holds() {
    use std::io::{Read, Write};
    let dir = PathBuf::from(std::env::var("TIERVEC_CHILD_DIR").unwrap());
    let _t = TieredIndex::open_with(&dir, config(), SumOrder::Scalar).unwrap();
    println!("HELD");
    io::stdout().flush().unwrap();
    let mut sink = Vec::new();
    io::stdin().read_to_end(&mut sink).unwrap();
}

/// starts `child_holds` and waits until it says that it holds the directory; closing its standard input ends it
fn holder(dir: &Path) -> std::process::Child {
    use std::io::BufRead;
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", "child_holds", "--ignored", "--nocapture"])
        .env("TIERVEC_CHILD_DIR", dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().unwrap();
    let mut lines = io::BufReader::new(child.stdout.as_mut().unwrap()).lines();
    while let Some(Ok(l)) = lines.next() {
        if l == "HELD" {
            return child;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    panic!("the child did not take the directory");
}

#[test]
fn a_second_process_is_refused_while_a_tier_holds_the_directory() {
    let dir = work("lock-process");
    first_generation(&dir).tier.close();
    let mut child = holder(&dir);
    let refused = TieredIndex::open_with(&dir, config(), SumOrder::Scalar)
        .err()
        .expect("the directory is held by another process");
    assert!(matches!(refused, Error::Locked(_)), "{refused}");
    assert!(refused.to_string().contains("is in use"), "{refused}");
    assert!(matches!(
        Rig::new().tier.checkpoint(&dir),
        Err(Error::Locked(_))
    ));
    drop(child.stdin.take()); // the child ends
    child.wait().unwrap();
    TieredIndex::open_with(&dir, config(), SumOrder::Scalar).expect("free after the holder ended");
}

#[test]
fn a_killed_holder_leaves_no_stale_lock() {
    let dir = work("lock-killed");
    first_generation(&dir).tier.close();
    let mut child = holder(&dir);
    assert!(matches!(
        TieredIndex::open_with(&dir, config(), SumOrder::Scalar),
        Err(Error::Locked(_))
    ));
    child.kill().unwrap();
    child.wait().unwrap();
    // Windows can release the lock a moment after the process has ended (docs/SEGMENT-FORMAT.md): try again for a few seconds
    let mut last = None;
    for _ in 0..50 {
        match TieredIndex::open_with(&dir, config(), SumOrder::Scalar) {
            Ok(_) => return,
            Err(e) => last = Some(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the lock of a killed process stayed: {last:?}");
}
