//! `rebuild_from` and `open_records`: the tier is built from the host's records, and an open with a record source reconciles a persisted
//! generation with them (docs/ID-EPOCH-AND-REPLAY.md; `rebuildFrom` and `open(dir, dim, metric, cfg, RecordSource)` of the Java `TieredIndex`).
//!
//! A rebuild starts to record the writes it accepts, then asks the host for the snapshot, builds off the write lock, and at the swap applies the
//! recorded writes to the rebuilt state in arrival order (adds at or below the snapshot position excepted, the snapshot holds them), publishes it as
//! one view and stops recording. A seal or a merge does not run meanwhile (the work lock), so the old tail grows and writes go on against the old state,
//! which serves searches until the swap.
//!
//! Differences from Java, on purpose. The one-argument `rebuild_from` takes no write lock for the whole build as the Java build did: it is the
//! snapshot form with no position, so a write that arrives meanwhile is recorded and applied after the swap, which is what Java's blocked writer
//! would have done after the build. A rebuild reads its records into memory whole, also with `VectorStorage::Mapped` (the Java build read and
//! wrote one segment of records at a time there), and builds the segments written to files as a seal does.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use super::*;
use crate::build::graph_form;
use crate::host::RecordSource;
use crate::rows::CHUNK_ROWS;

/// The records a rebuild reads and the highest id they cover (`TieredIndex.Snapshot`): a write whose add has an id at or below `position` is in
/// the records already.
pub struct Snapshot<'a> {
    pub position: i64,
    pub records: Box<dyn Iterator<Item = IdVector> + 'a>,
}

impl<'a> Snapshot<'a> {
    pub fn new<I>(position: i64, records: I) -> Snapshot<'a>
    where
        I: IntoIterator<Item = IdVector>,
        I::IntoIter: 'a,
    {
        Snapshot {
            position,
            records: Box::new(records.into_iter()),
        }
    }
}

/// a rebuild that records the writes it accepts: the log is dropped when this is, on every way out of the rebuild
struct Recording<'t> {
    tier: &'t TieredIndex,
    token: u64,
}

impl Drop for Recording<'_> {
    fn drop(&mut self) {
        let token = self.token;
        lock(&self.tier.write).capture.retain(|c| c.0 != token);
    }
}

/// `NONE` is the value that stands for no epoch: it is not one a host may give
fn check_epoch(epoch: i64) -> Result<(), Error> {
    if epoch == NONE {
        return Err(Error::Argument(format!(
            "epoch {epoch} is the value that stands for no epoch"
        )));
    }
    Ok(())
}

/// whether a failure to read or write the directory sends an open with a record source to the cold build (an `IOException` in Java): damage, a
/// newer format, another index definition, no manifest. A refused build, a closed tier and a held lock end the open.
fn unreadable(e: &Error) -> bool {
    matches!(
        e,
        Error::Io { .. }
            | Error::Corrupt { .. }
            | Error::Unsupported(_)
            | Error::NoManifest(_)
            | Error::Mismatch(_)
    )
}

impl TieredIndex {
    /// The epoch of the host's numbering of ids that the tier has: the one the last rebuild with an epoch, or `open_records`, gave it, or the one a
    /// manifest carried; `None` when it never had one (`epoch()` of Java).
    pub fn epoch(&self) -> Option<i64> {
        let epoch = lock(&self.write).epoch;
        (epoch != NONE).then_some(epoch)
    }

    /// Why `open_records` built the tier from the host's records instead of reading files, or `None` when the segments came from files
    /// (`openFallbackCause`).
    pub fn open_fallback_cause(&self) -> Option<&Error> {
        self.fallback.as_ref()
    }

    /// Rebuilds everything from raw vectors, as a host would after a crash (records are the truth): the tail, the segments and the hidden rows are
    /// replaced (`rebuildFrom(Iterable)`). Fewer rows than `small_limit` go to the exact tail; otherwise the rows become one segment, or several
    /// above the size limit of a segment. A search that started before answers from the old state; a later duplicate id replaces an earlier one.
    /// The epoch stays as it is; a host that renumbers uses [`rebuild_from_snapshot`](Self::rebuild_from_snapshot).
    pub fn rebuild_from(&self, records: impl IntoIterator<Item = IdVector>) -> Result<(), Error> {
        if let Some(t) = &self.inplace {
            self.check_open()?;
            return t.rebuild(records.into_iter(), self.fixed.build_threads as usize);
        }
        self.rebuild(move || Snapshot::new(NONE, records), None, false)
    }

