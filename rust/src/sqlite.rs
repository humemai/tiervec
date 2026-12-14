//! The SQLite adapter (issue #499): an index whose segments and whose state live in tables of the host's database file, and change only
//! through the host's transactions.
//!
//! Every call takes the host's `rusqlite::Connection` (a `Transaction` derefs to one), so a write made inside the host's transaction is
//! part of it: a rollback takes the index change with it, a commit makes it durable with the rows, and there is no file beside the database.
//! A search reads the connection's own snapshot, so it sees the rows of its own open transaction and not those that another connection has
//! not committed. The segment bytes are those of `docs/SEGMENT-FORMAT.md`, the same image that `Segment::write` writes as a file, so the
//! core (the graph build, the search, the merge of the hit lists) is the one that every other host uses.
//!
//! Per index `<name>`, four tables (the design of #499):
//!
//! | table | holds |
//! |---|---|
//! | `<name>_tv_manifest` | one row: the fingerprint of the definition, `version` (changes at each publish), `next_seg` |
//! | `<name>_tv_seg` | one row per immutable segment: its id, a random `uid` (an id repeats after a rollback, a `uid` does not), its row count, and the image |
//! | `<name>_tv_del` | `(seg, id)`: a copy of `id` in segment `seg` that a later delete or update hides |
//! | `<name>_tv_vec` | `(id, v, seg, ver)`: the live vector of each id, `ver` random at each write (a counter would repeat after a rollback), `seg` 0 while it is in the tail (searched exactly), else the segment that holds it |
//!
//! The tail is the rows with `seg = 0`. A seal is two steps so that the graph is built with no write lock held: [`SqliteIndex::prepare_seal`]
//! reads (any snapshot) and builds, and [`SqliteIndex::publish`] writes the segment in one short step that is refused when the manifest
//! `version` is no longer the one that the plan read.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, params};

use crate::build::{GraphBuilder, Pace};
use crate::config::Config;
use crate::context::Freshness;
use crate::error::Error;
use crate::flat::FlatIndex;
use crate::graph::{Hidden, Hit, Scratch, SearchParams};
use crate::index::{Source, cancelled, merge, search_sources};
use crate::kernel::{Kernel, SumOrder};
use crate::segment::{Metric, Segment};
use crate::view::stored_form;
use crate::writer::built_image;

/// Why a call of the adapter failed: the library, or SQLite.
#[derive(Debug)]
pub enum SqliteError {
    Tiervec(Error),
    Sqlite(rusqlite::Error),
}

impl fmt::Display for SqliteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SqliteError::Tiervec(e) => write!(f, "{e}"),
            SqliteError::Sqlite(e) => write!(f, "sqlite: {e}"),
        }
    }
}

impl std::error::Error for SqliteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            SqliteError::Tiervec(e) => Some(e),
            SqliteError::Sqlite(e) => Some(e),
        }
    }
}

impl From<Error> for SqliteError {
    fn from(e: Error) -> Self {
        SqliteError::Tiervec(e)
    }
}

impl From<rusqlite::Error> for SqliteError {
    fn from(e: rusqlite::Error) -> Self {
        SqliteError::Sqlite(e)
    }
}

type Result<T> = std::result::Result<T, SqliteError>;

fn metric_code(m: Metric) -> i64 {
    match m {
        Metric::Cosine => 0,
        Metric::Dot => 1,
        Metric::L2 => 2,
    }
}

fn metric_of(code: i64) -> Result<Metric> {
    match code {
        0 => Ok(Metric::Cosine),
        1 => Ok(Metric::Dot),
        2 => Ok(Metric::L2),
        _ => Err(Error::corrupt("MANIFEST", format!("unknown metric code {code}")).into()),
    }
}

