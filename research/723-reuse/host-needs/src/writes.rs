//! `writes`: adds, updates, deletes, and searches at 200 operations per second (the write mix of #723: 1 search per 8 writes) while the
//! engine's own maintenance runs on its own threads, as in ../diskann3-memory/src/tv.rs, and the time each write transaction holds the
//! write lock, by kind.
use crate::arms::{self, Engine};
use crate::states::{State, copy_state, recall};
use crate::{Args, Res, line, line_quiet, lock};
use bakeoff_stream::data::{Bin, NCK, Op, Workload, exact, read_queries};
use bakeoff_stream::pace::Pacer;
use diskann3_memory_proto::Apply;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tiervec::SqliteIndex;

#[derive(Default)]
struct Counts {
    seals: AtomicU64,
    merges: AtomicU64,
    settles: AtomicU64,
    refused: AtomicU64,
    errors: AtomicU64,
    /// each merge that replaced the largest segment
    large: Mutex<Vec<Large>>,
}

/// (start, end) in the clock of the lock records, the rows, and the database before the merge's first write and after its cleanup
struct Large {
    start_us: u64,
    end_us: u64,
    rows: i64,
    before: Value,
    after: Value,
}

fn wal_size(db: &Path) -> u64 {
    std::fs::metadata(format!("{}-wal", db.display())).map_or(0, |m| m.len() / 1_000_000)
}

/// the pages of the database, those on its free list, the size of the -wal file, and the rows of every table of the index
fn snapshot(c: &rusqlite::Connection, db: &Path) -> Res<Value> {
    let number = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0));
    let names: Vec<String> = c
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'ix\\_tv\\_%' ESCAPE '\\'")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut rows = serde_json::Map::new();
    for name in names {
        let count = number(&format!("SELECT count(*) FROM \"{name}\""))?;
        rows.insert(name, count.into());
    }
    Ok(
        json!({"pages": number("PRAGMA page_count")?, "free_pages": number("PRAGMA freelist_count")?, "wal_mb": wal_size(db),
        "rows": rows}),
    )
}

/// the write transactions of one large merge's window: by kind, the slowest one, and the slowest checkpoint
fn window(held: &[lock::Held], from: u64, to: u64) -> Value {
    let inside = || {
        held.iter()
            .filter(|h| h.start_us >= from && h.start_us < to)
    };
    let mut by: BTreeMap<&str, (u64, u64, u64, u64)> = BTreeMap::new();
    for h in inside() {
        let e = by.entry(&h.kind).or_default();
        *e = (e.0 + 1, e.1 + h.us, e.2.max(h.us), e.3 + h.io.write_bytes);
    }
    let by: Vec<Value> = by
        .iter()
        .map(|(k, v)| json!({"kind": k, "count": v.0, "total_ms": ms(v.1), "max_ms": ms(v.2), "write_mb": v.3 as f64 / 1e6}))
        .collect();
    let slowest = |checkpoint: bool| {
        inside()
            .filter(|h| h.checkpoint == checkpoint)
            .max_by_key(|h| h.us)
            .map(|h| record("hold", h))
    };
    json!({"by_kind": by, "slowest": slowest(false), "slowest_checkpoint": slowest(true)})
}

