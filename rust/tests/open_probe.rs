//! The record source, the open with a record source and the rebuild from a snapshot, compared with Java (phase 6 of docs/RUST-PARITY.md, issue #418,
//! rows `host-record-source`, `open-record-source` and `rebuild-from`). `OpenProbe.java` runs scripted scenarios on the Java build and writes the
//! outcomes as lines; this test runs the same script on this crate and the lines must be equal. The script is the same in both files: change one and
//! the other changes with it. No scenario sleeps or counts anything that depends on timing: a write that "arrives during" a rebuild is made by the
//! calling thread from inside the snapshot, so its place in the order is fixed. CI sets `TIERVEC_OPEN_PROBE` to the file of the JVM.

#![cfg(not(any(loom, shuttle)))]

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tiervec::{
    Batch, BuildKind, Config, Error, Health, HostEnv, IdVector, Metric, Permit, RecordSource,
    Scratch, SearchParams, Snapshot, SumOrder, Task, TieredIndex, VectorStorage,
};

const DIM: usize = 12;
const NONE: i64 = i64::MIN;

fn vec_of(id: i64, salt: i64, dim: usize) -> Vec<f32> {
    (0..dim)
        .map(|d| ((id * 31 + salt * 1009 + d as i64 * 7) % 97) as f32 / 97.0)
        .collect()
}

fn vec(id: i64, salt: i64) -> Vec<f32> {
    vec_of(id, salt, DIM)
}

fn rec(id: i64, salt: i64) -> IdVector {
    IdVector {
        id,
        v: vec(id, salt),
    }
}

fn config() -> Config {
    let mut c = Config::defaults();
    c.tail_limit = 1_000_000;
    c.tail_age_ms = 0;
    c.small_limit = 10;
    c.max_segments = 8;
    c.merge_fan = 4;
    c.dead_fraction = 0.3;
    c.merge_rate_per_sec = 0;
    c.hard_tail_factor = 4;
    c.graph.m = 8;
    c.graph.ef_construction = 64;
    c.build_threads = 1;
    c
}

type Records = BTreeMap<i64, Vec<f32>>;

/// a host with its records, an epoch, and a log of what the library asked
struct Host {
    epoch: i64,
    dim: usize,
    records: Mutex<Records>,
    /// the recovered maximum when it is not the highest id; `NONE` for none
    pinned: Mutex<Option<i64>>,
    asked: Mutex<Vec<i64>>,
    above: Mutex<Vec<i64>>,
    all_live: Mutex<u32>,
    recovered_calls: Mutex<u32>,
}

impl Host {
    fn new(epoch: i64) -> Host {
        Host::with_dim(epoch, DIM)
    }

    fn with_dim(epoch: i64, dim: usize) -> Host {
        Host {
            epoch,
            dim,
            records: Mutex::new(Records::new()),
            pinned: Mutex::new(None),
            asked: Mutex::new(Vec::new()),
            above: Mutex::new(Vec::new()),
            all_live: Mutex::new(0),
            recovered_calls: Mutex::new(0),
        }
    }

    fn put(&self, from: i64, to: i64, salt: i64) -> &Host {
        let mut r = self.records.lock().unwrap();
        for id in from..=to {
            r.insert(id, vec_of(id, salt, self.dim));
        }
        self
    }

    /// vectors that no two ids share (the others repeat after 97 ids), so that a swap of two payloads is seen
    fn put_distinct(&self, from: i64, to: i64) -> &Host {
        let mut r = self.records.lock().unwrap();
        for id in from..=to {
            r.insert(
                id,
                (0..self.dim).map(|d| id as f32 * 13.0 + d as f32).collect(),
            );
        }
        self
    }

    fn del(&self, from: i64, to: i64) -> &Host {
        let mut r = self.records.lock().unwrap();
        for id in from..=to {
            r.remove(&id);
        }
        self
    }

    fn pin(&self, max: Option<i64>) {
        *self.pinned.lock().unwrap() = max;
    }

    fn snapshot(&self) -> Records {
        self.records.lock().unwrap().clone()
    }

    fn forget(&self) {
        self.asked.lock().unwrap().clear();
        self.above.lock().unwrap().clear();
        *self.all_live.lock().unwrap() = 0;
        *self.recovered_calls.lock().unwrap() = 0;
    }
}

impl RecordSource for Host {
    fn epoch(&self) -> i64 {
        self.epoch
    }

    fn recovered_max(&self) -> Option<i64> {
        *self.recovered_calls.lock().unwrap() += 1;
        let pinned = *self.pinned.lock().unwrap();
        match pinned {
            Some(NONE) => None,
            Some(p) => Some(p),
            None => self.records.lock().unwrap().keys().next_back().copied(),
        }
    }

