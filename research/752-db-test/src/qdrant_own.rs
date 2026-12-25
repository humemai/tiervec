//! Qdrant's own form (`qdrant-own`): the segment's folder is the index and stays on disk beside the database. There is no copy to save: a
//! periodic `bk_flush` makes the folder durable, the position in `ix_log` it holds is written next to it, and the log before it is cut. An
//! open loads the folder and replays the log after that position.
//!
//! The folder holds writes that are newer than its position, and after a power cut with `synchronous=NORMAL` it could hold rows the table
//! lost. So a folder that was not closed cleanly is trusted only on the same boot (a killed process loses nothing that the kernel holds);
//! on another boot the index is built again from the table. A clean close is trusted on any boot.
use crate::common::{self, Built, Live, Maint};
use crate::db::{self, Change};
use crate::engine::{Config, Engine, Filter, Opened};
use crate::ffi::Adapter;
use crate::memstat;
use bakeoff_stream::Res;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// below this cosine to the table's vector, the vector in the index is another one (its 8-bit codes give 0.99 and more of the right one)
const SAME_VECTOR: f32 = 0.98;

/// What the index folder holds, written beside it in one step.
#[derive(Clone, Debug)]
struct Position {
    /// the last log entry that is certainly in the folder
    upto: i64,
    /// the folder of the current index: a rebuild makes the next one
    generation: u64,
    boot: String,
    /// flushed by a clean close, with no write to the index since
    clean: bool,
}

fn boot_id() -> Res<String> {
    Ok(fs::read_to_string("/proc/sys/kernel/random/boot_id")?
        .trim()
        .to_string())
}

fn root(cfg: &Config) -> PathBuf {
    cfg.dir.join("index-own")
}

fn folder(cfg: &Config, generation: u64) -> PathBuf {
    root(cfg).join(format!("g{generation}"))
}

