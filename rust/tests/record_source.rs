//! The host contract, second part (phase 6 of docs/RUST-PARITY.md, issue #418): `RecordSource`, `open_records` (reconcile or rebuild by the epoch
//! and the highest recovered id, then replay) and `rebuild_from`. The cases are those of `EpochReplayTest` of the Java build
//! (docs/ID-EPOCH-AND-REPLAY.md), against a host that keeps its records, a log of which a prefix is durable, and mints ids that increase.

#![cfg(not(any(loom, shuttle)))]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tiervec::{
    BuildKind, Capability, Config, Error, HostEnv, IdVector, Metric, Permit, RecordSource, Scratch,
    SearchParams, Snapshot, StdFs, Step, SumOrder, Task, TieredIndex, VectorStorage, capabilities,
};

const DIM: usize = 12;
const EPOCH: i64 = 7;
const METRIC: Metric = Metric::L2;

fn vector(serial: u64) -> Vec<f32> {
    fn mix(z: u64) -> u64 {
        let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    let mut state = (7u64 << 32).wrapping_add(serial);
    (0..DIM)
        .map(|_| {
            state = mix(state);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

/// no automatic seal, and a graph from 10 vectors on, so that a rebuild of a few dozen records makes a segment
fn config() -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 64;
    c.build_threads = 1;
    c.small_limit = 10;
    c.tail_limit = 1_000_000;
    c
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("tiervec-recsrc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// one committed transaction: the adds, then the deletes
#[derive(Clone)]
struct Txn {
    adds: Vec<IdVector>,
    deletes: Vec<i64>,
}

impl Txn {
    fn batch(&self) -> tiervec::Batch {
        tiervec::Batch::new(self.adds.clone(), self.deletes.clone())
    }
}

#[derive(Default)]
struct State {
    epoch: i64,
    log: Vec<Txn>,
    /// the transactions of the log that survive a crash
    durable: usize,
    next_id: i64,
    /// never rewound: an id that is minted again gets another vector
    serial: u64,
    records: BTreeMap<i64, Vec<f32>>,
    /// after a crash the recovered maximum is the one found at recovery, whatever the host mints before it opens the index
    pinned: Option<Option<i64>>,
}

/// A host for these tests. It holds the records (the source of truth), numbers its transactions, mints ids that increase, keeps a log of which a
/// prefix is durable, and can lose the rest in a simulated crash: it then mints the lost ids again, for other vectors.
struct FakeHost {
    s: Mutex<State>,
}

impl FakeHost {
    fn new(epoch: i64) -> FakeHost {
        FakeHost {
            s: Mutex::new(State {
                epoch,
                next_id: 1,
                ..State::default()
            }),
        }
    }

    /// commits a transaction: `adds` new records with new ids and vectors, and the deletion of the listed ids that are live
    fn commit(&self, adds: usize, deletes: &[i64]) -> Txn {
        let mut s = self.s.lock().unwrap();
        let mut a = Vec::new();
        for _ in 0..adds {
            let id = s.next_id;
            s.next_id += 1;
            let v = vector(s.serial);
            s.serial += 1;
            a.push(IdVector { id, v });
        }
        let mut d = Vec::new();
        for &id in deletes {
            if s.records.contains_key(&id) && !d.contains(&id) {
                d.push(id);
            }
        }
        let t = Txn {
            adds: a,
            deletes: d,
        };
        s.log.push(t.clone());
        for iv in &t.adds {
            s.records.insert(iv.id, iv.v.clone());
        }
        for id in &t.deletes {
            s.records.remove(id);
        }
        t
    }

    fn txn(&self, i: usize) -> Txn {
        self.s.lock().unwrap().log[i].clone()
    }

    /// every transaction so far survives a crash
    fn flush(&self) {
        let mut s = self.s.lock().unwrap();
        s.durable = s.log.len();
    }

    /// the host forgets every transaction after the durable prefix and mints the ids above its recovered maximum again; the recovered maximum is
    /// the highest id of what it kept, and stays that value until `restart`
    fn crash(&self) {
        let mut s = self.s.lock().unwrap();
        let keep = s.durable;
        s.log.truncate(keep);
        s.records.clear();
        let mut max = None;
        for t in s.log.clone() {
            for iv in &t.adds {
                s.records.insert(iv.id, iv.v.clone());
                max = max.max(Some(iv.id));
            }
            for id in &t.deletes {
                s.records.remove(id);
            }
        }
        s.next_id = max.unwrap_or(0) + 1;
        s.pinned = Some(max);
    }

    /// a restart that loses nothing: the recovered maximum is the highest id that the host holds
    fn restart(&self) {
        self.s.lock().unwrap().pinned = None;
    }

    /// the host reissues the ids of its records in rank order under a new epoch (a compaction)
    fn renumber(&self, epoch: i64) {
        let mut s = self.s.lock().unwrap();
        let old: Vec<Vec<f32>> = s.records.values().cloned().collect();
        s.records = old
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i as i64 + 1, v))
            .collect();
        s.next_id = s.records.len() as i64 + 1;
        s.epoch = epoch;
        s.log.clear();
        s.durable = 0;
        s.pinned = None;
    }

    fn live(&self) -> BTreeMap<i64, Vec<f32>> {
        self.s.lock().unwrap().records.clone()
    }

    /// the highest id minted so far and every live record: what a host hands to a rebuild
    fn snapshot(&self) -> Snapshot<'static> {
        let s = self.s.lock().unwrap();
        let recs: Vec<IdVector> = s
            .records
            .iter()
            .map(|(&id, v)| IdVector { id, v: v.clone() })
            .collect();
        Snapshot::new(s.next_id - 1, recs)
    }
}

impl RecordSource for FakeHost {
    fn epoch(&self) -> i64 {
        self.s.lock().unwrap().epoch
    }

    fn recovered_max(&self) -> Option<i64> {
        let s = self.s.lock().unwrap();
        s.pinned
            .unwrap_or_else(|| s.records.keys().next_back().copied())
    }

    fn is_live(&self, id: i64) -> bool {
        self.s.lock().unwrap().records.contains_key(&id)
    }

    fn live_above(&self, id: i64) -> Box<dyn Iterator<Item = IdVector> + '_> {
        let recs: Vec<IdVector> = self
            .s
            .lock()
            .unwrap()
            .records
            .range(id.saturating_add(1)..)
            .map(|(&id, v)| IdVector { id, v: v.clone() })
            .collect();
        Box::new(recs.into_iter())
    }

    fn all_live(&self) -> Box<dyn Iterator<Item = IdVector> + '_> {
        self.live_above(i64::MIN)
    }
}

