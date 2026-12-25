//! `small`: many small indexes in one process (humemai/tiervec#331, #752). Cosine, contiguous slices of the pool (one per index), exact answers by
//! brute force in the driver, the adapters as they are.
//!   small one      one index of `--rows` rows: create empty, adds from empty and after a seed build, bulk build, search at equal recall, save,
//!                  size, cold reopen and first search
//!   small prepare  `--n` indexes of `--rows` rows each, built, saved and closed one at a time, and the exact answers for `small open`
//!   small open     a fresh process: all `--n` indexes open, memory, threads and files, searches and adds going round
//! Each prints one JSON line to `--out`. A step that a library refuses is recorded as `{"error": ...}` and the run goes on.
use crate::Args;
use crate::ffi::{Adapter, Index};
use crate::memstat;
use bakeoff_stream::Res;
use serde_json::{Map, Value, json};
use std::fs;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

const K: usize = 10;
const COSINE: i32 = 1;
/// Query rows: the scored queries and the queries that choose the effort, as two ranges of the query file that do not overlap.
const SCORED_FIRST: usize = 2000;
const SCORED: usize = 2000;
const TUNE_FIRST: usize = 4000;
const TUNE: usize = 1000;
/// Adds between two maintenance calls of one index.
const SETTLE_EVERY: usize = 100;

unsafe extern "C" {
    fn posix_fadvise(fd: i32, offset: i64, len: i64, advice: i32) -> i32;
    fn sync();
}
const POSIX_FADV_DONTNEED: i32 = 4;

struct File32 {
    f: fs::File,
    n: usize,
    d: usize,
}
impl File32 {
    /// A file of `u32 n, u32 d`, then float32 rows. A cut of a larger file keeps its header, so the rows are counted from the size.
    fn open(path: &str) -> Res<File32> {
        let f = fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
        let mut h = [0u8; 8];
        f.read_exact_at(&mut h, 0)?;
        let n = u32::from_le_bytes(h[..4].try_into()?) as usize;
        let d = u32::from_le_bytes(h[4..].try_into()?) as usize;
        let held = (f.metadata()?.len() as usize - 8) / (d * 4);
        Ok(File32 {
            f,
            n: n.min(held),
            d,
        })
    }
    /// Rows `first..first + count`, one after the other.
    fn rows(&self, first: usize, count: usize) -> Res<Vec<f32>> {
        if first + count > self.n {
            return Err(format!("rows {first}..{} of a file of {}", first + count, self.n).into());
        }
        let mut v = vec![0f32; count * self.d];
        // SAFETY: the bytes of an f32 slice, every bit pattern valid
        let b = unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr().cast::<u8>(), v.len() * 4) };
        self.f.read_exact_at(b, 8 + (first * self.d * 4) as u64)?;
        Ok(v)
    }
}

fn normalized(rows: &[f32], d: usize) -> Vec<f32> {
    let mut out = rows.to_vec();
    for r in out.chunks_mut(d) {
        let n = r.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt() as f32;
        r.iter_mut().for_each(|x| *x /= n);
    }
    out
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 16];
    let ((ca, ra), (cb, rb)) = (a.as_chunks::<16>(), b.as_chunks::<16>());
    let tail: f32 = ra.iter().zip(rb).map(|(x, y)| x * y).sum();
    for (x, y) in ca.iter().zip(cb) {
        for i in 0..16 {
            s[i] += x[i] * y[i];
        }
    }
    tail + s.iter().sum::<f32>()
}

/// The exact 10 nearest of `query` among the normalized `rows`, by brute force.
fn exact(rows: &[f32], query: &[f32], d: usize) -> Vec<u64> {
    let mut best: Vec<(f32, u64)> = rows
        .chunks(d)
        .enumerate()
        .map(|(i, r)| (dot(r, query), i as u64))
        .collect();
    let k = K.min(best.len());
    if k < best.len() {
        best.select_nth_unstable_by(k - 1, |a, b| b.0.total_cmp(&a.0));
    }
    best.truncate(k);
    best.into_iter().map(|x| x.1).collect()
}