    fn is_live(&self, id: i64) -> bool {
        self.asked.lock().unwrap().push(id);
        self.records.lock().unwrap().contains_key(&id)
    }

    fn live_above(&self, id: i64) -> Box<dyn Iterator<Item = IdVector> + '_> {
        self.above.lock().unwrap().push(id);
        let out: Vec<IdVector> = self
            .records
            .lock()
            .unwrap()
            .range(id.saturating_add(1)..)
            .map(|(id, v)| IdVector {
                id: *id,
                v: v.clone(),
            })
            .collect();
        Box::new(out.into_iter())
    }

    fn all_live(&self) -> Box<dyn Iterator<Item = IdVector> + '_> {
        *self.all_live.lock().unwrap() += 1;
        let out: Vec<IdVector> = self
            .records
            .lock()
            .unwrap()
            .iter()
            .map(|(id, v)| IdVector {
                id: *id,
                v: v.clone(),
            })
            .collect();
        Box::new(out.into_iter())
    }
}

/// a host environment that grants every build, or none
struct Env {
    refuse: Mutex<bool>,
}

impl HostEnv for Env {
    fn spawn(&self, task: Task) {
        task();
    }
    fn try_spawn(&self, task: Task) -> Result<(), Task> {
        task();
        Ok(())
    }
    fn acquire_build(&self, _kind: BuildKind, _bytes: u64) -> Option<Permit> {
        if *self.refuse.lock().unwrap() {
            None
        } else {
            Some(Permit::with_release(|| {}))
        }
    }
    fn schedule(&self, _task: Task, _delay: Duration) -> bool {
        false
    }
}

struct Out(Vec<(String, String)>);

impl Out {
    fn obs(&mut self, key: &str, value: impl ToString) {
        self.0.push((key.to_string(), value.to_string()));
    }
}

