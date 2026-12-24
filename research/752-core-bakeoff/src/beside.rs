//! `beside`: searches at the same time as writes (humemai/tiervec#800). The stream, the truth files and the effort rule are those of `run`;
//! its searches and its writes are taken apart and given to two threads with their own schedules. Each of the ten checkpoint blocks has
//! three phases on the same index:
//!   quiet   the searches of the block, the writes stopped
//!   beside  the same searches while half of the block's writes run
//!   alone   the other half of the writes, no searches (so the writers have a figure without searches too)
//! Odd blocks run quiet, beside, alone; even blocks run alone, beside, quiet, so that no kind of phase sees a larger index on average.
//! Recall is scored after each block, with nothing running.
//!
//! In a `beside` phase one thread may finish before the other. A sample counts as `beside` when it was due while the other thread was still
//! at work, also when its call only started after that (a search that queued up behind writes is the effect measured here). The rest is
//! recorded as `beside_tail`, which no ratio reads. `overlap` is the share of each side whose call started while the other was at work:
//! a low share says that the counted samples of that side ran mostly on their own, late.
//!
//! Two things to keep in mind when reading the figures. For an adapter that runs without the lock the writer's own probe searches (every
//! 20th write, about 9 a second at the default rates) run beside the measured searches. And a `quiet` or `beside` phase searches about
//! half of the block's searches of the stream: as many as fit into the time of the writes that run in it.
//!
//! `--search-threads N` (default 1) gives the searches to N threads, as several agents that search one memory would. Each runs the block's
//! list on its own schedule at `--search-rate`, starting at its own place in the list, and the schedules start together: N searches are due
//! at the same moment, and N times as many are offered. Their samples are read as one set.
use crate::Args;
use crate::driver::{self, MaintThread, Pool, as_json, recall_on, scored_ids};
use crate::ffi::{Adapter, Caps, Index};
use crate::memstat::{self, Sampler};
use bakeoff_stream::Res;
use bakeoff_stream::data::{Bin, K, NCK, Op, Workload, check_ops, exact, read_queries, read_truth};
use bakeoff_stream::pace::Pacer;
use bakeoff_stream::proc::cpu_s;
use bakeoff_stream::score::{Lat, meets_limits, pct};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

/// Adapters (by the "name" of their capabilities) that do not claim "search_beside_write" but whose searches may run beside each other.
/// rabitqlib: RaBitQ-Library says "Concurrent searches are safe; the graph search only reads the index" (src/index/hnsw_index.cpp,
/// `HnswIndex::search`), and the adapter's `bk_search` holds its lock shared and keeps everything else in locals. FAISS is not listed:
/// its wiki allows concurrent searches, but the adapter prepares every query in one buffer of the handle (`h->scratch` in `search_rows`,
/// before the lock). bakeoff.h does not promise two searches to an adapter that makes no claim, and RaBitQ's adapter keeps one error
/// text per handle, read without its mutex: after two searches that fail at once the text may be garbled, or the run may crash.
/// Such a run has failed either way.
const PARALLEL_SEARCHES: [&str; 1] = ["rabitqlib"];

/// What a search holds: the reader's side of the lock, or all of it when the adapter may not take two searches at once.
#[allow(dead_code)] // held, never read
pub(crate) enum Held<'a> {
    Shared(RwLockReadGuard<'a, ()>),
    Alone(RwLockWriteGuard<'a, ()>),
}

/// What the driver holds around the calls of one handle when the adapter may not be called from two threads at once: a reader-writer
/// lock, searches as readers and writes as writers, as a database would do it. An adapter that claims "search_beside_write" gets no lock,
/// unless its maintenance must not run beside a call: then the lock keeps the searches out of it.
pub(crate) struct Gate {
    lock: RwLock<()>,
    pub gated: bool,
    /// searches take the writer's side too: more than one searching thread, and an adapter that may take only one call at a time
    pub exclusive: bool,
    /// when a probe held the lock (from, to): that time is not part of the measure
    probes: Mutex<Vec<(Instant, Instant)>>,
}
impl Gate {
    pub fn new(caps: &Caps) -> Gate {
        Gate::for_searchers(caps, 1)
    }
    pub fn for_searchers(caps: &Caps, searchers: usize) -> Gate {
        Gate {
            exclusive: searchers > 1
                && !caps.search_beside_write
                && !PARALLEL_SEARCHES.contains(&caps.name.as_str()),
            lock: RwLock::new(()),
            gated: !caps.search_beside_write || (caps.maintain && !caps.maintain_concurrent),
            probes: Mutex::new(Vec::new()),
        }
    }
    pub fn search(&self) -> Option<Held<'_>> {
        self.gated.then(|| {
            if self.exclusive {
                Held::Alone(self.lock.write().unwrap_or_else(|e| e.into_inner()))
            } else {
                Held::Shared(self.lock.read().unwrap_or_else(|e| e.into_inner()))
            }
        })
    }
    pub fn write(&self) -> Option<RwLockWriteGuard<'_, ()>> {
        self.gated
            .then(|| self.lock.write().unwrap_or_else(|e| e.into_inner()))
    }
    /// An untimed search from the writing thread. Under the lock it takes the writer's side (the adapter may not take two searches at
    /// once), and what a measured search waits for it is taken out of its latency.
    pub fn probe<T>(&self, f: impl FnOnce() -> T) -> T {
        let asked = Instant::now();
        let _g = self.write();
        // searches that share the lock are kept out from the moment the probe asks for it, while the ones inside finish
        let t = if self.exclusive {
            Instant::now()
        } else {
            asked
        };
        let r = f();
        if self.gated {
            // recorded before the lock is given up, so a search that waited for it sees it
            self.held().push((t, Instant::now()));
        }
        r
    }
    fn held(&self) -> std::sync::MutexGuard<'_, Vec<(Instant, Instant)>> {
        self.probes.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// How much of a search's wait for the lock, from `from` to `to`, was a probe holding it. One writer records the probes, so they
    /// are in the order of their ends.
    fn probed(&self, from: Instant, to: Instant) -> Duration {
        let held = self.held();
        let first = held.partition_point(|p| p.1 <= from);
        held[first..]
            .iter()
            .map(|p| p.1.min(to).saturating_duration_since(p.0.max(from)))
            .sum()
    }
}

