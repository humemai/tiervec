//! The database: the same pragmas, tables and write statements for every engine. The rows are the truth; an index is kept beside them.
use bakeoff_stream::Res;
use bakeoff_stream::data::dot;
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

/// Above this many allowed rows the database's own exact search is not measured. Above 100,000 with room: a user of 10% of 1,000,000 rows has
/// about 100,000 to 110,000 of them over the stream, and it is measured at both checkpoints.
pub const EXACT_MOST_ROWS: i64 = 150_000;
const EXACT_SQL: &str = "SELECT id, v FROM items WHERE owner = ?1";

pub fn owned_rows(c: &Connection, owner: u32) -> Res<i64> {
    let mut s = c.prepare_cached("SELECT count(*) FROM items WHERE owner = ?1")?;
    Ok(s.query_row([owner], |r| r.get(0))?)
}

/// The filtered search a database can do with no index library: SQL picks the allowed rows through `items_owner`, and their fp32 vectors are
/// compared with the query, all of them, with the distance code of the exact answers. The ids of the `k` nearest, nearest first.
pub fn exact_allowed(c: &Connection, q: &[f32], k: usize, owner: u32, l2: bool) -> Res<Vec<u64>> {
    let mut s = c.prepare_cached(EXACT_SQL)?;
    let mut rows = s.query([owner])?;
    let mut top: Vec<(f32, u64)> = Vec::with_capacity(k + 1);
    let mut v = vec![0f32; q.len()];
    // scaled as the exact answers are (`data::exact`): for cosine the query and every row to length 1, for L2 as they are
    let unit = |x: &[f32]| {
        if l2 {
            1.0
        } else {
            1.0 / dot(x, x).sqrt().max(1e-20)
        }
    };
    let scale = unit(q);
    let q: Vec<f32> = q.iter().map(|x| x * scale).collect();
    while let Some(r) = rows.next()? {
        let id = r.get::<_, i64>(0)? as u64;
        let (chunks, rest) = r.get_ref(1)?.as_blob()?.as_chunks::<4>();
        if chunks.len() != v.len() || !rest.is_empty() {
            return Err("a vector of another length".into());
        }
        for (x, b) in v.iter_mut().zip(chunks) {
            *x = f32::from_le_bytes(*b);
        }
        let score = if l2 {
            2.0 * dot(&q, &v) - dot(&v, &v)
        } else {
            let scale = unit(&v);
            v.iter_mut().for_each(|x| *x *= scale);
            dot(&q, &v)
        };
        if top.len() < k || score > top[k - 1].0 {
            let at = top.partition_point(|b| b.0 >= score);
            top.insert(at, (score, id));
            top.truncate(k);
        }
    }
    Ok(top.into_iter().map(|b| b.1).collect())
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The database's exact filtered search returns the true nearest rows of the owner, in order, and reads them through the owner's index.
    #[test]
    fn exact_allowed_is_exact_and_uses_the_owner_index() {
        let c = Connection::open_in_memory().unwrap();
        create_schema(&c).unwrap();
        // fixed pseudo-random numbers
        let mut x = 0x9e37_79b9_u64;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % 2000) as f32 / 1000.0 - 1.0
        };
        let rows: Vec<Vec<f32>> = (0..600)
            .map(|_| (0..19).map(|_| next()).collect())
            .collect();
        for (i, v) in rows.iter().enumerate() {
            let (id, owner, v) = (i as u64 + 1, (i % 7) as u32, v.clone());
            apply(&c, &Change::Add { id, owner, v }).unwrap();
        }
        let q: Vec<f32> = (0..19).map(|_| next()).collect();
        for l2 in [false, true] {
            for owner in 0..7 {
                let mut all: Vec<(f32, u64)> = (0..600)
                    .filter(|i| i % 7 == owner as usize)
                    .map(|i| {
                        let v = &rows[i];
                        let s = if l2 {
                            -q.iter().zip(v).map(|(a, b)| (a - b) * (a - b)).sum::<f32>()
                        } else {
                            dot(&q, v) / dot(v, v).sqrt()
                        };
                        (s, i as u64 + 1)
                    })
                    .collect();
                all.sort_by(|a, b| b.0.total_cmp(&a.0));
                let want: Vec<u64> = all.iter().take(10).map(|a| a.1).collect();
                assert_eq!(
                    exact_allowed(&c, &q, 10, owner, l2).unwrap(),
                    want,
                    "{l2} {owner}"
                );
                assert_eq!(owned_rows(&c, owner).unwrap(), all.len() as i64);
            }
        }
        let plan: String = c
            .query_row(&format!("EXPLAIN QUERY PLAN {EXACT_SQL}"), [0], |r| {
                r.get(3)
            })
            .unwrap();
        assert!(plan.contains("items_owner"), "{plan}");
    }
}
