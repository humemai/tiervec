//! `MergeMode::Grow` in the database (issues #781 and #752): a seal grows the graph of a segment instead of making a segment of its own, and
//! writes what the growth changed (`grow/delta.rs`) and nothing else.
//!
//! Two more tables, made by the first growth, so an index that never grew a graph has the tables of the other modes, which a version without
//! them reads:
//!
//! | table | holds |
//! |---|---|
//! | `<name>_tv_base` | `(seg, img, uid, seq, bytes)`, one row for each segment that has grown: the id under which its image lies in `<name>_tv_img`, the `uid` that the segment had as that image, the number of the last delta that the image holds, and the length of the image |
//! | `<name>_tv_delta` | `(seg, seq, part, uid, bytes)`: the deltas of a segment after its image, numbered on from `seq` of its `_tv_base` row; `uid` is the one that the segment has with that delta |
//!
//! A growth is published as one delta, a new `uid` of the same segment id and the marks, in one short transaction. A handle that holds the
//! segment of an earlier `uid` applies the deltas since; any other one reads the image and all of them. When the deltas of a segment pass
//! [`DELTA_SHARE`] of its image, `maintain` writes the segment as a new image, in small transactions as a seal stages one, and a publish
//! repoints `_tv_base` to it (the `uid` stays: the segment is the same). The images and deltas that nothing names are deleted as the images
//! of merged segments are.
//!
//! A version of tiervec without these tables would answer from the image alone and miss what grew since. The first growth therefore appends
//! [`DELTAS_MARK`] to the fingerprint of the manifest, and such a version refuses to open the index and prints the mark.

use std::sync::Weak;

use super::*;
use crate::effort::grown_effort;
use crate::grow::{Added, delta};

/// why a connection that works on a grown graph reads the manifest fingerprint
const DELTAS_NEED: &str = "the fingerprint says whether the index holds deltas of a grown graph";

/// A segment is written as a new image when its deltas hold this share of the bytes of its image. It sets what the deltas and the images
/// cost against each other: each byte of delta brings about `1 / DELTA_SHARE` bytes of image writes at the compactions, the database holds up
/// to this share more than the image, and a handle that opens the index applies up to this share of the image in deltas.
pub(super) const DELTA_SHARE: f64 = 0.5;

/// what the fingerprint of an index ends with once it holds deltas (no `;` after the first one: the fingerprint is read as `;` parts)
pub(super) const DELTAS_MARK: &str = ";deltas=this index holds graph changes that this version of tiervec cannot read: open it with the version that wrote it or a newer one, or drop the index and create it again from the rows";

/// The segment that a growth is planned from, as the plan read it.
pub(super) struct GrowthBase {
    pub(super) seg: i64,
    pub(super) uid: i64,
    pub(super) segment: Arc<Segment>,
    /// its hidden rows, a bit a row
    pub(super) hidden: Vec<u64>,
}

/// What the publish of a growth writes beside what the publish of a seal does.
pub(super) struct Growth {
    /// the segment that grows and the `uid` that it had when the plan read it
    pub(super) seg: i64,
    pub(super) uid: i64,
    pub(super) delta: Vec<u8>,
    /// the ids whose rows the growth gave to other ids (`repairDeletes`): their marks go with the publish
    pub(super) gone: Vec<i64>,
}

/// A loaded segment of the cache.
pub(super) struct Cached {
    pub(super) uid: i64,
    /// the number of its last delta, 0 for none
    seq: i64,
    pub(super) segment: Arc<Segment>,
    /// the one that it replaced, while something else still holds it: a search on an older snapshot takes it back and reads no image
    older: Option<(i64, Weak<Segment>)>,
}

struct Base {
    img: i64,
    uid: i64,
    seq: i64,
}

impl SqliteIndex {
    fn sibling(&self, table: &str) -> String {
        format!("\"main\".\"{}_tv_{table}\"", self.name)
    }