fn list(l: &[i64]) -> String {
    l.iter()
        .map(|x| {
            if *x == NONE {
                "none".to_string()
            } else {
                x.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn kind(e: &Error) -> &'static str {
    match e {
        Error::NoManifest(_) => "nomanifest",
        Error::Mismatch(_) => "mismatch",
        Error::Corrupt { .. } => "corrupt",
        Error::Unsupported(_) => "unsupported",
        Error::BuildRefused { .. } => "refused",
        Error::Locked(_) => "locked",
        Error::Closed => "closed",
        Error::Argument(_) => "argument",
        Error::Io { .. } => "io",
        _ => "other",
    }
}

/// what the tier is, and what it holds against the records that it should hold ('=' the same vector, '!' a vector that is not in the records, '.' not
/// held)
fn tier(o: &mut Out, key: &str, t: &TieredIndex, expected: Option<&Records>, max_id: i64) {
    o.obs(
        &format!("{key}.epoch"),
        t.epoch().map_or("none".to_string(), |e| e.to_string()),
    );
    o.obs(&format!("{key}.live"), t.len());
    o.obs(&format!("{key}.segments"), t.segment_count());
    o.obs(&format!("{key}.tail"), t.pending_tail());
    o.obs(
        &format!("{key}.cause"),
        t.open_fallback_cause().map_or("none", kind),
    );
    if let Some(expected) = expected {
        let mut s = String::new();
        let mut scratch = Scratch::new();
        for id in 1..=max_id {
            let q = expected.get(&id).cloned().unwrap_or_else(|| vec(id, 0));
            let only = move |x: i64| x == id;
            let params = SearchParams::new(1, 200).filter(&only);
            let hits = t.search(&q, &params, &mut scratch).unwrap();
            s.push(match hits.first() {
                None => '.',
                Some(h) if expected.contains_key(&id) && h.score.abs() < 1e-6 => '=',
                Some(_) => '!',
            });
        }
        o.obs(&format!("{key}.ids"), s);
    }
}

fn calls(o: &mut Out, key: &str, h: &Host) {
    let mut sorted = h.asked.lock().unwrap().clone();
    sorted.sort_unstable();
    // the ids that is_live got, sorted, a repeated one repeated
    o.obs(
        &format!("{key}.asked"),
        format!("{}:{}", sorted.len(), list(&sorted)),
    );
    o.obs(&format!("{key}.above"), list(&h.above.lock().unwrap()));
    o.obs(&format!("{key}.allLive"), *h.all_live.lock().unwrap());
    o.obs(
        &format!("{key}.recoveredMax"),
        *h.recovered_calls.lock().unwrap(),
    );
    h.forget();
}

/// the directory as it was persisted, read without a record source: what the files hold, whatever the host holds now
fn raw(o: &mut Out, key: &str, d: &Path, expected: &Records, max_id: i64) {
    let t = TieredIndex::open(d, config()).unwrap();
    tier(o, key, &t, Some(expected), max_id);
    t.close();
}

fn up_to(m: &Records, max: i64) -> Records {
    m.range(..=max).map(|(k, v)| (*k, v.clone())).collect()
}

/// the vectors of some ids, each against its own: '=' the same, '!' another vector, '.' not held
fn spot(o: &mut Out, key: &str, t: &TieredIndex, expected: &Records, ids: &[i64]) {
    let mut s = String::new();
    let mut scratch = Scratch::new();
    for &id in ids {
        let only = move |x: i64| x == id;
        let params = SearchParams::new(1, 200).filter(&only);
        let hits = t.search(&expected[&id], &params, &mut scratch).unwrap();
        s.push_str(&id.to_string());
        s.push(match hits.first() {
            None => '.',
            Some(h) if h.score.abs() < 1e-6 => '=',
            Some(_) => '!',
        });
        s.push(',');
    }
    o.obs(&format!("{key}.spot"), s);
}

fn open(d: &Path, h: &Host) -> TieredIndex {
    TieredIndex::open_records(d, h.dim, Metric::L2, config(), h).unwrap()
}

/// an open that may fail: the tier, or none with the kind of the failure on the line
fn try_open(
    o: &mut Out,
    key: &str,
    d: &Path,
    h: &Host,
    dim: usize,
    metric: Metric,
    env: Option<Arc<dyn HostEnv>>,
) -> Option<TieredIndex> {
    let r = match env {
        Some(env) => TieredIndex::open_records_in(d, dim, metric, config(), h, env),
        None => TieredIndex::open_records(d, dim, metric, config(), h),
    };
    match r {
        Ok(t) => {
            o.obs(&format!("{key}.outcome"), "ok");
            Some(t)
        }
        Err(e) => {
            o.obs(&format!("{key}.outcome"), kind(&e));
            None
        }
    }
}

/// a directory with the host's records as a cold tier checkpoints them
fn persist(d: &Path, h: &Host) {
    let t = open(d, h);
    t.checkpoint(d).unwrap();
    t.close();
    h.forget();
}

fn count(d: &Path, prefix: &str) -> usize {
    std::fs::read_dir(d)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(prefix)
        })
        .count()
}

fn file(d: &Path, prefix: &str) -> PathBuf {
    let mut names: Vec<PathBuf> = std::fs::read_dir(d)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(prefix))
        .collect();
    names.sort();
    names.pop().unwrap()
}

fn dir(base: &Path, name: &str) -> PathBuf {
    base.join(name) // the base is a directory of this run only: nothing is there
}

