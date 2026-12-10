//! `rebuild_from` and `open_records`: the tier is built from the host's records, and an open with a record source reconciles a persisted
//! generation with them (docs/ID-EPOCH-AND-REPLAY.md; `rebuildFrom` and `open(dir, dim, metric, cfg, RecordSource)` of the Java `TieredIndex`).
//!
//! A rebuild starts to record the writes it accepts, then asks the host for the snapshot, builds off the write lock, and at the swap applies the
//! recorded writes to the rebuilt state in arrival order (adds at or below the snapshot position excepted, the snapshot holds them), publishes it as
//! one view and stops recording. A seal or a merge does not run meanwhile (the work lock), so the old tail grows and writes go on against the old state,
//! which serves searches until the swap.
//!
//! Differences from Java, on purpose. The one-argument `rebuild_from` takes no write lock for the whole build as Java does: it is the snapshot form with
//! no position, so a write that arrives meanwhile is recorded and applied after the swap, which is what Java's blocked writer would have done after the
//! build. A rebuild reads its records into memory whole, also with `VectorStorage::Mapped` (Java reads and writes one segment of records at a time
//! there), and builds the segments written to files as a seal does.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use super::*;
use crate::host::RecordSource;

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
        self.rebuild(move || Snapshot::new(NONE, records), None)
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
        self.rebuild(source, Some(epoch))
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

    fn rebuild<'a>(
        &self,
        source: impl FnOnce() -> Snapshot<'a>,
        epoch: Option<i64>,
    ) -> Result<(), Error> {
        let turn = self.lock_work();
        {
            let mut w = lock(&self.write);
            self.check_open()?;
            w.capture = Some(Vec::new());
        }
        let result = self.rebuild_recording(source, epoch);
        lock(&self.write).capture = None; // a failed rebuild stops recording too
        drop(turn); // the maintenance after a write takes the work lock
        result?;
        self.after_write(false);
        Ok(())
    }

    /// under the work lock, with the recording on: reads the snapshot, builds off the write lock, and swaps
    fn rebuild_recording<'a>(
        &self,
        source: impl FnOnce() -> Snapshot<'a>,
        epoch: Option<i64>,
    ) -> Result<(), Error> {
        let snapshot = source();
        let position = snapshot.position;
        // one row per id, in the order of its first appearance and with its last vector, in stored form
        let mut at: HashMap<i64, usize> = HashMap::new();
        let mut rows: Vec<(i64, Vec<f32>)> = Vec::new();
        for iv in snapshot.records {
            self.check_dim(&iv.v)?;
            let stored = stored_form(&self.kernel, self.metric, &iv.v);
            match at.entry(iv.id) {
                Entry::Occupied(e) => rows[*e.get()].1 = stored,
                Entry::Vacant(e) => {
                    e.insert(rows.len());
                    rows.push((iv.id, stored));
                }
            }
        }
        drop(at);
        let n = rows.len();
        let mut built: Vec<Built> = Vec::new();
        if n > 0 && n >= self.fixed.small_limit as usize {
            let (cfg, how, permit, base) = {
                let mut w = lock(&self.write);
                self.check_open()?;
                let how = self.layout_of(&w);
                let pinned = self.pinned(&w.cfg, how);
                let input = 4 * self.dim as u64 * n as u64; // the rows that the build reads, beside the old state that is held until the swap
                if Self::automatic(&pinned) {
                    // the old state, the input and the smallest layout of the new one have to fit in the budget
                    let needed =
                        Self::held_by(&w) + input + self.smallest_bytes(&w, n as u64, true);
                    let room = self.memory_budget();
                    if needed > room {
                        return Err(Error::BuildRefused {
                            what: format!("a rebuild of {n} rows"),
                            needed,
                            room,
                        });
                    }
                }
                let extra = self.estimate_in(n, &pinned, how) + input;
                let permit = self.permit(BuildKind::Rebuild, extra, "a rebuild", n)?;
                // the versions of the rows are taken now, below those of the writes that are recorded from here on and applied at the swap
                let base = w.counter;
                w.counter += n as u64;
                (pinned, how, permit, base)
            };
            let refs: Vec<RowRef<'_>> = rows
                .iter()
                .enumerate()
                .map(|(i, (id, v))| (*id, base + 1 + i as u64, v.as_slice()))
                .collect();
            built = self.build_segments(&refs, &cfg, how, 0)?;
            drop(permit);
        }
        // the swap, under the write lock
        let mut w = lock(&self.write);
        self.check_open()?;
        let mut tail = TailWriter::new(self.dim);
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
        for change in w.capture.take().unwrap_or_default() {
            for (id, v) in change.adds {
                if id > position {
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
        let read = Self::read_for(dir, dim, metric, &cfg, order, env.clone(), epoch);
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
            persist: claim.take().filter(|_| !newer).map(persist::Persist::cold),
            env,
            ..Start::default()
        };
        let mut tier = TieredIndex::start(dim, metric, cfg, order, from)?;
        tier.rebuild(|| Snapshot::new(NONE, host.all_live()), Some(epoch))?;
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
        let recovered = host.recovered_max().unwrap_or(NONE);
        // the held ids: the tail first (a row only moves from the tail into a segment), then the rows of the segments with whether they are hidden
        let (tail_ids, seg_rows): (Vec<i64>, Vec<(i64, bool)>) = {
            let w = lock(&self.write);
            let tail = w.tail.live_rows().into_iter().map(|r| r.0).collect();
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
            if id > recovered {
                dropped = true;
                gone.push(id);
            } else if !host.is_live(id) {
                gone.push(id);
            }
        }
        for (id, hidden) in seg_rows {
            if id > recovered {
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
            if top.is_some_and(|t| t > recovered) {
                self.merge_now()?;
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
