//! `beside`: searches at the same time as writes (humemai/tiervec#800). The stream, the truth files and the effort rule are those of `run`;
//! its searches and its writes are taken apart and given to two threads with their own schedules. Each of the ten checkpoint blocks has
//! three phases on the same index:
//!   quiet   the searches of the block, the writes stopped
//!   beside  the same searches while half of the block's writes run
//!   alone   the other half of the writes, no searches (so the writers have a figure without searches too)
//! Odd blocks run quiet, beside, alone; even blocks run alone, beside, quiet, so that no kind of phase sees a larger index on average.
//! Recall is scored after each block, with nothing running.
use crate::Args;
use crate::driver::{self, MaintThread, Pool, as_json, recall_on, scored_ids};
use crate::ffi::{Adapter, Caps, Index};
use crate::memstat::{self, Sampler};
use bakeoff_stream::Res;
use bakeoff_stream::data::{Bin, K, NCK, Op, Workload, check_ops, exact, read_queries, read_truth};
use bakeoff_stream::pace::Pacer;
use bakeoff_stream::score::{Lat, meets_limits, pct};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

/// What the driver holds around the calls of one handle when the adapter may not be called from two threads at once: a reader-writer
/// lock, searches as readers and writes as writers, as a database would do it. An adapter that claims "search_beside_write" gets no lock,
/// unless its maintenance must not run beside a call: then the lock keeps the searches out of it.
pub(crate) struct Gate {
    lock: RwLock<()>,
    pub gated: bool,
    /// nanoseconds the lock was held for probes, which are not part of the measure
    probe_ns: AtomicU64,
}
impl Gate {
    pub fn new(caps: &Caps) -> Gate {
        Gate {
            lock: RwLock::new(()),
            gated: !caps.search_beside_write || (caps.maintain && !caps.maintain_concurrent),
            probe_ns: AtomicU64::new(0),
        }
    }
    pub fn search(&self) -> Option<RwLockReadGuard<'_, ()>> {
        self.gated
            .then(|| self.lock.read().unwrap_or_else(|e| e.into_inner()))
    }
    pub fn write(&self) -> Option<RwLockWriteGuard<'_, ()>> {
        self.gated
            .then(|| self.lock.write().unwrap_or_else(|e| e.into_inner()))
    }
    /// An untimed search from the writing thread. Under the lock it takes the writer's side (the adapter may not take two searches at
    /// once), and what a measured search waits for it is taken out of its latency.
    pub fn probe<T>(&self, f: impl FnOnce() -> T) -> T {
        let _g = self.write();
        let t = Instant::now();
        let r = f();
        if self.gated {
            self.probe_ns
                .fetch_add(t.elapsed().as_nanos() as u64, SeqCst);
        }
        r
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
    max_lag_s: f64,
    stop: AtomicBool,
}