fn opens(o: &mut Out, base: &Path) {
    let d = dir(base, "o");
    let h = Host::new(7);
    h.put(1, 30, 0);
    // a directory that is not there: a cold build from all_live, with the host's epoch
    let mut t = open(&d, &h);
    tier(o, "O1.cold", &t, Some(&h.snapshot()), 40);
    calls(o, "O1.cold", &h);
    t.checkpoint(&d).unwrap();
    t.close();
    // the same records: nothing dropped, nothing replayed
    t = open(&d, &h);
    tier(o, "O2.same", &t, Some(&h.snapshot()), 40);
    calls(o, "O2.same", &h);
    t.close();
    // records above the high-water id go to the tail; checkpoint writes them
    h.put(31, 35, 0);
    t = open(&d, &h);
    tier(o, "O3.replay", &t, Some(&h.snapshot()), 40);
    calls(o, "O3.replay", &h);
    t.checkpoint(&d).unwrap();
    t.close();
    // the host forgot id 33 and holds no longer 5 and 6: hidden or removed in memory, and not written
    h.del(33, 33).del(5, 6);
    t = open(&d, &h);
    tier(o, "O4.liveness", &t, Some(&h.snapshot()), 40);
    calls(o, "O4.liveness", &h);
    t.close();
    t = open(&d, &h);
    tier(o, "O4.again", &t, Some(&h.snapshot()), 40);
    calls(o, "O4.again", &h);
    t.checkpoint(&d).unwrap();
    t.close();
    // the host recovered to 32 only, and minted 33 and 34 again for other vectors: the tail rows above 32 are dropped for good
    h.del(34, 35).put(33, 34, 1);
    h.pin(Some(32));
    t = open(&d, &h);
    tier(o, "O5.dropTail", &t, Some(&h.snapshot()), 40);
    calls(o, "O5.dropTail", &h);
    t.close();
    raw(o, "O5.raw", &d, &up_to(&h.snapshot(), 32), 40); // the rows above 32 are gone from the files, not only from memory
    h.del(33, 34);
    t = open(&d, &h);
    tier(o, "O5.durable", &t, Some(&h.snapshot()), 40);
    calls(o, "O5.durable", &h);
    t.checkpoint(&d).unwrap();
    t.close();
    // recovered to 27: the segment holds rows above it, which are rebuilt away before the call returns
    h.del(28, 32).put(28, 29, 2);
    h.pin(Some(27));
    t = open(&d, &h);
    tier(o, "O6.dropSegment", &t, Some(&h.snapshot()), 40);
    calls(o, "O6.dropSegment", &h);
    t.close();
    raw(o, "O6.raw", &d, &up_to(&h.snapshot(), 27), 40);
    h.del(28, 29);
    t = open(&d, &h);
    tier(o, "O6.durable", &t, Some(&h.snapshot()), 40);
    calls(o, "O6.durable", &h);
    t.close();
    // the host holds no record and recovered none
    h.records.lock().unwrap().clear();
    h.pin(None);
    t = open(&d, &h);
    tier(o, "O7.none", &t, Some(&h.snapshot()), 40);
    calls(o, "O7.none", &h);
    t.checkpoint(&d).unwrap();
    t.close();
    // a persisted tier without rows: the high-water id is none
    h.put(1, 3, 0);
    t = open(&d, &h);
    tier(o, "O7.afterNone", &t, Some(&h.snapshot()), 40);
    calls(o, "O7.afterNone", &h);
    t.close();

    // a host at another epoch: cold, with the host's epoch
    let d = dir(base, "o-epoch");
    let mut h = Host::new(7);
    h.put(1, 30, 0);
    persist(&d, &h);
    h.epoch = 8;
    h.put(31, 33, 0);
    t = open(&d, &h);
    tier(o, "O8.epoch", &t, Some(&h.snapshot()), 40);
    calls(o, "O8.epoch", &h);
    t.checkpoint(&d).unwrap();
    t.close();
    t = open(&d, &h);
    tier(o, "O8.afterCheckpoint", &t, Some(&h.snapshot()), 40);
    calls(o, "O8.afterCheckpoint", &h);
    t.close();
    // a persisted state that never had an epoch
    let d = dir(base, "o-noepoch");
    t = TieredIndex::create(DIM, Metric::L2, config()).unwrap();
    for id in 1..=20 {
        t.add(id, &vec(id, 0)).unwrap();
    }
    t.checkpoint(&d).unwrap();
    t.close();
    h = Host::new(7);
    h.put(1, 20, 0);
    t = open(&d, &h);
    tier(o, "O9.noEpoch", &t, Some(&h.snapshot()), 25);
    calls(o, "O9.noEpoch", &h);
    t.close();
    // a dimension and a metric that are not the persisted ones
    let d = dir(base, "o-shape");
    h = Host::new(7);
    h.put(1, 30, 0);
    persist(&d, &h);
    let h13 = Host::with_dim(7, 13);
    h13.put(1, 15, 0);
    let t = try_open(o, "O10.dim", &d, &h13, 13, Metric::L2, None).unwrap();
    tier(o, "O10.dim", &t, None, 0);
    calls(o, "O10.dim", &h13);
    t.close();
    let t = try_open(o, "O10.metric", &d, &h, DIM, Metric::Cosine, None).unwrap();
    tier(o, "O10.metric", &t, None, 0);
    calls(o, "O10.metric", &h);
    t.close();
    // a manifest with a changed byte
    let d = dir(base, "o-damaged");
    h = Host::new(7);
    h.put(1, 30, 0);
    persist(&d, &h);
    let m = file(&d, "manifest-");
    let mut b = std::fs::read(&m).unwrap();
    let mid = b.len() / 2;
    b[mid] ^= 0x55;
    std::fs::write(&m, b).unwrap();
    let mut t = open(&d, &h);
    tier(o, "O11.damaged", &t, Some(&h.snapshot()), 40);
    calls(o, "O11.damaged", &h);
    t.checkpoint(&d).unwrap();
    t.close();
    t = open(&d, &h);
    tier(o, "O11.repaired", &t, Some(&h.snapshot()), 40);
    calls(o, "O11.repaired", &h);
    t.close();
    // the tail rows lost (the generation file cut short), and a segment file lost
    let d = dir(base, "o-lost");
    h = Host::new(7);
    h.put(1, 30, 0);
    persist(&d, &h);
    h.put(31, 36, 0);
    t = open(&d, &h);
    t.checkpoint(&d).unwrap();
    t.close();
    h.forget();
    // the tail rows are the end of the generation file: one byte cut off its end
    let generation = file(&d, "manifest-");
    let mut bytes = std::fs::read(&generation).unwrap();
    bytes.pop();
    std::fs::write(&generation, bytes).unwrap();
    t = open(&d, &h);
    tier(o, "O12.lostTail", &t, Some(&h.snapshot()), 40);
    calls(o, "O12.lostTail", &h);
    t.close();
    let d = dir(base, "o-lostseg");
    h = Host::new(7);
    h.put(1, 30, 0);
    persist(&d, &h);
    std::fs::remove_file(file(&d, "seg-")).unwrap();
    t = open(&d, &h);
    tier(o, "O12.lostSegment", &t, Some(&h.snapshot()), 40);
    calls(o, "O12.lostSegment", &h);
    t.close();
    // (the lock of the directory is not compared here: the tiers of one process share it in Java and exclude each other in this crate, row
    // directory-lock)
    // a hidden row above the recovered maximum counts too: it must not stay in a segment under an id that the host may mint again
    let d = dir(base, "o-hidden");
    h = Host::new(7);
    h.put(1, 28, 0);
    persist(&d, &h);
    h.del(28, 28);
    h.pin(Some(28)); // the recovered maximum would be 27 now: pinned at 28, the open that hides row 28 keeps it as a hidden row
    t = open(&d, &h);
    t.checkpoint(&d).unwrap();
    t.close();
    h.forget();
    h.pin(Some(27)); // the hidden row 28 is the only one above it
    t = open(&d, &h);
    tier(o, "O17.hiddenAbove", &t, Some(&h.snapshot()), 40);
    calls(o, "O17.hiddenAbove", &h);
    t.close();
    raw(o, "O17.raw", &d, &up_to(&h.snapshot(), 27), 40);
    t = open(&d, &h);
    tier(o, "O17.durable", &t, Some(&h.snapshot()), 40);
    calls(o, "O17.durable", &h);
    t.close();
    // mapped vectors: the cold tier writes its segments into the directory as a seal does, and no manifest before the first checkpoint
    let d = dir(base, "o-mapped");
    std::fs::create_dir_all(&d).unwrap();
    h = Host::new(7);
    h.put(1, 30, 0);
    let mut mapped = config();
    mapped.vector_storage = VectorStorage::Mapped;
    t = TieredIndex::open_records(&d, DIM, Metric::L2, mapped.clone(), &h).unwrap();
    tier(o, "O18.cold", &t, Some(&h.snapshot()), 40);
    calls(o, "O18.cold", &h);
    o.obs("O18.cold.segFiles", count(&d, "seg-"));
    o.obs("O18.cold.manifests", count(&d, "manifest-"));
    t.checkpoint(&d).unwrap();
    o.obs("O18.checkpoint.segFiles", count(&d, "seg-"));
    o.obs("O18.checkpoint.manifests", count(&d, "manifest-"));
    t.close();
    h.put(31, 33, 0);
    t = TieredIndex::open_records(&d, DIM, Metric::L2, mapped, &h).unwrap();
    tier(o, "O18.reopen", &t, Some(&h.snapshot()), 40);
    calls(o, "O18.reopen", &h);
    t.close();
    // a host that refuses the build: a cold build, and a rebuild after a drop
    let d = dir(base, "o-refused");
    h = Host::new(7);
    h.put(1, 30, 0);
    let env = Arc::new(Env {
        refuse: Mutex::new(true),
    });
    let e = || -> Option<Arc<dyn HostEnv>> { Some(env.clone()) };
    let t = try_open(o, "O14.cold", &d, &h, DIM, Metric::L2, e());
    o.obs("O14.coldIsNull", t.is_none());
    *env.refuse.lock().unwrap() = false;
    let t = TieredIndex::open_records_in(&d, DIM, Metric::L2, config(), &h, env.clone()).unwrap();
    t.checkpoint(&d).unwrap();
    t.close();
    *env.refuse.lock().unwrap() = true;
    h.del(25, 30);
    let t = try_open(o, "O14.drop", &d, &h, DIM, Metric::L2, e());
    o.obs("O14.dropIsNull", t.is_none());
    *env.refuse.lock().unwrap() = false;
    let mut t = try_open(o, "O14.afterRefusal", &d, &h, DIM, Metric::L2, e()).unwrap();
    tier(o, "O14.afterRefusal", &t, Some(&h.snapshot()), 40);
    t.close();
    // no epoch
    h = Host::new(NONE);
    h.put(1, 3, 0);
    let none = try_open(
        o,
        "O15.noEpoch",
        &dir(base, "o-none"),
        &h,
        DIM,
        Metric::L2,
        None,
    );
    o.obs("O15.isNull", none.is_none());
    // a replay of more than one batch of 1024
    let d = dir(base, "o-batches");
    h = Host::new(7);
    h.put_distinct(1, 30);
    persist(&d, &h);
    h.put_distinct(31, 2600);
    // the replay goes in batches of 1024 above id 30: 31 to 1054, 1055 to 2078, 2079 to 2600
    let spots = [1, 30, 31, 1054, 1055, 2078, 2079, 2600];
    t = open(&d, &h);
    tier(o, "O16.batches", &t, None, 0);
    spot(o, "O16.batches", &t, &h.snapshot(), &spots);
    calls(o, "O16.batches", &h);
    t.checkpoint(&d).unwrap();
    t.close();
    t = open(&d, &h);
    tier(o, "O16.again", &t, None, 0);
    spot(o, "O16.again", &t, &h.snapshot(), &spots);
    calls(o, "O16.again", &h);
    t.close();
}

