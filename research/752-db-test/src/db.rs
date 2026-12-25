//! The database: the same pragmas, tables and write statements for every engine. The rows are the truth; an index is kept beside them.
use bakeoff_stream::Res;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Durability {
    Normal,
    Full,
}
impl Durability {
    pub fn parse(s: &str) -> Res<Durability> {
        match s {
            "normal" => Ok(Durability::Normal),
            "full" => Ok(Durability::Full),
            _ => Err("--sync is normal or full".into()),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Durability::Normal => "NORMAL",
            Durability::Full => "FULL",
        }
    }
}

pub const PAGE_SIZE: u32 = 4096;
/// bytes kept free at the end of each page, where the checksum VFS (cksumvfs, as in HumemDB) writes and from where it checks each page read
pub const RESERVED_BYTES: i32 = 8;

pub fn file(dir: &Path) -> PathBuf {
    dir.join("test.db")
}

/// Opens one connection with the pragmas of the test. `writer` gets the 32 MiB page cache; a reader keeps SQLite's default.
pub fn open(path: &Path, d: Durability, writer: bool) -> Res<Connection> {
    let c = Connection::open(path)?;
    c.busy_timeout(std::time::Duration::from_millis(5000))?;
    // reserved bytes and the page size take effect only before the first page is written
    let mut reserve = RESERVED_BYTES;
    // SAFETY: an open handle, the schema name is NULL (main), and FCNTL_RESERVE_BYTES takes an int in and out
    let rc = unsafe {
        rusqlite::ffi::sqlite3_file_control(
            c.handle(),
            std::ptr::null(),
            rusqlite::ffi::SQLITE_FCNTL_RESERVE_BYTES,
            (&raw mut reserve).cast(),
        )
    };
    if rc != 0 {
        return Err(format!("cannot reserve page bytes: sqlite error {rc}").into());
    }
    c.pragma_update(None, "page_size", PAGE_SIZE)?;
    let mode: String = c.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    if mode != "wal" {
        return Err(format!("journal_mode is {mode}, not wal").into());
    }
    c.pragma_update(None, "synchronous", d.name())?;
    if writer {
        c.pragma_update(None, "cache_size", -32768)?;
    }
    let _: i64 = c.query_row("PRAGMA mmap_size=0", [], |r| r.get(0))?;
    let _: i64 = c.query_row("PRAGMA wal_autocheckpoint=1000", [], |r| r.get(0))?;
    let _: i64 = c.query_row("PRAGMA journal_size_limit=67108864", [], |r| r.get(0))?;
    c.pragma_update(None, "foreign_keys", true)?;
    Ok(c)
}

/// `items` holds the vectors; `owner` is what the filtered searches select on; `docs` stands for the other data of the database (the mixed
/// transaction); `meta` holds which index is current (own way).
pub fn create_schema(c: &Connection) -> Res<()> {
    c.execute_batch(
        "CREATE TABLE items(id INTEGER PRIMARY KEY, owner INTEGER NOT NULL, v BLOB NOT NULL);
         CREATE INDEX items_owner ON items(owner);
         CREATE TABLE docs(id INTEGER PRIMARY KEY, stamp INTEGER NOT NULL);
         CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT NOT NULL);",
    )?;
    Ok(())
}