/// What the writer has done, as far as the searcher needs it to judge a result.
struct Seen {
    /// for each id, the number (from 1) of its delete among the deletes, 0 while it is not deleted
    deleted_at: Vec<AtomicU32>,
    deletes: AtomicU32,
    /// the highest id that a write has been started for
    issued: AtomicU64,
}
impl Seen {
    fn new(n: usize, ops: usize) -> Seen {
        Seen {
            deleted_at: (0..n + ops + 1).map(|_| AtomicU32::new(0)).collect(),
            deletes: AtomicU32::new(0),
            issued: AtomicU64::new(n as u64),
        }
    }
    fn delete_returned(&self, id: u32) {
        let seq = self.deletes.load(SeqCst) + 1; // one writer
        self.deleted_at[id as usize].store(seq, SeqCst);
        self.deletes.store(seq, SeqCst);
    }
    /// The rows of a result that break the rules: a repeat, an id that no write was started for, and an id whose delete had returned
    /// before the search started (`before`: the number of deletes at that moment).
    fn violations(&self, ids: &[u64], before: u32) -> u64 {
        let ok = scored_ids(ids);
        let issued = self.issued.load(SeqCst);
        let bad = ok
            .iter()
            .filter(|id| {
                let id = **id as u64;
                id == 0 || id > issued || {
                    let at = self.deleted_at[id as usize].load(SeqCst);
                    at != 0 && at <= before
                }
            })
            .count();
        (ids.len() - ok.len() + bad) as u64
    }
}

struct Ctx<'a> {
    idx: &'a Index,
    gate: Gate,
    seen: Seen,
    pool: &'a Pool,
    qs: &'a [Vec<f32>],
    effort: f64,
    /// the highest effort of the grid: where a row that a probe missed is looked for again
    top: f64,
    searchers: usize,
    max_lag_s: f64,
    stop: AtomicBool,
    /// the first operation that passed the lag limit (0: none), and the live rows after the writes that were applied
    aborted_at: AtomicU64,
    live: AtomicU64,
}
impl Ctx<'_> {
    fn abort(&self, op: usize) {
        let _ = self
            .aborted_at
            .compare_exchange(0, op as u64, SeqCst, SeqCst);
        self.stop.store(true, SeqCst);
    }
}

/// One measured call.
#[derive(Clone, Copy)]
struct Sample {
    /// when the operation was due on its thread's schedule, and when its call started (under the lock: when it began to wait)
    due: Instant,
    started: Instant,
    us: u64,
    sch: u64,
    wait: u64,
    /// the number of the operation in the stream
    op: usize,
}
impl Sample {
    fn push(&self, lat: &mut Lat) {
        lat.push(self.us, self.sch, self.op, self.wait, 0);
    }
}

/// What one thread did in one phase.
#[derive(Default)]
struct Ran {
    samples: Vec<Sample>,
    /// when its last call had returned
    ended: Option<Instant>,
    /// its time without the probes
    seconds: f64,
    violations: u64,
}
impl Ran {
    /// The searching threads of one phase as one: all their samples, the last end, the longest time.
    fn merge(each: Vec<Ran>) -> Ran {
        each.into_iter().fold(Ran::default(), |mut all, r| {
            all.samples.extend(r.samples);
            all.ended = all.ended.max(r.ended);
            all.seconds = all.seconds.max(r.seconds);
            all.violations += r.violations;
            all
        })
    }
    /// The samples that were due before the other side had ended, and the rest.
    fn split(&self, other_ended: Option<Instant>) -> (Vec<Sample>, Vec<Sample>) {
        self.samples
            .iter()
            .partition(|s| other_ended.is_some_and(|end| s.due < end))
    }
    /// How many calls started before the other side had ended.
    fn started_beside(&self, other_ended: Option<Instant>) -> usize {
        other_ended.map_or(0, |end| {
            self.samples.iter().filter(|s| s.started < end).count()
        })
    }
}

