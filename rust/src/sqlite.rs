//! The SQLite adapter (issue #499): an index whose segments and whose state live in tables of the host's database file, and change only
//! through the host's transactions.
//!
//! Every call takes the host's `rusqlite::Connection` (a `Transaction` derefs to one), so a write made inside the host's transaction is
//! part of it: a rollback takes the index change with it, a commit makes it durable with the rows, and there is no file beside the database.
//! A search reads the connection's own snapshot, so it sees the rows of its own open transaction and not those that another connection has
//! not committed. The segment bytes are those of `docs/SEGMENT-FORMAT.md`, the same image that `Segment::write` writes as a file, so the
//! core (the graph build, the search, the merge of the hit lists) is the one that every other host uses.
//!
//! Per index `<name>`, five tables (the design of #499):
//!
//! | table | holds |
//! |---|---|
//! | `<name>_tv_manifest` | one row: the fingerprint of the definition, `version` (changes at each publish), `next_seg`, a random `instance` (a plan of an index that was dropped and made again is refused), and in host-column mode the host table and column and the `watermark` |
//! | `<name>_tv_seg` | one row per immutable segment: its id, a random `uid` (an id repeats after a rollback, a `uid` does not), and its row count |
//! | `<name>_tv_img` | the image of each segment, in parts: `(seg, part, bytes)`, `part` counting from 0. The image is the concatenation of the parts in order, each at most `PART_BYTES` and at most half of the connection's `SQLITE_LIMIT_LENGTH` (1 GB by default), so any image size fits on a stock SQLite. A segment and its parts are written and deleted in one transaction |
//! | `<name>_tv_del` | `(seg, id, ver)`: a copy of `id` in segment `seg` that a later delete or update hides (`seg = 0`: in every segment, host-column mode; `seg = -1`: a host row whose vector read as NULL when the mark was written, a hint: a masked read is NULL too, so a search confirms the marked rows against the column before it leaves them out) |
//! | `<name>_tv_vec` | own-vector mode only: `(id, v, seg, ver)`: the live vector of each id, `ver` random at each write (a counter would repeat after a rollback), `seg` 0 while it is in the tail (searched exactly), else the segment that holds it |
//!
//! # Host-column mode (issue #577, store-once)
//!
//! [`SqliteIndex::create_over`] makes an index over a table of the host that holds the vectors (a BLOB of little-endian fp32 in a column, or fp16 with [`SqliteIndex::create_over_as`] and [`HostPrecision::F16`],
//! the id is its `INTEGER PRIMARY KEY`). Nothing here copies a vector: there is no `<name>_tv_vec`, and a segment holds its graph links and SQ8 codes only
//! (a segment with external vectors, `docs/SEGMENT-FORMAT.md`). A search walks on the codes and rescores its candidates from the host
//! column through a [`crate::VectorSource`] that reads the host rows in the search's own snapshot, so the host column is the only fp32 copy.
//!
//! The manifest holds a watermark: the segments hold rows with an id at most the watermark. The tail is the host rows above it, and the host rows
//! that were changed since (they are in `<name>_tv_del` with `seg = 0`), searched exactly from the host. Triggers on the host table (made by
//! `create_over`, dropped by `drop_index`) record every update and delete in `<name>_tv_del` (`seg = 0` hides the id in every segment, `ver`
//! is random at each write), and an insert below the watermark. `create_over` refuses a name that the host already uses for a trigger, and `drop_index` drops a trigger of one of those names only when its stored SQL equals the text that `create_over` generates for the manifest's host table, column and key, and refuses (dropping nothing) when a trigger of such a name is anything else. Nothing else is written per row. A seal publishes a segment and a higher
//! watermark in one short step, and turns the `seg = 0` marks it absorbed into marks on the older segments.
//!
//! # Columns that a connection must read
//!
//! The adapter trusts what its connection reads. An SQLite authorizer that makes a column read as NULL (`Authorization::Ignore`) or fails the
//! statement (`Deny`) would look to the code like missing data, so the calls check the columns whose loss does damage and refuse with an error that
//! names the column:
//!
//! | call | columns that must be readable |
//! |---|---|
//! | `open` (and so every search-only connection) | `<name>_tv_manifest.instance`, checked; and the manifest columns `fingerprint`, `dim`, `metric`, `host_table`, `host_col`, `host_id` |
//! | `search` | `<name>_tv_seg` (`id`, `uid`), `<name>_tv_img` (`seg`, `part`, `bytes`), `<name>_tv_del` (`seg`, `id`), the tail: `<name>_tv_vec` (`id`, `v`, `seg`) or, over a host column, the manifest `watermark` and the host table's id and vector columns |
//! | a host `INSERT` or `UPDATE` (index over a host column) | the host vector column: the triggers `<name>_tv_nul` and `<name>_tv_upd` test it for NULL to keep the `seg = -1` hint, so a writing connection that denies its read fails the write |
//! | `prepare_merge`, `publish_merge` | `<name>_tv_del.seg` and, in own-vector mode, `<name>_tv_vec.seg`, or over a host column the key column of the host table (all checked, at the plan and again at the publish); over a host column, the host vector column (a live row that reads as NULL with no mark refuses the plan) |
//!
//! The tail is the rows with `seg = 0` (own-vector mode). A seal is two steps so that the graph is built with no write lock held: [`SqliteIndex::prepare_seal`]
//! reads (any snapshot) and builds, and [`SqliteIndex::publish`] writes the segment in one short step that is refused when the manifest
//! `version` is no longer the one that the plan read.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex};

use rusqlite::limits::Limit;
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
use crate::source::VectorSource;
use crate::tiered::merge::{Shape, pick};
use crate::view::stored_form;
use crate::writer::built_image_with;

/// Why a call of the adapter failed: the library, or SQLite.
#[derive(Debug)]
pub enum SqliteError {
    Tiervec(Error),
    Sqlite(rusqlite::Error),
    /// A call failed or was refused and the savepoint that it opened could not be rolled back (a host authorizer denied it, for
    /// instance). The host's transaction then holds the partial changes of the call: roll the transaction back, do not commit it.
    Cleanup(String),
}

impl fmt::Display for SqliteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SqliteError::Tiervec(e) => write!(f, "{e}"),
            SqliteError::Sqlite(e) => write!(f, "sqlite: {e}"),
            SqliteError::Cleanup(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for SqliteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            SqliteError::Tiervec(e) => Some(e),
            SqliteError::Sqlite(e) => Some(e),
            SqliteError::Cleanup(_) => None,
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

/// the most bytes in one part of a segment image (a lower `SQLITE_LIMIT_LENGTH` makes the parts smaller)
const PART_BYTES: usize = 256 << 20;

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

/// How a vector sits in the host column of an index over a host column ([`SqliteIndex::create_over_as`]). This is the precision of the
/// host's own bytes, a different thing from `graph.fp16`, which is tiervec's copy of the vectors inside a segment (an index over a host
/// column keeps no such copy).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HostPrecision {
    /// a BLOB of `4 * dim` bytes, little-endian fp32 (the default, and the only one before this setting)
    #[default]
    F32,
    /// a BLOB of `2 * dim` bytes, little-endian IEEE 754 binary16. Every value widens to fp32 exactly, so an index over such a column
    /// answers as one over the same values as fp32
    F16,
}

impl HostPrecision {
    /// the bytes of one component in the column
    pub fn bytes_per_dim(self) -> usize {
        match self {
            HostPrecision::F32 => 4,
            HostPrecision::F16 => 2,
        }
    }

    /// the text kept in the manifest (`None` for fp32, so that the manifest of an fp32 index is what it was before this setting)
    fn stored(self) -> Option<&'static str> {
        match self {
            HostPrecision::F32 => None,
            HostPrecision::F16 => Some("f16"),
        }
    }

    fn of_stored(text: Option<&str>) -> Result<HostPrecision> {
        match text {
            None => Ok(HostPrecision::F32),
            Some("f16") => Ok(HostPrecision::F16),
            Some(other) => {
                Err(Error::corrupt("MANIFEST", format!("unknown host precision `{other}`")).into())
            }
        }
    }

    /// `out` filled from the bytes of one vector, which must be `out.len() * bytes_per_dim()` long (the caller checks)
    fn widen(self, bytes: &[u8], out: &mut [f32]) {
        match self {
            HostPrecision::F32 => {
                for (x, c) in out.iter_mut().zip(bytes.as_chunks::<4>().0) {
                    *x = f32::from_le_bytes(*c);
                }
            }
            HostPrecision::F16 => {
                // the widening kernel of this CPU (F16C, NEON or portable), on blocks of words so that no heap is touched per row
                static KERNEL: std::sync::OnceLock<crate::quantkernel::QuantKernel> =
                    std::sync::OnceLock::new();
                let widen = KERNEL
                    .get_or_init(crate::quantkernel::QuantKernel::detect)
                    .widen_f16;
                let mut words = [0u16; 256];
                for (chunk, out) in bytes.chunks(512).zip(out.chunks_mut(256)) {
                    let words = &mut words[..out.len()];
                    for (w, b) in words.iter_mut().zip(chunk.as_chunks::<2>().0) {
                        *w = u16::from_le_bytes(*b);
                    }
                    widen(words, out);
                }
            }
        }
    }
}

/// The bytes of a vector for a host column of precision [`HostPrecision::F16`]: little-endian fp16, each component the nearest fp16 (ties
/// to even). A component that is NaN or infinite, or whose magnitude is too large for fp16 (65,520 or more, which would round to an
/// infinity), is refused with `Error::Argument` and nothing is written: this never produces an infinity. A component too small for fp16
/// rounds to a subnormal or to zero, as any rounding does.
pub fn encode_fp16(v: &[f32]) -> std::result::Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(v.len() * 2);
    for (i, &x) in v.iter().enumerate() {
        let h = crate::segment::f32_to_f16(x);
        if !x.is_finite() || h & 0x7c00 == 0x7c00 {
            return Err(Error::Argument(format!(
                "component {i} ({x}) cannot be held as a finite fp16 value (the largest is 65504)"
            )));
        }
        out.extend_from_slice(&h.to_le_bytes());
    }
    Ok(out)
}

fn vector_of(bytes: &[u8], dim: usize, prec: HostPrecision) -> Result<Vec<f32>> {
    let want = dim * prec.bytes_per_dim();
    if bytes.len() != want {
        return Err(Error::corrupt(
            "VEC",
            format!("a stored vector has {} bytes, not {want}", bytes.len()),
        )
        .into());
    }
    let mut v = vec![0.0f32; dim];
    prec.widen(bytes, &mut v);
    Ok(v)
}

/// Ends the adapter's own savepoint (or the transaction that it opened on an idle connection) unless it was released: when the body failed,
/// and when it unwound (a callback of the caller panicked), so that the caller's connection is not left inside it.
struct Abandon<'a> {
    conn: &'a Connection,
    owns_transaction: bool,
    armed: bool,
}

impl Abandon<'_> {
    /// Ends the savepoint (or the transaction) by rolling it back, and says so when that fails: the changes of the call are then still in
    /// the host's transaction. `why` is what made the call give up, if it was an error.
    fn rollback(&mut self, why: Option<&SqliteError>) -> Result<()> {
        self.armed = false;
        let done = if self.owns_transaction {
            self.conn.execute_batch("ROLLBACK")
        } else {
            self.conn
                .execute_batch("ROLLBACK TO tv_atomic; RELEASE tv_atomic")
        };
        done.map_err(|e| {
            let first = why.map(|w| format!(" (the call failed first: {w})")).unwrap_or_default();
            SqliteError::Cleanup(format!(
                "the changes of a tiervec call could not be rolled back ({e}){first}: the transaction holds partial changes of the index, so roll it back and do not commit it"
            ))
        })
    }
}

impl Drop for Abandon<'_> {
    fn drop(&mut self) {
        // only a callback that unwound gets here (every other path rolls back with `rollback`, which reports a failure): the error of a
        // cleanup that fails during a panic has nowhere to go
        if self.armed {
            let _ = self.rollback(None);
        }
    }
}

