//! `filtered`: search with a filter (humemai/tiervec#800). The stream of `run`, with every row owned by one user and every search asking
//! for the ten nearest rows of one user (`bakeoff_stream::filter`: who owns what, and the exact answers, from `gen --layout`). The sizes of
//! user (0.1, 1, 10 and 50 percent of the rows) take turns, and each gets its own search effort, chosen by the rule of `run`.
//!
//! An adapter with `bk_search_filtered` uses its library's own filter. Without it, or with `--filter post`, the driver asks `bk_search` for
//! twice as many rows as hold ten of the user's on average (40 at 50 percent, 20,000 at 0.1 percent; never more than there are), and keeps
//! the user's. The result line says which of the two it was.
use crate::Args;
use crate::callstats;
use crate::driver::{MaintThread, Pool, as_json, metric_code, scored_ids};
use crate::ffi::{Adapter, Index};
use crate::memstat::{self, Sampler};
use bakeoff_stream::Res;
use bakeoff_stream::data::{Bin, K, NCK, Op, Workload, check_ops, read_queries};
use bakeoff_stream::filter::{
    Answers, FilterSpec, SIZES, Spread, exact_filtered, read_truth_filter, size_of_tag, user_of,
    users_of,
};
use bakeoff_stream::pace::Pacer;
use bakeoff_stream::score::{Lat, choose_effort, meets_limits, pct};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Efforts tried after an adapter's own grid, the same for every library: a selective filter can need a much wider search than an
/// unfiltered one, and what that costs shows as latency. The steps are as fine as those of the adapters' grids, which end between 640 and 2048,
/// so that a library whose grid ends early is not sent to a much larger effort than it needs. `run` and `beside` keep the adapter's grid.
const WIDE_EFFORTS: [f64; 9] = [
    1024.0, 1536.0, 2048.0, 3072.0, 4096.0, 6144.0, 8192.0, 12288.0, 16384.0,
];

fn effort_grid(own: &[f64]) -> Vec<f64> {
    let last = own.last().copied().unwrap_or(0.0);
    own.iter()
        .copied()
        .chain(WIDE_EFFORTS.into_iter().filter(|e| *e > last))
        .collect()
}

/// What the driver knows of the rows: the owner of every id, which ids are live, and how many each tag has.
struct Rows {
    tags: Vec<u32>,
    live: Vec<bool>,
    held: Vec<usize>,
    total: usize,
}
impl Rows {
    fn new(tags: Vec<u32>) -> Rows {
        let n = tags.len();
        let top = users_of(SIZES.len() - 1).end as usize;
        Rows {
            tags,
            live: vec![false; n],
            held: vec![0; top],
            total: 0,
        }
    }
    fn set(&mut self, id: u32, live: bool) {
        let i = id as usize;
        if self.live[i] != live {
            self.live[i] = live;
            let t = self.tags[i] as usize;
            if live {
                self.held[t] += 1;
                self.total += 1;
            } else {
                self.held[t] -= 1;
                self.total -= 1;
            }
        }
    }
    fn is_live(&self, id: u64) -> bool {
        usize::try_from(id)
            .ok()
            .and_then(|i| self.live.get(i))
            .is_some_and(|l| *l)
    }
}

/// Rows that a filtered search must not return.
#[derive(Default)]
struct Violations {
    other_user: u64,
    deleted: u64,
    repeated: u64,
}
impl Violations {
    fn count(&mut self, ids: &[u64], user: u32, rows: &Rows) {
        let mut seen = std::collections::HashSet::new();
        for id in ids {
            if !seen.insert(*id) {
                self.repeated += 1;
            } else if !rows.is_live(*id) {
                self.deleted += 1;
            } else if rows.tags[*id as usize] != user {
                self.other_user += 1;
            }
        }
    }
}

struct Searcher<'a> {
    idx: &'a Index,
    native: bool,
}
impl Searcher<'_> {
    /// The rows that the driver asks `bk_search` for when it filters itself.
    fn fetch(size: usize, rows: &Rows) -> usize {
        (2 * K * 1000)
            .div_ceil(SIZES[size].0)
            .min(rows.total)
            .max(K)
    }
    /// The nearest rows of `user`. With the library's filter the result is what the adapter returned, so that a wrong row is seen.
    fn search(&self, q: &[f32], user: u32, size: usize, effort: f64, rows: &Rows) -> Res<Vec<u64>> {
        if self.native {
            return Ok(self.idx.search_filtered(q, K, effort, user)?);
        }
        let (ids, _) = self.idx.search(q, Self::fetch(size, rows), effort)?;
        Ok(ids
            .into_iter()
            // a row that is not live stays in, to be counted
            .filter(|id| !rows.is_live(*id) || rows.tags[*id as usize] == user)
            .take(K)
            .collect())
    }
}