    /// whether the index holds deltas, in the snapshot of the connection: the mark in the fingerprint, which the transaction that makes the
    /// two tables writes. The tables alone do not say it: a version that does not know them leaves them behind when it drops the index.
    pub(super) fn has_deltas(&self, conn: &Connection) -> Result<bool> {
        let mut st = conn.prepare_cached(&format!(
            "SELECT instr(fingerprint, ';deltas=') > 0 FROM {} WHERE k = 1",
            self.t_manifest
        ))?;
        if let Some(marked) = st.query_row([], |r| r.get::<_, Option<bool>>(0))? {
            return Ok(marked);
        }
        // An authorizer of the host reads the column as NULL. Without the table no graph has grown, and a search needs no fingerprint.
        // With it, the deltas of this index cannot be told from tables that a dropped one left behind, so neither is guessed
        let table = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 COLLATE NOCASE)",
            [format!("{}_tv_base", self.name)],
            |r| r.get::<_, bool>(0),
        )?;
        if table {
            return Err(hidden_column(&self.t_manifest, "fingerprint", DELTAS_NEED));
        }
        Ok(false)
    }

    fn base_of(&self, conn: &Connection, seg: i64) -> Result<Option<Base>> {
        let mut st = conn.prepare_cached(&format!(
            "SELECT img, uid, seq FROM {} WHERE seg = ?1",
            self.sibling("base")
        ))?;
        Ok(st
            .query_row([seg], |r| {
                Ok(Base {
                    img: r.get(0)?,
                    uid: r.get(1)?,
                    seq: r.get(2)?,
                })
            })
            .optional()?)
    }

    /// The bytes of the image that lies under the id `id`, with the chunks of codes that it names, as SQL: what `DELTA_SHARE` is a share of.
    fn image_bytes(&self, id: &str) -> String {
        format!(
            "((SELECT coalesce(sum(length(bytes)), 0) FROM {i} WHERE seg = {id}) + (SELECT coalesce(sum(length(c.bytes)), 0) FROM {r} AS r JOIN {c} AS c ON c.id = r.chunk WHERE r.seg = {id}))",
            i = self.t_img,
            r = self.t_ref,
            c = self.t_chunk
        )
    }

    /// the predicate that says of a row of `_tv_img` that nothing names it
    pub(super) fn unnamed_image(&self, conn: &Connection) -> Result<String> {
        let s = &self.t_seg;
        Ok(if self.has_deltas(conn)? {
            let b = self.sibling("base");
            format!(
                "(seg NOT IN (SELECT img FROM {b}) AND (seg NOT IN (SELECT id FROM {s}) OR seg IN (SELECT seg FROM {b})))"
            )
        } else {
            format!("seg NOT IN (SELECT id FROM {s})")
        })
    }

    /// Deletes the deltas that nothing reads: those of a segment that is gone, and those that a newer image holds. A few a transaction, as
    /// the images are deleted.
    pub(super) fn drop_deltas(&self, conn: &Connection) -> Result<()> {
        if !self.has_deltas(conn)? {
            return Ok(());
        }
        let (d, s, b) = (self.sibling("delta"), &self.t_seg, self.sibling("base"));
        let sql = format!(
            "DELETE FROM {d} WHERE rowid IN (SELECT rowid FROM {d} AS tv_delta WHERE tv_delta.seg NOT IN (SELECT id FROM {s})
               OR tv_delta.seq <= (SELECT tv_base.seq FROM {b} AS tv_base WHERE tv_base.seg = tv_delta.seg) LIMIT 4)
             AND (SELECT instance FROM {m} WHERE k = 1) = ?1",
            m = self.t_manifest
        );
        while conn.execute(&sql, [self.instance])? > 0 {}
        Ok(())
    }

    /// Takes the `_tv_base` rows of the segments in `list` out, in the publish that removes them; returns the ids of their images.
    pub(super) fn forget_bases(&self, conn: &Connection, list: &str) -> Result<Vec<i64>> {
        let base = self.sibling("base");
        let images = conn
            .prepare(&format!("SELECT img FROM {base} WHERE seg IN ({list})"))?
            .query_map([], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        conn.execute(&format!("DELETE FROM {base} WHERE seg IN ({list})"), [])?;
        Ok(images)
    }

    /// the image of segment `id` as the database holds it, without its deltas
    fn load_image(&self, conn: &Connection, img: i64) -> Result<Arc<Segment>> {
        self.image_reads.fetch_add(1, Ordering::Relaxed);
        self.parse_image(conn, img)
    }

    /// Segment `id` as it is in the snapshot of the connection, where it has `uid`: taken over from the publish that made it, or the one of
    /// the cache with the deltas since, or read from the database. It is put in `cache`, unless that holds a newer one.
    pub(super) fn load_grown(
        &self,
        conn: &Connection,
        cache: &mut HashMap<i64, Cached>,
        id: i64,
        uid: i64,
    ) -> Result<Arc<Segment>> {
        if let Some(c) = cache.get(&id) {
            if c.uid == uid {
                return Ok(Arc::clone(&c.segment));
            }
            if let Some(s) = (c.older.as_ref())
                .filter(|o| o.0 == uid)
                .and_then(|o| o.1.upgrade())
            {
                return Ok(s);
            }
        }
        let base = if self.has_deltas(conn)? {
            self.base_of(conn, id)?
        } else {
            None
        };
        let delta = self.sibling("delta");
        // the number of the last delta of this snapshot
        let last: i64 = match &base {
            Some(b) => conn.query_row(
                &format!("SELECT coalesce(max(seq), ?2) FROM {delta} WHERE seg = ?1"),
                [id, b.seq],
                |r| r.get(0),
            )?,
            None => 0,
        };
        let segment = match self.take_handed(id, uid) {
            Some(s) => s,
            None => match &base {
                None => self.load_image(conn, id)?,
                Some(b) => {
                    // the cached segment is a start when its `uid` is one that the image or a delta of this snapshot gave it
                    let mut start = None;
                    if let Some(c) = cache.get(&id)
                        && c.seq >= b.seq
                        && c.seq < last
                    {
                        let known = if c.seq == b.seq {
                            c.uid == b.uid
                        } else {
                            conn.query_row(
                                &format!("SELECT EXISTS (SELECT 1 FROM {delta} WHERE seg = ?1 AND seq = ?2 AND uid = ?3)"),
                                [id, c.seq, c.uid],
                                |r| r.get(0),
                            )?
                        };
                        if known {
                            start = Some((Arc::clone(&c.segment), c.seq, c.uid));
                        }
                    }
                    let (segment, seq, at) = match start {
                        Some(s) => s,
                        None => (self.load_image(conn, b.img)?, b.seq, b.uid),
                    };
                    self.replay(conn, id, segment, seq, at, uid)?
                }
            },
        };
        let older = cache
            .get(&id)
            .map(|c| (c.seq, c.uid, Arc::downgrade(&c.segment)));
        // what this snapshot reads replaces the entry, an older one too: a cached segment with a higher number may be one that a rollback
        // took back, which nothing would ever replace. A newer snapshot goes on from this one by the deltas since
        cache.insert(
            id,
            Cached {
                uid,
                seq: last,
                segment: Arc::clone(&segment),
                older: older.map(|o| (o.1, o.2)),
            },
        );
        Ok(segment)
    }

    /// `segment`, which has the deltas of segment `id` up to `seq` and `at` as its `uid`, with the ones after them, which give it `uid`
    fn replay(
        &self,
        conn: &Connection,
        id: i64,
        mut segment: Arc<Segment>,
        mut seq: i64,
        mut at: i64,
        uid: i64,
    ) -> Result<Arc<Segment>> {
        let mut st = conn.prepare_cached(&format!(
            "SELECT seq, uid, bytes FROM {} WHERE seg = ?1 AND seq > ?2 ORDER BY seq, part",
            self.sibling("delta")
        ))?;
        let mut rows = st.query([id, seq])?;
        let mut bytes: Vec<u8> = Vec::new();
        let mut open: Option<(i64, i64)> = None;
        // one copy of the segment takes all the deltas, one at a time
        let mut replay: Option<delta::Replay> = None;
        loop {
            let row = rows.next()?;
            let next = match &row {
                Some(r) => Some((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
                None => None,
            };
            if next.map(|n| n.0) != open.map(|o| o.0)
                && let Some((n, to)) = open
            {
                if n != seq + 1 {
                    return Err(Error::corrupt(
                        "DELTA",
                        format!("segment {id}: delta {} is missing", seq + 1),
                    )
                    .into());
                }
                let named =
                    |e: Error| Error::corrupt("DELTA", format!("segment {id}, delta {n}: {e}"));
                if replay.is_none() {
                    replay = Some(delta::Replay::new(&segment).map_err(named)?);
                }
                replay
                    .as_mut()
                    .map_or(Ok(()), |r| r.apply(&bytes).map_err(named))?;
                (seq, at) = (n, to);
                bytes.clear();
            }
            let Some(r) = row else { break };
            open = next;
            bytes.extend_from_slice(blob_of(r.get_ref(2)?)?);
        }
        if at != uid {
            return Err(Error::corrupt(
                "DELTA",
                format!("segment {id}: the deltas end at {seq} and do not reach the segment of the table"),
            )
            .into());
        }
        if let Some(r) = replay {
            segment = Arc::new(r.finish());
        }
        Ok(segment)
    }

    /// The segment that the next seal grows, when one can: the one with the most live rows among those that a graph can be grown in.
    pub(super) fn growth_base(&self, conn: &Connection) -> Result<Option<GrowthBase>> {
        if !self.cfg.grows() {
            return Ok(None);
        }
        let segments = self.segments(conn, &mut || false)?.unwrap_or_default();
        let mut best: Option<(usize, i64, Arc<Segment>, Vec<u64>)> = None;
        for (id, segment) in &segments {
            if !crate::grow::takes(segment) || !same_graph(segment, &self.cfg.graph) {
                continue;
            }
            let (hidden, dead) = self.hidden_bits(conn, *id, segment)?;
            let live = segment.info().n - dead;
            if live > 0 && best.as_ref().is_none_or(|b| live > b.0) {
                best = Some((live, *id, Arc::clone(segment), hidden));
            }
        }
        let Some((_, seg, segment, hidden)) = best else {
            return Ok(None);
        };
        let uid = conn.query_row(
            &format!("SELECT uid FROM {} WHERE id = ?1", self.t_seg),
            [seg],
            |r| r.get(0),
        )?;
        Ok(Some(GrowthBase {
            seg,
            uid,
            segment,
            hidden,
        }))
    }

    /// Grows `base` by the tail that the plan read (`stored` holds its rows), with no lock held.
    pub(super) fn plan_growth(
        &self,
        base: GrowthBase,
        rows: &[(i64, i64)],
        stored: &[f32],
        during_build: &(dyn Fn() + Sync),
    ) -> Result<(Arc<Segment>, Growth)> {
        let GrowthBase {
            seg,
            uid,
            segment,
            mut hidden,
        } = base;
        let added: Vec<Added<'_>> = rows
            .iter()
            .zip(stored.chunks_exact(self.dim))
            .map(|(&(id, ver), v)| (id, ver as u64, v))
            .collect();
        // a row of the tail that the segment holds is replaced, whether or not a mark says so (a write that a rollback undid leaves none)
        for &(id, _) in rows {
            if let Some(r) = segment.row_of(id) {
                hidden[r >> 6] |= 1 << (r & 63);
            }
        }
        let ef = self.cfg.graph.ef_construction as usize;
        let (mut grown, taken) = segment
            .grow(
                &added,
                &hidden,
                ef,
                None,
                self.cfg.graph.pruned() as usize,
                self.cfg.repair_deletes,
                &|_| {
                    during_build();
                    self.build_tick()
                },
            )
            .map_err(|e| match e {
                crate::error::Error::Closed => SqliteError::Stopped,
                e => e.into(),
            })?;
        grown_effort(
            &mut grown,
            segment.info(),
            (taken.len(), added.len()),
            self.cfg.build_threads as usize,
            &self.latched("build"),
        )
        .map_err(|e| match e {
            crate::error::Error::Closed => SqliteError::Stopped,
            e => e.into(),
        })?;
        let delta = delta::encode(&segment, &grown, &taken)?;
        let gone = delta::moved(&segment, &grown, &taken)
            .map(|r| segment.ids[r])
            .collect();
        Ok((
            Arc::new(grown),
            Growth {
                seg,
                uid,
                delta,
                gone,
            },
        ))
    }

    /// In the publish of a growth: whether the segment is still the one that the plan grew.
    pub(super) fn growth_current(&self, conn: &Connection, growth: &Growth) -> Result<bool> {
        Ok(conn.query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM {} WHERE id = ?1 AND uid = ?2)",
                self.t_seg
            ),
            [growth.seg, growth.uid],
            |r| r.get(0),
        )?)
    }

    /// In the publish of a growth: the delta, the new `uid` and row count of the segment, and no mark on the rows that hold the new vectors.
    /// Returns the `uid`; `None` when a statement changed nothing (a host trigger), and the publish is refused.
    pub(super) fn write_growth(
        &self,
        conn: &Connection,
        growth: &Growth,
        rows: &[(i64, i64)],
        n: usize,
    ) -> Result<Option<i64>> {
        let seg = growth.seg;
        let (base, delta) = (self.sibling("base"), self.sibling("delta"));
        if !self.has_deltas(conn)? {
            require_readable(conn, &self.t_manifest, "fingerprint", DELTAS_NEED)?;
            // tables without the mark are those of an index that is gone
            conn.execute_batch(&format!(
                "DROP TABLE IF EXISTS {base};
                 DROP TABLE IF EXISTS {delta};
                 CREATE TABLE {base} (seg INTEGER PRIMARY KEY, img INTEGER NOT NULL, uid INTEGER NOT NULL, seq INTEGER NOT NULL, bytes INTEGER NOT NULL);
                 CREATE TABLE {delta} (seg INTEGER NOT NULL, seq INTEGER NOT NULL, part INTEGER NOT NULL, uid INTEGER NOT NULL, bytes BLOB NOT NULL, PRIMARY KEY (seg, seq, part));"
            ))?;
            conn.execute(
                &format!(
                    "UPDATE {} SET fingerprint = fingerprint || ?1 WHERE k = 1",
                    self.t_manifest
                ),
                [DELTAS_MARK],
            )?;
        }
        conn.execute(
            &format!(
                "INSERT OR IGNORE INTO {base} (seg, img, uid, seq, bytes) VALUES (?1, ?1, ?2, 0,
                   {})",
                self.image_bytes("?1")
            ),
            [seg, growth.uid],
        )?;
        let seq: i64 = conn.query_row(
            &format!(
                "SELECT max(coalesce((SELECT max(seq) FROM {delta} WHERE seg = ?1), 0), (SELECT seq FROM {base} WHERE seg = ?1)) + 1"
            ),
            [seg],
            |r| r.get(0),
        )?;
        let uid: Option<i64> = conn
            .query_row(
                &format!(
                    "UPDATE {} SET uid = random(), n = ?1 WHERE id = ?2 RETURNING uid",
                    self.t_seg
                ),
                params![n as i64, seg],
                |r| r.get(0),
            )
            .optional()?;
        let Some(uid) = uid else {
            return Ok(None);
        };
        let limit = conn.limit(Limit::SQLITE_LIMIT_LENGTH)?.max(2) as usize;
        let mut put = conn.prepare_cached(&format!(
            "INSERT INTO {delta} (seg, seq, part, uid, bytes) VALUES (?1, ?2, ?3, ?4, ?5)"
        ))?;
        for (part, bytes) in growth.delta.chunks(STAGE_BYTES.min(limit / 2)).enumerate() {
            if put.execute(params![seg, seq, part as i64, uid, bytes])? != 1 {
                return Ok(None);
            }
            kill_point!("grow.delta_part.{part}");
        }
        let mut unmark = conn.prepare_cached(&format!(
            "DELETE FROM {} WHERE seg = ?1 AND id = ?2",
            self.t_del
        ))?;
        for &(id, _) in rows {
            unmark.execute([seg, id])?;
        }
        // the segment no longer holds these ids, so their marks would stay until a merge
        for &id in &growth.gone {
            unmark.execute([seg, id])?;
        }
        Ok(Some(uid))
    }

    /// Writes a segment whose deltas have passed [`DELTA_SHARE`] of its image as a new image, and repoints it there. True when it did. Call
    /// it outside a transaction; `maintain` does. Writes and searches go on beside it: the image is staged in small transactions, and the
    /// publish changes one row.
    pub fn compact_deltas(&self, conn: &Connection) -> Result<bool> {
        self.compact_deltas_observed(conn, &|| {})
    }

    /// [`SqliteIndex::compact_deltas`] with a call between the staging of the image and its publish, for the tests.
    #[doc(hidden)]
    pub fn compact_deltas_observed(
        &self,
        conn: &Connection,
        staged_now: &dyn Fn(),
    ) -> Result<bool> {
        if !conn.is_autocommit() {
            return Err(Error::Argument(
                "a compaction is staged in transactions of its own: call it outside a transaction"
                    .into(),
            )
            .into());
        }
        let found = reading(conn, || {
            self.check_instance(conn)?;
            if !self.has_deltas(conn)? {
                return Ok(None);
            }
            let due: Option<i64> = conn
                .query_row(
                    &format!(
                        "SELECT b.seg FROM {b} AS b JOIN {s} AS s ON s.id = b.seg
                         WHERE (SELECT coalesce(sum(length(d.bytes)), 0) FROM {d} AS d WHERE d.seg = b.seg AND d.seq > b.seq) >= ?1 * b.bytes
                         LIMIT 1",
                        b = self.sibling("base"),
                        d = self.sibling("delta"),
                        s = self.t_seg
                    ),
                    [DELTA_SHARE],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(seg) = due else {
                return Ok(None);
            };
            let segments = self.segments(conn, &mut || false)?.unwrap_or_default();
            let Some((_, segment)) = segments.into_iter().find(|s| s.0 == seg) else {
                return Ok(None);
            };
            let (uid, seq): (i64, i64) = conn.query_row(
                &format!(
                    "SELECT uid, (SELECT max(seq) FROM {} WHERE seg = ?1) FROM {} WHERE id = ?1",
                    self.sibling("delta"),
                    self.t_seg
                ),
                [seg],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            Ok(Some((seg, uid, seq, segment)))
        })?;
        let Some((seg, uid, seq, segment)) = found else {
            return Ok(false);
        };
        self.check_stop("compact")?;
        let _no_checkpoint = NoAutoCheckpoint::new(conn)?;
        let (img, live) = self.begin_stage(conn, 1)?;
        kill_point!("rebase.reserved");
        let written = self.write_parts(conn, img, &segment, STAGE_BYTES, Some(&mut 0), "rebase")?;
        let staged = Staged {
            seg: img,
            written,
            _live: live,
        };
        kill_point!("rebase.staged");
        staged_now();
        self.checkpoint_wal(conn)?;
        let mut old = None;
        let done = atomically_unless(conn, || {
            self.check_instance(conn)?;
            // the staged image is the segment as delta `seq` left it. Growths since then do not matter, their deltas apply on it; what
            // refuses it is a segment that is gone, or an image that already holds as much
            let same: bool = conn.query_row(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM {d} AS d JOIN {b} AS b ON b.seg = d.seg JOIN {s} AS s ON s.id = d.seg
                     WHERE d.seg = ?1 AND d.seq = ?2 AND d.uid = ?3 AND b.seq < ?2)",
                    d = self.sibling("delta"),
                    b = self.sibling("base"),
                    s = self.t_seg
                ),
                [seg, seq, uid],
                |r| r.get(0),
            )?;
            if !same || !self.staged_intact(conn, &staged)? {
                return Ok(false);
            }
            old = self.base_of(conn, seg)?.map(|b| b.img);
            let moved = conn.execute(
                &format!(
                    "UPDATE {} SET img = ?1, uid = ?2, seq = ?3, bytes = {} WHERE seg = ?4",
                    self.sibling("base"),
                    self.image_bytes("?1")
                ),
                params![img, uid, seq, seg],
            )?;
            kill_point!("rebase.repointed");
            Ok(moved == 1)
        })?;
        drop(staged);
        if !done {
            return Ok(false);
        }
        kill_point!("rebase.published");
        if let Some(old) = old {
            self.clean_after_merge(conn, &[old]);
        }
        self.drop_deltas(conn)?;
        Ok(true)
    }
}
