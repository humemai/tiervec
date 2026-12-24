//! The SQL of SQLite's `vec1` on tiervec (issue #500): a virtual table module, `tiervec` (and `vec1` when the real `vec1` is not loaded in
//! the connection), with `vec1`'s search syntax, its scalar functions and its `rebuild` command, so that a `vec1` user can switch without
//! changing the SQL. The surface and the deliberate differences are in `docs/SQLITE-EXTENSION.md`; this is the code.
//!
//! One adapter: the module calls [`SqliteIndex`] and has no index logic of its own. For `CREATE VIRTUAL TABLE t USING tiervec(vector, m0)`:
//!
//! | table | holds |
//! |---|---|
//! | `t_tv_base` | `id INTEGER PRIMARY KEY, v BLOB, c0, ...`: the rows, and the host table of [`SqliteIndex::create_over`] (the vector is stored once) |
//! | `t_tv_conf` | one row: vector size, distance, mode, whether the index is built, and a generation that changes when it is made again |
//! | `t_tv_manifest`, `_seg`, `_img`, `_del` | the tables of [`SqliteIndex`], made by the command `rebuild` with `{index:"graph"}` |
//!
//! `INSERT`, `UPDATE` and `DELETE` are plain SQL on `t_tv_base`, so a rollback, a savepoint or a crash is SQLite's own, and the module has
//! no `xBegin`, `xSync` or staging of its own. The triggers of `create_over` note the updates and deletes for the index. A table that was
//! never rebuilt, and `{index:"none"}` and `{index:"flat"}`, answer exactly with a SQL scan; `{index:"graph"}` (not in `vec1`) searches
//! the segments and the exact tail. The calls into [`SqliteIndex`] run in the statement of the virtual table, where SQLite refuses a
//! savepoint, so they run under an `InStatement` guard (see `sqlite.rs`).
//!
//! `rowid IN (...)` in a search restricts it to those rows. [`Upkeep`] is the sealing and merging that a thread of the host calls with a
//! connection of its own, since neither can run inside a statement.
//!
//! The module is registered with [`register`] on the connection. The loadable extension (`rust/sqlite-ext`) calls the same function.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, c_int};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use fallible_streaming_iterator::FallibleStreamingIterator;
use rusqlite::functions::{Context as FnContext, FunctionFlags};
use rusqlite::types::{Value, ValueRef};
use rusqlite::vtab::{
    Context, CreateVTab, Filters, IndexConstraintOp, IndexInfo, Inserts, Module, UpdateVTab,
    Updates, VTab, VTabConfig, VTabConnection, VTabCursor, VTabKind, sqlite3_vtab,
    sqlite3_vtab_cursor,
};
use rusqlite::{Connection, Error, OptionalExtension, Result, fallible_streaming_iterator, ffi};

use crate::config::Config;
use crate::graph::{IdFilter, Scratch, SearchParams};
use crate::segment::Metric;
use crate::sqlite::{InStatement, Maintained, SqliteError, SqliteIndex};

/// the largest K of a search, as in `vec1`
const MAX_K: i64 = 32 * 1024 * 1024;
/// K when the caller gave none
const K_UNSET: i64 = i64::MIN;
/// the vector sizes that `vec1` accepts, in elements
const DIM_MIN: usize = 2;
const DIM_MAX: usize = 4096;
/// the metadata columns of a table, as in `vec1` (8 bits)
const MAX_META: usize = 256;
/// the beam of the graph search at `nprobe` 1.0, and the number of virtual buckets that an integer `nprobe` counts in (see `nprobe_to_ef`)
const EF_FULL: f64 = 4096.0;
const VIRTUAL_BUCKETS: f64 = 1024.0;
/// the `nprobe` that `vec1_config` reports while none was set; a search then names no effort (see `Tab::search_graph`)
const NPROBE_DEFAULT: f64 = 0.05;
/// the rows of a full scan that one query reads
const SCAN_BATCH: usize = 256;
/// the bounds of the `blocksize` commands of `vec1`, which this module checks and then ignores
const BLOCKSIZE_MIN: i64 = 1 << 10;
const BLOCKSIZE_MAX: i64 = 1 << 24;
const PREFIX: &str = "tiervec: ";

fn fail<T>(msg: impl AsRef<str>) -> Result<T> {
    Err(Error::ModuleError(format!("{PREFIX}{}", msg.as_ref())))
}

fn lib_err(e: SqliteError) -> Error {
    match e {
        SqliteError::Sqlite(e) => e,
        other => Error::ModuleError(format!("{PREFIX}{other}")),
    }
}

/// What `vec1_config` sets: per connection, shared by every table and every function of it.
#[derive(Debug)]
struct Settings {
    /// `None` until `vec1_config('nprobe', ...)` sets it
    nprobe: Option<f64>,
    nthread: i64,
    hwtimer: bool,
}

type Shared = Arc<Mutex<Settings>>;

fn settings(shared: &Shared) -> std::sync::MutexGuard<'_, Settings> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

/// the distance of a table
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dist {
    L2,
    Cos,
}

impl Dist {
    fn code(self) -> i64 {
        match self {
            Dist::L2 => 0,
            Dist::Cos => 1,
        }
    }
    fn function(self) -> &'static str {
        match self {
            Dist::L2 => "tiervec_l2_distance",
            Dist::Cos => "tiervec_cos_distance",
        }
    }
    fn metric(self) -> Metric {
        match self {
            Dist::L2 => Metric::L2,
            Dist::Cos => Metric::Cosine,
        }
    }
}

/// the row of `<t>_tv_conf`
#[derive(Clone, Copy, Debug)]
struct Conf {
    dim: usize,
    dist: Dist,
    graph: bool,
    built: bool,
    generation: i64,
}

fn read_conf(conn: &Connection, conf_table: &str) -> Result<Conf> {
    let (dim, dist, mode, built, generation): (i64, i64, i64, i64, i64) = conn.query_row(
        &format!("SELECT dim, dist, mode, built, gen FROM {conf_table} WHERE k = 1"),
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    Ok(Conf {
        dim: dim as usize,
        dist: if dist == 1 { Dist::Cos } else { Dist::L2 },
        graph: mode == 1,
        built: built == 1,
        generation,
    })
}

/// the hits of a graph walk as (id, distance), and how many ids its filter allowed
type Walked = (Vec<(i64, f64)>, Option<usize>);

/// A database file, a table in it, and a generation of the table's index
type IndexKey = ((u64, u64, std::path::PathBuf), String, i64);

/// What tells one database file from another: the device and inode, so that two paths to a file meet (on a system without them, the
/// canonical path). None for a database with no file (in memory, temporary), which no two connections share here.
fn file_id(conn: &Connection) -> Option<(u64, u64, std::path::PathBuf)> {
    let path = conn.path().filter(|p| !p.is_empty())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(path).ok()?;
        Some((m.dev(), m.ino(), std::path::PathBuf::new()))
    }
    #[cfg(not(unix))]
    {
        Some((0, 0, std::fs::canonicalize(path).ok()?))
    }
}

/// The handle of the index of `table` in the state that the connection reads, one for all connections of the process on that file, so
/// that they hold one copy of its segments. It is freed with the last connection (or `Upkeep`) that uses it. The `generation` is a
/// random number that changes whenever the index is made again, so a connection that reads an older snapshot gets the handle of that
/// state, and a file that was deleted and made again does not get the handle of the old one.
///
/// Only searches and [`Upkeep`] use a shared handle. A statement that writes the index opens one of its own: it may change the handle
/// (`reset_over`), and `Upkeep::stop` must not stop it.
fn shared_index(
    conn: &Connection,
    table: &str,
    generation: i64,
) -> std::result::Result<Arc<SqliteIndex>, SqliteError> {
    static HANDLES: OnceLock<Mutex<HashMap<IndexKey, Weak<SqliteIndex>>>> = OnceLock::new();
    let open = || SqliteIndex::open(conn, table, index_config()).map(Arc::new);
    let Some(file) = file_id(conn) else {
        return open();
    };
    let key = (file, table.to_ascii_lowercase(), generation);
    let handles = || {
        HANDLES
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    };
    if let Some(ix) = handles().get(&key).and_then(Weak::upgrade) {
        return Ok(ix);
    }
    // opened with no lock held: it reads the database, which may have to wait
    let new = open()?;
    let mut all = handles();
    if let Some(ix) = all.get(&key).and_then(Weak::upgrade) {
        return Ok(ix);
    }
    all.retain(|_, ix| ix.strong_count() > 0);
    all.insert(key, Arc::downgrade(&new));
    Ok(new)
}

fn write_conf(conn: &Connection, conf_table: &str, c: &Conf) -> Result<()> {
    conn.execute(
        &format!("UPDATE {conf_table} SET dist = ?1, mode = ?2, built = ?3, gen = ?4 WHERE k = 1"),
        [
            c.dist.code(),
            i64::from(c.graph),
            i64::from(c.built),
            c.generation,
        ],
    )?;
    Ok(())
}

/// the index of a graph table: made by `rebuild`, the same for every connection
fn index_config() -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg
}

