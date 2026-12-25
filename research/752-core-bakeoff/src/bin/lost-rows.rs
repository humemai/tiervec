//! `lost-rows`: how many live rows of an index can no search find (humemai/tiervec#752). An untimed step beside `bakeoff run`: the same load,
//! the same stream at the same pace with `bk_maintain` as `run` calls it, and two sweeps, after the load and after the stream and its drain.
//! A sweep searches every live row with its own vector at the run's effort (`--effort`, the `setting` of a result line of `run`); a row that is
//! not in its own top 10 there is searched again for the top 100 at effort 2,000, and a row still missing at `--exhaustive-effort` (default
//! 20,000, a fifth of 100,000 rows). The same rule for every library: FAISS's graph search takes seconds a query at 200,000 (its candidate list
//! is scanned linearly), so 20,000 is the effort that all can pay. It is then confirmed: `--confirm` (default 20) of the rows not found, spread
//! evenly over their ids, are searched once more at 200,000, and the record says how many of them turned up. Above 0, the count is an upper
//! bound.
//!
//! `lost-rows --adapter SO --pool P --queries Q --n N --ops O [--settle-ops S] --seed S --mix aging --params JSON --effort E --out FILE`, with
//! the options of `run` for the metric, the threads, the rate, and the row and query ranges. One JSON line is appended to `--out`.
//! It shares the driver's modules and changes none of them.
#![allow(dead_code)]
#![recursion_limit = "512"]
#[path = "../callstats.rs"]
mod callstats;
#[path = "../driver.rs"]
mod driver;
#[path = "../ffi.rs"]
mod ffi;
#[path = "../maint.rs"]
mod maint;
#[path = "../memstat.rs"]
mod memstat;
#[path = "../truth.rs"]
mod truth;

use bakeoff_stream::Res;
use bakeoff_stream::aging::{Aging, AgingSpec};
use bakeoff_stream::data::{K, Op, Workload, read_queries};
use bakeoff_stream::pace::Pacer;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Args(Vec<(String, String)>);
impl Args {
    pub fn get(&self, k: &str) -> Option<String> {
        self.0.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone())
    }
    pub fn req(&self, k: &str) -> String {
        self.get(k)
            .unwrap_or_else(|| die(&format!("--{k} is required")))
    }
    pub fn num<T: std::str::FromStr>(&self, k: &str, d: Option<T>) -> T {
        match self.get(k) {
            Some(v) => v
                .parse()
                .unwrap_or_else(|_| die(&format!("--{k}: not a number"))),
            None => d.unwrap_or_else(|| die(&format!("--{k} is required"))),
        }
    }
}
pub fn die(m: &str) -> ! {
    eprintln!("error: {m}");
    std::process::exit(2)
}

const SCREEN_EFFORT: f64 = 2000.0;
const EXHAUSTIVE_EFFORT: f64 = 20_000.0;
const CONFIRM_EFFORT: f64 = 200_000.0;
const CONFIRM_ROWS: usize = 20;
const EXHAUSTIVE_K: usize = 100;

/// Every live row searched with its own vector. Returns the record and the (id, pool row) pairs that the exhaustive search did not find.
fn sweep(
    idx: &ffi::Index,
    pool: &driver::Pool,
    live: impl Iterator<Item = (u32, usize)>,
    effort: f64,
    (exhaustive, confirm): (f64, usize),
) -> Res<(Value, HashSet<(u32, usize)>)> {
    let t = Instant::now();
    let mut rows: Vec<(u32, usize)> = live.collect();
    rows.sort_unstable();
    let (mut missed, mut lost) = (0u64, HashSet::new());
    for &(id, pi) in &rows {
        let q = pool.row(pi);
        if idx.search(q, K, effort)?.0.contains(&(id as u64)) {
            continue;
        }
        missed += 1;
        let has =
            |e: f64| -> Res<bool> { Ok(idx.search(q, EXHAUSTIVE_K, e)?.0.contains(&(id as u64))) };
        if !has(SCREEN_EFFORT.min(exhaustive))? && !has(exhaustive)? {
            lost.insert((id, pi));
        }
    }
    let mut ids: Vec<u32> = lost.iter().map(|x| x.0).collect();
    ids.sort_unstable();
    let missing: Vec<(u32, usize)> = rows.iter().filter(|x| lost.contains(x)).copied().collect();
    let take = confirm.min(missing.len());
    let checked: Vec<(u32, usize)> = (0..take)
        .map(|i| missing[i * missing.len() / take])
        .collect();
    let mut turned_up = 0u64;
    for &(id, pi) in &checked {
        let (got, _) = idx.search(pool.row(pi), EXHAUSTIVE_K, CONFIRM_EFFORT)?;
        turned_up += got.contains(&(id as u64)) as u64;
    }
    let record = json!({"live_rows": rows.len(), "not_in_own_top10": missed, "not_found_exhaustively": lost.len(), "not_found_ids": ids,
        "exhaustive_effort": exhaustive, "confirmed_at_200000": checked.len(), "found_at_200000_after_all": turned_up,
        "sweep_s": t.elapsed().as_secs_f64()});
    eprintln!(
        "sweep: {} live rows, {missed} not in their own top 10, {} not found exhaustively",
        rows.len(),
        lost.len()
    );
    Ok((record, lost))
}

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
    fn live(&self) -> impl Iterator<Item = (u32, usize)> + '_ {
        let map = match self {
            Stream::Std(w) => &w.map,
            Stream::Age(w) => &w.map,
        };
        map.iter().map(|(a, b)| (*a, *b))
    }
}

