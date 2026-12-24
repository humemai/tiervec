//! `writes`: adds, updates, deletes, and searches at 200 operations per second (the write mix of #723: 1 search per 8 writes) while the
//! engine's own maintenance runs on its own threads, as in ../diskann3-memory/src/tv.rs, and the time each write transaction holds the
//! write lock, by kind.
use crate::arms::{self, Engine};
use crate::states::{State, copy_state, recall};
use crate::{Args, Res, line, lock};
use bakeoff_stream::data::{Bin, NCK, Op, Workload, exact, read_queries};
use bakeoff_stream::pace::Pacer;
use diskann3_memory_proto::Apply;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use tiervec::SqliteIndex;

#[derive(Default)]
struct Counts {
    seals: AtomicU64,
    merges: AtomicU64,
    settles: AtomicU64,
    refused: AtomicU64,
    errors: AtomicU64,
}

// the steps of ../diskann3-memory/src/tv.rs
fn seal_step(ix: &SqliteIndex, c: &rusqlite::Connection, tail_limit: usize, n: &Counts) -> Res<()> {
    if ix.tail_rows(c)? >= tail_limit
        && let Some(mut plan) = ix.prepare_seal(c)?
    {
        ix.stage_seal(c, &mut plan)?;
        if ix.publish(c, &plan)? {
            n.seals.fetch_add(1, Relaxed);
        } else {
            n.refused.fetch_add(1, Relaxed);
        }
        ix.checkpoint_wal(c)?;
    }
    if ix.settle_due(c)? && ix.settle(c)? {
        n.settles.fetch_add(1, Relaxed);
    }
    Ok(())
}
fn merge_step(ix: &SqliteIndex, c: &rusqlite::Connection, n: &Counts) -> Res<()> {
    for _ in 0..=ix.segment_count(c)? {
        let Some(mut plan) = ix.prepare_merge(c, false)? else {
            break;
        };
        ix.stage_merge(c, &mut plan)?;
        let done = ix.publish_merge(c, &plan)?;
        ix.checkpoint_wal(c)?;
        if !done {
            n.refused.fetch_add(1, Relaxed);
            break;
        }
        n.merges.fetch_add(1, Relaxed);
    }
    Ok(())
}

pub fn summary(mut v: Vec<u64>) -> Value {
    v.sort_unstable();
    let at = |p: f64| {
        v.get(((v.len() as f64 * p).ceil() as usize).saturating_sub(1))
            .map_or(0.0, |&x| x as f64 / 1e3)
    };
    json!({"count": v.len(), "p50_ms": at(0.5), "p99_ms": at(0.99), "max_ms": at(1.0),
        "total_ms": v.iter().sum::<u64>() as f64 / 1e3})
}

