//! `run`: one run of one adapter on the update stream of #723. Load, pick the search effort (the same rule for every adapter), replay the
//! seeded stream (200 operations per second, latency from the scheduled start), score ten checkpoints against the exact answers, and write
//! one JSON line in the shape of the #723 result line, with the memory split and the adapter's own stats added.
use crate::Args;
use crate::callstats::{self, Calls};
use crate::ffi::{Adapter, Index};
use crate::maint::Maint;
use crate::memstat::{self, DiskIo, Now, Sampler, ThreadClock};
use crate::truth::{self, Ranges};
use bakeoff_stream::Res;
use bakeoff_stream::aging::{Aging, AgingSpec, slope};
use bakeoff_stream::data::{Bin, K, Op, Workload, exact_streamed, read_queries};
use bakeoff_stream::pace::Pacer;
use bakeoff_stream::proc::{cpu_s, status};
use bakeoff_stream::score::{
    Lat, NEAR_BEST, RECALL_LIMIT, choose_effort, meets_limits, pct, recall,
};
use memmap2::Mmap;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub const PIN: &str = env!("CARGO_PKG_VERSION");

/// The shape of the result line. Not the truth file's version (`truth::VERSION`): a new figure in the line leaves the exact answers as they are.
const RESULT_VERSION: u64 = 3;

/// The pool file (a big-ann style file: u32 n, u32 d, then n*d f32) mapped once. The driver reads the stream's vectors from it, and an adapter
/// that says "borrows_vectors" may keep the pointers it is given.
pub struct Pool {
    pub map: Mmap,
    pub d: usize,
    /// rows from `base` on
    pub rows: usize,
    /// the row of the file that `row(0)` is (`--first-row`)
    base: usize,
}
impl Pool {
    pub fn open(p: &str) -> Res<Pool> {
        let f = fs::File::open(p)?;
        // SAFETY: the file is not modified while the program runs (a read-only data file)
        let map = unsafe { Mmap::map(&f)? };
        if map.len() < 8 {
            return Err(format!("{p}: shorter than its header").into());
        }
        let d = u32::from_le_bytes(map[4..8].try_into()?) as usize;
        if d == 0 || d > 65_536 {
            return Err(format!("{p}: implausible dimension {d}").into());
        }
        let rows = (map.len() - 8) / (d * 4);
        Ok(Pool {
            map,
            d,
            rows,
            base: 0,
        })
    }
    /// The file from row `first` on.
    pub fn open_from(p: &str, first: usize) -> Res<Pool> {
        let mut pool = Pool::open(p)?;
        if first > pool.rows {
            return Err(format!(
                "--first-row {first}: the pool file holds {} rows",
                pool.rows
            )
            .into());
        }
        pool.base = first;
        pool.rows -= first;
        Ok(pool)
    }
    pub fn row(&self, i: usize) -> &[f32] {
        assert!(i < self.rows, "pool row {i} of {}", self.rows);
        let off = 8 + (self.base + i) * self.d * 4;
        let b = &self.map[off..off + self.d * 4];
        assert_eq!(b.as_ptr() as usize % 4, 0);
        // SAFETY: in bounds, 4-byte aligned (page base + 8 + multiple of 4), f32 has no invalid bit patterns
        unsafe { std::slice::from_raw_parts(b.as_ptr() as *const f32, self.d) }
    }
    pub fn rows_from(&self, i: usize, n: usize) -> &[f32] {
        assert!(i + n <= self.rows);
        let off = 8 + (self.base + i) * self.d * 4;
        let b = &self.map[off..off + n * self.d * 4];
        // SAFETY: as in `row`
        unsafe { std::slice::from_raw_parts(b.as_ptr() as *const f32, n * self.d) }
    }
}

pub fn metric_code(m: &str) -> Result<(i32, &'static str), String> {
    match m {
        "cos" => Ok((1, "cosine")),
        "l2" => Ok((0, "l2")),
        _ => Err("--metric is cos or l2".into()),
    }
}

pub(crate) fn recall_on(
    idx: &Index,
    qs: &[Vec<f32>],
    truth: &[Vec<u32>],
    effort: f64,
    passes: usize,
) -> Res<(f64, Vec<u64>)> {
    let mut lat = Vec::new();
    let mut got = Vec::new();
    for pass in 0..passes {
        got.clear();
        for q in qs {
            let t = Instant::now();
            let (ids, _) = idx.search(q, K, effort)?;
            if pass > 0 || passes == 1 {
                lat.push(t.elapsed().as_micros() as u64);
            }
            got.push(scored_ids(&ids));
        }
    }
    Ok((recall(&got, truth), lat))
}

/// The ids of a result as the scorer reads them: an id that does not fit the stream's `u32` ids, and every repeat of an id, earns no recall.
pub(crate) fn scored_ids(ids: &[u64]) -> Vec<u32> {
    let mut seen = std::collections::HashSet::new();
    ids.iter()
        .filter_map(|id| u32::try_from(*id).ok())
        .filter(|id| seen.insert(*id))
        .collect()
}

/// Rows of a result that break the rules of the header: an id that is not live (or does not fit), and a repeated id.
fn violations(ids: &[u64], live: &std::collections::HashMap<u32, usize>) -> u64 {
    let ok = scored_ids(ids);
    let bad_live = ok.iter().filter(|id| !live.contains_key(id)).count();
    (ids.len() - ok.len() + bad_live) as u64
}

/// The block that `bk_build_from` reads: rows `first .. first + count` of the pool, read into the driver's block, which holds `cap` rows.
struct Load {
    pool: *mut Rows,
    n: usize,
    cap: usize,
    /// what the driver's own reads took inside the build: wall and CPU seconds, and bytes
    read: std::cell::Cell<(f64, f64, u64)>,
}
unsafe extern "C" fn load_rows(ctx: *mut std::ffi::c_void, first: u64, count: u64) -> *const f32 {
    // SAFETY: `ctx` is the `Load` of the call that runs, and only its thread calls this (bakeoff.h)
    let (load, first, count) = unsafe { (&*(ctx as *const Load), first as usize, count as usize) };
    if count > load.cap || first.saturating_add(count) > load.n {
        return std::ptr::null();
    }
    // SAFETY: the pool lives across the build and nothing else reads it then
    let cpu = memstat::ThreadClock::of_this_thread();
    let (t, c0) = (Instant::now(), cpu.s());
    let pool = unsafe { &mut *load.pool };
    let got = pool.fill(first, count);
    let (s, c, b) = load.read.get();
    let bytes = (count * pool.d * 4) as u64;
    load.read
        .set((s + t.elapsed().as_secs_f64(), c + cpu.s() - c0, b + bytes));
    got.unwrap_or(std::ptr::null())
}

/// The pool rows as `run` holds them: not mapped, so that no page of the pool is ever in the process's figures or leaves them. A block of
/// anonymous memory holds the rows that a pointer must stay valid for (the initial rows of the build, or every row of the stream for an
/// adapter that borrows vectors); the others are read with `pread` when they are needed.
struct Rows {
    file: fs::File,
    d: usize,
    first: usize,
    block: Option<memmap2::MmapMut>,
}
impl Rows {
    /// Reads rows `0..held` from row `first` of the pool file into the block.
    fn open(path: &str, first: usize, d: usize, held: usize) -> Res<Rows> {
        let file = fs::File::open(path)?;
        let mut block = memmap2::MmapMut::map_anon((held * d * 4).max(1))?;
        std::os::unix::fs::FileExt::read_exact_at(
            &file,
            &mut block[..held * d * 4],
            8 + (first * d * 4) as u64,
        )?;
        Ok(Rows {
            file,
            d,
            first,
            block: Some(block),
        })
    }
    /// Rows `first .. first + count` read into the front of the block, which must have room for them.
    fn fill(&mut self, first: usize, count: usize) -> Res<*const f32> {
        let len = count * self.d * 4;
        let block = self.block.as_mut().ok_or("the block is gone")?;
        let into = block
            .get_mut(..len)
            .ok_or("more rows than the block holds")?;
        std::os::unix::fs::FileExt::read_exact_at(
            &self.file,
            into,
            8 + ((self.first + first) * self.d * 4) as u64,
        )?;
        Ok(block.as_ptr().cast())
    }
    /// The rows of the block (none after `release`).
    fn block(&self) -> &[f32] {
        // an empty byte slice is not aligned for f32, so a released block is an empty f32 slice
        let Some(b) = self.block.as_deref() else {
            return &[];
        };
        // SAFETY: a page-aligned mapping, and every bit pattern is an f32; the file is little-endian, as the machine
        unsafe { std::slice::from_raw_parts(b.as_ptr().cast(), b.len() / 4) }
    }
    fn block_kib(&self) -> u64 {
        self.block
            .as_ref()
            .map_or(0, |b| (b.len() as u64).div_ceil(4096) * 4)
    }
    /// Gives the block back to the system.
    fn release(&mut self) {
        self.block = None;
    }
    /// Row `i`: the one in the block, at an address that stays, or one read into `buf`.
    fn get<'a>(&'a self, i: usize, buf: &'a mut Vec<f32>) -> &'a [f32] {
        if let Some(r) = self.block().get(i * self.d..(i + 1) * self.d) {
            return r;
        }
        buf.resize(self.d, 0.0);
        // SAFETY: the bytes of an f32 slice, every bit pattern valid
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), self.d * 4) };
        std::os::unix::fs::FileExt::read_exact_at(
            &self.file,
            bytes,
            8 + ((self.first + i) * self.d * 4) as u64,
        )
        .expect("read a pool row");
        buf
    }
}