#[repr(C)]
struct Tab {
    base: sqlite3_vtab,
    conn: Connection,
    name: String,
    base_table: String,
    conf_table: String,
    nmeta: usize,
    settings: Shared,
    /// the handle that searches of this connection use, shared with the other connections of the process (`shared_index`), and the
    /// generation of the conf row that it was taken for
    index: Mutex<Option<(i64, Arc<SqliteIndex>)>>,
}

// SAFETY: SQLite calls the methods of one table from one thread at a time; the pointers of `sqlite3_vtab` are SQLite's own
unsafe impl Send for Tab {}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn ident_ok(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `vec1CheckColumnName`: one name, bare or quoted, with nothing after it, and not `rowid` or `distance`. Returns the name.
fn check_column(spec: &str) -> Result<String> {
    let b = spec.as_bytes();
    let is_ws = |c: u8| matches!(c, b' ' | b'\t' | b'\r' | b'\n');
    let mut i = 0;
    while i < b.len() && is_ws(b[i]) {
        i += 1;
    }
    let mut name = Vec::new();
    match b.get(i) {
        Some(&q) if matches!(q, b'"' | b'\'' | b'`') => {
            i += 1;
            loop {
                match b.get(i) {
                    None => return fail("unmatched quote character"),
                    Some(&c) if c == q => {
                        i += 1;
                        if b.get(i) != Some(&q) {
                            break;
                        }
                        name.push(c);
                        i += 1;
                    }
                    Some(&c) => {
                        name.push(c);
                        i += 1;
                    }
                }
            }
        }
        Some(b'[') => {
            i += 1;
            while i < b.len() && b[i] != b']' {
                name.push(b[i]);
                i += 1;
            }
            if i >= b.len() {
                return fail("unmatched [ character");
            }
            i += 1;
        }
        _ => {
            while i < b.len() && !is_ws(b[i]) {
                name.push(b[i]);
                i += 1;
            }
        }
    }
    while i < b.len() && is_ws(b[i]) {
        i += 1;
    }
    if i < b.len() {
        return fail("trailing characters after column name");
    }
    let name = String::from_utf8_lossy(&name).into_owned();
    if name.eq_ignore_ascii_case("rowid") || name.eq_ignore_ascii_case("distance") {
        return fail(format!("reserved column name: {spec}"));
    }
    Ok(name)
}

// ---- the options of a search and of rebuild: `vec1` reads small JSON objects with json_each ------------------------------------------

#[derive(Clone, Debug)]
enum Num {
    Int(i64),
    Real(f64),
    Text(String),
}

/// a text that is a whole number takes the value of a number (`sqlite3_value_numeric_type`)
fn numeric_text(s: &str) -> Option<Num> {
    let t = s.trim_matches(|c: char| c.is_ascii_whitespace());
    if t.is_empty() {
        return None;
    }
    if let Ok(i) = t.parse::<i64>() {
        return Some(Num::Int(i));
    }
    if t.bytes()
        .all(|c| c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.' | b'e' | b'E'))
        && let Ok(f) = t.parse::<f64>()
        && f.is_finite()
    {
        return Some(Num::Real(f));
    }
    None
}

/// For each member of the JSON object `json`, `f(key, value)`; an error of `f` or of SQLite stops it. Text that reads as a number is a
/// number; a real that is a whole number is an integer; a null is refused.
fn each_json(
    conn: &Connection,
    json: &str,
    mut f: impl FnMut(&str, Num) -> Result<()>,
) -> Result<()> {
    let mut st = conn.prepare("SELECT key, value FROM json_each(?1)")?;
    let mut rows = st.query([json])?;
    while let Some(r) = rows.next()? {
        let key: String = match r.get_ref(0)? {
            ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
            ValueRef::Integer(i) => i.to_string(),
            _ => String::new(),
        };
        let v = match r.get_ref(1)? {
            ValueRef::Integer(i) => Num::Int(i),
            ValueRef::Real(x) => whole(x),
            ValueRef::Text(t) => {
                let s = String::from_utf8_lossy(t).into_owned();
                match numeric_text(&s) {
                    Some(Num::Real(x)) => whole(x),
                    Some(n) => n,
                    None => Num::Text(s),
                }
            }
            _ => return fail("null value in json object"),
        };
        f(&key, v)?;
    }
    Ok(())
}

fn whole(x: f64) -> Num {
    if x == (x as i64) as f64 {
        Num::Int(x as i64)
    } else {
        Num::Real(x)
    }
}

fn as_f64(n: &Num) -> f64 {
    match n {
        Num::Int(i) => *i as f64,
        Num::Real(x) => *x,
        Num::Text(_) => 0.0,
    }
}

/// `vec1ConfigEnum`: the index of `value` among `options`, or the message of `vec1`
fn one_of(value: &str, options: &[&str], what: &str) -> Result<usize> {
    if let Some(i) = options.iter().position(|o| o.eq_ignore_ascii_case(value)) {
        return Ok(i);
    }
    let mut msg = format!("unrecognized {what} '{value}', should be one of");
    for (i, o) in options.iter().enumerate() {
        if i + 1 < options.len() {
            msg.push_str(&format!(" {o},"));
        } else {
            msg.push_str(&format!(" or {o}"));
        }
    }
    fail(msg)
}

// ---- the filters on the metadata columns -----------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
    Eq,
    Lt,
    Gt,
    Le,
    Ge,
    Is,
    IsNull,
    NotNull,
    In,
}

impl Op {
    fn letter(self) -> char {
        match self {
            Op::Eq => '=',
            Op::Lt => '<',
            Op::Gt => '>',
            Op::Le => 'l',
            Op::Ge => 'g',
            Op::Is => 'i',
            Op::IsNull => 'n',
            Op::NotNull => 'N',
            Op::In => 'I',
        }
    }
    fn of_letter(c: char) -> Option<Op> {
        Some(match c {
            '=' => Op::Eq,
            '<' => Op::Lt,
            '>' => Op::Gt,
            'l' => Op::Le,
            'g' => Op::Ge,
            'i' => Op::Is,
            'n' => Op::IsNull,
            'N' => Op::NotNull,
            'I' => Op::In,
            _ => return None,
        })
    }
    fn of_constraint(op: &IndexConstraintOp) -> Option<Op> {
        Some(match op {
            IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_EQ => Op::Eq,
            IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_LT => Op::Lt,
            IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_GT => Op::Gt,
            IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_LE => Op::Le,
            IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_GE => Op::Ge,
            IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_IS => Op::Is,
            IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_ISNULL => Op::IsNull,
            IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_ISNOTNULL => Op::NotNull,
            _ => return None,
        })
    }
}

struct Filter {
    op: Op,
    col: usize,
    /// the right-hand side: none for the null tests, the list for IN
    values: Vec<Value>,
}

/// the WHERE of a set of filters over the columns `c0...`, and its parameters in order
fn where_sql(filters: &[Filter], params: &mut Vec<Value>) -> String {
    let mut parts = Vec::new();
    for f in filters {
        let c = format!("c{}", f.col);
        match f.op {
            Op::NotNull => parts.push(format!("{c} IS NOT NULL")),
            Op::IsNull => parts.push(format!("{c} IS NULL")),
            Op::In if f.values.is_empty() => parts.push("0".to_string()),
            Op::In => {
                parts.push(format!("{c} IN ({})", vec!["?"; f.values.len()].join(", ")));
                params.extend(f.values.iter().cloned());
            }
            op => {
                let sql = match op {
                    Op::Eq => "=",
                    Op::Lt => "<",
                    Op::Gt => ">",
                    Op::Le => "<=",
                    Op::Ge => ">=",
                    _ => "IS",
                };
                parts.push(format!("{c} {sql} ?"));
                params.extend(f.values.iter().cloned());
            }
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", parts.join(" AND "))
    }
}

/// the allowed ids of a graph search, as the allowed-id filter
struct Allowed(HashSet<i64>);

impl IdFilter for Allowed {
    fn allows(&self, id: i64) -> bool {
        self.0.contains(&id)
    }
    fn allowed_count(&self) -> Option<u64> {
        Some(self.0.len() as u64)
    }
}

/// `vec1`'s `nprobe` is a fraction of its buckets, or a bucket count. Here the breadth of a search is the beam of the graph: a fraction `f`
/// gives `ef = ceil(4096 f)`, and an integer `n` counts in 1024 virtual buckets, which is `4 n`; never below K.
fn nprobe_to_ef(nprobe: f64, k: usize) -> usize {
    let share = if nprobe >= 1.0 {
        (nprobe.trunc() / VIRTUAL_BUCKETS).min(1.0)
    } else {
        nprobe
    };
    ((share * EF_FULL).ceil() as usize).max(k)
}

// ---- the table -----------------------------------------------------------------------------------------------------------------------

struct Row {
    id: i64,
    vector: Vec<u8>,
    meta: Vec<Value>,
}

impl Tab {
    fn conf(&self) -> Result<Conf> {
        read_conf(&self.conn, &self.conf_table).map_err(|e| {
            // `xRename` is not in rusqlite: SQLite renames the table and the shadow tables keep their names. The table connects (so that
            // ALTER TABLE can rename it back, and DROP TABLE works) and says what happened when it is used.
            if e.to_string().contains("no such table") {
                Error::ModuleError(format!(
                    "the index tables of `{}` are missing: was the table renamed? ALTER TABLE RENAME is not supported, rename it back",
                    self.name
                ))
            } else {
                e
            }
        })
    }

    fn meta_columns(&self) -> String {
        (0..self.nmeta).map(|i| format!(", c{i}")).collect()
    }

    /// the row with this id, or none
    fn fetch(&self, id: impl rusqlite::ToSql) -> Result<Option<Row>> {
        let mut st = self.conn.prepare_cached(&format!(
            "SELECT id, v{} FROM {} WHERE id = ?1",
            self.meta_columns(),
            self.base_table
        ))?;
        let mut rows = st.query([id])?;
        match rows.next()? {
            Some(r) => Ok(Some(self.read_row(r)?)),
            None => Ok(None),
        }
    }

    /// `vec1` fails a filter with more values than SQLite has variables, with the message of SQLite; so does this module (the same limit)
    fn check_variables(&self, n: usize) -> Result<()> {
        let max = self
            .conn
            .limit(rusqlite::limits::Limit::SQLITE_LIMIT_VARIABLE_NUMBER)?;
        if n as i64 > i64::from(max) {
            return fail(format!("variable number must be between ?1 and ?{max}"));
        }
        Ok(())
    }

    fn read_row(&self, r: &rusqlite::Row<'_>) -> Result<Row> {
        let vector = match r.get_ref(1)? {
            ValueRef::Blob(b) | ValueRef::Text(b) => b.to_vec(),
            _ => Vec::new(),
        };
        let mut meta = Vec::with_capacity(self.nmeta);
        for i in 0..self.nmeta {
            meta.push(Value::try_from(r.get_ref(2 + i)?)?);
        }
        Ok(Row {
            id: r.get(0)?,
            vector,
            meta,
        })
    }

    /// The shared handle of a built graph table, taken again when the generation moved (the index was made again).
    fn with_index<T>(&self, c: &Conf, f: impl FnOnce(&SqliteIndex) -> Result<T>) -> Result<T> {
        let ix = {
            let mut slot = self.index.lock().unwrap_or_else(|e| e.into_inner());
            match &*slot {
                Some((g, ix)) if *g == c.generation => Arc::clone(ix),
                _ => {
                    // the old one goes first, so that its segments are not held while the new ones are read
                    *slot = None;
                    let _scope = InStatement::enter();
                    let ix = shared_index(&self.conn, &self.name, c.generation).map_err(lib_err)?;
                    *slot = Some((c.generation, Arc::clone(&ix)));
                    ix
                }
            }
        };
        f(&ix)
    }

    /// a handle for a statement that writes the index, of its own
    fn own_index(&self) -> Result<SqliteIndex> {
        SqliteIndex::open(&self.conn, &self.name, index_config()).map_err(lib_err)
    }

    /// lets go of the shared handle: the index is about to be another one
    fn forget_index(&self) {
        *self.index.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// the vectors of a search: the rows nearest the query, as (id, distance), ascending. `rowids` is the set of `rowid IN (...)`
    #[allow(clippy::too_many_arguments)]
    fn search(
        &self,
        c: &Conf,
        query: &[u8],
        k: i64,
        streaming: bool,
        nprobe: Option<f64>,
        filters: &[Filter],
        rowids: Option<HashSet<i64>>,
    ) -> Result<Vec<(i64, f64)>> {
        if k == 0 || rowids.as_ref().is_some_and(HashSet::is_empty) {
            return Ok(Vec::new());
        }
        if c.graph && c.built && !streaming && !self.most_rows(k as usize)? {
            let (hits, allowed) =
                self.search_graph(c, query, k as usize, nprobe, filters, rowids.as_ref())?;
            // a walk can end before it has every row it was asked for (a row that no link leads to, or a K above the rows there are): the
            // scan below then answers, so that a K of every row gives every row
            if hits.len() >= allowed.map_or(k as usize, |n| n.min(k as usize)) {
                return Ok(hits);
            }
        }
        // exact: the rows in the order of the distance function, ties by id
        let mut params = vec![Value::Blob(query.to_vec())];
        let mut filter_sql = where_sql(filters, &mut params);
        if let Some(ids) = &rowids {
            // one parameter for any number of ids
            let list: Vec<String> = ids.iter().map(i64::to_string).collect();
            params.push(Value::Text(format!("[{}]", list.join(","))));
            filter_sql.push_str(if filter_sql.is_empty() {
                " WHERE "
            } else {
                " AND "
            });
            filter_sql.push_str("id IN (SELECT value FROM json_each(?))");
        }
        self.check_variables(params.len())?;
        let limit = if streaming { -1 } else { k };
        let mut st = self.conn.prepare(&format!(
            "SELECT id, {}(v, ?1) AS d FROM {}{filter_sql} ORDER BY d, id LIMIT {limit}",
            c.dist.function(),
            self.base_table,
        ))?;
        // the query blob is `?1`; the filters use anonymous parameters that SQLite numbers after it
        let mut rows = st.query(rusqlite::params_from_iter(params.iter()))?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push((r.get(0)?, r.get(1)?));
        }
        Ok(out)
    }

    /// A search that asks for half of the table or more (a host that ranks every row) is served better by the exact scan than by a
    /// graph walk. The rows are counted only for a K above the widest beam of an `nprobe`.
    fn most_rows(&self, k: usize) -> Result<bool> {
        if k <= EF_FULL as usize {
            return Ok(false);
        }
        let n: i64 = self.conn.query_row(
            &format!("SELECT count(*) FROM {}", self.base_table),
            [],
            |r| r.get(0),
        )?;
        Ok(n as u64 <= 2 * k as u64)
    }

    fn search_graph(
        &self,
        c: &Conf,
        query: &[u8],
        k: usize,
        nprobe: Option<f64>,
        filters: &[Filter],
        rowids: Option<&HashSet<i64>>,
    ) -> Result<Walked> {
        let q: Vec<f32> = query
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let allowed = if filters.is_empty() {
            rowids.map(|ids| Allowed(ids.clone()))
        } else {
            let mut params = Vec::new();
            let filter_sql = where_sql(filters, &mut params);
            self.check_variables(params.len())?;
            let mut st = self
                .conn
                .prepare(&format!("SELECT id FROM {}{filter_sql}", self.base_table))?;
            let mut ids = st
                .query_map(rusqlite::params_from_iter(params.iter()), |r| r.get(0))?
                .collect::<std::result::Result<HashSet<i64>, _>>()?;
            if let Some(of) = rowids {
                ids.retain(|id| of.contains(id));
            }
            Some(Allowed(ids))
        };
        let count = allowed.as_ref().map(|a| a.0.len());
        if count == Some(0) {
            return Ok((Vec::new(), count));
        }
        let hits = self.with_index(c, |ix| {
            let _scope = InStatement::enter();
            // a search that names no `nprobe` leaves the effort to the index: the beam that each segment measured when it was built
            let mut sp = match nprobe {
                Some(n) => SearchParams::new(k, nprobe_to_ef(n, k)),
                None => ix.default_params(k),
            };
            if let Some(a) = &allowed {
                sp = sp.filter(a);
            }
            ix.search(&self.conn, &q, &sp, &mut Scratch::new())
                .map_err(lib_err)
        })?;
        let hits = hits
            .into_iter()
            .map(|h| {
                let d = match c.dist {
                    Dist::L2 => -f64::from(h.score),
                    Dist::Cos => 1.0 - f64::from(h.score),
                };
                (h.id, d)
            })
            .collect();
        Ok((hits, count))
    }

    // ---- writes ----

    /// the checks that `vec1` makes of a vector to store; fixes the size at the first
    fn check_vector(&self, c: &Conf, v: ValueRef<'_>) -> Result<Vec<u8>> {
        let bytes = match v {
            ValueRef::Blob(b) => b,
            other => {
                let kind = match other {
                    ValueRef::Integer(_) => "INTEGER",
                    ValueRef::Real(_) => "FLOAT",
                    ValueRef::Text(_) => "TEXT",
                    _ => "NULL",
                };
                return fail(format!("unexpected vector type {kind}, expected BLOB"));
            }
        };
        if c.dim > 0 {
            if bytes.len() != c.dim * 4 {
                return fail(format!(
                    "unexpected vector blob size {} bytes, expected {}",
                    bytes.len(),
                    c.dim * 4
                ));
            }
        } else {
            let n = bytes.len();
            if n % 4 != 0 || !(DIM_MIN * 4..=DIM_MAX * 4).contains(&n) {
                return fail(format!("invalid vector size: {n} bytes"));
            }
        }
        if non_finite(bytes) {
            return fail("non-finite value not allowed in vector");
        }
        if c.dim == 0 {
            self.conn.execute(
                &format!("UPDATE {} SET dim = ?1 WHERE k = 1", self.conf_table),
                [(bytes.len() / 4) as i64],
            )?;
        }
        Ok(bytes.to_vec())
    }

    fn insert_row(&self, rowid: ValueRef<'_>, vector: &[u8], meta: &[ValueRef<'_>]) -> Result<i64> {
        let cols: String = (0..self.nmeta).map(|i| format!(", c{i}")).collect();
        let marks: String = (0..self.nmeta).map(|_| ", ?").collect();
        let mut params: Vec<Value> = vec![Value::try_from(rowid)?, Value::Blob(vector.to_vec())];
        for m in meta {
            params.push(Value::try_from(*m)?);
        }
        self.conn
            .execute(
                &format!(
                    "INSERT INTO {}(id, v{cols}) VALUES (?, ?{marks})",
                    self.base_table
                ),
                rusqlite::params_from_iter(params.iter()),
            )
            .map_err(bare)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// `INSERT INTO t(cmd, arg) VALUES(...)`
    fn command(&self, cmd: &str, arg: ValueRef<'_>) -> Result<()> {
        let c = self.conf()?;
        match one_of(
            cmd,
            &["blocksize", "rebuild", "blocksize-min", "maintain"],
            "command",
        )
        .or_else(|_| fail(format!("unknown command: {cmd}")))?
        {
            0 | 2 => {
                let name = if cmd.eq_ignore_ascii_case("blocksize") {
                    "blocksize"
                } else {
                    "blocksize-min"
                };
                match arg {
                    ValueRef::Integer(i) if (BLOCKSIZE_MIN..=BLOCKSIZE_MAX).contains(&i) => Ok(()),
                    _ => fail(format!(
                        "'{name}' requires an integer value between {BLOCKSIZE_MIN} and {BLOCKSIZE_MAX}"
                    )),
                }
            }
            1 => self.rebuild(&c, arg),
            _ => self.maintain(&c),
        }
    }

    /// `rebuild`: the argument is NULL (keep the settings), or the JSON `{index:..., distance:...}`. A model blob of `vec1_train` is refused.
    fn rebuild(&self, c: &Conf, arg: ValueRef<'_>) -> Result<()> {
        let (mut graph, mut dist) = (c.graph, c.dist);
        match arg {
            ValueRef::Null => {}
            ValueRef::Blob(_) => {
                return fail(
                    "a model from vec1_train (an IVF index with pq, opq or bq codes) is not supported: rebuild with '{index:\"graph\"}', or '{index:\"flat\"}' for an exact index",
                );
            }
            other => {
                let json = match other {
                    ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
                    ValueRef::Integer(i) => i.to_string(),
                    ValueRef::Real(x) => x.to_string(),
                    _ => unreachable!(),
                };
                let mut index = None;
                dist = Dist::L2;
                each_json(&self.conn, &json, |key, v| {
                    let text = match &v {
                        Num::Text(s) => s.clone(),
                        Num::Int(i) => i.to_string(),
                        Num::Real(x) => x.to_string(),
                    };
                    if key.eq_ignore_ascii_case("distance") {
                        dist = if one_of(&text, &["l2", "cos"], "distance")? == 0 {
                            Dist::L2
                        } else {
                            Dist::Cos
                        };
                    } else if key.eq_ignore_ascii_case("index") {
                        index = Some(one_of(&text, &["none", "flat", "graph"], "index")?);
                    } else {
                        return fail(format!("unknown parameter: {key}"));
                    }
                    Ok(())
                })?;
                match index {
                    None => return fail("required parameter missing: index"),
                    Some(i) => graph = i == 2,
                }
            }
        }
        // the index is made again from the rows: `rebuild` of `vec1` rewrites its whole index too
        let mut next = *c;
        next.graph = graph;
        next.dist = dist;
        if graph && c.dim > 0 {
            self.build(c, &mut next)?;
        }
        self.write_conf(&next)
    }

    /// `maintain`, an extension: seals the tail into a segment (a graph table that was not built is built)
    fn maintain(&self, c: &Conf) -> Result<()> {
        if !c.graph || c.dim == 0 {
            return Ok(());
        }
        if !c.built {
            let mut next = *c;
            self.build(c, &mut next)?;
            return self.write_conf(&next);
        }
        let _scope = InStatement::enter();
        let ix = self.own_index()?;
        let before = self.conn.total_changes();
        ix.seal(&self.conn).map(|_| ()).map_err(|e| {
            // a seal that failed before it wrote leaves the index as it was
            if self.conn.total_changes() == before {
                lib_err(e)
            } else {
                self.heal(c, lib_err(e))
            }
        })
    }

    /// A statement of one row has no statement journal in SQLite, so when `build` or the seal of `maintain` fails after it wrote, the writes
    /// of the call stand (a savepoint cannot be opened in a running statement either). What is left is made whole again here: the index is
    /// emptied in place with the settings of before (every row is then in the exact tail, which a search reads), and the generation changes so
    /// that other connections open it again. A search is then exact, and the next `maintain` or `rebuild` seals again. The error is returned.
    fn heal(&self, c: &Conf, error: Error) -> Error {
        self.forget_index();
        let _scope = InStatement::enter();
        let exists = self
            .conn
            .query_row(
                "SELECT count(*) > 0 FROM main.sqlite_schema WHERE type = 'table' AND name = ?1",
                [format!("{}_tv_manifest", self.name)],
                |r| r.get::<_, bool>(0),
            )
            .unwrap_or(false);
        if !exists {
            return error;
        }
        let healed = SqliteIndex::open(&self.conn, &self.name, index_config())
            .map_err(lib_err)
            .and_then(|mut ix| ix.reset_over(&self.conn, c.dist.metric()).map_err(lib_err));
        if healed.is_ok() {
            let mut now = *c;
            now.built = true;
            now.generation = self
                .conn
                .query_row("SELECT random()", [], |r| r.get(0))
                .unwrap_or(c.generation.wrapping_add(1));
            let _ = self.write_conf(&now);
        }
        error
    }

    /// Makes the index over `t_tv_base` and seals every row into one segment: made, if it was not; else emptied and made again (the tables
    /// stay, since SQLite refuses a `DROP TABLE` in a running statement). `next` gets the new generation, which other connections read
    /// as "open the index again".
    fn build(&self, c: &Conf, next: &mut Conf) -> Result<()> {
        self.build_once(c, next).map_err(|e| self.heal(c, e))
    }

    fn build_once(&self, c: &Conf, next: &mut Conf) -> Result<()> {
        let _scope = InStatement::enter();
        // a random number and not a counter: a rebuild that is rolled back must not leave a handle under a number that another connection's
        // committed rebuild then reuses
        next.generation = loop {
            let g: i64 = self.conn.query_row("SELECT random()", [], |r| r.get(0))?;
            if g != c.generation {
                break g;
            }
        };
        self.forget_index();
        let ix = if c.built {
            let mut ix = self.own_index()?;
            ix.reset_over(&self.conn, next.dist.metric())
                .map_err(lib_err)?;
            ix
        } else {
            SqliteIndex::create_over(
                &self.conn,
                &self.name,
                &format!("{}_tv_base", self.name),
                "v",
                c.dim,
                next.dist.metric(),
                index_config(),
            )
            .map_err(lib_err)?
        };
        ix.seal(&self.conn).map_err(lib_err)?;
        next.built = true;
        Ok(())
    }

    /// at `DROP TABLE`, where SQLite allows the drop of the shadow tables
    fn drop_built(&self, c: &Conf) -> Result<()> {
        if c.built {
            self.forget_index();
            let _scope = InStatement::enter();
            SqliteIndex::drop_index(&self.conn, &self.name).map_err(lib_err)?;
        }
        Ok(())
    }

    fn write_conf(&self, c: &Conf) -> Result<()> {
        write_conf(&self.conn, &self.conf_table, c)
    }
}

/// A constraint violation of the base table, as `vec1` reports it: the code and no message of the shadow table (`constraint failed`).
fn bare(e: Error) -> Error {
    match e {
        Error::SqliteFailure(f, _) if f.code == ffi::ErrorCode::ConstraintViolation => {
            Error::SqliteFailure(f, None)
        }
        other => other,
    }
}

fn non_finite(bytes: &[u8]) -> bool {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .any(|b| !f32::from_le_bytes(*b).is_finite())
}

/// the number of bytes that `sqlite3_value_bytes` gives for a value (a blob and a text as they are, a number as its text)
fn value_bytes(v: &ValueRef<'_>) -> usize {
    match v {
        ValueRef::Blob(b) | ValueRef::Text(b) => b.len(),
        ValueRef::Integer(i) => i.to_string().len(),
        ValueRef::Real(x) => x.to_string().len(),
        ValueRef::Null => 0,
    }
}

fn value_bytes_of<'a>(v: &ValueRef<'a>) -> &'a [u8] {
    match v {
        ValueRef::Blob(b) | ValueRef::Text(b) => b,
        _ => &[],
    }
}