/// the tier holds exactly the host's live records, each with the host's vector
fn assert_matches(t: &TieredIndex, h: &FakeHost, what: &str) {
    let live = h.live();
    assert_eq!(t.len(), live.len(), "{what}: the number of live ids");
    let mut scratch = Scratch::new();
    let params = SearchParams::new(1, 200);
    for (id, v) in &live {
        let hits = t.search(v, &params, &mut scratch).unwrap();
        assert_eq!(hits.first().map(|x| x.id), Some(*id), "{what}: id {id}");
        assert_eq!(
            hits[0].score, 0.0,
            "{what}: id {id} is not the host's vector"
        );
    }
}

fn open(h: &FakeHost, dir: &std::path::Path) -> TieredIndex {
    TieredIndex::open_records_with(dir, DIM, METRIC, config(), SumOrder::Scalar, h).unwrap()
}

fn create() -> TieredIndex {
    TieredIndex::create_with(DIM, METRIC, config(), SumOrder::Scalar).unwrap()
}

/// a cold open on an empty directory, then seal and checkpoint
fn persisted(h: &FakeHost, dir: &std::path::Path) -> TieredIndex {
    let t = open(h, dir);
    assert!(
        t.open_fallback_cause().is_some(),
        "an empty directory gives a cold index"
    );
    t.seal_now().unwrap();
    t.checkpoint(dir).unwrap();
    t
}

/// an iterator that runs `during` when it is first asked for a record, that is while the rebuild reads its snapshot
fn while_reading<'a>(
    records: Box<dyn Iterator<Item = IdVector> + 'a>,
    during: impl FnOnce() + 'a,
) -> Box<dyn Iterator<Item = IdVector> + 'a> {
    let mut during = Some(during);
    let mut records = records;
    Box::new(std::iter::from_fn(move || {
        if let Some(f) = during.take() {
            f();
        }
        records.next()
    }))
}

#[test]
fn the_tier_has_every_capability_of_the_contract() {
    assert!(capabilities().contains(&Capability::SnapshotRebuild));
    assert_eq!(capabilities().len(), 9);
}

#[test]
fn rebuild_from_takes_the_epoch_and_the_snapshot_position() {
    let h = FakeHost::new(EPOCH);
    h.commit(40, &[]);
    let t = create();
    assert_eq!(t.epoch(), None);
    let s = h.snapshot();
    t.rebuild_from_at(s.records, EPOCH, s.position).unwrap();
    assert_eq!(t.epoch(), Some(EPOCH));
    assert_matches(&t, &h, "after the rebuild");
    assert_eq!(t.segment_count(), 1);
    let again = h.snapshot();
    assert!(matches!(
        t.rebuild_from_at(again.records, i64::MIN, again.position),
        Err(Error::Argument(_))
    ));
    assert_eq!(
        t.epoch(),
        Some(EPOCH),
        "the value for no epoch changed nothing"
    );
}