fn vector_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn vector_of(bytes: &[u8], dim: usize) -> Result<Vec<f32>> {
    if bytes.len() != dim * 4 {
        return Err(Error::corrupt(
            "VEC",
            format!("a stored vector has {} bytes, not {}", bytes.len(), dim * 4),
        )
        .into());
    }
    let (words, _) = bytes.as_chunks::<4>();
    Ok(words.iter().map(|b| f32::from_le_bytes(*b)).collect())
}

/// Runs `body` inside a savepoint: its writes stand together or not at all, whether the connection is in a transaction of the host or not.
fn atomically<T>(conn: &Connection, body: impl FnOnce() -> Result<T>) -> Result<T> {
    // the SAVEPOINT of an idle connection opens a transaction that only a commit or a ROLLBACK ends: `ROLLBACK TO` keeps it open
    let owns_transaction = conn.is_autocommit();
    conn.execute_batch("SAVEPOINT tv_atomic")?;
    let abandon = || {
        // a failure of the cleanup itself leaves the rest to the host; the first error is the one to report
        let _ = if owns_transaction {
            conn.execute_batch("ROLLBACK")
        } else {
            conn.execute_batch("ROLLBACK TO tv_atomic; RELEASE tv_atomic")
        };
    };
    match body() {
        Ok(value) => match conn.execute_batch("RELEASE tv_atomic") {
            Ok(()) => Ok(value),
            // a release can fail (SQLITE_BUSY in rollback-journal mode) and leaves the savepoint, and the transaction it opened, in place
            Err(e) => {
                abandon();
                Err(e.into())
            }
        },
        Err(e) => {
            abandon();
            Err(e)
        }
    }
}

/// What `prepare_seal` built: the tail as of the snapshot it read, as one segment image. Hand it to [`SqliteIndex::publish`].
pub struct SealPlan {
    /// the vector table of the index that built it: a plan is published to that index only
    source: String,
    version: i64,
    /// `(id, ver)` of each row of the image, in row order
    rows: Vec<(i64, i64)>,
    image: Vec<u8>,
}

impl SealPlan {
    /// the number of rows of the segment
    pub fn rows(&self) -> usize {
        self.rows.len()
    }
}

/// the segments of a snapshot with their ids, newest first
type Loaded = Vec<(i64, Arc<Segment>)>;

/// A tiervec index stored in the tables of a SQLite database. The handle holds no connection and no lock: the segments that it has read
/// are cached by id and `uid` (a segment is immutable), and every call checks the cache against the table of the connection that it is given.
pub struct SqliteIndex {
    t_manifest: String,
    t_seg: String,
    t_del: String,
    t_vec: String,
    dim: usize,
    metric: Metric,
    cfg: Config,
    kernel: Kernel,
    order: SumOrder,
    cache: Mutex<HashMap<i64, (i64, Arc<Segment>)>>,
}

fn table_names(name: &str) -> Result<[String; 4]> {
    let ok = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok {
        return Err(Error::Argument(format!(
            "the index name `{name}` must be letters, digits and underscores, and not start with a digit"
        ))
        .into());
    }
    Ok([
        format!("\"{name}_tv_manifest\""),
        format!("\"{name}_tv_seg\""),
        format!("\"{name}_tv_del\""),
        format!("\"{name}_tv_vec\""),
    ])
}

impl SqliteIndex {
    fn handle(name: &str, dim: usize, metric: Metric, cfg: Config) -> Result<SqliteIndex> {
        let [t_manifest, t_seg, t_del, t_vec] = table_names(name)?;
        let order = SumOrder::jvm_default();
        Ok(SqliteIndex {
            t_manifest,
            t_seg,
            t_del,
            t_vec,
            dim,
            metric,
            cfg,
            kernel: Kernel::of(order),
            order,
            cache: Mutex::new(HashMap::new()),
        })
    }