/// `vecIsIntegerValue`: the K of a search given as a plain argument
fn integer_arg(v: &ValueRef<'_>) -> Option<i64> {
    let n = match v {
        ValueRef::Integer(i) => Num::Int(*i),
        ValueRef::Real(x) => Num::Real(*x),
        ValueRef::Text(t) => numeric_text(&String::from_utf8_lossy(t))?,
        _ => return None,
    };
    match n {
        Num::Int(i) => Some(i),
        Num::Real(x) if x == (x as i64) as f64 => Some(x as i64),
        _ => None,
    }
}

unsafe impl VTab for Tab {
    type Aux = Shared;
    type Cursor<'a> = Cur<'a>;

    fn connect(
        db: &mut VTabConnection,
        aux: Option<&Shared>,
        _module: &str,
        database: &str,
        table: &str,
        args: &[&str],
    ) -> Result<(Cow<'static, CStr>, Tab)> {
        make(db, aux, database, table, args, false)
    }

    fn best_index(&self, info: &mut IndexInfo) -> Result<bool> {
        const CMD: c_int = 0;
        const ARG: c_int = 1;
        const DISTANCE: c_int = 2;
        const VECTOR: c_int = 3;
        struct Con {
            col: c_int,
            op: IndexConstraintOp,
            usable: bool,
        }
        let cons: Vec<Con> = info
            .constraints()
            .map(|c| Con {
                col: c.column(),
                op: c.operator(),
                usable: c.is_usable(),
            })
            .collect();
        let eq = |c: &Con| c.op == IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_EQ;
        let uses_distance = info.col_used() & ((1u64 << DISTANCE) | (1u64 << VECTOR)) != 0;
        let (mut cmd, mut arg, mut rowid) = (None, None, None);
        for (i, c) in cons.iter().enumerate() {
            if !eq(c) {
                continue;
            }
            if c.usable {
                match c.col {
                    CMD => cmd = Some(i),
                    ARG => arg = Some(i),
                    n if n < 0 => rowid = Some(i),
                    _ => {}
                }
            } else if c.col == CMD || c.col == ARG {
                return Ok(false);
            }
        }
        if let Some(cmd) = cmd {
            let mut idx = String::new();
            let mut argv = 0;
            info.set_idx_num(5);
            argv += 1;
            let mut u = info.constraint_usage(cmd);
            u.set_argv_index(argv);
            u.set_omit(true);
            if let Some(arg) = arg {
                argv += 1;
                let mut u = info.constraint_usage(arg);
                u.set_argv_index(argv);
                u.set_omit(true);
                idx.push('P');
            }
            let mut limit = None;
            for (i, c) in cons.iter().enumerate() {
                if !c.usable {
                    continue;
                }
                // `rowid IN (...)` restricts the search, with the whole list taken at once. Not `rowid = x`: a join uses that one to
                // look rows up, and a search that took it would answer every row of the join instead of the K nearest
                if c.col < 0 && eq(c) && info.is_in_constraint(i)? {
                    info.set_in_constraint(i, true)?;
                    idx.push('R');
                    argv += 1;
                    let mut u = info.constraint_usage(i);
                    u.set_argv_index(argv);
                    u.set_omit(true);
                }
                if c.col > VECTOR {
                    let Ok(collation) = info.collation(i) else {
                        continue;
                    };
                    if !collation.eq_ignore_ascii_case("binary") {
                        continue;
                    }
                    let Some(mut op) = Op::of_constraint(&c.op) else {
                        continue;
                    };
                    if op == Op::Eq && info.is_in_constraint(i)? {
                        info.set_in_constraint(i, true)?;
                        op = Op::In;
                    }
                    let meta = (c.col - 4) as usize;
                    idx.push(op.letter());
                    idx.push_str(&format!("{meta:02x}"));
                    argv += 1;
                    let mut u = info.constraint_usage(i);
                    u.set_argv_index(argv);
                    u.set_omit(true);
                }
                if c.op == IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_LIMIT {
                    limit = Some(i);
                }
            }
            if let Some(l) = limit
                && info.num_of_order_by() == 0
                && argv as usize == cons.len() - 1
            {
                idx.push('L');
                argv += 1;
                let mut u = info.constraint_usage(l);
                u.set_argv_index(argv);
                u.set_omit(true);
            }
            // a plan that takes the list must win over one that leaves it to SQLite, which would filter only the K rows found
            info.set_estimated_cost(if idx.contains('R') { 1e3 } else { 1e6 });
            info.set_idx_str(&idx)?;
        } else if let Some(r) = rowid {
            info.set_idx_num(if uses_distance { 3 } else { 2 });
            let mut u = info.constraint_usage(r);
            u.set_argv_index(1);
            u.set_omit(true);
            info.set_idx_flags(rusqlite::vtab::IndexFlags::SQLITE_INDEX_SCAN_UNIQUE);
            info.set_estimated_cost(10.0);
            info.set_estimated_rows(1);
        } else if uses_distance {
            info.set_idx_num(1);
        }
        Ok(true)
    }