fn hits(got: &[u64], truth: &[u64]) -> usize {
    got.iter().filter(|g| truth.contains(g)).count()
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// p50, p99, mean and the largest of the times, ms.
fn times(v: &mut [f64]) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    v.sort_by(f64::total_cmp);
    let at = |p: f64| v[((v.len() as f64 * p).ceil() as usize).clamp(1, v.len()) - 1];
    json!({"n": v.len(), "p50_ms": at(0.5), "p99_ms": at(0.99), "max_ms": v[v.len() - 1], "mean_ms": v.iter().sum::<f64>() / v.len() as f64})
}

fn error(e: impl std::fmt::Display) -> Value {
    json!({"error": e.to_string()})
}

struct Cfg {
    adapter: Arc<Adapter>,
    threads: u32,
    params: Value,
    grid: Vec<f64>,
    target: f64,
    work: PathBuf,
}
impl Cfg {
    fn params(&self, capacity: usize) -> String {
        let mut p = self.params.clone();
        p["capacity_hint"] = json!(capacity);
        p.to_string()
    }
    fn open(&self, d: usize, capacity: usize) -> Result<Index, String> {
        self.adapter
            .open(d as u32, COSINE, &self.params(capacity), self.threads)
            .map_err(|e| format!("open: {e}"))
    }
    fn load(&self, path: &Path, d: usize, capacity: usize) -> Result<Index, String> {
        let p = path.to_str().ok_or("path")?;
        self.adapter
            .load_index(p, d as u32, COSINE, &self.params(capacity), self.threads)
            .map_err(|e| format!("load: {e}"))
    }
    /// `bk_maintain` until it has nothing to do (60 s at most), from a second thread where the library allows it, as in `run`: some libraries take
    /// a call of the opening thread as the order to write everything out. Returns the ms it took.
    fn settle(&self, ix: &Index) -> Result<f64, String> {
        if !self.adapter.caps.maintain {
            return Ok(0.0);
        }
        let t = Instant::now();
        let go = || -> Result<(), String> {
            while ix.maintain(10_000).map_err(|e| format!("maintain: {e}"))? {
                if t.elapsed().as_secs() >= 60 {
                    return Err("maintain: still busy after 60 s".into());
                }
            }
            Ok(())
        };
        if self.adapter.caps.maintain_concurrent {
            std::thread::scope(|s| {
                s.spawn(go)
                    .join()
                    .map_err(|_| "maintain panicked".to_string())?
            })?;
        } else {
            go()?;
        }
        Ok(ms(t))
    }
}

/// Queries with their exact answers.
struct Qs {
    q: Vec<Vec<f32>>,
    truth: Vec<Vec<u64>>,
}
impl Qs {
    fn make(file: &File32, rows: &[f32], places: impl Iterator<Item = usize>) -> Res<Qs> {
        let d = file.d;
        let norm = normalized(rows, d);
        let (mut q, mut truth) = (Vec::new(), Vec::new());
        for p in places {
            let v = file.rows(p, 1)?;
            truth.push(exact(&norm, &normalized(&v, d), d));
            q.push(v);
        }
        Ok(Qs { q, truth })
    }
}

fn recall_at(ix: &Index, qs: &Qs, effort: f64) -> Result<f64, String> {
    let mut got = 0;
    for (q, t) in qs.q.iter().zip(&qs.truth) {
        got += hits(
            &ix.search(q, K, effort)
                .map_err(|e| format!("search: {e}"))?
                .0,
            t,
        );
    }
    Ok(got as f64 / qs.truth.iter().map(Vec::len).sum::<usize>() as f64)
}

