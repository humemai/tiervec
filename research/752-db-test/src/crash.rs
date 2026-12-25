//! Open and kill: `open` opens the database in a new process and times it to the first correct search, then checks the index against the
//! table; `crash-writer` writes mixed transactions and says what it committed; `killtest` kills it with SIGKILL at random moments.
use crate::Args;
use crate::db::{self, Change};
use crate::engine::{self, Config};
use crate::run::{Data, build_quiet, load_table};
use bakeoff_stream::Res;
use bakeoff_stream::data::{K, dot, read_queries};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// ids of the rows that the crash writer adds
const CRASH_IDS: u64 = 1 << 29;

fn hash(v: &[f32]) -> u64 {
    v.iter().fold(0xCBF2_9CE4_8422_2325, |h, x| {
        (h ^ u64::from(x.to_bits())).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

struct Row {
    /// a hash of the vector: the table is never held whole in memory
    h: u64,
    stamp: Option<i64>,
}
fn table(cfg: &Config) -> Res<BTreeMap<u64, Row>> {
    let c = db::open(&db::file(&cfg.dir), cfg.sync, false)?;
    let mut s =
        c.prepare("SELECT i.id, i.v, d.stamp FROM items i LEFT JOIN docs d ON d.id = i.id")?;
    let mut rows = s.query([])?;
    let mut out = BTreeMap::new();
    while let Some(r) = rows.next()? {
        out.insert(
            r.get::<_, i64>(0)? as u64,
            Row {
                h: hash(&db::floats(r.get_ref(1)?.as_blob()?)),
                stamp: r.get(2)?,
            },
        );
    }
    // the crash writer adds and deletes a row and its docs row in one transaction
    let alone: i64 = c.query_row(
        "SELECT count(*) FROM docs d WHERE d.id >= ?1 AND d.id < ?2 AND NOT EXISTS (SELECT 1 FROM items i WHERE i.id = d.id)",
        [CRASH_IDS as i64, 2 * CRASH_IDS as i64],
        |r| r.get(0),
    )?;
    if alone != 0 {
        return Err(format!(
            "{alone} docs rows without their item: a mixed transaction was applied in part"
        )
        .into());
    }
    Ok(out)
}

/// What the writer had committed: the rows as `id -> [vector hash, stamp]`, the operation that was in flight, and the ids it deleted or changed.
fn check_expected(rows: &BTreeMap<u64, Row>, expect: &Value) -> (u64, u64) {
    let mut want: BTreeMap<u64, (u64, i64)> = expect["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| Some((r[0].as_u64()?, (r[1].as_u64()?, r[2].as_i64()?))))
        .collect();
    let have: BTreeMap<u64, (u64, i64)> = rows
        .iter()
        .map(|(id, r)| (*id, (r.h, r.stamp.unwrap_or(-1))))
        .collect();
    let differ = |w: &BTreeMap<u64, (u64, i64)>| {
        let missing = w.iter().filter(|(k, v)| have.get(k) != Some(v)).count() as u64;
        let extra = have.keys().filter(|k| !w.contains_key(k)).count() as u64;
        (missing, extra)
    };
    let mut got = differ(&want);
    // the operation in flight at the kill may have committed
    let f = &expect["in_flight"];
    if got != (0, 0)
        && let Some(id) = f[0].as_u64()
    {
        match (f[1].as_u64(), f[2].as_i64()) {
            (Some(h), Some(s)) => want.insert(id, (h, s)),
            _ => want.remove(&id),
        };
        got = differ(&want);
    }
    got
}

/// What the table holds now, written for the child of a clean close to compare with.
pub fn expect_now(cfg: &Config) -> Res<std::path::PathBuf> {
    let rows: Vec<Value> = table(cfg)?
        .iter()
        .map(|(id, r)| json!([id, r.h, r.stamp.unwrap_or(-1)]))
        .collect();
    let path = cfg.dir.join("expect.json");
    std::fs::write(&path, json!({"rows": rows, "in_flight": null}).to_string())?;
    Ok(path)
}

pub fn open_cmd(a: &Args) -> Res<()> {
    let data = Data::open(&a.req("pool")?)?;
    let cfg = Config::from_args(a, data.bin.d, a.num("n", 0)?)?;
    let qs = read_queries(&a.req("queries")?, 100)?;
    let effort: f64 = a.num("effort", 80.0)?;
    let phase = crate::meter::Meter::start();
    let t = Instant::now();
    let (mut e, opened) = engine::open(&a.req("mode")?, &cfg, false)?;
    let open_s = t.elapsed().as_secs_f64();
    let first = e.search(&qs[0], K, effort)?;
    let first_s = t.elapsed().as_secs_f64();
    let phase = phase.end(0.0);

    let rows = table(&cfg)?;
    let expect: Value = match a.get("expect") {
        Some(p) => serde_json::from_str(&std::fs::read_to_string(p)?)?,
        None => Value::Null,
    };
    let (missing, extra) = if expect.is_null() {
        (0, 0)
    } else {
        check_expected(&rows, &expect)
    };
    let mut returned_gone = first.iter().filter(|id| !rows.contains_key(id)).count() as u64;
    let top = e.effort_grid().last().copied().unwrap_or(effort);
    // rows changed before the kill first, then a spread over the table: each must be found by its own vector
    let touched: Vec<u64> = expect["touched"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .collect();
    let step = (rows.len() / 100).max(1);
    let sample: HashSet<u64> = touched
        .iter()
        .rev()
        .take(200)
        .copied()
        .chain(rows.keys().step_by(step).copied())
        .collect();
    let conn = db::open(&db::file(&cfg.dir), cfg.sync, false)?;
    let (mut asked, mut unfound) = (0u64, 0u64);
    for id in &sample {
        let Some(r) = db::row(&conn, *id)? else {
            continue;
        };
        let got = e.search(&r.1, K, top)?;
        asked += 1;
        unfound += u64::from(!got.contains(id));
        returned_gone += got.iter().filter(|g| !rows.contains_key(g)).count() as u64;
    }
    // the deleted rows, asked for by the vector they had
    for d in expect["deleted"].as_array().into_iter().flatten().take(200) {
        if let Some(id) = d[0].as_u64() {
            let v: Vec<f32> = serde_json::from_value(d[1].clone())?;
            returned_gone += u64::from(e.search(&v, K, top)?.contains(&id));
        }
    }
    // recall over the table as it is now
    let norm = |v: &[f32]| {
        if cfg.metric == "l2" {
            1.0
        } else {
            1.0 / dot(v, v).sqrt().max(1e-20)
        }
    };
    // one pass over the table, keeping the nearest of each query
    let mut best: Vec<Vec<(f32, u64)>> = vec![Vec::new(); qs.len()];
    let mut s = conn.prepare("SELECT id, v FROM items")?;
    let mut all = s.query([])?;
    while let Some(r) = all.next()? {
        let id = r.get::<_, i64>(0)? as u64;
        let v = db::floats(r.get_ref(1)?.as_blob()?);
        let (inv, sq) = (norm(&v), dot(&v, &v));
        for (q, best) in qs.iter().zip(&mut best) {
            let d = dot(q, &v);
            let score = if cfg.metric == "l2" {
                2.0 * d - sq
            } else {
                d * inv
            };
            if best.len() < K || score > best[K - 1].0 {
                let at = best.partition_point(|b| b.0 >= score);
                best.insert(at, (score, id));
                best.truncate(K);
            }
        }
    }
    let mut hits = 0usize;
    for (q, best) in qs.iter().zip(&best) {
        let got = e.search(q, K, effort)?;
        returned_gone += got.iter().filter(|g| !rows.contains_key(g)).count() as u64;
        hits += got
            .iter()
            .filter(|g| best.iter().any(|b| b.1 == **g))
            .count();
    }
    let recall = hits as f64 / (qs.len() * K) as f64;
    let index_check = e.check_index()?;
    drop(e);
    engine::check_maint()?;
    println!(
        "{}",
        json!({"index_check": index_check, "source": opened.source, "replayed": opened.replayed, "open_s": open_s, "first_search_s": first_s, "phase": phase,
               "first_search_rows": first.len(), "rows": rows.len(), "committed_rows_wrong": missing,
               "rows_not_committed": extra, "deleted_returned": returned_gone, "self_asked": asked, "self_not_found": unfound, "recall": recall})
    );
    Ok(())
}

fn child(a: &Args, sub: &str) -> Res<Command> {
    let mut c = Command::new(std::env::current_exe()?);
    c.arg(sub).args(a.argv());
    Ok(c)
}

pub fn open_child(a: &Args) -> Res<Value> {
    let out = child(a, "open")?.stderr(Stdio::inherit()).output()?;
    let text = String::from_utf8(out.stdout)?;
    if !out.status.success() {
        return Err(format!("open failed: {}", out.status).into());
    }
    Ok(serde_json::from_str(
        text.lines().last().ok_or("open said nothing")?,
    )?)
}

/// Mixed transactions until killed: a `try` line before each and an `ack` after its commit.
pub fn writer_cmd(a: &Args) -> Res<()> {
    let data = Data::open(&a.req("pool")?)?;
    let cfg = Config::from_args(a, data.bin.d, a.num("n", 0)?)?;
    let round: u64 = a.num("round", 0)?;
    let stage = a.get("die-in-save");
    let replace = stage.as_deref().is_some_and(|s| s.starts_with("replac"));
    if let Some(stage) = stage {
        crate::common::die_in_save(stage);
    }
    let (mut e, _) = engine::open(&a.req("mode")?, &cfg, false)?;
    let mut live: Vec<u64> = table(&cfg)?.into_keys().collect();
    let mut rng = 0x9E37_79B9_7F4A_7C15u64 ^ (round + 1).wrapping_mul(0xD1B5_4A32_D192_ED03);
    let mut out = std::io::stdout().lock();
    writeln!(out, "ready")?;
    out.flush()?;
    if replace {
        // two clean closes with no write between: whether or not a save of this position exists already, one of them puts a save where one is
        e.close()?;
        e.close()?;
    }
    let roll_back = a.req("mode")? == "qdrant-own";
    for op in 1u64.. {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let (kind, at) = (rng % 100, (rng >> 8) as usize % live.len());
        let pi = (rng >> 32) as usize % data.rows;
        let stamp = (round + 1) * 10_000_000 + op;
        let (id, change) = if kind < 40 || live.len() < 20 {
            let id = CRASH_IDS + (round + 1) * 1_000_000 + op;
            live.push(id);
            (
                id,
                Change::Add {
                    id,
                    owner: 0,
                    v: data.vec(pi),
                },
            )
        } else if kind < 70 {
            (
                live[at],
                Change::Update {
                    id: live[at],
                    v: data.vec(pi),
                },
            )
        } else {
            let id = live.swap_remove(at);
            (id, Change::Delete { id })
        };
        if roll_back && op % 97 == 0 {
            // a transaction that adds a row and rolls back: it must be in neither the table nor the index
            e.write_rolled_back(&[Change::Add {
                id: CRASH_IDS * 2 + (round + 1) * 1_000_000 + op,
                owner: 0,
                v: data.vec(pi),
            }])?;
        }
        let gone = matches!(change, Change::Delete { .. });
        writeln!(out, "try {id} {} {pi} {stamp}", u8::from(gone))?;
        out.flush()?;
        e.write(&[
            change,
            Change::Doc {
                id,
                stamp: (!gone).then_some(stamp),
            },
        ])?;
        writeln!(out, "ack")?;
        out.flush()?;
    }
    Ok(())
}

/// `rounds` kills. The database of `--dir` is used; when there is none, the first `--n` pool rows are loaded and indexed.
pub fn killtest(a: &Args, rounds: usize) -> Res<Value> {
    let data = Data::open(&a.req("pool")?)?;
    let cfg = Config::from_args(a, data.bin.d, a.num("n", 0)?)?;
    let mode = a.req("mode")?;
    if !db::file(&cfg.dir).exists() {
        let rows: Vec<(u32, usize)> = (0..a.num("n", 1000usize)?)
            .map(|i| (i as u32 + 1, i))
            .collect();
        load_table(&cfg, &data, &rows, &[])?;
        let (mut e, _) = engine::open(&mode, &cfg, true)?;
        build_quiet(&mut *e)?;
        e.close()?;
    }
    // a small save interval, so that kills also fall into saves
    let writer = a.with("save-every", &a.num("kill-save-every", 500u64)?.to_string());
    let mut seed: u64 = a.num("kill-seed", std::process::id() as u64 | 1)?;
    let expect_path = cfg.dir.join("expect.json");
    let mut out = Vec::new();
    for round in 0..rounds {
        let base = table(&cfg)?;
        let mut rows: BTreeMap<u64, (u64, i64)> = base
            .iter()
            .map(|(id, r)| (*id, (r.h, r.stamp.unwrap_or(-1))))
            .collect();
        // a read snapshot from before the writer starts: the vectors of the rows it deletes are read from it
        let snap = db::open(&db::file(&cfg.dir), cfg.sync, false)?;
        snap.execute_batch("BEGIN")?;
        snap.query_row("SELECT count(*) FROM items WHERE id < 2", [], |r| {
            r.get::<_, i64>(0)
        })?;
        let mut proc = child(&writer.with("round", &round.to_string()), "crash-writer")?
            .stdout(Stdio::piped())
            .spawn()?;
        let pipe = proc.stdout.take().ok_or("no pipe")?;
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        // a library without a save builds 1,000,000 rows again before it is ready; a child that exits ends the wait at once
        if rx.recv_timeout(Duration::from_secs(4 * 3600))? != "ready" {
            return Err("the writer did not start".into());
        }
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let wait = 50 + seed % a.num("kill-window-ms", 3000u64)?;
        let in_save = a.get("die-in-save").is_some();
        if in_save {
            // the writer kills itself inside the publishing of its first save
            let t = Instant::now();
            while proc.try_wait()?.is_none() && t.elapsed() < Duration::from_secs(120) {
                std::thread::sleep(Duration::from_millis(10));
            }
        } else {
            std::thread::sleep(Duration::from_millis(wait));
        }
        let alive = proc.try_wait()?.is_none();
        proc.kill()?;
        let status = proc.wait()?;
        let _ = reader.join();
        let died_in_save = in_save && !alive && status.signal() == Some(9);
        if in_save && !died_in_save {
            return Err(format!("the writer did not die inside a save: {status}").into());
        }
        if !in_save && !alive {
            return Err("the writer ended by itself".into());
        }
        let (mut in_flight, mut acked, mut touched, mut deleted) =
            (None::<Vec<u64>>, 0u64, Vec::new(), BTreeMap::new());
        let mut vectors: BTreeMap<u64, Vec<f32>> = BTreeMap::new();
        for line in rx.try_iter() {
            let p: Vec<&str> = line.split_whitespace().collect();
            match p.as_slice() {
                ["try", rest @ ..] => {
                    in_flight = Some(rest.iter().map(|x| x.parse()).collect::<Result<_, _>>()?)
                }
                ["ack"] => {
                    let f = in_flight.take().ok_or("an ack without a try")?;
                    let (id, gone, pi, stamp) = (f[0], f[1] == 1, f[2], f[3]);
                    if gone {
                        rows.remove(&id);
                        let was = match vectors.remove(&id) {
                            Some(v) => Some(v),
                            None => db::row(&snap, id)?.map(|r| r.1),
                        };
                        deleted.insert(id, was);
                    } else {
                        rows.insert(id, (hash(&data.vec(pi as usize)), stamp as i64));
                        vectors.insert(id, data.vec(pi as usize));
                        touched.push(id);
                    }
                    acked += 1;
                }
                _ => return Err(format!("the writer said {line}").into()),
            }
        }
        let flight = in_flight.map_or(Value::Null, |f| {
            if f[1] == 1 {
                json!([f[0], null, null])
            } else {
                json!([f[0], hash(&data.vec(f[2] as usize)), f[3]])
            }
        });
        let expect = json!({
            "rows": rows.iter().map(|(id, (h, s))| json!([id, h, s])).collect::<Vec<_>>(), "in_flight": flight, "touched": touched,
            // the deleted rows and the vectors they had
            "deleted": deleted.iter().take(200).filter_map(|(id, v)| Some(json!([id, v.as_ref()?]))).collect::<Vec<_>>(),
        });
        std::fs::write(&expect_path, expect.to_string())?;
        snap.execute_batch("COMMIT")?;
        drop(snap);
        let mut r = open_child(&a.with("expect", expect_path.to_str().ok_or("path")?))?;
        r["killed_after_ms"] = json!((!in_save).then_some(wait));
        r["committed_ops"] = json!(acked);
        r["died_in_save"] = json!(died_in_save);
        out.push(r);
    }
    Ok(json!(out))
}

pub fn killtest_cmd(a: &Args) -> Res<()> {
    let r = killtest(a, a.num("kills", 3)?)?;
    engine::check_maint()?;
    println!("{r}");
    Ok(())
}