/// Searches `queries` (the operation's number in the stream, the query) at `rate` on the calling thread.
fn search_phase(c: &Ctx, queries: &[(usize, usize)], rate: f64) -> Res<Ran> {
    let mut ran = Ran::default();
    let begun = Instant::now();
    let mut pace = Pacer::start(rate);
    for (j, &(op, qi)) in queries.iter().enumerate() {
        if c.stop.load(SeqCst) {
            break;
        }
        // several searchers move their schedules by every probe of the phase, so that they stay due at the same moments; one searcher
        // moves by what it waited (below)
        if c.searchers > 1 {
            let all = c.gate.probed(begun, Instant::now());
            pace.untimed(all.saturating_sub(pace.shift()));
        }
        pace.wait_for(j + 1);
        let t = Instant::now();
        let guard = c.gate.search();
        let locked = Instant::now();
        let before = c.seen.deletes.load(SeqCst);
        let (ids, _) = c.idx.search(&c.qs[qi], K, c.effort)?;
        let us = t.elapsed().as_micros() as u64;
        let sch = pace.latency_us(us);
        let returned = Instant::now();
        drop(guard);
        ran.violations += c.seen.violations(&ids, before);
        // the driver's own probe is not the library's doing: its share of this wait is taken out, and the schedule moves by it, as the
        // writer's does
        let probe = if c.gate.gated {
            c.gate.probed(t, locked)
        } else {
            Duration::ZERO
        };
        if c.searchers == 1 {
            pace.untimed(probe);
        }
        let probe = probe.as_micros() as u64;
        let wait = ((locked - t).as_micros() as u64).saturating_sub(probe);
        let (us, sch) = (us.saturating_sub(probe), sch.saturating_sub(probe));
        ran.samples.push(Sample {
            due: returned - Duration::from_micros(sch),
            started: t,
            us,
            sch,
            wait,
            op,
        });
        if sch as f64 > c.max_lag_s * 1e6 {
            c.abort(op);
        }
    }
    ran.ended = Some(Instant::now());
    ran.seconds = begun.elapsed().saturating_sub(pace.shift()).as_secs_f64();
    Ok(ran)
}

/// `threads` searching threads, thread t starting at t/threads of the list. A failed one stops the others and the writer.
fn search_all(
    c: &Ctx,
    queries: &[(usize, usize)],
    rate: f64,
    threads: usize,
) -> Result<Ran, String> {
    std::thread::scope(|s| {
        let running: Vec<_> = (0..threads)
            .map(|t| {
                let mut own = queries.to_vec();
                own.rotate_left(t * queries.len() / threads);
                s.spawn(move || {
                    let r = search_phase(c, &own, rate).map_err(|e| e.to_string());
                    if r.is_err() {
                        c.stop.store(true, SeqCst);
                    }
                    r
                })
            })
            .collect();
        let each = running
            .into_iter()
            .map(|h| {
                h.join()
                    .map_err(|_| "a searching thread panicked".to_string())?
            })
            .collect::<Result<Vec<Ran>, String>>()?;
        Ok(Ran::merge(each))
    })
}

/// p50, p99 and max of how long after its due time the call of a write started
fn behind(us: &[u64], sch: &[u64]) -> Value {
    tail(
        &sch.iter()
            .zip(us)
            .map(|(s, u)| s.saturating_sub(*u))
            .collect::<Vec<_>>(),
    )
}

#[derive(Default)]
struct Probes {
    checked: u64,
    not_found: u64,
    found_at_top: u64,
}

/// The latencies of the writes of one kind of phase.
#[derive(Default)]
struct Writes {
    all: Lat,
    add: Lat,
    update: Lat,
    delete: Lat,
}
impl Writes {
    fn push(&mut self, op: Op, s: &Sample) {
        let class = match op {
            Op::Add(..) => &mut self.add,
            Op::Update(..) => &mut self.update,
            _ => &mut self.delete,
        };
        s.push(class);
        s.push(&mut self.all);
    }
    fn json(&mut self) -> Value {
        json!({
            "all": as_json(&self.all.json()), "add": as_json(&self.add.json()),
            "update": as_json(&self.update.json()), "delete": as_json(&self.delete.json()),
        })
    }
}