/// The smallest effort of the grid that reaches the target on the tuning queries (the largest of the grid when none does), then the scored
/// queries timed one by one at that effort, after one untimed pass.
fn search_eval(cfg: &Cfg, ix: &Index, tune: &Qs, scored: &Qs) -> Result<Value, String> {
    let mut chosen = (*cfg.grid.last().ok_or("empty grid")?, false);
    for &e in &cfg.grid {
        if recall_at(ix, tune, e)? >= cfg.target {
            chosen = (e, true);
            break;
        }
    }
    let effort = chosen.0;
    let recall = recall_at(ix, scored, effort)?;
    let mut lat = Vec::with_capacity(scored.q.len());
    for q in &scored.q {
        let t = Instant::now();
        ix.search(q, K, effort)
            .map_err(|e| format!("search: {e}"))?;
        lat.push(ms(t));
    }
    Ok(
        json!({"effort": effort, "target_met": chosen.1, "recall": recall, "scored": scored.q.len(), "search": times(&mut lat)}),
    )
}

fn stats_of(ix: &Index) -> Value {
    ix.stats()
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null)
}

fn threads_now() -> usize {
    fs::read_dir("/proc/self/task").map_or(0, |d| d.count())
}
fn fds_now() -> usize {
    // less the one that reads the folder
    fs::read_dir("/proc/self/fd").map_or(0, |d| d.count().saturating_sub(1))
}

/// Resident kB of the mappings of files under `dir` (less their pages that became anonymous, which RssAnon has), and how many mappings there are.
fn mapped_under(dir: &str) -> (u64, usize) {
    let text = fs::read_to_string("/proc/self/smaps").unwrap_or_default();
    let (mut kib, mut count, mut own) = (0u64, 0usize, false);
    for l in text.lines() {
        let mut f = l.split_whitespace();
        let first = f.next().unwrap_or("");
        if !first.ends_with(':') {
            // a mapping's own line: range, perms, offset, device, inode, then the path
            own = f.nth(4).is_some_and(|p| p.starts_with(dir));
            count += usize::from(own);
        } else if own {
            let v: u64 = f.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            match first {
                "Rss:" => kib += v,
                "Anonymous:" => kib = kib.saturating_sub(v),
                _ => {}
            }
        }
    }
    (kib, count)
}

#[derive(Clone, Copy)]
struct Base {
    total_kib: u64,
    anon_kib: u64,
    shmem_kib: u64,
    threads: usize,
    fds: usize,
}
impl Base {
    /// What the driver holds now, before any index.
    fn now() -> Base {
        memstat::trim_heap();
        let m = memstat::now();
        Base {
            total_kib: m.anon_kib + m.file_kib + m.shmem_kib,
            anon_kib: m.anon_kib,
            shmem_kib: m.shmem_kib,
            threads: threads_now(),
            fds: fds_now(),
        }
    }
    /// What the indexes hold: anonymous memory and resident pages of their own files above the driver's, threads and open files. `trimmed`: after
    /// glibc gave back what it held free (a library with its own allocator is not reached).
    fn over(&self, work: &str, indexes: usize) -> Value {
        let read = || {
            let m = memstat::now();
            let (mapped, mappings) = mapped_under(work);
            (
                m.anon_kib.saturating_sub(self.anon_kib),
                mapped,
                m.shmem_kib.saturating_sub(self.shmem_kib),
                mappings,
            )
        };
        let (anon, mapped, shmem, mappings) = read();
        memstat::trim_heap();
        let t = read();
        let n = indexes.max(1) as f64;
        json!({
            "anon_kib": anon, "mapped_own_kib": mapped, "shmem_kib": shmem, "own_kib": anon + mapped + shmem,
            "own_kib_per_index": (anon + mapped + shmem) as f64 / n, "own_trimmed_kib_per_index": (t.0 + t.1 + t.2) as f64 / n,
            "threads": threads_now(), "threads_over_driver": threads_now() as i64 - self.threads as i64,
            "open_files_over_driver": fds_now() as i64 - self.fds as i64, "own_mappings": mappings,
        })
    }
}