/// The thread that runs `bk_maintain` beside the stream. It is stopped and joined on every way out of `run_cmd` (also on an error or an abort),
/// so that it never outlives the pool mapping that a borrowing adapter reads vectors from.
pub(crate) struct MaintThread {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}
impl MaintThread {
    pub(crate) fn start(stop: Arc<AtomicBool>, f: impl FnOnce() + Send + 'static) -> MaintThread {
        MaintThread {
            stop,
            handle: Some(std::thread::spawn(f)),
        }
    }
    pub(crate) fn stop_and_join(mut self) {
        self.shut();
    }
    fn shut(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
impl Drop for MaintThread {
    fn drop(&mut self) {
        self.shut();
    }
}

/// Queries whose search time a checkpoint reports; all scored queries are searched once for recall.
const LATENCY_QUERIES: usize = 100;

/// A checkpoint's recall over all scored queries, and the search times of the first `LATENCY_QUERIES` of them (the second and third of
/// three passes).
pub(crate) fn score(
    idx: &Index,
    qs: &[Vec<f32>],
    truth: &[Vec<u32>],
    effort: f64,
) -> Res<(f64, Vec<u64>)> {
    let m = qs.len().min(LATENCY_QUERIES);
    let (first, lat) = recall_on(idx, &qs[..m], &truth[..m], effort, 3)?;
    let r = if m == qs.len() {
        first
    } else {
        recall_on(idx, qs, truth, effort, 1)?.0
    };
    Ok((r, lat))
}

/// A vector of `n` entries that is resident before it is used, so that filling it does not count as memory of the adapter.
fn resident<T: Clone>(n: usize, any: T) -> Vec<T> {
    let mut v = vec![any; n];
    v.clear();
    v
}

/// The stream of the run: one of the frozen mixes, or the aging workload (`--mix aging`).
enum Stream {
    Std(Workload),
    Age(Box<Aging>),
}
impl Stream {
    fn next_op(&mut self) -> Op {
        match self {
            Stream::Std(w) => w.next_op(),
            Stream::Age(w) => w.next_op(),
        }
    }
    fn map(&self) -> &HashMap<u32, usize> {
        match self {
            Stream::Std(w) => &w.map,
            Stream::Age(w) => &w.map,
        }
    }
    fn len(&self) -> usize {
        match self {
            Stream::Std(w) => w.len(),
            Stream::Age(w) => w.len(),
        }
    }
    fn initial(&self) -> Vec<(u32, usize)> {
        match self {
            Stream::Std(w) => w.initial(),
            Stream::Age(w) => w.initial(),
        }
    }
}

/// The aging verdict: the aged index against a fresh one over the same live rows. Both are searched at the same effort with the same scored
/// queries, alternately (aged, fresh, aged, fresh) so that nothing else separates them; mean search time is from the idle passes.
fn fresh_control(
    adapter: &Arc<Adapter>,
    params: &str,
    (dim, metric, threads): (u32, i32, u32),
    pool: &Rows,
    live: &HashMap<u32, usize>,
    (qs, truth, effort): (&[Vec<f32>], &[Vec<u32>], f64),
    // the aged index, and the file for the live rows (`--live-rows-dir`)
    (aged, file): (&Index, Option<&Path>),
) -> Res<Value> {
    let mut rows: Vec<(u32, usize)> = live.iter().map(|(a, b)| (*a, *b)).collect();
    rows.sort();
    let ids: Vec<u64> = rows.iter().map(|r| r.0 as u64).collect();
    // an adapter that borrows vectors may keep pointers: these must outlive the fresh index, and they do (dropped after it)
    // with `--live-rows-dir` they are one mapped file that runs of the same stream share, instead of a copy in each driver's memory; its
    // pages are read in before the build, so that the build does not wait for the disk
    let (mut copy, mut mapped) = (Vec::<f32>::new(), None::<Mmap>);
    match file {
        None => {
            let mut buf = Vec::new();
            copy.reserve_exact(rows.len() * pool.d);
            for r in &rows {
                copy.extend_from_slice(pool.get(r.1, &mut buf));
            }
        }
        // the stream is measured by now: a failure of the file (a full disk) is recorded and the result line is still written
        Some(f) => match live_rows_file(f, pool, &rows) {
            Ok(m) => mapped = Some(m),
            Err(e) => {
                eprintln!("fresh control not made: {e}");
                return Ok(json!({ "error": e.to_string() }));
            }
        },
    }
    let flat: &[f32] = match &mapped {
        // SAFETY: the file is written in full before it is named, and nothing changes it; it is a whole number of f32 (little endian)
        Some(m) => unsafe { std::slice::from_raw_parts(m.as_ptr() as *const f32, m.len() / 4) },
        None => &copy,
    };
    let fresh = adapter.open(dim, metric, params, threads)?;
    let t0 = Instant::now();
    fresh.build(&ids, flat)?;
    let build_s = t0.elapsed().as_secs_f64();
    if adapter.caps.maintain {
        while fresh.maintain(20_000)? {}
    }
    let (mut ra, mut rf, mut ta, mut tf) = (vec![], vec![], vec![], vec![]);
    for _ in 0..2 {
        let (r, l) = recall_on(aged, qs, truth, effort, 3)?;
        ra.push(r);
        ta.extend(l);
        let (r, l) = recall_on(&fresh, qs, truth, effort, 3)?;
        rf.push(r);
        tf.extend(l);
    }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    let mu = |v: &[u64]| v.iter().sum::<u64>() as f64 / v.len().max(1) as f64;
    let (aged_recall, fresh_recall) = (mean(&ra), mean(&rf));
    let (aged_us, fresh_us) = (mu(&ta), mu(&tf));
    let anon = memstat::now().anon_kib;
    let out = json!({
        "aged_recall": aged_recall, "fresh_recall": fresh_recall, "aged_minus_fresh": aged_recall - fresh_recall,
        "aged_mean_search_us": aged_us, "fresh_mean_search_us": fresh_us, "aged_over_fresh_search_time": aged_us / fresh_us.max(1e-9),
        "fresh_build_s": build_s, "rows": ids.len(), "effort": effort,
        "note": "one fresh index over the live rows at the end of the stream; outside every limit; its memory is not in peak_stream; aged and fresh are searched alternately, two rounds",
        "process_anon_kib_with_both_open": anon,
    });
    let mut out = out;
    if mapped.is_some() {
        out["live_rows"] =
            json!("a mapped file: the rows are not in process_anon_kib_with_both_open");
    }
    // the adapter may have kept pointers into the rows: the index goes first
    drop(fresh);
    drop(mapped);
    drop(copy);
    Ok(out)
}

/// The vectors of `rows` in their order, as one file of raw f32, mapped and read in. A run that finds the file whole uses it.
fn live_rows_file(path: &Path, pool: &Rows, rows: &[(u32, usize)]) -> Res<Mmap> {
    let bytes = (rows.len() * pool.d * 4) as u64;
    // FNV-1a over the ids, their pool rows, and the vectors of 64 of them: a file of other rows gets another name
    let mut h = 0xcbf29ce484222325u64;
    let mut mix = |x: u64| h = (h ^ x).wrapping_mul(0x100000001b3);
    for r in rows {
        mix(r.0 as u64);
        mix(r.1 as u64);
    }
    let mut buf = Vec::new();
    for r in rows.iter().step_by(rows.len().div_ceil(64).max(1)) {
        pool.get(r.1, &mut buf)
            .iter()
            .for_each(|x| mix(x.to_bits() as u64));
    }
    let path = &path.with_extension(format!("{h:016x}.f32"));
    if fs::metadata(path).map_or(true, |m| m.len() != bytes) {
        let nanos = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
        let tmp = path.with_extension(format!("tmp{}-{nanos}", std::process::id()));
        let written = (|| -> std::io::Result<()> {
            let mut out = std::io::BufWriter::with_capacity(1 << 22, fs::File::create_new(&tmp)?);
            let mut buf = Vec::new();
            for r in rows {
                for x in pool.get(r.1, &mut buf) {
                    out.write_all(&x.to_le_bytes())?;
                }
            }
            out.flush()?;
            out.get_ref().sync_all()?;
            fs::rename(&tmp, path)
        })();
        if let Err(e) = written {
            let _ = fs::remove_file(&tmp);
            return Err(format!("{}: {e}", path.display()).into());
        }
    }
    // SAFETY: the file is not modified while the program runs
    let map = unsafe { Mmap::map(&fs::File::open(path)?)? };
    let _ = map.advise(memmap2::Advice::PopulateRead);
    Ok(map)
}

pub(crate) fn as_json(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.to_string()))
}