    /// Rebuilds while the host keeps writing (docs/ID-EPOCH-AND-REPLAY.md, "Rebuild while the host keeps writing"). The tier starts to record every
    /// `add`, `delete` and `apply` it accepts, and only then calls `source` for the [`Snapshot`]. The build runs without the write lock. At the swap
    /// the recorded writes are applied to the rebuilt state in arrival order, adds whose id is at or below `snapshot.position` excepted, and the state
    /// is published with `epoch` as one view. A write is in the snapshot or recorded, and a recorded one is applied once.
    ///
    /// The host takes its snapshot inside `source` and serializes that with its own calls of `apply`: a write that it applied before the tier started
    /// to record, and that the snapshot does not cover, would be lost. `source` runs on the calling thread under the work lock (a seal, a merge and a
    /// checkpoint wait for it), not under the write lock. When `source` or the build fails, nothing changes. `epoch` is not `i64::MIN`.
    pub fn rebuild_from_snapshot<'a>(
        &self,
        source: impl FnOnce() -> Snapshot<'a>,
        epoch: i64,
    ) -> Result<(), Error> {
        check_epoch(epoch)?;
        self.rebuild(source, Some(epoch), true)
    }

    /// `rebuild_from_snapshot` for a host that hands over its records and the snapshot position, and that holds back its own writes from the moment
    /// it took the position until this call has started.
    pub fn rebuild_from_at(
        &self,
        records: impl IntoIterator<Item = IdVector>,
        epoch: i64,
        snapshot_position: i64,
    ) -> Result<(), Error> {
        self.rebuild_from_snapshot(move || Snapshot::new(snapshot_position, records), epoch)
    }

    /// `positioned` is false for a rebuild whose snapshot has no position: every recorded add is applied, whatever its id
    fn rebuild<'a>(
        &self,
        source: impl FnOnce() -> Snapshot<'a>,
        epoch: Option<i64>,
        positioned: bool,
    ) -> Result<(), Error> {
        // recording starts when the call does, before it waits for the work lock: a host that holds its writes until the call has started
        // loses none that it releases then
        let recording = self.start_recording()?;
        let turn = self.lock_work();
        let result = self.rebuild_recording(source, epoch, positioned, recording.token);
        drop(recording); // a failed or unwinding rebuild stops recording too, before the work lock goes
        drop(turn); // the maintenance after a write takes the work lock
        // the snapshot's rows, one block each, and the lists of the graph are free now, and glibc would keep them (issue #752)
        crate::trim::give_back_freed();
        self.after_write(false); // the writes that skipped it while recording, also after a failure
        result
    }

    fn start_recording(&self) -> Result<Recording<'_>, Error> {
        let mut w = lock(&self.write);
        self.check_open()?;
        let token = w.capture_next;
        w.capture_next += 1;
        w.capture.push((token, Vec::new()));
        Ok(Recording { tier: self, token })
    }

    /// under the work lock, with the recording on: reads the snapshot, builds off the write lock, and swaps
    fn rebuild_recording<'a>(
        &self,
        source: impl FnOnce() -> Snapshot<'a>,
        epoch: Option<i64>,
        positioned: bool,
        token: u64,
    ) -> Result<(), Error> {
        let snapshot = source();
        let position = snapshot.position;
        // one row per id, in the order of its first appearance and with its last vector, in stored form
        let mut at: HashMap<i64, usize> = HashMap::new();
        let mut rows: Vec<(i64, Vec<f32>)> = Vec::new();
        // With an fp16 copy and codes, or with codes only, a rebuild that is large enough for a graph turns each row into those as it comes in
        // (issues #642 and #784): the rows of `rows` then keep their ids and no vector. Whether it is such an index does not change while the
        // tier is open
        let (packing, centered, codes_only) = {
            let graph = lock(&self.write).cfg.graph;
            (
                packed_params(&graph).is_some(),
                graph.sq8 && graph.centered(),
                graph.sq8_only,
            )
        };
        let small = (self.fixed.small_limit as usize).max(1);
        let mut packed: Option<Packed> = None;
        for iv in snapshot.records {
            self.check_open()?; // a close that arrives while a long snapshot is read ends the rebuild between two records
            self.check_dim(&iv.v)?;
            let stored = stored_form(&self.kernel, self.metric, &iv.v);
            let i = match at.entry(iv.id) {
                Entry::Occupied(e) => *e.get(),
                Entry::Vacant(e) => {
                    e.insert(rows.len());
                    rows.push((iv.id, Vec::new()));
                    rows.len() - 1
                }
            };
            match &mut packed {
                Some(p) => p.put(i, &graph_form(self.metric, &stored)),
                None => rows[i].1 = stored,
            }
            if packing && packed.is_none() && rows.len() >= small {
                let mut p = Packed::new(centered, codes_only);
                for (i, (_, v)) in rows.iter_mut().enumerate() {
                    p.put(i, &graph_form(self.metric, &std::mem::take(v)));
                }
                packed = Some(p);
            }
        }
        drop(at);
        let n = rows.len();
        let mut built: Vec<Built> = Vec::new();
        let mut reserved = 0; // the last version of the rows of a build
        if n > 0 && n >= self.fixed.small_limit as usize {
            let (cfg, how, permit, base) = {
                let w = lock(&self.write);
                self.check_open()?;
                let how = self.layout_of(&w);
                let mut pinned = self.pinned(&w.cfg, how);
                // the rows that the build reads, beside the old state that is held until the swap; codes only holds their codes, and for centered
                // codes a 16-bit copy that is let go as the codes are made from it (issues #784 and #773), so the most is that copy, the ids,
                // and the codes of the block of rows whose copy is let go next
                let dim = self.dim as u64;
                let per_row = if packing && codes_only {
                    dim + 12 + if centered { dim + 8 } else { 0 }
                } else {
                    4 * dim
                };
                let mut input = per_row * n as u64;
                if packing && codes_only && centered {
                    input += dim * n.min(CHUNK_ROWS) as u64;
                }
                let extra = self.estimate_in(n, &pinned, how) + input;
                // before any refusal, which the records therefore never cause
                let records = self.records_for(&w, &pinned, n, extra);
                if Self::budgeted(&pinned) {
                    // the old state, held until the swap, once; the input; and the replacement in the smallest layout (not the old rows again)
                    let needed = Self::held_by(&w)
                        + input
                        + self.smallest_bytes_of(&w, n as u64, 0, n as u64, true);
                    let room = self.memory_room();
                    if needed > room {
                        return Err(Error::BuildRefused {
                            what: format!("a rebuild of {n} rows"),
                            needed,
                            room,
                        });
                    }
                }
                let (permit, records) =
                    self.permit(BuildKind::Rebuild, (extra, records), "a rebuild", n)?;
                pinned.one_bit_walk = records > 0; // carried through the build
                // the versions of the rows lie above the counter of now and are taken at the swap, so a rebuild that fails leaves the counter alone
                (pinned, how, permit, w.counter)
            };
            let refs: Vec<RowRef<'_>> = rows
                .iter()
                .enumerate()
                .map(|(i, (id, v))| (*id, base + 1 + i as u64, v.as_slice()))
                .collect();
            let rate = self.seal_rate_per_sec();
            built = self.build_segments(&refs, &cfg, how, rate, false, None, packed.take(), &[])?;
            reserved = base + n as u64;
            drop(permit);
        }
        self.cut_for_mode(&mut built);
        // the swap, under the write lock
        let mut w = lock(&self.write);
        self.check_open()?;
        w.counter = w.counter.max(reserved); // below the versions of the recorded writes that are applied now
        let mut tail = TailWriter::configured(
            self.dim,
            self.metric,
            &w.cfg,
            self.list_budget(),
            self.kernel,
        );
        if built.is_empty() {
            for (id, v) in &rows {
                w.counter += 1;
                tail.put(*id, v, w.counter);
            }
        }
        let segs = built
            .into_iter()
            .map(|(segment, file)| Arc::new(SealedPart::fresh(segment, file)))
            .collect();
        w.segs = Arc::new(segs);
        w.tail = tail;
        w.frozen = None;
        w.late.clear();
        w.live = n;
        if let Some(epoch) = epoch {
            w.epoch = epoch;
        }
        let log = w
            .capture
            .iter_mut()
            .find(|c| c.0 == token)
            .map(|c| std::mem::take(&mut c.1))
            .unwrap_or_default();
        for change in log {
            for (id, v) in change.adds {
                if !positioned || id > position {
                    w.add(id, &v);
                }
            }
            for id in change.deletes {
                w.delete(id);
            }
        }
        self.publish(&w); // one write: a search sees the old state, or this one with every recorded write
        Ok(())
    }

    /// Opens a directory and reconciles it with the host's records (docs/ID-EPOCH-AND-REPLAY.md, the replay protocol; `open(dir, dim, metric, cfg,
    /// RecordSource)` of Java). The newest valid generation is read. When there is none, when it is damaged or in another format, when it belongs
    /// to another dimension, metric or index definition, or when its epoch is not the epoch of `host`, the persisted state is discarded as a whole
    /// and the tier is built from `host.all_live()` with the host's epoch (a cold index); the directory is left as it was, the next `checkpoint`
    /// replaces its contents (except after an [`Error::Unsupported`], which it returns again), and [`open_fallback_cause`](Self::open_fallback_cause)
    /// tells which case it was. Otherwise the segments and the tail are read and then: (1) every held id above `host.recovered_max()` is dropped
    /// (the host forgot the commit that wrote it, and may mint the id again), and when any row was dropped a new generation with the lowered
    /// high-water id is written before the call returns, the segments rebuilt first when one of them holds a dropped row (when either step fails,
    /// the tier goes cold); (2) every other held id for which `host.is_live` says no is hidden or removed from the tail, in memory only; (3) every
    /// live record of the host above the high-water id of the generation is added to the tail, in increasing id order, in batches of 1024. The tier
    /// is ready when the call returns. The tier holds the lock of the directory (`Error::Locked` when another holds it).
    pub fn open_records(
        dir: impl AsRef<Path>,
        dim: usize,
        metric: Metric,
        cfg: Config,
        host: &dyn RecordSource,
    ) -> Result<TieredIndex, Error> {
        Self::open_records_env(
            dir.as_ref(),
            dim,
            metric,
            cfg,
            SumOrder::jvm_default(),
            host,
            None,
        )
    }

    /// `open_records` with the summation order named.
    pub fn open_records_with(
        dir: impl AsRef<Path>,
        dim: usize,
        metric: Metric,
        cfg: Config,
        order: SumOrder,
        host: &dyn RecordSource,
    ) -> Result<TieredIndex, Error> {
        Self::open_records_env(dir.as_ref(), dim, metric, cfg, order, host, None)
    }

    /// `open_records` for a tier that runs on a host environment. A refused permit for the build of a cold index, or for the rebuild that drops
    /// ids above the recovered maximum, is [`Error::BuildRefused`].
    pub fn open_records_in(
        dir: impl AsRef<Path>,
        dim: usize,
        metric: Metric,
        cfg: Config,
        host: &dyn RecordSource,
        env: std::sync::Arc<dyn HostEnv>,
    ) -> Result<TieredIndex, Error> {
        Self::open_records_env(
            dir.as_ref(),
            dim,
            metric,
            cfg,
            SumOrder::jvm_default(),
            host,
            Some(env),
        )
    }

    /// `open_records_in` with the summation order named.
    pub fn open_records_in_with(
        dir: impl AsRef<Path>,
        dim: usize,
        metric: Metric,
        cfg: Config,
        order: SumOrder,
        host: &dyn RecordSource,
        env: std::sync::Arc<dyn HostEnv>,
    ) -> Result<TieredIndex, Error> {
        Self::open_records_env(dir.as_ref(), dim, metric, cfg, order, host, Some(env))
    }

    fn open_records_env(
        dir: &Path,
        dim: usize,
        metric: Metric,
        cfg: Config,
        order: SumOrder,
        host: &dyn RecordSource,
        env: Option<std::sync::Arc<dyn HostEnv>>,
    ) -> Result<TieredIndex, Error> {
        let epoch = host.epoch();
        check_epoch(epoch)?;
        if dim == 0 {
            return Err(Error::Argument("the dimension must be at least 1".into()));
        }
        // before anything is read; a directory that is not there yet is made by the first checkpoint
        let mut claim = if dir.is_dir() {
            Some(DirectoryLock::try_acquire(dir)?)
        } else {
            None
        };
        // a generation is read only under the lock: a directory that was not there when the lock was taken may be written by another tier now
        let read = if claim.is_some() {
            Self::read_for(dir, dim, metric, &cfg, order, env.clone(), epoch)
        } else {
            Err(Error::NoManifest(dir.to_path_buf()))
        };
        let cause = match read {
            Ok((mut from, m)) => {
                let persisted_hwm = m.hwm;
                from.persist = claim.take().map(|l| persist::Persist::opened(l, m));
                let tier = TieredIndex::start(dim, metric, cfg.clone(), order, from)?;
                match tier.reconcile(dir, host, persisted_hwm) {
                    Ok(()) => return Ok(tier),
                    Err(e) if unreadable(&e) => {
                        claim = lock(&tier.write)
                            .persist
                            .take()
                            .map(persist::Persist::into_lock);
                        e
                    }
                    Err(e) => return Err(e),
                }
            }
            Err(e) if unreadable(&e) => e,
            Err(e) => return Err(e),
        };
        // cold: the persisted state is not used. Files of a newer format are not written into, so such a tier maps nothing until it has built
        let newer = matches!(cause, Error::Unsupported(_));
        let from = Start {
            persist: claim.take().map(|l| persist::Persist::cold(l, !newer)),
            env,
            ..Start::default()
        };
        let mut tier = TieredIndex::start(dim, metric, cfg, order, from)?;
        tier.rebuild(|| Snapshot::new(NONE, host.all_live()), Some(epoch), false)?;
        tier.fallback = Some(cause);
        Ok(tier)
    }

    /// the generation of a directory for the host, or the reason it is not one that the host can use: the manifest belongs to another dimension,
    /// metric or epoch, or the files cannot be read
    fn read_for(
        dir: &Path,
        dim: usize,
        metric: Metric,
        cfg: &Config,
        order: SumOrder,
        env: Option<std::sync::Arc<dyn HostEnv>>,
        epoch: i64,
    ) -> Result<(Start, Manifest), Error> {
        if !dir.is_dir() {
            return Err(Error::NoManifest(dir.to_path_buf()));
        }
        let (m, _) = manifest::read_latest(dir)?;
        if m.dim as usize != dim || m.metric != metric {
            return Err(Error::Mismatch(format!(
                "the persisted segments were built for dim {} {:?}, not for dim {dim} {metric:?}",
                m.dim, m.metric
            )));
        }
        if m.epoch != epoch {
            return Err(Error::Mismatch(format!(
                "the persisted state belongs to epoch {}, the host is at epoch {epoch}",
                if m.epoch == NONE {
                    "none".to_string()
                } else {
                    m.epoch.to_string()
                }
            )));
        }
        Self::read_start(dir, cfg, order, env)
    }

    /// steps 5 to 7 of the replay protocol on a tier that `read_start` just made and that no other thread holds
    fn reconcile(
        &self,
        dir: &Path,
        host: &dyn RecordSource,
        persisted_high_water: i64,
    ) -> Result<(), Error> {
        // `None`, no record that the host recovered, is not a recovered maximum of `i64::MIN`: then every held id is above it
        let recovered = host.recovered_max();
        let above_recovered = |id: i64| recovered.is_none_or(|r| id > r);
        // the held ids: the tail first (a row only moves from the tail into a segment), then the rows of the segments with whether they are hidden
        let (tail_ids, seg_rows): (Vec<i64>, Vec<(i64, bool)>) = {
            let w = lock(&self.write);
            let tail = w.tail.live_rows().ids;
            let mut rows = Vec::new();
            for part in w.segs.iter() {
                let hidden = part.hidden_bits();
                for (row, &id) in part.segment.ids.iter().enumerate() {
                    rows.push((id, hidden[row >> 6] >> (row & 63) & 1 != 0));
                }
            }
            (tail, rows)
        };
        let mut dropped = false;
        let mut gone = Vec::new();
        for id in tail_ids {
            if above_recovered(id) {
                dropped = true;
                gone.push(id);
            } else if !host.is_live(id) {
                gone.push(id);
            }
        }
        for (id, hidden) in seg_rows {
            if above_recovered(id) {
                // a hidden row counts too: it must not stay in a segment under an id that the host may mint again
                dropped = true;
                gone.push(id);
            } else if !hidden && !host.is_live(id) {
                gone.push(id);
            }
        }
        if !gone.is_empty() {
            let mut w = lock(&self.write);
            for id in gone {
                w.delete(id);
            }
            self.publish(&w);
        }
        let mut above = persisted_high_water; // the one of the manifest, not of the rows in memory
        if dropped {
            // a segment that holds a dropped row is rebuilt: the row (and the rows the host deleted) is not copied into the new segment. A drop
            // from the tail alone builds nothing
            let top = lock(&self.write)
                .segs
                .iter()
                .filter_map(|s| s.segment.ids.iter().copied().max())
                .max();
            if top.is_some_and(above_recovered) {
                self.merge_now()?;
                // a merge that did not run (a deadline that was over) leaves the dropped row in its segment: no generation is written with it, and
                // the tier goes cold
                let left = lock(&self.write)
                    .segs
                    .iter()
                    .filter_map(|s| s.segment.ids.iter().copied().max())
                    .max();
                if left.is_some_and(above_recovered) {
                    return Err(Error::Mismatch(
                        "a segment still holds ids above the recovered maximum".into(),
                    ));
                }
            }
            self.checkpoint(dir)?; // the drop is durable before the tier is ready
            let w = lock(&self.write);
            above = w.high_water(&w.tail_rows());
        }
        let mut chunk = Vec::new();
        for iv in host.live_above(above) {
            chunk.push(iv);
            if chunk.len() == 1024 {
                self.apply(&Batch::new(std::mem::take(&mut chunk), Vec::new()))?;
            }
        }
        if !chunk.is_empty() {
            self.apply(&Batch::new(chunk, Vec::new()))?;
        }
        Ok(())
    }
}

