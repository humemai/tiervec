//! `interrupt`: can a first search, a seal's build, and a merge's build be stopped, how long until the call returns, and is the index
//! usable after it. `fork`: what a child of `fork()` can do with an open index.
use crate::arms::{self, Engine, Kind};
use crate::states::{State, copy_state, recall};
use crate::{Args, Res, line};
use bakeoff_stream::data::{Bin, NCK, exact, read_queries};
use diskann3_memory_proto::{Apply, Index};
use rusqlite::Connection;
use serde_json::json;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};
use tiervec::{Scratch, SearchParams, SqliteIndex};

const FRACTIONS: [f64; 5] = [0.1, 0.3, 0.5, 0.7, 0.9];

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// Runs `f`; another thread calls `stop` after `delay`. Returns the result, the time of the call, and the time from the stop to the
/// return (`None` when the call ended before the stop).
fn stopped_after<T>(
    delay: Duration,
    stop: impl FnOnce() + Send,
    f: impl FnOnce() -> T,
) -> (T, f64, Option<f64>) {
    let done = AtomicBool::new(false);
    let at = Mutex::new(None);
    std::thread::scope(|sc| {
        let t = Instant::now();
        let (done, at) = (&done, &at);
        let h = sc.spawn(move || {
            while t.elapsed() < delay {
                if done.load(SeqCst) {
                    return;
                }
                std::thread::sleep(
                    Duration::from_micros(100).min(delay.saturating_sub(t.elapsed())),
                );
            }
            if !done.load(SeqCst) {
                *at.lock().unwrap() = Some(Instant::now());
                stop();
            }
        });
        let r = f();
        let end = Instant::now();
        done.store(true, SeqCst);
        h.join().unwrap();
        let back = at
            .lock()
            .unwrap()
            .and_then(|a| end.checked_duration_since(a))
            .map(ms);
        (r, ms(end - t), back)
    })
}

fn integrity(c: &Connection) -> Res<String> {
    Ok(c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?)
}

struct Out<'a> {
    file: String,
    arm: &'a str,
    n: usize,
}
struct Trial<'a> {
    op: &'a str,
    how: &'a str,
    at: f64,
    base_ms: f64,
}
impl Out<'_> {
    fn trial(
        &self,
        t: Trial,
        outcome: &str,
        took_ms: f64,
        return_ms: Option<f64>,
        after: &str,
    ) -> Res<()> {
        line(
            &self.file,
            json!({"t": "interrupt", "arm": self.arm, "n": self.n, "op": t.op, "how": t.how, "at": t.at, "base_ms": t.base_ms,
                "outcome": outcome, "took_ms": took_ms, "return_ms": return_ms, "after": after}),
        )
    }
}

const SQL: &str = "sqlite3_interrupt";

fn outcome<T, E: std::fmt::Display>(r: &Result<T, E>) -> String {
    match r {
        Ok(_) => "ran to the end".into(),
        Err(e) => format!("error: {e}").replace('\n', " "),
    }
}
fn same<T: PartialEq, E>(r: Result<T, E>, want: &T) -> &'static str {
    match r {
        Ok(g) if g == *want => "same answer",
        Ok(_) => "another answer",
        Err(_) => "error",
    }
}

/// `interrupt --dir D --search-dir B --work W --pool P --queries Q --out F`: D is a freshly loaded state, B one with a backlog.
pub fn interrupt_cmd(a: &Args) -> Res<()> {
    let s = State::read(&a.req("search-dir"))?;
    let out = Out {
        file: a.req("out"),
        arm: s.kind.name(),
        n: s.n,
    };
    let bin = Bin::open(&a.req("pool"))?;
    let queries = read_queries(&a.req("queries"), NCK + 1)?;
    match s.kind {
        Kind::Dkm => dkm(a, &s, &out, &bin, &queries),
        Kind::Vec1 => vec1(&s, &out, &bin, &queries),
        _ => tv(a, &s, &out, &bin, &queries),
    }
}

