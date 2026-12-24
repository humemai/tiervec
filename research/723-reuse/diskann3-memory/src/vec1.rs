//! The arms `vec1-flat` and `vec1-ivf`: SQLite's own vector extension `vec1`, the file that HumemDB ships (vec1/PIN), on the
//! SQLite of the other arms. The vectors are stored once, in the table of `vec1` itself: there is no `base` table beside it. Writes are plain SQL on the
//! virtual table, one transaction each, on the connection that searches. `vec1` has no background work of any kind.
//!
//! `vec1-flat` is what HumemDB's users get today: exact search without training, `rebuild` with `{index:"flat"}` as HumemDB's vector
//! index makes it, the whole index scanned for every query.
//! `vec1-ivf` is an index that a user can train by hand (not HumemDB's default): `sqrt(N)` buckets, OPQ codes of 64 bytes, trained on
//! `100 * buckets` rows (every third row at 100,000) after the load, then `rebuild`; a search asks for `RERANK` candidates and ranks
//! them by the exact vectors in SQL.
//! The effort of the harness is `nprobe`. The model is not retrained during the stream; `vec1retrain` measures a retrain afterwards.
//!
//! A search inside a write transaction may not see rows that the same transaction added (docs/VEC1-INTERNALS.md, read from the source,
//! not run). The stream searches outside of transactions only.
use crate::arms::{self, Arm, bytes_of, open_db, tx};
use crate::data::{Bin, K, NCK, read_queries, read_truth};
use crate::{Args, Res};
use bakeoff_stream::proc::status;
use bakeoff_stream::score::recall;
use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const KINDS: [&str; 2] = ["vec1-flat", "vec1-ivf"];
/// bytes of an OPQ code
const CODESIZE: usize = 64;
/// candidates that a search of `vec1-ivf` ranks again by their exact vectors (`K` of the query)
const RERANK: usize = 200;
/// threads of training and of a rebuild, as the builds of the other arms
const BUILD_THREADS: usize = 3;

#[cfg(vec1_avx2)]
unsafe extern "C" {
    fn sqlite3Vec1InitAVX2(
        db: *mut rusqlite::ffi::sqlite3,
        err: *mut *mut std::ffi::c_char,
        api: *const std::ffi::c_void,
    ) -> std::ffi::c_int;
}
unsafe extern "C" {
    fn h2h_vec1_init(
        db: *mut rusqlite::ffi::sqlite3,
        err: *mut *mut std::ffi::c_char,
        api: *const std::ffi::c_void,
    ) -> std::ffi::c_int;
}

fn avx2() -> bool {
    #[cfg(vec1_avx2)]
    {
        std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
    }
    #[cfg(not(vec1_avx2))]
    {
        false
    }
}

pub fn kernel() -> (String, bool) {
    (
        format!("vec1 {}", if avx2() { "AVX2" } else { "default build" }),
        true,
    )
}

/// The connection of the arm `dkm` (`open_db`) with `vec1` on it.
pub(crate) fn open_vec1(db: &Path) -> Res<Connection> {
    let c = open_db(db)?;
    let mut err: *mut std::ffi::c_char = std::ptr::null_mut();
    #[cfg(vec1_avx2)]
    let init = if avx2() {
        sqlite3Vec1InitAVX2
    } else {
        h2h_vec1_init
    };
    #[cfg(not(vec1_avx2))]
    let init = h2h_vec1_init;
    // SAFETY: the handle is open and owned by `c`; with VEC1_STATIC the API table is not read
    let rc = unsafe { init(c.handle(), &mut err, std::ptr::null()) };
    if rc != rusqlite::ffi::SQLITE_OK {
        return Err(format!("vec1 init failed: code {rc}").into());
    }
    c.query_row(
        "SELECT vec1_config('nthread', ?1)",
        [BUILD_THREADS as i64],
        |_| Ok(()),
    )?;
    Ok(c)
}

fn distance() -> &'static str {
    if arms::is_l2() { "l2" } else { "cos" }
}

/// The query of the arm: the statement and the `arg` of the virtual table.
fn query(kind: &str, nprobe: usize) -> (String, String) {
    if kind == "vec1-flat" {
        return ("SELECT rowid FROM v(?1, ?2)".into(), format!("{{K:{K}}}"));
    }
    (
        format!(
            "SELECT rowid FROM v(?1, ?2) ORDER BY vec1_{}_distance(?1, vector) LIMIT {K}",
            distance()
        ),
        format!("{{K:{RERANK}, nprobe:{nprobe}}}"),
    )
}