/// (id, rows) of the largest segment
fn largest(c: &rusqlite::Connection) -> Res<(i64, i64)> {
    Ok(c.query_row(
        "SELECT id, n FROM ix_tv_seg ORDER BY n DESC LIMIT 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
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
fn merge_step(ix: &SqliteIndex, c: &rusqlite::Connection, db: &Path, n: &Counts) -> Res<()> {
    for _ in 0..=ix.segment_count(c)? {
        let start_us = lock::now_us();
        let Some(mut plan) = ix.prepare_merge(c, false)? else {
            break;
        };
        let was = largest(c)?.0;
        let before = snapshot(c, db)?;
        ix.stage_merge(c, &mut plan)?;
        let done = ix.publish_merge(c, &plan)?;
        ix.checkpoint_wal(c)?;
        if !done {
            n.refused.fetch_add(1, Relaxed);
            break;
        }
        n.merges.fetch_add(1, Relaxed);
        let (id, rows) = largest(c)?;
        if id != was {
            let end_us = lock::now_us();
            let after = snapshot(c, db)?;
            n.large.lock().unwrap().push(Large {
                start_us,
                end_us,
                rows,
                before,
                after,
            });
        }
    }
    Ok(())
}

/// a host write that waits or runs longer than this is explained
const SLOW_US: u64 = 50_000;

fn ms(us: u64) -> f64 {
    us as f64 / 1e3
}

fn record(t: &str, h: &lock::Held) -> Value {
    json!({"t": t, "kind": h.kind, "at_s": h.start_us as f64 / 1e6, "ms": ms(h.us), "read_ms": ms(h.io.read_us),
        "write_ms": ms(h.io.write_us), "sync_ms": ms(h.io.sync_us), "syncs": h.io.syncs,
        "truncate_ms": ms(h.io.truncate_us), "read_mb": h.io.read_bytes as f64 / 1e6, "write_mb": h.io.write_bytes as f64 / 1e6})
}

/// Who held the write lock while a host write waited for it, from `start_us` for `waited` microseconds: the holds by kind, the longest
/// one, the time that nobody held it (the waiter polls every 250 us), and the longest such gap. A checkpoint does not hold the write lock
/// and is listed apart.
fn slow_wait(held: &[lock::Held], op: usize, start_us: u64, waited: u64, call: u64) -> Value {
    let end = start_us + waited;
    let over = |h: &&lock::Held| !h.host && h.start_us < end && h.start_us + h.us > start_us;
    let mut holds: Vec<&lock::Held> = held.iter().filter(over).filter(|h| !h.checkpoint).collect();
    holds.sort_by_key(|h| h.start_us);
    let (mut covered, mut gap, mut reached) = (0, 0, start_us);
    let mut by: BTreeMap<&str, (u64, u64, u64)> = BTreeMap::new();
    for h in &holds {
        let (a, b) = (h.start_us.max(start_us), (h.start_us + h.us).min(end));
        gap = gap.max(a.saturating_sub(reached));
        reached = reached.max(b);
        covered += b - a;
        let e = by.entry(&h.kind).or_default();
        *e = (e.0 + 1, e.1 + (b - a), e.2 + h.io.sync_us);
    }
    gap = gap.max(end.saturating_sub(reached));
    let by: Vec<Value> = by
        .iter()
        .map(|(k, v)| json!({"kind": k, "holds": v.0, "ms": ms(v.1), "sync_ms": ms(v.2)}))
        .collect();
    let longest = holds.iter().max_by_key(|h| h.us).map(|h| record("hold", h));
    let checkpoints: Vec<Value> = held
        .iter()
        .filter(|h| h.start_us < start_us + call && h.start_us + h.us > start_us)
        .filter(|h| h.checkpoint && h.us > 20_000)
        .map(|h| record("checkpoint", h))
        .collect();
    json!({"t": "slow_wait", "op": op, "at_s": start_us as f64 / 1e6, "wait_ms": ms(waited), "call_ms": ms(call),
        "holds": holds.len(), "held_ms": ms(covered), "free_ms": ms(waited.saturating_sub(covered)), "longest_free_gap_ms": ms(gap),
        "by_kind": by, "longest": longest, "checkpoints": checkpoints})
}

pub fn summary(mut v: Vec<u64>) -> Value {
    v.sort_unstable();
    let at = |p: f64| {
        v.get(((v.len() as f64 * p).ceil() as usize).saturating_sub(1))
            .map_or(0.0, |&x| x as f64 / 1e3)
    };
    json!({"count": v.len(), "p50_ms": at(0.5), "p99_ms": at(0.99), "p999_ms": at(0.999), "max_ms": at(1.0),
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
            let db = s.db.clone();
            threads.push(std::thread::spawn(move || {
                lock::role(if merger { "merge" } else { "seal" });
                while !stop.load(Relaxed) {
                    let r = if merger {
                        merge_step(&ix, &c, &db, &n)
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
    // (op, start in the clock of the lock records, wait for the lock, the whole call), of the host writes that waited or took over 50 ms
    let mut slow: Vec<(usize, u64, u64, u64, u64)> = Vec::new();
    // the -wal file, looked at every 200 operations (once a second) and at every slow write
    let wal = format!("{}-wal", s.db.display());
    let wal_mb = || std::fs::metadata(&wal).map_or(0, |m| m.len() / 1_000_000);
    let mut wal_max = 0;
    let mut wal_seen: Vec<(u64, u64)> = Vec::new();
    let mut host_errors = 0u64;
    lock::record(true);
    let mut p = Pacer::start(rate);
    for i in 1..=ops {
        p.wait_for(i);
        if i % 200 == 0 {
            let now = wal_mb();
            wal_max = wal_max.max(now);
            wal_seen.push((lock::now_us(), now));
        }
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
        let start_us = lock::now_us();
        let mut waited = 0;
        let r = (|| -> Res<()> {
            c.execute_batch("BEGIN IMMEDIATE")?;
            waited = t.elapsed().as_micros() as u64;
            waits.push(waited);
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
        let call = t.elapsed().as_micros() as u64;
        if waited > SLOW_US || call > SLOW_US {
            slow.push((i, start_us, waited, call, wal_mb()));
        }
        write_call.push(call);
        write_due.push(p.latency_us(t.elapsed().as_micros() as u64));
    }
    let seconds = p.elapsed().as_secs_f64();
    // a merge that runs on past this ran partly without host writes
    let end_us = lock::now_us();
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

    let held = lock::take();
    let mut kinds: BTreeMap<&str, Vec<&lock::Held>> = BTreeMap::new();
    for h in &held {
        kinds.entry(&h.kind).or_default().push(h);
    }
    let out = a.req("out");
    for (kind, v) in kinds {
        let mut m = summary(v.iter().map(|h| h.us).collect());
        let o = m.as_object_mut().ok_or("summary")?;
        let ms =
            |f: &dyn Fn(&lock::Held) -> u64| v.iter().map(|h| f(h)).max().unwrap_or(0) as f64 / 1e3;
        o.insert("read_max_ms".into(), ms(&|h| h.io.read_us).into());
        o.insert("write_max_ms".into(), ms(&|h| h.io.write_us).into());
        o.insert("sync_max_ms".into(), ms(&|h| h.io.sync_us).into());
        o.insert(
            "sync_total_ms".into(),
            (v.iter().map(|h| h.io.sync_us).sum::<u64>() as f64 / 1e3).into(),
        );
        o.insert(
            "read_mb".into(),
            (v.iter().map(|h| h.io.read_bytes).sum::<u64>() / 1_000_000).into(),
        );
        o.insert(
            "write_mb".into(),
            (v.iter().map(|h| h.io.write_bytes).sum::<u64>() / 1_000_000).into(),
        );
        o.insert("t".into(), "lock".into());
        o.insert("arm".into(), s.kind.name().into());
        o.insert("n".into(), s.n.into());
        o.insert("kind".into(), kind.into());
        line(&out, m)?;
    }
    // every maintenance transaction over 20 ms
    for h in held.iter().filter(|h| !h.host && h.us > 20_000) {
        line_quiet(&out, record("txn", h))?;
    }
    for large in n.large.lock().unwrap().iter() {
        let (start_us, end_us) = (large.start_us, large.end_us);
        line(&out, {
            // the cleanup of that merge: from the start of its first delete to the end of its last one
            let clean: Vec<&lock::Held> = held
                .iter()
                .filter(|h| {
                    h.kind == "cleanup of images (merge thread)"
                        && h.start_us >= start_us
                        && h.start_us < end_us
                })
                .collect();
            let from = clean.iter().map(|h| h.start_us).min().unwrap_or(0);
            let to = clean.iter().map(|h| h.start_us + h.us).max().unwrap_or(0);
            let wal_max = wal_seen
                .iter()
                .filter(|w| w.0 >= start_us && w.0 <= end_us)
                .map(|w| w.1)
                .max();
            json!({"t": "large_merge", "at_s": start_us as f64 / 1e6, "seconds": (end_us - start_us) as f64 / 1e6, "rows": large.rows,
                    "cleanup_s": (to - from) as f64 / 1e6, "cleanup_holds": clean.len(),
                    "cleanup_held_ms": ms(clean.iter().map(|h| h.us).sum()),
                    "cleanup_write_mb": clean.iter().map(|h| h.io.write_bytes).sum::<u64>() as f64 / 1e6,
                    "wal_max_mb": wal_max, "before": large.before, "after": large.after,
                    "window": window(&held, start_us, end_us)})
        })?;
    }
    for &(op, start_us, waited, call, wal_now) in &slow {
        let mut v = slow_wait(&held, op, start_us, waited, call);
        v["wal_mb"] = wal_now.into();
        line_quiet(&out, v)?;
    }
    line(
        &out,
        json!({"t": "stream", "arm": s.kind.name(), "n": s.n, "ops": ops, "seconds": seconds, "end_at_s": end_us as f64 / 1e6, "rate": ops as f64 / seconds,
            "wal_max_mb": wal_max, "lock_wait": summary(waits), "write_call": summary(write_call), "write_due": summary(write_due),
            "search_call": summary(search_call), "recall_end": recall(&got, &truth),
            "seals": n.seals.load(Relaxed), "merges": n.merges.load(Relaxed), "settles": n.settles.load(Relaxed),
            "refused": n.refused.load(Relaxed), "snapshots": snapshots, "trim_busy": trim_busy,
            "errors": n.errors.load(Relaxed) + dk_errors + host_errors}),
    )
}
