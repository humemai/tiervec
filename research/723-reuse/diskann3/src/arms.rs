//! The three arms behind one interface. A write operation is one transaction on one connection (WAL, synchronous NORMAL, 256 MiB
//! page cache, no mmap: the settings of bench/vec1). For the tiervec arm the call a host makes after a commit, `maintain`, is part of
//! the write (as in bench/vec1/src/churn.rs).
use crate::Res;
use crate::data::{Bin, K};
use diskann_vector::distance::Metric as DMetric;
use diskann3_sqlite_proto::{Dk, Settings};
use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use tiervec::{Config, Metric, Scratch, SearchParams, SqliteIndex};

unsafe extern "C" {
    fn h2h_vec1_init(
        db: *mut rusqlite::ffi::sqlite3,
        err: *mut *mut std::ffi::c_char,
        api: *const std::ffi::c_void,
    ) -> std::ffi::c_int;
}

/// The distance of the run: cosine (default) or squared L2, set once from `--metric`.
pub static L2: AtomicBool = AtomicBool::new(false);
pub fn is_l2() -> bool {
    L2.load(Ordering::Relaxed)
}

pub fn open_db(p: &Path) -> Res<Connection> {
    let c = Connection::open(p)?;
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-262144; PRAGMA mmap_size=0;")?;
    Ok(c)
}
pub fn register_vec1(c: &Connection) -> Res<()> {
    let mut err: *mut std::ffi::c_char = std::ptr::null_mut();
    // SAFETY: the handle is open and owned by `c`; with VEC1_STATIC the API table is not read
    let rc = unsafe { h2h_vec1_init(c.handle(), &mut err, std::ptr::null()) };
    if rc != rusqlite::ffi::SQLITE_OK {
        return Err(format!("vec1 init failed: {rc}").into());
    }
    Ok(())
}
pub fn bytes_of(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub trait Arm {
    fn load(&mut self, bin: &Bin, rows: &[(u32, usize)]) -> Res<()>;
    /// attach to a database that `load` made earlier (a copy of its file)
    fn reopen(&mut self) -> Res<()>;
    fn settings(&self) -> Vec<f64>;
    fn set(&mut self, s: f64);
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>>;
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()>;
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()>;
    fn delete(&mut self, id: u32) -> Res<()>;
    /// the host connection, for the `ANALYZE`-free checkpointing and file sizes
    fn conn(&self) -> &Connection;
    /// start the work that runs beside the operations on its own thread and connection (the stream calls it once, before the first operation)
    fn start_background(&mut self) -> Res<()> {
        Ok(())
    }
}

pub fn make(kind: &str, db: &Path, n: usize) -> Res<Box<dyn Arm>> {
    let c = open_db(db)?;
    Ok(match kind {
        "dk" | "dk2" => Box::new(DkArm {
            own: kind == "dk2",
            c,
            dk: None,
            l: 100,
            db: db.to_path_buf(),
            stop: Arc::new(AtomicBool::new(false)),
            worker: None,
        }),
        "tv" | "tvt" => Box::new(TvArm {
            c,
            ix: None,
            ef: 80,
            sc: Scratch::new(),
            thread: kind == "tvt",
            db: db.to_path_buf(),
            stop: Arc::new(AtomicBool::new(false)),
            worker: None,
        }),
        "vec1" => {
            register_vec1(&c)?;
            Box::new(Vec1Arm { c, nprobe: 8.0, n })
        }
        "vec1x" => {
            register_vec1(&c)?;
            Box::new(Vec1Arm {
                c,
                nprobe: 0.0,
                n: 0,
            })
        }
        "scan" => Box::new(ScanArm { c, dim: 768 }),
        _ => return Err("arm is dk, dk2, tv, vec1, vec1x or scan".into()),
    })
}

fn tx<T>(c: &Connection, f: impl FnOnce() -> Res<T>) -> Res<T> {
    c.execute_batch("BEGIN IMMEDIATE")?;
    match f() {
        Ok(v) => {
            c.execute_batch("COMMIT")?;
            Ok(v)
        }
        Err(e) => {
            let _ = c.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}
fn ann<T>(r: Result<T, diskann::ANNError>) -> Res<T> {
    r.map_err(|e| format!("{e:?}").into())
}

// ---- DiskANN3 over SQLite ----
pub struct DkArm {
    pub own: bool,
    pub c: Connection,
    pub dk: Option<Dk>,
    pub l: usize,
    db: PathBuf,
    /// the background sweep (`drop_deleted_neighbors` over all lists, in slices) on its own thread and connection; off with `DK_SWEEP=0`
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
impl DkArm {
    fn start_sweep(&mut self) -> Res<()> {
        if std::env::var("DK_SWEEP").as_deref() == Ok("0") {
            return Ok(());
        }
        let dk = self.dk.clone().ok_or("no index")?;
        let conn = open_db(&self.db)?;
        conn.execute_batch("PRAGMA busy_timeout=60000")?;
        let stop = self.stop.clone();
        self.worker = Some(std::thread::spawn(move || {
            let mut lo = 0u32;
            while !stop.load(Ordering::Acquire) {
                let hi = lo.saturating_add(512);
                let r = conn
                    .execute_batch("BEGIN IMMEDIATE")
                    .map_err(|e| e.to_string())
                    .and_then(|_| {
                        let r = dk.sweep_range(
                            &conn,
                            lo,
                            if hi >= 4_000_000_000 { u32::MAX } else { hi },
                        );
                        conn.execute_batch("COMMIT").map_err(|e| e.to_string())?;
                        r.map_err(|e| format!("{e:?}"))
                    });
                if let Err(e) = r {
                    eprintln!("sweep thread: {e}");
                    let _ = conn.execute_batch("ROLLBACK");
                    return;
                }
                // the id space of the host table is dense from 1: wrap round after the largest id
                let max: u32 = conn
                    .query_row("SELECT COALESCE(MAX(id), 0) FROM base", [], |r| r.get(0))
                    .unwrap_or(0);
                lo = if hi > max { 0 } else { hi };
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }));
        Ok(())
    }
}
impl Drop for DkArm {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}
impl Arm for DkArm {
    fn load(&mut self, bin: &Bin, rows: &[(u32, usize)]) -> Res<()> {
        self.c
            .execute_batch("CREATE TABLE base (id INTEGER PRIMARY KEY, v BLOB NOT NULL)")?;
        let sample = rows.len().min(1000);
        let mut start = vec![0f32; bin.d];
        for (_, pi) in &rows[..sample] {
            for (s, x) in start.iter_mut().zip(bin.row(*pi)) {
                *s += x / sample as f32;
            }
        }
        let st = Settings {
            dim: bin.d,
            metric: if is_l2() {
                DMetric::L2
            } else {
                DMetric::Cosine
            },
            degree: 64,
            l_build: 100,
            own: self.own,
            alpha_milli: std::env::var("DK_ALPHA")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(2000),
        };
        let dk = ann(Dk::create(&self.c, &st, &start))?;
        for ch in rows.chunks(500) {
            self.c.execute_batch("BEGIN")?;
            for (id, pi) in ch {
                ann(dk.insert(&self.c, *id, &bin.row(*pi)))?;
            }
            self.c.execute_batch("COMMIT")?;
        }
        self.dk = Some(dk);
        Ok(())
    }
    fn reopen(&mut self) -> Res<()> {
        self.dk = Some(ann(Dk::open(&self.c))?);
        Ok(())
    }
    fn start_background(&mut self) -> Res<()> {
        self.start_sweep()
    }
    fn settings(&self) -> Vec<f64> {
        vec![20.0, 30.0, 40.0, 60.0, 80.0, 120.0, 200.0]
    }
    fn set(&mut self, s: f64) {
        self.l = s as usize;
        self.dk.as_mut().unwrap().l_search = self.l;
    }
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>> {
        Ok(ann(self.dk.as_ref().unwrap().search(&self.c, q, K))?
            .iter()
            .map(|x| x.0)
            .collect())
    }
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()> {
        let dk = self.dk.as_ref().unwrap();
        tx(&self.c, || ann(dk.insert(&self.c, id, v)))
    }
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()> {
        let dk = self.dk.as_ref().unwrap();
        tx(&self.c, || ann(dk.update(&self.c, id, v)))
    }
    fn delete(&mut self, id: u32) -> Res<()> {
        let dk = self.dk.as_ref().unwrap();
        tx(&self.c, || ann(dk.delete(&self.c, id)))
    }
    fn conn(&self) -> &Connection {
        &self.c
    }
}

// ---- tiervec's SQLite adapter, store-once, defaults ----
pub struct TvArm {
    c: Connection,
    ix: Option<Arc<SqliteIndex>>,
    ef: usize,
    sc: Scratch,
    /// `tvt`: seals and merges run on their own thread and connection (as bench/vec1 `--maintain thread`); `tv`: after each commit, inline
    thread: bool,
    db: PathBuf,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
impl TvArm {
    fn start_worker(&mut self) -> Res<()> {
        if !self.thread {
            return Ok(());
        }
        let ix = self.ix.clone().ok_or("no index")?;
        let conn = open_db(&self.db)?;
        conn.execute_batch("PRAGMA busy_timeout=60000")?;
        let stop = self.stop.clone();
        self.worker = Some(std::thread::spawn(move || {
            while !stop.load(Ordering::Acquire) {
                if let Err(e) = ix.maintain(&conn) {
                    eprintln!("maintenance thread: {e}");
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }));
        Ok(())
    }
    fn after_write(&self) -> Res<()> {
        if !self.thread {
            self.ix.as_ref().unwrap().maintain(&self.c)?;
        }
        Ok(())
    }
}
impl Drop for TvArm {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}
impl Arm for TvArm {
    fn load(&mut self, bin: &Bin, rows: &[(u32, usize)]) -> Res<()> {
        self.c
            .execute_batch("CREATE TABLE base (id INTEGER PRIMARY KEY, v BLOB NOT NULL)")?;
        for ch in rows.chunks(5000) {
            let t = self.c.unchecked_transaction()?;
            for (id, pi) in ch {
                t.prepare_cached("INSERT INTO base(id, v) VALUES (?1, ?2)")?
                    .execute(params![id, bin.bytes(*pi)])?;
            }
            t.commit()?;
        }
        let mut cfg = Config::defaults();
        cfg.graph.sq8 = true;
        cfg.build_threads = 2;
        let ix = SqliteIndex::create_over(
            &self.c,
            "ix",
            "base",
            "v",
            bin.d,
            if is_l2() { Metric::L2 } else { Metric::Cosine },
            cfg,
        )?;
        while ix.tail_rows(&self.c)? > 0 {
            if !ix.seal(&self.c)? {
                break;
            }
        }
        ix.maintain(&self.c)?;
        self.ix = Some(Arc::new(ix));
        Ok(())
    }
    fn reopen(&mut self) -> Res<()> {
        let mut cfg = Config::defaults();
        cfg.graph.sq8 = true;
        cfg.build_threads = 2;
        self.ix = Some(Arc::new(SqliteIndex::open(&self.c, "ix", cfg)?));
        Ok(())
    }
    fn start_background(&mut self) -> Res<()> {
        self.start_worker()
    }
    fn settings(&self) -> Vec<f64> {
        vec![20.0, 40.0, 80.0, 160.0, 320.0]
    }
    fn set(&mut self, s: f64) {
        self.ef = s as usize;
    }
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>> {
        let h = self.ix.as_ref().unwrap().search(
            &self.c,
            q,
            &SearchParams::new(K, self.ef).compact_ef(self.ef),
            &mut self.sc,
        )?;
        Ok(h.iter().map(|h| h.id as u32).collect())
    }
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("INSERT INTO base(id, v) VALUES (?1, ?2)")?
                .execute(params![id, bytes_of(v)])
                .map(|_| ())?)
        })?;
        self.after_write()
    }
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("UPDATE base SET v = ?2 WHERE id = ?1")?
                .execute(params![id, bytes_of(v)])
                .map(|_| ())?)
        })?;
        self.after_write()
    }
    fn delete(&mut self, id: u32) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("DELETE FROM base WHERE id = ?1")?
                .execute(params![id])
                .map(|_| ())?)
        })?;
        self.after_write()
    }
    fn conn(&self) -> &Connection {
        &self.c
    }
}