#[test]
fn rebuild_from_without_an_epoch_replaces_the_state_and_keeps_the_epoch() {
    let h = FakeHost::new(EPOCH);
    h.commit(30, &[]);
    let t = create();
    for iv in h.all_live() {
        t.add(iv.id, &iv.v).unwrap();
    }
    t.add(999, &vector(5000)).unwrap(); // a row that the host does not hold
    let mut records: Vec<IdVector> = h.all_live().collect();
    records.push(IdVector {
        id: 3,
        v: vector(77),
    }); // a later duplicate id replaces an earlier one
    t.rebuild_from(records).unwrap();
    assert_eq!(t.epoch(), None);
    assert_eq!(t.len(), 30);
    let mut scratch = Scratch::new();
    let hits = t
        .search(&vector(77), &SearchParams::new(1, 200), &mut scratch)
        .unwrap();
    assert_eq!(hits[0].id, 3);
    let hits = t
        .search(&vector(5000), &SearchParams::new(1, 200), &mut scratch)
        .unwrap();
    assert_ne!(hits[0].id, 999);
}

#[test]
fn writes_that_arrive_during_the_build_are_kept_and_applied_after_the_swap() {
    let h = Arc::new(FakeHost::new(EPOCH));
    h.commit(300, &[]);
    h.commit(20, &[]); // ids 301 to 320
    let t = Arc::new(create());
    let arrived: Arc<Mutex<Vec<Txn>>> = Arc::default();
    let during = {
        let (h, t, arrived) = (Arc::clone(&h), Arc::clone(&t), Arc::clone(&arrived));
        move || {
            // 5 adds above the snapshot position, and the deletion of ids 7 and 8, which the snapshot holds. They come from another thread, which
            // must get through: a rebuild that holds the write lock for the build would keep it waiting
            let first = {
                let (h, t) = (Arc::clone(&h), Arc::clone(&t));
                std::thread::spawn(move || {
                    let x = h.commit(5, &[7, 8]);
                    t.apply(&x.batch()).unwrap();
                    x
                })
                .join()
                .unwrap()
            };
            // an update: 2 adds, and the deletion of an id that the first batch added and of id 9, which the snapshot holds
            let second = h.commit(2, &[first.adds[0].id, 9]);
            t.apply(&second.batch()).unwrap();
            // a batch that the host committed before its snapshot reaches the tier late: its ids are at or below the snapshot position
            t.apply(&h.txn(0).batch()).unwrap();
            // the old state serves reads while the build runs: the write is visible now
            let mut scratch = Scratch::new();
            let probe = &first.adds[1];
            let hits = t
                .search(&probe.v, &SearchParams::new(1, 200), &mut scratch)
                .unwrap();
            assert_eq!(
                hits[0].id, probe.id,
                "a write that arrives during the build is visible at once"
            );
            arrived.lock().unwrap().extend([first, second]);
        }
    };
    let h2 = Arc::clone(&h);
    t.rebuild_from_snapshot(
        move || {
            let s = h2.snapshot();
            Snapshot {
                position: s.position,
                records: while_reading(s.records, during),
            }
        },
        EPOCH,
    )
    .unwrap();

    assert_eq!(t.epoch(), Some(EPOCH));
    assert_matches(&t, &h, "after the swap");
    assert_eq!(t.segment_count(), 1, "the snapshot became one segment");
    let above = h.live().keys().filter(|&&id| id > 320).count();
    assert_eq!(
        t.pending_tail(),
        above,
        "the adds above the snapshot position are in the tail, once"
    );
    assert_eq!(arrived.lock().unwrap().len(), 2);
}

#[test]
fn a_write_that_arrives_on_the_building_thread_is_not_lost() {
    let h = Arc::new(FakeHost::new(EPOCH));
    h.commit(100, &[]);
    let t = Arc::new(create());
    let (h2, t2) = (Arc::clone(&h), Arc::clone(&t));
    t.rebuild_from_snapshot(
        {
            let h = Arc::clone(&h);
            move || {
                let s = h.snapshot();
                let (h, t) = (h2, t2);
                Snapshot {
                    position: s.position,
                    records: while_reading(s.records, move || {
                        t.apply(&h.commit(5, &[3, 4]).batch()).unwrap();
                        t.apply(&h.commit(0, &[6]).batch()).unwrap();
                    }),
                }
            }
        },
        EPOCH,
    )
    .unwrap();
    assert_matches(&t, &h, "after the swap");
}