    fn open(&self) -> Result<Cur<'_>> {
        // fails with the message about a renamed table, before a scan finds the shadow tables missing
        self.conf()?;
        Ok(Cur {
            base: sqlite3_vtab_cursor::default(),
            tab: self,
            plan: Plan::Scan,
            hits: Vec::new(),
            rows: Vec::new(),
            pos: 0,
            done: true,
            last: i64::MIN,
            current: RefCell::new(None),
        })
    }
}

/// `xCreate` and `xConnect`: the arguments are the vector column and the metadata columns
fn make(
    db: &mut VTabConnection,
    aux: Option<&Shared>,
    database: &str,
    table: &str,
    args: &[&str],
    create: bool,
) -> Result<(Cow<'static, CStr>, Tab)> {
    db.config(VTabConfig::ConstraintSupport)?;
    db.config(VTabConfig::Innocuous)?;
    if !ident_ok(table) {
        return fail(format!(
            "the table name `{table}` must be letters, digits and underscores, and not start with a digit (it names the shadow tables)"
        ));
    }
    if !database.eq_ignore_ascii_case("main") {
        return fail(format!(
            "the table must be in the main database, not {database} (the index tables are made in main)"
        ));
    }
    let nmeta = args.len().saturating_sub(1);
    if nmeta > MAX_META {
        return Err(Error::ModuleError(format!(
            "too many meta-data columns (max is {MAX_META})"
        )));
    }
    let mut names = Vec::new();
    for a in args {
        names.push(check_column(a)?.to_ascii_lowercase());
    }
    for (i, n) in names.iter().enumerate() {
        if names[..i].contains(n) || n == "cmd" || n == "arg" {
            return fail(format!("duplicate column name: {n}"));
        }
    }
    let vector = args.first().copied().unwrap_or("vector");
    let extra: String = args.iter().skip(1).map(|a| format!(", {a}")).collect();
    let schema =
        format!("CREATE TABLE v1(cmd HIDDEN, arg HIDDEN, distance HIDDEN, {vector} BLOB{extra})");
    // SAFETY: the handle is the connection that runs this statement, valid for the call; `from_handle` does not close it
    let conn = unsafe { Connection::from_handle(db.handle())? };
    let tab = Tab {
        base: sqlite3_vtab::default(),
        conn,
        name: table.to_string(),
        // qualified: a TEMP table of the same name would otherwise take its place
        base_table: format!("\"main\".{}", quote(&format!("{table}_tv_base"))),
        conf_table: format!("\"main\".{}", quote(&format!("{table}_tv_conf"))),
        nmeta,
        settings: aux.cloned().unwrap_or_else(|| {
            Arc::new(Mutex::new(Settings {
                nprobe: None,
                nthread: 1,
                hwtimer: false,
            }))
        }),
        index: Mutex::new(None),
    };
    if create {
        let cols: String = (0..nmeta).map(|i| format!(", c{i}")).collect();
        tab.conn.execute_batch(&format!(
            "CREATE TABLE {} (id INTEGER PRIMARY KEY, v BLOB{cols});
             CREATE TABLE {} (k INTEGER PRIMARY KEY CHECK (k = 1), dim INTEGER NOT NULL, dist INTEGER NOT NULL, mode INTEGER NOT NULL, built INTEGER NOT NULL, gen INTEGER NOT NULL);
             INSERT INTO {} VALUES (1, 0, 0, 0, 0, 0);",
            tab.base_table, tab.conf_table, tab.conf_table
        ))?;
    }
    let sql = std::ffi::CString::new(schema).map_err(|e| Error::ModuleError(e.to_string()))?;
    Ok((Cow::Owned(sql), tab))
}

