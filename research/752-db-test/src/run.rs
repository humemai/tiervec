//! `run`: one engine, one way of connecting it, through the whole test; one JSON line.
use crate::Args;
use crate::db::{self, Change};
use crate::engine::{self, Config, Engine, Filter};
use crate::memstat::size_under;
use crate::meter::{self, Meter};
use crate::pair::{self, Pair};
use crate::prefetch::{self, Raw, Reads};
use crate::truth::{FILTER_SIZES, aging_spec, filter_spec, share};
use bakeoff_stream::Res;
use bakeoff_stream::aging::Aging;
use bakeoff_stream::data::{Bin, K, NCK, Op, Workload, read_queries};
use bakeoff_stream::filter::{Answers, read_truth_filter, user_of};
use bakeoff_stream::pace::Pacer;
use bakeoff_stream::score::{EFFORT_STEP, Lat, meets_limits, pct, recall, search_effort};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::time::{Duration, Instant};

/// ids of the rows added while an index is built, far above the stream's
const TEMP_IDS: u64 = 1 << 30;

pub struct Data {
    pub bin: Bin,
    pub rows: usize,
    raw: Raw,
}
impl Data {
    pub fn open(p: &str) -> Res<Data> {
        let bin = Bin::open(p)?;
        let rows = (std::fs::metadata(p)?.len() as usize - 8) / (bin.d * 4);
        let raw = Raw::open(p, bin.d)?;
        Ok(Data { bin, rows, raw })
    }
    pub fn vec(&self, i: usize) -> Vec<f32> {
        self.bin.row(i % self.rows)
    }
    /// Asks the kernel for the row ahead of its use.
    fn advise(&self, i: usize) -> u64 {
        self.raw.advise(i % self.rows)
    }
    /// `vec` for the operation due at `due`, booked in `reads`.
    fn vec_due(&self, i: usize, due: Option<Instant>, reads: &mut Reads) -> Res<Vec<f32>> {
        let cached = self.raw.cached(i % self.rows)?;
        let before = Instant::now();
        let v = self.vec(i);
        reads.book(cached, before, due);
        Ok(v)
    }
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
    fn map(&self) -> &HashMap<u32, usize> {
        match self {
            Stream::Std(w) => &w.map,
            Stream::Age(w) => &w.map,
        }
    }
}

fn lat_json(v: &mut [u64]) -> Value {
    json!({"n": v.len(), "p50_us": pct(v, 0.5), "p99_us": pct(v, 0.99), "max_us": pct(v, 1.0)})
}
fn db_bytes(cfg: &Config) -> u64 {
    ["test.db", "test.db-wal", "test.db-shm"]
        .iter()
        .map(|f| size_under(&cfg.dir.join(f)).allocated)
        .sum()
}

/// A new database with the initial rows: ids and pool rows of the stream, their owners, one `docs` row each. No index yet.
pub fn load_table(cfg: &Config, data: &Data, rows: &[(u32, usize)], tags: &[u32]) -> Res<()> {
    let _ = std::fs::remove_dir_all(&cfg.dir);
    std::fs::create_dir_all(&cfg.dir)?;
    let c = db::open(&db::file(&cfg.dir), cfg.sync, true)?;
    db::create_schema(&c)?;
    for chunk in rows.chunks(1000) {
        let changes: Vec<Change> = chunk
            .iter()
            .flat_map(|(id, pi)| {
                let owner = tags.get(*id as usize).copied().unwrap_or(0);
                [
                    Change::Add {
                        id: u64::from(*id),
                        owner,
                        v: data.vec(*pi),
                    },
                    Change::Doc {
                        id: u64::from(*id),
                        stamp: Some(0),
                    },
                ]
            })
            .collect();
        db::transaction(&c, &changes)?;
    }
    Ok(())
}

/// Builds with nothing else going on. Returns the seconds until the index is current and until no maintenance is owed.
pub fn build_quiet(e: &mut dyn Engine) -> Res<(f64, f64)> {
    let t = Instant::now();
    e.start_build()?;
    while !e.build_step()? {
        std::thread::sleep(Duration::from_millis(5));
    }
    let current = t.elapsed().as_secs_f64();
    e.settle()?;
    Ok((current, t.elapsed().as_secs_f64()))
}

struct Searches<'a> {
    qs: &'a [Vec<f32>],
    effort: f64,
}