#[test]
fn a_failed_rebuild_changes_nothing_and_stops_recording() {
    let h = FakeHost::new(EPOCH);
    h.commit(50, &[]);
    let t = create();
    let s = h.snapshot();
    t.rebuild_from_at(s.records, EPOCH, s.position).unwrap();
    // a record of the wrong dimension ends the rebuild after the source was called
    let bad = t.rebuild_from_snapshot(
        || {
            Snapshot::new(
                0,
                vec![IdVector {
                    id: 1,
                    v: vec![0.0; DIM + 1],
                }],
            )
        },
        EPOCH + 1,
    );
    assert!(matches!(bad, Err(Error::Argument(_))));
    assert_eq!(
        t.epoch(),
        Some(EPOCH),
        "the epoch changes only when the swap happened"
    );
    assert_matches(&t, &h, "after the failed rebuild");
    let x = h.commit(3, &[2]);
    t.apply(&x.batch()).unwrap();
    assert_matches(&t, &h, "a write after the failed rebuild");
    let s = h.snapshot();
    t.rebuild_from_at(s.records, EPOCH + 2, s.position).unwrap();
    assert_eq!(t.epoch(), Some(EPOCH + 2));
    assert_matches(&t, &h, "a rebuild after the failed one");
}

#[test]
fn a_closed_tier_does_not_rebuild() {
    let t = create();
    t.close();
    assert!(matches!(t.rebuild_from(Vec::new()), Err(Error::Closed)));
}