fn files_under(p: &Path, out: &mut Vec<PathBuf>) {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => {
            for e in fs::read_dir(p).into_iter().flatten().flatten() {
                files_under(&e.path(), out);
            }
        }
        Ok(_) => out.push(p.to_path_buf()),
        Err(_) => {}
    }
}
/// Writes everything out and asks the kernel to drop the cached pages of the files under `p`, so that the next open reads them from the disk.
fn drop_cache(p: &Path) {
    let mut files = Vec::new();
    files_under(p, &mut files);
    // SAFETY: no arguments
    unsafe { sync() };
    for f in files {
        if let Ok(f) = fs::File::open(f) {
            // SAFETY: an open descriptor; offset 0 and length 0 is the whole file
            unsafe { posix_fadvise(f.as_raw_fd(), 0, 0, POSIX_FADV_DONTNEED) };
        }
    }
}
fn read_bytes() -> u64 {
    fs::read_to_string("/proc/self/io")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("read_bytes:")?.trim().parse().ok())
        })
        .unwrap_or(0)
}

/// Adds rows `from..to` of `rows` one by one, with maintenance every SETTLE_EVERY adds and at the end, outside the add's time.
fn add_each(
    cfg: &Cfg,
    ix: &Index,
    rows: &[f32],
    d: usize,
    from: usize,
    to: usize,
) -> Result<Value, String> {
    let mut lat = Vec::with_capacity(to - from);
    let mut maintain_ms = 0.0;
    let all = Instant::now();
    for i in from..to {
        let v = &rows[i * d..(i + 1) * d];
        let t = Instant::now();
        ix.add(i as u64, v)
            .map_err(|e| format!("add of row {i}: {e}"))?;
        lat.push(ms(t));
        if (i + 1 - from).is_multiple_of(SETTLE_EVERY) {
            maintain_ms += cfg.settle(ix)?;
        }
    }
    maintain_ms += cfg.settle(ix)?;
    Ok(json!({"add": times(&mut lat), "maintain_ms": maintain_ms, "total_ms": ms(all)}))
}

/// `from_empty` (seed 0) or a build of the first `seed` rows, then the other rows one at a time, then search.
#[allow(clippy::too_many_arguments)]
fn grown(
    cfg: &Cfg,
    rows: &[f32],
    d: usize,
    n: usize,
    seed: usize,
    tune: &Qs,
    scored: &Qs,
) -> Result<Value, String> {
    let ix = cfg.open(d, n)?;
    let ids: Vec<u64> = (0..seed as u64).collect();
    let mut seed_ms = 0.0;
    if seed > 0 {
        let t = Instant::now();
        ix.build(&ids, &rows[..seed * d])
            .map_err(|e| format!("build of {seed} rows: {e}"))?;
        seed_ms = ms(t);
        cfg.settle(&ix)?;
    }
    let mut r = add_each(cfg, &ix, rows, d, seed, n)?;
    r["seed_rows"] = json!(seed);
    r["seed_build_ms"] = json!(seed_ms);
    r["search"] = search_eval(cfg, &ix, tune, scored).unwrap_or_else(error);
    r["stats"] = stats_of(&ix);
    Ok(r)
}