/// An index is built beside the stream's write mix (and searches, when there is a current index to search): half the writes add a new row
/// (they wait for the build), three in ten rewrite a live row with its own vector, two in ten delete an added one. The live rows that the
/// checkpoints know are unchanged, and the added rows are deleted again at the end. At most a twentieth of the table (1,000 rows at least) of
/// added rows are live at once: from there a new add is a delete.
fn build_under_load(
    e: &mut dyn Engine,
    data: &Data,
    live: &[(u32, usize)],
    (rate, spare): (f64, usize),
    searches: Option<Searches>,
    // the own way counts the whole unsealed table as waiting, so its figure is left out
    own: bool,
) -> Res<Value> {
    let phase = Meter::start();
    let (mut writes, mut found) = (Vec::new(), Vec::new());
    let (mut temps, mut added, mut rng) = (VecDeque::new(), 0u64, 0x2545_F491_4F6C_DD1Du64);
    let (mut pending_max, mut i, mut held) = (0u64, 0usize, false);
    // the added rows are held to a twentieth of the table: however long a build takes, it stays inside the room an engine was told
    let most_temps = (live.len() / 20).max(1000);
    // the rows of the next operations are asked for ahead: the updates' from the same generator run ahead, the adds' in their order
    let window = prefetch::ahead(rate);
    let add_row = |k: u64| spare + k as usize % data.rows.saturating_sub(spare).max(1);
    let (mut ahead, mut adds_asked, mut reads) = (rng, 0u64, Reads::default());
    let mut ask = |ahead: &mut u64, added: u64| {
        *ahead ^= *ahead << 13;
        *ahead ^= *ahead >> 7;
        *ahead ^= *ahead << 17;
        if (50..80).contains(&((*ahead >> 40) % 100)) {
            let _ = data.advise(live[(*ahead >> 8) as usize % live.len()].1);
        }
        while adds_asked < added + window as u64 / 2 {
            let _ = data.advise(add_row(adds_asked));
            adds_asked += 1;
        }
    };
    for _ in 0..window {
        ask(&mut ahead, 0);
    }
    // the first seconds' rows are waited for before the clock starts: their request has only just gone out
    let mut first = rng;
    for k in 0..window / 12 {
        first ^= first << 13;
        first ^= first >> 7;
        first ^= first << 17;
        data.vec(live[(first >> 8) as usize % live.len()].1);
        data.vec(add_row(k as u64));
    }
    let t0 = Instant::now();
    // before `start_build`: what an engine does in it on this thread keeps the writes waiting, and counts
    let mut pace = Pacer::start(rate);
    e.start_build()?;
    let mut looked = Instant::now();
    loop {
        i += 1;
        ask(&mut ahead, added);
        let due = pace.due_at(i);
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let (kind, pick) = (rng % 100, (rng >> 8) as usize);
        // None is a search; a write's vector is read before the clock and the wait, as in the stream
        let change = match &searches {
            Some(_) if kind < 11 => None,
            _ => {
                let w = (rng >> 40) % 100;
                held |= temps.len() >= most_temps;
                Some(
                    if (w >= 80 || temps.len() >= most_temps && w < 50) && !temps.is_empty() {
                        Change::Delete {
                            id: temps.pop_front().ok_or("no temp row")?,
                        }
                    } else if (50..80).contains(&w) {
                        let (id, pi) = live[pick % live.len()];
                        Change::Update {
                            id: u64::from(id),
                            v: data.vec_due(pi, due, &mut reads)?,
                        }
                    } else {
                        let id = TEMP_IDS + added;
                        let v = data.vec_due(add_row(added), due, &mut reads)?;
                        temps.push_back(id);
                        added += 1;
                        Change::Add { id, owner: 0, v }
                    },
                )
            }
        };
        pace.wait_for(i);
        let t = Instant::now();
        let is_search = match change {
            None => {
                let s = searches.as_ref().ok_or("a search without queries")?;
                e.search(&s.qs[pick % s.qs.len()], K, s.effort)?;
                true
            }
            Some(c) => {
                e.write(&[c])?;
                false
            }
        };
        // the catch-up of a new index runs on the writer's thread, so its time is part of the operation that waits for it
        let mut done = false;
        let step = looked.elapsed() >= Duration::from_millis(50);
        if step {
            done = e.build_step()?;
            looked = Instant::now();
        }
        let us = pace.latency_us(t.elapsed().as_micros() as u64);
        // the harness's own question, whose cost differs by engine: in no operation's time
        if step {
            let asked = Instant::now();
            pending_max = pending_max.max(e.pending()?);
            pace.untimed(asked.elapsed());
        }
        if is_search {
            found.push(us)
        } else {
            writes.push(us)
        }
        if done {
            break;
        }
    }
    let build_s = t0.elapsed().as_secs_f64();
    let left: Vec<Change> = temps.iter().map(|id| Change::Delete { id: *id }).collect();
    for chunk in left.chunks(500) {
        e.write(chunk)?;
    }
    e.settle()?;
    Ok(
        json!({"build_s": build_s, "writes": lat_json(&mut writes), "searches": lat_json(&mut found), "rows_added": added, "added_rows_live_at_most": most_temps,
              // true when that many were live, from where the writes hold more deletes and fewer adds
              "added_rows_held": added > most_temps as u64 && held,
              "waiting_max": (!own).then_some(pending_max), "reads": reads.json(), "phase": phase.end(0.0)}),
    )
}