#[test]
fn the_manifest_stores_the_epoch_and_a_reader_without_a_host_sees_it() {
    let dir = temp("manifest");
    let h = FakeHost::new(EPOCH);
    h.commit(60, &[]);
    h.flush();
    persisted(&h, &dir).close();
    let raw = TieredIndex::open(&dir, config()).unwrap();
    assert_eq!(raw.epoch(), Some(EPOCH));
    assert_eq!(raw.len(), 60);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_manifest_of_a_tier_without_an_epoch_gives_a_cold_index_when_the_host_has_one() {
    let dir = temp("noepoch");
    // a tier that never got an epoch writes epoch and high-water id unset
    let first = FakeHost::new(EPOCH);
    first.commit(50, &[]);
    let old = create();
    for iv in first.all_live() {
        old.add(iv.id, &iv.v).unwrap();
    }
    old.seal_now().unwrap();
    old.checkpoint(&dir).unwrap();
    old.close();
    let u = TieredIndex::open(&dir, config()).unwrap();
    assert_eq!(u.epoch(), None);
    assert_eq!(u.len(), 50);
    u.close();

    let other = FakeHost::new(EPOCH);
    other.commit(50, &[]);
    other.flush();
    let c = open(&other, &dir);
    assert!(matches!(c.open_fallback_cause(), Some(Error::Mismatch(_))));
    assert_eq!(c.epoch(), Some(EPOCH));
    assert_matches(&c, &other, "cold index");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_epoch_mismatch_gives_a_cold_index() {
    let dir = temp("epoch");
    let h = FakeHost::new(EPOCH);
    h.commit(80, &[]);
    h.flush();
    persisted(&h, &dir).close();
    // the host compacts: it deletes records and reissues the rest in rank order under a new epoch, so id 1 is now the vector that was id 4
    h.commit(0, &[1, 2, 3]);
    h.flush();
    h.renumber(EPOCH + 1);
    let u = open(&h, &dir);
    assert!(matches!(u.open_fallback_cause(), Some(Error::Mismatch(_))));
    assert_eq!(u.epoch(), Some(EPOCH + 1));
    assert_matches(&u, &h, "after the renumbering");
    u.checkpoint(&dir).unwrap();
    u.close();
    let raw = TieredIndex::open(&dir, config()).unwrap();
    assert_eq!(
        raw.epoch(),
        Some(EPOCH + 1),
        "the next checkpoint replaced the old state"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_dimension_or_metric_that_is_not_the_persisted_one_gives_a_cold_index() {
    let dir = temp("shape");
    let h = FakeHost::new(EPOCH);
    h.commit(40, &[]);
    h.flush();
    persisted(&h, &dir).close();
    let t =
        TieredIndex::open_records_with(&dir, DIM, Metric::Cosine, config(), SumOrder::Scalar, &h)
            .unwrap();
    assert!(matches!(t.open_fallback_cause(), Some(Error::Mismatch(_))));
    assert_eq!(t.len(), 40);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ids_above_the_recovered_maximum_are_dropped_before_the_index_is_ready() {
    let dir = temp("above");
    let h = FakeHost::new(EPOCH);
    h.commit(300, &[]);
    h.flush();
    let t = open(&h, &dir);
    let lost = h.commit(40, &[]); // ids 301 to 340, not durable in the host
    t.apply(&lost.batch()).unwrap();
    t.seal_now().unwrap();
    t.checkpoint(&dir).unwrap(); // the segment files hold ids that the host is about to forget
    t.close();
    h.crash();
    assert_eq!(h.recovered_max(), Some(300));
    let minted = h.commit(40, &[]); // ids 301 to 340 again, for other vectors, before the index is opened: the recovered maximum stays 300
    assert_eq!(h.recovered_max(), Some(300));
    assert_eq!(minted.adds[0].id, 301);
    h.flush();

    let u = open(&h, &dir);
    assert!(
        u.open_fallback_cause().is_none(),
        "the persisted state is kept, only the rows above the recovered maximum go"
    );
    assert_matches(&u, &h, "after the drop and the replay");

    // the drop was durable before the index reported ready: a reader that knows nothing about the host finds none of the lost rows (the tiers of
    // one process do not share a directory, so the tier lets go of it first)
    u.close();
    let raw = TieredIndex::open(&dir, config()).unwrap();
    assert_eq!(raw.len(), 300);
    let mut scratch = Scratch::new();
    for iv in &lost.adds {
        let hits = raw
            .search(&iv.v, &SearchParams::new(1, 200), &mut scratch)
            .unwrap();
        assert_ne!(hits[0].id, iv.id, "lost id {} is still persisted", iv.id);
    }
    raw.close();

    // dead is sticky: the host's new records under the dropped ids are persisted, and no later open brings the old vectors back
    let u = open(&h, &dir);
    u.seal_now().unwrap();
    u.merge_now().unwrap();
    u.checkpoint(&dir).unwrap();
    u.close();
    h.restart(); // a restart that loses nothing: the host's recovered maximum is 340 now
    let v = open(&h, &dir);
    assert!(v.open_fallback_cause().is_none());
    assert_matches(&v, &h, "after a later generation");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ids_of_the_persisted_tail_above_the_recovered_maximum_are_dropped_for_good() {
    let dir = temp("tail-above");
    let h = FakeHost::new(EPOCH);
    h.commit(100, &[]);
    h.flush();
    let t = open(&h, &dir);
    t.seal_now().unwrap();
    let lost = h.commit(20, &[]); // ids 101 to 120: in the tail of the checkpoint, not durable in the host
    t.apply(&lost.batch()).unwrap();
    t.checkpoint(&dir).unwrap();
    t.close();
    h.crash();
    h.commit(20, &[]);
    h.flush();
    let u = open(&h, &dir);
    assert!(u.open_fallback_cause().is_none());
    assert_matches(&u, &h, "after the drop of the tail rows");
    u.close();
    let raw = TieredIndex::open(&dir, config()).unwrap();
    assert_eq!(
        raw.len(),
        100,
        "the new generation holds no row above the recovered maximum"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_liveness_check_hides_ids_the_host_deleted() {
    let dir = temp("live");
    let h = FakeHost::new(EPOCH);
    h.commit(200, &[]);
    h.flush();
    let t = persisted(&h, &dir);
    t.close();
    h.commit(0, &[5, 17, 100]); // the host deleted three records, and the library never heard of it
    h.flush();
    let before = TieredIndex::open(&dir, config())
        .unwrap()
        .persisted_generation();

    let u = open(&h, &dir);
    assert!(u.open_fallback_cause().is_none());
    assert_eq!(u.len(), 197);
    assert_eq!(
        u.persisted_generation(),
        before,
        "a liveness check alone writes nothing"
    );
    assert_matches(&u, &h, "after the liveness check");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_host_replays_everything_above_the_high_water_id() {
    let dir = temp("replay");
    let h = FakeHost::new(EPOCH);
    h.commit(100, &[]);
    h.flush();
    persisted(&h, &dir).close();
    h.commit(30, &[]);
    h.commit(10, &[3]);
    h.flush();
    let u = open(&h, &dir);
    assert!(u.open_fallback_cause().is_none());
    assert_eq!(u.segment_count(), 1);
    assert_eq!(
        u.pending_tail(),
        40,
        "ids 101 to 140 come back into the tail"
    );
    assert_matches(&u, &h, "after the replay");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replaying_the_same_batches_after_a_reopen_changes_nothing() {
    let dir = temp("idempotent");
    let h = FakeHost::new(EPOCH);
    let t = open(&h, &dir);
    let t1 = h.commit(100, &[]);
    t.apply(&t1.batch()).unwrap();
    h.flush();
    t.seal_now().unwrap();
    t.checkpoint(&dir).unwrap();
    let t2 = h.commit(20, &[2, 5]);
    t.apply(&t2.batch()).unwrap();
    h.flush();
    t.close();

    let u = open(&h, &dir);
    assert_matches(&u, &h, "after the reopen");
    let size = u.len();
    // a host that starts its replay too early sends the batches again, in order
    u.apply(&t1.batch()).unwrap();
    u.apply(&t2.batch()).unwrap();
    u.apply(&t2.batch()).unwrap();
    assert_eq!(u.len(), size);
    assert_matches(&u, &h, "after the batches were applied again");
    u.seal_now().unwrap();
    u.merge_now().unwrap();
    u.checkpoint(&dir).unwrap();
    u.close();
    assert_matches(&open(&h, &dir), &h, "after a checkpoint and another reopen");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_crash_at_every_step_of_a_publish_leaves_an_index_that_matches_the_host() {
    for stop in Step::ALL {
        let dir = temp(&format!("crash-{stop:?}"));
        let h = FakeHost::new(EPOCH);
        let t = open(&h, &dir);
        let t1 = h.commit(150, &[]);
        t.apply(&t1.batch()).unwrap();
        h.flush();
        t.seal_now().unwrap();
        t.checkpoint(&dir).unwrap(); // generation 1
        let t2 = h.commit(30, &[4, 9]);
        t.apply(&t2.batch()).unwrap();
        h.flush();
        t.seal_now().unwrap();
        t.merge_now().unwrap();
        let cut = t.checkpoint_with(&dir, &StdFs, &|step| {
            if step == stop {
                Err(std::io::Error::other(format!("crash after {step:?}")))
            } else {
                Ok(())
            }
        });
        assert!(cut.is_err(), "{stop:?}");
        t.close();

        let u = open(&h, &dir);
        assert!(u.open_fallback_cause().is_none(), "{stop:?}");
        assert_matches(&u, &h, &format!("after a crash after {stop:?}"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_damaged_manifest_gives_a_cold_index_with_the_cause() {
    let dir = temp("damaged");
    let h = FakeHost::new(EPOCH);
    h.commit(60, &[]);
    h.flush();
    persisted(&h, &dir).close();
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        let name = entry.file_name().into_string().unwrap();
        if name.starts_with("manifest-") {
            std::fs::write(entry.path(), b"not a manifest").unwrap();
        }
    }
    let t = open(&h, &dir);
    assert!(matches!(
        t.open_fallback_cause(),
        Some(Error::Corrupt { .. })
    ));
    assert_matches(&t, &h, "after the damage");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_directory_that_another_tier_holds_is_refused() {
    let dir = temp("locked");
    let h = FakeHost::new(EPOCH);
    h.commit(20, &[]);
    h.flush();
    let t = persisted(&h, &dir);
    assert!(matches!(
        TieredIndex::open_records(&dir, DIM, METRIC, config(), &h),
        Err(Error::Locked(_))
    ));
    drop(t);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cold_tier_holds_the_lock_of_its_directory() {
    let dir = temp("cold-lock");
    let h = FakeHost::new(EPOCH);
    h.commit(20, &[]);
    let t = open(&h, &dir);
    std::fs::create_dir_all(&dir).unwrap(); // not there at the open: the first checkpoint makes it
    t.checkpoint(&dir).unwrap();
    assert!(t.open_fallback_cause().is_some());
    drop(t);
    let _ = std::fs::remove_dir_all(&dir);

    // a directory that is there holds the lock from the open on
    std::fs::create_dir_all(&dir).unwrap();
    let t = open(&h, &dir);
    assert!(matches!(
        TieredIndex::open(&dir, config()),
        Err(Error::Locked(_))
    ));
    drop(t);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cold_open_with_mapped_vectors_writes_its_segment_beside_the_directory() {
    let dir = temp("mapped");
    std::fs::create_dir_all(&dir).unwrap();
    let h = FakeHost::new(EPOCH);
    h.commit(60, &[]);
    let mut cfg = config();
    cfg.vector_storage = VectorStorage::Mapped;
    let t = TieredIndex::open_records_with(&dir, DIM, METRIC, cfg, SumOrder::Scalar, &h).unwrap();
    assert_eq!(t.segments_mapped(), vec![true]);
    assert_matches(&t, &h, "mapped cold index");
    t.checkpoint(&dir).unwrap();
    t.close();
    assert_matches(&open(&h, &dir), &h, "after the checkpoint");
    let _ = std::fs::remove_dir_all(&dir);
}

struct Refusing;

impl HostEnv for Refusing {
    fn spawn(&self, task: Task) {
        task();
    }

    fn acquire_build(&self, _kind: BuildKind, _estimated_peak_bytes: u64) -> Option<Permit> {
        None
    }
}

#[test]
fn a_refused_permit_for_the_cold_build_is_reported() {
    let dir = temp("refused");
    let h = FakeHost::new(EPOCH);
    h.commit(60, &[]);
    let refused = TieredIndex::open_records_in(&dir, DIM, METRIC, config(), &h, Arc::new(Refusing));
    assert!(matches!(refused, Err(Error::BuildRefused { .. })));
    // fewer rows than a graph needs: no build, no permit
    let small = FakeHost::new(EPOCH);
    small.commit(5, &[]);
    let t = TieredIndex::open_records_in(&dir, DIM, METRIC, config(), &small, Arc::new(Refusing))
        .unwrap();
    assert_eq!(t.pending_tail(), 5);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_epoch_that_stands_for_none_is_refused_at_open() {
    let dir = temp("none");
    let h = FakeHost::new(i64::MIN);
    assert!(matches!(
        TieredIndex::open_records(&dir, DIM, METRIC, config(), &h),
        Err(Error::Argument(_))
    ));
}

/// a host that runs a task on the thread that asks, as an executor that is shut off from other threads does
struct Inline;

impl HostEnv for Inline {
    fn spawn(&self, task: Task) {
        task();
    }

    fn acquire_build(&self, _kind: BuildKind, _estimated_peak_bytes: u64) -> Option<Permit> {
        Some(Permit::granted())
    }
}

#[test]
fn a_write_released_while_the_rebuild_waits_for_its_turn_is_kept() {
    // the host took its snapshot at position 50 and hands it over with the call; it resumes its writes as the call starts. A rebuild that is
    // running holds the work lock, so this call waits for it, and the write that comes meanwhile must be in the rebuild that waited
    let h = FakeHost::new(EPOCH);
    h.commit(50, &[]);
    let t = Arc::new(create());
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let first = {
        let t = Arc::clone(&t);
        std::thread::spawn(move || {
            t.rebuild_from_snapshot(
                move || {
                    started_tx.send(()).unwrap();
                    go_rx.recv().unwrap();
                    Snapshot::new(0, Vec::new())
                },
                EPOCH,
            )
            .unwrap();
        })
    };
    started_rx.recv().unwrap(); // the first rebuild holds the work lock
    let (position, records): (i64, Vec<IdVector>) = {
        let s = h.snapshot();
        (s.position, s.records.collect())
    };
    let second = {
        let t = Arc::clone(&t);
        std::thread::spawn(move || t.rebuild_from_at(records, EPOCH, position).unwrap())
    };
    std::thread::sleep(Duration::from_millis(500)); // the second call has started and waits
    let late = h.commit(1, &[]);
    t.apply(&late.batch()).unwrap();
    go_tx.send(()).unwrap();
    first.join().unwrap();
    second.join().unwrap();
    assert_matches(&t, &h, "the write that came while the call waited");
}

#[test]
fn a_writer_that_reaches_the_seal_threshold_does_not_wait_for_the_rebuild_it_is_joined_by() {
    let mut cfg = config();
    cfg.tail_limit = 64;
    let t = TieredIndex::create_in_with(DIM, METRIC, cfg, SumOrder::Scalar, Arc::new(Inline))
        .unwrap()
        .shared();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let during = {
        let t = Arc::clone(&t);
        move || {
            let writer = std::thread::spawn(move || {
                for id in 1000..1100 {
                    t.add(id, &vector(id as u64)).unwrap();
                }
            });
            // the writer must get through while this thread, which holds the work lock, waits for it
            done_tx.send(writer.join().is_ok()).unwrap();
        }
    };
    let rebuilt = {
        let t = Arc::clone(&t);
        std::thread::spawn(move || {
            t.rebuild_from_snapshot(
                move || Snapshot::new(0, while_reading(Box::new(Vec::new().into_iter()), during)),
                EPOCH,
            )
        })
    };
    // a writer that waits for the work lock, which the rebuild holds while it waits for the writer, never returns
    assert_eq!(done_rx.recv_timeout(Duration::from_secs(20)), Ok(true));
    rebuilt.join().unwrap().unwrap();
    assert_eq!(t.len(), 100);
}

#[test]
fn a_close_that_arrives_while_the_snapshot_is_read_ends_the_rebuild() {
    let h = FakeHost::new(EPOCH);
    h.commit(50, &[]);
    let t = Arc::new(create());
    let closer = Arc::clone(&t);
    let s = h.snapshot();
    let result = t.rebuild_from_snapshot(
        move || Snapshot::new(s.position, while_reading(s.records, move || closer.close())),
        EPOCH,
    );
    assert!(matches!(result, Err(Error::Closed)));
}

#[test]
fn a_failed_rebuild_leaves_the_version_counter_alone() {
    let mut cfg = config();
    cfg.graph.outside_draws = 1; // a graph with it is not built yet: the build fails after the rows were read
    let t = TieredIndex::create_with(DIM, METRIC, cfg, SumOrder::Scalar).unwrap();
    t.add(1, &vector(1)).unwrap();
    let version = t.version();
    let h = FakeHost::new(EPOCH);
    h.commit(30, &[]);
    let s = h.snapshot();
    let failed = t.rebuild_from_at(s.records, EPOCH, s.position);
    assert!(matches!(failed, Err(Error::Unsupported(_))), "{failed:?}");
    assert_eq!(t.version(), version);
    assert_eq!(t.epoch(), None);
    assert_eq!(t.len(), 1);
}

#[test]
fn an_add_of_the_lowest_id_during_a_rebuild_without_a_position_is_kept() {
    let h = FakeHost::new(EPOCH);
    h.commit(30, &[]);
    let t = Arc::new(create());
    let writer = Arc::clone(&t);
    let low = vector(9000);
    let expect = low.clone();
    t.rebuild_from(while_reading(h.all_live(), move || {
        writer.add(i64::MIN, &low).unwrap();
    }))
    .unwrap();
    assert_eq!(t.len(), 31);
    let mut scratch = Scratch::new();
    let hits = t
        .search(&expect, &SearchParams::new(1, 200), &mut scratch)
        .unwrap();
    assert_eq!(hits[0].id, i64::MIN);
}

#[test]
fn a_rebuild_is_sized_by_its_replacement_and_not_by_the_old_rows_again() {
    // AUTO, no directory: the old rows are held once. 10,000 rows in the tail, and a budget with 100,000 bytes beside them: a rebuild to
    // 10 rows needs far less than that
    let t = create();
    let batch: Vec<IdVector> = (0..10_000)
        .map(|i| IdVector {
            id: i,
            v: vector(i as u64),
        })
        .collect();
    t.apply(&tiervec::Batch::new(batch, Vec::new())).unwrap();
    t.set_memory_budget(t.bytes_held() + 100_000);
    let h = FakeHost::new(EPOCH);
    h.commit(10, &[]);
    let s = h.snapshot();
    t.rebuild_from_at(s.records, EPOCH, s.position).unwrap();
    assert_matches(&t, &h, "after the rebuild under the budget");
}

#[test]
fn a_mapped_segment_that_a_renamed_manifest_names_survives_a_failure_after_the_rename() {
    let dir = temp("renamed");
    std::fs::create_dir_all(&dir).unwrap();
    let h = FakeHost::new(EPOCH);
    h.commit(60, &[]);
    let mut cfg = config();
    cfg.vector_storage = VectorStorage::Mapped;
    let t = TieredIndex::open_records_with(&dir, DIM, METRIC, cfg, SumOrder::Scalar, &h).unwrap();
    let cut = t.checkpoint_with(&dir, &StdFs, &|step| {
        if step == Step::DirSyncedAfterRename {
            Err(std::io::Error::other("crash after the rename"))
        } else {
            Ok(())
        }
    });
    assert!(cut.is_err());
    drop(t); // the segment that the manifest names must not be removed with the tier
    let raw = TieredIndex::open(&dir, config()).unwrap();
    assert_eq!(raw.len(), 60);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_forced_merge_that_is_refused_ends_the_open_that_drops_rows() {
    let dir = temp("refused-merge");
    let h = FakeHost::new(EPOCH);
    h.commit(60, &[]);
    h.flush();
    let t = open(&h, &dir);
    let lost = h.commit(20, &[]);
    t.apply(&lost.batch()).unwrap();
    t.seal_now().unwrap();
    t.checkpoint(&dir).unwrap();
    t.close();
    h.crash(); // ids 61 to 80 are in a segment and the host forgot them
    let refused = TieredIndex::open_records_in(&dir, DIM, METRIC, config(), &h, Arc::new(Refusing));
    assert!(matches!(refused, Err(Error::BuildRefused { .. })));
    let _ = std::fs::remove_dir_all(&dir);
}