fn tv(a: &Args, s: &State, out: &Out, bin: &Bin, queries: &[Vec<f32>]) -> Res<()> {
    let cfg = arms::tv_config(s.kind);
    let q = &queries[NCK];
    let fresh = || -> Res<(Connection, SqliteIndex)> {
        let c = arms::open_db(s.kind, &s.db)?;
        let ix = SqliteIndex::open(&c, "ix", cfg.clone())?;
        Ok((c, ix))
    };
    let effort = s.effort;
    let find = |c: &Connection, ix: &SqliteIndex| {
        let p = SearchParams::new(10, effort).compact_ef(effort);
        ix.search(c, q, &p, &mut Scratch::new())
            .map(|h| h.iter().map(|h| h.id).collect::<Vec<i64>>())
    };

    // the first search of a new handle
    let mut base = Vec::new();
    let mut want = Vec::new();
    for _ in 0..3 {
        let (c, ix) = fresh()?;
        let t = Instant::now();
        want = find(&c, &ix)?;
        base.push(ms(t.elapsed()));
    }
    base.sort_by(f64::total_cmp);
    let base = base[1];
    for how in [SQL, "cancel flag"] {
        for at in FRACTIONS {
            let (c, ix) = fresh()?;
            let flag = AtomicBool::new(false);
            let cancel = || flag.load(SeqCst);
            let plain = SearchParams::new(10, effort).compact_ef(effort);
            let p = if how == SQL {
                plain
            } else {
                plain.context(&cancel)
            };
            let h = c.get_interrupt_handle();
            let mut sc = Scratch::new();
            let (r, took, back) = stopped_after(
                Duration::from_secs_f64(base * at / 1e3),
                || {
                    if how == SQL {
                        h.interrupt();
                    } else {
                        flag.store(true, SeqCst);
                    }
                },
                || ix.search(&c, q, &p, &mut sc),
            );
            let after = same(find(&c, &ix), &want);
            out.trial(
                Trial {
                    op: "first search",
                    how,
                    at,
                    base_ms: base,
                },
                &outcome(&r),
                took,
                back,
                after,
            )?;
        }
    }

    // a seal's build: a fifth of the rows more in the tail
    let work = a.req("work");
    copy_state(Path::new(&a.req("dir")), Path::new(&work))?;
    let w = State::read(&work)?;
    let c = arms::open_db(w.kind, &w.db)?;
    let added = (w.n / 5).max(2000);
    let mut live = w.live();
    let tx = c.unchecked_transaction()?;
    for i in 0..added {
        let id = (w.n + 1 + i) as u32;
        arms::write(&tx, arms::sql_add(w.kind), id, Some(&bin.bytes(w.n + i)))?;
        live.insert(id, w.n + i);
    }
    tx.commit()?;
    let ix = SqliteIndex::open(&c, "ix", cfg.clone())?;
    let want = find(&c, &ix)?;

    let t = Instant::now();
    let marks: Mutex<Option<(f64, f64)>> = Mutex::new(None);
    let tick = || {
        let now = ms(t.elapsed());
        let mut m = marks.lock().unwrap();
        *m = Some((m.map_or(now, |x| x.0), now));
    };
    ix.prepare_seal_observed(&c, &tick)?
        .ok_or("no tail to seal")?;
    let total = ms(t.elapsed());
    let (from, to) = marks.lock().unwrap().ok_or("the build made no tick")?;
    line(
        &out.file,
        json!({"t": "seal_parts", "arm": out.arm, "n": out.n, "rows": added, "read_ms": from, "build_ms": to - from,
            "after_build_ms": total - to, "total_ms": total}),
    )?;
    for at in FRACTIONS {
        let h = c.get_interrupt_handle();
        let (r, took, back) = stopped_after(
            Duration::from_secs_f64(total * at / 1e3),
            move || h.interrupt(),
            || ix.prepare_seal(&c),
        );
        let what = outcome(&r);
        let after = same(find(&c, &ix), &want);
        out.trial(
            Trial {
                op: "seal build",
                how: SQL,
                at,
                base_ms: total,
            },
            &what,
            took,
            back,
            after,
        )?;
    }

    // the staging of the seal's image (short write transactions before the publish)
    let mut plan = ix.prepare_seal(&c)?.ok_or("no tail")?;
    let h = c.get_interrupt_handle();
    let (r, took, back) = stopped_after(
        Duration::from_millis(2),
        move || h.interrupt(),
        || ix.stage_seal(&c, &mut plan),
    );
    let what = outcome(&r);
    let after = same(find(&c, &ix), &want);
    out.trial(
        Trial {
            op: "seal staging",
            how: SQL,
            at: 0.0,
            base_ms: 0.0,
        },
        &what,
        took,
        back,
        after,
    )?;
    drop(plan);
    let mut plan = ix.prepare_seal(&c)?.ok_or("no tail")?;
    ix.stage_seal(&c, &mut plan)?;
    if !ix.publish(&c, &plan)? {
        return Err("the seal after the interrupts was refused".into());
    }

    // a merge's build: the sealed rows of the load and those of the new seal into one
    let want = find(&c, &ix)?;
    let segments = ix.segment_count(&c)?;
    let t = Instant::now();
    ix.prepare_merge(&c, true)?.ok_or("no merge is due")?;
    let total = ms(t.elapsed());
    for at in FRACTIONS {
        let h = c.get_interrupt_handle();
        let (r, took, back) = stopped_after(
            Duration::from_secs_f64(total * at / 1e3),
            move || h.interrupt(),
            || ix.prepare_merge(&c, true),
        );
        let what = outcome(&r);
        let after = same(find(&c, &ix), &want);
        out.trial(
            Trial {
                op: "merge build",
                how: SQL,
                at,
                base_ms: total,
            },
            &what,
            took,
            back,
            after,
        )?;
    }
    let mut plan = ix.prepare_merge(&c, true)?.ok_or("no merge is due")?;
    ix.stage_merge(&c, &mut plan)?;
    let published = ix.publish_merge(&c, &plan)?;
    let qs = &queries[..NCK];
    let truth = exact(bin, qs, &live, false);
    let p = SearchParams::new(10, effort).compact_ef(effort);
    let mut got: Vec<Vec<u32>> = Vec::new();
    for q in qs {
        let hits = ix.search(&c, q, &p, &mut Scratch::new())?;
        got.push(hits.iter().map(|h| h.id as u32).collect());
    }
    line(
        &out.file,
        json!({"t": "after", "arm": out.arm, "n": out.n, "segments_before": segments, "segments_after": ix.segment_count(&c)?,
            "published": published, "recall": recall(&got, &truth), "integrity": integrity(&c)?}),
    )
}