/// Recall and latency of one pass of `n` queries after an unrecorded one.
fn measure(
    n: usize,
    truth: &[Vec<u32>],
    mut search: impl FnMut(usize) -> Res<Vec<u64>>,
) -> Res<(f64, Vec<u64>, u64)> {
    let mut lat = Vec::new();
    let (mut got, mut returned) = (Vec::new(), 0u64);
    for pass in 0..2 {
        got.clear();
        for q in 0..n {
            let t = Instant::now();
            let ids = search(q)?;
            if pass == 1 {
                lat.push(t.elapsed().as_micros() as u64);
                returned += ids.len() as u64;
            }
            got.push(
                ids.iter()
                    .filter_map(|i| u32::try_from(*i).ok())
                    .collect::<Vec<u32>>(),
            );
        }
    }
    // an answer with fewer than K rows (a small owner) is scored against what exists
    let hit: usize = got
        .iter()
        .zip(truth)
        .map(|(g, t)| g.iter().take(K).filter(|x| t.contains(x)).count())
        .sum();
    let possible: usize = truth
        .iter()
        .take(n)
        .map(|t| t.iter().filter(|x| **x != 0).count())
        .sum();
    let r = if possible == n * K {
        recall(&got, &truth[..n])
    } else {
        hit as f64 / possible.max(1) as f64
    };
    Ok((r, lat, returned))
}

/// The search effort by the library driver's own rule (`search_effort`: up the grid to the target, then bisected to a step of 2%), or `fixed`.
/// Returns the effort, its recall on the tuning queries, whether that reaches the target, and every effort tried.
fn tune(
    grid: &[f64],
    fixed: Option<f64>,
    target: f64,
    truth: &[Vec<u32>],
    mut search: impl FnMut(usize, f64) -> Res<Vec<u64>>,
) -> Res<(f64, f64, bool, Vec<Value>)> {
    let mut sweep = Vec::new();
    let mut at = |e: f64, bisect: bool| -> Res<f64> {
        let (r, _, _) = measure(truth.len(), truth, |q| search(q, e))?;
        sweep.push(json!({"effort": e, "recall": r, "bisect": bisect}));
        Ok(r)
    };
    let (effort, recall, met) = match fixed {
        Some(e) => {
            let r = at(e, false)?;
            (e, r, r >= target)
        }
        None => search_effort(grid, target, &mut at)?,
    };
    Ok((effort, recall, met, sweep))
}

struct Filtered {
    qs: Vec<Vec<f32>>,
    /// (size, filter, effort, recall on the tuning queries)
    arms: Vec<(usize, Filter, f64, f64)>,
}
impl Filtered {
    fn at(&self, e: &mut dyn Engine, truth: &Answers, ck: usize) -> Res<Vec<Value>> {
        let mut out = Vec::new();
        for &(z, how, effort, _) in &self.arms {
            if !e.filters().contains(&how) {
                continue;
            }
            let (r, mut lat, returned) = measure(NCK, &truth[z], |q| {
                e.search_filtered(&self.qs[q], K, effort, user_of(z, q), share(z), how)
            })?;
            out.push(json!({"ckpt": ck, "allowed_share": share(z), "filter": how.name(), "effort": effort, "recall": r,
                            "returned_per_search": returned as f64 / NCK as f64, "p50_us": pct(&mut lat, 0.5), "p99_us": pct(&mut lat, 0.99)}));
        }
        Ok(out)
    }

    /// What the database does by itself with its index on the owner: no engine in it, the same for every engine. It reads through a reader of
    /// its own that is closed again, so that no memory of it stays and the engine's close stays the database's last.
    fn exact(&self, cfg: &Config, truth: &Answers, ck: usize) -> Res<Vec<Value>> {
        let conn = db::open(&db::file(&cfg.dir), cfg.sync, false)?;
        let l2 = cfg.metric == "l2";
        let mut out = Vec::new();
        for z in FILTER_SIZES {
            let mut most = 0;
            for q in 0..NCK {
                most = most.max(db::owned_rows(&conn, user_of(z, q))?);
            }
            if most > db::EXACT_MOST_ROWS {
                out.push(json!({"ckpt": ck, "allowed_share": share(z), "filter": "exact", "skipped": "too many rows", "rows": most}));
                continue;
            }
            let (r, mut lat, returned) = measure(NCK, &truth[z], |q| {
                db::exact_allowed(&conn, &self.qs[q], K, user_of(z, q), l2)
            })?;
            out.push(json!({"ckpt": ck, "allowed_share": share(z), "filter": "exact", "rows": most, "recall": r,
                            "returned_per_search": returned as f64 / NCK as f64, "p50_us": pct(&mut lat, 0.5), "p99_us": pct(&mut lat, 0.99)}));
        }
        Ok(out)
    }
}