/// Recall@10 over queries whose users may have fewer than ten rows: the hits over the size of the exact answers.
fn recall_of(got: &[Vec<u64>], truth: &[Vec<u32>]) -> f64 {
    let (mut hit, mut all) = (0usize, 0usize);
    for (g, t) in got.iter().zip(truth) {
        hit += scored_ids(g).iter().filter(|id| t.contains(id)).count();
        all += t.len();
    }
    if all == 0 {
        1.0
    } else {
        hit as f64 / all as f64
    }
}

/// How often a user with ten rows or more was given fewer than ten.
#[derive(Default, Clone, Copy)]
struct Short {
    asked: u64,
    short: u64,
}
impl Short {
    fn count(&mut self, returned: usize, held: usize) {
        if held >= K {
            self.asked += 1;
            self.short += u64::from(returned < K);
        }
    }
}

struct Scored {
    recall: f64,
    lat: Vec<u64>,
}

/// The queries `qs` of one size, `passes` times; the last passes are timed, the last one is scored and, with `seen`, judged.
#[allow(clippy::too_many_arguments)]
fn score(
    s: &Searcher,
    qs: &[Vec<f32>],
    truth: &[Vec<u32>],
    size: usize,
    effort: f64,
    passes: usize,
    rows: &Rows,
    mut seen: Option<(&mut Violations, &mut Short)>,
) -> Res<Scored> {
    let mut lat = Vec::new();
    let mut got = Vec::new();
    for pass in 0..passes {
        got.clear();
        for (i, q) in qs.iter().enumerate() {
            let user = user_of(size, i);
            let t = Instant::now();
            let ids = s.search(q, user, size, effort, rows)?;
            if pass > 0 || passes == 1 {
                lat.push(t.elapsed().as_micros() as u64);
            }
            if pass + 1 == passes
                && let Some((v, short)) = seen.as_mut()
            {
                v.count(&ids, user, rows);
                short.count(ids.len(), rows.held[user as usize]);
            }
            got.push(ids);
        }
    }
    Ok(Scored {
        recall: recall_of(&got, truth),
        lat,
    })
}

/// One size of user over the run.
#[derive(Default)]
struct Size {
    effort: f64,
    target_met: bool,
    sweep: Vec<Value>,
    lat: Lat,
    short: Short,
    recall_min: f64,
    checkpoints: Vec<Value>,
}

#[allow(clippy::too_many_arguments)]
fn checkpoint(
    s: &Searcher,
    sizes: &mut [Size],
    qs: &[Vec<f32>],
    truth: &Answers,
    (c, op): (usize, usize),
    rows: &Rows,
    v: &mut Violations,
) -> Res<()> {
    for (z, size) in sizes.iter_mut().enumerate() {
        let seen = Some((&mut *v, &mut size.short));
        let mut r = score(s, qs, &truth[z], z, size.effort, 3, rows, seen)?;
        size.recall_min = size.recall_min.min(r.recall);
        let held: Vec<usize> = users_of(z).map(|u| rows.held[u as usize]).collect();
        size.checkpoints.push(json!({
            "ckpt": c, "op": op, "recall": r.recall, "idle_p50_us": pct(&mut r.lat, 0.5), "idle_p99_us": pct(&mut r.lat, 0.99),
            "rows_of_a_user_min": held.iter().min(), "rows_of_a_user_max": held.iter().max(),
        }));
    }
    Ok(())
}