/// Runs `writes` (the operation's number in the stream, the operation) at `rate` on the calling thread.
fn write_phase(
    c: &Ctx,
    writes: &[(usize, Op)],
    rate: f64,
    probes: &mut Probes,
    maint: (bool, &AtomicU64),
) -> Res<Ran> {
    let mut ran = Ran::default();
    let begun = Instant::now();
    let caps = c.idx.caps();
    let mut pace = Pacer::start(rate);
    for (j, &(i, op)) in writes.iter().enumerate() {
        if c.stop.load(SeqCst) {
            break;
        }
        pace.wait_for(j + 1);
        if let Op::Add(id, _) = op {
            c.seen.issued.store(id as u64, SeqCst);
        }
        let t = Instant::now();
        let guard = c.gate.write();
        let wait = t.elapsed().as_micros() as u64;
        let probe = match op {
            Op::Add(id, pi) => {
                c.idx.add(id as u64, c.pool.row(pi))?;
                Some((id, pi))
            }
            Op::Update(id, pi) => {
                if caps.native_update {
                    c.idx.update(id as u64, c.pool.row(pi))?;
                } else {
                    c.idx.remove(id as u64)?;
                    c.idx.add(id as u64, c.pool.row(pi))?;
                }
                Some((id, pi))
            }
            Op::Delete(id) => {
                c.idx.remove(id as u64)?;
                c.seen.delete_returned(id);
                None
            }
            Op::Search(_) => return Err("a search among the writes".into()),
        };
        if maint.0 {
            let t = Instant::now();
            while c.idx.maintain(20_000)? {}
            maint.1.fetch_add(t.elapsed().as_micros() as u64, Relaxed);
        }
        let us = t.elapsed().as_micros() as u64;
        let sch = pace.latency_us(us);
        let returned = Instant::now();
        drop(guard);
        match op {
            Op::Add(..) => {
                c.live.fetch_add(1, SeqCst);
            }
            Op::Delete(_) => {
                c.live.fetch_sub(1, SeqCst);
            }
            _ => {}
        }
        ran.samples.push(Sample {
            due: returned - Duration::from_micros(sch),
            started: t,
            us,
            sch,
            wait,
            op: i,
        });
        if sch as f64 > c.max_lag_s * 1e6 {
            c.abort(i);
        }
        // read your writes, sampled as in `run`: a row must be found by a search that starts after its write returned
        if let Some((id, pi)) = probe.filter(|_| i % 20 == 0) {
            let u = Instant::now();
            probes.checked += 1;
            let found = |effort: f64| -> Res<bool> {
                let r = c.gate.probe(|| c.idx.search(c.pool.row(pi), K, effort))?;
                Ok(r.0.contains(&(id as u64)))
            };
            if !found(c.effort)? {
                probes.not_found += 1;
                if found(c.top)? {
                    probes.found_at_top += 1;
                }
            }
            // with several searchers the probe queues behind them for the lock: that wait is the writer being late, and only the
            // time that the probe held the lock moves its schedule, as it moves theirs
            pace.untimed(if c.searchers > 1 && c.gate.gated {
                c.gate.probed(u, Instant::now())
            } else {
                u.elapsed()
            });
        }
    }
    ran.ended = Some(Instant::now());
    ran.seconds = begun.elapsed().saturating_sub(pace.shift()).as_secs_f64();
    Ok(ran)
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Quiet,
    Beside,
    Alone,
}
impl Phase {
    fn name(self) -> &'static str {
        match self {
            Phase::Quiet => "quiet",
            Phase::Beside => "beside",
            Phase::Alone => "alone",
        }
    }
}

/// p50, p99 and max of the latency from the scheduled start
fn tail(us: &[u64]) -> Value {
    let mut v = us.to_vec();
    json!({"n": v.len(), "p50_us": pct(&mut v, 0.5), "p99_us": pct(&mut v, 0.99), "max_us": pct(&mut v, 1.0)})
}
fn over(beside: &[u64], without: &[u64]) -> Value {
    let (a, b) = (tail(beside), tail(without));
    let r = |k: &str| match (a[k].as_u64(), b[k].as_u64()) {
        (Some(a), Some(b)) if b > 0 => json!(a as f64 / b as f64),
        _ => Value::Null,
    };
    json!({"p50": r("p50_us"), "p99": r("p99_us"), "max": r("max_us")})
}