/// the records of a snapshot, and a write that arrives when the first one is asked for
struct WhileReading<'a> {
    records: std::vec::IntoIter<IdVector>,
    during: Option<Box<dyn FnOnce() + 'a>>,
}

impl Iterator for WhileReading<'_> {
    type Item = IdVector;

    fn next(&mut self) -> Option<IdVector> {
        if let Some(f) = self.during.take() {
            f();
        }
        self.records.next()
    }
}

fn while_reading<'a>(records: Vec<IdVector>, during: impl FnOnce() + 'a) -> WhileReading<'a> {
    WhileReading {
        records: records.into_iter(),
        during: Some(Box::new(during)),
    }
}

fn recs(from: i64, to: i64, salt: i64) -> Vec<IdVector> {
    (from..=to).map(|id| rec(id, salt)).collect()
}

fn map(l: &[IdVector]) -> Records {
    l.iter().map(|iv| (iv.id, iv.v.clone())).collect()
}

fn batch(adds: Vec<IdVector>, deletes: &[i64]) -> Batch {
    Batch::new(adds, deletes.to_vec())
}

fn run(o: &mut Out, key: &str, r: Result<(), Error>) {
    o.obs(
        &format!("{key}.outcome"),
        match r {
            Ok(()) => "ok",
            Err(e) => kind(&e),
        },
    );
}