/// The disk writes of one window, or null when the kernel does not say.
fn io_json(a: Option<DiskIo>) -> Value {
    a.map_or(
        Value::Null,
        |x| json!({"write_bytes": x.write_bytes, "cancelled_write_bytes": x.cancelled_write_bytes}),
    )
}
fn io_since(start: Option<DiskIo>) -> Option<DiskIo> {
    Some(DiskIo::read()?.since(start?))
}

/// The optional stat of an adapter that can tell how much of what `bk_save` writes is full-precision vectors (include/bakeoff.h).
fn saved_full_vector_bytes(stats: &Value) -> Value {
    stats["saved_full_vector_bytes"]
        .as_u64()
        .map_or(Value::Null, |b| json!(b))
}

/// `--effort-grid 10,20,40`: ascending efforts above 0, in place of the adapter's grid, so that a round can give every library the same one.
fn parse_grid(s: &str) -> Result<Vec<f64>, String> {
    let g: Vec<f64> = s
        .split(',')
        .map(|x| x.trim().parse::<f64>())
        .collect::<Result<_, _>>()
        .map_err(|_| format!("--effort-grid {s}: not a list of numbers"))?;
    if g.iter().any(|x| !x.is_finite() || *x <= 0.0) || !g.is_sorted_by(|a, b| a < b) {
        return Err(format!("--effort-grid {s}: ascending numbers above 0"));
    }
    Ok(g)
}

/// Whether the chosen effort is the highest of the grid: a library that stops there may have missed the target only because the grid ends.
fn at_grid_top(effort: f64, grid: &[f64]) -> bool {
    grid.last().is_some_and(|top| effort >= *top)
}

/// The bisection between two grid values stops when they are this close, as a share of the upper one (or 1 apart).
pub const EFFORT_STEP: f64 = 0.02;

/// The search effort, one rule for every adapter. The grid is tried in ascending order up to the first value whose recall@10 on the tuning
/// queries reaches `target`; when none does, the least recall that `choose_effort` accepts takes the target's place. Then the integers between
/// that value and the grid value before it are bisected, down to a step of `EFFORT_STEP`, and the least effort that was tried and reaches it
/// is taken. `measure(effort, bisecting)` returns the recall. Returns the effort, its recall, and whether the target is met.
pub(crate) fn search_effort(
    grid: &[f64],
    target: f64,
    mut measure: impl FnMut(f64, bool) -> Res<f64>,
) -> Res<(f64, f64, bool)> {
    let mut recalls = Vec::new();
    for &e in grid {
        let r = measure(e, false)?;
        recalls.push((e, r));
        if r >= target {
            break; // grid values are ascending
        }
    }
    let (at, met) = choose_effort(&recalls, target).ok_or("empty effort grid")?;
    let best = recalls.iter().map(|x| x.1).fold(f64::MIN, f64::max);
    let need = if met {
        target
    } else if best >= RECALL_LIMIT {
        (best - NEAR_BEST).max(RECALL_LIMIT) - 1e-9
    } else {
        best - NEAR_BEST - 1e-9
    };
    let i = recalls.iter().position(|x| x.0 == at).unwrap_or(0);
    let (mut hi, mut hi_recall) = recalls[i];
    if i > 0 {
        let mut lo = recalls[i - 1].0;
        if lo.fract() == 0.0 && hi.fract() == 0.0 {
            while hi - lo > (hi * EFFORT_STEP).floor().max(1.0) {
                let mid = ((lo + hi) / 2.0).floor();
                let r = measure(mid, true)?;
                if r >= need {
                    (hi, hi_recall) = (mid, r);
                } else {
                    lo = mid;
                }
            }
        }
    }
    Ok((hi, hi_recall, met))
}

/// `search_effort` on the index, or `fixed`. Returns the effort, whether the target is met, and the sweep for the result line (in the order
/// tried).
pub(crate) fn tune_effort(
    idx: &Index,
    tune: &[Vec<f32>],
    tune_truth: &[Vec<u32>],
    fixed_effort: Option<f64>,
    target: f64,
    grid: &[f64],
) -> Res<(f64, bool, Vec<Value>)> {
    let mut sweep = Vec::new();
    let mut measure = |e: f64, bisect: bool| -> Res<f64> {
        let (r, mut lat) = recall_on(idx, tune, tune_truth, e, 2)?;
        sweep.push(json!({"setting": e, "tune_recall": r, "p50_us": pct(&mut lat, 0.5), "p99_us": pct(&mut lat, 0.99), "bisect": bisect}));
        Ok(r)
    };
    let (effort, target_met) = match fixed_effort {
        Some(e) => {
            for &g in grid {
                measure(g, false)?;
            }
            (e, measure(e, false)? >= target)
        }
        None => {
            let (e, _, met) = search_effort(grid, target, measure)?;
            (e, met)
        }
    };
    Ok((effort, target_met, sweep))
}

/// What the process holds above what the driver held before the adapter was opened, now: anonymous memory, mapped pages of its own files, and
/// shared memory.
fn library_now(base: Now) -> Value {
    let m = memstat::now();
    let anon = m.anon_kib.saturating_sub(base.anon_kib);
    let file = m.file_kib.saturating_sub(base.file_kib);
    let shmem = m.shmem_kib.saturating_sub(base.shmem_kib);
    json!({"anon_kib": anon, "file_kib": file, "shmem_kib": shmem, "total_kib": anon + file + shmem})
}

/// Search time at equal recall on the index as it is now: the effort that `search_effort` finds for `target` on the tuning queries against
/// `truth` (their exact answers over the rows that are live now), then back-to-back times at the effort the run used and at the two tried
/// efforts on either side of the target, one right after the other. The time at the target itself is interpolated linearly in recall.
fn equal_recall(
    idx: &Index,
    tune: &[Vec<f32>],
    truth: &[Vec<u32>],
    used: f64,
    target: f64,
    grid: &[f64],
) -> Res<Value> {
    let mut tried = Vec::<(f64, f64)>::new();
    let (effort, recall_at, met) = search_effort(grid, target, |e, _| {
        let r = recall_on(idx, tune, truth, e, 1)?.0;
        tried.push((e, r));
        Ok(r)
    })?;
    let below = tried
        .iter()
        .filter(|x| x.0 < effort && x.1 < target)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|x| x.0);
    let at = |e: f64| -> Res<(f64, u64, Value)> {
        let (r, mut lat) = score(idx, tune, truth, e)?;
        let p50 = pct(&mut lat, 0.5);
        Ok((r, p50, json!({"effort": e, "recall": r, "p50_us": p50})))
    };
    let used = at(used)?.2;
    let lo = below.map(&at).transpose()?;
    let hi = at(effort)?;
    let p50_at_target = match &lo {
        _ if !met => None,
        Some(lo) if hi.0 > lo.0 => {
            let w = ((target - lo.0) / (hi.0 - lo.0)).clamp(0.0, 1.0);
            Some(lo.1 as f64 + w * (hi.1 as f64 - lo.1 as f64))
        }
        // no tried effort is below the target (the grid's first value reaches it): the time at that value
        _ => Some(hi.1 as f64),
    };
    Ok(json!({
        "target": target, "target_met": met, "effort": effort, "recall": recall_at,
        "used": used, "lo": lo.map(|x| x.2), "hi": hi.2, "p50_us_at_target": p50_at_target,
    }))
}