// ---- SQLite vec1, IVF over full vectors ----
pub struct Vec1Arm {
    c: Connection,
    nprobe: f64,
    n: usize,
}
impl Arm for Vec1Arm {
    fn load(&mut self, bin: &Bin, rows: &[(u32, usize)]) -> Res<()> {
        self.c
            .query_row("SELECT vec1_config('nthread', 2)", [], |_| Ok(()))?;
        self.c
            .execute_batch("CREATE VIRTUAL TABLE v USING vec1(vector)")?;
        for ch in rows.chunks(5000) {
            let t = self.c.unchecked_transaction()?;
            for (id, pi) in ch {
                t.prepare_cached("INSERT INTO v(rowid, vector) VALUES (?1, ?2)")?
                    .execute(params![id, bin.bytes(*pi)])?;
            }
            t.commit()?;
        }
        if self.n == 0 {
            return Ok(()); // vec1x: the table is never trained, a search is an exact scan that SQLite sorts
        }
        let nb = ((self.n as f64).sqrt().round() as usize).max(2);
        let json = format!(
            "{{nbucket:{nb}, codesize:0, quantizer:\"none\", distance:\"{}\", nthread:2}}",
            if is_l2() { "l2" } else { "cos" }
        );
        let stride = (self.n / (100 * nb)).max(1) as i64;
        let model: Vec<u8> = self.c.query_row(
            "SELECT vec1_train(vector, ?1) FROM v WHERE rowid % ?2 = 0",
            params![json, stride],
            |r| r.get(0),
        )?;
        self.c.execute(
            "INSERT INTO v(cmd, arg) VALUES ('rebuild', ?1)",
            params![model],
        )?;
        Ok(())
    }
    fn reopen(&mut self) -> Res<()> {
        self.c
            .query_row("SELECT vec1_config('nthread', 2)", [], |_| Ok(()))?;
        Ok(())
    }
    fn settings(&self) -> Vec<f64> {
        if self.n == 0 {
            vec![0.0]
        } else {
            vec![2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0]
        }
    }
    fn set(&mut self, s: f64) {
        self.nprobe = s;
    }
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>> {
        if self.n == 0 {
            let mut st = self.c.prepare_cached(if is_l2() {
                "SELECT rowid FROM v ORDER BY vec1_l2_distance(?1, vector) LIMIT 10"
            } else {
                "SELECT rowid FROM v ORDER BY vec1_cos_distance(?1, vector) LIMIT 10"
            })?;
            let r = st.query_map(params![bytes_of(q)], |r| r.get::<_, u32>(0))?;
            return Ok(r.collect::<Result<_, _>>()?);
        }
        let mut st = self.c.prepare_cached("SELECT rowid FROM v(?1, ?2)")?;
        let arg = format!("{{K:{K}, nprobe:{}}}", self.nprobe);
        let r = st.query_map(params![bytes_of(q), arg], |r| r.get::<_, u32>(0))?;
        Ok(r.collect::<Result<Vec<_>, _>>()?)
    }
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("INSERT INTO v(rowid, vector) VALUES (?1, ?2)")?
                .execute(params![id, bytes_of(v)])
                .map(|_| ())?)
        })
    }
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("UPDATE v SET vector = ?2 WHERE rowid = ?1")?
                .execute(params![id, bytes_of(v)])
                .map(|_| ())?)
        })
    }
    fn delete(&mut self, id: u32) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("DELETE FROM v WHERE rowid = ?1")?
                .execute(params![id])
                .map(|_| ())?)
        })
    }
    fn conn(&self) -> &Connection {
        &self.c
    }
}