pub fn filtered_cmd(a: &Args) -> Res<()> {
    let adapter = Adapter::load(&a.req("adapter"))?;
    let caps = &adapter.caps;
    let (n, ops): (usize, usize) = (a.num("n", None), a.num("ops", None));
    let (seed, rep): (u64, usize) = (a.num("seed", Some(1)), a.num("rep", Some(1)));
    let target: f64 = a.num("target", Some(0.97));
    let mix = a.req("mix");
    let rate: f64 = a.num("rate", Some(200.0));
    let max_lag_s: f64 = a.num("max-lag-s", Some(30.0));
    let threads: u32 = a.num("threads", Some(3));
    let tune_n: usize = a.num("tune-queries", Some(1000));
    let (metric, metric_name) = metric_code(&a.get("metric").unwrap_or_else(|| "cos".into()))?;
    if !caps.metrics.iter().any(|m| m == metric_name) {
        return Err(format!("{} does not support the metric {metric_name}", caps.name).into());
    }
    let spread = Spread::parse(&a.req("layout"))?;
    let native = match a.get("filter").as_deref() {
        None => adapter.tagged.is_some(),
        Some("native") if adapter.tagged.is_some() => true,
        Some("native") => return Err(format!("{} has no filtered search", caps.name).into()),
        Some("post") => false,
        _ => return Err("--filter is native or post".into()),
    };
    let fixed_effort: Option<f64> = match a.get("effort").as_deref() {
        None | Some("tune") => None,
        Some(v) => Some(v.parse().map_err(|_| "--effort is tune or a number")?),
    };
    let params = a.get("params").unwrap_or_else(|| "{}".into());
    let mut pj: Value =
        serde_json::from_str(&params).map_err(|e| format!("--params is not JSON: {e}"))?;
    if !pj.is_object() {
        return Err("--params is a JSON object".into());
    }
    let stream = crate::truth::Stream {
        reuse_after: 0,
        held: 0,
        n,
        ops,
        seed,
        mix: mix.clone(),
        settle_ops: 0,
    };
    pj["capacity_hint"] = json!(crate::truth::capacity_hint(stream.peak_live()));
    let label = a.get("label").unwrap_or_else(|| caps.name.clone());
    let cpus_req = a.get("cpus");
    if let Some(c) = &cpus_req {
        memstat::pin_cpus(c)?;
    }

    check_ops(ops)?;
    let pool_path = a.req("pool");
    let queries_path = a.req("queries");
    let pool = Pool::open(&pool_path)?;
    let bin = Bin::open(&pool_path)?;
    let dim = pool.d;
    if n + ops > pool.rows && n + (ops as f64 * 0.72) as usize > pool.rows {
        return Err(format!("the pool file holds {} rows: {n} to load and up to {ops} fresh vectors to write do not fit", pool.rows).into());
    }
    let qs = read_queries(&queries_path, 5000)?;
    if qs.first().is_none_or(|q| q.len() != dim) {
        return Err(format!("the query file has another dimension than the pool ({dim})").into());
    }
    if tune_n == 0 || qs.len() < NCK + tune_n {
        return Err(
            "--tune-queries: the query file holds the scored queries and, after them, the tuning ones"
                .into(),
        );
    }
    let (tags, truth) = read_truth_filter(
        &a.req("truth"),
        &FilterSpec {
            pool: &pool_path,
            queries: &queries_path,
            n,
            ops,
            seed,
            mix: &mix,
            l2: metric == 0,
            spread,
        },
    )?;
    let mut w = Workload::new(seed, n, 5000, &mix);
    let mut rows = Rows::new(tags);
    let init = w.initial();
    let ids0: Vec<u64> = init.iter().map(|(id, _)| *id as u64).collect();
    let tags0: Vec<u32> = init.iter().map(|(id, _)| rows.tags[*id as usize]).collect();
    for (id, _) in &init {
        rows.set(*id, true);
    }
    let tune: Vec<Vec<f32>> = qs[qs.len() - tune_n..].to_vec();
    let tune_truth = exact_filtered(&bin, &tune, &w.map, &rows.tags, metric == 0);

    fs::create_dir_all(a.req("work"))?;
    let sampler = Sampler::start(None);
    memstat::reset_hwm();
    let idx = Arc::new(adapter.open(dim as u32, metric, &pj.to_string(), threads)?);
    let t0 = Instant::now();
    // without a filter in the library the rows carry no tag there
    if native {
        idx.build_tagged(&ids0, pool.rows_from(0, n), &tags0)?;
    } else {
        idx.build(&ids0, pool.rows_from(0, n))?;
    }
    let load_s = t0.elapsed().as_secs_f64();
    let (b_anon, b_file, b_total) = sampler.peak(0);
    sampler.set_phase(1);
    let s = Searcher { idx: &idx, native };
    let grid = effort_grid(&caps.effort_grid);

    // ---- the effort of each size: the least of the grid whose recall@10 on the tuning queries reaches the target
    let mut sizes: Vec<Size> = Vec::new();
    for z in 0..SIZES.len() {
        let mut size = Size {
            recall_min: f64::MAX,
            ..Default::default()
        };
        (size.effort, size.target_met) = match fixed_effort {
            Some(e) => {
                let r = score(&s, &tune, &tune_truth[z], z, e, 1, &rows, None)?;
                (e, r.recall >= target)
            }
            None => {
                let mut recalls = Vec::new();
                for &e in &grid {
                    let mut r = score(&s, &tune, &tune_truth[z], z, e, 2, &rows, None)?;
                    size.sweep.push(json!({"setting": e, "tune_recall": r.recall, "p50_us": pct(&mut r.lat, 0.5), "p99_us": pct(&mut r.lat, 0.99)}));
                    recalls.push((e, r.recall));
                    if r.recall >= target {
                        break;
                    }
                }
                choose_effort(&recalls, target).ok_or("empty effort grid")?
            }
        };
        eprintln!(
            "users with {} percent: effort {}, target met: {}",
            SIZES[z].0 as f64 / 10.0,
            size.effort,
            size.target_met
        );
        sizes.push(size);
    }
    let mut v = Violations::default();
    checkpoint(&s, &mut sizes, &qs[..NCK], &truth[0], (0, 0), &rows, &mut v)?;

    // ---- the stream, as in `run`
    let stop = Arc::new(AtomicBool::new(false));
    let maint_busy_us = Arc::new(AtomicU64::new(0));
    let maint_err = Arc::new(std::sync::Mutex::new(None::<String>));
    let inline_maint = caps.maintain && !caps.maintain_concurrent;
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
    let add = |id: u32, pi: usize, rows: &Rows| -> Res<()> {
        if native {
            idx.add_tagged(id as u64, pool.row(pi), rows.tags[id as usize])?;
        } else {
            idx.add(id as u64, pool.row(pi))?;
        }
        Ok(())
    };
    let mut writes: [Lat; 3] = Default::default(); // add, update, delete
    let (mut checked, mut notfound, mut notfound_at_top_found) = (0u64, 0u64, 0u64);
    let mut owned_writes = 0u64; // adds and updates of rows that belong to a user
    let (mut searches, mut aborted, mut done) = (0usize, 0usize, 0usize);
    let mut pace = Pacer::start(rate);
    sampler.set_phase(2);
    for i in 1..=ops {
        let op = w.next_op();
        pace.wait_for(i);
        // the row is read in before the timer: a page of the pool file that is not in memory is not the library's wait
        if let Op::Add(_, pi) | Op::Update(_, pi) = op {
            callstats::touch(pool.row(pi));
        }
        let t = Instant::now();
        let mut probe = None;
        let mut found = None;
        let class = match op {
            Op::Search(qi) => {
                let z = searches % SIZES.len();
                let user = user_of(z, searches / SIZES.len());
                searches += 1;
                found = Some((z, user, s.search(&qs[qi], user, z, sizes[z].effort, &rows)?));
                None
            }
            Op::Add(id, pi) => {
                add(id, pi, &rows)?;
                rows.set(id, true);
                probe = Some((id, pi));
                Some(0)
            }
            Op::Update(id, pi) => {
                if caps.native_update {
                    idx.update(id as u64, pool.row(pi))?;
                } else {
                    idx.remove(id as u64)?;
                    add(id, pi, &rows)?;
                }
                probe = Some((id, pi));
                Some(1)
            }
            Op::Delete(id) => {
                idx.remove(id as u64)?;
                rows.set(id, false);
                Some(2)
            }
        };
        if inline_maint && class.is_some() {
            let t = Instant::now();
            while idx.maintain(20_000)? {}
            maint_busy_us.fetch_add(t.elapsed().as_micros() as u64, Relaxed);
        }
        let us = t.elapsed().as_micros() as u64;
        let sch = pace.latency_us(us);
        let u0 = Instant::now();
        if let Some(c) = class {
            writes[c].push(us, sch, i, 0, 0);
        }
        if let Some((z, user, ids)) = found {
            sizes[z].lat.push(us, sch, i, 0, 0);
            v.count(&ids, user, &rows);
            sizes[z].short.count(ids.len(), rows.held[user as usize]);
        }
        done = i;
        if rate > 0.0 && sch as f64 > max_lag_s * 1e6 {
            aborted = i;
            break;
        }
        if let Some((id, pi)) = probe
            && let user = rows.tags[id as usize]
            && let Some(z) = size_of_tag(user)
        {
            owned_writes += 1;
            if owned_writes.is_multiple_of(20) {
                // untimed: a row of a user must be found right after its write by a search of that user
                checked += 1;
                let has = |effort: f64| -> Res<bool> {
                    let ids = s.search(pool.row(pi), user, z, effort, &rows)?;
                    Ok(ids.contains(&(id as u64)))
                };
                if !has(sizes[z].effort)? {
                    notfound += 1;
                    let top = grid.last().copied().unwrap_or(sizes[z].effort);
                    if has(top)? {
                        notfound_at_top_found += 1;
                    }
                }
            }
        }
        if i % (ops / 10) == 0 {
            let c = i / (ops / 10);
            checkpoint(&s, &mut sizes, &qs[..NCK], &truth[c], (c, i), &rows, &mut v)?;
        }
        pace.untimed(u0.elapsed());
    }
    let stream_s = pace.elapsed().as_secs_f64();
    if let Some(m) = maint_thread {
        m.stop_and_join();
    }
    let maint_failed = maint_err.lock().unwrap().clone();
    let (r_anon, r_file, r_total) = sampler.peak(2);
    let stats_end = as_json(&idx.stats()?);

    let [ad, up, de] = &mut writes;
    let (aj, uj, dj) = (
        as_json(&ad.json()),
        as_json(&up.json()),
        as_json(&de.json()),
    );
    let slowest_write = [&aj, &uj, &dj]
        .iter()
        .filter_map(|j| j["sched_max_us"].as_u64())
        .max()
        .unwrap_or(0);
    let mut verdict = maint_failed.is_none() && v.other_user + v.deleted + v.repeated == 0;
    let mut summary = Vec::new();
    let mut lines = Vec::new();
    for (z, size) in sizes.iter_mut().enumerate() {
        let search = as_json(&size.lat.json());
        let p99 = search["sched_p99_us"].as_u64().unwrap_or(0);
        let slowest = slowest_write.max(search["sched_max_us"].as_u64().unwrap_or(0));
        let ok = meets_limits(size.recall_min, p99, slowest, aborted > 0);
        verdict &= ok;
        let percent = SIZES[z].0 as f64 / 10.0;
        summary.push(format!(
            "{percent}%: effort {}, recall min {:.3}, p99 {:.1} ms, fewer than ten {} of {}",
            size.effort,
            size.recall_min,
            p99 as f64 / 1000.0,
            size.short.short,
            size.short.asked
        ));
        lines.push(json!({
            "percent": percent, "users": SIZES[z].1, "setting": size.effort, "target_met": size.target_met,
            "rows_asked_of_bk_search": (!native).then(|| Searcher::fetch(z, &rows)),
            "search": search, "recall_min": size.recall_min,
            "searches_of_users_with_ten_rows": size.short.asked, "returned_fewer_than_ten": size.short.short,
            "meets_limits": ok, "sweep": std::mem::take(&mut size.sweep), "checkpoints": std::mem::take(&mut size.checkpoints),
        }));
    }
    let line = json!({
        "arm": label, "kind": "filtered", "adapter": caps.raw, "params": pj, "metric": metric_name,
        "filter": if native { "the library's own" } else { "driver post-filter" }, "layout": spread.name(),
        "mix": mix, "rate": rate, "n": n, "ops": ops, "seed": seed, "rep": rep, "threads": threads,
        "effort_rule": if fixed_effort.is_some() { "fixed" } else { "per size: least effort with tune recall@10 >= target, else within 0.002 of the best, at least 0.95 when the best is" },
        "target": target, "tune_queries": tune_n, "load_s": load_s, "stream_s": stream_s, "ops_done": done, "aborted_at_op": aborted,
        "live_end": rows.total, "sizes": lines,
        "violations_other_user_returned": v.other_user, "violations_deleted_returned": v.deleted, "violations_repeated": v.repeated,
        "probe_checked": checked, "probe_not_found": notfound, "probe_not_found_but_found_at_top_effort": notfound_at_top_found,
        "add": aj, "update": uj, "delete": dj,
        "mem": {
            "peak_load": {"anon_kib": b_anon, "file_kib": b_file, "total_kib": b_total},
            "peak_stream": {"anon_kib": r_anon, "file_kib": r_file, "total_kib": r_total},
        },
        "maintain": {"mode": if caps.maintain_concurrent {"thread"} else if caps.maintain {"inline"} else {"none"}, "busy_ms": maint_busy_us.load(Relaxed) / 1000, "error": maint_failed},
        "adapter_stats_end": stats_end, "cpus_requested": cpus_req, "meets_limits": verdict, "pin": crate::driver::PIN,
    });
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(a.req("out"))?;
    writeln!(f, "{line}")?;
    println!(
        "{label} n={n} rep={rep}, {} layout, {}: {}; other user's rows {}, deleted rows {}, repeated rows {}, not found {}, meets limits: {verdict}",
        spread.name(),
        if native {
            "the library's filter"
        } else {
            "driver post-filter"
        },
        summary.join("; "),
        v.other_user,
        v.deleted,
        v.repeated,
        notfound
    );
    drop(sampler);
    if let Some(e) = maint_failed {
        return Err(format!("bk_maintain failed during the stream: {e}").into());
    }
    Ok(())
}