fn one(cfg: &Cfg, a: &Args, pool: &File32, queries: &File32) -> Res<Value> {
    let n: usize = a.num("rows", None);
    let reopens: usize = a.num("reopens", Some(20));
    let d = pool.d;
    let rows = pool.rows(a.num("first-row", Some(0)), n)?;
    let scored_n: usize = a.num("scored", Some(1000));
    let tune_n: usize = a.num("tune", Some(200));
    let tune = Qs::make(queries, &rows, TUNE_FIRST..TUNE_FIRST + tune_n.min(TUNE))?;
    let scored = Qs::make(
        queries,
        &rows,
        SCORED_FIRST..SCORED_FIRST + scored_n.min(SCORED),
    )?;
    let mut out = Map::new();

    let mut lat = Vec::new();
    let mut failed = None;
    for _ in 0..50 {
        let t = Instant::now();
        match cfg.open(d, n) {
            Ok(ix) => {
                lat.push(ms(t));
                drop(ix);
            }
            Err(e) => {
                failed = Some(e);
                break;
            }
        }
    }
    out.insert(
        "create_empty".into(),
        failed.map_or_else(|| times(&mut lat), error),
    );
    out.insert(
        "from_empty".into(),
        grown(cfg, &rows, d, n, 0, &tune, &scored).unwrap_or_else(error),
    );
    out.insert(
        "seeded".into(),
        grown(cfg, &rows, d, n, n / 10, &tune, &scored).unwrap_or_else(error),
    );

    let path = cfg.work.join("one");
    let built = || -> Result<Value, String> {
        let ix = cfg.open(d, n)?;
        let ids: Vec<u64> = (0..n as u64).collect();
        let t = Instant::now();
        ix.build(&ids, &rows).map_err(|e| format!("build: {e}"))?;
        let build_ms = ms(t);
        let settle_ms = cfg.settle(&ix)?;
        let search = search_eval(cfg, &ix, &tune, &scored).unwrap_or_else(error);
        let stats = stats_of(&ix);
        let mut r =
            json!({"build_ms": build_ms, "settle_ms": settle_ms, "search": search, "stats": stats});
        if cfg.adapter.caps.persist {
            let t = Instant::now();
            match ix.save(path.to_str().ok_or("path")?) {
                Ok(()) => {
                    r["save_ms"] = json!(ms(t));
                    let s = memstat::size_under(&path);
                    r["disk_bytes"] = json!(s.allocated);
                    r["disk_apparent_bytes"] = json!(s.apparent);
                }
                Err(e) => r["save"] = error(e),
            }
        }
        Ok(r)
    };
    let built = built().unwrap_or_else(error);
    // reopening needs a saved index; after a refused search its first searches run at the largest effort of the grid
    let saved = built.get("save_ms").is_some();
    let effort = built["search"]["effort"]
        .as_f64()
        .or(cfg.grid.last().copied());
    out.insert("built".into(), built);

    let reopen = || -> Result<Value, String> {
        let effort = effort.filter(|_| saved).ok_or("no saved index")?;
        let (mut load, mut first) = (Vec::new(), Vec::new());
        let mut read = 0;
        for i in 0..reopens {
            drop_cache(&path);
            let r0 = read_bytes();
            let t = Instant::now();
            let ix = cfg.load(&path, d, n)?;
            load.push(ms(t));
            let q = &scored.q[i % scored.q.len()];
            let t = Instant::now();
            ix.search(q, K, effort)
                .map_err(|e| format!("search: {e}"))?;
            first.push(ms(t));
            read += read_bytes() - r0;
        }
        let ix = cfg.load(&path, d, n)?;
        let recall = recall_at(&ix, &scored, effort)?;
        Ok(
            json!({"open": times(&mut load), "first_search": times(&mut first), "disk_read_bytes_per_open": read / reopens.max(1) as u64, "recall_after_open": recall}),
        )
    };
    out.insert("reopen".into(), reopen().unwrap_or_else(error));
    Ok(Value::Object(out))
}

/// The scored queries of one index of the many, `per` of them, and the rows of the query file they are.
fn scored_places(i: usize, per: usize) -> impl Iterator<Item = usize> {
    (0..per).map(move |j| SCORED_FIRST + (i * per + j) % SCORED)
}

struct Many {
    n: usize,
    rows: usize,
    adds: usize,
    per: usize,
    tuned: usize,
    first: usize,
}
impl Many {
    fn from(a: &Args) -> Many {
        let n: usize = a.num("n", None);
        Many {
            n,
            rows: a.num("rows", None),
            adds: a.num("adds", None),
            per: (2000 / n).max(2),
            tuned: n.min(50),
            first: a.num("first-row", Some(0)),
        }
    }
    /// The first pool row of index `i`: its rows, then the rows it gets later, one contiguous slice.
    fn start(&self, i: usize) -> usize {
        self.first + i * (self.rows + self.adds)
    }
}