pub fn run_cmd(a: &Args) -> Res<()> {
    let adapter = Adapter::load(&a.req("adapter"))?;
    let caps = &adapter.caps;
    let mix = a.req("mix");
    let stream = truth::Stream::from_args(a, &mix)?;
    let (n, ops, seed) = (stream.n, stream.ops, stream.seed);
    let rep: usize = a.num("rep", Some(1));
    // the effort is chosen at a small margin above the limit of 0.95 that is judged: the choice is made once, after the load, on other queries
    // than the scored ones, and the data changes afterwards. Without it a library sits on the limit and passes or fails by chance.
    let target: f64 = a.num("target", Some(0.97));
    let aging = mix == "aging";
    // the stream of #723 runs at 200 operations per second, the aging stream at 300 (see README)
    let rate: f64 = a.num("rate", Some(if aging { 300.0 } else { 200.0 }));
    let max_lag_s: f64 = a.num("max-lag-s", Some(30.0));
    let threads: u32 = a.num("threads", Some(3));
    let ranges = Ranges::from_args(a)?;
    // a row is probed again this many writes after its write (0: not)
    let late_after: u64 = a.num("late-probe-writes", Some(5000));
    let max_drain = Duration::from_secs_f64(a.num("max-drain-s", Some(1800.0)));
    // how long a checkpoint waits for the maintenance call that is running to end
    let max_quiet = Duration::from_secs_f64(a.num("max-quiet-wait-s", Some(60.0)));
    let (metric, metric_name) = metric_code(&a.get("metric").unwrap_or_else(|| "cos".into()))?;
    if !caps.metrics.iter().any(|m| m == metric_name) {
        return Err(format!(
            "{} does not support the metric {metric_name} (capabilities: {:?})",
            caps.name, caps.metrics
        )
        .into());
    }
    let params = a.get("params").unwrap_or_else(|| "{}".into());
    let mut pj: Value =
        serde_json::from_str(&params).map_err(|e| format!("--params is not JSON: {e}"))?;
    if !pj.is_object() {
        return Err("--params is a JSON object".into());
    }
    // the rows the index holds at most (bakeoff.h), from the stream itself, so that no library sizes itself for rows that never come
    let peak_live = stream.peak_live();
    let capacity_hint = truth::capacity_hint(peak_live);
    pj["capacity_hint"] = json!(capacity_hint);
    let label = a.get("label").unwrap_or_else(|| caps.name.clone());
    let (fixed_effort, auto_effort): (Option<f64>, bool) = match a.get("effort").as_deref() {
        None | Some("tune") => (None, false),
        Some("auto") => (Some(0.0), true), // the adapter's own default
        Some(v) => (
            Some(
                v.parse()
                    .map_err(|_| "--effort is tune, auto, or a number")?,
            ),
            false,
        ),
    };
    if auto_effort && !caps.effort_auto {
        return Err(format!("{} has no default effort (effort_auto is false)", caps.name).into());
    }
    let grid = match a.get("effort-grid") {
        Some(s) => parse_grid(&s)?,
        None => caps.effort_grid.clone(),
    };
    let cpus_req = a.get("cpus");
    if let Some(c) = &cpus_req {
        memstat::pin_cpus(c)?;
    }

    let shape = stream.shape();
    let truth_path = a.req("truth");
    let head = truth::header(
        &stream,
        &shape,
        &ranges,
        &a.req("pool"),
        &a.req("queries"),
        metric_name,
    )?;
    let truth = truth::read(&truth_path, &head)?;
    let bin = Bin::open_from(&a.req("pool"), ranges.first_row)?;
    let dim = bin.d;
    let (qs, mut w, ck_ops): (_, Stream, Vec<(usize, &str)>) = {
        let qs = read_queries(&a.req("queries"), 5000)?;
        match stream.aging() {
            Some(spec) => (
                qs,
                Stream::Age(Box::new(Aging::new(spec, stream.upd_base(spec)))),
                spec.checkpoints(),
            ),
            None => {
                let step = (ops / 10).max(1);
                (
                    qs,
                    Stream::Std(Workload::new(seed, n, 5000, &mix)),
                    (1..=10).map(|c| (c * step, "tenth")).collect(),
                )
            }
        }
    };
    let (scored, tune) = ranges.queries(&qs);
    let asked = ranges.stream_queries();
    let init = w.initial();
    if !init
        .iter()
        .enumerate()
        .all(|(i, (id, pi))| *id as usize == i + 1 && *pi == i)
    {
        return Err("the initial rows are not ids 1..n over the pool rows 0..n".into());
    }
    let ids0: Vec<u64> = init.iter().map(|(id, _)| *id as u64).collect();

    // the tuning queries are separate from the scored ones; the effort is chosen on them, the same way for every adapter, and they are
    // never scored
    // `gen` leaves them beside the truth file; without that file they are computed here
    let tune_file = truth::read_tune(
        &truth::tune_path(&truth_path),
        &truth::tune_key(&a.req("pool"), &a.req("queries"), &ranges, n, metric_name)?,
    )?;
    let tune_truth_from_file = tune_file.is_some();
    // `--exact-threads N`: on N threads. Either way the rows stay in the file, not in the driver's memory
    let exact_threads = a.num("exact-threads", Some(0usize));
    let answers = |live: &HashMap<u32, usize>| match exact_threads {
        0 => truth::exact_blocks(&bin, &tune, live, metric == 0),
        t => exact_streamed(&bin, &tune, live, metric == 0, t),
    };
    let tune_truth = tune_file.unwrap_or_else(|| answers(w.map()));

    let work = Path::new(&a.req("work")).to_path_buf();
    fs::create_dir_all(&work)?;
    if let Some(d) = a.get("live-rows-dir") {
        fs::create_dir_all(&d).map_err(|e| format!("{d}: {e}"))?;
    }
    // the latency record is made resident now, so that the driver's memory does not grow by it during the stream
    let mut cls: [Lat; 4] = Default::default(); // search, add, update, delete
    for (l, m) in cls
        .iter_mut()
        .zip([shape.searches, shape.adds, shape.updates, shape.deletes])
    {
        l.us = resident(m, 1);
        l.sch = resident(m, 1);
        l.at = resident(m, 1);
        l.wait = resident(m, 1);
    }
    let mut calls: [Calls; 4] = [shape.searches, shape.adds, shape.updates, shape.deletes]
        .map(|m| Calls::with_room(resident(m, 1)));
    // the block of pool rows, constant and the driver's: every row of the stream for an adapter that keeps pointers, else the initial rows,
    // given back after the load
    // `--load-block ROWS`: the build reads the initial rows that many at a time (bk_build_from), so that the block is that large and no larger
    let load_block: usize = a.num("load-block", Some(0));
    let by_block = load_block > 0 && load_block < n;
    if by_block && caps.borrows_vectors {
        return Err(format!(
            "--load-block: {} borrows the vectors, so all of them stay",
            caps.name
        )
        .into());
    }
    if by_block && adapter.build_from.is_none() {
        return Err(format!("--load-block: {} has no bk_build_from", caps.name).into());
    }
    let held = if caps.borrows_vectors {
        shape.rows
    } else if by_block {
        load_block
    } else {
        n
    };
    let mut pool = Rows::open(&a.req("pool"), ranges.first_row, dim, held)?;
    let block_kib = pool.block_kib();
    // the adapter's files are made under TMPDIR: a folder of this run's own, so that they can be measured
    let live = work.join(format!("{label}-{mix}-{n}-r{rep}.live"));
    let _ = fs::remove_dir_all(&live);
    fs::create_dir_all(&live)?;
    // SAFETY: no other thread of the driver runs yet, and the adapter has not been opened
    unsafe { std::env::set_var("TMPDIR", &live) };
    // what the driver's own setup freed goes back first, so that the adapter does not fill it unseen
    memstat::trim_heap();
    // the driver's own peak up to here: what the job holds at least before any library
    let driver_peak = status("VmHWM:");
    // the phases' peaks are the kernel's mark since a reset: without the reset they would be the process's lifetime peak
    fs::write("/proc/self/clear_refs", "5")
        .map_err(|e| format!("cannot reset VmHWM (/proc/self/clear_refs): {e}"))?;
    let base = memstat::now();
    // the baseline after the load: the block is gone (a borrowing adapter's stays)
    let base_after_load = if caps.borrows_vectors {
        base
    } else {
        Now {
            anon_kib: base.anon_kib.saturating_sub(block_kib),
            total_kib: base.total_kib.saturating_sub(block_kib),
            ..base
        }
    };
    let majflt0 = memstat::major_faults();
    // started after the trim and the base reading, so that no peak holds what the driver had already freed
    let sampler = Sampler::start(Some(live.clone()));
    let cpus_allowed = fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines().find_map(|l| {
                l.strip_prefix("Cpus_allowed_list:")
                    .map(|v| v.trim().to_string())
            })
        })
        .unwrap_or_default();
    let load1 = fs::read_to_string("/proc/loadavg").unwrap_or_default();

    // ---- open and build
    // disk writes are read around each phase. The driver itself writes no file inside a window: what it prints is printed after the
    // reading, and the saved index that it removes is removed between two readings (its cancelled bytes are counted apart).
    let io0 = DiskIo::read();
    let t_open = Instant::now();
    let idx = Arc::new(adapter.open(dim as u32, metric, &pj.to_string(), threads)?);
    let (load_cpu0, load_sampler0) = (cpu_s(), sampler.cpu_s());
    let open_s = t_open.elapsed().as_secs_f64();
    let t0 = Instant::now();
    let mut load_read = (0.0, 0.0, 0u64);
    if by_block {
        let load = Load {
            pool: &mut pool,
            n,
            cap: load_block,
            read: Default::default(),
        };
        // SAFETY: `load_rows` returns rows of the block, which stays until its next call, and `load` and the pool live across the call
        unsafe {
            idx.build_from(
                &ids0,
                load_rows,
                (&raw const load).cast_mut().cast(),
                load_block as u64,
            )?;
        }
        load_read = load.read.get();
    } else {
        idx.build(&ids0, &pool.block()[..n * dim])?;
    }
    let load_wall_s = t0.elapsed().as_secs_f64();
    let stats_load = as_json(&idx.stats()?);
    // an adapter with threads of its own may still be at the build: its writes are the load's, and the sweep and the first checkpoint are
    // timed without it
    let (wait0_s, wait0_ended) = Maint::wait_idle(&idx, max_quiet);
    // the driver's reads of the pool inside a build by blocks are no library's work
    let load_cpu_s =
        (cpu_s() - load_cpu0 - (sampler.cpu_s() - load_sampler0) - load_read.1).max(0.0);
    // read after the wait: what those threads hold at the end of the build is the load's peak too
    let borrows = caps.borrows_vectors;
    let peak_load = sampler.close(0, || {
        if !borrows {
            pool.release();
        }
    });
    let io_load = io_since(io0);
    // load_s ends when every row is searchable: an adapter's flush of its own to disk inside bk_build (`build_flush_ms`) is apart
    let load_flush_s = stats_load["build_flush_ms"].as_f64().map(|ms| ms / 1e3);
    let load_s = (load_wall_s - load_flush_s.unwrap_or(0.0) - load_read.0).max(0.0);
    let io1 = DiskIo::read();
    let mut size_after_load = memstat::Size::default();
    let mut full_after_load = Value::Null;
    let (mut io_save, mut io_removed) = (None, Some(DiskIo::default()));
    let mut io2 = io1;
    if a.get("no-save").is_none() && caps.persist {
        let p = work.join(format!("{label}-{mix}-{n}-r{rep}.load.idx"));
        let _ = fs::remove_dir_all(&p);
        let _ = fs::remove_file(&p);
        let t = Instant::now();
        idx.save(p.to_str().unwrap())?;
        let save_s = t.elapsed().as_secs_f64();
        size_after_load = memstat::size_under(&p);
        full_after_load = saved_full_vector_bytes(&as_json(&idx.stats()?));
        io_save = io_since(io1);
        let r = DiskIo::read();
        let _ = fs::remove_dir_all(&p);
        let _ = fs::remove_file(&p);
        io_removed = io_since(r);
        io2 = DiskIo::read();
        eprintln!(
            "saved after the load: {} bytes in {save_s:.1}s",
            size_after_load.allocated
        );
    }

    let peak_save = sampler.close(1, || {});
    // ---- the effort: the least of the grid whose recall@10 on the tuning queries reaches the target (never scored)
    let (effort, target_met, sweep) =
        tune_effort(&idx, &tune, &tune_truth, fixed_effort, target, &grid)?;
    // the first checkpoint, scored (not used for the choice)
    let (r0, mut lat0) = score(&idx, &scored, &truth[0], effort)?;
    let mut ckpt0 = json!({"ckpt": 0, "op": 0, "live": w.len(), "recall": r0, "idle_p50_us": pct(&mut lat0, 0.5), "idle_p99_us": pct(&mut lat0, 0.99),
        "quiet_wait_s": wait0_s, "quiet_wait_ended": wait0_ended, "library": library_now(base_after_load)});
    if aging {
        let m = memstat::now();
        ckpt0["label"] = json!("load");
        ckpt0["renewals"] = json!(0.0);
        ckpt0["mem"] = json!({"rss_anon_kib": m.anon_kib, "rss_file_kib": m.file_kib});
        ckpt0["adapter_stats"] = as_json(&idx.stats()?);
    }

    let io_tune = io_since(io2);
    let peak_tune = sampler.close(2, || {});
    let io_save_and_tune = match io2 {
        // no save: the window began at the end of the load and holds the tuning alone
        _ if io_save.is_none() => io_tune,
        _ => io_save.zip(io_tune).map(|(a, b)| a.plus(b)),
    };

    // ---- the stream
    let io3 = DiskIo::read();
    let (mut viol, mut notfound, mut notfound_at_top_found, mut checked, mut written) =
        (0u64, 0u64, 0u64, 0u64, 0usize);
    // the second probe of a probed row, `late_after` writes later: (the write count it is due at, id, pool row)
    let mut late = VecDeque::<(u64, u32, usize)>::new();
    let (mut writes, mut late_checked, mut late_notfound, mut late_at_top, mut late_gone) =
        (0u64, 0u64, 0u64, 0u64, 0u64);
    let top = grid.last().copied().unwrap_or(effort);
    let mut maint = Maint::start(idx.clone());
    let driver_clock = ThreadClock::of_this_thread();
    // CPU of the driver's own work in the untimed blocks, taken out of the stream's CPU
    let (mut untimed_cpu, mut blocks_by_thread, mut blocks_split) = (0f64, 0u64, 0u64);
    // the driver's own reads and notes around each call: CPU of the calling thread, taken out too
    let (mut read_cpu, caller) = (0f64, callstats::Thread::this());
    let mut own = Vec::<f32>::with_capacity(dim);
    let mut fetched = Vec::<f32>::with_capacity(dim);
    let mut ck: Vec<Value> = vec![ckpt0];
    let (mut next_ck, mut dels, mut burst_us, mut burst_s) =
        (0usize, 0usize, Vec::<u64>::new(), 0f64);
    let burst_len = AgingSpec {
        reuse_after: 0,
        n,
        ops,
        settle_ops: 1,
        seed,
    }
    .burst_len();
    let (mut burst_t0, mut skipped) = (None::<Instant>, 0usize);
    // the driver's own threads in the process's CPU: the sampler, and the maintenance thread's polls that find nothing to do
    let (sampler0, maint0, work0) = (
        sampler.cpu_s(),
        maint.thread_cpu_s(),
        maint.work_thread_cpu_s(),
    );
    let (mut sampler_in_blocks, mut polls_in_blocks) = (0f64, 0f64);
    // time the stream's clock stood still at checkpoints for a running maintenance call to end
    let mut ck_wait_s = 0f64;
    let cpu0 = cpu_s();
    let mut pace = Pacer::start(rate);
    let (mut aborted, mut done) = (0usize, 0usize);
    let mut rss_max = status("VmRSS:");
    for i in 1..=ops {
        let op = w.next_op();
        // the burst of the aging stream is not paced: its deletes run back to back and the schedule goes on from the time it took
        let in_burst = aging
            && AgingSpec {
                reuse_after: 0,
                n,
                ops,
                settle_ops: 1,
                seed,
            }
            .in_burst(i);
        if in_burst {
            burst_t0.get_or_insert_with(Instant::now);
            skipped += 1;
        } else {
            pace.wait_for(i - skipped);
        }
        // the vector the call is given is read before the timer starts: a page of the pool file that is not in memory is the driver's wait,
        // not the library's
        let r0 = driver_clock.s();
        let (read_from, m0) = (Instant::now(), caller.mark());
        let (class, source) = match op {
            Op::Search(qi) => (0, Some(qs[asked[qi % asked.len()]].as_slice())),
            Op::Add(_, pi) => (1, Some(pool.get(pi, &mut fetched))),
            Op::Update(_, pi) => (2, Some(pool.get(pi, &mut fetched))),
            Op::Delete(_) => (3, None),
        };
        // a query is in the driver's memory, so it is always copied
        let keeps = caps.borrows_vectors && class != 0;
        let v: &[f32] = source.map_or(&[], |s| callstats::ready(s, keeps, &mut own));
        let m1 = caller.mark();
        if source.is_some() {
            calls[class].read(read_from, m0, m1);
        }
        read_cpu += driver_clock.s() - r0;
        let t = Instant::now();
        let (c, probe): (usize, Option<(u32, usize)>) = match op {
            Op::Search(_) => {
                let (ids, _) = idx.search(v, K, effort)?;
                viol += violations(&ids, w.map());
                (0, None)
            }
            Op::Add(id, pi) => {
                idx.add(id as u64, v)?;
                (1, Some((id, pi)))
            }
            Op::Update(id, pi) => {
                if caps.native_update {
                    idx.update(id as u64, v)?;
                } else {
                    idx.remove(id as u64)?;
                    idx.add(id as u64, v)?;
                }
                (2, Some((id, pi)))
            }
            Op::Delete(id) => {
                idx.remove(id as u64)?;
                dels += 1;
                (3, None)
            }
        };
        if c != 0 && !maint.inline_after_write() {
            return Err(
                format!("bk_maintain failed: {}", maint.error().unwrap_or_default()).into(),
            );
        }
        let us = t.elapsed().as_micros() as u64;
        let sch = pace.latency_us(us);
        let r1 = driver_clock.s();
        let m2 = caller.mark();
        if !in_burst {
            calls[c].call(us, m1, m2);
        }
        read_cpu += driver_clock.s() - r1;
        if in_burst {
            // not in the latency record, so not in the slowest-operation limit: reported by itself
            burst_us.push(us);
            done = i;
            if skipped == burst_len {
                // the schedule goes on from the time the burst took
                let took = burst_t0.take().map_or(Duration::ZERO, |t| t.elapsed());
                burst_s = took.as_secs_f64();
                pace.untimed(took);
            }
        } else {
            cls[c].push(us, sch, i, 0, 0);
            done = i;
            if rate > 0.0 && sch as f64 > max_lag_s * 1e6 {
                aborted = i;
                break;
            }
        }
        if c == 1 || c == 2 {
            written += 1;
        }
        if c != 0 {
            writes += 1;
        }
        let u0 = Instant::now();
        let probe = probe.filter(|_| i % 20 == 0);
        let late_due = late.front().is_some_and(|x| x.0 <= writes);
        let checkpoint = ck_ops
            .get(next_ck)
            .filter(|c| c.0 == i)
            .map(|c| (next_ck + 1, c.1));
        if probe.is_some() || late_due || checkpoint.is_some() || i % 500 == 0 {
            // no maintenance call starts while a checkpoint is scored: the time it takes is not part of the stream
            maint.hold(checkpoint.is_some());
            // and the call that is running ends first. Waited for before the CPU reading: its work is the stream's, not the driver's
            // the driver's wakeups while it waits are its own CPU, not the library's
            let w0 = driver_clock.s();
            let waited = checkpoint.map(|_| maint.wait_quiet(max_quiet));
            untimed_cpu += (driver_clock.s() - w0).max(0.0);
            ck_wait_s += waited.map_or(0.0, |x| x.0);
            // the process's CPU is the driver's only when no maintenance call runs and the library has no threads of its own at work. A library
            // that searches on threads of its own keeps them in the figure beside a running call: the process less the maintenance thread
            let quiet = !caps.background_work && maint.quiet();
            let split = !quiet && !caps.background_work && caps.search_threads_own;
            let block_cpu = |maint: &Maint| {
                if quiet {
                    cpu_s()
                } else if split {
                    cpu_s() - maint.thread_cpu_s()
                } else {
                    driver_clock.s()
                }
            };
            let c0 = block_cpu(&maint);
            let (s0, m0) = (sampler.cpu_s(), maint.thread_cpu_s());
            // untimed: a row must be found right after its write, and again later (the vector queried is its own)
            let found = |id: u32, pi: usize| -> Res<(bool, bool)> {
                let has = |e: f64| -> Res<bool> {
                    let mut buf = Vec::new();
                    Ok(idx
                        .search(pool.get(pi, &mut buf), K, e)?
                        .0
                        .contains(&(id as u64)))
                };
                // a lost row, or one that the graph cannot reach at this effort? Search once more at the highest effort of the grid.
                Ok(if has(effort)? {
                    (true, false)
                } else {
                    (false, has(top)?)
                })
            };
            if let Some((id, pi)) = probe {
                checked += 1;
                let (ok, at_top) = found(id, pi)?;
                notfound += !ok as u64;
                notfound_at_top_found += at_top as u64;
                if late_after > 0 {
                    late.push_back((writes + late_after, id, pi));
                }
            }
            while late.front().is_some_and(|x| x.0 <= writes) {
                let (_, id, pi) = late.pop_front().expect("a front");
                if w.map().get(&id) != Some(&pi) {
                    late_gone += 1; // deleted or updated since
                    continue;
                }
                late_checked += 1;
                let (ok, at_top) = found(id, pi)?;
                late_notfound += !ok as u64;
                late_at_top += at_top as u64;
            }
            if i % 500 == 0 {
                rss_max = rss_max.max(status("VmRSS:"));
            }
            if let Some((c, label)) = checkpoint {
                next_ck = c;
                let (r, mut lat) = score(&idx, &scored, &truth[c], effort)?;
                let m = memstat::now();
                let mut entry = json!({
                    "ckpt": c, "op": i, "live": w.len(), "written_over_n": written as f64 / n as f64, "recall": r,
                    "idle_p50_us": pct(&mut lat, 0.5), "idle_p99_us": pct(&mut lat, 0.99),
                    "mem": {"rss_anon_kib": m.anon_kib, "rss_file_kib": m.file_kib},
                    "adapter_stats": as_json(&idx.stats()?),
                    "library": library_now(base_after_load),
                    "quiet_wait_s": waited.map(|x| x.0), "quiet_wait_ended": waited.map(|x| x.1),
                });
                if aging {
                    entry["label"] = json!(label);
                    entry["renewals"] = json!(dels as f64 / n as f64);
                }
                ck.push(entry);
                rss_max = rss_max.max(status("VmRSS:"));
            }
            untimed_cpu += (block_cpu(&maint) - c0).max(0.0);
            // what of the driver's threads the block's figure already holds
            if quiet || split {
                sampler_in_blocks += sampler.cpu_s() - s0;
            }
            if quiet {
                polls_in_blocks += maint.thread_cpu_s() - m0;
            }
            blocks_split += split as u64;
            blocks_by_thread += (!quiet && !split) as u64;
            maint.hold(false);
        }
        pace.untimed(u0.elapsed());
    }
    let stream_s = pace.elapsed().as_secs_f64();
    // rows the adapter still holds that are no longer live, before and after what it owes; null when it does not say
    let c0 = driver_clock.s();
    let dead_at_stream_end = as_json(&idx.stats()?)["dead_rows"].clone();
    untimed_cpu += (driver_clock.s() - c0).max(0.0);
    // no new call starts, and one that is running ends first: what it has used so far would else count as idle polling
    maint.hold(true);
    let w0 = driver_clock.s();
    let (before_drain_s, before_drain_ended) = maint.wait_quiet(max_drain);
    untimed_cpu += (driver_clock.s() - w0).max(0.0);
    // read right before the drain starts its own reading: maintenance that runs beside bk_stats is counted, the driver's own call is not
    let stream_cpu = cpu_s() - cpu0;
    let sampler_cpu = (sampler.cpu_s() - sampler0 - sampler_in_blocks).max(0.0);
    // a call that did not end has CPU that would pass for idle polling: the polls then stay in (`maintain.drain.wait_before_ended`)
    let polls_taken_out = caps.maintain
        && caps.maintain_concurrent
        && !caps.poll_is_maintenance
        && before_drain_ended;
    let poll_cpu =
        ((maint.thread_cpu_s() - maint0) - (maint.work_thread_cpu_s() - work0) - polls_in_blocks)
            .max(0.0);
    let sampler1 = sampler.cpu_s();
    // the work that the adapter still owes counts too
    let maint_thread_cpu_s = maint.thread_cpu_s();
    let drain = maint.drain(max_drain);
    let per_1k = |s: f64| s / done.max(1) as f64 * 1000.0;
    let drain_sampler_cpu = sampler.cpu_s() - sampler1;
    let driver_threads = sampler_cpu + if polls_taken_out { poll_cpu } else { 0.0 };
    let cpu_per_1k = per_1k(
        (stream_cpu - untimed_cpu - read_cpu - driver_threads).max(0.0)
            + (drain.cpu_s - drain_sampler_cpu).max(0.0),
    );
    let io_stream = io_since(io3);
    let maint_failed = maint.error();
    let peak_stream = sampler.close(3, || {});
    let live_end = memstat::size_under(&live).allocated;
    let end = memstat::now();
    let library_end = library_now(base_after_load);
    // the same reading once freed heap memory has gone back: only here, after the last operation of the stream, so no library runs the stream
    // on a trimmed heap. The searches of `equal_recall_end` come after it, for every library alike, each timed after an untimed pass
    memstat::trim_heap();
    let end_trimmed = memstat::now();
    let library_end_trimmed = library_now(base_after_load);
    let majflt1 = memstat::major_faults();
    let stats_end = as_json(&idx.stats()?);
    let mut size_end = memstat::Size::default();
    let mut full_end = Value::Null;
    let mut io_save_end = None;
    if a.get("no-save").is_none() && caps.persist {
        let p = work.join(format!("{label}-{mix}-{n}-r{rep}.end.idx"));
        let _ = fs::remove_dir_all(&p);
        let _ = fs::remove_file(&p);
        let io4 = DiskIo::read();
        idx.save(p.to_str().unwrap())?;
        size_end = memstat::size_under(&p);
        full_end = saved_full_vector_bytes(&as_json(&idx.stats()?));
        io_save_end = io_since(io4);
        let r = DiskIo::read();
        let _ = fs::remove_dir_all(&p);
        let _ = fs::remove_file(&p);
        io_removed = io_removed.zip(io_since(r)).map(|(a, b)| a.plus(b));
    }
    let load2 = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let peak_end = sampler.close(4, || {});
    let live_peak = sampler.live_peak().max(live_end);
    let live_files = if live_peak == 0 {
        json!({"end_bytes": null, "peak_bytes_sampled": null, "reason": "no file seen in the adapter's temporary folder: it keeps none, or keeps them elsewhere"})
    } else {
        json!({"end_bytes": live_end, "peak_bytes_sampled": live_peak, "sample_interval_ms": 200})
    };
    // read before the search below, whose exact answers are the driver's memory and CPU
    let cgroup_end = memstat::cgroup();
    let end_truth = answers(w.map());
    // the save may have set the library's own threads going
    let (end_wait_s, end_wait_ended) = Maint::wait_idle(&idx, max_quiet);
    // a failure here is recorded: the run's other figures are not lost with it
    let mut equal_recall_end = equal_recall(&idx, &tune, &end_truth, effort, target, &grid)
        .unwrap_or_else(|e| json!({"error": e.to_string()}));
    equal_recall_end["quiet_wait_s"] = json!(end_wait_s);
    equal_recall_end["quiet_wait_ended"] = json!(end_wait_ended);
    let recall_min = ck
        .iter()
        .filter_map(|c| c["recall"].as_f64())
        .fold(f64::MAX, f64::min);
    let [s, ad, up, de] = &mut cls;
    let by_tenth = as_json(&s.by_tenth(done));
    let (sj, aj, uj, dj) = (
        as_json(&s.json()),
        as_json(&ad.json()),
        as_json(&up.json()),
        as_json(&de.json()),
    );
    let mut classes = [sj, aj, uj, dj];
    for (class, c) in classes.iter_mut().zip(calls.iter_mut()) {
        c.add_to(class);
    }
    let [sj, aj, uj, dj] = classes;
    let (p99, slowest) = (
        sj["sched_p99_us"].as_u64().unwrap_or(0),
        [&sj, &aj, &uj, &dj]
            .iter()
            .filter_map(|j| j["sched_max_us"].as_u64())
            .max()
            .unwrap_or(0),
    );
    let verdict = maint_failed.is_none() && meets_limits(recall_min, p99, slowest, aborted > 0);
    // a phase's peaks above what the driver held before the adapter was opened: the total is the kernel's high-water mark, and the sampled
    // anonymous and file-backed peaks split it
    let library = |p: memstat::Peak, base: Now| {
        json!({"anon_kib": p.anon.saturating_sub(base.anon_kib), "file_kib": p.file.saturating_sub(base.file_kib),
            "total_kib": p.hwm.max(p.sampled).saturating_sub(base.total_kib), "sampled_total_kib": p.sampled.saturating_sub(base.total_kib)})
    };
    let raw = |p: memstat::Peak| json!({"anon_kib": p.anon, "file_kib": p.file, "total_kib": p.hwm.max(p.sampled), "sampled_total_kib": p.sampled});
    let peaks = [peak_load, peak_save, peak_tune, peak_stream, peak_end];
    let hwm_ge_sampled: Vec<bool> = peaks.iter().map(|p| p.hwm >= p.sampled).collect();
    // the kernel's counters are approximate (per CPU), so a sample can be a little above the mark: the total is then the sample
    let over: Vec<u64> = peaks
        .iter()
        .map(|p| p.sampled.saturating_sub(p.hwm))
        .collect();
    let save_and_tune = peak_save.max(peak_tune);
    // vectors that a borrowing adapter does not keep itself: the application has to keep them in memory and on disk
    let kept = |rows: usize| {
        if caps.borrows_vectors {
            rows as u64 * dim as u64 * 4
        } else {
            0
        }
    };
    let full = |k: &str| -> Value {
        match (stats_end[k].as_u64(), stats_load[k].as_u64()) {
            (Some(e), l) => json!(e.saturating_sub(l.unwrap_or(0))),
            _ => Value::Null,
        }
    };
    let tune_recall = sweep
        .iter()
        .rev()
        .find(|s| s["setting"].as_f64() == Some(effort))
        .map_or(Value::Null, |s| s["tune_recall"].clone());
    let mut line = json!({
        "capacity_hint": capacity_hint, "peak_live_rows": peak_live,
        "dead_rows_at_stream_end": dead_at_stream_end, "dead_rows_after_drain": stats_end["dead_rows"],
        "arm": label, "kind": "core", "adapter": caps.raw, "vectors_borrowed": caps.borrows_vectors, "params": pj, "metric": metric_name,
        "aborted_at_op": aborted, "ops_done": done, "cpu_s_per_1000_ops": cpu_per_1k, "cpu_s_per_1000_ops_with_untimed_without_drain": per_1k(stream_cpu),
        "cpu": {"stream_s": stream_cpu, "untimed_s": untimed_cpu, "driver_reads_s": read_cpu, "drain_s": drain.cpu_s, "sampler_thread_s": sampler_cpu, "idle_polls_s": poll_cpu, "idle_polls_taken_out": polls_taken_out, "drain_sampler_thread_s": drain_sampler_cpu,
            "untimed_blocks_measured_on_the_driver_thread_only": blocks_by_thread, "untimed_blocks_measured_as_process_less_maintenance_thread": blocks_split,
            "note": "cpu_s_per_1000_ops = (stream_s - untimed_s - driver_reads_s - sampler_thread_s - idle_polls_s when taken out + drain_s - drain_sampler_thread_s) / ops_done * 1000; idle polls are the maintenance thread's CPU outside calls that did work (left in for an adapter that says poll_is_maintenance); a block beside maintenance, and every block of an adapter with background_work, counts the driver thread only, so search worker threads of the adapter stay in; an adapter with search_threads_own has the process less the maintenance thread taken out beside maintenance instead"},
        "result_version": RESULT_VERSION, "truth": head,
        "mix": mix, "rate": rate, "n": n, "ops": ops, "seed": seed, "rep": rep, "threads": threads,
        "setting": effort, "effort_rule": if fixed_effort.is_some() { "fixed" } else { "least effort with tune recall@10 >= target, else within 0.002 of the best, at least 0.95 when the best is" },
        "target_met": target_met, "target": target, "tune_queries": ranges.tune, "tune_truth_from_file": tune_truth_from_file,
        "effort_grid": grid, "effort_at_grid_top": at_grid_top(effort, &grid), "effort_tune_recall": tune_recall, "effort_bisect_step": EFFORT_STEP,
        "open_s": open_s, "load_cpu_s": load_cpu_s, "live_files": live_files,
        "load_s": load_s, "load_wall_s": load_wall_s, "load_flush_s": load_flush_s,
        "load_driver_read_s": load_read.0, "load_driver_read_cpu_s": load_read.1, "load_driver_read_bytes": load_read.2, "live_end": w.len(),
        "size_after_load": size_after_load.allocated, "size_end": size_end.allocated,
        "size_after_load_apparent": size_after_load.apparent, "size_end_apparent": size_end.apparent,
        "size_after_load_full_vector_bytes": full_after_load, "size_end_full_vector_bytes": full_end,
        "stream_s": stream_s, "stream_timed_s": stream_s - pace.shift().as_secs_f64(), "achieved_ops_s": (done - skipped) as f64 / (stream_s - pace.shift().as_secs_f64()).max(1e-9),
        "violations_deleted_returned": viol, "probe_checked": checked, "probe_not_found": notfound, "probe_not_found_but_found_at_top_effort": notfound_at_top_found,
        "late_probe_after_writes": late_after, "late_probe_checked": late_checked, "late_probe_not_found": late_notfound,
        "late_probe_not_found_but_found_at_top_effort": late_at_top, "late_probe_row_gone": late_gone, "late_probe_never_due": late.len(),
        "vectors_caller_must_keep_bytes_after_load": kept(n), "vectors_caller_must_keep_bytes_end": kept(w.len()),
        "vmhwm_load_kib": peak_load.hwm.max(peak_load.sampled), "vmhwm_end_kib": peaks.iter().map(|p| p.hwm.max(p.sampled)).max(), "rss_max_stream_kib": rss_max,
        "rss_anon_end_kib": end.anon_kib, "rss_file_end_kib": end.file_kib, "rss_anon_end_trimmed_kib": end_trimmed.anon_kib,
        "mem": {
            "driver_before_open": {"rss_anon_kib": base.anon_kib, "rss_file_kib": base.file_kib, "rss_kib": base.total_kib},
            "driver_peak_before_open_kib": driver_peak,
            "library_peak_load": library(peak_load, base), "library_peak_save": library(peak_save, base_after_load),
            "library_peak_tune": library(peak_tune, base_after_load), "library_peak_save_and_tune": library(save_and_tune, base_after_load),
            "library_peak_stream": library(peak_stream, base_after_load), "library_peak_end": library(peak_end, base_after_load),
            "sampled_over_hwm_kib": {"load": over[0], "save": over[1], "tune": over[2], "stream": over[3], "end": over[4]},
            "hwm_ge_sampled": {"load": hwm_ge_sampled[0], "save": hwm_ge_sampled[1], "tune": hwm_ge_sampled[2], "stream": hwm_ge_sampled[3], "end": hwm_ge_sampled[4]},
            "library_end_anon_kib": end.anon_kib.saturating_sub(base_after_load.anon_kib), "library_end_anon_trimmed_kib": end_trimmed.anon_kib.saturating_sub(base_after_load.anon_kib),
            "driver_load_block_kib": if caps.borrows_vectors { 0 } else { block_kib },
            "load_block_rows": if by_block { load_block } else { 0 },
            "driver_kept_rows_kib": if caps.borrows_vectors { block_kib } else { 0 },
            "library_end": library_end, "library_end_trimmed": library_end_trimmed,
            "peak_load": raw(peak_load), "peak_save": raw(peak_save), "peak_tune": raw(peak_tune),
            "peak_save_and_tune": raw(save_and_tune), "peak_stream": raw(peak_stream), "peak_end": raw(peak_end),
            "note": "peak_* and rss_* subtract nothing; library_peak_* are the peaks less driver_before_open (the driver's queries, truth, stream state, and its block of pool rows; after the load the block of a non-borrowing adapter is gone and leaves the baseline too). total_kib is VmHWM, reset at each phase start; anon_kib and file_kib are sampled every 20 ms. The pool file is not mapped"
        },
        "pool_pages": {
            "in_process_rss": false, "used_bytes": shape.rows as u64 * dim as u64 * 4,
            "resident_kib_start": 0, "resident_kib_end": 0,
            "major_faults_run": majflt0.zip(majflt1).map(|(a, b)| b.saturating_sub(a)),
        },
        "cgroup_end": cgroup_end,
        "equal_recall_end": equal_recall_end,
        "loadavg_start": load1.trim(), "loadavg_end": load2.trim(), "cpus_allowed": cpus_allowed, "cpus_requested": cpus_req,
        "disk_io": {
            "load": io_json(io_load), "save": io_json(io_save), "tune": io_json(io_tune), "save_and_tune": io_json(io_save_and_tune), "stream": io_json(io_stream), "save_end": io_json(io_save_end),
            "driver_removing_saved_indexes": io_json(io_removed),
            "note": "bytes of /proc/self/io of the whole process; the driver writes no file inside a window, and what its removal of a saved index cancels is in driver_removing_saved_indexes only",
        },
        "sweep": sweep, "checkpoints": ck, "adapter_stats_load": stats_load, "adapter_stats_end": stats_end,
        "maintain": {"mode": if caps.maintain_concurrent {"thread"} else if caps.maintain {"inline"} else {"none"}, "calls_with_work": maint.calls(), "busy_ms": maint.busy_ms(), "cpu_s": maint.cpu_s(), "longest_call_ms": maint.longest_call_ms(),
            "checkpoint_wait_s": ck_wait_s, "idle_polls": maint.idle_polls(), "idle_poll_cpu_s": maint.idle_cpu_s(), "thread_cpu_s": maint_thread_cpu_s,
            "drain": {"wait_before_s": before_drain_s, "wait_before_ended": before_drain_ended, "wall_s": drain.wall_s, "cpu_s": drain.cpu_s, "calls_with_work": drain.calls_with_work, "complete": drain.complete},
            "full_cleanups": full("full_cleanups"), "full_cleanup_ms": full("full_cleanup_ms"), "full_cleanup_cpu_ms": full("full_cleanup_cpu_ms"),
            "error": maint_failed},
        "search_by_tenth": by_tenth, "search": sj, "add": aj, "update": uj, "delete": dj,
        "recall_min": recall_min, "meets_limits": verdict,
        "pin": PIN,
    });
    if aging {
        let recall_of = |label: &str| {
            ck.iter()
                .rev()
                .find(|c| c["label"] == label)
                .and_then(|c| c["recall"].as_f64())
        };
        let steady: Vec<(f64, f64)> = ck
            .iter()
            .filter(|c| c["label"] == "load" || c["label"] == "tenth")
            .filter_map(|c| Some((c["renewals"].as_f64()?, c["recall"].as_f64()?)))
            .collect();
        let lowest = ck.iter().min_by(|a, b| {
            a["recall"]
                .as_f64()
                .unwrap()
                .total_cmp(&b["recall"].as_f64().unwrap())
        });
        let start_anon = ck[0]["mem"]["rss_anon_kib"].as_u64().unwrap_or(0);
        let ratio = |a: u64, b: u64| {
            if b == 0 {
                Value::Null
            } else {
                json!(a as f64 / b as f64)
            }
        };
        let last_ck_anon = ck
            .last()
            .and_then(|c| c["mem"]["rss_anon_kib"].as_u64())
            .unwrap_or(0);
        let mut bu = burst_us.clone();
        let (returned, shortest) = match &w {
            Stream::Age(a) => (a.returned, a.shortest_return),
            Stream::Std(_) => (0, None),
        };
        line["aging"] = json!({
            "new_rows_source": if returned == 0 { "fresh" } else { "reused" },
            "reuse_after_ops": stream.reuse_after, "rows_returned": returned, "shortest_delete_to_return_ops": shortest,
            "renewals": dels as f64 / n as f64,
            "recall_start": recall_of("load"), "recall_end": recall_of("tenth"),
            "recall_after_burst": recall_of("burst"), "recall_settled": recall_of("settled"),
            "recall_lowest": lowest.map(|c| c["recall"].clone()), "recall_lowest_at": lowest.map(|c| json!({"ckpt": c["ckpt"], "op": c["op"], "label": c["label"]})),
            "recall_slope_per_renewal": slope(&steady),
            "burst": {
                "deletes": bu.len(), "total_s": burst_s, "p50_us": pct(&mut bu, 0.5), "p99_us": pct(&mut bu, 0.99), "max_us": pct(&mut bu, 1.0),
                "note": "unpaced, left out of the slowest-operation limit and of the delete latency record; the schedule goes on from the time it took",
            },
            "growth": {
                "rss_anon_kib_start": start_anon,
                "rss_anon_kib_last_checkpoint": last_ck_anon, "rss_anon_last_checkpoint_over_start": ratio(last_ck_anon, start_anon),
                "rss_anon_kib_after_maintenance_stopped": end.anon_kib, "rss_anon_after_maintenance_stopped_over_start": ratio(end.anon_kib, start_anon),
                "size_after_load": size_after_load.allocated, "size_end": size_end.allocated, "size_end_over_after_load": ratio(size_end.allocated, size_after_load.allocated),
                "peak_load_total_kib": peak_load.hwm.max(peak_load.sampled), "peak_stream_total_kib": peak_stream.hwm.max(peak_stream.sampled),
                "note": "the collection has the same number of rows at the start and at the end: memory or size that grows is age",
            },
        });
    }
    if aging && aborted == 0 && done == ops {
        // the control for the difficulty of the data: one fresh index over exactly the live rows, searched at the same effort with the same
        // queries, outside every limit (its memory is not in peak_stream, which was read above)
        let ctl = fresh_control(
            &adapter,
            &pj.to_string(),
            (dim as u32, metric, threads),
            &pool,
            w.map(),
            (&scored, truth.last().ok_or("no checkpoint")?, effort),
            (
                &idx,
                a.get("live-rows-dir")
                    .map(|d| {
                        Path::new(&d).join(format!(
                            "live-{}-{n}-{ops}-{seed}-{}.f32",
                            head["pool"].as_str().unwrap_or("pool"),
                            stream.reuse_after
                        ))
                    })
                    .as_deref(),
            ),
        )?;
        line["aging"]["fresh_recall"] = ctl["fresh_recall"].clone();
        line["aging"]["aged_minus_fresh"] = ctl["aged_minus_fresh"].clone();
        line["aging"]["fresh_control"] = ctl;
    }
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(a.req("out"))?;
    writeln!(f, "{line}")?;
    println!(
        "{label} n={n} rep={rep}: load {load_s:.1}s, stream {stream_s:.1}s, effort {effort}, recall min {recall_min:.3}, search p99 {:.1} ms, slowest {:.0} ms, peak {} MB (anon {} + file {}), meets limits: {}",
        p99 as f64 / 1000.0,
        slowest as f64 / 1000.0,
        peak_stream.hwm.max(peak_stream.sampled) / 1024,
        peak_stream.anon / 1024,
        peak_stream.file / 1024,
        verdict
    );
    drop(sampler);
    if let Some(e) = maint_failed {
        return Err(format!("bk_maintain failed during the stream: {e}").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRID: [f64; 6] = [10.0, 20.0, 40.0, 80.0, 160.0, 320.0];

    /// The effort found, and the values tried, for a recall that is a step at `at`.
    fn step(at: f64, low: f64, high: f64, target: f64) -> (f64, f64, bool, Vec<f64>) {
        let mut tried = Vec::new();
        let (e, r, met) = search_effort(&GRID, target, |e, _| {
            tried.push(e);
            Ok(if e >= at { high } else { low })
        })
        .unwrap();
        (e, r, met, tried)
    }

    #[test]
    fn effort_is_bisected_between_the_grid_values_down_to_two_percent() {
        for at in [41.0, 57.0, 137.0, 159.0, 201.0, 320.0] {
            let (e, r, met, tried) = step(at, 0.9, 0.98, 0.97);
            assert!(met && r == 0.98, "{at}");
            assert!(e >= at && e <= at + (e * EFFORT_STEP).max(1.0), "{at}: {e}");
            assert!(tried.len() <= 6 + 7, "{at}: {tried:?}");
        }
        // the first grid value already reaches the target: nothing to bisect
        assert_eq!(step(5.0, 0.9, 0.98, 0.97).3, vec![10.0]);
    }

    #[test]
    fn effort_without_the_target_is_the_least_near_the_best() {
        // no value reaches 0.97: the least effort within 0.002 of the best, again between the grid values
        let (e, r, met, _) = step(100.0, 0.90, 0.96, 0.97);
        assert!(!met && r == 0.96);
        assert!((100.0..=102.0).contains(&e), "{e}");
    }
}