fn read_position(cfg: &Config) -> Option<Position> {
    let text = fs::read_to_string(root(cfg).join("position")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    Some(Position {
        upto: v["upto"].as_i64()?,
        generation: v["generation"].as_u64()?,
        boot: v["boot"].as_str()?.to_string(),
        clean: v["clean"].as_bool()?,
    })
}

fn write_position(root: &Path, p: &Position) -> Res<()> {
    let tmp = root.join("position.tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(
        json!({"upto": p.upto, "generation": p.generation, "boot": p.boot, "clean": p.clean})
            .to_string()
            .as_bytes(),
    )?;
    f.sync_all()?;
    fs::rename(&tmp, root.join("position"))?;
    fs::File::open(root)?.sync_all()?;
    Ok(())
}

fn remove_other_folders(cfg: &Config, keep: u64) -> Res<()> {
    for e in fs::read_dir(root(cfg))?.flatten() {
        if e.path().is_dir() && e.path() != folder(cfg, keep) {
            fs::remove_dir_all(e.path())?;
        }
    }
    Ok(())
}

/// A flush on the second thread.
struct Flush {
    upto: i64,
    generation: u64,
    h: Option<JoinHandle<Result<f64, String>>>,
}

pub struct QdrantOwn {
    cfg: Config,
    adapter: Arc<Adapter>,
    w: Connection,
    r: Connection,
    // before `live`: fields drop in order
    maint: Option<Maint>,
    live: Option<Live>,
    /// the folder of `live`
    generation: u64,
    building: Option<JoinHandle<Result<Built, String>>>,
    catching: Option<Built>,
    build_from: i64,
    since_flush: u64,
    flushing: Option<Flush>,
    /// the position on disk says clean: the next write says otherwise first
    clean: bool,
    boot: String,
    upto: i64,
    flushes: Vec<f64>,
    /// the longest write (commit and index) with no flush in flight, and with one
    write_max_s: f64,
    write_in_flush_max_s: f64,
    writes_in_flush: u64,
    source: String,
    /// whether the optimize kill of the tests is set
    armed: bool,
}

impl QdrantOwn {
    pub fn open(cfg: &Config, fresh: bool) -> Res<(QdrantOwn, Opened)> {
        let adapter = Adapter::load(
            cfg.adapter
                .as_deref()
                .ok_or("--adapter is required for --mode qdrant-own")?,
        )?;
        if adapter.in_dir.is_none() {
            return Err("the adapter has no folder form (bk_open_dir)".into());
        }
        // the folders the adapter would otherwise make for itself
        let _ = fs::remove_dir_all(cfg.dir.join("engine"));
        let w = db::open(&db::file(&cfg.dir), cfg.sync, true)?;
        common::log_schema(&w)?;
        let r = db::open(&db::file(&cfg.dir), cfg.sync, false)?;
        fs::create_dir_all(root(cfg))?;
        let mut e = QdrantOwn {
            cfg: cfg.clone(),
            adapter,
            w,
            r,
            maint: None,
            live: None,
            generation: 0,
            building: None,
            catching: None,
            build_from: 0,
            since_flush: 0,
            flushing: None,
            clean: false,
            boot: boot_id()?,
            upto: 0,
            flushes: Vec::new(),
            write_max_s: 0.0,
            write_in_flush_max_s: 0.0,
            writes_in_flush: 0,
            source: String::new(),
            armed: false,
        };
        let position = read_position(cfg);
        if fresh {
            let _ = fs::remove_file(root(cfg).join("position"));
            remove_other_folders(cfg, u64::MAX)?;
            return Ok((e, Opened::default()));
        }
        let why = match &position {
            None => "no position".to_string(),
            Some(p) if p.upto > e.max_seq()? => "the folder is newer than the table".to_string(),
            Some(p) if !p.clean && p.boot != e.boot => "not closed, another boot".to_string(),
            Some(p) => {
                let how = if p.clean {
                    "closed clean"
                } else {
                    "not closed, same boot"
                };
                // from here on the folder is being changed
                e.generation = p.generation;
                e.upto = p.upto;
                e.mark(false)?;
                match e.load_folder(p.upto) {
                    Ok(n) => {
                        e.since_flush = n;
                        e.source = format!("folder+replay ({how})");
                        remove_other_folders(cfg, p.generation)?;
                        let source = e.source.clone();
                        return Ok((
                            e,
                            Opened {
                                source,
                                replayed: n,
                            },
                        ));
                    }
                    Err(x) => format!("no usable folder, {how}: {x}"),
                }
            }
        };
        // the old position must not survive beside a folder that is being built
        let _ = fs::remove_file(root(cfg).join("position"));
        e.generation = position.map_or(0, |p| p.generation + 1);
        let mut b = e.build_now(e.generation)?;
        let n = common::replay_open(&mut b.live, &e.adapter, &e.r, b.upto)?;
        let upto = b.upto;
        e.install(b.live);
        e.start_flush_from(upto)?;
        e.source = format!("rebuild ({why})");
        remove_other_folders(cfg, e.generation)?;
        let source = e.source.clone();
        Ok((
            e,
            Opened {
                source,
                replayed: n,
            },
        ))
    }

    fn load_folder(&mut self, from: i64) -> Res<u64> {
        let dir = folder(&self.cfg, self.generation);
        if !dir.join("shard").is_dir() {
            return Err("the folder is gone".into());
        }
        let n: i64 = self
            .r
            .query_row("SELECT count(*) FROM items", [], |r| r.get(0))?;
        let idx = common::open_folder(&self.adapter, &self.cfg, &dir, n as usize)?;
        let mut live = Live::loaded(idx);
        let replayed = common::replay_open(&mut live, &self.adapter, &self.r, from)?;
        self.install(live);
        Ok(replayed)
    }

    fn build_now(&self, generation: u64) -> Res<Built> {
        build_folder(self.adapter.clone(), self.cfg.clone(), generation)
    }

    fn mark(&mut self, clean: bool) -> Res<()> {
        write_position(
            &root(&self.cfg),
            &Position {
                upto: self.upto,
                generation: self.generation,
                boot: self.boot.clone(),
                clean,
            },
        )?;
        self.clean = clean;
        Ok(())
    }

    fn install(&mut self, live: Live) {
        self.maint = None;
        self.live = Some(live);
        self.armed = false;
        self.start_maint();
    }

    fn start_maint(&mut self) {
        if self.maint.is_none()
            && self.adapter.caps.maintain
            && let Some(l) = &self.live
        {
            self.maint = Some(Maint::start(l.idx.clone()));
        }
    }

    fn max_seq(&self) -> Res<i64> {
        common::max_seq(&self.w)
    }

    /// A flush of the current folder beside the writes. The position moves to the last change applied before it began.
    fn start_flush(&mut self) -> Res<()> {
        let upto = self.max_seq()?;
        self.start_flush_from(upto)
    }

    fn start_flush_from(&mut self, upto: i64) -> Res<()> {
        let idx = self.live.as_ref().ok_or("no index")?.idx.clone();
        self.since_flush = 0;
        let (root, db, generation) = (root(&self.cfg), db::file(&self.cfg.dir), self.generation);
        let position = Position {
            upto,
            generation,
            boot: self.boot.clone(),
            clean: false,
        };
        let h = std::thread::spawn(move || {
            let t = Instant::now();
            let returned = Arc::new(AtomicBool::new(false));
            die_in_flush(&root, &returned);
            idx.flush().map_err(|e| e.to_string())?;
            returned.store(true, SeqCst);
            let secs = t.elapsed().as_secs_f64();
            common::die_at("flushed");
            // every change up to the position was committed before the flush: syncing the write-ahead log makes it survive a power cut
            common::sync_wal(&db).map_err(|e| e.to_string())?;
            write_position(&root, &position).map_err(|e| e.to_string())?;
            common::die_at("positioned");
            Ok(secs)
        });
        self.flushing = Some(Flush {
            upto,
            generation,
            h: Some(h),
        });
        Ok(())
    }

    /// Takes in a finished flush (`wait`: the one in flight): the log before the position is cut.
    fn flush_done(&mut self, wait: bool) -> Res<()> {
        if !self
            .flushing
            .as_ref()
            .is_some_and(|f| wait || f.h.as_ref().is_some_and(JoinHandle::is_finished))
        {
            return Ok(());
        }
        let Some(mut f) = self.flushing.take() else {
            return Ok(());
        };
        let secs =
            f.h.take()
                .ok_or("no flush")?
                .join()
                .map_err(|_| "bk_flush panicked")??;
        self.flushes.push(secs);
        self.upto = f.upto;
        common::trim(&self.w, f.upto)?;
        remove_other_folders(&self.cfg, f.generation)?;
        Ok(())
    }

    fn flushing_now(&self) -> bool {
        self.flushing
            .as_ref()
            .is_some_and(|f| f.h.as_ref().is_some_and(|h| !h.is_finished()))
    }
}

impl Drop for QdrantOwn {
    fn drop(&mut self) {
        if let Some(h) = self.flushing.as_mut().and_then(|f| f.h.take()) {
            match h.join() {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => crate::engine::maint_failed(&format!("bk_flush: {e}")),
                Err(_) => crate::engine::maint_failed("bk_flush panicked"),
            }
        }
    }
}

/// A new index in its own folder, built from the table.
fn build_folder(adapter: Arc<Adapter>, cfg: Config, generation: u64) -> Res<Built> {
    let dir = folder(&cfg, generation);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let a = adapter.clone();
    let c = cfg.clone();
    common::build_in(adapter, cfg, &move |rows| {
        common::open_folder(&a, &c, &dir, rows)
    })
}

/// For the kill tests (`--die-in-save optimizing:MICROS`): SIGKILL so long after an optimize has begun to write a segment, which Qdrant does
/// in `temp_segments` of the shard.
fn die_in_optimize(root: &Path, shard: PathBuf) {
    let Some(us) = common::die_stage()
        .and_then(|s| s.strip_prefix("optimizing:"))
        .and_then(|s| s.parse().ok())
    else {
        return;
    };
    let marker = root.join("killed");
    std::thread::spawn(move || {
        let temp = shard.join("temp_segments");
        while entries(&temp) == 0 {
            std::thread::sleep(Duration::from_micros(200));
        }
        std::thread::sleep(Duration::from_micros(us));
        let _ = fs::write(
            marker,
            if entries(&temp) > 0 {
                "an optimize was writing a segment"
            } else {
                "the optimize had finished its segment"
            },
        );
        common::kill_self();
    });
}

fn entries(dir: &Path) -> usize {
    fs::read_dir(dir).map_or(0, |d| d.count())
}

/// For the kill tests (`--die-in-save flushing:MICROS`): SIGKILL so long after `bk_flush` was called; the marker says whether it had
/// returned.
fn die_in_flush(root: &Path, returned: &Arc<AtomicBool>) {
    let Some(us) = common::die_stage()
        .and_then(|s| s.strip_prefix("flushing:"))
        .and_then(|s| s.parse().ok())
    else {
        return;
    };
    let (marker, returned) = (root.join("killed"), returned.clone());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_micros(us));
        let _ = fs::write(
            marker,
            if returned.load(SeqCst) {
                "bk_flush had returned"
            } else {
                "bk_flush was running"
            },
        );
        common::kill_self();
    });
}