/// Searches `queries` at `rate` on the calling thread. Returns the violations.
fn search_phase(c: &Ctx, queries: &[usize], rate: f64, lat: &mut Lat) -> Res<u64> {
    let mut viol = 0;
    let mut pace = Pacer::start(rate);
    for (j, &qi) in queries.iter().enumerate() {
        if c.stop.load(SeqCst) {
            break;
        }
        pace.wait_for(j + 1);
        let probed = c.gate.probe_ns.load(SeqCst);
        let t = Instant::now();
        let guard = c.gate.search();
        let mut wait = t.elapsed().as_micros() as u64;
        let before = c.seen.deletes.load(SeqCst);
        let (ids, _) = c.idx.search(&c.qs[qi], K, c.effort)?;
        let mut us = t.elapsed().as_micros() as u64;
        let mut sch = pace.latency_us(us);
        drop(guard);
        viol += c.seen.violations(&ids, before);
        // the driver's own probe is not the library's doing
        let probe = ((c.gate.probe_ns.load(SeqCst) - probed) / 1000).min(wait);
        (wait, us, sch) = (wait - probe, us - probe, sch.saturating_sub(probe));
        lat.push(us, sch, j + 1, wait, 0);
        if sch as f64 > c.max_lag_s * 1e6 {
            c.stop.store(true, SeqCst);
        }
    }
    Ok(viol)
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
    lat: &mut Writes,
    probes: &mut Probes,
    maint: (bool, &AtomicU64),
) -> Res<()> {
    let caps = c.idx.caps();
    let top = caps.effort_grid.last().copied().unwrap_or(c.effort);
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
        drop(guard);
        let class = match op {
            Op::Add(..) => &mut lat.add,
            Op::Update(..) => &mut lat.update,
            _ => &mut lat.delete,
        };
        class.push(us, sch, i, wait, 0);
        lat.all.push(us, sch, i, wait, 0);
        if sch as f64 > c.max_lag_s * 1e6 {
            c.stop.store(true, SeqCst);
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
                if found(top)? {
                    probes.found_at_top += 1;
                }
            }
            pace.untimed(u.elapsed());
        }
    }
    Ok(())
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
        driver::tune_effort(&idx, &tune, &tune_truth, fixed_effort, target)?;
    let score = |c: usize, live: usize| -> Res<Value> {
        let (r, mut lat) = recall_on(&idx, &qs[..NCK], &truth[c], effort, 3)?;
        Ok(
            json!({"ckpt": c, "live": live, "recall": r, "idle_p50_us": pct(&mut lat, 0.5), "idle_p99_us": pct(&mut lat, 0.99)}),
        )
    };
    let mut ck = vec![score(0, w.len())?];

    let gate = Gate::new(caps);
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
        max_lag_s,
        stop: AtomicBool::new(false),
    };
    let (mut quiet, mut beside) = (Lat::default(), Lat::default());
    let (mut w_beside, mut w_alone) = (Writes::default(), Writes::default());
    let mut probes = Probes::default();
    let (mut viol, mut aborted) = (0u64, 0usize);
    // searches done and seconds spent, per kind of phase with searches; writes and seconds, per kind with writes
    let mut spent = [[0.0f64; 2]; 4];
    sampler.set_phase(2);
    let started = Instant::now();
    for c in 1..=10usize {
        let (mut writes, mut searches) = (Vec::new(), Vec::new());
        for i in (c - 1) * (ops / 10) + 1..=c * (ops / 10) {
            match w.next_op() {
                Op::Search(qi) => searches.push(qi),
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
        let queries: Vec<usize> = searches.iter().copied().cycle().take(m).collect();
        let order = if odd {
            [Phase::Quiet, Phase::Beside, Phase::Alone]
        } else {
            [Phase::Alone, Phase::Beside, Phase::Quiet]
        };
        let mut phases = Vec::new();
        for phase in order {
            let t = Instant::now();
            let mut entry = json!({"phase": phase.name()});
            match phase {
                Phase::Quiet => {
                    let at = quiet.sch.len();
                    viol += std::thread::scope(|s| {
                        s.spawn(|| {
                            search_phase(&ctx, &queries, search_rate, &mut quiet)
                                .map_err(|e| e.to_string())
                        })
                        .join()
                        .map_err(|_| "the searching thread panicked".to_string())?
                    })?;
                    entry["search"] = tail(&quiet.sch[at..]);
                    spent[0][0] += (quiet.sch.len() - at) as f64;
                    spent[0][1] += t.elapsed().as_secs_f64();
                }
                Phase::Beside => {
                    let (s_at, w_at) = (beside.sch.len(), w_beside.all.sch.len());
                    viol += std::thread::scope(|s| {
                        let searcher = s.spawn(|| {
                            let r = search_phase(&ctx, &queries, search_rate, &mut beside)
                                .map_err(|e| e.to_string());
                            if r.is_err() {
                                ctx.stop.store(true, SeqCst);
                            }
                            (r, t.elapsed().as_secs_f64())
                        });
                        let wrote = write_phase(
                            &ctx,
                            with,
                            write_rate,
                            &mut w_beside,
                            &mut probes,
                            (inline_maint, &maint_busy_us),
                        );
                        if wrote.is_err() {
                            ctx.stop.store(true, SeqCst);
                        }
                        let write_s = t.elapsed().as_secs_f64();
                        let (found, search_s) = searcher
                            .join()
                            .map_err(|_| "the searching thread panicked".to_string())?;
                        spent[1][1] += search_s;
                        spent[2][1] += write_s;
                        wrote.map_err(|e| e.to_string())?;
                        found
                    })?;
                    entry["search"] = tail(&beside.sch[s_at..]);
                    entry["write"] = tail(&w_beside.all.sch[w_at..]);
                    spent[1][0] += (beside.sch.len() - s_at) as f64;
                    spent[2][0] += (w_beside.all.sch.len() - w_at) as f64;
                }
                Phase::Alone => {
                    let at = w_alone.all.sch.len();
                    write_phase(
                        &ctx,
                        without,
                        write_rate,
                        &mut w_alone,
                        &mut probes,
                        (inline_maint, &maint_busy_us),
                    )?;
                    entry["write"] = tail(&w_alone.all.sch[at..]);
                    spent[3][0] += (w_alone.all.sch.len() - at) as f64;
                    spent[3][1] += t.elapsed().as_secs_f64();
                }
            }
            phases.push(entry);
            if ctx.stop.load(SeqCst) {
                aborted = c * (ops / 10);
                break;
            }
        }
        if aborted > 0 {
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
    let slowest = [&quiet, &beside, &w_beside.all, &w_alone.all]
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
    let per_s = |k: usize| spent[k][0] / spent[k][1].max(1e-9);
    let line = json!({
        "arm": label, "kind": "beside", "adapter": caps.raw, "params": pj, "metric": metric_name,
        "search_beside_write": caps.search_beside_write,
        "lock": if ctx.gate.gated { "driver reader-writer lock" } else { "none" },
        "mix": mix, "search_rate": search_rate, "write_rate": write_rate, "n": n, "ops": ops, "seed": seed, "rep": rep, "threads": threads,
        "setting": effort, "effort_rule": if fixed_effort.is_some() { "fixed" } else { "least effort with tune recall@10 >= target" },
        "target_met": target_met, "target": target, "tune_queries": tune_n, "load_s": load_s, "live_end": w.len(),
        "stream_s": stream_s, "writes_done": w_beside.all.sch.len() + w_alone.all.sch.len(), "aborted_at_op": aborted,
        "achieved_ops_s": {"search_quiet": per_s(0), "search_beside": per_s(1), "write_beside": per_s(2), "write_alone": per_s(3)},
        "violations_deleted_returned": viol, "probe_checked": probes.checked, "probe_not_found": probes.not_found,
        "probe_not_found_but_found_at_top_effort": probes.found_at_top,
        "search_quiet": as_json(&quiet.json()), "search_beside": as_json(&beside.json()),
        "write_beside": w_beside.json(), "write_alone": w_alone.json(), "ratio": ratio,
        "recall_min": recall_min, "meets_limits": verdict,
        "mem": {"peak_stream": {"anon_kib": r_anon, "file_kib": r_file, "total_kib": r_total}},
        "maintain": {"mode": if caps.maintain_concurrent {"thread"} else if caps.maintain {"inline"} else {"none"}, "busy_ms": maint_busy_us.load(Relaxed) / 1000, "error": maint_failed},
        "loadavg_start": load1.trim(), "loadavg_end": fs::read_to_string("/proc/loadavg").unwrap_or_default().trim(),
        "cpus_requested": cpus_req, "sweep": sweep, "checkpoints": ck, "pin": driver::PIN,
    });
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(a.req("out"))?;
    writeln!(f, "{line}")?;
    let ms = |l: &Lat, p: f64| pct(&mut l.sch.clone(), p) as f64 / 1000.0;
    println!(
        "{label} n={n} rep={rep}: effort {effort}, recall min {recall_min:.3}, {}, search p50/p99/max {:.2}/{:.2}/{:.2} ms quiet, {:.2}/{:.2}/{:.2} ms beside writes, write p99 {:.2} ms alone, {:.2} ms beside searches, deleted returned {viol}, not found {}, meets limits: {verdict}",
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
    drop(sampler);
    if let Some(e) = maint_failed {
        return Err(format!("bk_maintain failed during the stream: {e}").into());
    }
    Ok(())
}