fn prepare(cfg: &Cfg, a: &Args, pool: &File32, queries: &File32) -> Res<Value> {
    let m = Many::from(a);
    let d = pool.d;
    let dir = cfg.work.join("idx");
    fs::create_dir_all(&dir)?;
    let (mut build, mut save) = (Vec::new(), Vec::new());
    let (mut scored, mut tune) = (Vec::new(), Vec::new());
    let ids: Vec<u64> = (0..m.rows as u64).collect();
    let mut made = 0;
    let mut failed = Value::Null;
    let all = Instant::now();
    for i in 0..m.n {
        // declared before the index: a borrowing adapter keeps pointers into it until the close
        let rows = pool.rows(m.start(i), m.rows)?;
        let one = || -> Result<(f64, f64), String> {
            let ix = cfg.open(d, m.rows + m.adds)?;
            let t = Instant::now();
            ix.build(&ids, &rows).map_err(|e| format!("build: {e}"))?;
            cfg.settle(&ix)?;
            let b = ms(t);
            let t = Instant::now();
            ix.save(dir.join(i.to_string()).to_str().ok_or("path")?)
                .map_err(|e| format!("save: {e}"))?;
            Ok((b, ms(t)))
        };
        match one() {
            Ok((b, s)) => {
                build.push(b);
                save.push(s);
                made += 1;
            }
            Err(e) => {
                failed = json!(format!("index {i}: {e}"));
                break;
            }
        }
        scored.push(Qs::make(queries, &rows, scored_places(i, m.per))?.truth);
        if i < m.tuned {
            tune.push(
                Qs::make(
                    queries,
                    &rows,
                    (0..4).map(|j| TUNE_FIRST + (i * 4 + j) % TUNE),
                )?
                .truth,
            );
        }
    }
    fs::write(
        cfg.work.join("truth.json"),
        json!({"made": made, "scored": scored, "tune": tune}).to_string(),
    )?;
    let size = memstat::size_under(&dir);
    Ok(json!({
        "made": made, "failed": failed, "total_s": all.elapsed().as_secs_f64(), "build": times(&mut build), "save": times(&mut save),
        "disk_bytes_per_index": size.allocated as f64 / made.max(1) as f64, "disk_apparent_bytes_per_index": size.apparent as f64 / made.max(1) as f64,
    }))
}