fn filled() -> TieredIndex {
    let t = TieredIndex::create_with(DIM, Metric::L2, config(), SumOrder::jvm_default()).unwrap();
    for id in 1..=20 {
        t.add(id, &vec(id, 0)).unwrap();
    }
    t
}

fn rebuilds(o: &mut Out, base: &Path) {
    let t = filled();
    // the one-argument form: a later duplicate replaces an earlier one; the epoch that the tier had stays
    t.rebuild_from_at(recs(1, 20, 0), 3, 20).unwrap();
    tier(o, "R1.epochSet", &t, None, 0);
    let mut input = recs(1, 40, 0);
    input.push(rec(3, 5));
    t.rebuild_from(input.clone()).unwrap();
    tier(o, "R1.plain", &t, Some(&map(&input)), 50);
    // fewer rows than the small limit: the exact tail
    let input = recs(1, 5, 0);
    t.rebuild_from(input.clone()).unwrap();
    tier(o, "R1.small", &t, Some(&map(&input)), 50);
    t.rebuild_from(Vec::new()).unwrap();
    tier(o, "R1.empty", &t, Some(&Records::new()), 50);
    // an epoch and a position
    let input = recs(1, 40, 0);
    t.rebuild_from_at(input.clone(), 9, 40).unwrap();
    tier(o, "R2.epoch", &t, Some(&map(&input)), 50);
    run(o, "R2.noEpoch", t.rebuild_from_at(input.clone(), NONE, 40));
    tier(o, "R2.afterRefusal", &t, Some(&map(&input)), 50);
    t.close();

    // writes that arrive while the rebuild runs, with a position: an add at or below it is the snapshot's own
    let t = filled();
    let snap = recs(1, 40, 0);
    let expect = RefCell::new(map(&snap));
    let sees = Cell::new(false);
    let r = t.rebuild_from_snapshot(
        || {
            // a write after the recording started and before the snapshot: the snapshot does not cover it
            t.apply(&batch(vec![rec(41, 0), rec(42, 0)], &[])).unwrap();
            expect.borrow_mut().insert(41, vec(41, 0));
            expect.borrow_mut().insert(42, vec(42, 0));
            Snapshot::new(
                40,
                while_reading(snap.clone(), || {
                    t.apply(&batch(vec![rec(43, 0), rec(44, 0)], &[7, 41]))
                        .unwrap();
                    {
                        let mut e = expect.borrow_mut();
                        e.insert(43, vec(43, 0));
                        e.insert(44, vec(44, 0));
                        e.remove(&7);
                        e.remove(&41);
                    }
                    // the old state serves reads while the build runs
                    let mut scratch = Scratch::new();
                    let hits = t
                        .search(&vec(43, 0), &SearchParams::new(1, 200), &mut scratch)
                        .unwrap();
                    sees.set(hits.len() == 1 && hits[0].id == 43);
                    // a batch that the host committed before its snapshot reaches the tier late: its ids are at or below the position
                    t.apply(&batch(vec![rec(38, 3), rec(45, 0)], &[43]))
                        .unwrap();
                    {
                        let mut e = expect.borrow_mut();
                        e.insert(45, vec(45, 0));
                        e.remove(&43);
                    }
                    // an update of a snapshot id with the old position (kept: a change of a held id, the add is skipped), and a replace above it
                    t.apply(&batch(vec![rec(44, 4)], &[40])).unwrap();
                    let mut e = expect.borrow_mut();
                    e.insert(44, vec(44, 4));
                    e.remove(&40);
                }),
            )
        },
        9,
    );
    r.unwrap();
    o.obs("R3.during.seesNewAdd", sees.get());
    tier(o, "R3.writes", &t, Some(&expect.borrow()), 50);
    // after the rebuild a write goes to the new state directly
    t.add(60, &vec(60, 0)).unwrap();
    t.delete(1).unwrap();
    expect.borrow_mut().insert(60, vec(60, 0));
    expect.borrow_mut().remove(&1);
    tier(o, "R3.after", &t, Some(&expect.borrow()), 62);
    t.close();

    // a snapshot without a position: every recorded add is applied, whatever its id
    let t = TieredIndex::create_with(DIM, Metric::L2, config(), SumOrder::jvm_default()).unwrap();
    let snap2 = recs(1, 30, 0);
    let expect2 = RefCell::new(map(&snap2));
    t.rebuild_from_snapshot(
        || {
            Snapshot::new(
                NONE,
                while_reading(snap2.clone(), || {
                    t.apply(&batch(vec![rec(3, 6), rec(31, 0)], &[9])).unwrap();
                    let mut e = expect2.borrow_mut();
                    e.insert(3, vec(3, 6));
                    e.insert(31, vec(31, 0));
                    e.remove(&9);
                    // arrival order: a delete, then an add of the same id, and the other way round; and the single-row writes
                    t.apply(&batch(vec![], &[5])).unwrap();
                    t.apply(&batch(vec![rec(5, 7)], &[])).unwrap();
                    e.insert(5, vec(5, 7));
                    t.add(70, &vec(70, 0)).unwrap();
                    t.delete(8).unwrap();
                    t.add(71, &vec(71, 0)).unwrap();
                    t.delete(71).unwrap();
                    e.insert(70, vec(70, 0));
                    e.remove(&8);
                }),
            )
        },
        4,
    )
    .unwrap();
    tier(o, "R4.noPosition", &t, Some(&expect2.borrow()), 72);
    t.close();

    // a failure: a record of another dimension. Nothing changes, the recording ends, a write goes to the held state
    let t = filled();
    let mut before = map(&recs(1, 20, 0));
    let mut bad = recs(1, 25, 0);
    bad.push(IdVector {
        id: 26,
        v: vec![0.0; DIM + 1],
    });
    let r = t.rebuild_from_snapshot(
        || {
            Snapshot::new(
                25,
                while_reading(bad, || {
                    t.apply(&batch(vec![rec(30, 0)], &[2])).unwrap();
                }),
            )
        },
        11,
    );
    run(o, "R5.failure", r);
    before.insert(30, vec(30, 0));
    before.remove(&2);
    tier(o, "R5.after", &t, Some(&before), 40);
    t.add(31, &vec(31, 0)).unwrap();
    before.insert(31, vec(31, 0));
    tier(o, "R5.write", &t, Some(&before), 40);
    t.rebuild_from_at(recs(1, 12, 0), 12, 12).unwrap();
    tier(o, "R5.next", &t, Some(&map(&recs(1, 12, 0))), 40);
    t.close();

    // the epoch of a rebuild is what a checkpoint keeps: the same epoch opens from files, another one is cold
    let d = dir(base, "r-epoch");
    let t = TieredIndex::create_with(DIM, Metric::L2, config(), SumOrder::jvm_default()).unwrap();
    t.rebuild_from_at(recs(1, 30, 0), 9, 30).unwrap();
    t.checkpoint(&d).unwrap();
    t.close();
    let h9 = Host::new(9);
    h9.put(1, 30, 0);
    let t = open(&d, &h9);
    tier(o, "R7.same", &t, Some(&h9.snapshot()), 40);
    calls(o, "R7.same", &h9);
    t.close();
    let h10 = Host::new(10);
    h10.put(1, 30, 0);
    let t = open(&d, &h10);
    tier(o, "R7.other", &t, Some(&h10.snapshot()), 40);
    calls(o, "R7.other", &h10);
    t.close();
    // a refused permit: nothing changes, and the recording ends
    let env = Arc::new(Env {
        refuse: Mutex::new(false),
    });
    let t = TieredIndex::create_in(DIM, Metric::L2, config(), env.clone()).unwrap();
    for id in 1..=20 {
        t.add(id, &vec(id, 0)).unwrap();
    }
    *env.refuse.lock().unwrap() = true;
    run(o, "R8.rebuild", t.rebuild_from(recs(1, 40, 0)));
    let r = t.rebuild_from_snapshot(
        || {
            Snapshot::new(
                40,
                while_reading(recs(1, 40, 0), || t.add(50, &vec(50, 0)).unwrap()),
            )
        },
        5,
    );
    run(o, "R8.snapshot", r);
    let mut kept = map(&recs(1, 20, 0));
    kept.insert(50, vec(50, 0));
    tier(o, "R8.after", &t, Some(&kept), 60);
    *env.refuse.lock().unwrap() = false;
    t.rebuild_from_at(recs(1, 40, 0), 5, 40).unwrap();
    tier(o, "R8.next", &t, Some(&map(&recs(1, 40, 0))), 60);
    t.close();

    // close during the rebuild
    let t = filled();
    let snap3 = recs(1, 30, 0);
    let r = t.rebuild_from_snapshot(
        || Snapshot::new(30, while_reading(snap3.clone(), || t.close())),
        13,
    );
    run(o, "R6.close", r);
    run(o, "R6.add", t.add(99, &vec(99, 0)));
    run(o, "R6.rebuild", t.rebuild_from(snap3.clone()));
    run(o, "R6.rebuildEpoch", t.rebuild_from_at(snap3, 14, 30));
    o.obs(
        "R6.epoch",
        t.epoch().map_or("none".to_string(), |e| e.to_string()),
    );
    o.obs(
        "R6.health",
        match t.health() {
            Health::Ok => "OK",
            Health::Degraded => "DEGRADED",
            Health::Failed => "FAILED",
        },
    );
}