fn run_query(c: &Connection, sql: &str, arg: &str, q: &[u8]) -> Res<Vec<u32>> {
    let mut st = c.prepare_cached(sql)?;
    let rows = st.query_map(params![q, arg], |r| r.get::<_, u32>(0))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// `vec1_train` on the rows of `v`, and `rebuild` with the model: (buckets, training seconds, rebuild seconds).
pub(crate) fn train(c: &Connection) -> Res<(usize, f64, f64)> {
    let n: i64 = c.query_row("SELECT count(*) FROM v", [], |r| r.get(0))?;
    let nbucket = ((n as f64).sqrt().round() as usize).max(2);
    let json = format!(
        "{{nbucket:{nbucket}, codesize:{CODESIZE}, quantizer:\"opq\", distance:\"{}\", nthread:{BUILD_THREADS}}}",
        distance()
    );
    let stride = (n / (100 * nbucket as i64)).max(1);
    let t = Instant::now();
    let model: Vec<u8> = c.query_row(
        "SELECT vec1_train(vector, ?1) FROM v WHERE rowid % ?2 = 0",
        params![json, stride],
        |r| r.get(0),
    )?;
    let train_s = t.elapsed().as_secs_f64();
    let t = Instant::now();
    c.execute("INSERT INTO v(cmd, arg) VALUES ('rebuild', ?1)", [model])?;
    Ok((nbucket, train_s, t.elapsed().as_secs_f64()))
}

pub struct Vec1Arm {
    kind: &'static str,
    db: PathBuf,
    c: Connection,
    /// 0 for `vec1-flat`
    nbucket: usize,
    train_s: f64,
    rebuild_s: f64,
    sql: String,
    arg: String,
}
impl Vec1Arm {
    pub fn new(kind: &'static str, db: &Path) -> Res<Self> {
        let (sql, arg) = query(kind, 1);
        Ok(Vec1Arm {
            kind,
            db: db.to_path_buf(),
            c: open_vec1(db)?,
            nbucket: 0,
            train_s: 0.0,
            rebuild_s: 0.0,
            sql,
            arg,
        })
    }
    fn write(&self, sql: &str, p: impl rusqlite::Params) -> Res<()> {
        tx(&self.c, || {
            self.c.prepare_cached(sql)?.execute(p)?;
            Ok(())
        })
    }
}

impl Arm for Vec1Arm {
    fn load(&mut self, bin: &Bin, rows: &[(u32, usize)]) -> Res<()> {
        self.c
            .execute_batch("CREATE VIRTUAL TABLE v USING vec1(vector)")?;
        tx(&self.c, || {
            let mut st = self
                .c
                .prepare("INSERT INTO v(rowid, vector) VALUES (?1, ?2)")?;
            for &(id, pi) in rows {
                st.execute(params![id, bin.bytes(pi)])?;
            }
            Ok(())
        })?;
        if self.kind == "vec1-ivf" {
            (self.nbucket, self.train_s, self.rebuild_s) = train(&self.c)?;
        } else {
            let t = Instant::now();
            self.c.execute(
                "INSERT INTO v(cmd, arg) VALUES ('rebuild', ?1)",
                [format!("{{index:\"flat\", distance:\"{}\"}}", distance())],
            )?;
            self.rebuild_s = t.elapsed().as_secs_f64();
        }
        Ok(())
    }
    fn reopen(&mut self) -> Res<()> {
        // only a run that copies a database (--template) reopens: the number of buckets is known to the run that trained it alone
        if self.kind == "vec1-ivf" {
            return Err("vec1-ivf does not run from a --template copy".into());
        }
        self.c = open_vec1(&self.db)?;
        Ok(())
    }
    /// `nprobe`: the grid of the other arms, cut at the number of buckets (all buckets is the most there is). `vec1-flat` has no effort.
    fn settings(&self) -> Vec<f64> {
        if self.kind == "vec1-flat" {
            return vec![0.0];
        }
        let max = self.nbucket as f64;
        let mut s: Vec<f64> = arms::EFFORTS.iter().copied().filter(|e| *e < max).collect();
        if arms::EFFORTS.iter().any(|e| *e >= max) {
            s.push(max);
        }
        s
    }
    fn set(&mut self, s: f64) {
        (self.sql, self.arg) = query(self.kind, s as usize);
    }
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>> {
        run_query(&self.c, &self.sql, &self.arg, &bytes_of(q))
    }
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()> {
        self.write(
            "INSERT INTO v(rowid, vector) VALUES (?1, ?2)",
            params![id, bytes_of(v)],
        )
    }
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()> {
        self.write(
            "UPDATE v SET vector = ?2 WHERE rowid = ?1",
            params![id, bytes_of(v)],
        )
    }
    fn delete(&mut self, id: u32) -> Res<()> {
        self.write("DELETE FROM v WHERE rowid = ?1", params![id])
    }
    fn conn(&self) -> &Connection {
        &self.c
    }
    fn shape(&self) -> String {
        self.c
            .query_row("SELECT count(*) FROM v_idx", [], |r| r.get::<_, i64>(0))
            .map_or("null".into(), |n| format!("{{\"lists\":{n}}}"))
    }
    fn bg_json(&self) -> String {
        // the candidates of a search that are read again with their exact vectors
        let rerank = if self.kind == "vec1-ivf" {
            RERANK.to_string()
        } else {
            "null".into()
        };
        let codesize = if self.kind == "vec1-ivf" { CODESIZE } else { 0 };
        format!(
            "{{\"rows_per_search\":{rerank},\"errors\":0,\"nbucket\":{},\"codesize\":{codesize},\"train_s\":{:.2},\"rebuild_s\":{:.2},\"build_threads\":{BUILD_THREADS},\"shape\":{}}}",
            self.nbucket,
            self.train_s,
            self.rebuild_s,
            self.shape()
        )
    }
    fn mem_json(&self) -> String {
        let (mut cur, mut hi) = (0i32, 0i32);
        // SAFETY: the handle is open and owned by `c`; the two out-values are local integers
        unsafe {
            rusqlite::ffi::sqlite3_db_status(
                self.c.handle(),
                rusqlite::ffi::SQLITE_DBSTATUS_CACHE_USED,
                &mut cur,
                &mut hi,
                0,
            );
        }
        format!("\"cache_used_main_bytes\":{cur}")
    }
}

/// `opentime` for these arms: a new connection, then the first search, which reads the model. The fields have the names of the arm `dkm`;
/// the index is inside the database file, so there is no snapshot file.
pub fn opentime(kind: &str, db: &Path) -> Res<()> {
    let q: Vec<u8> = {
        let c = open_vec1(db)?;
        c.query_row("SELECT vector FROM v LIMIT 1", [], |r| r.get(0))?
    };
    let t = Instant::now();
    let c = open_vec1(db)?;
    // vec1's default nprobe is a share of the buckets, 0.05
    let (sql, mut arg) = query(kind, 1);
    arg = arg.replace(", nprobe:1}", "}");
    let hits = run_query(&c, &sql, &arg, &q)?;
    let open_ms = t.elapsed().as_secs_f64() * 1e3;
    let (rss, hwm) = (status("VmRSS:"), status("VmHWM:"));
    if hits.len() != K {
        return Err(format!("the first search after the open found {} rows", hits.len()).into());
    }
    println!(
        "{{\"opened_from\":\"database\",\"open_ms\":{open_ms:.0},\"replayed_rows\":0,\"snapshot_bytes\":0,\"db_bytes\":{},\"rss_kib\":{rss},\"vmhwm_kib\":{hwm}}}",
        std::fs::metadata(db)?.len()
    );
    Ok(())
}

/// The number after `"name":` in a result line.
fn field(line: &str, name: &str) -> Option<f64> {
    let rest = line.split_once(&format!("\"{name}\":"))?.1;
    rest.split([',', '}']).next()?.trim().parse().ok()
}

/// `vec1retrain --db F --queries Q --truth T --result result.jsonl`: after the stream of `vec1-ivf`, a new model from the rows as they
/// are now and a `rebuild` with it (which holds the write lock for its whole run), and the recall before and after at the effort of the
/// run, against the exact answers of the end of the stream. A run that was stopped early has no exact answers for its end: the times only.
pub fn retrain_cmd(a: &Args) -> Res<()> {
    let db = PathBuf::from(a.req("db"));
    let line = std::fs::read_to_string(a.req("result"))?;
    let nprobe = field(&line, "setting").ok_or("no setting in the result")? as usize;
    let whole = field(&line, "aborted_at_op") == Some(0.0);
    let qs = read_queries(&a.req("queries"), NCK)?;
    let truth = read_truth(&a.req("truth"))?;
    let c = open_vec1(&db)?;
    let (sql, arg) = query("vec1-ivf", nprobe);
    let measure = || -> Res<String> {
        if !whole {
            return Ok("null".into());
        }
        let mut got = Vec::new();
        for q in &qs[..NCK] {
            got.push(run_query(&c, &sql, &arg, &bytes_of(q))?);
        }
        let last = truth.last().ok_or("an empty truth file")?;
        Ok(format!("{:.4}", recall(&got, last)))
    };
    let before = measure()?;
    let (nbucket, train_s, rebuild_s) = train(&c)?;
    let after = measure()?;
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    println!(
        "{{\"nprobe\":{nprobe},\"nbucket\":{nbucket},\"retrain_train_s\":{train_s:.2},\"retrain_rebuild_s\":{rebuild_s:.2},\"recall_before_retrain\":{before},\"recall_after_retrain\":{after},\"db_bytes_after_retrain\":{},\"vmhwm_retrain_kib\":{}}}",
        std::fs::metadata(&db)?.len(),
        status("VmHWM:")
    );
    Ok(())
}