/// A rolled back transaction leaves no trace, and a mixed one (an ordinary row and its vector) is seen whole or not at all.
fn checks(
    e: &mut dyn Engine,
    cfg: &Config,
    data: &Data,
    live: &HashMap<u32, usize>,
    effort: f64,
    spare: usize,
) -> Res<Value> {
    let mut ids: Vec<u32> = live.keys().copied().collect();
    ids.sort_unstable();
    let (a, b) = (u64::from(ids[ids.len() / 3]), u64::from(ids[ids.len() / 2]));
    let (va, vb) = (data.vec(live[&(a as u32)]), data.vec(live[&(b as u32)]));
    let (new_a, fresh) = (data.vec(spare), data.vec(spare + 1));
    let temp = TEMP_IDS * 2;
    let finds = |e: &mut dyn Engine, v: &[f32], id: u64| -> Res<bool> {
        Ok(e.search(v, K, effort)?.contains(&id))
    };
    let had = (finds(e, &va, a)?, finds(e, &vb, b)?);
    let reader = || db::open(&db::file(&cfg.dir), cfg.sync, false);
    let stamp = |c: &rusqlite::Connection, id: u64| -> Res<i64> {
        Ok(
            c.query_row("SELECT stamp FROM docs WHERE id = ?1", [id as i64], |r| {
                r.get(0)
            })?,
        )
    };
    e.write(&[Change::Doc {
        id: a,
        stamp: Some(0),
    }])?;
    let before = stamp(&reader()?, a)?;
    e.write_rolled_back(&[
        Change::Add {
            id: temp,
            owner: 0,
            v: fresh.clone(),
        },
        Change::Update {
            id: a,
            v: new_a.clone(),
        },
        Change::Doc {
            id: a,
            stamp: Some(7),
        },
        Change::Delete { id: b },
    ])?;
    let c = reader()?;
    let rollback_ok = !finds(e, &fresh, temp)?
        && (finds(e, &va, a)?, finds(e, &vb, b)?) == had
        && db::row(&c, a)?.is_some_and(|r| r.1 == va)
        && stamp(&c, a)? == before;
    e.write(&[
        Change::Update {
            id: a,
            v: new_a.clone(),
        },
        Change::Doc {
            id: a,
            stamp: Some(8),
        },
    ])?;
    let c = reader()?;
    let mixed_ok =
        db::row(&c, a)?.is_some_and(|r| r.1 == new_a) && stamp(&c, a)? == 8 && finds(e, &new_a, a)?;
    e.write(&[
        Change::Update {
            id: a,
            v: va.clone(),
        },
        Change::Doc {
            id: a,
            stamp: Some(before as u64),
        },
    ])?;
    Ok(json!({"rolled_back_leaves_no_trace": rollback_ok, "mixed_commit_seen_whole": mixed_ok}))
}

/// After each commit a new row is found at once and a deleted one is not: on the writer's handle and, where the index is in the
/// database, on a second one.
fn visibility(
    e: &mut dyn Engine,
    mode: &str,
    cfg: &Config,
    data: &Data,
    effort: f64,
    spare: usize,
) -> Res<Value> {
    let mut second = match mode {
        // one process owns the folder of qdrant-own, like the memory of the common way
        "common" | "qdrant-own" => None,
        _ => Some(engine::open(mode, cfg, false)?.0),
    };
    let reader = db::open(&db::file(&cfg.dir), cfg.sync, false)?;
    let (rounds, mut missed, mut returned) = (50u64, [0u64; 3], [0u64; 3]);
    for i in 0..rounds {
        let (id, v) = (TEMP_IDS * 3 + i, data.vec(spare + i as usize));
        for present in [true, false] {
            e.write(&[if present {
                Change::Add {
                    id,
                    owner: 0,
                    v: v.clone(),
                }
            } else {
                Change::Delete { id }
            }])?;
            let mut seen = [
                Some(e.search(&v, K, effort)?.contains(&id)),
                None,
                Some(db::row(&reader, id)?.is_some()),
            ];
            if let Some(s) = second.as_mut() {
                seen[1] = Some(s.search(&v, K, effort)?.contains(&id));
            }
            for (at, s) in seen.iter().enumerate() {
                missed[at] += u64::from(present && *s == Some(false));
                returned[at] += u64::from(!present && *s == Some(true));
            }
        }
    }
    let of = |at: usize| json!({"added_not_found": missed[at], "deleted_returned": returned[at]});
    Ok(
        json!({"rounds": rounds, "writer": of(0), "second_index_handle": second.is_some().then(|| of(1)), "second_connection_table": of(2)}),
    )
}

