//! The in-memory write path of a tier: `TieredIndex.add`, `delete` and `apply`, and the search of the view that they publish.
//!
//! The semantics are those of the Java `TieredIndex` (docs/DESIGN.md, "Batches" and "Atomic swap of the segment list"; docs/PROVIDER-CONTRACT.md
//! items 6 and 7). One mutex serializes the writers. A write takes a version from one counter, changes the parts that views share (a new slot in
//! the tail, the marks of hidden rows) in a way that no search can see before the publish, and then stores one new [`View`]. A batch makes all
//! of its changes and stores one view: a search sees all of the batch or none of it. A search takes no lock and never waits for a writer.
//!
//! Left to later phases (docs/RUST-PARITY.md): the seal that turns the tail into a segment (until then the tail grows without limit, and a
//! caller that wants a bound counts `pending_tail` itself), the frozen tail, checkpoint, merge, the worker, back pressure.

use std::path::Path;

use crate::config::{Config, Quant};
use crate::error::Error;
use crate::graph::{Hit, Scratch, SearchParams};
use crate::index::SealedIndex;
use crate::kernel::{Kernel, SumOrder};
use crate::segment::Metric;
use crate::sync::{Arc, AtomicBool, Cell, Mutex, Ordering, lock};
use crate::tail::TailWriter;
use crate::view::{SealedPart, View, stored_form};

/// One raw vector with its id (`TieredIndex.IdVector`).
#[derive(Clone, Debug, PartialEq)]
pub struct IdVector {
    pub id: i64,
    pub v: Vec<f32>,
}

/// The changes of one committed host transaction (`TieredIndex.Batch`): adds first, in list order (a later add of an id replaces an earlier
/// one), then deletes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Batch {
    pub adds: Vec<IdVector>,
    pub deletes: Vec<i64>,
}

impl Batch {
    pub fn new(adds: Vec<IdVector>, deletes: Vec<i64>) -> Batch {
        Batch { adds, deletes }
    }
}

/// what the write lock guards
struct Writer {
    /// the version of the last write
    counter: u64,
    tail: TailWriter,
    segs: Arc<Vec<Arc<SealedPart>>>,
    live: usize,
    cfg: Config,
}

impl Writer {
    /// the body of `add` (`stored` is the tier's own copy of the vector, in stored form); no search sees it before the caller publishes
    fn add(&mut self, id: i64, stored: &[f32]) {
        self.counter += 1;
        let ver = self.counter;
        let in_active = self.tail.contains(id);
        self.tail.put(id, stored, ver); // 1. the new version of the id, in a new slot
        let in_segment = hide_in_segments(&self.segs, id, ver); // 2. an add hides every older copy in the segments
        if !(in_active || in_segment) {
            self.live += 1;
        }
    }

    /// the body of `delete`; no search sees it before the caller publishes. True when the id was live.
    fn delete(&mut self, id: i64) -> bool {
        let in_active = self.tail.contains(id);
        if !(in_active || self.segs.iter().any(|s| s.has_visible(id))) {
            return false;
        }
        self.counter += 1;
        let ver = self.counter;
        if in_active {
            self.tail.remove(id, ver);
        }
        hide_in_segments(&self.segs, id, ver); // a delete hides every copy in the segments
        self.live -= 1;
        true
    }
}

/// hides every visible copy of the id in the segments at version `ver`; true when there was one
fn hide_in_segments(segs: &[Arc<SealedPart>], id: i64, ver: u64) -> bool {
    let mut was = false;
    for s in segs {
        was |= s.hide_id(id, ver);
    }
    was
}

/// A tier of vectors in memory: sealed segments from an opened directory, and a flat tail that takes the writes. `add`, `delete` and `apply`
/// change it; `search` and `view` read it. All take `&self`, so a tier is shared between threads by an `Arc`.
pub struct TieredIndex {
    dim: usize,
    metric: Metric,
    kernel: Kernel,
    view: Cell<View>,
    write: Mutex<Writer>,
    closed: AtomicBool,
}