fn script() -> Vec<(String, String)> {
    let base =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("open-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base); // a leftover of an earlier process of this id, in the target directory of this build
    std::fs::create_dir_all(&base).unwrap();
    let mut o = Out(Vec::new());
    opens(&mut o, &base);
    rebuilds(&mut o, &base);
    let _ = std::fs::remove_dir_all(&base);
    o.0
}

#[test]
#[cfg_attr(miri, ignore = "writes files and builds graphs")]
fn java_open_and_rebuild_are_equal() {
    let rust = script();
    let Ok(path) = std::env::var("TIERVEC_OPEN_PROBE") else {
        return;
    };
    let java: Vec<(String, String)> = std::fs::read_to_string(&path)
        .expect("the probe file of the JVM")
        .lines()
        .map(|l| {
            let (k, v) = l.split_once('\t').unwrap_or((l, ""));
            (k.to_string(), v.to_string())
        })
        .collect();
    let mut wrong = Vec::new();
    for (i, ((jk, jv), (rk, rv))) in java.iter().zip(&rust).enumerate() {
        if jk != rk {
            wrong.push(format!("line {i}: java {jk}, rust {rk}"));
            break;
        }
        if jv != rv {
            wrong.push(format!("{jk}: java {jv}, rust {rv}"));
        }
    }
    if java.len() != rust.len() {
        wrong.push(format!(
            "java has {} lines, rust {}",
            java.len(),
            rust.len()
        ));
    }
    assert!(
        wrong.is_empty(),
        "{} lines differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