pub fn run_cmd(a: &Args) -> Res<()> {
    let data = Data::open(&a.req("pool")?)?;
    let (n, ops, seed): (usize, usize, u64) = (a.num("n", 0)?, a.num("ops", 0)?, a.num("seed", 1)?);
    let mix = a.req("mix")?;
    let aging = mix == "aging";
    let mode = a.req("mode")?;
    let cfg = Config::from_args(a, data.bin.d, n)?;
    let rate: f64 = a.num("rate", if aging { 300.0 } else { 200.0 })?;
    let target: f64 = a.num("target", 0.97)?;
    let fixed: Option<f64> = a.get("effort").map(|v| v.parse()).transpose()?;
    let l2 = cfg.metric == "l2";
    let dir = std::path::PathBuf::from(a.req("truth-dir")?);
    let path = |f: &str| dir.join(f).to_string_lossy().into_owned();
    let (pool, queries) = (a.req("pool")?, a.req("queries")?);
    let qs = read_queries(&queries, 5000)?;
    let key: Value = serde_json::from_str(&std::fs::read_to_string(path("key.json"))?)?;
    if key != crate::truth::key(a)? {
        return Err(format!(
            "the exact answers in {} belong to other inputs",
            dir.display()
        )
        .into());
    }
    let (scored, tune_n) = crate::truth::ranges(a)?;
    // the queries the stream's searches read: neither scored nor tuned on
    let stream_qs = &qs[scored..qs.len() - tune_n];
    let tune_json: Value = serde_json::from_str(&std::fs::read_to_string(path("tune.json"))?)?;
    let tune_truth: Vec<Vec<u32>> = serde_json::from_value(tune_json["unfiltered"].clone())?;
    let tune_qs: Vec<Vec<f32>> = qs[qs.len() - tune_truth.len()..].to_vec();
    let (truth, spec, ck_ops) = if aging {
        let spec = aging_spec(a)?;
        let (settle_ops, truth) = crate::truth::read_answers(&path("truth.bin"))?;
        let spec = bakeoff_stream::aging::AgingSpec { settle_ops, ..spec };
        (
            truth,
            Some(spec),
            spec.checkpoints().iter().map(|c| c.0).collect(),
        )
    } else {
        (
            crate::truth::read_answers(&path("truth.bin"))?.1,
            None,
            (1..=10).map(|c| c * (ops / 10)).collect::<Vec<usize>>(),
        )
    };
    let new_stream = || -> Res<Stream> {
        Ok(match spec {
            Some(spec) => Stream::Age(Box::new(crate::truth::aging_stream(spec, &pool)?)),
            None => Stream::Std(Workload::new(seed, n, 5000, &mix)),
        })
    };
    let mut stream = new_stream()?;
    // (operation, pool row) of every write that reads the pool, from a second copy of the stream: what is asked for ahead
    let upcoming: Vec<(usize, usize)> = {
        let mut s = new_stream()?;
        (1..=ops)
            .filter_map(|i| match s.next_op() {
                Op::Add(_, pi) | Op::Update(_, pi) => Some((i, pi)),
                _ => None,
            })
            .collect()
    };
    let mut pair = match a.get("pair") {
        Some(dir) => Some(Pair::join(&dir, &a.req("me")?, &a.req("partner")?)?),
        None => None,
    };
    let pair_appear = Duration::from_secs(a.num("pair-appear", 2 * 3600)?);
    let pair_wait = Duration::from_secs(a.num("pair-wait", 12 * 3600)?);
    if truth.len() != 1 + ck_ops.len() {
        return Err("the truth file does not fit this stream".into());
    }
    let (tags, filter_truth) = if aging {
        (Vec::new(), Vec::new())
    } else {
        read_truth_filter(
            &path("filter.bin"),
            &filter_spec(&pool, &queries, a, &mix, l2)?,
        )?
    };
    let initial = match &stream {
        Stream::Std(w) => w.initial(),
        Stream::Age(w) => w.initial(),
    };
    // pool rows for the rows that are not part of the stream (builds, checks): from the end of the pool
    let spare = data.rows.saturating_sub(data.rows / 20);

    crate::meter::live_dir(&cfg.dir);
    // the benchmark's own memory, before any engine is open
    let driver = meter::at_rest();
    let mut line = json!({
        "engine": a.get("engine").unwrap_or_else(|| mode.clone()), "mode": mode, "params": cfg.params, "n": n, "ops": ops, "seed": seed, "mix": mix,
        "rate": rate, "threads": cfg.threads, "sync": cfg.sync.name(), "metric": cfg.metric, "save_every": cfg.save_every,
        "sqlite": rusqlite::version(), "data": key, "page_checksum": "cksumvfs, 8 bytes a page",
        "driver": driver, "version": env!("DBTEST_VERSION"), "tiervec": {"commit": env!("DBTEST_TIERVEC_COMMIT"), "source": env!("DBTEST_TIERVEC_SOURCE")}, "adapter_hash": cfg.adapter.as_deref().map(meter::file_hash), "cgroup": meter::cgroup(),
        "pool": std::path::Path::new(&pool).file_name().map(|f| f.to_string_lossy().into_owned()),
    });

    // ---- the first build beside writes, on a database of its own
    if a.get("first-build").as_deref() != Some("no") {
        load_table(&cfg, &data, &initial, &tags)?;
        let (mut e, _) = engine::open(&mode, &cfg, true)?;
        line["first_build_under_writes"] =
            build_under_load(&mut *e, &data, &initial, (rate, spare), None, mode == "own")?;
    }
    // ---- the quiet build of the database the stream runs on
    let t = Instant::now();
    load_table(&cfg, &data, &initial, &tags)?;
    line["table_load_s"] = json!(t.elapsed().as_secs_f64());
    let (mut e, _) = engine::open(&mode, &cfg, true)?;
    let phase = Meter::start();
    let (current_s, settled_s) = build_quiet(&mut *e)?;
    e.close()?;
    line["build"] = json!({"current_s": current_s, "settled_s": settled_s, "phase": phase.end(0.0), "rest_after": meter::at_rest()});

    // ---- efforts
    let grid = e.effort_grid();
    let (effort, tune_recall, met, sweep) = tune(&grid, fixed, target, &tune_truth, |q, ef| {
        e.search(&tune_qs[q], K, ef)
    })?;
    line["effort"] = json!(effort);
    line["tune_recall"] = json!(tune_recall);
    line["tune_target_met"] = json!(met);
    line["effort_sweep"] = json!(sweep);
    line["effort_bisect_step"] = json!(EFFORT_STEP);
    let mut filtered = Filtered {
        qs: qs[..NCK].to_vec(),
        arms: Vec::new(),
    };
    if !aging {
        let by_size: Vec<Vec<Vec<u32>>> = serde_json::from_value(tune_json["filtered"].clone())?;
        for (at, z) in FILTER_SIZES.iter().enumerate() {
            for how in e.filters() {
                let (ef, r, _, _) = tune(&grid, fixed, target, &by_size[at], |q, ef| {
                    e.search_filtered(&tune_qs[q], K, ef, user_of(*z, q), share(*z), how)
                })?;
                filtered.arms.push((*z, how, ef, r));
            }
        }
    }

    // ---- checkpoint 0
    let ck = |e: &mut dyn Engine, c: usize| -> Res<(Value, f64)> {
        let (r, mut lat, _) = measure(truth[c].len(), &truth[c], |q| e.search(&qs[q], K, effort))?;
        Ok((
            json!({"ckpt": c, "recall": r, "p50_us": pct(&mut lat, 0.5), "p99_us": pct(&mut lat, 0.99)}),
            r,
        ))
    };
    let (first, mut recall_min) = ck(&mut *e, 0)?;
    let mut checkpoints = vec![first];
    let mut filtered_out = if aging {
        Vec::new()
    } else {
        let mut first = filtered.at(&mut *e, &filter_truth[0], 0)?;
        first.extend(filtered.exact(&cfg, &filter_truth[0], 0)?);
        first
    };

    // ---- the stream
    let start_wait_from = pair::epoch();
    let waited_for_start = match &pair {
        Some(p) => p.start(pair_appear, pair_wait)?,
        None => 0.0,
    };
    let start_wait_to = pair::epoch();
    let stream_from = Instant::now();
    let phase = Meter::start();
    let mut cls: [Lat; 4] = Default::default();
    let (mut deleted_returned, mut probes, mut not_found) = (0u64, 0u64, 0u64);
    let (mut next, mut done, mut aborted, mut checks_cpu) = (0usize, 0usize, false, 0f64);
    // the burst of the aging stream (the bake-off's rule): not paced, not in the latency record, reported by itself
    let burst = if aging { Some(aging_spec(a)?) } else { None };
    let mut burst_checks = Duration::ZERO;
    let (mut burst_t0, mut burst_us, mut burst_s, mut skipped) =
        (None::<Instant>, Vec::new(), 0f64, 0usize);
    let (window, mut asked, mut reads) = (prefetch::ahead(rate), 0usize, Reads::default());
    // what the harness itself has the disk read for the pool: part of the process's read_bytes, so named beside it
    let mut pool_read = 0u64;
    let ask = |asked: &mut usize, until: usize| {
        let mut bytes = 0;
        while let Some(&(_, pi)) = upcoming.get(*asked).filter(|u| u.0 <= until) {
            bytes += data.advise(pi);
            *asked += 1;
        }
        bytes
    };
    // asked for before the stream's reading is taken, so not part of it
    ask(&mut asked, window);
    // the first seconds' rows are waited for before the clock starts: their request has only just gone out
    for &(_, pi) in upcoming.iter().take_while(|u| u.0 <= window / 12) {
        data.vec(pi);
    }
    // of the measured operations: major faults by type (search, add, update, delete), and the bytes read from the disk over the
    // stream without the benchmark's own checks and without the burst
    let (mut majflt, read_from, mut read_aside, mut burst_read_from) =
        ([0u64; 4], meter::read_bytes(), 0u64, None::<u64>);
    let mut pace = Pacer::start(rate);
    for i in 1..=ops {
        let op = stream.next_op();
        let asked_bytes = ask(&mut asked, i + window);
        // what is asked for inside the burst goes out of the stream's reading with the burst
        if burst_read_from.is_none() {
            pool_read += asked_bytes;
        }
        let due = pace.due_at(i - skipped);
        // the owner of an id and the vector of a row are read before the clock starts
        let change = match op {
            Op::Search(_) => None,
            Op::Add(id, pi) => Some(Change::Add {
                id: u64::from(id),
                owner: tags.get(id as usize).copied().unwrap_or(0),
                v: data.vec_due(pi, due, &mut reads)?,
            }),
            Op::Update(id, pi) => Some(Change::Update {
                id: u64::from(id),
                v: data.vec_due(pi, due, &mut reads)?,
            }),
            Op::Delete(id) => Some(Change::Delete { id: u64::from(id) }),
        };
        let in_burst = burst.is_some_and(|s| s.in_burst(i));
        if in_burst {
            burst_t0.get_or_insert_with(Instant::now);
            burst_read_from.get_or_insert_with(meter::read_bytes);
            skipped += 1;
        } else {
            pace.wait_for(i - skipped);
        }
        let faults = meter::majflt();
        let t = Instant::now();
        let class = match (&op, change) {
            (Op::Search(q), _) => {
                let ids = e.search(&stream_qs[*q % stream_qs.len()], K, effort)?;
                deleted_returned += ids
                    .iter()
                    .filter(|id| !stream.map().contains_key(&(**id as u32)))
                    .count() as u64;
                0
            }
            (_, Some(c)) => {
                let class = match c {
                    Change::Add { .. } => 1,
                    Change::Update { .. } => 2,
                    _ => 3,
                };
                e.write(&[c])?;
                class
            }
            _ => return Err("a write without a change".into()),
        };
        let us = t.elapsed().as_micros() as u64;
        if !in_burst {
            majflt[class] += meter::majflt() - faults;
        }
        done = i;
        if in_burst {
            burst_us.push(us);
            if burst.is_some_and(|s| !s.in_burst(i + 1)) {
                let took = burst_t0.take().map_or(Duration::ZERO, |t| t.elapsed());
                // the checkpoints inside the burst have been taken out already
                let took = took.saturating_sub(std::mem::take(&mut burst_checks));
                burst_s = took.as_secs_f64();
                pace.untimed(took);
                read_aside += burst_read_from
                    .take()
                    .map_or(0, |from| meter::read_bytes().saturating_sub(from));
            }
        } else {
            let late = pace.latency_us(us);
            cls[class].push(us, late, i, 0, 0);
            if rate > 0.0 && late > 30_000_000 {
                aborted = true;
                break;
            }
        }
        let (u, c0) = (Instant::now(), meter::thread_cpu_s());
        // the harness's own searches: what they read is not the stream's
        // (the burst's own reading ends with its last operation, so a check there is taken out by itself)
        let checking = !(in_burst && burst.is_some_and(|s| s.in_burst(i + 1)))
            && (matches!(op, Op::Add(..) | Op::Update(..)) && i % 20 == 0
                || ck_ops.get(next) == Some(&i));
        let check_read_from = checking.then(meter::read_bytes);
        if let Op::Add(id, pi) | Op::Update(id, pi) = op
            && i % 20 == 0
        {
            probes += 1;
            if !e.search(&data.vec(pi), K, effort)?.contains(&u64::from(id)) {
                not_found += 1;
            }
        }
        if ck_ops.get(next) == Some(&i) {
            next += 1;
            let (mut v, r) = ck(&mut *e, next)?;
            // whether a reused vector is in the table by now (the summary's recall limit)
            v["reused"] = json!(matches!(&stream, Stream::Age(w) if w.returned > 0));
            recall_min = recall_min.min(r);
            checkpoints.push(v);
        }
        checks_cpu += meter::thread_cpu_s() - c0;
        read_aside += check_read_from.map_or(0, |from| meter::read_bytes().saturating_sub(from));
        pace.untimed(u.elapsed());
        if in_burst && burst.is_some_and(|s| s.in_burst(i + 1)) {
            burst_checks += u.elapsed();
        }
    }
    let stream_read = meter::read_bytes()
        .saturating_sub(read_from)
        .saturating_sub(read_aside);
    let stream_s = pace.elapsed().saturating_sub(pace.shift()).as_secs_f64();
    let check0 = meter::thread_cpu_s();
    if !aging && !aborted {
        filtered_out.extend(filtered.at(&mut *e, &filter_truth[10], 10)?);
    }
    checks_cpu += meter::thread_cpu_s() - check0;
    let [s, ad, up, de] = &mut cls;
    let js = |l: &mut Lat| engine_json(&l.json());
    let (sj, aj, uj, dj) = (js(s), js(ad), js(up), js(de));
    let p99 = sj["sched_p99_us"].as_u64().unwrap_or(0);
    let slowest = [&sj, &aj, &uj, &dj]
        .iter()
        .filter_map(|j| j["sched_max_us"].as_u64())
        .max()
        .unwrap_or(0);
    // work still owed and the save of a clean close belong to the writes; so does the checkpoint that empties the WAL
    e.settle()?;
    let close = e.close()?;
    db::open(&db::file(&cfg.dir), cfg.sync, false)?.query_row(
        "PRAGMA wal_checkpoint(TRUNCATE)",
        [],
        |_| Ok(()),
    )?;
    let phase = phase.end(checks_cpu);
    let cpu = (phase["cpu_user_s"].as_f64().unwrap_or(0.0)
        + phase["cpu_system_s"].as_f64().unwrap_or(0.0)
        - checks_cpu
        - phase["cpu_sampler_s"].as_f64().unwrap_or(0.0))
        / done.max(1) as f64
        * 1000.0;
    line["rest"] = meter::at_rest();
    line["stream"] = json!({"ops_done": done, "aborted": aborted, "seconds": stream_s, "cpu_s_per_1000_ops": cpu, "phase": phase,
        "search": sj, "add": aj, "update": uj, "delete": dj,
        "deleted_returned": deleted_returned, "probes": probes, "probe_not_found": not_found, "reads": reads.json(),
        "majflt": {"search": majflt[0], "add": majflt[1], "update": majflt[2], "delete": majflt[3]}, "read_bytes": stream_read, "pool_read_bytes": pool_read,
        "burst": {"deletes": burst_us.len(), "seconds": burst_s, "max_us": pct(&mut burst_us, 1.0)}});
    line["checkpoints"] = json!(checkpoints);
    line["recall_min"] = json!(recall_min);
    line["meets_limits"] = json!(meets_limits(recall_min, p99, slowest, aborted));
    line["size"] = json!({"db_bytes": db_bytes(&cfg), "index_files_bytes": e.files_bytes(), "disk_total_bytes": size_under(&cfg.dir).allocated});
    line["engine_held_bytes"] = e.stats()?["held_vector_bytes"].clone();
    line["close"] = close;
    line["engine_stats"] = e.stats()?;

    // ---- a rebuild while searches and writes go on, then the recall on the same rows. In a pair: after both streams, one at a time
    if let Some(p) = pair.as_mut() {
        let (whole, alone_s) = p.stream_done(aborted)?;
        let stream_wall_s = stream_from.elapsed().as_secs_f64();
        let turn_from = pair::epoch();
        let waited = p.rebuild_turn(pair_wait)?;
        line["pair"] = json!({"partner": p.partner, "partner_whole_stream": whole, "alone_s": alone_s, "stream_wall_s": stream_wall_s, "waited_before_stream_s": waited_for_start, "waited_before_rebuild_s": waited,
            "waits": [[start_wait_from, start_wait_to], [turn_from, pair::epoch()]]});
    }
    // the database's own exact search at the last checkpoint: after the stream's phase and the reading at rest, so in none of the engine's
    // figures, after both streams of a pair, so in none of the partner's, and before the rebuild changes rows
    if !aging && !aborted {
        filtered_out.extend(filtered.exact(&cfg, &filter_truth[10], 10)?);
    }
    line["filtered"] = json!(filtered_out);
    if !aborted && a.get("rebuild").as_deref() != Some("no") {
        let live: Vec<(u32, usize)> = {
            let mut v: Vec<_> = stream.map().iter().map(|(a, b)| (*a, *b)).collect();
            v.sort_unstable();
            v
        };
        let mut r = build_under_load(
            &mut *e,
            &data,
            &live,
            (rate, spare),
            Some(Searches {
                qs: stream_qs,
                effort,
            }),
            mode == "own",
        )?;
        r["recall_after"] = ck(&mut *e, ck_ops.len())?.0["recall"].clone();
        line["rebuild_under_load"] = r;
    }
    if mode != "none" {
        line["checks"] = checks(&mut *e, &cfg, &data, stream.map(), effort, spare)?;
        line["visibility"] = visibility(&mut *e, &mode, &cfg, &data, effort, spare + 2)?;
        line["update_in_place"] = json!(e.update_in_place());
        let probe = [Change::Add {
            id: TEMP_IDS * 2 + 1,
            owner: 0,
            v: data.vec(spare + 1),
        }];
        line["search_beside_writer"] = json!(e.search_beside_writer(&probe, &data.vec(spare + 1))?);
    }
    e.close()?;
    drop(e);

    // ---- a clean close, then an open in a new process
    let child = a.with("effort", &effort.to_string());
    let expect = crate::crash::expect_now(&cfg)?;
    let expect = expect.to_str().ok_or("path")?;
    line["open_after_close"] = crate::crash::open_child(&child.with("expect", expect))?;
    let kills: usize = a.num("kills", 0)?;
    if kills > 0 {
        line["kill"] = crate::crash::killtest(&child, kills)?;
    }
    // a maintenance thread stopped at a close or an index swap may have failed with nobody left to ask
    engine::check_maint()?;
    writeln!(
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(a.req("out")?)?,
        "{line}"
    )?;
    println!("{line}");
    if let Some(p) = pair.as_mut() {
        p.done = true;
    }
    Ok(())
}