impl TieredIndex {
    /// An empty tier with the summation order of a default JVM on this CPU.
    pub fn create(dim: usize, metric: Metric, cfg: Config) -> Result<TieredIndex, Error> {
        TieredIndex::create_with(dim, metric, cfg, SumOrder::jvm_default())
    }

    /// An empty tier whose scores add in the given order (`SumOrder::Scalar` for the scalar twins of Java).
    pub fn create_with(
        dim: usize,
        metric: Metric,
        cfg: Config,
        order: SumOrder,
    ) -> Result<TieredIndex, Error> {
        if dim == 0 {
            return Err(Error::Argument("the dimension must be at least 1".into()));
        }
        TieredIndex::start(dim, metric, cfg, order, Vec::new(), 0, 0)
    }

    /// Opens the newest valid generation of a directory, and goes on from it in memory: the writes are not saved (there is no `checkpoint` yet).
    /// The settings of the tail are the ones of `cfg`. A directory whose generation has a tail is refused, as by `SealedIndex::open`.
    pub fn open(dir: impl AsRef<Path>, cfg: Config) -> Result<TieredIndex, Error> {
        TieredIndex::open_with(dir, cfg, SumOrder::jvm_default())
    }

    /// `open` with the summation order named.
    pub fn open_with(
        dir: impl AsRef<Path>,
        cfg: Config,
        order: SumOrder,
    ) -> Result<TieredIndex, Error> {
        let sealed = SealedIndex::open_with(dir, order)?;
        let (dim, metric) = (sealed.dim(), sealed.metric());
        let live = sealed.len();
        let counter = u64::try_from(sealed.version_counter())
            .map_err(|_| Error::corrupt("MANIFEST", "a negative version counter"))?;
        let parts = sealed
            .into_parts()
            .into_iter()
            .map(SealedPart::restored)
            .collect();
        TieredIndex::start(dim, metric, cfg, order, parts, live, counter)
    }