// ---- plain exact scan over the stored vectors (no index at all) ----
pub struct ScanArm {
    c: Connection,
    dim: usize,
}
impl Arm for ScanArm {
    fn load(&mut self, bin: &Bin, rows: &[(u32, usize)]) -> Res<()> {
        self.dim = bin.d;
        self.c
            .execute_batch("CREATE TABLE base (id INTEGER PRIMARY KEY, v BLOB NOT NULL)")?;
        for ch in rows.chunks(5000) {
            let t = self.c.unchecked_transaction()?;
            for (id, pi) in ch {
                t.prepare_cached("INSERT INTO base(id, v) VALUES (?1, ?2)")?
                    .execute(params![id, bin.bytes(*pi)])?;
            }
            t.commit()?;
        }
        Ok(())
    }
    fn reopen(&mut self) -> Res<()> {
        Ok(())
    }
    fn settings(&self) -> Vec<f64> {
        vec![0.0]
    }
    fn set(&mut self, _s: f64) {}
    /// one pass over `base`: cosine of the query with every row, the 10 best kept
    fn search(&mut self, q: &[f32]) -> Res<Vec<u32>> {
        let qn = q.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-20);
        let mut top: Vec<(f32, u32)> = Vec::with_capacity(K + 1);
        let mut st = self.c.prepare_cached("SELECT id, v FROM base")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let b = r.get_ref(1)?.as_blob()?;
            let (mut dot, mut nn) = ([0f32; 8], [0f32; 8]);
            for (qc, vc) in q.as_chunks::<8>().0.iter().zip(b.as_chunks::<32>().0) {
                for i in 0..8 {
                    let x = f32::from_le_bytes([
                        vc[4 * i],
                        vc[4 * i + 1],
                        vc[4 * i + 2],
                        vc[4 * i + 3],
                    ]);
                    dot[i] += qc[i] * x;
                    nn[i] += x * x;
                }
            }
            let (d, vv) = (dot.iter().sum::<f32>(), nn.iter().sum::<f32>());
            // cosine similarity, or the negated squared L2 distance up to the constant |q|^2
            let s = if is_l2() {
                2.0 * d - vv
            } else {
                d / (qn * vv.sqrt().max(1e-20))
            };
            if top.len() < K || s > top[K - 1].0 {
                top.push((s, r.get::<_, u32>(0)?));
                top.sort_by(|a, b| b.0.total_cmp(&a.0));
                top.truncate(K);
            }
        }
        let _ = self.dim;
        Ok(top.iter().map(|t| t.1).collect())
    }
    fn add(&mut self, id: u32, v: &[f32]) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("INSERT INTO base(id, v) VALUES (?1, ?2)")?
                .execute(params![id, bytes_of(v)])
                .map(|_| ())?)
        })
    }
    fn update(&mut self, id: u32, v: &[f32]) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("UPDATE base SET v = ?2 WHERE id = ?1")?
                .execute(params![id, bytes_of(v)])
                .map(|_| ())?)
        })
    }
    fn delete(&mut self, id: u32) -> Res<()> {
        tx(&self.c, || {
            Ok(self
                .c
                .prepare_cached("DELETE FROM base WHERE id = ?1")?
                .execute(params![id])
                .map(|_| ())?)
        })
    }
    fn conn(&self) -> &Connection {
        &self.c
    }
}