fn open_many(cfg: &Cfg, a: &Args, pool: &File32, queries: &File32) -> Res<Value> {
    let m = Many::from(a);
    let d = pool.d;
    let max_kib = a.num::<f64>("max-mem-gb", Some(1e6)) * 1e6 / 1.024;
    let dir = cfg.work.join("idx");
    let truth: Value = serde_json::from_slice(&fs::read(cfg.work.join("truth.json"))?)?;
    let made = truth["made"].as_u64().ok_or("truth.json: no count")? as usize;
    let lists = |v: &Value| -> Res<Vec<Vec<Vec<u64>>>> { Ok(serde_json::from_value(v.clone())?) };
    let (scored, tune) = (lists(&truth["scored"])?, lists(&truth["tune"])?);
    // everything the driver needs is in its memory before the first reading: queries, answers, and the rows of the adds (which a borrowing
    // adapter keeps pointers to)
    let mut sq = Vec::new();
    let mut tq = Vec::new();
    let mut extra = Vec::new();
    for i in 0..made {
        sq.push(
            scored_places(i, m.per)
                .map(|p| queries.rows(p, 1))
                .collect::<Res<Vec<_>>>()?,
        );
        if i < m.tuned {
            tq.push(
                (0..4)
                    .map(|j| queries.rows(TUNE_FIRST + (i * 4 + j) % TUNE, 1))
                    .collect::<Res<Vec<_>>>()?,
            );
        }
        extra.push(pool.rows(m.start(i) + m.rows, m.adds)?);
    }
    drop(truth);
    drop_cache(&dir);
    let mut open_ms = Vec::with_capacity(made);
    let mut ix: Vec<Index> = Vec::with_capacity(made);
    let mut lat: Vec<f64> = Vec::with_capacity((made * m.per).max(made * m.adds));
    let work = cfg.work.to_str().ok_or("path")?.to_string();
    let base = Base::now();
    let mut out = Map::new();
    let mut stopped = Value::Null;
    let all = Instant::now();
    for i in 0..made {
        let t = Instant::now();
        match cfg.load(&dir.join(i.to_string()), d, m.rows + m.adds) {
            Ok(h) => ix.push(h),
            Err(e) => {
                stopped = json!(format!("index {i}: {e}"));
                break;
            }
        }
        open_ms.push(ms(t));
        // resident pages of mapped files count against a claim as much as anonymous memory does
        let now = memstat::now();
        if (now.anon_kib + now.file_kib + now.shmem_kib).saturating_sub(base.total_kib) as f64
            > max_kib
        {
            stopped = json!(format!("over --max-mem-gb after {} indexes", ix.len()));
            break;
        }
    }
    let n = ix.len();
    out.insert("opened".into(), json!(n));
    out.insert("stopped".into(), stopped);
    out.insert("open_all_s".into(), json!(all.elapsed().as_secs_f64()));
    out.insert("open".into(), times(&mut open_ms));
    out.insert("after_open".into(), base.over(&work, n));
    if n == 0 {
        return Ok(Value::Object(out));
    }

    // one effort for all indexes, chosen on the tuning queries of the first ones
    let mut searches = || -> Result<f64, String> {
        let mut chosen = (*cfg.grid.last().ok_or("empty grid")?, false);
        for &e in &cfg.grid {
            let (mut got, mut of) = (0, 0);
            for (i, h) in ix.iter().enumerate().take(m.tuned) {
                for (q, t) in tq[i].iter().zip(&tune[i]) {
                    got += hits(&h.search(q, K, e).map_err(|x| format!("search: {x}"))?.0, t);
                    of += t.len();
                }
            }
            if got as f64 >= cfg.target * of as f64 {
                chosen = (e, true);
                break;
            }
        }
        let effort = chosen.0;
        out.insert("effort".into(), json!(effort));
        out.insert("target_met".into(), json!(chosen.1));

        // two passes going round over the indexes, one query of each at a time. The first figure is the first scored search of each index
        // that the tuning did not search (of all of them when it searched every one); the second pass is the steady figure
        let skip = if m.tuned < n { m.tuned } else { 0 };
        let (mut got, mut of) = (0, 0);
        for pass in 0..2 {
            lat.clear();
            for j in 0..m.per {
                for (i, h) in ix.iter().enumerate() {
                    let t = Instant::now();
                    let r = h
                        .search(&sq[i][j], K, effort)
                        .map_err(|x| format!("search: {x}"))?;
                    let took = ms(t);
                    if pass == 1 {
                        lat.push(took);
                        got += hits(&r.0, &scored[i][j]);
                        of += scored[i][j].len();
                    } else if j == 0 && i >= skip {
                        lat.push(took);
                    }
                }
            }
            out.insert(
                ["search_first_pass", "search"][pass].into(),
                times(&mut lat),
            );
        }
        out.insert("recall".into(), json!(got as f64 / of.max(1) as f64));
        out.insert("scored".into(), json!(of / K));
        Ok(effort)
    };
    // the adds are still measured after a refused search, at the largest effort of the grid
    let effort = match searches() {
        Ok(e) => e,
        Err(e) => {
            out.insert("searching".into(), error(e));
            *cfg.grid.last().ok_or("empty grid")?
        }
    };
    out.insert("after_search".into(), base.over(&work, n));

    let adds = || -> Result<Value, String> {
        let mut lat = Vec::with_capacity(n * m.adds);
        let all = Instant::now();
        for j in 0..m.adds {
            for (i, h) in ix.iter().enumerate() {
                let v = &extra[i][j * d..(j + 1) * d];
                let t = Instant::now();
                h.add((m.rows + j) as u64, v)
                    .map_err(|e| format!("add to index {i}: {e}"))?;
                lat.push(ms(t));
            }
        }
        let adding_s = all.elapsed().as_secs_f64();
        let t = Instant::now();
        for h in &ix {
            cfg.settle(h)?;
        }
        let maintain_ms = ms(t);
        // an added row must be found by its own vector
        let (mut found, mut asked) = (0, 0);
        for (i, h) in ix.iter().enumerate().take(200) {
            for j in [0, m.adds - 1] {
                let r = h
                    .search(&extra[i][j * d..(j + 1) * d], K, effort)
                    .map_err(|e| format!("search: {e}"))?;
                found += usize::from(r.0.contains(&((m.rows + j) as u64)));
                asked += 1;
            }
        }
        Ok(
            json!({"add": times(&mut lat), "adding_s": adding_s, "maintain_ms": maintain_ms, "added_found": found, "added_asked": asked}),
        )
    };
    if m.adds > 0 {
        let r = adds().unwrap_or_else(error);
        out.insert("adds".into(), r);
        out.insert("after_adds".into(), base.over(&work, n));
    }
    out.insert("stats_of_first".into(), stats_of(&ix[0]));
    let t = Instant::now();
    drop(ix);
    out.insert("close_all_s".into(), json!(t.elapsed().as_secs_f64()));
    Ok(Value::Object(out))
}

