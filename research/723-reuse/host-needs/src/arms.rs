//! The four arms over one SQLite file: how each is loaded, opened, searched, and written. The engine settings are those of the arms
//! `dkm`, `tv-segments`, and `tv-onegraph-t5000` (codes only) of ../diskann3-memory (src/arms.rs and src/tv.rs, kit-sqlmem).
use crate::Res;
use bakeoff_stream::data::{Bin, K};
use diskann3_memory_proto::{Apply, Index, Options, WAL_PAGES};
use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tiervec::{Config, MergeMode, Metric, Scratch, SearchParams, SqliteIndex};

/// the threads of a build, for both engines (kit-sqlmem)
pub const BUILD_THREADS: u32 = 3;
/// SQLite page cache of the connection that searches and writes (kit-sqlmem's settings.tsv)
pub const CACHE_MIB: u64 = 256;
/// the efforts that are tried, the grid of kit-sqlmem
pub const EFFORTS: [usize; 28] = [
    10, 16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 80, 88, 96, 108, 120, 140, 160, 192, 240, 320,
    384, 480, 640, 800, 900, 1000,
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Dkm,
    TvSegments,
    /// the segments with the exact recheck from the host table
    TvRecheck,
    TvOne,
    Vec1,
}
impl Kind {
    pub fn parse(s: &str) -> Kind {
        match s {
            "dkm" => Kind::Dkm,
            "tv-segments" => Kind::TvSegments,
            "tv-segments-recheck" => Kind::TvRecheck,
            "tv-onegraph-t5000" => Kind::TvOne,
            "vec1" => Kind::Vec1,
            _ => crate::die(
                "--arm is dkm, tv-segments, tv-segments-recheck, tv-onegraph-t5000, or vec1",
            ),
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            Kind::Dkm => "dkm",
            Kind::TvSegments => "tv-segments",
            Kind::TvRecheck => "tv-segments-recheck",
            Kind::TvOne => "tv-onegraph-t5000",
            Kind::Vec1 => "vec1",
        }
    }
    pub fn is_tv(&self) -> bool {
        matches!(self, Kind::TvSegments | Kind::TvRecheck | Kind::TvOne)
    }
}

pub fn tv_config(k: Kind) -> Config {
    let mut c = Config::defaults();
    c.graph.sq8 = true;
    c.graph.sq8_only = k != Kind::TvRecheck;
    c.graph.sq8_centered = Some(true);
    c.merge_mode = MergeMode::Insert;
    c.build_threads = BUILD_THREADS;
    if k == Kind::TvOne {
        c.max_segments = 1;
        c.tail_limit = 5000;
    }
    c
}

pub fn dk_options(dim: usize, apply: Apply) -> Options {
    let mut o = Options::new(dim, false);
    o.apply = apply;
    o.threads = BUILD_THREADS as usize;
    o
}

#[cfg(vec1_avx2)]
unsafe extern "C" {
    fn sqlite3Vec1InitAVX2(
        db: *mut rusqlite::ffi::sqlite3,
        err: *mut *mut std::ffi::c_char,
        api: *const std::ffi::c_void,
    ) -> std::ffi::c_int;
}
unsafe extern "C" {
    fn hn_vec1_init(
        db: *mut rusqlite::ffi::sqlite3,
        err: *mut *mut std::ffi::c_char,
        api: *const std::ffi::c_void,
    ) -> std::ffi::c_int;
}
fn register_vec1(c: &Connection) -> Res<()> {
    let mut err: *mut std::ffi::c_char = std::ptr::null_mut();
    #[cfg(vec1_avx2)]
    let init = if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
        sqlite3Vec1InitAVX2
    } else {
        hn_vec1_init
    };
    #[cfg(not(vec1_avx2))]
    let init = hn_vec1_init;
    // SAFETY: the handle is open and owned by `c`; with VEC1_STATIC the API table is not read
    let rc = unsafe { init(c.handle(), &mut err, std::ptr::null()) };
    if rc != rusqlite::ffi::SQLITE_OK {
        return Err(format!("vec1 init failed: code {rc}").into());
    }
    Ok(())
}

fn fast_busy(n: i32) -> bool {
    std::thread::sleep(Duration::from_micros(250));
    n < 240_000
}
/// The host's connection: WAL, synchronous NORMAL, `wal_autocheckpoint` 4000, 256 MiB page cache, no mmap.
pub fn open_db(k: Kind, p: &Path) -> Res<Connection> {
    let mut c = Connection::open(p)?;
    c.execute_batch(&format!(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA wal_autocheckpoint={WAL_PAGES}; PRAGMA cache_size=-{}; PRAGMA mmap_size=0;",
        CACHE_MIB * 1024
    ))?;
    c.busy_handler(Some(fast_busy))?;
    if k == Kind::Vec1 {
        register_vec1(&c)?;
    }
    Ok(c)
}
/// The connection of a maintenance thread (src/tv.rs of ../diskann3-memory).
pub fn maintenance_conn(db: &Path) -> Res<Connection> {
    let c = Connection::open(db)?;
    c.busy_timeout(Duration::from_secs(60))?;
    c.execute_batch(&format!(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA wal_autocheckpoint={WAL_PAGES};"
    ))?;
    Ok(c)
}