impl CreateVTab for Tab {
    const KIND: VTabKind = VTabKind::Default;

    fn create(
        db: &mut VTabConnection,
        aux: Option<&Shared>,
        _module: &str,
        database: &str,
        table: &str,
        args: &[&str],
    ) -> Result<(Cow<'static, CStr>, Tab)> {
        make(db, aux, database, table, args, true)
    }

    fn destroy(&self) -> Result<()> {
        // a renamed table has no index tables under its name: nothing of the index to drop
        match self.conf() {
            Ok(c) => self.drop_built(&c)?,
            // the message of `conf` for missing tables
            Err(Error::ModuleError(_)) => {}
            Err(e) => return Err(e),
        }
        self.conn.execute_batch(&format!(
            "DROP TABLE IF EXISTS {}; DROP TABLE IF EXISTS {};",
            self.base_table, self.conf_table
        ))?;
        Ok(())
    }
}

impl UpdateVTab for Tab {
    fn delete(&mut self, rowid: ValueRef<'_>) -> Result<()> {
        self.conn.execute(
            &format!("DELETE FROM {} WHERE id = ?1", self.base_table),
            [Value::try_from(rowid)?],
        )?;
        Ok(())
    }

    fn insert(&mut self, args: &Inserts<'_>) -> Result<i64> {
        let v: Vec<ValueRef<'_>> = args.iter().collect();
        let saved = self.conn.last_insert_rowid();
        let result = self.write(&v, None);
        // SAFETY: the connection is open; this restores the value that SQLite itself replaces with the rowid that this call returns
        unsafe { ffi::sqlite3_set_last_insert_rowid(self.conn.handle(), saved) };
        result.map(|r| r.unwrap_or(saved))
    }