fn run(a: &Args) -> Res<()> {
    let adapter = ffi::Adapter::load(&a.req("adapter"))?;
    let caps = &adapter.caps;
    let mix = a.req("mix");
    let stream = truth::Stream::from_args(a, &mix)?;
    let (n, ops, seed) = (stream.n, stream.ops, stream.seed);
    let aging = mix == "aging";
    let rate: f64 = a.num("rate", Some(if aging { 300.0 } else { 200.0 }));
    let threads: u32 = a.num("threads", Some(3));
    let effort: f64 = a.num("effort", None);
    let deep = (
        a.num("exhaustive-effort", Some(EXHAUSTIVE_EFFORT)),
        a.num("confirm", Some(CONFIRM_ROWS)),
    );
    let ranges = truth::Ranges::from_args(a)?;
    let (metric, _) = driver::metric_code(&a.get("metric").unwrap_or_else(|| "cos".into()))?;
    let params = a.get("params").unwrap_or_else(|| "{}".into());
    let mut pj: Value =
        serde_json::from_str(&params).map_err(|e| format!("--params is not JSON: {e}"))?;
    if !pj.is_object() {
        return Err("--params is a JSON object".into());
    }
    pj["capacity_hint"] = json!(truth::capacity_hint(stream.peak_live()));
    // the rows stay mapped to the end: an adapter that borrows vectors keeps pointers into them
    let pool = driver::Pool::open_from(&a.req("pool"), ranges.first_row)?;
    let qs = read_queries(&a.req("queries"), 5000)?;
    let asked = ranges.stream_queries();
    let spec = stream.aging();
    let mut w = match spec {
        Some(s) => Stream::Age(Box::new(Aging::new(s, Aging::layout(s).ordered))),
        None => Stream::Std(Workload::new(seed, n, 5000, &mix)),
    };

    let idx = Arc::new(adapter.open(pool.d as u32, metric, &pj.to_string(), threads)?);
    let ids: Vec<u64> = (1..=n as u64).collect();
    idx.build(&ids, pool.rows_from(0, n))?;
    maint::Maint::wait_idle(&idx, Duration::from_secs(60));
    let (load, lost_at_load) = sweep(&idx, &pool, w.live(), effort, deep)?;

    let mut maint = maint::Maint::start(idx.clone());
    let burst = AgingSpec {
        n,
        ops,
        settle_ops: 1,
        seed,
    };
    let (mut burst_t0, mut skipped, mut max_lag_us) = (None::<Instant>, 0usize, 0u64);
    let mut pace = Pacer::start(rate);
    for i in 1..=ops {
        let op = w.next_op();
        let in_burst = aging && burst.in_burst(i);
        if in_burst {
            burst_t0.get_or_insert_with(Instant::now);
            skipped += 1;
        } else {
            pace.wait_for(i - skipped);
        }
        let t = Instant::now();
        match op {
            Op::Search(qi) => {
                idx.search(&qs[asked[qi % asked.len()]], K, effort)?;
            }
            Op::Add(id, pi) => idx.add(id as u64, pool.row(pi))?,
            Op::Update(id, pi) => {
                if caps.native_update {
                    idx.update(id as u64, pool.row(pi))?;
                } else {
                    idx.remove(id as u64)?;
                    idx.add(id as u64, pool.row(pi))?;
                }
            }
            Op::Delete(id) => idx.remove(id as u64)?,
        }
        if !matches!(op, Op::Search(_)) && !maint.inline_after_write() {
            return Err(
                format!("bk_maintain failed: {}", maint.error().unwrap_or_default()).into(),
            );
        }
        if in_burst {
            if skipped == burst.burst_len() {
                pace.untimed(burst_t0.take().map_or(Duration::ZERO, |t| t.elapsed()));
            }
        } else {
            max_lag_us = max_lag_us.max(pace.latency_us(t.elapsed().as_micros() as u64));
        }
    }
    let drain = maint.drain(Duration::from_secs_f64(a.num("max-drain-s", Some(1800.0))));
    if let Some(e) = maint.error() {
        return Err(format!("bk_maintain failed: {e}").into());
    }
    let (end, lost_at_end) = sweep(&idx, &pool, w.live(), effort, deep)?;
    let line = json!({
        "label": a.get("label").unwrap_or_else(|| caps.name.clone()), "adapter": caps.raw, "params": pj, "mix": mix, "n": n, "ops": ops, "seed": seed,
        "rate": rate, "threads": threads, "effort": effort, "stream_max_lag_us": max_lag_us, "drain_complete": drain.complete,
        "after_load": load, "end": end,
        "lost_at_load_and_still_lost_at_end": lost_at_end.intersection(&lost_at_load).count(),
    });
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(a.req("out"))?;
    writeln!(f, "{line}")?;
    Ok(())
}

fn main() {
    let v: Vec<String> = std::env::args().skip(1).collect();
    if v.is_empty() || !v.len().is_multiple_of(2) {
        die("usage: lost-rows --key value ... (see the top of src/bin/lost-rows.rs)");
    }
    let a = Args(
        v.chunks(2)
            .map(|c| (c[0].trim_start_matches("--").to_string(), c[1].clone()))
            .collect(),
    );
    if let Err(e) = run(&a) {
        eprintln!("FAILED: {e}");
        std::process::exit(1);
    }
}