fn dkm(a: &Args, s: &State, out: &Out, bin: &Bin, queries: &[Vec<f32>]) -> Res<()> {
    let q = &queries[NCK];
    let open = |db: &Path, apply: Apply| -> Res<Index> {
        Index::open(db, arms::dk_options(bin.d, apply)).map_err(|e| e.to_string().into())
    };
    let find = |ix: &Index, c: &Connection| -> Result<Vec<i64>, String> {
        ix.set_effort(s.effort, s.effort);
        ix.search(c, q, 10)
            .map(|h| h.iter().map(|h| h.0).collect())
            .map_err(|e| e.to_string())
    };
    let work = a.req("work");

    // the first search of a new handle
    let c = arms::open_db(s.kind, &s.db)?;
    let t = Instant::now();
    let ix = open(&s.db, Apply::Manual)?;
    let open_ms = ms(t.elapsed());
    let t = Instant::now();
    let want = find(&ix, &c)?;
    let base = ms(t.elapsed());
    drop(ix);
    for at in FRACTIONS {
        let ix = open(&s.db, Apply::Manual)?;
        let c = arms::open_db(s.kind, &s.db)?;
        let h = c.get_interrupt_handle();
        let (r, took, back) = stopped_after(
            Duration::from_secs_f64(base * at / 1e3),
            move || h.interrupt(),
            || find(&ix, &c),
        );
        let after = same(find(&ix, &c), &want);
        out.trial(
            Trial {
                op: "first search",
                how: SQL,
                at,
                base_ms: base,
            },
            &outcome(&r),
            took,
            back,
            after,
        )?;
    }

    // the open: the host has no handle of it and none of its connection, so nothing can stop it
    copy_state(Path::new(&a.req("dir")), Path::new(&work))?;
    let w = State::read(&work)?;
    let snap = format!("{}.dkindex", w.db.display());
    std::fs::remove_file(&snap)?;
    let t = Instant::now();
    drop(open(&w.db, Apply::Manual)?);
    let build_ms = ms(t.elapsed());
    line(
        &out.file,
        json!({"t": "dk_open", "arm": out.arm, "n": out.n, "open_with_backlog_ms": open_ms, "open_without_snapshot_ms": build_ms}),
    )?;

    // drop while the background thread builds the first graph
    copy_state(Path::new(&a.req("dir")), Path::new(&work))?;
    std::fs::remove_file(&snap)?;
    let c = arms::open_db(w.kind, &w.db)?;
    c.execute_batch(
        "CREATE TEMP TABLE keep AS SELECT id, v FROM base; DELETE FROM base; PRAGMA wal_checkpoint(TRUNCATE)",
    )?;
    let ix = open(&w.db, Apply::Background)?;
    c.execute_batch("INSERT INTO base(id, v) SELECT id, v FROM keep; DROP TABLE keep")?;
    std::thread::sleep(Duration::from_millis(200));
    let t = Instant::now();
    drop(ix);
    let back = ms(t.elapsed());
    let ix = open(&w.db, Apply::Manual)?;
    let after = if find(&ix, &c).is_ok_and(|g| g.len() == 10) && integrity(&c)? == "ok" {
        "usable"
    } else {
        "error"
    };
    out.trial(
        Trial {
            op: "background build",
            how: "drop 200 ms after the rows",
            at: 0.0,
            base_ms: build_ms,
        },
        "drop returned",
        back,
        Some(back),
        after,
    )?;
    drop(ix);

    // drop while the background thread writes a snapshot: a fifth of the rows more, so one is due right after the open
    copy_state(Path::new(&a.req("dir")), Path::new(&work))?;
    let c = arms::open_db(w.kind, &w.db)?;
    let tx = c.unchecked_transaction()?;
    for i in 0..w.n / 5 {
        arms::write(
            &tx,
            arms::sql_add(w.kind),
            (w.n + 1 + i) as u32,
            Some(&bin.bytes(w.n + i)),
        )?;
    }
    tx.commit()?;
    let before = std::fs::metadata(&snap)?.modified()?;
    let ix = open(&w.db, Apply::Background)?;
    std::thread::sleep(Duration::from_millis(20));
    let t = Instant::now();
    drop(ix);
    let back = ms(t.elapsed());
    let written = std::fs::metadata(&snap)?.modified()? != before;
    let ix = open(&w.db, Apply::Manual)?;
    let after = if find(&ix, &c).is_ok_and(|g| g.len() == 10) && integrity(&c)? == "ok" {
        "usable"
    } else {
        "error"
    };
    out.trial(
        Trial {
            op: "snapshot write",
            how: "drop 20 ms after the open",
            at: 0.0,
            base_ms: 0.0,
        },
        if written {
            "drop waited, the snapshot is written"
        } else {
            "drop returned, no snapshot"
        },
        back,
        Some(back),
        after,
    )
}