pub fn blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}
pub fn floats(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

/// One change of one row, the unit every engine gets.
#[derive(Clone, Debug)]
pub enum Change {
    Add {
        id: u64,
        owner: u32,
        v: Vec<f32>,
    },
    Update {
        id: u64,
        v: Vec<f32>,
    },
    Delete {
        id: u64,
    },
    /// the ordinary-table part of a mixed transaction; no index is concerned
    Doc {
        id: u64,
        stamp: Option<u64>,
    },
}

/// The statements of a change, the same for every engine: what an engine keeps beside them in the same transaction is done by triggers on
/// `items` (the common way's change log, tiervec's own triggers).
pub fn apply(c: &Connection, ch: &Change) -> Res<()> {
    let n = match ch {
        Change::Add { id, owner, v } => c
            .prepare_cached("INSERT INTO items(id, owner, v) VALUES(?1, ?2, ?3)")?
            .execute(params![*id as i64, owner, blob(v)])?,
        Change::Update { id, v } => c
            .prepare_cached("UPDATE items SET v = ?2 WHERE id = ?1")?
            .execute(params![*id as i64, blob(v)])?,
        Change::Delete { id } => c.prepare_cached("DELETE FROM items WHERE id = ?1")?.execute([*id as i64])?,
        Change::Doc { id, stamp: Some(s) } => c
            .prepare_cached("INSERT INTO docs(id, stamp) VALUES(?1, ?2) ON CONFLICT(id) DO UPDATE SET stamp = ?2")?
            .execute(params![*id as i64, *s as i64])?,
        Change::Doc { id, stamp: None } => {
            c.prepare_cached("DELETE FROM docs WHERE id = ?1")?.execute([*id as i64])?;
            1
        }
    };
    if n != 1 {
        return Err(format!("a change touched {n} rows: {ch:?}").into());
    }
    Ok(())
}

/// Runs `f` again while another writer holds the lock longer than the busy timeout.
pub fn retry<T, E: std::borrow::Borrow<rusqlite::Error>>(
    mut f: impl FnMut() -> Result<T, E>,
) -> Result<T, E> {
    loop {
        match f() {
            Err(e) if e.borrow().sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) => {
            }
            done => return done,
        }
    }
}
fn begin(c: &Connection) -> Res<()> {
    let mut s = c.prepare_cached("BEGIN IMMEDIATE")?;
    retry(|| s.execute([]))?;
    Ok(())
}

/// Runs `changes` as one durable transaction.
pub fn transaction(c: &Connection, changes: &[Change]) -> Res<()> {
    begin(c)?;
    for ch in changes {
        if let Err(e) = apply(c, ch) {
            c.execute_batch("ROLLBACK")?;
            return Err(e);
        }
    }
    c.prepare_cached("COMMIT")?.execute([])?;
    Ok(())
}

pub fn row(c: &Connection, id: u64) -> Res<Option<(u32, Vec<f32>)>> {
    Ok(
        c.prepare_cached("SELECT owner, v FROM items WHERE id = ?1")?
            .query_row([id as i64], |r| {
                Ok((r.get::<_, u32>(0)?, floats(r.get_ref(1)?.as_blob()?)))
            })
            .optional()?,
    )
}

/// The rows a condition allows: the SQL of every filtered search that evaluates its condition in the database.
pub fn allowed(c: &Connection, owner: u32) -> Res<std::collections::HashSet<u64>> {
    let mut s = c.prepare_cached("SELECT id FROM items WHERE owner = ?1")?;
    let ids = s.query_map([owner], |r| r.get::<_, i64>(0))?;
    Ok(ids.map(|i| i.map(|i| i as u64)).collect::<Result<_, _>>()?)
}

/// Post-filtering: of `ids` (nearest first), the ones the condition allows, the first `k`.
pub fn keep_allowed(c: &Connection, ids: &[u64], owner: u32, k: usize) -> Res<Vec<u64>> {
    let list = serde_json::to_string(ids)?;
    let mut s = c.prepare_cached(
        "SELECT id FROM items WHERE owner = ?1 AND id IN (SELECT value FROM json_each(?2))",
    )?;
    let ok: std::collections::HashSet<u64> = s
        .query_map(params![owner, list], |r| r.get::<_, i64>(0))?
        .map(|i| i.map(|i| i as u64))
        .collect::<Result<_, _>>()?;
    Ok(ids
        .iter()
        .copied()
        .filter(|i| ok.contains(i))
        .take(k)
        .collect())
}

/// Applies `changes`, calls `inside` while the transaction is open, and rolls back.
pub fn rolled_back(
    c: &Connection,
    changes: &[Change],
    inside: impl FnOnce() -> Res<()>,
) -> Res<()> {
    begin(c)?;
    let did = changes
        .iter()
        .try_for_each(|ch| apply(c, ch))
        .and_then(|()| inside());
    c.execute_batch("ROLLBACK")?;
    did
}