#[cfg(all(test, not(any(loom, shuttle))))]
mod tests {
    use super::*;

    /// a host with a fixed set of records
    struct Fixed {
        records: Vec<IdVector>,
    }

    impl RecordSource for Fixed {
        fn epoch(&self) -> i64 {
            3
        }

        fn recovered_max(&self) -> Option<i64> {
            self.records.iter().map(|r| r.id).max()
        }

        fn is_live(&self, id: i64) -> bool {
            self.records.iter().any(|r| r.id == id)
        }

        fn live_above(&self, id: i64) -> Box<dyn Iterator<Item = IdVector> + '_> {
            Box::new(self.records.iter().filter(move |r| r.id > id).cloned())
        }

        fn all_live(&self) -> Box<dyn Iterator<Item = IdVector> + '_> {
            Box::new(self.records.iter().cloned())
        }
    }

    fn fixed(n: i64) -> Fixed {
        Fixed {
            records: (1..=n)
                .map(|id| IdVector {
                    id,
                    v: vec![id as f32, 1.0, 0.0, 0.0],
                })
                .collect(),
        }
    }

    fn cfg() -> Config {
        let mut c = Config::defaults();
        c.small_limit = 10;
        c.build_threads = 1;
        c
    }

    /// the second of two rebuilds that are called one after the other: the first holds the work lock, the second has installed its recording and
    /// waits. A write that comes then is in the second rebuild, which takes its snapshot at position 50 after the first is done
    #[test]
    #[cfg_attr(
        miri,
        ignore = "the graph build is slow under Miri; the recording is the same without it"
    )]
    fn a_write_released_while_the_rebuild_waits_for_its_turn_is_kept() {
        use std::sync::mpsc::channel;
        let host = fixed(50);
        let t = std::sync::Arc::new(TieredIndex::create(4, Metric::L2, cfg()).unwrap());
        let (started_tx, started_rx) = channel();
        let (go_tx, go_rx) = channel::<()>();
        let first = {
            let t = std::sync::Arc::clone(&t);
            std::thread::spawn(move || {
                t.rebuild_from_snapshot(
                    move || {
                        started_tx.send(()).unwrap();
                        go_rx.recv().unwrap();
                        Snapshot::new(0, Vec::new())
                    },
                    3,
                )
                .unwrap();
            })
        };
        started_rx.recv().unwrap(); // the first rebuild holds the work lock
        let records: Vec<IdVector> = host.all_live().collect();
        let second = {
            let t = std::sync::Arc::clone(&t);
            std::thread::spawn(move || t.rebuild_from_at(records, 3, 50).unwrap())
        };
        // the recording of the second call is installed: two logs are open
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while lock(&t.write).capture.len() < 2 {
            assert!(
                std::time::Instant::now() < until,
                "the second call never recorded"
            );
            std::thread::yield_now();
        }
        t.add(51, &[51.0, 1.0, 0.0, 0.0]).unwrap();
        go_tx.send(()).unwrap();
        first.join().unwrap();
        second.join().unwrap();
        assert_eq!(t.len(), 51);
        assert!(lock(&t.write).capture.is_empty());
    }

    #[test]
    fn a_panic_in_the_snapshot_source_stops_the_recording() {
        let t = TieredIndex::create(4, Metric::L2, cfg()).unwrap();
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = t.rebuild_from_snapshot(|| panic!("the host failed"), 3);
        }));
        assert!(caught.is_err());
        assert!(lock(&t.write).capture.is_empty());
        t.add(1, &[1.0, 0.0, 0.0, 0.0]).unwrap();
        assert!(
            lock(&t.write).capture.is_empty(),
            "a write is not kept for a rebuild that is gone"
        );
        assert_eq!(t.epoch(), None);
    }

    #[test]
    #[cfg_attr(miri, ignore = "files: the isolation of Miri refuses the file system")]
    fn a_cold_tier_over_files_of_a_newer_format_holds_the_lock_and_writes_nothing() {
        let dir = std::env::temp_dir().join(format!("tiervec-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let host = fixed(30);
        std::fs::create_dir_all(&dir).unwrap();
        let first = TieredIndex::open_records(&dir, 4, Metric::L2, cfg(), &host).unwrap();
        first.checkpoint(&dir).unwrap();
        drop(first);
        // the manifest of a major version that this reader does not know, with its checksum made again
        let path = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("manifest-"))
            })
            .unwrap();
        let mut raw = std::fs::read(&path).unwrap();
        raw[8..10].copy_from_slice(&99u16.to_le_bytes());
        let body = u32::from_le_bytes(raw[12..16].try_into().unwrap()) as usize;
        let crc = crate::crc32c::crc32c(&raw[..body]);
        raw[body..body + 4].copy_from_slice(&crc.to_le_bytes());
        std::fs::write(&path, &raw).unwrap();
        let listing = || {
            let mut names: Vec<_> = std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .map(|e| e.file_name())
                .collect();
            names.sort();
            names
        };
        let before = listing();

        let mut mapped = cfg();
        mapped.vector_storage = VectorStorage::Mapped;
        let t = TieredIndex::open_records(&dir, 4, Metric::L2, mapped, &host).unwrap();
        assert!(matches!(
            t.open_fallback_cause(),
            Some(Error::Unsupported(_))
        ));
        assert_eq!(t.len(), 30);
        assert_eq!(
            t.segments_mapped(),
            vec![false],
            "nothing is written into the directory"
        );
        assert!(matches!(
            TieredIndex::open_records(&dir, 4, Metric::L2, cfg(), &host),
            Err(Error::Locked(_))
        ));
        assert!(matches!(t.checkpoint(&dir), Err(Error::Unsupported(_))));
        assert!(
            matches!(
                TieredIndex::open_records(&dir, 4, Metric::L2, cfg(), &host),
                Err(Error::Locked(_))
            ),
            "a refused checkpoint keeps the lock"
        );
        assert_eq!(listing(), before);
        drop(t);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