    fn update(&mut self, args: &Updates<'_>) -> Result<()> {
        let v: Vec<ValueRef<'_>> = args.iter().collect();
        let saved = self.conn.last_insert_rowid();
        let result = self.write(&v, Some(v[0]));
        // SAFETY: as in `insert`
        unsafe { ffi::sqlite3_set_last_insert_rowid(self.conn.handle(), saved) };
        result.map(|_| ())
    }
}

impl Tab {
    /// An insert (`old` none) or an update. The arguments are those of `xUpdate`: old rowid, new rowid, then `cmd`, `arg`, `distance`, the
    /// vector, and the metadata. Returns the rowid of an insert; none for a command.
    fn write(&self, v: &[ValueRef<'_>], old: Option<ValueRef<'_>>) -> Result<Option<i64>> {
        if let ValueRef::Text(cmd) | ValueRef::Blob(cmd) = v[2] {
            let arg = match v[3] {
                ValueRef::Null => v[5],
                a => a,
            };
            self.command(&String::from_utf8_lossy(cmd), arg)?;
            return Ok(None);
        }
        let c = self.conf()?;
        let vector = self.check_vector(&c, v[5])?;
        let meta = &v[6..];
        match old {
            None => Ok(Some(self.insert_row(v[1], &vector, meta)?)),
            Some(ValueRef::Integer(old_id)) => {
                let same = matches!(v[1], ValueRef::Integer(n) if n == old_id);
                if same {
                    let sets: String = (0..self.nmeta).map(|i| format!(", c{i} = ?")).collect();
                    let mut params: Vec<Value> = vec![Value::Blob(vector)];
                    for m in meta {
                        params.push(Value::try_from(*m)?);
                    }
                    params.push(Value::Integer(old_id));
                    self.conn
                        .execute(
                            &format!("UPDATE {} SET v = ?{sets} WHERE id = ?", self.base_table),
                            rusqlite::params_from_iter(params.iter()),
                        )
                        .map_err(bare)?;
                } else {
                    // a changed rowid: the new row first, so that a taken rowid fails before the old row goes
                    self.insert_row(v[1], &vector, meta)?;
                    self.conn.execute(
                        &format!("DELETE FROM {} WHERE id = ?1", self.base_table),
                        [old_id],
                    )?;
                }
                Ok(None)
            }
            Some(_) => Ok(None),
        }
    }
}

// ---- the cursor ------------------------------------------------------------------------------------------------------------------------

enum Plan {
    /// every row, by rowid, in batches
    Scan,
    /// the one row of a rowid lookup
    Lookup,
    /// a search
    Search,
}

#[repr(C)]
struct Cur<'a> {
    base: sqlite3_vtab_cursor,
    tab: &'a Tab,
    plan: Plan,
    /// a search: the answer, ascending
    hits: Vec<(i64, f64)>,
    /// a scan: the batch that was read, and the batch's rows
    rows: Vec<Row>,
    pos: usize,
    done: bool,
    last: i64,
    /// a search: the row of the current hit, read when a column other than rowid and distance is asked
    current: RefCell<Option<Row>>,
}

impl Cur<'_> {
    fn next_batch(&mut self) -> Result<()> {
        let t = self.tab;
        // the first batch includes the smallest rowid; a batch that ends at it would be the last one
        let from = if self.last == i64::MIN { ">=" } else { ">" };
        let mut st = t.conn.prepare_cached(&format!(
            "SELECT id, v{} FROM {} WHERE id {from} ?1 ORDER BY id LIMIT {SCAN_BATCH}",
            t.meta_columns(),
            t.base_table
        ))?;
        let mut rows = st.query([self.last])?;
        self.rows.clear();
        self.pos = 0;
        while let Some(r) = rows.next()? {
            self.rows.push(t.read_row(r)?);
        }
        if let Some(r) = self.rows.last() {
            self.last = r.id;
        }
        if self.rows.len() < SCAN_BATCH {
            self.done = true;
        }
        Ok(())
    }

    /// the search of an `xFilter` with the plan 5
    fn start_search(&mut self, idx_str: &str, args: &Filters<'_>) -> Result<()> {
        let t = self.tab;
        let c = t.conf()?;
        let argv: Vec<ValueRef<'_>> = args.iter().collect();
        let query = argv[0];
        let (mut k, mut streaming) = (K_UNSET, false);
        let mut nprobe = settings(&t.settings).nprobe;
        let mut rowids: Option<HashSet<i64>> = None;
        // the size of the query vector is checked when the table has one
        let qbytes = value_bytes(&query);
        if c.dim != 0 && qbytes != c.dim * 4 {
            return fail(format!(
                "unexpected vector blob size {qbytes} bytes, expected {}",
                c.dim * 4
            ));
        }
        if non_finite(value_bytes_of(&query)) {
            return fail("non-finite value not allowed in vector");
        }
        let mut next = 1;
        let mut chars = idx_str.chars().peekable();
        if chars.peek() == Some(&'P') {
            chars.next();
            let a = argv[next];
            next += 1;
            if let Some(i) = integer_arg(&a) {
                k = i;
            } else if let ValueRef::Text(text) = a {
                each_json(&t.conn, &String::from_utf8_lossy(text), |key, v| {
                    match one_of(key, &["nprobe", "K", "streaming", "nprobe_slack"], "option")? {
                        0 => {
                            if as_f64(&v) <= 0.0 {
                                return fail("nprobe must be a numeric value greater than 0.0");
                            }
                            nprobe = Some(as_f64(&v));
                        }
                        1 => k = if let Num::Int(i) = v { i } else { -1 },
                        2 => streaming = as_f64(&v) as i64 != 0,
                        _ => {}
                    }
                    Ok(())
                })?;
            } else {
                k = -1;
            }
        }
        let mut filters = Vec::new();
        let mut limit_arg = None;
        while let Some(ch) = chars.next() {
            let a = argv[next];
            next += 1;
            if ch == 'L' {
                limit_arg = Some(a);
                continue;
            }
            if ch == 'R' {
                let mut ids = HashSet::new();
                let mut it = args.in_values(next - 1)?;
                while let Some(v) = it.next()? {
                    // as the INTEGER PRIMARY KEY compares: 5.0 and '5' are the row 5, a NULL or any other value is no row
                    let id = match integer_arg(&v.get_raw()) {
                        Some(i) if rowids.as_ref().is_none_or(|r| r.contains(&i)) => i,
                        _ => continue,
                    };
                    ids.insert(id);
                }
                rowids = Some(ids);
                continue;
            }
            let op = Op::of_letter(ch).expect("an idxStr of best_index");
            let hex: String = [chars.next(), chars.next()].into_iter().flatten().collect();
            let col = usize::from_str_radix(&hex, 16).expect("an idxStr of best_index");
            let mut f = Filter {
                op,
                col,
                values: Vec::new(),
            };
            match op {
                Op::NotNull | Op::IsNull => {}
                Op::In => {
                    let mut it = args.in_values(next - 1)?;
                    while let Some(v) = it.next()? {
                        f.values.push(Value::try_from(v.get_raw())?);
                    }
                }
                _ => f.values.push(Value::try_from(a)?),
            }
            filters.push(f);
        }
        if let Some(l) = limit_arg {
            let lim = match l {
                ValueRef::Integer(i) => i,
                ValueRef::Real(x) => x as i64,
                _ => 0,
            };
            // a negative LIMIT is no limit; a LIMIT lowers K, and is K when no K was given
            if lim >= 0 && (k == K_UNSET || k > 0) {
                k = if k < 0 { lim } else { k.min(lim) };
            }
        }
        if k == K_UNSET {
            return fail("no K value or visible LIMIT clause");
        }
        if !(0..=MAX_K).contains(&k) {
            return fail(format!("K must be an integer value between 0 and {MAX_K}"));
        }
        if streaming && c.graph && c.built {
            return fail(
                "streaming is not supported by a graph index: ask for K rows, or rebuild with {index:\"flat\"}",
            );
        }
        // no vector in the table yet: the answer is empty
        self.hits = if c.dim == 0 {
            Vec::new()
        } else {
            t.search(
                &c,
                value_bytes_of(&query),
                k,
                streaming,
                nprobe,
                &filters,
                rowids,
            )?
        };
        self.pos = 0;
        *self.current.borrow_mut() = None;
        Ok(())
    }

    /// the row of the current position, for the columns beyond rowid and distance
    fn with_row<T>(&self, f: impl FnOnce(&Row) -> T) -> Result<T> {
        match self.plan {
            Plan::Scan | Plan::Lookup => Ok(f(&self.rows[self.pos])),
            Plan::Search => {
                let mut cur = self.current.borrow_mut();
                if cur.is_none() {
                    let id = self.hits[self.pos].0;
                    *cur = self.tab.fetch(id)?;
                }
                match cur.as_ref() {
                    Some(r) => Ok(f(r)),
                    None => fail("a row of the answer is gone"),
                }
            }
        }
    }
}