/// A named step of a publish, where the tests kill the process (issue #499, slice 2): with the feature `kill-points` and the environment
/// variable `TIERVEC_KILL_AT` equal to the name, the process ends there with SIGKILL, with the transaction open. Without the feature the
/// macro expands to nothing, so no build of a host has it.
#[cfg(feature = "kill-points")]
macro_rules! kill_point {
    ($($name:tt)*) => {
        if std::env::var("TIERVEC_KILL_AT").is_ok_and(|v| v == format!($($name)*)) {
            // SAFETY: raise has no preconditions; the signal ends the process at once
            #[cfg(unix)]
            unsafe {
                libc::raise(libc::SIGKILL);
            }
            #[cfg(not(unix))]
            std::process::abort();
        }
    };
}
#[cfg(not(feature = "kill-points"))]
macro_rules! kill_point {
    ($($name:tt)*) => {};
}

thread_local! {
    static IN_STATEMENT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Marks the calls that a virtual table (`src/vtab.rs`) makes while one of its own statements runs. SQLite refuses `SAVEPOINT` and `BEGIN`
/// while a statement is in progress, and the statement already is the scope: its read snapshot lasts until it ends. A statement of one row has
/// no statement journal, so a failure in the middle is not undone by SQLite: the module heals the index itself (`Tab::heal` in `vtab.rs`). So while a guard is alive on this thread `atomically` and `reading` run
/// their body as it is; the body that `atomically_unless` runs, if it refuses (`Ok(false)`), is an error there, since a refusal may come after a write.
#[cfg_attr(not(feature = "vtab"), allow(dead_code))]
pub(crate) struct InStatement;

#[cfg_attr(not(feature = "vtab"), allow(dead_code))]
impl InStatement {
    pub(crate) fn enter() -> InStatement {
        IN_STATEMENT.with(|n| n.set(n.get() + 1));
        InStatement
    }
}

impl Drop for InStatement {
    fn drop(&mut self) {
        IN_STATEMENT.with(|n| n.set(n.get() - 1));
    }
}

fn in_statement() -> bool {
    IN_STATEMENT.with(|n| n.get() > 0)
}

/// Opens the scope of a call: on an idle connection a transaction of its own, inside the host's transaction a nested savepoint. A call
/// that writes (`write`) begins with `BEGIN IMMEDIATE` on an idle connection and takes the write lock at once. A deferred `SAVEPOINT`
/// would start as a read transaction, and in WAL mode the first write of a transaction that read before, after another connection
/// committed, fails with SQLITE_BUSY_SNAPSHOT, which the busy handler does not wait for (https://www.sqlite.org/rescode.html). With the
/// lock held from the start the call waits in the busy handler of the host's connection (a host setting) and then reads the latest
/// state, so a stale plan ends as `Ok(false)`. A read-only call keeps the deferred form: it takes no write lock and never blocks a writer.
/// Inside the host's transaction nothing can be chosen here: if that transaction is a read transaction that another connection has
/// outdated, the first write of the call fails with that error, and the host must begin its transaction with `BEGIN IMMEDIATE`.
fn begin_scope(conn: &Connection, write: bool) -> Result<(Abandon<'_>, bool)> {
    let owns_transaction = conn.is_autocommit();
    let immediate = owns_transaction && write;
    // the SAVEPOINT of an idle connection opens a transaction that only a commit or a ROLLBACK ends: `ROLLBACK TO` keeps it open
    conn.execute_batch(if immediate {
        "BEGIN IMMEDIATE"
    } else {
        "SAVEPOINT tv_atomic"
    })?;
    Ok((
        Abandon {
            conn,
            owns_transaction,
            armed: true,
        },
        immediate,
    ))
}

/// Ends a scope that was not rolled back. A release can fail (SQLITE_BUSY in rollback-journal mode) and leaves the savepoint, and the
/// transaction it opened, in place: it is rolled back then.
fn end_scope(conn: &Connection, guard: &mut Abandon<'_>, immediate: bool) -> Result<()> {
    if let Err(e) = conn.execute_batch(if immediate {
        "COMMIT"
    } else {
        "RELEASE tv_atomic"
    }) {
        let e = SqliteError::from(e);
        guard.rollback(Some(&e))?;
        return Err(e);
    }
    guard.armed = false;
    Ok(())
}

/// Runs `body` inside a savepoint: its writes stand together or not at all, whether the connection is in a transaction of the host or not.
/// For a call that writes (see `begin_scope`); a call that only reads uses `reading`.
fn atomically<T>(conn: &Connection, body: impl FnOnce() -> Result<T>) -> Result<T> {
    scoped(conn, true, body)
}

/// `atomically` for a call that only reads: one snapshot, no write lock.
fn reading<T>(conn: &Connection, body: impl FnOnce() -> Result<T>) -> Result<T> {
    scoped(conn, false, body)
}

fn scoped<T>(conn: &Connection, write: bool, body: impl FnOnce() -> Result<T>) -> Result<T> {
    if in_statement() {
        return body();
    }
    let (mut guard, immediate) = begin_scope(conn, write)?;
    let value = match body() {
        Ok(v) => v,
        Err(e) => {
            guard.rollback(Some(&e))?;
            return Err(e);
        }
    };
    end_scope(conn, &mut guard, immediate)?;
    Ok(value)
}

/// `atomically` for a body that may refuse: when it returns false, its writes are rolled back, not released. A rollback that fails is an
/// error, never `Ok(false)`, which means that nothing changed.
fn atomically_unless(conn: &Connection, body: impl FnOnce() -> Result<bool>) -> Result<bool> {
    if in_statement() {
        // a statement of a virtual table has no savepoint to roll back to, so a refusal that may come after a write cannot be an `Ok(false)`:
        // it is an error, which rolls back the statement that runs the call
        return match body()? {
            true => Ok(true),
            false => Err(Error::Argument(
                "the index refused the change inside a statement: the statement is rolled back"
                    .into(),
            )
            .into()),
        };
    }
    let (mut guard, immediate) = begin_scope(conn, true)?;
    match body() {
        Ok(true) => {}
        Ok(false) => {
            guard.rollback(None)?;
            return Ok(false);
        }
        Err(e) => {
            guard.rollback(Some(&e))?;
            return Err(e);
        }
    }
    end_scope(conn, &mut guard, immediate)?;
    Ok(true)
}

/// What `prepare_seal` built: the tail as of the snapshot it read, as one segment image. Hand it to [`SqliteIndex::publish`].
pub struct SealPlan {
    /// the vector table of the index that built it: a plan is published to that index only
    source: String,
    /// the instance id of the index that built it (a re-created index of the same name has another)
    instance: i64,
    version: i64,
    /// `(id, ver)` of each row of the image, in row order (host-column mode: `ver` is that of the row's mark in `<name>_tv_del`, 0 for none)
    rows: Vec<(i64, i64)>,
    /// host-column mode: a hash of the vector bytes of each row, as the plan read them (a publish compares, see `refresh_changed`)
    hashes: Vec<u64>,
    /// host-column mode: the watermark that the plan read, and the one that it publishes
    watermark: i64,
    new_watermark: i64,
    image: Vec<u8>,
}

impl SealPlan {
    /// the number of rows of the segment
    pub fn rows(&self) -> usize {
        self.rows.len()
    }
}

/// The host table of an index over a host column, as names that are safe to put in a statement: the table is qualified with its schema
/// (`main`, so a TEMP table of the same name cannot answer a read), the vector column, and the primary key column that is the id.
struct Host {
    /// the table, `"main"."h"`
    table: String,
    col: String,
    id: String,
    /// how a vector sits in the column
    prec: HostPrecision,
}

/// what `prepare_seal` reads of a snapshot
struct Tail {
    version: i64,
    instance: i64,
    watermark: i64,
    rows: Vec<(i64, i64)>,
    hashes: Vec<u64>,
    stored: Vec<Vec<f32>>,
}

/// a hash of the bytes of a vector, to tell later whether a row still holds what a plan read (within one process)
fn hash_of(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// the segments of a snapshot with their ids, newest first
type Loaded = Vec<(i64, Arc<Segment>)>;

/// A tiervec index stored in the tables of a SQLite database. The handle holds no connection and no lock: the segments that it has read
/// are cached by id and `uid` (a segment is immutable), and every call checks the cache against the table of the connection that it is given.
pub struct SqliteIndex {
    t_manifest: String,
    t_seg: String,
    t_img: String,
    t_del: String,
    t_vec: String,
    dim: usize,
    metric: Metric,
    cfg: Config,
    kernel: Kernel,
    order: SumOrder,
    /// host-column mode: the quoted names of the host table and of its vector column
    host: Option<Host>,
    /// the `instance` of the manifest when this handle was made: a merge refuses a database whose index was dropped and made again since
    instance: i64,
    cache: Mutex<HashMap<i64, (i64, Arc<Segment>)>>,
}

/// the name of a table or a column, quoted, when it is letters, digits and underscores and does not start with a digit
fn table_names_one(name: &str) -> Result<String> {
    let ok = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok {
        return Err(Error::Argument(format!(
            "the name `{name}` must be letters, digits and underscores, and not start with a digit"
        ))
        .into());
    }
    Ok(format!("\"{name}\""))
}

/// the tables of an index, qualified with `main` (the host's tables are `main` tables, and a TEMP table of the same name must neither be
/// dropped by a create nor answer a read); a trigger body takes the names unqualified (`local`), which SQLite resolves in the trigger's schema
fn table_names(name: &str) -> Result<[String; 5]> {
    table_names_one(name)?;
    Ok(["manifest", "seg", "img", "del", "vec"].map(|t| format!("\"main\".\"{name}_tv_{t}\"")))
}

/// The `CREATE TRIGGER` text of one trigger of an index over a host column, as SQLite stores it in `sqlite_master.sql` (no schema in front
/// of the name). `create_over` runs it (with `"main".` in front of the name) and `drop_index` compares the stored text with it: a trigger
/// is the index's own when the two are equal.
fn trigger_sql(name: &str, suffix: &str, table: &str, column: &str, key: &str) -> Result<String> {
    let [quoted_table, quoted_column, quoted_key] = [table, column, key].map(table_names_one);
    let (quoted_table, quoted_column, quoted_key) = (quoted_table?, quoted_column?, quoted_key?);
    let [t_manifest, _, _, t_del, _] = table_names(name)?;
    let (m_local, d_local) = (local(&t_manifest), local(&t_del));
    let unnote = |id: &str| format!("DELETE FROM {d_local} WHERE seg = -1 AND id = {id};");
    let note = |id: &str| {
        format!(
            "INSERT OR IGNORE INTO {d_local} (seg, id) SELECT -1, {id} WHERE new.{quoted_column} IS NULL;"
        )
    };
    // an upsert: under every conflict policy of the host statement the version changes, so a plan that read the old one cannot absorb it
    let mark = |id: &str| {
        format!(
            "INSERT INTO {d_local} (seg, id, ver) VALUES (0, {id}, random()) ON CONFLICT (seg, id) DO UPDATE SET ver = excluded.ver;"
        )
    };
    let (new_id, old_id) = (format!("new.{quoted_key}"), format!("old.{quoted_key}"));
    let (unnote_old, unnote_new, note_new) = (unnote(&old_id), unnote(&new_id), note(&new_id));
    let sql = match suffix {
        "ins" => format!(
            "CREATE TRIGGER \"{name}_tv_ins\" AFTER INSERT ON {quoted_table}
                   WHEN new.{quoted_key} <= (SELECT watermark FROM {m_local}) BEGIN {} END;",
            mark(&new_id)
        ),
        "upd" => format!(
            "CREATE TRIGGER \"{name}_tv_upd\" AFTER UPDATE ON {quoted_table}
                   WHEN old.{quoted_key} IS NOT new.{quoted_key} OR old.{quoted_column} IS NOT new.{quoted_column} BEGIN {} {} {unnote_old} {unnote_new} {note_new} END;",
            mark(&old_id),
            mark(&new_id)
        ),
        "del" => format!(
            "CREATE TRIGGER \"{name}_tv_del\" AFTER DELETE ON {quoted_table} BEGIN {} {unnote_old} END;",
            mark(&old_id)
        ),
        _ => format!(
            "CREATE TRIGGER \"{name}_tv_nul\" AFTER INSERT ON {quoted_table} BEGIN {unnote_new} {note_new} END;"
        ),
    };
    // SQLite stores the statement without its closing `;`
    Ok(sql.trim_end_matches(';').to_string())
}

const TRIGGER_SUFFIXES: [&str; 4] = ["ins", "upd", "del", "nul"];

/// The table and the SQL of the trigger `name` in the main schema, if there is one (names compare without case, as SQLite does).
fn trigger_row(conn: &Connection, name: &str) -> Result<Option<(String, Option<String>)>> {
    Ok(conn
        .query_row(
            "SELECT tbl_name, sql FROM main.sqlite_master WHERE type = 'trigger' AND name = ?1 COLLATE NOCASE",
            [name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

fn local(qualified: &str) -> &str {
    qualified.trim_start_matches("\"main\".")
}

/// Checks that a column of tiervec's own tables reads as what it holds, on this connection. An SQLite authorizer that answers `Ignore` to
/// a column read makes the column read as NULL, and one that answers `Deny` fails the statement. The columns checked here are `NOT NULL`
/// integers, so the type of the first row says it: a masked column reads as `null`. A table with no row has nothing to hide. The error
/// names the column and the fix.
fn require_readable(conn: &Connection, table: &str, column: &str, needed_for: &str) -> Result<()> {
    // a quoted name (the host's key column is held quoted) is shown and probed as the plain name
    let column = column.trim_matches('"');
    let masked = match conn
        .query_row(
            &format!("SELECT typeof(\"{column}\") FROM {table} LIMIT 1"),
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
    {
        Ok(Some(t)) => t == "null",
        Ok(None) => false,
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ErrorCode::AuthorizationForStatementDenied =>
        {
            true
        }
        Err(e) => return Err(e.into()),
    };
    if masked {
        let table = local(table).trim_matches('"');
        return Err(Error::Argument(format!(
            "the column `{table}.{column}` is hidden from this connection (an SQLite authorizer masks or denies its read), and {needed_for}: allow reads of `{table}.{column}` on this connection, or run the call on a connection that may read it"
        ))
        .into());
    }
    Ok(())
}

impl SqliteIndex {
    fn handle(
        name: &str,
        dim: usize,
        metric: Metric,
        cfg: Config,
        host: Option<Host>,
    ) -> Result<SqliteIndex> {
        let [t_manifest, t_seg, t_img, t_del, t_vec] = table_names(name)?;
        let order = SumOrder::jvm_default();
        Ok(SqliteIndex {
            t_manifest,
            t_seg,
            t_img,
            t_del,
            t_vec,
            dim,
            metric,
            cfg,
            kernel: Kernel::of(order),
            order,
            host,
            instance: 0,
            cache: Mutex::new(HashMap::new()),
        })
    }

    /// a segment of this index has external vectors: the host column holds them and a search rescores from it. Not in the codes-only mode,
    /// where a segment holds codes and nothing else
    fn external(&self) -> bool {
        self.host.is_some() && !self.cfg.graph.sq8_only
    }

    /// Makes the tables of a new index, in one savepoint, and refuses a name that has an index already.
    pub fn create(
        conn: &Connection,
        name: &str,
        dim: usize,
        metric: Metric,
        cfg: Config,
    ) -> Result<SqliteIndex> {
        SqliteIndex::create_tables(conn, name, dim, metric, cfg, true)
    }

    /// `create`, with or without the table of own vectors (`<name>_tv_vec`): an index over a host column makes none, so that no `DROP
    /// TABLE` is needed to make it, and SQLite refuses a `DROP TABLE` while a statement is running (the virtual table of #500 makes the
    /// index inside the statement of a command).
    fn create_tables(
        conn: &Connection,
        name: &str,
        dim: usize,
        metric: Metric,
        cfg: Config,
        own_vectors: bool,
    ) -> Result<SqliteIndex> {
        cfg.validate()?;
        let fingerprint = cfg.fingerprint(dim, metric)?;
        // the same bounds as the flat index, so a dimension that the file format cannot hold is refused here and not at the first seal
        FlatIndex::new(dim, metric)?;
        let mut ix = SqliteIndex::handle(name, dim, metric, cfg, None)?;
        let vec_seg_index = format!("\"main\".\"{name}_tv_vec_seg\"");
        ix.instance = atomically(conn, || {
            // an index over a host column makes no `_tv_vec` table, so a table of that name is not refused by a CREATE: refuse it here, as
            // the CREATE did (`drop_index` tells the two kinds of index apart by that table)
            if !own_vectors {
                let taken: bool = conn.query_row(
                    "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1 COLLATE NOCASE)",
                    [format!("{name}_tv_vec")],
                    |r| r.get(0),
                )?;
                if taken {
                    return Err(Error::Argument(format!(
                        "a table named `{name}_tv_vec` exists: the index `{name}` would be taken for an index with its own vectors"
                    ))
                    .into());
                }
            }
            conn.execute_batch(&format!(
                "CREATE TABLE {m} (k INTEGER PRIMARY KEY CHECK (k = 1), fingerprint TEXT NOT NULL, dim INTEGER NOT NULL, metric INTEGER NOT NULL,
                    version INTEGER NOT NULL, next_seg INTEGER NOT NULL, host_table TEXT, host_col TEXT, host_id TEXT, watermark INTEGER NOT NULL,
                    instance INTEGER NOT NULL, host_prec TEXT);
                 CREATE TABLE {s} (id INTEGER PRIMARY KEY, uid INTEGER NOT NULL, n INTEGER NOT NULL);
                 CREATE TABLE {i} (seg INTEGER NOT NULL, part INTEGER NOT NULL, bytes BLOB NOT NULL, PRIMARY KEY (seg, part));
                 CREATE TABLE {d} (seg INTEGER NOT NULL, id INTEGER NOT NULL, ver INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (seg, id)) WITHOUT ROWID;
                 {vec}",
                m = ix.t_manifest,
                s = ix.t_seg,
                i = ix.t_img,
                d = ix.t_del,
                vec = if own_vectors {
                    format!(
                        "CREATE TABLE {v} (id INTEGER PRIMARY KEY, v BLOB NOT NULL, seg INTEGER NOT NULL, ver INTEGER NOT NULL);
                 CREATE INDEX {vi} ON {vl} (seg);",
                        v = ix.t_vec,
                        vl = local(&ix.t_vec),
                        vi = vec_seg_index,
                    )
                } else {
                    String::new()
                },
            ))?;
            conn.execute(
                &format!(
                    "INSERT INTO {} VALUES (1, ?1, ?2, ?3, 0, 1, NULL, NULL, NULL, 0, random(), NULL)",
                    ix.t_manifest
                ),
                params![fingerprint.text, dim as i64, metric_code(metric)],
            )?;
            // the instance is read where it was written, in the creating transaction: a drop and create by another connection after the
            // release cannot give this handle the instance of an index that it did not make
            ix.instance_in(conn)
        })?;
        Ok(ix)
    }

    /// Makes an index over a column of the host (issue #577, store-once): `table.column` holds each vector as a BLOB of little-endian fp32,
    /// the id of a row is its `INTEGER PRIMARY KEY` (a table of the `main` schema; no other UNIQUE constraint, because `INSERT OR REPLACE` removes a
    /// row that conflicts on one without running the delete trigger when recursive triggers are off). The index keeps no vector of its own: a segment holds graph links and SQ8 codes, and a search
    /// rescores from the host column. It needs `graph.sq8` (the walk runs on the codes) and not `graph.fp16`. The host table gets three
    /// triggers that note its updates and deletes (see the module comment), so rows may be written to it with plain SQL, and
    /// [`SqliteIndex::add`] and [`SqliteIndex::delete`] are refused. Rows already in the table are the tail.
    ///
    /// With `graph.sq8Only` (#562, #597) a segment keeps its codes and no vector reference at all, and a search scores a sealed row on its
    /// codes alone: it reads the host column only for the tail (the rows above the watermark and the changed ones), and not at all when
    /// the tail is empty. Seals and merges still read the host column to build codes.
    pub fn create_over(
        conn: &Connection,
        name: &str,
        table: &str,
        column: &str,
        dim: usize,
        metric: Metric,
        cfg: Config,
    ) -> Result<SqliteIndex> {
        SqliteIndex::create_over_as(
            conn,
            name,
            table,
            column,
            HostPrecision::F32,
            dim,
            metric,
            cfg,
        )
    }

    /// `create_over` for a host column that holds each vector as `precision` says: [`HostPrecision::F32`] is `create_over`, and
    /// [`HostPrecision::F16`] a BLOB of `2 * dim` bytes of little-endian fp16 ([`encode_fp16`] makes one). The precision is stored in the
    /// manifest, `open` reads it, and [`SqliteIndex::open_as`] refuses an index of another precision. It is a property of the host's bytes
    /// and not of the graph, so it is not in the fingerprint and no `Config` key names it. A blob of another length than the precision
    /// gives is refused as before. The values are widened to fp32 exactly, so every score is that of the same values held as fp32.
    #[allow(clippy::too_many_arguments)]
    pub fn create_over_as(
        conn: &Connection,
        name: &str,
        table: &str,
        column: &str,
        precision: HostPrecision,
        dim: usize,
        metric: Metric,
        cfg: Config,
    ) -> Result<SqliteIndex> {
        if !cfg.graph.sq8 || cfg.graph.fp16 {
            return Err(Error::Argument(
                "an index over a host column walks on SQ8 codes: set graph.sq8 and not graph.fp16"
                    .into(),
            )
            .into());
        }
        if cfg.graph.rabitq_bits != 0 {
            return Err(Error::Argument(
                "graph.codes rabitq keeps the vectors in the segment, and an index over a host column keeps none: use graph.sq8".into(),
            )
            .into());
        }
        let [quoted_table, quoted_column] = [table, column].map(table_names_one);
        let (quoted_table, quoted_column) = (quoted_table?, quoted_column?);
        let [t_manifest, ..] = table_names(name)?;
        atomically(conn, || {
            // a trigger name is global to the schema: a taken one is the host's, and neither created over nor dropped later
            for suffix in TRIGGER_SUFFIXES {
                let trigger = format!("{name}_tv_{suffix}");
                if let Some((on, _)) = trigger_row(conn, &trigger)? {
                    return Err(Error::Argument(format!(
                        "the trigger `{trigger}` already exists on `{on}` and this index would need that name for its own trigger on `{table}`: drop that trigger or give the index another name"
                    ))
                    .into());
                }
            }
            // the vector table of own-vector mode is not made: this index reads the host column
            let ix = SqliteIndex::create_tables(conn, name, dim, metric, cfg, false)?;
            // the schema is read, not guessed from a statement: a double-quoted name that does not exist is a string on a SQLite that
            // allows that, and passes a prepare
            let (mut has_column, mut keys, mut alias, mut key) = (false, 0, false, String::new());
            {
                let mut st =
                    conn.prepare("SELECT name, type, pk FROM pragma_table_info(?1, 'main')")?;
                let mut it = st.query([table])?;
                while let Some(r) = it.next()? {
                    let (n, ty, pk): (String, String, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
                    has_column |= n.eq_ignore_ascii_case(column);
                    if pk > 0 {
                        keys += 1;
                        alias = ty.eq_ignore_ascii_case("INTEGER");
                        key = n;
                    }
                }
            }
            if !has_column {
                return Err(Error::Argument(format!(
                    "the host table `main.{table}` does not exist or has no column `{column}`"
                ))
                .into());
            }
            // a row id that is not an `INTEGER PRIMARY KEY` is renumbered by VACUUM, and the index would silently lose its rows; the key
            // column is used by name, since a column of the table may be called `rowid`
            if keys != 1 || !alias {
                return Err(Error::Argument(format!(
                    "the host table `{table}` needs an INTEGER PRIMARY KEY (the row id must be stable): declare `id INTEGER PRIMARY KEY`"
                ))
                .into());
            }
            // a key that is backed by an index of its own (`INTEGER PRIMARY KEY DESC`, WITHOUT ROWID) is not an alias of the rowid: a row
            // inserted with no id would get a NULL key
            let keyed_by_index: i64 = conn.query_row(
                "SELECT count(*) FROM pragma_index_list(?1, 'main') WHERE origin = 'pk'",
                [table],
                |r| r.get(0),
            )?;
            if keyed_by_index > 0 {
                return Err(Error::Argument(format!(
                    "the host table `{table}` has a primary key that is not an alias of the rowid (DESC, or WITHOUT ROWID): declare `id INTEGER PRIMARY KEY` in a rowid table"
                ))
                .into());
            }
            let other_unique: i64 = conn.query_row(
                "SELECT count(*) FROM pragma_index_list(?1, 'main') WHERE \"unique\" = 1 AND origin <> 'pk'",
                [table],
                |r| r.get(0),
            )?;
            if other_unique > 0 {
                return Err(Error::Argument(format!(
                    "the host table `{table}` has a UNIQUE constraint besides its primary key: INSERT OR REPLACE could remove a row through it without the delete trigger; drop the constraint or index the table through a view-free copy"
                ))
                .into());
            }
            let quoted_key = table_names_one(&key)?;
            let ix = SqliteIndex {
                host: Some(Host {
                    table: format!("\"main\".{quoted_table}"),
                    col: quoted_column.clone(),
                    id: quoted_key.clone(),
                    prec: precision,
                }),
                ..ix
            };
            conn.execute(
                &format!(
                    "UPDATE {t_manifest} SET host_table = ?1, host_col = ?2, host_id = ?3, watermark = ?4, host_prec = ?5 WHERE k = 1"
                ),
                // no segment yet: every host row is above the watermark, whatever its id
                params![table, column, key, i64::MIN, precision.stored()],
            )?;
            ix.seed_marks(conn)?;
            for suffix in TRIGGER_SUFFIXES {
                let sql = trigger_sql(name, suffix, table, column, &key)?;
                // the stored text drops the schema: the same text is what `drop_index` compares with
                conn.execute_batch(&sql.replacen(
                    "CREATE TRIGGER ",
                    "CREATE TRIGGER \"main\".",
                    1,
                ))?;
            }
            Ok(ix)
        })
    }

    /// the marks of an index with no segment: every host row is above the watermark (`i64::MIN`) and so in the tail
    fn seed_marks(&self, conn: &Connection) -> Result<()> {
        let Some(Host {
            table,
            col,
            id: key,
            ..
        }) = &self.host
        else {
            return Ok(());
        };
        // a row with the lowest possible id is not above the initial watermark: it gets a mark, which puts it in the tail
        conn.execute(
            &format!(
                "INSERT INTO {} (seg, id, ver) SELECT 0, {key}, random() FROM {table} WHERE {key} = ?1",
                self.t_del
            ),
            [i64::MIN],
        )?;
        // the host rows with no vector are noted with `seg = -1`, so that the tail probe of a search can leave them out without naming the column
        conn.execute(
            &format!(
                "INSERT INTO {} (seg, id) SELECT -1, {key} FROM {table} WHERE {col} IS NULL",
                self.t_del
            ),
            [],
        )?;
        Ok(())
    }

    /// Makes the index of a host column empty again, with the distance `metric`, in place: the segments, their images and the marks go and
    /// every host row is in the tail, as just after `create_over`. The triggers and the tables stay (no `DROP TABLE`, which SQLite refuses
    /// while a statement runs) and the `instance` changes, so a plan or a handle of the old index is refused; this handle is the one to
    /// use afterwards. A seal then builds the index again from the host rows, which is `rebuild` of `vec1` (#500).
    pub fn reset_over(&mut self, conn: &Connection, metric: Metric) -> Result<()> {
        if self.host.is_none() {
            return Err(
                Error::Argument("`reset_over` is for an index over a host column".into()).into(),
            );
        }
        let fingerprint = self.cfg.fingerprint(self.dim, metric)?;
        let instance = atomically(conn, || {
            self.check_instance(conn)?;
            for t in [&self.t_img, &self.t_seg, &self.t_del] {
                conn.execute(&format!("DELETE FROM {t}"), [])?;
            }
            let changed = conn.execute(
                &format!(
                    "UPDATE {} SET fingerprint = ?1, metric = ?2, version = version + 1, watermark = ?3, instance = random() WHERE k = 1",
                    self.t_manifest
                ),
                params![fingerprint.text, metric_code(metric), i64::MIN],
            )?;
            if changed != 1 {
                return Err(Error::Corrupt {
                    section: "manifest".into(),
                    message: format!(
                        "the reset of {} changed {changed} manifest rows, not 1",
                        self.t_manifest
                    ),
                }
                .into());
            }
            self.seed_marks(conn)?;
            self.instance_in(conn)
        })?;
        self.metric = metric;
        self.instance = instance;
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
        Ok(())
    }

    /// Opens an index that exists. `cfg` must describe the same graph as the one that made it (`Error::Mismatch` otherwise), as `open` of the
    /// directory layout does.
    pub fn open(conn: &Connection, name: &str, cfg: Config) -> Result<SqliteIndex> {
        SqliteIndex::open_observed(conn, name, cfg, &|| {})
    }

    /// `open`, and `Error::Mismatch` when the index over a host column holds another [`HostPrecision`] than `precision` (an own-vector
    /// index is `F32`). A host that knows what its column holds uses this, so that a wrong guess fails here and not in a search.
    pub fn open_as(
        conn: &Connection,
        name: &str,
        cfg: Config,
        precision: HostPrecision,
    ) -> Result<SqliteIndex> {
        let ix = SqliteIndex::open(conn, name, cfg)?;
        if ix.host_precision() != precision {
            return Err(Error::Mismatch(format!(
                "the index `{name}` reads its host column as {:?}, not {precision:?}",
                ix.host_precision()
            ))
            .into());
        }
        Ok(ix)
    }

    /// how the host column of this index holds a vector (`F32` for an own-vector index)
    pub fn host_precision(&self) -> HostPrecision {
        self.host.as_ref().map_or(HostPrecision::F32, |h| h.prec)
    }

    /// `open`, calling `between` after the definition is read, for a test that changes the index there: the definition and the instance
    /// come from one snapshot, so the handle has the dimension and the instance of the same index.
    #[doc(hidden)]
    pub fn open_observed(
        conn: &Connection,
        name: &str,
        cfg: Config,
        between: &dyn Fn(),
    ) -> Result<SqliteIndex> {
        reading(conn, || SqliteIndex::open_in(conn, name, cfg, between))
    }

    fn open_in(
        conn: &Connection,
        name: &str,
        cfg: Config,
        between: &dyn Fn(),
    ) -> Result<SqliteIndex> {
        cfg.validate()?;
        let [t_manifest, ..] = table_names(name)?;
        // an index made before the host-column mode has a manifest without these columns: no migration, a clear error instead
        let columns: HashSet<String> = {
            let mut st = conn.prepare("SELECT name FROM pragma_table_info(?1, 'main')")?;
            st.query_map([format!("{name}_tv_manifest")], |r| r.get(0))?
                .collect::<std::result::Result<_, _>>()?
        };
        if !columns.is_empty()
            && !["host_table", "host_col", "host_id", "watermark", "instance"]
                .iter()
                .all(|c| columns.contains(*c))
        {
            return Err(Error::Mismatch(format!(
                "the index `{name}` was made by an older layout of the tables: drop it with SqliteIndex::drop_index and create it again. Before that, export the rows of `{name}_tv_vec` (id, v) or make sure the vectors can be replayed from their source: drop_index deletes that table, and with it the only copy of the vectors that the old index holds"
            ))
            .into());
        }
        // the instance is what a later merge compares: a masked read would fail with a type error that does not say why
        require_readable(
            conn,
            &t_manifest,
            "instance",
            "an index that cannot read its instance cannot be opened (a search-only connection needs it as well)",
        )?;
        // a manifest made before the host precision has no such column: its host column is fp32
        let prec_column = if columns.contains("host_prec") {
            "host_prec"
        } else {
            "NULL"
        };
        let row = conn
            .query_row(
                &format!(
                    "SELECT fingerprint, dim, metric, host_table, host_col, host_id, instance, {prec_column} FROM {t_manifest} WHERE k = 1"
                ),
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, Option<String>>(7)?,
                    ))
                },
            )
            .optional()?;
        between();
        let Some((stored, dim, code, host_table, host_col, host_id, instance, host_prec)) = row
        else {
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
        let host = match (host_table, host_col, host_id) {
            (Some(t), Some(c), Some(k)) => Some(Host {
                table: format!("\"main\".{}", table_names_one(&t)?),
                col: table_names_one(&c)?,
                id: table_names_one(&k)?,
                prec: HostPrecision::of_stored(host_prec.as_deref())?,
            }),
            _ => None,
        };
        let mut ix = SqliteIndex::handle(name, dim, metric, cfg, host)?;
        ix.instance = instance;
        Ok(ix)
    }

    /// Drops the tables of an index, in one savepoint.
    pub fn drop_index(conn: &Connection, name: &str) -> Result<()> {
        let tables = table_names(name)?;
        atomically(conn, || {
            // only the triggers that this index made: the manifest names the host table, column and key (an own-vector index has none), and a
            // trigger is ours when its stored SQL equals the text that `create_over` generates for them. SQLite compares names without
            // case, so the index is found under any spelling and its name is read back as it was made.
            let stored: Option<String> = conn
                .query_row(
                    "SELECT name FROM main.sqlite_master WHERE type = 'table' AND name = ?1 COLLATE NOCASE",
                    [format!("{name}_tv_manifest")],
                    |r| r.get(0),
                )
                .optional()?;
            let made_as = stored
                .as_deref()
                .and_then(|n| n.strip_suffix("_tv_manifest"))
                .unwrap_or(name)
                .to_string();
            // the mode comes from the manifest (it names the host table of a host-column index, and holds NULL for an own-vector one); the
            // layout must agree with it, and a NULL field that an authorizer masks would look like an own-vector index, so the layout is
            // checked either way: an own-vector index has a `_tv_vec` table and no trigger of ours
            let mut ours = Vec::new();
            if stored.is_some() {
                let has_vec: bool = conn.query_row(
                    "SELECT count(*) > 0 FROM main.sqlite_master WHERE type = 'table' AND name = ?1 COLLATE NOCASE",
                    [format!("{made_as}_tv_vec")],
                    |r| r.get(0),
                )?;
                let conflict = |what: &str| -> Result<()> {
                    Err(Error::Argument(format!(
                        "the index `{made_as}` is not in the state its manifest describes ({what}; or an SQLite authorizer masks the manifest fields): nothing was dropped; drop the stray table or trigger by hand, or run `drop_index` on a connection that may read `{made_as}_tv_manifest`, then drop the index again"
                    ))
                    .into())
                };
                // the column names tell the layout before host columns (none of the three) from the current one; a masked name reads as NULL
                // (or the rows are gone), and a current manifest would read as the old layout, so the names must all be readable
                let names: Vec<Option<String>> = conn
                    .prepare("SELECT name FROM pragma_table_info(?1, 'main')")?
                    .query_map([format!("{made_as}_tv_manifest")], |r| r.get(0))?
                    .collect::<std::result::Result<_, _>>()?;
                if names.is_empty() || names.iter().any(Option::is_none) {
                    conflict("the column names of the manifest cannot be read")?;
                }
                // a manifest of the layout before host columns has no such columns: it is an own-vector index
                let has_host_columns = names
                    .iter()
                    .flatten()
                    .filter(|n| ["host_table", "host_col", "host_id"].contains(&n.as_str()))
                    .count()
                    == 3;
                let (t, c, k): (Option<String>, Option<String>, Option<String>) =
                    if has_host_columns {
                        conn.query_row(
                            &format!(
                                "SELECT host_table, host_col, host_id FROM {} WHERE k = 1",
                                tables[0]
                            ),
                            [],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )?
                    } else {
                        (None, None, None)
                    };
                let host = match (t, c, k) {
                    (Some(t), Some(c), Some(k)) => {
                        if has_vec {
                            conflict("a host-column index with a `_tv_vec` table")?;
                        }
                        Some((t, c, k))
                    }
                    (None, None, None) => {
                        if !has_vec {
                            conflict("an own-vector index with no `_tv_vec` table")?;
                        }
                        // triggers of ours cannot belong to an own-vector index
                        for suffix in TRIGGER_SUFFIXES {
                            let trigger = format!("{made_as}_tv_{suffix}");
                            match trigger_row(conn, &trigger)? {
                                Some((_, Some(sql)))
                                    if sql.contains(&format!("INTO \"{made_as}_tv_del\"")) =>
                                {
                                    conflict(&format!(
                                        "an own-vector index with the trigger `{trigger}` that writes its `_tv_del` table"
                                    ))?;
                                }
                                Some((_, None)) => conflict(&format!(
                                    "an own-vector index with the trigger `{trigger}` whose SQL cannot be read"
                                ))?,
                                _ => {}
                            }
                        }
                        None
                    }
                    _ => {
                        conflict("some of the host table, column and key are missing")?;
                        None
                    }
                };
                if let Some((t, c, k)) = host {
                    for suffix in TRIGGER_SUFFIXES {
                        let trigger = format!("{made_as}_tv_{suffix}");
                        let want = trigger_sql(&made_as, suffix, &t, &c, &k)?;
                        match trigger_row(conn, &trigger)? {
                            None => {}
                            Some((_, Some(sql))) if sql == want => ours.push(trigger),
                            Some((on, sql)) => {
                                let why = if sql.is_some() {
                                    "is not the text this index created (a renamed table or column, or another trigger)"
                                } else {
                                    "has SQL that this connection cannot read (an authorizer masks `sqlite_master.sql`)"
                                };
                                return Err(Error::Argument(format!(
                                "trigger `{trigger}` on `{on}` {why}: nothing was dropped; drop that trigger by hand, then drop the index again"
                            ))
                            .into());
                            }
                        }
                    }
                }
            }
            for trigger in &ours {
                conn.execute_batch(&format!("DROP TRIGGER IF EXISTS \"main\".\"{trigger}\""))?;
            }
            // never report a drop while one of our triggers is left to write into a table that is gone
            for trigger in &ours {
                if trigger_row(conn, trigger)?.is_some() {
                    return Err(Error::Argument(format!(
                        "the trigger `{trigger}` of the index is still there after its drop: nothing was dropped; drop it by hand and call `drop_index` again"
                    ))
                    .into());
                }
            }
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
        let sql = match &self.host {
            Some(Host {
                table: t, col: c, ..
            }) => {
                format!("SELECT count(*) FROM {t} WHERE {c} IS NOT NULL")
            }
            None => format!("SELECT count(*) FROM {}", self.t_vec),
        };
        let n: i64 = conn.query_row(&sql, [], |r| r.get(0))?;
        Ok(n as usize)
    }

    pub fn is_empty(&self, conn: &Connection) -> Result<bool> {
        Ok(self.len(conn)? == 0)
    }

    /// the live vectors that no segment holds yet
    pub fn tail_rows(&self, conn: &Connection) -> Result<usize> {
        let n: i64 = conn.query_row(
            &format!("SELECT count(*) {}", self.tail_part().2),
            [],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    /// The tail as a query part: the expressions of the id and of the vector, and the FROM and WHERE that select the rows. Own-vector mode:
    /// the rows of the vector table with `seg = 0`. Host-column mode: the host rows above the watermark, and the host rows marked in
    /// `<name>_tv_del` with `seg = 0` (changed since the segments were built), that have a vector.
    fn tail_part(&self) -> (String, String, String) {
        match &self.host {
            Some(Host {
                table: t,
                col: c,
                id: k,
                ..
            }) => (
                k.clone(),
                c.clone(),
                format!(
                    "FROM {t} WHERE {c} IS NOT NULL AND ({k} > (SELECT watermark FROM {m} WHERE k = 1)
                       OR {k} IN (SELECT id FROM {d} WHERE seg = 0))",
                    m = self.t_manifest,
                    d = self.t_del
                ),
            ),
            None => (
                "id".to_string(),
                "v".to_string(),
                format!("FROM {} WHERE seg = 0", self.t_vec),
            ),
        }
    }

    pub fn segment_count(&self, conn: &Connection) -> Result<usize> {
        let n: i64 = conn.query_row(&format!("SELECT count(*) FROM {}", self.t_seg), [], |r| {
            r.get(0)
        })?;
        Ok(n as usize)
    }

    /// Adds a vector, or replaces the one of this id. Part of the connection's transaction, if it has one.
    pub fn add(&self, conn: &Connection, id: i64, v: &[f32]) -> Result<()> {
        self.own_vectors("add")?;
        if v.len() != self.dim {
            return Err(Error::Argument(format!("dim {} != {}", v.len(), self.dim)).into());
        }
        if v.iter().any(|x| !x.is_finite()) {
            return Err(Error::Argument("a vector holds a NaN or an infinity".into()).into());
        }
        atomically(conn, || {
            self.check_instance(conn)?;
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
        self.own_vectors("delete")?;
        atomically(conn, || {
            self.check_instance(conn)?;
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

    /// the vectors of an index over a host column are written to the host table, not through the index
    fn own_vectors(&self, call: &str) -> Result<()> {
        match &self.host {
            Some(Host { table: t, .. }) => Err(Error::Argument(format!(
                "`{call}` is not available: this index reads the vectors of the host table {t}, write to the table"
            ))
            .into()),
            None => Ok(()),
        }
    }

    fn hide(&self, conn: &Connection, seg: i64, id: i64) -> Result<()> {
        conn.execute(
            &format!(
                "INSERT OR IGNORE INTO {} (seg, id) VALUES (?1, ?2)",
                self.t_del
            ),
            [seg, id],
        )?;
        // a host trigger can turn the insert into a no-op (`RAISE(IGNORE)`): the mark is read back, and a copy that stays visible is an
        // error, so the savepoint of the call rolls back
        let present: bool = conn.query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM {} WHERE seg = ?1 AND id = ?2)",
                self.t_del
            ),
            [seg, id],
            |r| r.get(0),
        )?;
        if !present {
            return Err(Error::Argument(format!(
                "the mark that hides id {id} in segment {seg} was not stored (a trigger of the host on `{}` ignored it): the change is refused",
                self.t_del
            ))
            .into());
        }
        Ok(())
    }

    /// the `(version, instance)` of the manifest
    fn manifest_version(&self, conn: &Connection) -> Result<(i64, i64)> {
        Ok(conn.query_row(
            &format!(
                "SELECT version, instance FROM {} WHERE k = 1",
                self.t_manifest
            ),
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// Builds one segment from the tail that the connection's snapshot holds, and writes nothing. It needs no write lock and may run on
    /// its own connection while others write. `None` when the tail is empty. In host-column mode the rows are read from the host table and
    /// the segment keeps their codes and links only.
    pub fn prepare_seal(&self, conn: &Connection) -> Result<Option<SealPlan>> {
        self.prepare_seal_observed(conn, &|| {})
    }

    /// `prepare_seal`, calling `during_build` from inside the graph build, for a test that checks what the build holds (no read lock).
    #[doc(hidden)]
    pub fn prepare_seal_observed(
        &self,
        conn: &Connection,
        during_build: &(dyn Fn() + Sync),
    ) -> Result<Option<SealPlan>> {
        // the snapshot is read and released first: the graph is built with no read lock held, so a writer is not kept waiting (rollback-journal
        // mode); the publish check refuses a plan that a later write made stale
        let read = reading(conn, || {
            self.check_instance(conn)?;
            self.read_tail(conn)
        })?;
        let Some(Tail {
            version,
            instance,
            watermark,
            rows,
            hashes,
            stored,
        }) = read
        else {
            return Ok(None);
        };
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
            &|_, _| {
                during_build();
                Ok(())
            },
        )?;
        let vers: Vec<i64> = rows.iter().map(|r| r.1).collect();
        // the builder keeps the rows in the order in which they were added, which is the order of `rows`
        let image = built_image_with(
            builder.finish(),
            self.dim,
            self.metric,
            graph,
            &vers,
            self.external(),
        );
        let new_watermark = rows
            .iter()
            .map(|r| r.0)
            .filter(|&id| id > watermark)
            .max()
            .unwrap_or(watermark);
        Ok(Some(SealPlan {
            source: self.t_vec.clone(),
            instance,
            version,
            rows,
            hashes,
            watermark,
            new_watermark,
            image,
        }))
    }

    /// the manifest and the tail rows as of the connection's snapshot, as owned values; `None` when the tail is empty
    fn read_tail(&self, conn: &Connection) -> Result<Option<Tail>> {
        let (version, watermark, instance): (i64, i64, i64) = conn.query_row(
            &format!(
                "SELECT version, watermark, instance FROM {} WHERE k = 1",
                self.t_manifest
            ),
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let sql = match &self.host {
            Some(Host {
                table: t,
                col: c,
                id: k,
                ..
            }) => format!(
                "SELECT h.{k}, COALESCE(d.ver, 0), h.{c} FROM {t} h LEFT JOIN {d} d ON d.seg = 0 AND d.id = h.{k}
                 WHERE h.{c} IS NOT NULL AND (h.{k} > ?1 OR d.id IS NOT NULL) ORDER BY h.{k}",
                d = self.t_del
            ),
            None => format!(
                "SELECT id, ver, v FROM {} WHERE seg = 0 ORDER BY id",
                self.t_vec
            ),
        };
        let mut rows = Vec::new();
        let mut hashes = Vec::new();
        let mut stored: Vec<Vec<f32>> = Vec::new();
        {
            let mut st = conn.prepare(&sql)?;
            let mut it = if self.host.is_some() {
                st.query([watermark])?
            } else {
                st.query([])?
            };
            while let Some(r) = it.next()? {
                rows.push((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?));
                let bytes = r.get::<_, Vec<u8>>(2)?;
                hashes.push(hash_of(&bytes));
                let v = vector_of(&bytes, self.dim, self.host_precision())?;
                stored.push(stored_form(&self.kernel, self.metric, &v));
            }
        }
        if rows.is_empty() {
            return Ok(None);
        }
        Ok(Some(Tail {
            version,
            instance,
            watermark,
            rows,
            hashes,
            stored,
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
        if plan.instance != self.instance {
            return Err(Error::Argument(
                "this plan was built by a handle of another instance of the index".into(),
            )
            .into());
        }
        atomically_unless(conn, || {
            self.check_instance(conn)?;
            // the instance: a plan of an index that was dropped and made again under the same name has the same version and tables
            if self.manifest_version(conn)? != (plan.version, plan.instance) {
                return Ok(false);
            }
            let mut gone = Vec::new();
            if self.host.is_some() {
                // a rolled back publish can bring a version back with another watermark, so the version alone does not say the tail is the one
                // that the plan read
                let watermark: i64 = conn.query_row(
                    &format!("SELECT watermark FROM {} WHERE k = 1", self.t_manifest),
                    [],
                    |r| r.get(0),
                )?;
                if watermark != plan.watermark || !self.hosted_rows_planned(conn, plan)? {
                    return Ok(false);
                }
                gone = self.refresh_changed(conn, plan)?;
            }
            let seg: i64 = conn.query_row(
                &format!(
                    "UPDATE {} SET next_seg = next_seg + 1, version = version + 1 WHERE k = 1 RETURNING next_seg - 1",
                    self.t_manifest
                ),
                [],
                |r| r.get(0),
            )?;
            kill_point!("seal.bumped");
            if self.host.is_some() {
                self.absorb_marks(conn, plan)?;
            }
            // a planned row that the host no longer has (an insert that was rolled back) is not in the segment's answer
            for &id in &gone {
                self.hide(conn, seg, id)?;
            }
            // a statement that a host trigger turned into a no-op (`RAISE(IGNORE)`) changed no row: the publish is refused and rolled back
            let inserted = conn.execute(
                &format!(
                    "INSERT INTO {} (id, uid, n) VALUES (?1, random(), ?2)",
                    self.t_seg
                ),
                params![seg, plan.rows.len() as i64],
            )?;
            if inserted != 1 {
                return Ok(false);
            }
            kill_point!("seal.segment_row");
            self.write_image(conn, seg, &plan.image, "seal")?;
            if self.host.is_some() {
                let moved = conn.execute(
                    &format!("UPDATE {} SET watermark = ?1 WHERE k = 1", self.t_manifest),
                    [plan.new_watermark],
                )?;
                kill_point!("seal.end");
                return Ok(moved == 1);
            }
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
            kill_point!("seal.end");
            Ok(true)
        })
    }

    /// Host-column mode: the new watermark covers every host row between the old one and itself only when the plan read them all. A row
    /// that was inserted into that range after the plan read the table would be lost to the tail, so the publish is refused (prepare again).
    fn hosted_rows_planned(&self, conn: &Connection, plan: &SealPlan) -> Result<bool> {
        let Some(Host {
            table: t,
            col: c,
            id: k,
            ..
        }) = &self.host
        else {
            return Ok(true);
        };
        let planned: HashSet<i64> = plan.rows.iter().map(|r| r.0).collect();
        let mut st = conn.prepare(&format!(
            "SELECT {k} FROM {t} WHERE {c} IS NOT NULL AND {k} > ?1 AND {k} <= ?2"
        ))?;
        let mut it = st.query([plan.watermark, plan.new_watermark])?;
        while let Some(r) = it.next()? {
            if !planned.contains(&r.get::<_, i64>(0)?) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Host-column mode, at a publish: a row that the plan read and that now holds other bytes (a write that a rollback undid and another
    /// write replaced leaves no mark, and the manifest `version` does not move) gets a fresh mark, so the segment does not absorb it and the
    /// tail keeps it. The check reads the planned rows of the host once more, inside the publish; a row that is gone has its mark already.
    fn refresh_changed(&self, conn: &Connection, plan: &SealPlan) -> Result<Vec<i64>> {
        let Some(Host {
            table: t,
            col: c,
            id: k,
            ..
        }) = &self.host
        else {
            return Ok(Vec::new());
        };
        let mut read = conn.prepare(&format!("SELECT {c} FROM {t} WHERE {k} = ?1"))?;
        let mut gone = Vec::new();
        for (&(id, _), &hash) in plan.rows.iter().zip(&plan.hashes) {
            let now: Option<Option<Vec<u8>>> = read.query_row([id], |r| r.get(0)).optional()?;
            match now.flatten() {
                Some(b) if hash_of(&b) != hash => self.mark(conn, id)?,
                Some(_) => {}
                None => gone.push(id),
            }
        }
        Ok(gone)
    }

    /// a fresh `seg = 0` mark of a host row: the row is searched from the host and hidden in every segment
    fn mark(&self, conn: &Connection, id: i64) -> Result<()> {
        conn.execute(
            &format!(
                "INSERT INTO {} (seg, id, ver) VALUES (0, ?1, random()) ON CONFLICT (seg, id) DO UPDATE SET ver = excluded.ver",
                self.t_del
            ),
            [id],
        )?;
        Ok(())
    }

    /// Host-column mode, at a publish: the marks of `<name>_tv_del` with `seg = 0` whose row the plan read as it still is (same `ver`) are
    /// absorbed by the new segment, so they become marks on the older segments that hold a stale copy. A mark of a row that changed after the
    /// plan read it stays: it hides every segment, the new one included, and the tail scans the row from the host. A mark above the old
    /// watermark whose row is not in the plan belongs to a row that no segment holds, and goes.
    fn absorb_marks(&self, conn: &Connection, plan: &SealPlan) -> Result<()> {
        let planned: HashMap<i64, i64> = plan.rows.iter().copied().collect();
        let marks: HashMap<i64, i64> = {
            let mut st =
                conn.prepare(&format!("SELECT id, ver FROM {} WHERE seg = 0", self.t_del))?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<std::result::Result<_, _>>()?
        };
        // The rows of the plan at or below the old watermark are the ones that an older segment may hold a copy of (the plan has them
        // because of a mark). They move to the new segment unless their mark now has another `ver`: an absent mark is a write that a
        // rollback undid, and the row holds what the plan read (`refresh_changed`), so the older copy is hidden all the same.
        let moved: Vec<i64> = plan
            .rows
            .iter()
            .filter(|&&(id, ver)| id <= plan.watermark && marks.get(&id).is_none_or(|&m| m == ver))
            .map(|r| r.0)
            .collect();
        // the older images are read only when a row needs a mark on them: an append-only seal does not load them under the write lock
        if !moved.is_empty() {
            let old_segments = self.segments(conn, &mut || false)?.unwrap_or_default();
            for id in moved {
                // only a segment that holds a copy needs the mark
                for (s, segment) in &old_segments {
                    if segment.row_of(id).is_some() {
                        self.hide(conn, *s, id)?;
                    }
                }
            }
        }
        for (id, ver) in marks {
            let absorbed = planned.get(&id) == Some(&ver);
            let unheld = !planned.contains_key(&id) && id > plan.watermark;
            if absorbed || unheld {
                conn.execute(
                    &format!("DELETE FROM {} WHERE seg = 0 AND id = ?1", self.t_del),
                    [id],
                )?;
            }
        }
        Ok(())
    }

    /// Seals the tail into a segment (`prepare_seal` and `publish`, on this connection). False when the tail is empty.
    pub fn seal(&self, conn: &Connection) -> Result<bool> {
        match self.prepare_seal(conn)? {
            Some(plan) => self.publish(conn, &plan),
            None => Ok(false),
        }
    }

    /// Writes the image of segment `seg` as parts of `(seg, part, bytes)`, in the caller's transaction. A part is at most `PART_BYTES` and at
    /// most half of the connection's `SQLITE_LIMIT_LENGTH`, so no value is longer than the limit whatever the size of the image.
    fn write_image(&self, conn: &Connection, seg: i64, image: &[u8], _step: &str) -> Result<()> {
        let limit = conn.limit(Limit::SQLITE_LIMIT_LENGTH)?.max(2) as usize;
        let part = PART_BYTES.min(limit / 2);
        let mut st = conn.prepare_cached(&format!(
            "INSERT INTO {} (seg, part, bytes) VALUES (?1, ?2, ?3)",
            self.t_img
        ))?;
        for (k, bytes) in image.chunks(part).enumerate() {
            st.execute(params![seg, k as i64, bytes])?;
            kill_point!("{_step}.image_part.{k}");
        }
        Ok(())
    }

    /// The image of segment `seg`: its parts in order. A one-part image is returned as read, with no copy.
    fn read_image(&self, conn: &Connection, seg: i64) -> Result<Vec<u8>> {
        let mut st = conn.prepare_cached(&format!(
            "SELECT bytes FROM {} WHERE seg = ?1 ORDER BY part",
            self.t_img
        ))?;
        let mut rows = st.query([seg])?;
        let mut image: Vec<u8> = match rows.next()? {
            Some(r) => r.get(0)?,
            None => {
                return Err(
                    Error::corrupt("VEC", format!("segment {seg} has no image rows")).into(),
                );
            }
        };
        while let Some(r) = rows.next()? {
            image.extend_from_slice(r.get_ref(0)?.as_blob().map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Null,
                    Box::new(e),
                )
            })?);
        }
        Ok(image)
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
                    let image = self.read_image(conn, id)?;
                    let s = Arc::new(Segment::from_hosted_image(
                        image,
                        std::path::Path::new(&format!("<segment {id} of the database>")),
                        self.order,
                    )?);
                    if s.info().external != self.external()
                        || s.info().sq8_only != self.cfg.graph.sq8_only
                    {
                        return Err(Error::corrupt(
                            "VEC",
                            format!("segment {id} does not match the mode of the index (own vectors, the host column or codes only)"),
                        )
                        .into());
                    }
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
        // `seg = 0` marks (host-column mode) hide the id in every segment
        let mut st = conn.prepare(&format!(
            "SELECT id FROM {} WHERE seg = ?1 OR seg = 0",
            self.t_del
        ))?;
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
    /// wrote it. In host-column mode the candidates of the segments are rescored from the host column, in the same snapshot.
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
        // the codes-only mode scores every sealed row on its codes: no rescore, no host read for the segments
        let host_rows = self
            .host
            .as_ref()
            .filter(|_| self.external())
            .map(|h| HostRows {
                conn,
                sql: format!("SELECT {} FROM {} WHERE {} = ?1", h.col, h.table, h.id),
                prec: h.prec,
                error: RefCell::new(None),
            });
        let params = match &host_rows {
            Some(rows) => params.vectors(rows),
            None => *params,
        };
        // the reads of the tail, the segments and the tombstones share one snapshot: a commit of another connection between them could hide a
        // segment row whose replacement the tail read missed
        let lists = if self.external() {
            // the rescore reads the host rows, so the whole search stays in the snapshot
            reading(conn, || {
                let snap = self.read_snapshot(conn, &params, scratch)?;
                self.answer(snap, query, &params, ef, scratch, host_rows.as_ref())
            })?
        } else {
            // everything that the walk needs is read first and the savepoint is released: the walk and the filter callbacks run with no
            // read lock held
            let snap = reading(conn, || self.read_snapshot(conn, &params, scratch))?;
            self.answer(snap, query, &params, ef, scratch, None)?
        };
        Ok(merge(lists, params.k))
    }
}

/// what a search reads of one snapshot: the tail rows, the segments, and the rows of each segment that a mark hides
struct Snapshot {
    tail: Vec<(i64, Vec<f32>)>,
    segments: Loaded,
    hidden: Vec<(Vec<u64>, usize)>,
}

impl SqliteIndex {
    fn read_snapshot(
        &self,
        conn: &Connection,
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
    ) -> Result<Snapshot> {
        let mut tail = Vec::new();
        // the tail first, as the view of a tier does
        // codes only over a host column: a search that finds no tail row reads nothing of the host column (the probe names no column), unless a
        // `seg = -1` mark exists. The mark is a hint, not a fact: the backfill and the insert trigger run under the caller's authorizer, and a
        // masked read is NULL, so a row that holds a vector may be marked. The marked rows that the probe left out are therefore confirmed
        // against the column, and one that holds a vector is a tail row. A connection that denies the column cannot load a tail anyway: its marks stand.
        let tail_possible = match &self.host {
            Some(Host {
                table: t,
                id: k,
                col: c,
                ..
            }) if self.cfg.graph.sq8_only => {
                let fresh_rows = format!(
                    "({k} > (SELECT watermark FROM {m} WHERE k = 1) OR {k} IN (SELECT id FROM {d} WHERE seg = 0))",
                    m = self.t_manifest,
                    d = self.t_del
                );
                let exists = |sql: String| conn.query_row(&sql, [], |r| r.get::<_, bool>(0));
                let unmarked = exists(format!(
                    "SELECT EXISTS (SELECT 1 FROM {t} WHERE {fresh_rows} AND NOT EXISTS (SELECT 1 FROM {d} WHERE seg = -1 AND id = {t}.{k}))",
                    d = self.t_del
                ))?;
                if unmarked
                    || !exists(format!(
                        "SELECT EXISTS (SELECT 1 FROM {} WHERE seg = -1)",
                        self.t_del
                    ))?
                {
                    unmarked
                } else {
                    match exists(format!(
                        "SELECT EXISTS (SELECT 1 FROM {t} WHERE {fresh_rows} AND {c} IS NOT NULL)"
                    )) {
                        Ok(b) => b,
                        Err(rusqlite::Error::SqliteFailure(e, _))
                            if e.code == rusqlite::ErrorCode::AuthorizationForStatementDenied =>
                        {
                            false
                        }
                        Err(e) => return Err(e.into()),
                    }
                }
            }
            _ => true,
        };
        if params.freshness == Freshness::Fresh && tail_possible {
            let (id, v, from) = self.tail_part();
            let mut st = conn.prepare(&format!("SELECT {id}, {v} {from}"))?;
            let mut it = st.query([])?;
            while let Some(r) = it.next()? {
                if scratch.poll_before(params.context, 1) {
                    return Err(cancelled(Vec::new(), params).into());
                }
                tail.push((
                    r.get(0)?,
                    vector_of(&r.get::<_, Vec<u8>>(1)?, self.dim, self.host_precision())?,
                ));
            }
        }
        let ctx = params.context;
        let Some(segments) = self.segments(conn, &mut || scratch.poll_now(ctx))? else {
            return Err(cancelled(Vec::new(), params).into());
        };
        let mut hidden = Vec::with_capacity(segments.len());
        for (id, segment) in &segments {
            if scratch.poll_now(params.context) {
                return Err(cancelled(Vec::new(), params).into());
            }
            hidden.push(self.hidden_bits(conn, *id, segment)?);
        }
        Ok(Snapshot {
            tail,
            segments,
            hidden,
        })
    }

    /// the lists of the tail and of the segments for a query: the exact scan of the tail, then the walks (with the host rescore, if any)
    fn answer(
        &self,
        snap: Snapshot,
        query: &[f32],
        params: &SearchParams<'_>,
        ef: usize,
        scratch: &mut Scratch,
        host_rows: Option<&HostRows<'_>>,
    ) -> Result<Vec<Vec<Hit>>> {
        let mut lists = Vec::new();
        if !snap.tail.is_empty() {
            let tail = FlatIndex::new(self.dim, self.metric)?;
            for (id, v) in &snap.tail {
                tail.add(*id, v)?;
            }
            let ctx = params.context;
            match tail.search_polled(query, params.k, params.filter, &mut || {
                scratch.poll_before(ctx, 1)
            })? {
                Some(hits) => lists.push(hits),
                None => return Err(cancelled(lists, params).into()),
            }
        }
        // a read that ended after the context did must not end in an empty success when every segment is hidden
        if scratch.poll_now(params.context) {
            return Err(cancelled(lists, params).into());
        }
        let sources: Vec<Source<'_>> = snap
            .segments
            .iter()
            .zip(&snap.hidden)
            .filter(|((_, segment), (_, dead))| *dead < segment.info().n)
            .map(|((_, segment), (bits, dead))| Source {
                segment,
                hidden: (*dead > 0).then_some(Hidden::Bits(bits.as_slice())),
                ef,
            })
            .collect();
        search_sources(&sources, query, params, ef, scratch, &mut lists);
        if let Some(e) = host_rows.and_then(|h| h.error.take()) {
            return Err(e.into());
        }
        if scratch.poll_stopped() {
            return Err(cancelled(lists, params).into());
        }
        Ok(lists)
    }
}

/// The host column as a `VectorSource`: one point read of the host row per rescored candidate, on the search's own connection. A SQLite
/// error is kept and the candidate counts as missing, and the search returns the error when it is done.
struct HostRows<'c> {
    conn: &'c Connection,
    sql: String,
    prec: HostPrecision,
    error: RefCell<Option<rusqlite::Error>>,
}

impl VectorSource for HostRows<'_> {
    fn row(&self, id: i64, out: &mut [f32]) -> bool {
        let mut read = || -> rusqlite::Result<bool> {
            let mut st = self.conn.prepare_cached(&self.sql)?;
            let mut rows = st.query([id])?;
            let Some(r) = rows.next()? else {
                return Ok(false);
            };
            match r.get_ref(0)? {
                rusqlite::types::ValueRef::Blob(b)
                    if b.len() == out.len() * self.prec.bytes_per_dim() =>
                {
                    self.prec.widen(b, out);
                    Ok(true)
                }
                _ => Ok(false),
            }
        };
        match read() {
            Ok(found) => found,
            Err(e) => {
                self.error.borrow_mut().get_or_insert(e);
                false
            }
        }
    }
}

/// One segment that a merge makes: its rows and its image.
struct MergeOut {
    /// `(id, ver)` of each row of the image, in row order (host-column mode: `ver` 0)
    rows: Vec<(i64, i64)>,
    image: Vec<u8>,
}

/// What `prepare_merge` built: the live rows of the segments that the rules picked, as one segment image, or several when the rows do not
/// fit in one segment (`max_segment_rows`). Hand it to [`SqliteIndex::publish_merge`].
pub struct MergePlan {
    /// the vector table of the index that built it: a plan is published to that index only
    source: String,
    instance: i64,
    /// `(id, uid)` of each input segment: the plan is stale when one is gone or was replaced
    inputs: Vec<(i64, i64)>,
    /// the rows of each input that a mark hid when the plan read it (the live rows are the others)
    seen: Vec<Vec<u64>>,
    /// the new segments, in id order; none when every row of the inputs was hidden: the merge only drops them
    outputs: Vec<MergeOut>,
}

impl MergePlan {
    /// the rows that the merged segments hold
    pub fn rows(&self) -> usize {
        self.outputs.iter().map(|o| o.rows.len()).sum()
    }

    /// the segments that it replaces
    pub fn inputs(&self) -> usize {
        self.inputs.len()
    }

    /// the segments that it makes
    pub fn outputs(&self) -> usize {
        self.outputs.len()
    }
}

/// what `prepare_merge` reads of one snapshot
struct MergeRead {
    /// the segments that the pick took, with their `uid` and hidden rows
    inputs: Vec<(i64, i64)>,
    seen: Vec<Vec<u64>>,
    /// `(id, ver, vector)` of the live rows of the inputs, by id
    rows: Vec<(i64, i64, Vec<f32>)>,
}

/// What [`SqliteIndex::maintain`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Maintained {
    /// segments sealed from the tail
    pub sealed: usize,
    /// merges published
    pub merged: usize,
}

impl SqliteIndex {
    /// the `instance` of the manifest on this connection
    fn instance_in(&self, conn: &Connection) -> Result<i64> {
        Ok(conn.query_row(
            &format!("SELECT instance FROM {} WHERE k = 1", self.t_manifest),
            [],
            |r| r.get(0),
        )?)
    }

    /// refuses a database whose index is not the one that this handle was made for (dropped and made again, perhaps with another dimension)
    fn check_instance(&self, conn: &Connection) -> Result<()> {
        if self.instance_in(conn)? != self.instance {
            return Err(Error::Argument(
                "this handle belongs to an index that was dropped and made again: open the index again".into(),
            )
            .into());
        }
        Ok(())
    }

    /// the most rows that one segment may hold: `max_segment_rows`, or what the format can address when it is 0 (automatic)
    fn row_cap(&self) -> usize {
        match self.cfg.max_segment_rows {
            0 => {
                let links =
                    2 * self.cfg.graph.m as usize + usize::from(self.cfg.graph.outside_draws > 0);
                ((i32::MAX as usize - 8) / self.dim.max(links)).max(1)
            }
            r => r as usize,
        }
    }

    /// Picks the segments to merge by the rules of the file tier (`max_segments`, `merge_fan`, `dead_fraction`, `merge_trigger_ratio`;
    /// `force`: every segment that has hidden rows or room, when that drops a row or leaves fewer segments) and builds their live rows into
    /// new segments of at most `max_segment_rows` rows each (one, unless the rows do not fit in one). Writes nothing and holds no lock while
    /// it builds. `None` when no merge is due.
    ///
    /// The plan is built from committed state: the connection must not be inside a transaction (the rows of an open write could be rolled
    /// back after the plan dropped a copy for them). Own-vector mode reads the live vectors from `<name>_tv_vec`; host-column mode reads
    /// them from the host column, one point read per row. A handle whose index was dropped and made again is refused.
    pub fn prepare_merge(&self, conn: &Connection, force: bool) -> Result<Option<MergePlan>> {
        if !conn.is_autocommit() {
            return Err(Error::Argument(
                "a merge is built from committed state: call prepare_merge outside a transaction"
                    .into(),
            )
            .into());
        }
        let Some(read) = reading(conn, || {
            self.check_instance(conn)?;
            self.read_merge(conn, force)
        })?
        else {
            return Ok(None);
        };
        let MergeRead { inputs, seen, rows } = read;
        let cap = self.row_cap();
        let graph = self.cfg.graph;
        let mut outputs = Vec::new();
        // balanced pieces: the fewest segments that the cap allows, of nearly equal size, in the order of the ids
        let pieces = rows.len().div_ceil(cap);
        for piece in 0..pieces {
            let (from, to) = (
                rows.len() * piece / pieces,
                rows.len() * (piece + 1) / pieces,
            );
            let part = &rows[from..to];
            let mut builder = GraphBuilder::new(self.dim, self.metric, self.kernel, &graph)?;
            let stored: Vec<Vec<f32>> = part
                .iter()
                .map(|r| stored_form(&self.kernel, self.metric, &r.2))
                .collect();
            // the rows go in by id, as in a seal, with the stored form passed as a raw row (`false`), so a merge of the rows of a seal
            // gives the graph of that seal
            builder.add_many(
                part.len(),
                &|i| (part[i].0, stored[i].as_slice()),
                false,
                self.cfg.build_threads as usize,
                &mut Pace::new(),
                &|_, _| Ok(()),
            )?;
            let vers: Vec<i64> = part.iter().map(|r| r.1).collect();
            let image = built_image_with(
                builder.finish(),
                self.dim,
                self.metric,
                graph,
                &vers,
                self.external(),
            );
            outputs.push(MergeOut {
                rows: part.iter().map(|r| (r.0, r.1)).collect(),
                image,
            });
        }
        Ok(Some(MergePlan {
            source: self.t_vec.clone(),
            instance: self.instance,
            inputs,
            seen,
            outputs,
        }))
    }

    /// what a merge must be able to read of tiervec's own tables, checked at the plan and again at the publish: the segment column of the
    /// tombstones (a masked one reads as no mark, so a hidden row would come back) and, in own-vector mode, the segment column of the
    /// vector table (a masked one reads as no live vector, so the inputs would be deleted with the only copy of their vectors)
    fn require_merge_columns(&self, conn: &Connection) -> Result<()> {
        require_readable(
            conn,
            &self.t_del,
            "seg",
            "a merge that cannot read the marks of a segment would bring back rows that were hidden",
        )?;
        match &self.host {
            None => require_readable(
                conn,
                &self.t_vec,
                "seg",
                "a merge that cannot read which segment holds a vector would delete its inputs with the only copy of those vectors",
            )?,
            // the swap drops the marks of host rows that are gone: a masked key makes every row look gone, and its mark would be dropped
            Some(h) => require_readable(
                conn,
                &h.table,
                &h.id,
                "a merge that cannot read the key of the host rows would drop the marks of rows that still exist",
            )?,
        }
        Ok(())
    }

    fn read_merge(&self, conn: &Connection, force: bool) -> Result<Option<MergeRead>> {
        self.require_merge_columns(conn)?;
        let segments = self.segments(conn, &mut || false)?.unwrap_or_default();
        let mut hidden = Vec::with_capacity(segments.len());
        for (id, segment) in &segments {
            hidden.push(self.hidden_bits(conn, *id, segment)?);
        }
        let shapes: Vec<Shape> = segments
            .iter()
            .zip(&hidden)
            .map(|((_, s), (_, dead))| Shape {
                n: s.info().n,
                dead: *dead,
            })
            .collect();
        // the whole selection of the file tier is taken: its rows are cut into segments of at most the cap afterwards
        let Some(mut idx) = pick(&shapes, force, self.row_cap(), &self.cfg) else {
            return Ok(None);
        };
        if idx.is_empty() {
            return Ok(None);
        }
        idx.sort_unstable();
        let uids: HashMap<i64, i64> = {
            let mut st = conn.prepare(&format!("SELECT id, uid FROM {}", self.t_seg))?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<std::result::Result<_, _>>()?
        };
        let mut inputs = Vec::new();
        let mut seen = Vec::new();
        let mut rows: Vec<(i64, i64, Vec<f32>)> = Vec::new();
        for &i in &idx {
            let seg = segments[i].0;
            inputs.push((seg, uids[&seg]));
            seen.push(hidden[i].0.clone());
        }
        match &self.host {
            None => {
                let mut st = conn.prepare(&format!(
                    "SELECT id, ver, v FROM {} WHERE seg = ?1",
                    self.t_vec
                ))?;
                for &(seg, _) in &inputs {
                    let mut it = st.query([seg])?;
                    while let Some(r) = it.next()? {
                        rows.push((
                            r.get(0)?,
                            r.get(1)?,
                            vector_of(&r.get::<_, Vec<u8>>(2)?, self.dim, HostPrecision::F32)?,
                        ));
                    }
                }
            }
            Some(h) => {
                let mut read = conn.prepare(&format!(
                    "SELECT {} FROM {} WHERE {} = ?1",
                    h.col, h.table, h.id
                ))?;
                for (&i, bits) in idx.iter().zip(&seen) {
                    let segment = &segments[i].1;
                    for (row, &id) in segment.ids.iter().enumerate() {
                        if bits[row >> 6] >> (row & 63) & 1 == 1 {
                            continue;
                        }
                        // a row that the host changed or deleted has a mark and was skipped above (a write to NULL is such a change: its trigger
                        // marks it). A row with no mark whose vector cannot be read (an authorizer hides the column, a short blob) is not
                        // dropped: the plan is refused, because the publish would delete the only segment that holds it
                        let bytes: Option<Option<Vec<u8>>> =
                            read.query_row([id], |r| r.get(0)).optional()?;
                        match bytes
                            .flatten()
                            .filter(|b| b.len() == self.dim * self.host_precision().bytes_per_dim())
                        {
                            Some(b) => {
                                rows.push((id, 0, vector_of(&b, self.dim, self.host_precision())?))
                            }
                            None => {
                                return Err(Error::Argument(format!(
                                    "the host row {id} has no readable vector of {} floats and no mark: the merge is refused so that its segment is kept",
                                    self.dim
                                ))
                                .into());
                            }
                        }
                    }
                }
            }
        }
        rows.sort_by_key(|r| r.0);
        Ok(Some(MergeRead { inputs, seen, rows }))
    }

    /// Publishes a merge in one savepoint: the new segments replace the inputs, whose rows of `<name>_tv_del` go with them. False, with
    /// nothing changed, when the plan is stale: an input is gone or was replaced, the index was dropped and made again (the handle and the plan
    /// must both belong to the instance in the database), or a copy that the plan left out is no longer hidden (a rollback); prepare again.
    /// A seal or a merge that published since the plan read does not make it stale: a row that was hidden in an input after the plan read it
    /// is hidden in the new segments too. In host-column mode the swap also drops the `seg = 0` marks of host rows that are gone and that no
    /// surviving segment holds, so the marks do not grow with the history of deletes.
    ///
    /// Transaction: unlike `prepare_merge`, which needs a connection outside a transaction, `publish_merge` may run inside the host's own
    /// transaction (`BEGIN`, the host's writes, `publish_merge`, `COMMIT`): the swap is one savepoint of it, so it commits or rolls back with
    /// the host's work. The plan is still built outside one.
    ///
    /// Results: `Ok(true)` published; `Ok(false)` the plan is stale (an input is consumed or replaced, or a copy it left out is no longer
    /// hidden), nothing changed, and a retry plans again from the current state; `Err` the plan cannot belong to this index: it was built by
    /// another index or by a handle of another instance (the index was dropped and made again), or the handle itself is of a dropped instance,
    /// and no retry of the same plan helps: open the index again and call `prepare_merge`. A caller that retries only on `Ok(false)` must treat
    /// the `Err` as such a mismatch. It also fails, naming the column, when an SQLite authorizer hides a column that the merge depends on
    /// (see `# Columns that a connection must read`).
    pub fn publish_merge(&self, conn: &Connection, plan: &MergePlan) -> Result<bool> {
        if plan.source != self.t_vec {
            return Err(Error::Argument(format!(
                "a plan of the index with the vector table {} cannot be published to the one with {}",
                plan.source, self.t_vec
            ))
            .into());
        }
        if plan.instance != self.instance {
            return Err(Error::Argument(
                "this plan was built by a handle of another instance of the index".into(),
            )
            .into());
        }
        atomically_unless(conn, || {
            self.check_instance(conn)?;
            self.require_merge_columns(conn)?;
            for &(id, uid) in &plan.inputs {
                let found: i64 = conn.query_row(
                    &format!(
                        "SELECT count(*) FROM {} WHERE id = ?1 AND uid = ?2",
                        self.t_seg
                    ),
                    [id, uid],
                    |r| r.get(0),
                )?;
                if found == 0 {
                    return Ok(false);
                }
            }
            // what the inputs hide now: a copy that the plan left out must still be hidden; a copy that the plan took and a write has hidden
            // since is hidden in the new segments as well
            let segments = self.segments(conn, &mut || false)?.unwrap_or_default();
            let mut newly: Vec<i64> = Vec::new();
            for (&(seg, _), before) in plan.inputs.iter().zip(&plan.seen) {
                let Some((_, segment)) = segments.iter().find(|(s, _)| *s == seg) else {
                    return Ok(false);
                };
                let (now, _) = self.hidden_bits(conn, seg, segment)?;
                for (w, (&b, &n)) in before.iter().zip(&now).enumerate() {
                    if b & !n != 0 {
                        return Ok(false);
                    }
                    let mut fresh = n & !b;
                    while fresh != 0 {
                        let bit = fresh.trailing_zeros() as usize;
                        newly.push(segment.ids[w * 64 + bit]);
                        fresh &= fresh - 1;
                    }
                }
            }
            let made = plan.outputs.len() as i64;
            let first_seg: i64 = conn.query_row(
                &format!(
                    "UPDATE {} SET next_seg = next_seg + ?1, version = version + 1 WHERE k = 1 RETURNING next_seg - ?1",
                    self.t_manifest
                ),
                [made.max(1)],
                |r| r.get(0),
            )?;
            kill_point!("merge.bumped");
            let list = plan
                .inputs
                .iter()
                .map(|i| i.0.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let removed = conn.execute(
                &format!("DELETE FROM {} WHERE id IN ({list})", self.t_seg),
                [],
            )?;
            if removed != plan.inputs.len() {
                return Ok(false);
            }
            conn.execute(
                &format!("DELETE FROM {} WHERE seg IN ({list})", self.t_img),
                [],
            )?;
            conn.execute(
                &format!("DELETE FROM {} WHERE seg IN ({list})", self.t_del),
                [],
            )?;
            kill_point!("merge.inputs_removed");
            let mut planned: HashMap<i64, i64> = HashMap::new();
            for (k, out) in plan.outputs.iter().enumerate() {
                let new_seg = first_seg + k as i64;
                let inserted = conn.execute(
                    &format!(
                        "INSERT INTO {} (id, uid, n) VALUES (?1, random(), ?2)",
                        self.t_seg
                    ),
                    params![new_seg, out.rows.len() as i64],
                )?;
                // a host trigger that ignores the insert would leave the rows in no segment once the inputs are gone
                if inserted != 1 {
                    return Ok(false);
                }
                kill_point!("merge.segment_row.{k}");
                self.write_image(conn, new_seg, &out.image, "merge")?;
                for &(id, ver) in &out.rows {
                    planned.insert(id, new_seg);
                    if self.host.is_none() {
                        let mut take = conn.prepare_cached(&format!(
                            "UPDATE {} SET seg = ?1 WHERE id = ?2 AND ver = ?3 AND seg IN ({list})",
                            self.t_vec
                        ))?;
                        // a vector that was written or deleted since the plan read it is not the one of the segment: its copy there is hidden
                        if take.execute(params![new_seg, id, ver])? == 0 {
                            self.hide(conn, new_seg, id)?;
                        }
                    }
                }
            }
            kill_point!("merge.rows_moved");
            if self.host.is_none() {
                let orphans: i64 = conn.query_row(
                    &format!("SELECT count(*) FROM {} WHERE seg IN ({list})", self.t_vec),
                    [],
                    |r| r.get(0),
                )?;
                if orphans > 0 {
                    // a live vector that the plan did not read still points at an input: refuse, and the savepoint is rolled back
                    return Ok(false);
                }
            }
            for id in newly {
                if let Some(&new_seg) = planned.get(&id) {
                    self.hide(conn, new_seg, id)?;
                }
            }
            if self.host.is_some() {
                self.reclaim_marks(conn, &segments, &plan.inputs, &planned)?;
            }
            kill_point!("merge.end");
            Ok(true)
        })
    }

    /// Host-column mode, at the end of a merge swap: drops the `seg = 0` marks that nothing needs any more. A mark hides an id in every
    /// segment, and is needed while a segment still holds a copy of the id or the host row is still there (the tail reads it). Once the host
    /// row is gone and the merge removed the last segment copy, the mark only costs: `hidden_bits` reads every mark for every segment, so
    /// the search work would grow with the history of deletes. `segments` are the segments as read before the swap, `inputs` those that the
    /// swap removed, `planned` the ids of the new segments (a copy there keeps its mark until a later merge).
    fn reclaim_marks(
        &self,
        conn: &Connection,
        segments: &Loaded,
        inputs: &[(i64, i64)],
        planned: &HashMap<i64, i64>,
    ) -> Result<()> {
        let Some(Host {
            table: t, id: k, ..
        }) = &self.host
        else {
            return Ok(());
        };
        // the existence of the row is tested, not its vector: a vector column that an authorizer masks must not make every mark look free.
        // Both tables have an alias that no table name can take (an alias hides the table name in its scope), so a host table named like
        // the outer table cannot capture the correlated reference
        let candidates: Vec<i64> = {
            let mut st = conn.prepare(&format!(
                "SELECT tv_mark.id FROM {d} AS tv_mark WHERE tv_mark.seg = 0 AND NOT EXISTS (SELECT 1 FROM {t} AS tv_host WHERE tv_host.{k} = tv_mark.id)",
                d = self.t_del
            ))?;
            st.query_map([], |r| r.get(0))?
                .collect::<std::result::Result<_, _>>()?
        };
        let mut drop = conn.prepare(&format!(
            "DELETE FROM {} WHERE seg = 0 AND id = ?1",
            self.t_del
        ))?;
        for id in candidates {
            let kept = planned.contains_key(&id)
                || segments.iter().any(|(s, segment)| {
                    !inputs.iter().any(|i| i.0 == *s) && segment.row_of(id).is_some()
                });
            if !kept {
                drop.execute([id])?;
            }
        }
        Ok(())
    }

    /// One merge, if one is due by the rules of the settings (`prepare_merge` and `publish_merge`, on this connection). False when none was
    /// due or the plan was stale. Call it outside a transaction.
    pub fn merge(&self, conn: &Connection) -> Result<bool> {
        match self.prepare_merge(conn, false)? {
            Some(plan) => self.publish_merge(conn, &plan),
            None => Ok(false),
        }
    }

    /// One merge that takes every segment with hidden rows or room, when that drops a row or leaves fewer segments (`merge_now` of the
    /// file tier).
    pub fn merge_now(&self, conn: &Connection) -> Result<bool> {
        match self.prepare_merge(conn, true)? {
            Some(plan) => self.publish_merge(conn, &plan),
            None => Ok(false),
        }
    }

    /// The work that a host does when it is idle (HumemDB: the call that follows a commit): seals the tail when it holds `tail_limit`
    /// rows, then merges while the rules say one is due. Call it outside a transaction (it is refused inside one, before it changes
    /// anything; `seal` alone may run inside one); it holds the write lock only for each publish. A stale plan (another connection published
    /// first) ends the step; the next call plans again.
    pub fn maintain(&self, conn: &Connection) -> Result<Maintained> {
        if !conn.is_autocommit() {
            return Err(Error::Argument(
                "maintain builds from committed state: call it outside a transaction".into(),
            )
            .into());
        }
        let mut done = Maintained::default();
        if self.tail_rows(conn)? >= self.cfg.tail_limit as usize && self.seal(conn)? {
            done.sealed += 1;
        }
        // every merge removes at least one segment or a hidden row, so the loop ends; the bound keeps a host that churns from looping here
        for _ in 0..=self.segment_count(conn)? {
            if !self.merge(conn)? {
                break;
            }
            done.merged += 1;
        }
        Ok(done)
    }
}