    /// Makes the tables of a new index, in one savepoint, and refuses a name that has an index already.
    pub fn create(
        conn: &Connection,
        name: &str,
        dim: usize,
        metric: Metric,
        cfg: Config,
    ) -> Result<SqliteIndex> {
        cfg.validate()?;
        let fingerprint = cfg.fingerprint(dim, metric)?;
        // the same bounds as the flat index, so a dimension that the file format cannot hold is refused here and not at the first seal
        FlatIndex::new(dim, metric)?;
        let ix = SqliteIndex::handle(name, dim, metric, cfg)?;
        let vec_seg_index = format!("\"{name}_tv_vec_seg\"");
        atomically(conn, || {
            conn.execute_batch(&format!(
                "CREATE TABLE {m} (k INTEGER PRIMARY KEY CHECK (k = 1), fingerprint TEXT NOT NULL, dim INTEGER NOT NULL, metric INTEGER NOT NULL,
                    version INTEGER NOT NULL, next_seg INTEGER NOT NULL);
                 CREATE TABLE {s} (id INTEGER PRIMARY KEY, uid INTEGER NOT NULL, n INTEGER NOT NULL, image BLOB NOT NULL);
                 CREATE TABLE {d} (seg INTEGER NOT NULL, id INTEGER NOT NULL, PRIMARY KEY (seg, id)) WITHOUT ROWID;
                 CREATE TABLE {v} (id INTEGER PRIMARY KEY, v BLOB NOT NULL, seg INTEGER NOT NULL, ver INTEGER NOT NULL);
                 CREATE INDEX {vi} ON {v} (seg);",
                m = ix.t_manifest,
                s = ix.t_seg,
                d = ix.t_del,
                v = ix.t_vec,
                vi = vec_seg_index,
            ))?;
            conn.execute(
                &format!("INSERT INTO {} VALUES (1, ?1, ?2, ?3, 0, 1)", ix.t_manifest),
                params![fingerprint.text, dim as i64, metric_code(metric)],
            )?;
            Ok(())
        })?;
        Ok(ix)
    }

    /// Opens an index that exists. `cfg` must describe the same graph as the one that made it (`Error::Mismatch` otherwise), as `open` of the
    /// directory layout does.
    pub fn open(conn: &Connection, name: &str, cfg: Config) -> Result<SqliteIndex> {
        cfg.validate()?;
        let [t_manifest, ..] = table_names(name)?;
        let row = conn
            .query_row(
                &format!("SELECT fingerprint, dim, metric FROM {t_manifest} WHERE k = 1"),
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((stored, dim, code)) = row else {
            return Err(Error::Argument(format!("the index `{name}` has no manifest row")).into());
        };
        let metric = metric_of(code)?;
        let dim = usize::try_from(dim)
            .map_err(|_| Error::corrupt("MANIFEST", "the dimension is negative"))?;
        let wanted = cfg.fingerprint(dim, metric)?;
        if wanted.text != stored {
            return Err(Error::Mismatch(format!(
                "the index `{name}` was made with `{stored}`, not `{}`",
                wanted.text
            ))
            .into());
        }
        SqliteIndex::handle(name, dim, metric, cfg)
    }

    /// Drops the tables of an index, in one savepoint.
    pub fn drop_index(conn: &Connection, name: &str) -> Result<()> {
        let tables = table_names(name)?;
        atomically(conn, || {
            for t in tables.iter().rev() {
                conn.execute_batch(&format!("DROP TABLE IF EXISTS {t}"))?;
            }
            Ok(())
        })
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn metric(&self) -> Metric {
        self.metric
    }

    /// the live vectors, the rows of the open transaction included
    pub fn len(&self, conn: &Connection) -> Result<usize> {
        let n: i64 = conn.query_row(&format!("SELECT count(*) FROM {}", self.t_vec), [], |r| {
            r.get(0)
        })?;
        Ok(n as usize)
    }

    pub fn is_empty(&self, conn: &Connection) -> Result<bool> {
        Ok(self.len(conn)? == 0)
    }

    /// the live vectors that no segment holds yet
    pub fn tail_rows(&self, conn: &Connection) -> Result<usize> {
        let n: i64 = conn.query_row(
            &format!("SELECT count(*) FROM {} WHERE seg = 0", self.t_vec),
            [],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    pub fn segment_count(&self, conn: &Connection) -> Result<usize> {
        let n: i64 = conn.query_row(&format!("SELECT count(*) FROM {}", self.t_seg), [], |r| {
            r.get(0)
        })?;
        Ok(n as usize)
    }

    /// Adds a vector, or replaces the one of this id. Part of the connection's transaction, if it has one.
    pub fn add(&self, conn: &Connection, id: i64, v: &[f32]) -> Result<()> {
        if v.len() != self.dim {
            return Err(Error::Argument(format!("dim {} != {}", v.len(), self.dim)).into());
        }
        if v.iter().any(|x| !x.is_finite()) {
            return Err(Error::Argument("a vector holds a NaN or an infinity".into()).into());
        }
        atomically(conn, || {
            let old: Option<i64> = conn
                .query_row(
                    &format!("SELECT seg FROM {} WHERE id = ?1", self.t_vec),
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            conn.execute(
                &format!(
                    "INSERT INTO {} (id, v, seg, ver) VALUES (?1, ?2, 0, random())
                     ON CONFLICT (id) DO UPDATE SET v = excluded.v, seg = 0, ver = excluded.ver",
                    self.t_vec
                ),
                params![id, vector_bytes(v)],
            )?;
            if let Some(seg) = old.filter(|&s| s > 0) {
                self.hide(conn, seg, id)?;
            }
            Ok(())
        })
    }

    /// Deletes the vector of an id; false when there was none.
    pub fn delete(&self, conn: &Connection, id: i64) -> Result<bool> {
        atomically(conn, || {
            let old: Option<i64> = conn
                .query_row(
                    &format!("DELETE FROM {} WHERE id = ?1 RETURNING seg", self.t_vec),
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            match old {
                None => Ok(false),
                Some(seg) => {
                    if seg > 0 {
                        self.hide(conn, seg, id)?;
                    }
                    Ok(true)
                }
            }
        })
    }

    fn hide(&self, conn: &Connection, seg: i64, id: i64) -> Result<()> {
        conn.execute(
            &format!(
                "INSERT OR IGNORE INTO {} (seg, id) VALUES (?1, ?2)",
                self.t_del
            ),
            [seg, id],
        )?;
        Ok(())
    }

    fn manifest_version(&self, conn: &Connection) -> Result<i64> {
        Ok(conn.query_row(
            &format!("SELECT version FROM {} WHERE k = 1", self.t_manifest),
            [],
            |r| r.get(0),
        )?)
    }

    /// Builds one segment from the tail that the connection's snapshot holds, and writes nothing. It needs no write lock and may run on
    /// its own connection while others write. `None` when the tail is empty.
    pub fn prepare_seal(&self, conn: &Connection) -> Result<Option<SealPlan>> {
        let version = self.manifest_version(conn)?;
        let mut rows = Vec::new();
        let mut stored: Vec<Vec<f32>> = Vec::new();
        {
            let mut st = conn.prepare(&format!(
                "SELECT id, ver, v FROM {} WHERE seg = 0 ORDER BY id",
                self.t_vec
            ))?;
            let mut it = st.query([])?;
            while let Some(r) = it.next()? {
                rows.push((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?));
                let v = vector_of(&r.get::<_, Vec<u8>>(2)?, self.dim)?;
                stored.push(stored_form(&self.kernel, self.metric, &v));
            }
        }
        if rows.is_empty() {
            return Ok(None);
        }
        let graph = self.cfg.graph;
        let mut builder = GraphBuilder::new(self.dim, self.metric, self.kernel, &graph)?;
        builder.add_many(
            rows.len(),
            &|i| (rows[i].0, stored[i].as_slice()),
            // as the seal of a tier does (`seal_now` passes false): the build normalizes a stored row once more, so the graph is the one that
            // the in-memory tier builds from the same rows
            false,
            self.cfg.build_threads as usize,
            &mut Pace::new(),
            &|_, _| Ok(()),
        )?;
        let vers: Vec<i64> = rows.iter().map(|r| r.1).collect();
        // the builder keeps the rows in the order in which they were added, which is the order of `rows`
        let image = built_image(builder.finish(), self.dim, self.metric, graph, &vers);
        Ok(Some(SealPlan {
            source: self.t_vec.clone(),
            version,
            rows,
            image,
        }))
    }

    /// Publishes a plan in one savepoint: the segment row, the new `version`, and the rows that the segment now holds. False, with nothing
    /// changed, when the manifest `version` is not the one that the plan read (another publish came first): prepare again.
    pub fn publish(&self, conn: &Connection, plan: &SealPlan) -> Result<bool> {
        if plan.source != self.t_vec {
            return Err(Error::Argument(format!(
                "a plan of the index with the vector table {} cannot be published to the one with {}",
                plan.source, self.t_vec
            ))
            .into());
        }
        atomically(conn, || {
            if self.manifest_version(conn)? != plan.version {
                return Ok(false);
            }
            let seg: i64 = conn.query_row(
                &format!(
                    "UPDATE {} SET next_seg = next_seg + 1, version = version + 1 WHERE k = 1 RETURNING next_seg - 1",
                    self.t_manifest
                ),
                [],
                |r| r.get(0),
            )?;
            conn.execute(
                &format!(
                    "INSERT INTO {} (id, uid, n, image) VALUES (?1, random(), ?2, ?3)",
                    self.t_seg
                ),
                params![seg, plan.rows.len() as i64, plan.image],
            )?;
            let mut take = conn.prepare(&format!(
                "UPDATE {} SET seg = ?1 WHERE id = ?2 AND ver = ?3 AND seg = 0",
                self.t_vec
            ))?;
            for &(id, ver) in &plan.rows {
                // a row that was changed or deleted since the plan read it is not held by the segment: its copy there is hidden
                if take.execute(params![seg, id, ver])? == 0 {
                    self.hide(conn, seg, id)?;
                }
            }
            Ok(true)
        })
    }

    /// Seals the tail into a segment (`prepare_seal` and `publish`, on this connection). False when the tail is empty.
    pub fn seal(&self, conn: &Connection) -> Result<bool> {
        match self.prepare_seal(conn)? {
            Some(plan) => self.publish(conn, &plan),
            None => Ok(false),
        }
    }

    /// the segments of the table as of the connection's snapshot, newest first, loaded once each. `stop` is asked before each image read
    /// (a cached segment is not read); `None` when it said true.
    fn segments(
        &self,
        conn: &Connection,
        stop: &mut dyn FnMut() -> bool,
    ) -> Result<Option<Loaded>> {
        let ids: Vec<(i64, i64)> = {
            let mut st = conn.prepare(&format!(
                "SELECT id, uid FROM {} ORDER BY id DESC",
                self.t_seg
            ))?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<std::result::Result<_, _>>()?
        };
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        cache.retain(|id, (uid, _)| ids.contains(&(*id, *uid)));
        let mut out = Vec::with_capacity(ids.len());
        for (id, uid) in ids {
            let segment = match cache.get(&id) {
                Some((_, s)) => Arc::clone(s),
                None => {
                    if stop() {
                        return Ok(None);
                    }
                    let image: Vec<u8> = conn.query_row(
                        &format!("SELECT image FROM {} WHERE id = ?1", self.t_seg),
                        [id],
                        |r| r.get(0),
                    )?;
                    let s = Arc::new(Segment::from_image(
                        image,
                        std::path::Path::new(&format!("<segment {id} of the database>")),
                        self.order,
                    )?);
                    cache.insert(id, (uid, Arc::clone(&s)));
                    s
                }
            };
            out.push((id, segment));
        }
        Ok(Some(out))
    }

    /// the rows of a segment that a delete or an update hid, as a bit set
    fn hidden_bits(
        &self,
        conn: &Connection,
        seg: i64,
        segment: &Segment,
    ) -> Result<(Vec<u64>, usize)> {
        let mut bits = vec![0u64; segment.info().n.div_ceil(64)];
        let mut count = 0;
        let mut st = conn.prepare(&format!("SELECT id FROM {} WHERE seg = ?1", self.t_del))?;
        let mut it = st.query([seg])?;
        while let Some(r) = it.next()? {
            if let Some(row) = segment.row_of(r.get(0)?) {
                if bits[row >> 6] >> (row & 63) & 1 == 0 {
                    count += 1;
                }
                bits[row >> 6] |= 1 << (row & 63);
            }
        }
        Ok((bits, count))
    }

    /// The top `k` of the segments and the tail, best first. The tail is scanned exactly, so a row is found at once, in the transaction that
    /// wrote it.
    pub fn search(
        &self,
        conn: &Connection,
        query: &[f32],
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
    ) -> Result<Vec<Hit>> {
        params.check(query, self.dim)?;
        if params.k == 0 {
            return Ok(Vec::new());
        }
        let ef = params.ef.max(params.k);
        scratch.poll_reset();
        if scratch.poll_now(params.context) {
            return Err(cancelled(Vec::new(), params).into());
        }
        let mut lists = Vec::new();
        // the reads of the tail, the segments and the tombstones share one snapshot: a commit of another connection between them could hide
        // a segment row whose replacement the tail read missed
        let (segments, hidden) = atomically(conn, || {
            // the tail first, as the view of a tier does
            if params.freshness == Freshness::Fresh {
                let tail = FlatIndex::new(self.dim, self.metric)?;
                let mut st =
                    conn.prepare(&format!("SELECT id, v FROM {} WHERE seg = 0", self.t_vec))?;
                let mut it = st.query([])?;
                while let Some(r) = it.next()? {
                    if scratch.poll_before(params.context, 1) {
                        return Err(cancelled(Vec::new(), params).into());
                    }
                    tail.add(r.get(0)?, &vector_of(&r.get::<_, Vec<u8>>(1)?, self.dim)?)?;
                }
                if !tail.is_empty() {
                    let ctx = params.context;
                    match tail.search_polled(query, params.k, params.filter, &mut || {
                        scratch.poll_before(ctx, 1)
                    })? {
                        Some(hits) => lists.push(hits),
                        None => return Err(cancelled(std::mem::take(&mut lists), params).into()),
                    }
                }
            }
            let ctx = params.context;
            let Some(segments) = self.segments(conn, &mut || scratch.poll_now(ctx))? else {
                return Err(cancelled(std::mem::take(&mut lists), params).into());
            };
            let mut hidden = Vec::with_capacity(segments.len());
            for (id, segment) in &segments {
                if scratch.poll_now(params.context) {
                    return Err(cancelled(std::mem::take(&mut lists), params).into());
                }
                hidden.push(self.hidden_bits(conn, *id, segment)?);
            }
            Ok((segments, hidden))
        })?;
        // a read that ended after the context did must not end in an empty success when every segment is hidden
        if scratch.poll_now(params.context) {
            return Err(cancelled(lists, params).into());
        }
        let sources: Vec<Source<'_>> = segments
            .iter()
            .zip(&hidden)
            .filter(|((_, segment), (_, dead))| *dead < segment.info().n)
            .map(|((_, segment), (bits, dead))| Source {
                segment,
                hidden: (*dead > 0).then_some(Hidden::Bits(bits.as_slice())),
                ef,
            })
            .collect();
        search_sources(&sources, query, params, ef, scratch, &mut lists);
        if scratch.poll_stopped() {
            return Err(cancelled(lists, params).into());
        }
        Ok(merge(lists, params.k))
    }
}