pub fn small_cmd(what: &str, a: &Args) -> Res<()> {
    if let Some(c) = a.get("cpus") {
        memstat::pin_cpus(&c)?;
    }
    let work = PathBuf::from(a.req("work"));
    fs::create_dir_all(work.join("tmp"))?;
    // SAFETY: no other thread of the driver runs yet, and the adapter has not been opened
    unsafe { std::env::set_var("TMPDIR", work.join("tmp")) };
    let adapter = Adapter::load(&a.req("adapter"))?;
    let params: Value = serde_json::from_str(&a.get("params").unwrap_or_else(|| "{}".into()))?;
    if !params.is_object() {
        return Err("--params is a JSON object".into());
    }
    let grid = a
        .req("effort-grid")
        .split(',')
        .map(str::parse)
        .collect::<Result<Vec<f64>, _>>()?;
    let cfg = Cfg {
        adapter,
        threads: a.num("threads", Some(2)),
        params,
        grid,
        target: a.num("target", Some(0.97)),
        work: fs::canonicalize(&work)?,
    };
    let pool = File32::open(&a.req("pool"))?;
    let queries = File32::open(&a.req("queries"))?;
    if queries.d != pool.d || queries.n < TUNE_FIRST + TUNE {
        return Err("the query file has another dimension or too few rows".into());
    }
    let result = match what {
        "one" => one(&cfg, a, &pool, &queries)?,
        "prepare" => prepare(&cfg, a, &pool, &queries)?,
        "open" => open_many(&cfg, a, &pool, &queries)?,
        _ => return Err("small one|prepare|open".into()),
    };
    let line = json!({
        "label": a.req("label"), "phase": what, "library": cfg.adapter.caps.name, "version": cfg.adapter.caps.raw["version"],
        "commit": cfg.adapter.caps.raw["commit"], "params": cfg.params, "rows": a.num::<usize>("rows", None), "n": a.num::<usize>("n", Some(1)),
        "adds": a.num::<usize>("adds", Some(0)), "dim": pool.d, "threads": cfg.threads, "target": cfg.target, "result": result,
    });
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(a.req("out"))?;
    writeln!(f, "{line}")?;
    Ok(())
}