unsafe impl VTabCursor for Cur<'_> {
    fn filter(&mut self, idx_num: c_int, idx_str: Option<&CStr>, args: &Filters<'_>) -> Result<()> {
        self.hits.clear();
        self.rows.clear();
        self.pos = 0;
        self.done = true;
        self.last = i64::MIN;
        *self.current.borrow_mut() = None;
        match idx_num {
            0 | 1 => {
                self.plan = Plan::Scan;
                self.done = false;
                self.next_batch()
            }
            2 | 3 => {
                self.plan = Plan::Lookup;
                // the value as it came (a REAL 5.0 or a TEXT '5' too): the base table's INTEGER PRIMARY KEY applies SQLite's own comparison
                if let Some(r) = args
                    .iter()
                    .next()
                    .map(|v| Value::try_from(v).map_err(Error::from))
                    .transpose()?
                    .map(|v| self.tab.fetch(v))
                    .transpose()?
                    .flatten()
                {
                    self.rows.push(r);
                }
                Ok(())
            }
            _ => {
                self.plan = Plan::Search;
                let s = idx_str
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.start_search(&s, args)
            }
        }
    }

    fn next(&mut self) -> Result<()> {
        match self.plan {
            Plan::Search => {
                self.pos += 1;
                *self.current.borrow_mut() = None;
                Ok(())
            }
            Plan::Lookup => {
                self.pos += 1;
                Ok(())
            }
            Plan::Scan => {
                self.pos += 1;
                if self.pos >= self.rows.len() && !self.done {
                    self.next_batch()?;
                }
                Ok(())
            }
        }
    }

    fn eof(&self) -> bool {
        match self.plan {
            Plan::Search => self.pos >= self.hits.len(),
            _ => self.pos >= self.rows.len(),
        }
    }

    fn column(&self, ctx: &mut Context, i: c_int) -> Result<()> {
        match i {
            0 | 1 => Ok(()),
            2 => {
                if matches!(self.plan, Plan::Search) {
                    ctx.set_result(self.hits[self.pos].1)?;
                }
                Ok(())
            }
            3 => self
                .with_row(|r| r.vector.clone())
                .and_then(|v| ctx.set_result(v)),
            n => self
                .with_row(|r| r.meta[(n - 4) as usize].clone())
                .and_then(|v| ctx.set_result(v)),
        }
    }

    fn rowid(&self) -> Result<i64> {
        match self.plan {
            Plan::Search => Ok(self.hits[self.pos].0),
            _ => Ok(self.rows[self.pos].id),
        }
    }
}

// ---- upkeep ----------------------------------------------------------------------------------------------------------------------------

/// The upkeep of graph tables, for a thread of the host with a connection of its own. It works on the handle that the searches of the
/// process use, so it holds no copy of its own. A write of the host only adds to the exact
/// tail of a graph table; [`Upkeep::maintain`] seals the tail and merges segments, and holds the write lock only for the short
/// transactions of [`SqliteIndex::maintain`]. It keeps the open index of each table between calls, so keep one `Upkeep` for the
/// life of the database. One `Upkeep` is for one database file.
#[derive(Default)]
pub struct Upkeep {
    stopping: AtomicBool,
    open: Mutex<HashMap<String, (i64, Arc<SqliteIndex>)>>,
}

impl Upkeep {
    pub fn new() -> Upkeep {
        Upkeep::default()
    }

    /// Stops a running [`Upkeep::maintain`] from any thread, and refuses the next ones, until `stop(false)`. A stopped call returns
    /// [`SqliteError::Stopped`] (or the counts of what it had published). See [`SqliteIndex::stop_maintenance`] for how fast.
    pub fn stop(&self, stop: bool) {
        self.stopping.store(stop, Ordering::SeqCst);
        for (_, ix) in self.open.lock().unwrap_or_else(|e| e.into_inner()).values() {
            ix.stop_maintenance(stop);
        }
    }

    /// One round of upkeep of `table`, on a connection outside a transaction. A table that is not there, or is not a graph table,
    /// has nothing to do. A table that another connection dropped or rebuilt while the round ran gives no error: the next call
    /// sees the new one. The connection needs no [`register`], but a busy timeout, since the round writes beside the host.
    pub fn maintain(
        &self,
        conn: &Connection,
        table: &str,
    ) -> std::result::Result<Maintained, SqliteError> {
        if !ident_ok(table) || !conn.is_autocommit() {
            return Err(crate::error::Error::Argument(
                "maintain takes the name of a table and a connection outside a transaction".into(),
            )
            .into());
        }
        if self.stopping.load(Ordering::SeqCst) {
            return Err(SqliteError::Stopped);
        }
        // the name as the schema has it: table names ignore case, and the handles and the index's tables go by the name of `CREATE`
        let stored: Option<String> = conn
            .query_row(
                "SELECT name FROM main.sqlite_schema WHERE type = 'table' AND name = ?1 COLLATE NOCASE",
                [format!("{table}_tv_conf")],
                |r| r.get(0),
            )
            .optional()?;
        let Some(stored) = stored else {
            self.open
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&table.to_ascii_lowercase());
            return Ok(Maintained::default());
        };
        let table = &stored[..table.len()];
        let key = table.to_ascii_lowercase();
        let conf_table = format!("\"main\".{}", quote(&stored));
        let mut c = read_conf(conn, &conf_table)?;
        if !c.graph || c.dim == 0 {
            return Ok(Maintained::default());
        }
        if !c.built {
            // a table that was rebuilt while it was empty: the index is made empty here, and sealed below
            let tx = rusqlite::Transaction::new_unchecked(
                conn,
                rusqlite::TransactionBehavior::Immediate,
            )?;
            c = read_conf(&tx, &conf_table)?;
            if c.graph && !c.built && c.dim > 0 {
                SqliteIndex::create_over(
                    &tx,
                    table,
                    &format!("{table}_tv_base"),
                    "v",
                    c.dim,
                    c.dist.metric(),
                    index_config(),
                )?;
                c.built = true;
                c.generation = tx.query_row("SELECT random()", [], |r| r.get(0))?;
                write_conf(&tx, &conf_table, &c)?;
            }
            tx.commit()?;
            if !c.graph || !c.built {
                return Ok(Maintained::default());
            }
        }
        let kept = self
            .open
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .filter(|(g, _)| *g == c.generation)
            .map(|(_, ix)| Arc::clone(ix));
        let ix = match kept {
            Some(ix) => Ok(ix),
            None => {
                // the conf row and the handle are read in one snapshot: a rebuild committed between them would put the handle of
                // the new index under the generation of the old one
                let tx = rusqlite::Transaction::new_unchecked(
                    conn,
                    rusqlite::TransactionBehavior::Deferred,
                )?;
                c = read_conf(&tx, &conf_table)?;
                if !c.graph || !c.built {
                    return Ok(Maintained::default());
                }
                shared_index(&tx, table, c.generation).inspect(|ix| {
                    let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
                    open.insert(key, (c.generation, Arc::clone(ix)));
                })
            }
        };
        let result = ix.and_then(|ix| {
            {
                // under the lock of `stop`, so that a stop cannot fall between
                let _open = self.open.lock().unwrap_or_else(|e| e.into_inner());
                ix.stop_maintenance(self.stopping.load(Ordering::SeqCst));
            }
            ix.maintain(conn)
        });
        match result {
            Err(e) if !matches!(e, SqliteError::Stopped) => {
                // the table was dropped or made again while the round ran
                match read_conf(conn, &conf_table) {
                    Ok(now) if now.generation == c.generation => Err(e),
                    _ => Ok(Maintained::default()),
                }
            }
            other => other,
        }
    }
}

// ---- the scalar functions --------------------------------------------------------------------------------------------------------------

fn floats(b: &[u8]) -> impl Iterator<Item = f32> + '_ {
    b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c))
}

/// the two blobs of a distance function, or its error
fn two_vectors<'a>(ctx: &'a FnContext<'_>, name: &str) -> Result<(&'a [u8], &'a [u8])> {
    match (ctx.get_raw(0), ctx.get_raw(1)) {
        (ValueRef::Blob(a), ValueRef::Blob(b)) if a.len() == b.len() && a.len() % 4 == 0 => {
            Ok((a, b))
        }
        _ => Err(Error::ModuleError(format!("{name}: bad arguments"))),
    }
}

fn l2_distance(a: &[u8], b: &[u8]) -> f64 {
    floats(a)
        .zip(floats(b))
        .map(|(x, y)| {
            let d = f64::from(x) - f64::from(y);
            d * d
        })
        .sum()
}

fn cos_distance(a: &[u8], b: &[u8]) -> f64 {
    let (mut dot, mut aa, mut bb) = (0.0f64, 0.0f64, 0.0f64);
    for (x, y) in floats(a).zip(floats(b)) {
        let (x, y) = (f64::from(x), f64::from(y));
        dot += x * y;
        aa += x * x;
        bb += y * y;
    }
    // a zero vector is taken to be orthogonal to everything
    if aa == 0.0 || bb == 0.0 {
        1.0
    } else {
        1.0 - dot / (aa * bb).sqrt()
    }
}

