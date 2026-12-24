//! `run`: one run of one adapter on the update stream of #723. Load, pick the search effort (the same rule for every adapter), replay the
//! seeded stream (200 operations per second, latency from the scheduled start), score ten checkpoints against the exact answers, and write
//! one JSON line in the shape of the #723 result line, with the memory split and the adapter's own stats added.
use crate::Args;
use crate::ffi::{Adapter, Index};
use crate::memstat::{self, DiskIo, Sampler};
use bakeoff_stream::Res;
use bakeoff_stream::aging::{Aging, AgingSpec, SCORED, read_truth_aging, slope};
use bakeoff_stream::data::{Bin, K, NCK, Op, Workload, check_ops, exact, read_queries, read_truth};
use bakeoff_stream::pace::Pacer;
use bakeoff_stream::proc::{cpu_s, status};
use bakeoff_stream::score::{Lat, choose_effort, meets_limits, pct, recall};
use memmap2::Mmap;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub const PIN: &str = env!("CARGO_PKG_VERSION");

/// The pool file (a big-ann style file: u32 n, u32 d, then n*d f32) mapped once. The driver reads the stream's vectors from it, and an adapter
/// that says "borrows_vectors" may keep the pointers it is given.
pub struct Pool {
    pub map: Mmap,
    pub d: usize,
    pub rows: usize,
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
        Ok(Pool { map, d, rows })
    }
    pub fn row(&self, i: usize) -> &[f32] {
        assert!(i < self.rows, "pool row {i} of {}", self.rows);
        let off = 8 + i * self.d * 4;
        let b = &self.map[off..off + self.d * 4];
        assert_eq!(b.as_ptr() as usize % 4, 0);
        // SAFETY: in bounds, 4-byte aligned (page base + 8 + multiple of 4), f32 has no invalid bit patterns
        unsafe { std::slice::from_raw_parts(b.as_ptr() as *const f32, self.d) }
    }
    pub fn rows_from(&self, i: usize, n: usize) -> &[f32] {
        assert!(i + n <= self.rows);
        let off = 8 + i * self.d * 4;
        let b = &self.map[off..off + n * self.d * 4];
        // SAFETY: as in `row`
        unsafe { std::slice::from_raw_parts(b.as_ptr() as *const f32, n * self.d) }
    }
    pub fn span(&self) -> (usize, usize) {
        let s = self.map.as_ptr() as usize;
        (s, s + self.map.len())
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
    pool: &Pool,
    live: &HashMap<u32, usize>,
    (qs, truth, effort): (&[Vec<f32>], &[Vec<u32>], f64),
    aged: &Index,
) -> Res<Value> {
    let mut rows: Vec<(u32, usize)> = live.iter().map(|(a, b)| (*a, *b)).collect();
    rows.sort();
    let ids: Vec<u64> = rows.iter().map(|r| r.0 as u64).collect();
    // an adapter that borrows vectors may keep pointers: these must outlive the fresh index, and they do (dropped after it)
    let flat: Vec<f32> = rows
        .iter()
        .flat_map(|r| pool.row(r.1).iter().copied())
        .collect();
    let fresh = adapter.open(dim, metric, params, threads)?;
    let t0 = Instant::now();
    fresh.build(&ids, &flat)?;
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
    drop(fresh);
    drop(flat);
    Ok(out)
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
pub(crate) fn parse_grid(s: &str) -> Result<Vec<f64>, String> {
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

/// The search effort: the least of the adapter's grid whose recall@10 on the tuning queries reaches `target`, or `fixed`. Returns the
/// effort, whether the target is met, and the sweep for the result line.
pub(crate) fn tune_effort(
    idx: &Index,
    tune: &[Vec<f32>],
    tune_truth: &[Vec<u32>],
    fixed_effort: Option<f64>,
    target: f64,
    grid: &[f64],
) -> Res<(f64, bool, Vec<Value>)> {
    let mut sweep = Vec::new();
    let mut recalls = Vec::new();
    for &e in grid {
        let (r, mut lat) = recall_on(idx, tune, tune_truth, e, 2)?;
        sweep.push(json!({"setting": e, "tune_recall": r, "p50_us": pct(&mut lat, 0.5), "p99_us": pct(&mut lat, 0.99)}));
        recalls.push((e, r));
        if fixed_effort.is_none() && r >= target {
            break; // grid values are ascending: the first that reaches the target is the least
        }
    }
    let (effort, target_met) = match fixed_effort {
        Some(e) => {
            let (r, _) = recall_on(idx, tune, tune_truth, e, 1)?;
            (e, r >= target)
        }
        None => choose_effort(&recalls, target).ok_or("empty effort grid")?,
    };
    Ok((effort, target_met, sweep))
}

pub fn run_cmd(a: &Args) -> Res<()> {
    let adapter = Adapter::load(&a.req("adapter"))?;
    let caps = &adapter.caps;
    let (n, ops): (usize, usize) = (a.num("n", None), a.num("ops", None));
    let (seed, rep): (u64, usize) = (a.num("seed", Some(1)), a.num("rep", Some(1)));
    // the effort is chosen at a small margin above the limit of 0.95 that is judged: the choice is made once, after the load, on other queries
    // than the scored ones, and the data changes afterwards. Without it a library sits on the limit and passes or fails by chance.
    let target: f64 = a.num("target", Some(0.97));
    let mix = a.req("mix");
    let aging = mix == "aging";
    // the stream of #723 runs at 200 operations per second, the aging stream at 300 (see README)
    let rate: f64 = a.num("rate", Some(if aging { 300.0 } else { 200.0 }));
    let max_lag_s: f64 = a.num("max-lag-s", Some(30.0));
    let threads: u32 = a.num("threads", Some(3));
    let tune_n: usize = a.num("tune-queries", Some(1000));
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
    // the frozen mixes grow the collection (adds outnumber deletes), the aging stream keeps it at n: a library that frees slots late needs some room
    pj["capacity_hint"] = json!(if aging { n + n / 2 } else { n + ops });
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

    let pool = Pool::open(&a.req("pool"))?;
    let bin = Bin::open(&a.req("pool"))?;
    let dim = pool.d;
    if !aging && n + ops > pool.rows && n + (ops as f64 * 0.72) as usize > pool.rows {
        return Err(format!("the pool file holds {} rows: {n} to load and up to {ops} fresh vectors to write do not fit", pool.rows).into());
    }
    check_ops(ops)?;
    let nsc = if aging { SCORED } else { NCK }; // queries scored at each checkpoint
    let qs = read_queries(&a.req("queries"), 5000)?;
    if qs.first().is_none_or(|q| q.len() != dim) {
        return Err(format!("the query file has another dimension than the pool ({dim})").into());
    }
    if tune_n == 0 || qs.len() < nsc + tune_n {
        return Err(format!(
            "--tune-queries {tune_n}: the {} queries must hold the {nsc} scored ones and, after them, at least one tuning query",
            qs.len()
        )
        .into());
    }
    // the checkpoints after the load: (operation, label). The frozen mixes score at each tenth; the aging stream also right after its burst
    // and a while later (the length of that wait is in the header of its truth file).
    let (truth, mut w, ck_ops): (_, Stream, Vec<(usize, &str)>) = if aging {
        let (settle_ops, truth) = read_truth_aging(&a.req("truth"), n, ops)?;
        let spec = AgingSpec {
            n,
            ops,
            settle_ops,
            seed,
        };
        let layout = Aging::layout(spec);
        if pool.rows != layout.total() {
            return Err(format!("the pool file holds {} rows, the aging stream of n={n} ops={ops} needs the {} of `bakeoff aging-pool`", pool.rows, layout.total()).into());
        }
        (
            truth,
            Stream::Age(Box::new(Aging::new(spec, layout.ordered))),
            spec.checkpoints(),
        )
    } else {
        let step = (ops / 10).max(1);
        (
            read_truth(&a.req("truth"))?,
            Stream::Std(Workload::new(seed, n, 5000, &mix)),
            (1..=10).map(|c| (c * step, "tenth")).collect(),
        )
    };
    if truth.len() != 1 + ck_ops.len() {
        return Err(format!(
            "the truth file has {} checkpoints, {} expected",
            truth.len(),
            1 + ck_ops.len()
        )
        .into());
    }
    let init = w.initial();
    if !init
        .iter()
        .enumerate()
        .all(|(i, (id, pi))| *id as usize == i + 1 && *pi == i)
    {
        return Err("the initial rows are not ids 1..n over the pool rows 0..n".into());
    }
    let ids0: Vec<u64> = init.iter().map(|(id, _)| *id as u64).collect();

    // the tuning queries: the last ones of the query file, separate from the scored ones (0..NCK) at every checkpoint; the effort is
    // chosen on them, the same way for every adapter, and they are never scored
    let tune: Vec<Vec<f32>> = qs[qs.len() - tune_n..].to_vec();
    let tune_truth = exact(&bin, &tune, w.map(), metric == 0);

    let work = Path::new(&a.req("work")).to_path_buf();
    fs::create_dir_all(&work)?;
    let sampler = Sampler::start();
    memstat::reset_hwm();
    let base = memstat::now();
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
    let idx = Arc::new(adapter.open(dim as u32, metric, &pj.to_string(), threads)?);
    let t0 = Instant::now();
    idx.build(&ids0, pool.rows_from(0, n))?;
    let load_s = t0.elapsed().as_secs_f64();
    let (b_anon, b_file, b_total) = sampler.peak(0);
    let hwm_load = status("VmHWM:");
    let stats_load = as_json(&idx.stats()?);
    let io_load = io_since(io0);
    let io1 = DiskIo::read();
    sampler.set_phase(1); // the save of the loaded index and the effort sweep: their own phase, not the stream's
    let mut size_after_load = 0u64;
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
        eprintln!("saved after the load: {size_after_load} bytes in {save_s:.1}s");
    }

    // ---- the effort: the least of the grid whose recall@10 on the tuning queries reaches the target (never scored)
    let (effort, target_met, sweep) =
        tune_effort(&idx, &tune, &tune_truth, fixed_effort, target, &grid)?;
    // the first checkpoint, scored (not used for the choice)
    let (r0, mut lat0) = recall_on(&idx, &qs[..nsc], &truth[0], effort, 3)?;
    let mut ckpt0 = json!({"ckpt": 0, "op": 0, "live": w.len(), "recall": r0, "idle_p50_us": pct(&mut lat0, 0.5), "idle_p99_us": pct(&mut lat0, 0.99)});
    if aging {
        let m = memstat::now();
        ckpt0["label"] = json!("load");
        ckpt0["renewals"] = json!(0.0);
        ckpt0["mem"] = json!({"rss_anon_kib": m.anon_kib, "rss_file_kib": m.file_kib});
        ckpt0["adapter_stats"] = as_json(&idx.stats()?);
    }

    let io_tune = io_since(io2);
    let io_save_and_tune = match io2 {
        // no save: the window began at the end of the load and holds the tuning alone
        _ if io_save.is_none() => io_tune,
        _ => io_save.zip(io_tune).map(|(a, b)| a.plus(b)),
    };

    // ---- the stream
    let io3 = DiskIo::read();
    let stop = Arc::new(AtomicBool::new(false));
    let maint_calls = Arc::new(AtomicU64::new(0));
    let maint_busy_us = Arc::new(AtomicU64::new(0));
    let maint_err = Arc::new(std::sync::Mutex::new(None::<String>));
    let inline_maint = caps.maintain && !caps.maintain_concurrent;
    let maint_thread = (caps.maintain && caps.maintain_concurrent).then(|| {
        let (idx, stop2, calls, busy, err) = (
            idx.clone(),
            stop.clone(),
            maint_calls.clone(),
            maint_busy_us.clone(),
            maint_err.clone(),
        );
        MaintThread::start(stop.clone(), move || {
            while !stop2.load(Relaxed) {
                let t = Instant::now();
                match idx.maintain(20_000) {
                    Ok(true) => {
                        calls.fetch_add(1, Relaxed);
                        busy.fetch_add(t.elapsed().as_micros() as u64, Relaxed);
                    }
                    Ok(false) => std::thread::sleep(Duration::from_millis(1)),
                    Err(e) => {
                        *err.lock().unwrap() = Some(e.to_string());
                        return;
                    }
                }
            }
        })
    });

    let mut cls: [Lat; 4] = Default::default(); // search, add, update, delete
    let (mut viol, mut notfound, mut notfound_at_top_found, mut checked, mut written) =
        (0u64, 0u64, 0u64, 0u64, 0usize);
    let mut ck: Vec<Value> = vec![ckpt0];
    let (mut next_ck, mut dels, mut burst_us, mut burst_s) =
        (0usize, 0usize, Vec::<u64>::new(), 0f64);
    let burst_len = AgingSpec {
        n,
        ops,
        settle_ops: 1,
        seed,
    }
    .burst_len();
    let (mut burst_t0, mut skipped) = (None::<Instant>, 0usize);
    let cpu0 = cpu_s();
    let mut pace = Pacer::start(rate);
    let (mut aborted, mut done) = (0usize, 0usize);
    sampler.set_phase(2);
    let mut rss_max = status("VmRSS:");
    for i in 1..=ops {
        let op = w.next_op();
        // the burst of the aging stream is not paced: its deletes run back to back and the schedule goes on from the time it took
        let in_burst = aging
            && AgingSpec {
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
        let t = Instant::now();
        let (c, probe): (usize, Option<(u32, usize)>) = match op {
            Op::Search(qi) => {
                let (ids, _) = idx.search(&qs[qi], K, effort)?;
                viol += violations(&ids, w.map());
                (0, None)
            }
            Op::Add(id, pi) => {
                idx.add(id as u64, pool.row(pi))?;
                (1, Some((id, pi)))
            }
            Op::Update(id, pi) => {
                if caps.native_update {
                    idx.update(id as u64, pool.row(pi))?;
                } else {
                    idx.remove(id as u64)?;
                    idx.add(id as u64, pool.row(pi))?;
                }
                (2, Some((id, pi)))
            }
            Op::Delete(id) => {
                idx.remove(id as u64)?;
                dels += 1;
                (3, None)
            }
        };
        if inline_maint && c != 0 {
            let t = Instant::now();
            while idx.maintain(20_000)? {
                maint_calls.fetch_add(1, Relaxed);
            }
            maint_busy_us.fetch_add(t.elapsed().as_micros() as u64, Relaxed);
        }
        let us = t.elapsed().as_micros() as u64;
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
            let sch = pace.latency_us(us);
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
        let u0 = Instant::now();
        if let Some((id, pi)) = probe.filter(|_| i % 20 == 0) {
            // untimed: a row must be found right after its write (the vector queried is its own)
            checked += 1;
            if !idx
                .search(pool.row(pi), K, effort)?
                .0
                .contains(&(id as u64))
            {
                notfound += 1;
                // a lost row, or a row that the graph cannot reach at this effort? Search once more at the highest effort of the grid (untimed).
                let top = grid.last().copied().unwrap_or(effort);
                if idx.search(pool.row(pi), K, top)?.0.contains(&(id as u64)) {
                    notfound_at_top_found += 1;
                }
            }
        }
        if i % 500 == 0 {
            rss_max = rss_max.max(status("VmRSS:"));
        }
        if let Some((c, label)) = ck_ops
            .get(next_ck)
            .filter(|c| c.0 == i)
            .map(|c| (next_ck + 1, c.1))
        {
            next_ck = c;
            let (r, mut lat) = recall_on(&idx, &qs[..nsc], &truth[c], effort, 3)?;
            let m = memstat::now();
            let mut entry = json!({
                "ckpt": c, "op": i, "live": w.len(), "written_over_n": written as f64 / n as f64, "recall": r,
                "idle_p50_us": pct(&mut lat, 0.5), "idle_p99_us": pct(&mut lat, 0.99),
                "mem": {"rss_anon_kib": m.anon_kib, "rss_file_kib": m.file_kib},
                "adapter_stats": as_json(&idx.stats()?),
            });
            if aging {
                entry["label"] = json!(label);
                entry["renewals"] = json!(dels as f64 / n as f64);
            }
            ck.push(entry);
            rss_max = rss_max.max(status("VmRSS:"));
        }
        pace.untimed(u0.elapsed());
    }
    let stream_s = pace.elapsed().as_secs_f64();
    let cpu_per_1k = (cpu_s() - cpu0) / done.max(1) as f64 * 1000.0;
    if let Some(m) = maint_thread {
        m.stop_and_join();
    }
    let io_stream = io_since(io3);
    let maint_failed = maint_err.lock().unwrap().clone();
    let (r_anon, r_file, r_total) = sampler.peak(2);
    let (t_anon, t_file, t_total) = sampler.peak(1);
    let end = memstat::now();
    let pool_rss = {
        let (s, e) = pool.span();
        memstat::mapping_rss_kib(s, e)
    };
    let stats_end = as_json(&idx.stats()?);
    let mut size_end = 0u64;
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
    let (p99, slowest) = (
        sj["sched_p99_us"].as_u64().unwrap_or(0),
        [&sj, &aj, &uj, &dj]
            .iter()
            .filter_map(|j| j["sched_max_us"].as_u64())
            .max()
            .unwrap_or(0),
    );
    let verdict = maint_failed.is_none() && meets_limits(recall_min, p99, slowest, aborted > 0);
    let mut line = json!({
        "arm": label, "kind": "core", "adapter": caps.raw, "vectors_borrowed": caps.borrows_vectors, "params": pj, "metric": metric_name,
        "aborted_at_op": aborted, "ops_done": done, "cpu_s_per_1000_ops": cpu_per_1k,
        "mix": mix, "rate": rate, "n": n, "ops": ops, "seed": seed, "rep": rep, "threads": threads,
        "setting": effort, "effort_rule": if fixed_effort.is_some() { "fixed" } else { "least effort with tune recall@10 >= target, else within 0.002 of the best, at least 0.95 when the best is" },
        "target_met": target_met, "target": target, "tune_queries": tune_n,
        "effort_grid": grid, "effort_at_grid_top": at_grid_top(effort, &grid),
        "load_s": load_s, "size_after_load": size_after_load, "size_end": size_end, "live_end": w.len(),
        "size_after_load_full_vector_bytes": full_after_load, "size_end_full_vector_bytes": full_end,
        "stream_s": stream_s, "achieved_ops_s": (done - skipped) as f64 / (stream_s - pace.shift().as_secs_f64()).max(1e-9),
        "violations_deleted_returned": viol, "probe_checked": checked, "probe_not_found": notfound, "probe_not_found_but_found_at_top_effort": notfound_at_top_found,
        "vmhwm_load_kib": hwm_load, "vmhwm_end_kib": status("VmHWM:"), "rss_max_stream_kib": rss_max,
        "rss_anon_end_kib": end.anon_kib, "rss_file_end_kib": end.file_kib,
        "mem": {
            "driver_before_open": {"rss_anon_kib": base.anon_kib, "rss_file_kib": base.file_kib},
            "pool_mapping_rss_kib": pool_rss, "pool_file_bytes": pool.map.len(),
            "peak_load": {"anon_kib": b_anon, "file_kib": b_file, "total_kib": b_total},
            "peak_save_and_tune": {"anon_kib": t_anon, "file_kib": t_file, "total_kib": t_total},
            "peak_stream": {"anon_kib": r_anon, "file_kib": r_file, "total_kib": r_total},
            "note": "nothing is subtracted; driver_before_open is the driver's own share (queries, truth, stream state) before the adapter exists; the pool mapping is shared with the adapter"
        },
        "loadavg_start": load1.trim(), "loadavg_end": load2.trim(), "cpus_allowed": cpus_allowed, "cpus_requested": cpus_req,
        "disk_io": {
            "load": io_json(io_load), "save_and_tune": io_json(io_save_and_tune), "stream": io_json(io_stream), "save_end": io_json(io_save_end),
            "driver_removing_saved_indexes": io_json(io_removed),
            "note": "bytes of /proc/self/io of the whole process; the driver writes no file inside a window, and what its removal of a saved index cancels is in driver_removing_saved_indexes only",
        },
        "sweep": sweep, "checkpoints": ck, "adapter_stats_load": stats_load, "adapter_stats_end": stats_end,
        "maintain": {"mode": if caps.maintain_concurrent {"thread"} else if caps.maintain {"inline"} else {"none"}, "calls_with_work": maint_calls.load(Relaxed), "busy_ms": maint_busy_us.load(Relaxed) / 1000, "error": maint_failed},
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
        line["aging"] = json!({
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
                "size_after_load": size_after_load, "size_end": size_end, "size_end_over_after_load": ratio(size_end, size_after_load),
                "peak_load_total_kib": b_total, "peak_stream_total_kib": r_total,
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
            (&qs[..nsc], truth.last().unwrap(), effort),
            &idx,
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
        r_total / 1024,
        r_anon / 1024,
        r_file / 1024,
        verdict
    );
    drop(sampler);
    if let Some(e) = maint_failed {
        return Err(format!("bk_maintain failed during the stream: {e}").into());
    }
    Ok(())
}