impl Engine for QdrantOwn {
    fn update_in_place(&self) -> &'static str {
        "yes"
    }

    fn search_beside_writer(&mut self, _: &[Change], _: &[f32]) -> Res<&'static str> {
        Ok(
            if self.adapter.caps.raw["search_beside_write"].as_bool() == Some(true) {
                "works"
            } else {
                "waits"
            },
        )
    }

    fn write_rolled_back(&mut self, changes: &[Change]) -> Res<()> {
        // the index is only touched after a commit
        db::rolled_back(&self.w, changes, || Ok(()))
    }

    fn write(&mut self, changes: &[Change]) -> Res<()> {
        if self.clean {
            self.mark(false)?;
            self.start_maint();
        }
        self.flush_done(false)?;
        if !self.armed {
            self.armed = true;
            die_in_optimize(
                &root(&self.cfg),
                folder(&self.cfg, self.generation).join("shard"),
            );
        }
        if let Some(m) = &mut self.maint {
            m.check()?;
        }
        let mut beside = self.flushing_now();
        let t = Instant::now();
        db::transaction(&self.w, changes)?;
        if let Some(live) = &mut self.live {
            common::apply(live, &self.adapter, &self.r, changes)?;
        }
        let took = t.elapsed().as_secs_f64();
        beside |= self.flushing_now();
        if beside {
            self.write_in_flush_max_s = self.write_in_flush_max_s.max(took);
            self.writes_in_flush += 1;
        } else {
            self.write_max_s = self.write_max_s.max(took);
        }
        self.since_flush += changes
            .iter()
            .filter(|c| !matches!(c, Change::Doc { .. }))
            .count() as u64;
        if self.since_flush >= self.cfg.save_every
            && self.flushing.is_none()
            && self.building.is_none()
            && self.catching.is_none()
        {
            self.start_flush()?;
        }
        Ok(())
    }

    fn search(&mut self, q: &[f32], k: usize, effort: f64) -> Res<Vec<u64>> {
        let live = self.live.as_ref().ok_or("no index")?;
        Ok(live.idx.search(q, k, effort)?.0)
    }

    fn search_filtered(
        &mut self,
        q: &[f32],
        k: usize,
        effort: f64,
        owner: u32,
        share: f64,
        how: Filter,
    ) -> Res<Vec<u64>> {
        let live = self.live.as_ref().ok_or("no index")?;
        common::filtered(live, &self.r, q, k, effort, owner, share, how)
    }

    fn filters(&self) -> Vec<Filter> {
        match &self.live {
            Some(l) if l.tags => vec![Filter::Post, Filter::Tag],
            _ => vec![Filter::Post],
        }
    }

    fn start_build(&mut self) -> Res<()> {
        // no flush while a build is in flight: it needs the log from here on
        self.flush_done(true)?;
        self.build_from = self.max_seq()?;
        let (a, cfg) = (self.adapter.clone(), self.cfg.clone());
        let next = if self.live.is_some() {
            self.generation + 1
        } else {
            self.generation
        };
        self.building = Some(std::thread::spawn(move || {
            build_folder(a, cfg, next).map_err(|e| e.to_string())
        }));
        Ok(())
    }

    fn build_step(&mut self) -> Res<bool> {
        if self.building.as_ref().is_some_and(JoinHandle::is_finished) {
            let h = self.building.take().ok_or("no build")?;
            self.catching = Some(h.join().map_err(|_| "the build thread panicked")??);
        }
        let Some(b) = &mut self.catching else {
            return Ok(self.building.is_none());
        };
        if !common::catch_up(b, &self.adapter, &self.r)? {
            return Ok(false);
        }
        let b = self.catching.take().ok_or("no build")?;
        // after a close: said here, while the position still names the old folder, so no write says it beside the flush below
        if self.clean {
            self.mark(false)?;
        }
        if self.live.is_some() {
            self.generation += 1;
        }
        let upto = b.upto;
        self.install(b.live);
        // the position names the old folder until the new one is flushed
        self.start_flush_from(upto)?;
        Ok(true)
    }

    fn pending(&mut self) -> Res<u64> {
        let from = match &self.catching {
            Some(b) => b.upto,
            None if self.building.is_some() => self.build_from,
            None => return Ok(0),
        };
        common::log_after(&self.r, from)
    }

    fn settle(&mut self) -> Res<()> {
        if let Some(m) = &mut self.maint {
            m.check()?;
        }
        while !self.build_step()? {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.flush_done(true)?;
        if let Some(live) = &self.live
            && self.adapter.caps.maintain
        {
            let _g = self.maint.as_ref().map(Maint::hold);
            while live.idx.maintain(20_000)? {}
        }
        Ok(())
    }

    fn close(&mut self) -> Res<Value> {
        self.settle()?;
        let upto = self.max_seq()?;
        // nothing may change the folder after it is marked clean, and a folder whose maintenance failed is not
        if let Some(m) = self.maint.take() {
            m.stop()?;
        }
        let t = Instant::now();
        self.live.as_ref().ok_or("no index")?.idx.flush()?;
        common::sync_wal(&db::file(&self.cfg.dir))?;
        self.upto = upto;
        self.mark(true)?;
        common::trim(&self.w, upto)?;
        self.since_flush = 0;
        let last = t.elapsed().as_secs_f64();
        Ok(json!({"flushes": self.flushes.len(), "close_flush_s": last}))
    }

    fn stats(&mut self) -> Res<Value> {
        let adapter = match &self.live {
            Some(l) => serde_json::from_str(&l.idx.stats()?).unwrap_or(Value::Null),
            None => Value::Null,
        };
        Ok(
            json!({"held_vector_bytes": 0, "adapter": self.adapter.caps.raw, "adapter_stats": adapter, "open_source": self.source,
                  "build_path": self.live.as_ref().map(|l| l.built_by), "log_rows": common::log_after(&self.r, 0)?,
                  "flushes": self.flushes.len(), "flush_max_s": self.flushes.iter().copied().fold(0.0, f64::max),
                  "writer_max_beside_flush_s": self.write_in_flush_max_s, "writes_beside_flush": self.writes_in_flush,
                  "writer_max_no_flush_s": self.write_max_s}),
        )
    }

    fn files_bytes(&self) -> u64 {
        memstat::size_under(&root(&self.cfg)).allocated
    }

    /// The index against the table, id by id: the ids the library lists, the vector it holds for each, and repeated ids in wide results.
    fn check_index(&mut self) -> Res<Value> {
        let _g = self.maint.as_ref().map(Maint::hold);
        let idx = &self.live.as_ref().ok_or("no index")?.idx;
        let listed = idx.ids()?;
        let mut held: HashSet<u64> = listed.iter().copied().collect();
        let repeated_ids = listed.len() - held.len();
        let (mut rows, mut missing, mut stale, mut repeated) = (0u64, 0u64, 0u64, 0u64);
        let mut s = self.r.prepare("SELECT id, v FROM items")?;
        let mut all = s.query([])?;
        while let Some(row) = all.next()? {
            let id = row.get::<_, i64>(0)? as u64;
            let v = db::floats(row.get_ref(1)?.as_blob()?);
            rows += 1;
            if !held.remove(&id) {
                missing += 1;
                continue;
            }
            stale += u64::from(cosine(&idx.vector(id)?, &v) < SAME_VECTOR);
            if rows % 100 == 1 {
                let got = idx.search(&v, 200, 512.0)?.0;
                repeated += (got.len() - got.iter().collect::<HashSet<_>>().len()) as u64;
            }
        }
        let marker = root(&self.cfg).join("killed");
        let killed_in = fs::read_to_string(&marker).ok();
        let _ = fs::remove_file(marker);
        let temp = folder(&self.cfg, self.generation).join("shard/temp_segments");
        Ok(
            json!({"killed_in": killed_in, "temp_segments_left": entries(&temp), "rows": rows, "listed": listed.len(), "ids_missing": missing, "ids_extra": held.len(),
                  "ids_repeated": repeated_ids, "result_ids_repeated": repeated, "vectors_stale": stale}),
        )
    }
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot = |x: &[f32], y: &[f32]| x.iter().zip(y).map(|(x, y)| x * y).sum::<f32>();
    dot(a, b) / (dot(a, a) * dot(b, b)).sqrt().max(1e-20)
}