fn engine_json(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bakeoff_stream::score::EFFORT_GRID;

    /// An engine whose recall rises smoothly with the effort gets the least effort that reaches the target, within 2 percent.
    #[test]
    fn the_effort_is_the_least_that_reaches_the_target_within_two_percent() {
        let truth: Vec<Vec<u32>> = (0..100).map(|q| (q * 10..q * 10 + 10).collect()).collect();
        for scale in [9.0, 50.0, 230.0] {
            // of 1,000 results so many are right: 1 - exp(-effort / scale)
            let right = |e: f64| (1000.0 * (1.0 - (-e / scale).exp())) as usize;
            let search = |q: usize, e: f64| {
                let hits = right(e) / 100 + usize::from(q < right(e) % 100);
                Ok(truth[q][..hits].iter().map(|x| u64::from(*x)).collect())
            };
            let least = (10..2000).find(|e| right(f64::from(*e)) >= 970).unwrap();
            let (e, r, met, sweep) = tune(&EFFORT_GRID, None, 0.97, &truth, search).unwrap();
            assert!(met && r >= 0.97, "{scale}");
            assert!(
                e >= f64::from(least) && e <= f64::from(least) + (e * EFFORT_STEP).max(1.0),
                "{scale}: {e} for {least}"
            );
            assert!(sweep.iter().any(|s| s["bisect"] == true), "{scale}");
        }
    }
}