pub fn beside_cmd(a: &Args) -> Res<()> {
    let adapter = Adapter::load(&a.req("adapter"))?;
    let caps = &adapter.caps;
    let (n, ops): (usize, usize) = (a.num("n", None), a.num("ops", None));
    let (seed, rep): (u64, usize) = (a.num("seed", Some(1)), a.num("rep", Some(1)));
    let target: f64 = a.num("target", Some(0.97));
    let mix = a.get("mix").unwrap_or_else(|| "write".into());
    // the share of searches among the operations of the stream
    let share = match mix.as_str() {
        "write" => 0.111,
        "read" => 0.8,
        "even" => 0.5,
        _ => return Err("beside: --mix is write, read or even".into()),
    };
    // the default rates add up to what `run` does: the same totals of the same stream
    let rate: f64 = a.num("rate", Some(200.0));
    let search_rate: f64 = a.num("search-rate", Some(rate * share));
    let write_rate: f64 = a.num("write-rate", Some(rate * (1.0 - share)));
    if !(search_rate > 0.0 && write_rate > 0.0) {
        return Err("beside: both rates must be above 0".into());
    }
    let max_lag_s: f64 = a.num("max-lag-s", Some(30.0));
    let threads: u32 = a.num("threads", Some(3));
    let tune_n: usize = a.num("tune-queries", Some(1000));
    // the keys of several searching threads also with one, so that a series of 1, 2 and 4 has the same columns
    let extra_keys = a.num::<u8>("extra-keys", Some(0)) == 1;
    let search_threads: usize = a.num("search-threads", Some(1));
    if !(1..=64).contains(&search_threads) {
        return Err("beside: --search-threads is 1 to 64".into());
    }
    let (metric, metric_name) =
        driver::metric_code(&a.get("metric").unwrap_or_else(|| "cos".into()))?;
    if !caps.metrics.iter().any(|m| m == metric_name) {
        return Err(format!("{} does not support the metric {metric_name}", caps.name).into());
    }
    let mut pj: Value = serde_json::from_str(&a.get("params").unwrap_or_else(|| "{}".into()))
        .map_err(|e| format!("--params is not JSON: {e}"))?;
    if !pj.is_object() {
        return Err("--params is a JSON object".into());
    }
    pj["capacity_hint"] = json!(n + ops);
    let label = a.get("label").unwrap_or_else(|| caps.name.clone());
    let fixed_effort: Option<f64> = match a.get("effort").as_deref() {
        None | Some("tune") => None,
        Some("auto") if caps.effort_auto => Some(0.0),
        Some("auto") => {
            return Err(
                format!("{} has no default effort (effort_auto is false)", caps.name).into(),
            );
        }
        Some(v) => Some(
            v.parse()
                .map_err(|_| "--effort is tune, auto, or a number")?,
        ),
    };
    let grid = match a.get("effort-grid") {
        Some(s) => driver::parse_grid(&s)?,
        None => caps.effort_grid.clone(),
    };
    let cpus_req = a.get("cpus");
    if let Some(c) = &cpus_req {
        memstat::pin_cpus(c)?;
    }

    let pool = Pool::open(&a.req("pool"))?;
    let bin = Bin::open(&a.req("pool"))?;
    let dim = pool.d;
    if n + ops > pool.rows && n + (ops as f64 * 0.72) as usize > pool.rows {
        return Err(format!(
            "the pool file holds {} rows: {n} to load and up to {ops} fresh vectors do not fit",
            pool.rows
        )
        .into());
    }
    check_ops(ops)?;
    let qs = read_queries(&a.req("queries"), 5000)?;
    if qs.first().is_none_or(|q| q.len() != dim) {
        return Err(format!("the query file has another dimension than the pool ({dim})").into());
    }
    if tune_n == 0 || qs.len() < NCK + tune_n {
        return Err("--tune-queries does not fit the query file".into());
    }
    let truth = read_truth(&a.req("truth"))?;
    if truth.len() != 11 {
        return Err(format!(
            "the truth file has {} checkpoints, 11 expected",
            truth.len()
        )
        .into());
    }
    let mut w = Workload::new(seed, n, 5000, &mix);
    let ids0: Vec<u64> = w.initial().iter().map(|(id, _)| *id as u64).collect();
    let tune: Vec<Vec<f32>> = qs[qs.len() - tune_n..].to_vec();
    let tune_truth = exact(&bin, &tune, &w.map, metric == 0);

    let sampler = Sampler::start();
    memstat::reset_hwm();
    let load1 = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let idx = Arc::new(adapter.open(dim as u32, metric, &pj.to_string(), threads)?);
    let t0 = Instant::now();
    idx.build(&ids0, pool.rows_from(0, n))?;
    let load_s = t0.elapsed().as_secs_f64();
    sampler.set_phase(1);
    let (effort, target_met, sweep) =
        driver::tune_effort(&idx, &tune, &tune_truth, fixed_effort, target, &grid)?;
    let score = |c: usize, live: usize| -> Res<Value> {
        let (r, mut lat) = recall_on(&idx, &qs[..NCK], &truth[c], effort, 3)?;
        Ok(
            json!({"ckpt": c, "live": live, "recall": r, "idle_p50_us": pct(&mut lat, 0.5), "idle_p99_us": pct(&mut lat, 0.99)}),
        )
    };
    let mut ck = vec![score(0, w.len())?];

    let gate = Gate::for_searchers(caps, search_threads);
    let inline_maint = caps.maintain && !caps.maintain_concurrent;
    let stop = Arc::new(AtomicBool::new(false));
    let maint_busy_us = Arc::new(AtomicU64::new(0));
    let maint_err = Arc::new(std::sync::Mutex::new(None::<String>));
    let maint_thread = (caps.maintain && caps.maintain_concurrent).then(|| {
        let (idx, stop2, busy, err) = (
            idx.clone(),
            stop.clone(),
            maint_busy_us.clone(),
            maint_err.clone(),
        );
        MaintThread::start(stop.clone(), move || {
            while !stop2.load(Relaxed) {
                let t = Instant::now();
                match idx.maintain(20_000) {
                    Ok(true) => {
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

    let ctx = Ctx {
        idx: &idx,
        gate,
        seen: Seen::new(n, ops),
        pool: &pool,
        qs: &qs,
        effort,
        top: grid.last().copied().unwrap_or(effort),
        searchers: search_threads,
        max_lag_s,
        stop: AtomicBool::new(false),
        aborted_at: AtomicU64::new(0),
        live: AtomicU64::new(n as u64),
    };
    let (mut quiet, mut beside) = (Lat::default(), Lat::default());
    let (mut w_beside, mut w_alone) = (Writes::default(), Writes::default());
    // what ran in a `beside` phase after the other side had finished
    let (mut s_tail, mut w_tail) = (Lat::default(), Writes::default());
    let mut probes = Probes::default();
    let (mut viol, mut aborted) = (0u64, 0usize);
    // of each side of the `beside` phases, the calls that started while the other side was at work
    let (mut s_started, mut w_started) = (0usize, 0usize);
    // calls done and seconds spent without the probes: searches quiet, searches beside, writes beside, writes alone
    let mut spent = [[0.0f64; 2]; 4];
    // CPU seconds of the whole process in the phases of each kind: quiet, beside, alone
    let mut cpu = [0.0f64; 3];
    sampler.set_phase(2);
    let started = Instant::now();
    for c in 1..=10usize {
        let (mut writes, mut searches) = (Vec::new(), Vec::new());
        for i in (c - 1) * (ops / 10) + 1..=c * (ops / 10) {
            match w.next_op() {
                Op::Search(qi) => searches.push((i, qi)),
                op => writes.push((i, op)),
            }
        }
        let odd = c % 2 == 1;
        let (first, second) = writes.split_at(writes.len() / 2);
        let (with, without) = if odd {
            (first, second)
        } else {
            (second, first)
        };
        // the searches that fit into the writes' time at the two rates, the same list quiet and beside
        let m = (with.len() as f64 * search_rate / write_rate) as usize;
        if m == 0 || searches.is_empty() {
            return Err(
                format!("--ops {ops}: a block holds no searches to run beside its writes").into(),
            );
        }
        let queries: Vec<(usize, usize)> = searches.iter().copied().cycle().take(m).collect();
        let order = if odd {
            [Phase::Quiet, Phase::Beside, Phase::Alone]
        } else {
            [Phase::Alone, Phase::Beside, Phase::Quiet]
        };
        let mut phases = Vec::new();
        for phase in order {
            let mut entry = json!({"phase": phase.name()});
            let cpu0 = cpu_s();
            match phase {
                Phase::Quiet => {
                    let ran = search_all(&ctx, &queries, search_rate, search_threads)?;
                    viol += ran.violations;
                    ran.samples.iter().for_each(|x| x.push(&mut quiet));
                    entry["search"] = tail(&ran.samples.iter().map(|x| x.sch).collect::<Vec<_>>());
                    spent[0][0] += ran.samples.len() as f64;
                    spent[0][1] += ran.seconds;
                }
                Phase::Beside => {
                    let (searched, wrote) = std::thread::scope(|s| {
                        let searchers =
                            s.spawn(|| search_all(&ctx, &queries, search_rate, search_threads));
                        let wrote = write_phase(
                            &ctx,
                            with,
                            write_rate,
                            &mut probes,
                            (inline_maint, &maint_busy_us),
                        );
                        if wrote.is_err() {
                            ctx.stop.store(true, SeqCst);
                        }
                        let searched = searchers
                            .join()
                            .map_err(|_| "the searching thread panicked".to_string())??;
                        Ok::<_, String>((searched, wrote.map_err(|e| e.to_string())?))
                    })?;
                    viol += searched.violations;
                    let (in_s, out_s) = searched.split(wrote.ended);
                    let (in_w, out_w) = wrote.split(searched.ended);
                    in_s.iter().for_each(|x| x.push(&mut beside));
                    out_s.iter().for_each(|x| x.push(&mut s_tail));
                    // `with` is in stream order, so an operation number finds its write
                    let op_of = |x: &Sample| with[with.partition_point(|w| w.0 < x.op)].1;
                    in_w.iter().for_each(|x| w_beside.push(op_of(x), x));
                    out_w.iter().for_each(|x| w_tail.push(op_of(x), x));
                    s_started += searched.started_beside(wrote.ended);
                    w_started += wrote.started_beside(searched.ended);
                    entry["search"] = tail(&in_s.iter().map(|x| x.sch).collect::<Vec<_>>());
                    entry["write"] = tail(&in_w.iter().map(|x| x.sch).collect::<Vec<_>>());
                    entry["search_tail_n"] = json!(out_s.len());
                    entry["write_tail_n"] = json!(out_w.len());
                    spent[1][0] += searched.samples.len() as f64;
                    spent[1][1] += searched.seconds;
                    spent[2][0] += wrote.samples.len() as f64;
                    spent[2][1] += wrote.seconds;
                }
                Phase::Alone => {
                    let ran = write_phase(
                        &ctx,
                        without,
                        write_rate,
                        &mut probes,
                        (inline_maint, &maint_busy_us),
                    )?;
                    for x in &ran.samples {
                        let op = without[without.partition_point(|w| w.0 < x.op)].1;
                        w_alone.push(op, x);
                    }
                    entry["write"] = tail(&ran.samples.iter().map(|x| x.sch).collect::<Vec<_>>());
                    spent[3][0] += ran.samples.len() as f64;
                    spent[3][1] += ran.seconds;
                }
            }
            cpu[match phase {
                Phase::Quiet => 0,
                Phase::Beside => 1,
                Phase::Alone => 2,
            }] += cpu_s() - cpu0;
            phases.push(entry);
            if ctx.stop.load(SeqCst) {
                aborted = ctx.aborted_at.load(SeqCst) as usize;
                break;
            }
        }
        if aborted > 0 {
            // the block that was cut short: its phases as far as they ran, and no recall (the writes of the block are not all applied)
            ck.push(json!({"ckpt": c, "op": aborted, "aborted": true, "phases": phases}));
            break;
        }
        let mut entry = score(c, w.len())?;
        entry["op"] = json!(c * (ops / 10));
        entry["phases"] = json!(phases);
        ck.push(entry);
    }
    let stream_s = started.elapsed().as_secs_f64();
    if let Some(m) = maint_thread {
        m.stop_and_join();
    }
    let maint_failed = maint_err.lock().unwrap().clone();
    let (r_anon, r_file, r_total) = sampler.peak(2);
    let recall_min = ck
        .iter()
        .filter_map(|c| c["recall"].as_f64())
        .fold(f64::MAX, f64::min);
    let slowest = [
        &quiet,
        &beside,
        &s_tail,
        &w_beside.all,
        &w_alone.all,
        &w_tail.all,
    ]
    .iter()
    .filter_map(|l| l.sch.iter().max().copied())
    .max()
    .unwrap_or(0);
    let p99 = pct(&mut beside.sch.clone(), 0.99);
    let verdict = maint_failed.is_none() && meets_limits(recall_min, p99, slowest, aborted > 0);
    let ratio = json!({
        "search_beside_over_quiet": over(&beside.sch, &quiet.sch),
        "write_beside_over_alone": over(&w_beside.all.sch, &w_alone.all.sch),
    });
    let share = |started: usize, all: usize| started as f64 / all.max(1) as f64;
    let overlap = json!({
        "search": share(s_started, beside.sch.len() + s_tail.sch.len()),
        "write": share(w_started, w_beside.all.sch.len() + w_tail.all.sch.len()),
    });
    let writes_done = w_beside.all.sch.len() + w_tail.all.sch.len() + w_alone.all.sch.len();
    let per_s = |k: usize| spent[k][0] / spent[k][1].max(1e-9);
    let mut line = json!({
        "arm": label, "kind": "beside", "adapter": caps.raw, "params": pj, "metric": metric_name,
        "search_beside_write": caps.search_beside_write,
        "lock": if ctx.gate.gated { "driver reader-writer lock" } else { "none" },
        "mix": mix, "search_rate": search_rate, "write_rate": write_rate, "n": n, "ops": ops, "seed": seed, "rep": rep, "threads": threads,
        "setting": effort, "effort_rule": if fixed_effort.is_some() { "fixed" } else { "least effort with tune recall@10 >= target, else within 0.002 of the best, at least 0.95 when the best is" },
        "target_met": target_met, "target": target, "tune_queries": tune_n, "load_s": load_s, "live_end": ctx.live.load(SeqCst),
        "stream_s": stream_s, "writes_done": writes_done, "aborted_at_op": aborted,
        "achieved_ops_s": {"search_quiet": per_s(0), "search_beside": per_s(1), "write_beside": per_s(2), "write_alone": per_s(3)},
        "violations_deleted_returned": viol, "probe_checked": probes.checked, "probe_not_found": probes.not_found,
        "probe_not_found_but_found_at_top_effort": probes.found_at_top,
        "search_quiet": as_json(&quiet.json()), "search_beside": as_json(&beside.json()),
        "write_beside": w_beside.json(), "write_alone": w_alone.json(), "ratio": ratio,
        "overlap": overlap, "search_beside_tail": as_json(&s_tail.json()), "write_beside_tail": w_tail.json(),
        "recall_min": recall_min, "meets_limits": verdict,
        "mem": {"peak_stream": {"anon_kib": r_anon, "file_kib": r_file, "total_kib": r_total}},
        "maintain": {"mode": if caps.maintain_concurrent {"thread"} else if caps.maintain {"inline"} else {"none"}, "busy_ms": maint_busy_us.load(Relaxed) / 1000, "error": maint_failed},
        "loadavg_start": load1.trim(), "loadavg_end": fs::read_to_string("/proc/loadavg").unwrap_or_default().trim(),
        "cpus_requested": cpus_req, "sweep": sweep, "checkpoints": ck, "pin": driver::PIN,
    });
    // without --extra-keys, the keys of a run with one searching thread are what they were before there could be more
    if search_threads > 1 || extra_keys {
        let wait_s = |l: &Lat| l.wait.iter().sum::<u64>() as f64 / 1e6;
        let search_lock = match (ctx.gate.gated, ctx.gate.exclusive) {
            (false, _) => "none",
            (true, _) if search_threads == 1 => "one searcher: never beside a write",
            (true, false) => "shared: searches run beside each other, never beside a write",
            (true, true) => "exclusive: one call at a time",
        };
        let more = json!({
            "search_threads": search_threads, "search_rate_total": search_rate * search_threads as f64,
            "search_lock": search_lock, "effort_grid": grid,
            "write_behind_beside": behind(&w_beside.all.us, &w_beside.all.sch),
            "write_behind_alone": behind(&w_alone.all.us, &w_alone.all.sch),
            "lock_wait_s": {
                "search_quiet": wait_s(&quiet), "search_beside": wait_s(&beside),
                "write_beside": wait_s(&w_beside.all), "write_alone": wait_s(&w_alone.all),
            },
            "cpu_s": {"quiet": cpu[0], "beside": cpu[1], "alone": cpu[2]},
        });
        if let (Value::Object(line), Value::Object(more)) = (&mut line, more) {
            line.extend(more);
        }
    }
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(a.req("out"))?;
    writeln!(f, "{line}")?;
    let ms = |l: &Lat, p: f64| pct(&mut l.sch.clone(), p) as f64 / 1000.0;
    let (s_over, w_over) = (
        overlap["search"].as_f64().unwrap_or(0.0),
        overlap["write"].as_f64().unwrap_or(0.0),
    );
    println!(
        "{label} n={n} rep={rep}: effort {effort}, recall min {recall_min:.3}, {}, search p50/p99/max {:.2}/{:.2}/{:.2} ms quiet, {:.2}/{:.2}/{:.2} ms beside writes, write p99 {:.2} ms alone, {:.2} ms beside searches, overlap {s_over:.2} of searches and {w_over:.2} of writes, deleted returned {viol}, not found {}, meets limits: {verdict}",
        if ctx.gate.gated {
            "driver lock"
        } else {
            "no driver lock"
        },
        ms(&quiet, 0.5),
        ms(&quiet, 0.99),
        ms(&quiet, 1.0),
        ms(&beside, 0.5),
        ms(&beside, 0.99),
        ms(&beside, 1.0),
        ms(&w_alone.all, 0.99),
        ms(&w_beside.all, 0.99),
        probes.not_found,
    );
    if search_threads > 1 {
        println!(
            "{label}: {search_threads} searching threads, {:.1} searches/s quiet, {:.1} beside writes",
            per_s(0),
            per_s(1)
        );
    }
    drop(sampler);
    if let Some(e) = maint_failed {
        return Err(format!("bk_maintain failed during the stream: {e}").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(name: &str, claims: bool) -> Caps {
        Caps {
            raw: Value::Null,
            name: name.into(),
            metrics: vec!["l2".into()],
            native_update: false,
            maintain: false,
            maintain_concurrent: false,
            persist: false,
            borrows_vectors: false,
            add_before_build: true,
            search_beside_write: claims,
            effort_auto: false,
            effort_grid: vec![1.0],
        }
    }

    #[test]
    fn searches_share_the_lock_only_where_the_library_allows_it() {
        // one searcher: as before, whatever the adapter
        assert!(!Gate::new(&caps("faiss", false)).exclusive);
        let faiss = Gate::for_searchers(&caps("faiss", false), 4);
        assert!(faiss.gated && faiss.exclusive);
        let first = faiss.search();
        assert!(faiss.lock.try_read().is_err());
        drop(first);
        let rabitq = Gate::for_searchers(&caps("rabitqlib", false), 4);
        assert!(rabitq.gated && !rabitq.exclusive);
        let (_a, _b) = (rabitq.search(), rabitq.search());
        assert!(rabitq.lock.try_write().is_err());
        let claims = Gate::for_searchers(&caps("tiervec", true), 4);
        assert!(!claims.gated && !claims.exclusive && claims.search().is_none());
    }

    #[test]
    fn every_searcher_is_told_of_a_probe_it_waited_for() {
        let gate = Gate::new(&caps("faiss", false));
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        gate.held().extend([(at(10), at(20)), (at(40), at(50))]);
        // a later wait, then an earlier one of another thread: the first probe is still known
        assert_eq!(gate.probed(at(45), at(60)), Duration::from_millis(5));
        assert_eq!(gate.probed(at(15), at(45)), Duration::from_millis(10));
    }
}