/// `writes --from D --dir W --ops N --rate R --pool P --queries Q --out F`
pub fn writes_cmd(a: &Args) -> Res<()> {
    lock::install()?;
    lock::role("host");
    let dir = a.req("dir");
    copy_state(Path::new(&a.req("from")), Path::new(&dir))?;
    let s = State::read(&dir)?;
    let ops: usize = a.num("ops", None);
    let rate: f64 = a.num("rate", Some(200.0));
    let bin = Bin::open(&a.req("pool"))?;
    let queries = read_queries(&a.req("queries"), 5000)?;
    let c = arms::open_db(s.kind, &s.db)?;
    let mut e = Engine::open(s.kind, &c, &s.db, bin.d, Apply::Background)?;
    // the first search reads the index; it is not part of the stream
    e.search(&c, &queries[0], s.effort)?;

    let stop = Arc::new(AtomicBool::new(false));
    let n = Arc::new(Counts::default());
    let mut threads = Vec::new();
    if s.kind.is_tv() {
        let ix = Arc::new(SqliteIndex::open(&c, "ix", arms::tv_config(s.kind))?);
        let tail_limit = arms::tv_config(s.kind).tail_limit as usize;
        for merger in [false, true] {
            let ix = ix.clone();
            let c = arms::maintenance_conn(&s.db)?;
            let (stop, n) = (stop.clone(), n.clone());
            threads.push(std::thread::spawn(move || {
                lock::role(if merger { "merge" } else { "seal" });
                while !stop.load(Relaxed) {
                    let r = if merger {
                        merge_step(&ix, &c, &n)
                    } else {
                        seal_step(&ix, &c, tail_limit, &n)
                    };
                    let pause = match r {
                        Ok(()) => 20,
                        Err(e) => {
                            eprintln!("maintenance (merger {merger}): {e}");
                            n.errors.fetch_add(1, Relaxed);
                            100
                        }
                    };
                    std::thread::sleep(Duration::from_millis(pause));
                }
            }));
        }
    }

    let mut w = Workload::new(1, s.n, 5000, "write");
    let mut waits = Vec::new();
    let (mut write_call, mut write_due, mut search_call) = (Vec::new(), Vec::new(), Vec::new());
    let mut host_errors = 0u64;
    lock::record(true);
    let mut p = Pacer::start(rate);
    for i in 1..=ops {
        p.wait_for(i);
        let t = Instant::now();
        let (sql, id, v) = match w.next_op() {
            Op::Search(q) => {
                e.search(&c, &queries[q], s.effort)?;
                search_call.push(t.elapsed().as_micros() as u64);
                continue;
            }
            Op::Add(id, pi) => (arms::sql_add(s.kind), id, Some(bin.bytes(pi))),
            Op::Update(id, pi) => (arms::sql_update(s.kind), id, Some(bin.bytes(pi))),
            Op::Delete(id) => (arms::sql_delete(s.kind), id, None),
        };
        let r = (|| -> Res<()> {
            c.execute_batch("BEGIN IMMEDIATE")?;
            waits.push(t.elapsed().as_micros() as u64);
            arms::write(&c, sql, id, v.as_deref())?;
            c.execute_batch("COMMIT")?;
            Ok(())
        })();
        if let Err(err) = r {
            eprintln!("host write: {err}");
            host_errors += 1;
            if !c.is_autocommit() {
                c.execute_batch("ROLLBACK")?;
            }
        }
        write_call.push(t.elapsed().as_micros() as u64);
        write_due.push(p.latency_us(t.elapsed().as_micros() as u64));
    }
    let seconds = p.elapsed().as_secs_f64();
    stop.store(true, Relaxed);
    for t in threads {
        let _ = t.join();
    }
    let (mut snapshots, mut trim_busy, mut dk_errors) = (0, 0, 0);
    if let Engine::Dkm(ix) = &e {
        let st = ix.stats();
        (snapshots, trim_busy, dk_errors) = (st.snapshots, st.trim_busy, st.errors);
    }
    lock::record(false);
    let truth = exact(&bin, &queries[..NCK], &w.map, false);
    let got: Vec<Vec<u32>> = queries[..NCK]
        .iter()
        .map(|q| e.search(&c, q, s.effort))
        .collect::<Res<_>>()?;
    drop(e);

    let mut kinds: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for (k, us) in lock::take() {
        kinds.entry(k).or_default().push(us);
    }
    let out = a.req("out");
    for (kind, v) in kinds {
        let mut m = summary(v);
        let o = m.as_object_mut().ok_or("summary")?;
        o.insert("t".into(), "lock".into());
        o.insert("arm".into(), s.kind.name().into());
        o.insert("n".into(), s.n.into());
        o.insert("kind".into(), kind.into());
        line(&out, m)?;
    }
    line(
        &out,
        json!({"t": "stream", "arm": s.kind.name(), "n": s.n, "ops": ops, "seconds": seconds, "rate": ops as f64 / seconds,
            "lock_wait": summary(waits), "write_call": summary(write_call), "write_due": summary(write_due),
            "search_call": summary(search_call), "recall_end": recall(&got, &truth),
            "seals": n.seals.load(Relaxed), "merges": n.merges.load(Relaxed), "settles": n.settles.load(Relaxed),
            "refused": n.refused.load(Relaxed), "snapshots": snapshots, "trim_busy": trim_busy,
            "errors": n.errors.load(Relaxed) + dk_errors + host_errors}),
    )
}