pub fn bytes_of(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// An open index (vec1 has no handle: it is the virtual table).
pub enum Engine {
    Dkm(Index),
    Tv(Box<SqliteIndex>, Box<Scratch>),
    Vec1,
}
impl Engine {
    /// `apply` is for dkm only.
    pub fn open(k: Kind, c: &Connection, db: &Path, dim: usize, apply: Apply) -> Res<Engine> {
        Ok(match k {
            Kind::Dkm => {
                Engine::Dkm(Index::open(db, dk_options(dim, apply)).map_err(|e| e.to_string())?)
            }
            Kind::Vec1 => Engine::Vec1,
            _ => Engine::Tv(
                Box::new(SqliteIndex::open(c, "ix", tv_config(k))?),
                Box::default(),
            ),
        })
    }
    pub fn search(&mut self, c: &Connection, q: &[f32], effort: usize) -> Res<Vec<u32>> {
        Ok(match self {
            Engine::Dkm(ix) => {
                ix.set_effort(effort, effort);
                ix.search(c, q, K)
                    .map_err(|e| e.to_string())?
                    .iter()
                    .map(|h| h.0 as u32)
                    .collect()
            }
            Engine::Tv(ix, sc) => {
                let p = SearchParams::new(K, effort).compact_ef(effort);
                ix.search(c, q, &p, sc)?
                    .iter()
                    .map(|h| h.id as u32)
                    .collect()
            }
            Engine::Vec1 => c
                .prepare_cached("SELECT rowid FROM v(?1, '{K:10}')")?
                .query_map([bytes_of(q)], |r| r.get::<_, i64>(0))?
                .map(|r| r.map(|x| x as u32))
                .collect::<Result<_, _>>()?,
        })
    }
}

/// The write statements of the host: plain SQL on `base` (the engines' triggers note them), or on the vec1 table.
pub fn sql_add(k: Kind) -> &'static str {
    match k {
        Kind::Vec1 => "INSERT INTO v(rowid, vector) VALUES (?1, ?2)",
        _ => "INSERT INTO base(id, v) VALUES (?1, ?2)",
    }
}
pub fn sql_update(k: Kind) -> &'static str {
    match k {
        Kind::Vec1 => "UPDATE v SET vector = ?2 WHERE rowid = ?1",
        _ => "UPDATE base SET v = ?2 WHERE id = ?1",
    }
}
pub fn sql_delete(k: Kind) -> &'static str {
    match k {
        Kind::Vec1 => "DELETE FROM v WHERE rowid = ?1",
        _ => "DELETE FROM base WHERE id = ?1",
    }
}
/// One write statement; in a transaction of its own unless one is open.
pub fn write(c: &Connection, sql: &str, id: u32, v: Option<&[u8]>) -> Res<()> {
    let mut st = c.prepare_cached(sql)?;
    let n = match v {
        Some(v) => st.execute(params![id, v])?,
        None => st.execute(params![id])?,
    };
    // the virtual table does not report changes the same way
    if n != 1 && !sql.contains(" v ") && !sql.contains(" v(") {
        return Err(format!("{sql}: {n} rows for id {id}").into());
    }
    Ok(())
}

/// Loads `rows` (id, pool index) into a new database and builds the index; returns (load seconds, build seconds).
pub fn load(k: Kind, db: &Path, bin: &Bin, rows: &[(u32, usize)]) -> Res<(f64, f64)> {
    let c = open_db(k, db)?;
    let t = std::time::Instant::now();
    c.execute_batch(match k {
        Kind::Vec1 => "CREATE VIRTUAL TABLE v USING vec1(vector)",
        _ => "CREATE TABLE base(id INTEGER PRIMARY KEY, v BLOB NOT NULL)",
    })?;
    for part in rows.chunks(50_000) {
        let tx = c.unchecked_transaction()?;
        for &(id, pi) in part {
            write(&tx, sql_add(k), id, Some(&bin.bytes(pi)))?;
        }
        tx.commit()?;
    }
    let load_s = t.elapsed().as_secs_f64();
    let t = std::time::Instant::now();
    match k {
        // builds the graph from `base` and writes the snapshot
        Kind::Dkm => drop(Engine::open(k, &c, db, bin.d, Apply::Manual)?),
        // vec1's flat index with cosine distance; without it a search is a scan too, but by L2
        Kind::Vec1 => {
            c.execute(
                "INSERT INTO v(cmd, arg) VALUES ('rebuild', '{\"index\":\"flat\",\"distance\":\"cos\"}')",
                [],
            )?;
        }
        _ => {
            let m = maintenance_conn(db)?;
            let ix = SqliteIndex::create_over(
                &m,
                "ix",
                "base",
                "v",
                bin.d,
                Metric::Cosine,
                tv_config(k),
            )?;
            while ix.tail_rows(&m)? > 0 {
                let Some(mut plan) = ix.prepare_seal(&m)? else {
                    break;
                };
                ix.stage_seal(&m, &mut plan)?;
                if !ix.publish(&m, &plan)? {
                    return Err("the seal of the load was refused".into());
                }
            }
            ix.maintain(&m)?;
            ix.checkpoint_wal(&m)?;
        }
    }
    let build_s = t.elapsed().as_secs_f64();
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    Ok((load_s, build_s))
}

/// The files of a state: the database, SQLite's files beside it, and DiskANN3's snapshot.
pub fn files(db: &Path) -> Vec<PathBuf> {
    ["", "-wal", "-shm", ".dkindex", ".dkindex.tmp"]
        .iter()
        .map(|s| PathBuf::from(format!("{}{s}", db.display())))
        .filter(|p| p.exists())
        .collect()
}