    fn start(
        dim: usize,
        metric: Metric,
        cfg: Config,
        order: SumOrder,
        parts: Vec<SealedPart>,
        live: usize,
        counter: u64,
    ) -> Result<TieredIndex, Error> {
        cfg.validate()?;
        if cfg.tail_quant != Quant::None {
            return Err(Error::Unsupported(
                "a tail with SQ8 codes is not written yet (docs/RUST-PARITY.md, row `sq8-build`): use tail_quant NONE".into(),
            ));
        }
        let writer = Writer {
            counter,
            tail: TailWriter::new(dim),
            segs: Arc::new(parts.into_iter().map(Arc::new).collect()),
            live,
            cfg,
        };
        let index = TieredIndex {
            dim,
            metric,
            kernel: Kernel::of(order),
            view: Cell::new(Arc::new(View {
                at: counter,
                segs: Arc::clone(&writer.segs),
                tail: crate::tail::TailRef::empty(),
                live,
                dim,
                metric,
                kernel: Kernel::of(order),
                split_beam: writer.cfg.split_beam,
            })),
            write: Mutex::new(writer),
            closed: AtomicBool::new(false),
        };
        Ok(index)
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn metric(&self) -> Metric {
        self.metric
    }

    /// the live ids as of the last write
    pub fn len(&self) -> usize {
        self.view.load().live
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// the version of the last write (the version of the current view)
    pub fn version(&self) -> u64 {
        self.view.load().at
    }

    pub fn segment_count(&self) -> usize {
        self.view.load().segs.len()
    }

    /// the live rows of the tail (`pendingTail` of Java)
    pub fn pending_tail(&self) -> usize {
        self.view.load().tail.rows()
    }

    pub fn config(&self) -> Config {
        lock(&self.write).cfg.clone()
    }

    /// Changes search-time knobs while the tier runs (`reconfigure`): `graph.efSearch`, `compactEfSearch` and `splitBeam`, with the keys and
    /// values of [`Config::to_map`]. They take effect for the searches that start after the call. Every other key is refused: the tail and
    /// the maintenance are fixed for the life of the object. All changes are made or none; a key whose value does not change is accepted.
    pub fn reconfigure<K: AsRef<str>, V: AsRef<str>>(
        &self,
        changes: impl IntoIterator<Item = (K, V)>,
    ) -> Result<(), Error> {
        let mut w = lock(&self.write);
        self.check_open()?;
        let next = w.cfg.with_changes(changes)?;
        let split_changed = next.split_beam != w.cfg.split_beam;
        w.cfg = next; // one write, after every change was accepted
        if split_changed {
            self.publish(&w); // the flag is read from the view: a search that starts later reads the new one
        }
        Ok(())
    }

    fn check_open(&self) -> Result<(), Error> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Error::Closed);
        }
        Ok(())
    }

    fn check_dim(&self, v: &[f32]) -> Result<(), Error> {
        if v.len() != self.dim {
            return Err(Error::Argument(format!("dim {} != {}", v.len(), self.dim)));
        }
        Ok(())
    }

    /// under the write lock: the one place the current view is replaced. The new view holds every write up to the version counter, so the
    /// caller has finished the writes that took those versions.
    fn publish(&self, w: &Writer) {
        self.view.store(Arc::new(View {
            at: w.counter,
            segs: Arc::clone(&w.segs),
            tail: w.tail.snapshot(),
            live: w.live,
            dim: self.dim,
            metric: self.metric,
            kernel: self.kernel,
            split_beam: w.cfg.split_beam,
        }));
    }

    /// Adds a vector. An id that is live already is replaced: every visible copy of it is hidden at the version of this write, and a search
    /// that starts after the call sees the new vector only.
    pub fn add(&self, id: i64, v: &[f32]) -> Result<(), Error> {
        self.check_dim(v)?;
        let stored = stored_form(&self.kernel, self.metric, v);
        let mut w = lock(&self.write);
        self.check_open()?;
        w.add(id, &stored);
        self.publish(&w);
        Ok(())
    }

    /// Deletes an id; true when it was live. A delete of an absent id changes nothing and publishes nothing.
    pub fn delete(&self, id: i64) -> Result<bool, Error> {
        let mut w = lock(&self.write);
        self.check_open()?;
        let was = w.delete(id);
        if was {
            self.publish(&w);
        }
        Ok(was)
    }

    /// Applies the changes of one committed transaction so that a search sees all of them or none of them: the adds first (in list order),
    /// then the deletes. After the call returns, a search that starts later sees the adds and not the deleted ids. Applying the same batch
    /// again changes nothing visible, because an add of a held id replaces it with the same vector and a delete of an absent id changes
    /// nothing (the host guarantees that an id denotes one vector).
    ///
    /// The call takes the write lock once for the whole batch and publishes one view after all of its changes, with one swap. A search that
    /// read an older view answers without the batch, and one that reads the new view sees all of it, so a batch never delays a search. A vector
    /// of a wrong dimension is an error before anything is applied.
    pub fn apply(&self, batch: &Batch) -> Result<(), Error> {
        let mut stored = Vec::with_capacity(batch.adds.len());
        for add in &batch.adds {
            self.check_dim(&add.v)?;
            stored.push(stored_form(&self.kernel, self.metric, &add.v));
        }
        let mut w = lock(&self.write);
        self.check_open()?;
        for (add, v) in batch.adds.iter().zip(&stored) {
            w.add(add.id, v);
        }
        for &id in &batch.deletes {
            w.delete(id);
        }
        self.publish(&w); // one write after every change of the batch: from here on a search sees all of it
        Ok(())
    }

    /// The view that is current: an immutable value that a search can read for as long as it is held, as of its version.
    pub fn view(&self) -> Result<Arc<View>, Error> {
        self.check_open()?;
        Ok(self.view.load())
    }

    /// Searches the view that is current when the call starts.
    pub fn search(
        &self,
        query: &[f32],
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
    ) -> Result<Vec<Hit>, Error> {
        self.view()?.search(query, params, scratch)
    }

    /// Closes the tier: later calls return [`Error::Closed`]. A view that was taken before still answers.
    pub fn close(&self) {
        let _w = lock(&self.write);
        self.closed.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        Config::defaults()
    }

    #[test]
    fn a_new_tier_is_empty_and_takes_writes() {
        let t = TieredIndex::create_with(2, Metric::L2, cfg(), SumOrder::Scalar).unwrap();
        assert!(t.is_empty());
        assert_eq!(t.version(), 0);
        t.add(7, &[1.0, 0.0]).unwrap();
        t.add(8, &[0.0, 3.0]).unwrap();
        assert_eq!((t.len(), t.version()), (2, 2));
        let mut s = Scratch::new();
        let hits = t
            .search(&[0.0, 0.0], &SearchParams::new(5, 50), &mut s)
            .unwrap();
        assert_eq!(
            hits,
            [Hit { id: 7, score: -1.0 }, Hit { id: 8, score: -9.0 }]
        );
        assert!(t.delete(7).unwrap());
        assert!(!t.delete(7).unwrap(), "a second delete finds nothing");
        assert_eq!(
            (t.len(), t.version()),
            (1, 3),
            "a delete of an absent id takes no version"
        );
    }

    #[test]
    fn an_old_view_answers_as_of_its_version() {
        let t = TieredIndex::create_with(1, Metric::Dot, cfg(), SumOrder::Scalar).unwrap();
        t.add(1, &[1.0]).unwrap();
        let before = t.view().unwrap();
        t.add(1, &[5.0]).unwrap(); // replace
        t.add(2, &[2.0]).unwrap();
        t.delete(1).unwrap();
        let mut s = Scratch::new();
        let p = SearchParams::new(5, 50);
        let old = before.search(&[1.0], &p, &mut s).unwrap();
        assert_eq!(
            old,
            [Hit { id: 1, score: 1.0 }],
            "the old view still has the old vector"
        );
        let now = t.search(&[1.0], &p, &mut s).unwrap();
        assert_eq!(now, [Hit { id: 2, score: 2.0 }]);
        assert_eq!((before.version(), before.len()), (1, 1));
    }

    #[test]
    fn a_batch_is_one_version_step_per_change_and_one_view() {
        let t = TieredIndex::create_with(1, Metric::L2, cfg(), SumOrder::Scalar).unwrap();
        t.add(1, &[1.0]).unwrap();
        let before = t.view().unwrap();
        let batch = Batch::new(
            vec![
                IdVector {
                    id: 2,
                    v: vec![2.0],
                },
                IdVector {
                    id: 2,
                    v: vec![3.0],
                },
                IdVector {
                    id: 4,
                    v: vec![4.0],
                },
            ],
            vec![1, 9],
        );
        t.apply(&batch).unwrap();
        let mut s = Scratch::new();
        let p = SearchParams::new(10, 50);
        assert_eq!(
            before.search(&[0.0], &p, &mut s).unwrap().len(),
            1,
            "an earlier view sees none of the batch"
        );
        let ids: Vec<i64> = t
            .search(&[0.0], &p, &mut s)
            .unwrap()
            .iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(ids, [2, 4]);
        assert_eq!(
            t.version(),
            5,
            "three adds and one live delete; the delete of 9 takes none"
        );
        let again = t.version();
        t.apply(&batch).unwrap();
        let ids: Vec<i64> = t
            .search(&[0.0], &p, &mut s)
            .unwrap()
            .iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(ids, [2, 4], "the same batch again changes nothing visible");
        assert!(t.version() > again);
    }

    #[test]
    fn errors_name_the_problem() {
        let t = TieredIndex::create_with(2, Metric::L2, cfg(), SumOrder::Scalar).unwrap();
        assert!(
            t.add(1, &[1.0])
                .unwrap_err()
                .to_string()
                .contains("dim 1 != 2")
        );
        let bad = Batch::new(
            vec![
                IdVector {
                    id: 1,
                    v: vec![0.0, 0.0],
                },
                IdVector {
                    id: 2,
                    v: vec![0.0],
                },
            ],
            vec![],
        );
        assert!(t.apply(&bad).is_err());
        assert!(t.is_empty(), "a batch with a bad vector applies nothing");
        let mut s = Scratch::new();
        assert!(t.search(&[1.0], &SearchParams::new(1, 1), &mut s).is_err());
        assert!(TieredIndex::create(0, Metric::L2, cfg()).is_err());
        let mut sq8 = cfg();
        sq8.tail_quant = Quant::Sq8;
        assert!(matches!(
            TieredIndex::create(2, Metric::L2, sq8),
            Err(Error::Unsupported(_))
        ));
        t.close();
        assert!(matches!(t.add(1, &[0.0, 0.0]), Err(Error::Closed)));
        assert!(matches!(
            t.search(&[0.0, 0.0], &SearchParams::new(1, 1), &mut s),
            Err(Error::Closed)
        ));
    }

    #[test]
    fn reconfigure_changes_the_flag_that_a_search_reads() {
        let t = TieredIndex::create_with(1, Metric::L2, cfg(), SumOrder::Scalar).unwrap();
        t.reconfigure([("splitBeam", "false"), ("graph.efSearch", "33")])
            .unwrap();
        assert!(!t.config().split_beam);
        assert_eq!(t.config().graph.ef_search, 33);
        assert!(!t.view().unwrap().split_beam);
        assert!(t.reconfigure([("tailLimit", "9")]).is_err());
        assert_eq!(t.config().tail_limit, 2000);
    }

    /// Real threads: a writer replaces a pair of ids over and over while readers search. Every view has both ids or none, with the vectors of
    /// one round. Miri runs this one too, and checks the atomics for data races.
    #[test]
    fn readers_see_whole_batches_while_a_writer_replaces_them() {
        let t = Arc::new(TieredIndex::create_with(1, Metric::L2, cfg(), SumOrder::Scalar).unwrap());
        let rounds: u32 = if cfg!(miri) { 12 } else { 400 };
        let writer = {
            let t = Arc::clone(&t);
            std::thread::spawn(move || {
                for round in 1..=rounds {
                    let v = vec![round as f32];
                    let batch = Batch::new(
                        vec![
                            IdVector {
                                id: 1,
                                v: v.clone(),
                            },
                            IdVector { id: 2, v },
                        ],
                        vec![],
                    );
                    t.apply(&batch).unwrap();
                }
            })
        };
        let readers: Vec<_> = (0..2)
            .map(|_| {
                let t = Arc::clone(&t);
                std::thread::spawn(move || {
                    let mut s = Scratch::new();
                    let mut last = 0;
                    for _ in 0..rounds {
                        let view = t.view().unwrap();
                        assert!(view.version() >= last);
                        last = view.version();
                        let hits = view
                            .search(&[0.0], &SearchParams::new(4, 4), &mut s)
                            .unwrap();
                        assert!(hits.is_empty() || hits.len() == 2, "{hits:?}");
                        if let [a, b] = hits.as_slice() {
                            assert_eq!(
                                a.score, b.score,
                                "the two ids of one batch have one vector"
                            );
                        }
                    }
                })
            })
            .collect();
        writer.join().unwrap();
        for r in readers {
            r.join().unwrap();
        }
        assert_eq!(t.version(), u64::from(rounds) * 2);
        assert_eq!(t.len(), 2);
    }
}