/// `%.9g` of a float, as `vec1_to_json` prints it
fn format_g9(x: f32) -> String {
    let x = f64::from(x);
    // as SQLite's printf prints them
    if x.is_nan() {
        return "NaN".to_string();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-Inf" } else { "Inf" }.to_string();
    }
    if x == 0.0 {
        // SQLite's printf, which `vec1` uses, prints a negative zero as 0
        return "0".to_string();
    }
    let sci = format!("{x:.8e}");
    let (mant, exp) = sci.split_once('e').expect("an exponent");
    let exp: i32 = exp.parse().expect("an exponent number");
    if !(-4..9).contains(&exp) {
        let mant = mant.trim_end_matches('0').trim_end_matches('.');
        return format!("{mant}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    let s = format!("{x:.*}", (8 - exp).max(0) as usize);
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// `strtod` on the front of `s`: the number and the length it used, or none
fn parse_prefix(s: &str) -> Option<(f64, usize)> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        i += 1;
    }
    let start = i;
    if i < b.len() && matches!(b[i], b'+' | b'-') {
        i += 1;
    }
    let rest = &s[i..];
    for word in ["infinity", "inf", "nan"] {
        if rest.len() >= word.len()
            && rest.as_bytes()[..word.len()].eq_ignore_ascii_case(word.as_bytes())
        {
            let end = i + word.len();
            return s[start..end].parse::<f64>().ok().map(|x| (x, end));
        }
    }
    let digits = |mut j: usize| {
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        j
    };
    let int_end = digits(i);
    let mut j = int_end;
    let mut mantissa = int_end > i;
    if j < b.len() && b[j] == b'.' {
        let frac_end = digits(j + 1);
        mantissa |= frac_end > j + 1;
        j = frac_end;
    }
    if !mantissa {
        return None;
    }
    if j < b.len() && matches!(b[j], b'e' | b'E') {
        let mut e = j + 1;
        if e < b.len() && matches!(b[e], b'+' | b'-') {
            e += 1;
        }
        let exp_end = digits(e);
        if exp_end > e {
            j = exp_end;
        }
    }
    s[start..j].parse::<f64>().ok().map(|x| (x, j))
}

fn from_json(ctx: &FnContext<'_>) -> Result<Value> {
    let text = match ctx.get_raw(0) {
        ValueRef::Null => return Ok(Value::Null),
        ValueRef::Text(t) | ValueRef::Blob(t) => String::from_utf8_lossy(t).into_owned(),
        ValueRef::Integer(i) => i.to_string(),
        ValueRef::Real(x) => x.to_string(),
    };
    let bad = || Error::ModuleError("error parsing json vector".to_string());
    let mut rest = text.trim_start_matches(' ');
    rest = rest.strip_prefix('[').ok_or_else(bad)?;
    let mut out = Vec::new();
    loop {
        rest = rest.trim_start_matches(' ');
        let (x, used) = parse_prefix(rest).ok_or_else(bad)?;
        out.extend_from_slice(&(x as f32).to_le_bytes());
        rest = rest[used..].trim_start_matches(' ');
        if let Some(r) = rest.strip_prefix(']') {
            rest = r;
            break;
        }
        rest = rest.strip_prefix(',').ok_or_else(bad)?;
    }
    if !rest.trim_start_matches(' ').is_empty() {
        return Err(bad());
    }
    Ok(Value::Blob(out))
}

fn to_json(ctx: &FnContext<'_>) -> Result<String> {
    let b = match ctx.get_raw(0) {
        ValueRef::Blob(b) | ValueRef::Text(b) => b,
        _ => &[],
    };
    if b.is_empty() || b.len() % 4 != 0 {
        return fail_fn("invalid vector argument");
    }
    let items: Vec<String> = floats(b).map(format_g9).collect();
    Ok(format!("[{}]", items.join(",")))
}

/// an error of a function, as `vec1` words it
fn fail_fn<T>(msg: &str) -> Result<T> {
    Err(Error::ModuleError(format!("vec1: {msg}")))
}

fn config_function(ctx: &FnContext<'_>, shared: &Shared) -> Result<Value> {
    let name = match ctx.get_raw(0) {
        ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
        _ => String::new(),
    };
    let value = (ctx.len() == 2).then(|| ctx.get_raw(1));
    let mut s = settings(shared);
    if name.eq_ignore_ascii_case("nthread") {
        if let Some(v) = value {
            let n = match v {
                ValueRef::Integer(i) => i,
                ValueRef::Real(x) => x as i64,
                _ => 0,
            };
            if !(1..=128).contains(&n) {
                return fail_fn("nthread requires an integer value between 1 and 128");
            }
            s.nthread = n;
        }
        Ok(Value::Integer(s.nthread))
    } else if name.eq_ignore_ascii_case("nprobe") {
        if let Some(v) = value {
            let n = match v {
                ValueRef::Integer(i) => i as f64,
                ValueRef::Real(x) => x,
                _ => 0.0,
            };
            if n <= 0.0 {
                return fail_fn("nprobe must be a numeric value greater than 0.0");
            }
            s.nprobe = Some(n);
        }
        Ok(Value::Real(s.nprobe.unwrap_or(NPROBE_DEFAULT)))
    } else if name.eq_ignore_ascii_case("hwtimer") {
        if let Some(v) = value {
            // there is no hardware timer to read: the setting is kept and means nothing
            s.hwtimer = matches!(v, ValueRef::Integer(i) if i != 0);
        }
        Ok(Value::Integer(i64::from(s.hwtimer)))
    } else {
        fail_fn(&format!("no such parameter: {name}"))
    }
}

/// Registers the scalar functions of one prefix: `vec1_` (the names of `vec1`) or `tiervec_` (the names that this module always has)
fn register_functions(conn: &Connection, prefix: &str, shared: &Shared) -> Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_INNOCUOUS;
    conn.create_scalar_function(format!("{prefix}l2_distance").as_str(), 2, flags, |ctx| {
        let (a, b) = two_vectors(ctx, "vec1_l2_distance")?;
        Ok(l2_distance(a, b))
    })?;
    conn.create_scalar_function(format!("{prefix}cos_distance").as_str(), 2, flags, |ctx| {
        let (a, b) = two_vectors(ctx, "vec1_cos_distance")?;
        Ok(cos_distance(a, b))
    })?;
    if prefix == "vec1_" {
        conn.create_scalar_function("vec1_from_json", 1, flags, |ctx| from_json(ctx))?;
        for name in ["vec1_to_json", "vec1_to_json_f"] {
            conn.create_scalar_function(name, 1, flags, |ctx| to_json(ctx))?;
        }
        conn.create_scalar_function("vec1_info", 0, flags, |_| {
            Ok(format!("version tiervec {}", env!("CARGO_PKG_VERSION")))
        })?;
        for n in [1, 2] {
            let shared = Arc::clone(shared);
            // the setter changes the settings of the connection: not for the code of a schema (a view, a trigger) from an untrusted file
            let flags = if n == 2 {
                (flags | FunctionFlags::SQLITE_DIRECTONLY) & !FunctionFlags::SQLITE_INNOCUOUS
            } else {
                flags
            };
            conn.create_scalar_function("vec1_config", n, flags, move |ctx| {
                config_function(ctx, &shared)
            })?;
        }
        // an aggregate of `vec1` in the calls that train an IVF model: refused with the way out
        for n in [1, 2] {
            conn.create_scalar_function("vec1_train", n, flags, |_| -> Result<i64> {
                fail(
                    "vec1_train builds an IVF model, which tiervec does not use: rebuild with '{index:\"graph\"}' (approximate) or '{index:\"flat\"}' (exact)",
                )
            })?;
        }
    }
    Ok(())
}

/// Registers the module `tiervec` and its functions on `conn`: the functions `tiervec_l2_distance` and `tiervec_cos_distance`, and when the
/// connection has no `vec1` of its own (no function `vec1_l2_distance`) also the module `vec1` and the functions of `vec1`, so that SQL
/// written for `vec1` runs unchanged. A table of the real `vec1` is not opened here: its storage is its own.
pub fn register(conn: &Connection) -> Result<()> {
    // a second call would give the module settings that the functions of the first do not set
    let done: bool = conn.query_row(
        "SELECT count(*) > 0 FROM pragma_function_list WHERE name = 'tiervec_l2_distance'",
        [],
        |r| r.get(0),
    )?;
    if done {
        return Ok(());
    }
    let shared: Shared = Arc::new(Mutex::new(Settings {
        nprobe: None,
        nthread: 1,
        hwtimer: false,
    }));
    const MODULE: Module<Tab> = Module::update_module();
    conn.create_module("tiervec", &MODULE, Some(Arc::clone(&shared)))?;
    register_functions(conn, "tiervec_", &shared)?;
    let has_vec1: bool = conn.query_row(
        "SELECT count(*) > 0 FROM pragma_function_list WHERE name = 'vec1_l2_distance'",
        [],
        |r| r.get(0),
    )?;
    if !has_vec1 {
        conn.create_module("vec1", &MODULE, Some(Arc::clone(&shared)))?;
        register_functions(conn, "vec1_", &shared)?;
    }
    Ok(())
}