fn vec1(s: &State, out: &Out, bin: &Bin, queries: &[Vec<f32>]) -> Res<()> {
    let q = &queries[NCK];
    let c = arms::open_db(s.kind, &s.db)?;
    let mut e = Engine::open(s.kind, &c, &s.db, bin.d, Apply::Manual)?;
    e.search(&c, q, 0)?;
    let t = Instant::now();
    let want = e.search(&c, q, 0)?;
    let base = ms(t.elapsed());
    for at in FRACTIONS {
        let h = c.get_interrupt_handle();
        let (r, took, back) = stopped_after(
            Duration::from_secs_f64(base * at / 1e3),
            move || h.interrupt(),
            || e.search(&c, q, 0),
        );
        let what = outcome(&r);
        let after = same(e.search(&c, q, 0), &want);
        out.trial(
            Trial {
                op: "first search",
                how: SQL,
                at,
                base_ms: base,
            },
            &what,
            took,
            back,
            after,
        )?;
    }
    Ok(())
}

/// In the child of a `fork()`: run `f`, with an alarm after 10 s. Returns what became of the child.
fn in_child(f: impl FnOnce() -> bool) -> Res<&'static str> {
    // SAFETY: the child calls `f` and leaves with _exit; the alarm ends it when it hangs
    unsafe {
        let pid = libc::fork();
        if pid < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if pid == 0 {
            libc::alarm(10);
            let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or(false);
            libc::_exit(if ok { 0 } else { 1 });
        }
        let mut st = 0;
        libc::waitpid(pid, &mut st, 0);
        Ok(
            if libc::WIFSIGNALED(st) && libc::WTERMSIG(st) == libc::SIGALRM {
                "hangs (killed after 10 s)"
            } else if libc::WIFEXITED(st) && libc::WEXITSTATUS(st) == 0 {
                "returns"
            } else {
                "dies or fails"
            },
        )
    }
}

/// `fork --dir D --queries Q --out F`: the parent opens the index and searches, then forks; a child searches, another one closes.
pub fn fork_cmd(a: &Args) -> Res<()> {
    let s = State::read(&a.req("dir"))?;
    let queries = read_queries(&a.req("queries"), 1)?;
    let c = arms::open_db(s.kind, &s.db)?;
    let mut e = Engine::open(s.kind, &c, &s.db, queries[0].len(), Apply::Background)?;
    e.search(&c, &queries[0], s.effort)?;
    let search = in_child(|| e.search(&c, &queries[0], s.effort).is_ok())?;
    let mut e = Some(e);
    let close = in_child(|| {
        drop(e.take());
        true
    })?;
    line(
        &a.req("out"),
        json!({"t": "fork", "arm": s.kind.name(), "n": s.n, "child_search": search, "child_close": close}),
    )
}
