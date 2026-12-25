//! Correctness tests of the prototype on real vectors: results visible inside the host's transaction, rollback leaves the table and the
//! index equal, reopen without a rebuild, and SIGKILL during a write transaction (a child process killed at random moments).
use crate::arms::open_db;
use crate::data::{Bin, K};
use crate::{Args, Res};
use diskann_vector::distance::Metric;
use diskann3_sqlite_proto::{Dk, START, Settings};
use rusqlite::Connection;
use std::collections::BTreeSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

fn e<T>(r: Result<T, diskann::ANNError>) -> Res<T> {
    r.map_err(|x| format!("{x:?}").into())
}
fn bytes_of(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// A hash of the host table and of the graph table (the whole state the index has).
pub fn state_hash(c: &Connection) -> Res<u64> {
    let mut h = DefaultHasher::new();
    for (t, col) in [("base", "v"), ("dk_nbr", "nb")] {
        let mut st = c.prepare(&format!("SELECT id, {col} FROM {t} ORDER BY id"))?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            h.write_i64(r.get::<_, i64>(0)?);
            h.write(r.get_ref(1)?.as_blob()?);
        }
        h.write_u8(0xFF);
    }
    Ok(h.finish())
}

/// The invariants of a committed state: the SQLite file is sound, every host row has a graph row and the other way round, and a
/// sample of rows finds itself.
fn check(
    c: &Connection,
    dk: &Dk,
    bin: &Bin,
    pool_of: &dyn Fn(u32) -> usize,
    sample: usize,
) -> Res<String> {
    let ok: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if ok != "ok" {
        return Err(format!("integrity_check: {ok}").into());
    }
    let ids = |q: &str| -> Res<BTreeSet<u32>> {
        Ok(c.prepare(q)?
            .query_map([], |r| r.get::<_, u32>(0))?
            .collect::<Result<_, _>>()?)
    };
    let (b, g) = (ids("SELECT id FROM base")?, ids("SELECT id FROM dk_nbr")?);
    let g: BTreeSet<u32> = g.into_iter().filter(|x| *x != START).collect();
    if b != g {
        return Err(format!(
            "host rows {} and graph rows {} differ (only host {}, only graph {})",
            b.len(),
            g.len(),
            b.difference(&g).count(),
            g.difference(&b).count()
        )
        .into());
    }
    let all: Vec<u32> = b.iter().copied().collect();
    let mut miss = 0;
    for k in 0..sample.min(all.len()) {
        let id = all[k * all.len() / sample.min(all.len())];
        let hits = e(dk.search(c, &bin.row(pool_of(id)), K))?;
        if !hits.iter().any(|h| h.0 == id) {
            miss += 1;
        }
    }
    Ok(format!(
        "{} rows, self-search miss {miss}/{sample}",
        all.len()
    ))
}

pub(crate) fn pool_of(id: u32) -> usize {
    (id as usize * 7919) % 50_000
}
fn pool_upd(id: u32, epoch: usize) -> usize {
    (id as usize * 31 + epoch * 104_729 + 25_000) % 50_000
}

fn fresh(dir: &str, name: &str) -> String {
    let p = format!("{dir}/{name}");
    for x in ["", "-wal", "-shm", ".log"] {
        let _ = std::fs::remove_file(format!("{p}{x}"));
    }
    p
}

fn build(c: &Connection, bin: &Bin, n: u32) -> Res<Dk> {
    c.execute_batch("CREATE TABLE base (id INTEGER PRIMARY KEY, v BLOB NOT NULL)")?;
    let mut start = vec![0f32; bin.d];
    for id in 1..=200u32 {
        for (s, x) in start.iter_mut().zip(bin.row(pool_of(id))) {
            *s += x / 200.0;
        }
    }
    let dk = e(Dk::create(
        c,
        &Settings {
            dim: bin.d,
            metric: if crate::arms::is_l2() {
                Metric::L2
            } else {
                Metric::Cosine
            },
            degree: 64,
            l_build: 100,
            own: std::env::var("DK_OWN").is_ok(),
            alpha_milli: std::env::var("DK_ALPHA")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(2000),
        },
        &start,
    ))?;
    c.execute_batch("BEGIN")?;
    for id in 1..=n {
        e(dk.insert(c, id, &bin.row(pool_of(id))))?;
    }
    c.execute_batch("COMMIT")?;
    Ok(dk)
}

pub fn test_cmd(a: &Args) -> Res<()> {
    let bin = Bin::open(&a.req("pool"))?;
    let dir = a.req("work");
    let n: u32 = a.num("n", Some(1500));
    let mut pass = 0;
    let mut say = |name: &str, r: Res<String>| -> Res<()> {
        match r {
            Ok(m) => {
                println!("PASS {name}: {m}");
                pass += 1;
                Ok(())
            }
            Err(x) => {
                println!("FAIL {name}: {x}");
                Err(x)
            }
        }
    };
    let path = fresh(&dir, "t.db");
    let c = open_db(Path::new(&path))?;
    let dk = build(&c, &bin, n)?;
    say("built", check(&c, &dk, &bin, &pool_of, 200))?;

    // 1. visible inside the host's own transaction, then rolled back
    let h0 = state_hash(&c)?;
    c.execute_batch("BEGIN")?;
    let newv = bin.row(30_000);
    e(dk.insert(&c, 90_001, &newv))?;
    let top = e(dk.search(&c, &newv, K))?;
    let ins_ok = top.first().map(|x| x.0) == Some(90_001);
    e(dk.delete(&c, 5))?;
    let after_del = e(dk.search(&c, &bin.row(pool_of(5)), K))?;
    let del_ok = after_del.iter().all(|x| x.0 != 5);
    let upd = bin.row(30_001);
    e(dk.update(&c, 7, &upd))?;
    let upd_ok = e(dk.search(&c, &upd, K))?.first().map(|x| x.0) == Some(7);
    say(
        "visible in the same transaction",
        if ins_ok && del_ok && upd_ok {
            Ok(format!(
                "add top-1 {ins_ok}, delete gone {del_ok}, update found {upd_ok}"
            ))
        } else {
            Err(format!("add {ins_ok} delete {del_ok} update {upd_ok}").into())
        },
    )?;
    c.execute_batch("ROLLBACK")?;
    let h1 = state_hash(&c)?;
    let back = e(dk.search(&c, &bin.row(pool_of(5)), K))?
        .iter()
        .any(|x| x.0 == 5);
    say(
        "rollback restores table and index",
        if h0 == h1 && back {
            Ok(format!(
                "state hash equal {h0:016x}, deleted row found again"
            ))
        } else {
            Err(format!("hash {h0:016x} vs {h1:016x}, back {back}").into())
        },
    )?;

    // 2. a larger rolled-back batch, and a savepoint
    c.execute_batch("BEGIN")?;
    let hb = state_hash(&c)?;
    c.execute_batch("SAVEPOINT s1")?;
    for i in 0..60u32 {
        e(dk.insert(&c, 80_000 + i, &bin.row(pool_of(80_000 + i))))?;
        e(dk.delete(&c, 100 + i))?;
        e(dk.update(&c, 300 + i, &bin.row(pool_upd(300 + i, 1))))?;
    }
    c.execute_batch("ROLLBACK TO s1; RELEASE s1")?;
    let hs = state_hash(&c)?;
    c.execute_batch("COMMIT")?;
    say(
        "savepoint rollback of 180 operations",
        if hb == hs {
            Ok(format!("state hash equal {hb:016x}"))
        } else {
            Err("hash differs".into())
        },
    )?;

    // 3. commit some changes, reopen without a rebuild
    c.execute_batch("BEGIN")?;
    for i in 0..50u32 {
        e(dk.insert(&c, 70_000 + i, &bin.row(pool_of(70_000 + i))))?;
        e(dk.delete(&c, 400 + i))?;
        e(dk.update(&c, 500 + i, &bin.row(pool_upd(500 + i, 2))))?;
    }
    c.execute_batch("COMMIT")?;
    let hc = state_hash(&c)?;
    drop(dk);
    drop(c);
    let t = Instant::now();
    let c = open_db(Path::new(&path))?;
    let dk = e(Dk::open(&c))?;
    let open_ms = t.elapsed().as_secs_f64() * 1e3;
    let first = e(dk.search(&c, &bin.row(pool_of(900)), K))?;
    let h2 = state_hash(&c)?;
    let pool_mixed = |id: u32| -> usize {
        if (500..550).contains(&id) {
            pool_upd(id, 2)
        } else {
            pool_of(id)
        }
    };
    let chk = check(&c, &dk, &bin, &pool_mixed, 300)?;
    say(
        "reopen without a rebuild",
        if hc == h2 && first.iter().any(|x| x.0 == 900) {
            Ok(format!("open {open_ms:.2} ms, state equal, {chk}"))
        } else {
            Err("state differs after reopen".into())
        },
    )?;

    // 4. SIGKILL during a write transaction
    let exe = std::env::current_exe()?;
    let kpath = fresh(&dir, "k.db");
    {
        let c = open_db(Path::new(&kpath))?;
        build(&c, &bin, n)?;
    }
    let mut rng = 0x1234_5678u64 ^ std::process::id() as u64;
    let rounds: usize = a.num("kills", Some(8));
    let mut killed_mid = 0;
    for r in 0..rounds {
        let mut ch = std::process::Command::new(&exe)
            .args([
                "killer",
                "--db",
                &kpath,
                "--pool",
                &a.req("pool"),
                "--epoch",
                &(r + 3).to_string(),
            ])
            .spawn()?;
        rng = rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        std::thread::sleep(std::time::Duration::from_millis(1500 + (rng >> 33) % 2500));
        if let Some(st) = ch.try_wait()? {
            return Err(format!("the writer exited before the kill: {st}").into());
        }
        ch.kill()?; // SIGKILL
        ch.wait()?;
        let log = std::fs::read_to_string(format!("{kpath}.log"))?;
        let (mut committed, mut pending): (Option<u64>, Option<u64>) = (None, None);
        let mut open = false;
        for l in log.lines() {
            let mut p = l.split_whitespace();
            match (p.next(), p.next()) {
                (Some("I"), Some(h)) => committed = u64::from_str_radix(h, 16).ok(),
                (Some("P"), Some(h)) => pending = u64::from_str_radix(h, 16).ok(),
                (Some("B"), _) => open = true,
                (Some("D"), _) => {
                    open = false;
                    committed = pending.take().or(committed);
                }
                _ => {}
            }
        }
        let c = open_db(Path::new(&kpath))?;
        let dk = e(Dk::open(&c))?;
        let h = state_hash(&c)?;
        if open {
            killed_mid += 1;
        }
        let which = if Some(h) == committed {
            "last committed state"
        } else if Some(h) == pending {
            "the state of the transaction that was committing"
        } else {
            say("sigkill", Err(format!("round {r}: state {h:016x} is neither committed {committed:?} nor pending {pending:?}").into()))?;
            ""
        };
        let ep = r + 3;
        let pm = move |id: u32| -> usize {
            if id >= 200_000 {
                pool_upd(id, ep)
            } else {
                pool_of(id)
            }
        };
        let _ = pm;
        // the self-search check needs the vector of each row: read it from the host table instead
        let ids: Vec<u32> = c
            .prepare("SELECT id FROM base ORDER BY id")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let gids: BTreeSet<u32> = c
            .prepare("SELECT id FROM dk_nbr")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let gids: BTreeSet<u32> = gids.into_iter().filter(|x| *x != START).collect();
        let eq = gids == ids.iter().copied().collect();
        let sound: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        let mut miss = 0;
        for k in 0..100 {
            let id = ids[k * ids.len() / 100];
            let v: Vec<u8> = c.query_row("SELECT v FROM base WHERE id = ?1", [id], |r| r.get(0))?;
            let q: Vec<f32> = v
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            if !e(dk.search(&c, &q, K))?.iter().any(|x| x.0 == id) {
                miss += 1;
            }
        }
        say(
            &format!("sigkill round {r}"),
            if eq && sound == "ok" {
                Ok(format!(
                    "{which}; {} rows, graph rows equal host rows, integrity ok, self-search miss {miss}/100, transaction open at the kill: {open}",
                    ids.len()
                ))
            } else {
                Err(format!("graph and host differ or file unsound ({sound})").into())
            },
        )?;
    }
    println!(
        "SUMMARY passed {pass} checks; of {rounds} kills, {killed_mid} hit an open, uncommitted transaction"
    );
    let _ = bytes_of;
    Ok(())
}

/// The child: write transactions of 10 to 30 operations in a loop, logging a hash of the state before each commit and after it.
pub fn killer_cmd(a: &Args) -> Res<()> {
    let bin = Bin::open(&a.req("pool"))?;
    let db = a.req("db");
    let epoch: usize = a.num("epoch", None);
    let c = open_db(Path::new(&db))?;
    // a 256 KB page cache: the pages of an open transaction spill into the WAL before the commit
    c.execute_batch("PRAGMA cache_size=-256")?;
    let dk = e(Dk::open(&c))?;
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(format!("{db}.log"))?;
    writeln!(log, "I {:016x}", state_hash(&c)?)?;
    let mut rng = std::process::id() as u64 ^ 0xABCDEF;
    let mut next: u32 =
        c.query_row("SELECT MAX(id) FROM base", [], |r| r.get::<_, u32>(0))? + 1 + 200_000;
    loop {
        rng = rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        c.execute_batch("BEGIN IMMEDIATE")?;
        writeln!(log, "B")?;
        for _ in 0..10 + (rng >> 40) % 20 {
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let ids: Vec<u32> = c
                .prepare("SELECT id FROM base ORDER BY RANDOM() LIMIT 1")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            match (rng >> 33) % 3 {
                0 => {
                    e(dk.insert(&c, next, &bin.row(pool_upd(next, epoch))))?;
                    next += 1;
                }
                1 if !ids.is_empty() => e(dk.delete(&c, ids[0]))?,
                _ if !ids.is_empty() => {
                    e(dk.update(&c, ids[0], &bin.row(pool_upd(ids[0], epoch))))?
                }
                _ => {}
            }
        }
        writeln!(log, "P {:016x}", state_hash(&c)?)?;
        c.execute_batch("COMMIT")?;
        writeln!(log, "D")?;
    }
}

/// `gatetest --pool P --work W [--n 3000] [--ops 300] [--mode gated|legacy] [--bound-us 10000] [--max-bound-us 100000]`: the main thread's writes (an add, an update or a delete
/// every 5 ms, as a stream of single-row writes) while the sweep of dangling edges runs flat out on its own thread and connection. No more than 1 write in 100 may wait
/// longer than the bound (p99) for the gate and SQLite's lock together, and none longer than the max bound (rare long holds exist on a busy host and are recorded, their cause is not isolated), and the sweep must have made progress. `legacy` runs the sweep of kit b (slices of
/// 512 lists, 20 ms sleep, no gate, SQLite's default busy handling on the main connection): the test has to FAIL on it, which shows that it can tell.
pub fn gate_cmd(a: &Args) -> Res<()> {
    let bin = Bin::open(&a.req("pool"))?;
    let n: u32 = a.num("n", Some(3000));
    let ops: usize = a.num("ops", Some(300));
    let bound: u64 = a.num("bound-us", Some(10_000));
    let max_bound: u64 = a.num("max-bound-us", Some(100_000));
    let legacy = a.get("mode").as_deref() == Some("legacy");
    let path = fresh(&a.req("work"), "g.db");
    {
        let c = open_db(Path::new(&path))?;
        build(&c, &bin, n)?;
        // a tenth of the rows deleted by the host, so that the lists hold dangling edges and the sweep has writes to make
        c.execute_batch("BEGIN")?;
        for id in (1..=n).step_by(10) {
            c.execute("DELETE FROM base WHERE id = ?1", [id])?;
        }
        c.execute_batch("COMMIT")?;
    }
    let r = crate::arms::gate_test(Path::new(&path), &bin, legacy, ops, n)?;
    let line = format!(
        "{} writes, max wait {} us, p99 {} us, p99 bound {bound} us, max bound {max_bound} us; sweep: {} slices, {} lists, {} passes (the hold of the gate: p99 {} us, max {} us)",
        r.waits.len(),
        r.max,
        r.p99,
        r.slices,
        r.lists,
        r.passes,
        r.hold_p99,
        r.hold_max
    );
    let mode = if legacy { "legacy" } else { "gated" };
    match gate_verdict(&r, bound, max_bound) {
        Ok(()) => println!("PASS gate {mode}: {line}"),
        Err(x) if x.is::<WaitedTooLong>() => {
            println!("FAIL gate {mode}: {line}");
            return Err(x);
        }
        Err(x) => {
            println!("FAIL gate: the sweep starved ({line})");
            return Err(x);
        }
    }
    Ok(())
}

/// The one failure that the gate test has to show on the sweep of kit b. The program exits with 3 on it, and with 1 on any other error,
/// so that the kit can tell them apart.
#[derive(Debug)]
pub struct WaitedTooLong;
impl std::fmt::Display for WaitedTooLong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("writes of the main thread waited longer than the bound")
    }
}
impl std::error::Error for WaitedTooLong {}

fn gate_verdict(r: &crate::arms::GateOut, bound: u64, max_bound: u64) -> Res<()> {
    if r.p99 > bound || r.max > max_bound {
        return Err(Box::new(WaitedTooLong));
    }
    if r.slices < 10 {
        return Err("the sweep made no progress".into());
    }
    Ok(())
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn only_a_long_wait_counts_as_a_long_wait() {
        let out = |p99, max, slices| crate::arms::GateOut {
            waits: Vec::new(),
            max,
            p99,
            slices,
            lists: 0,
            passes: 0,
            hold_p99: 0,
            hold_max: 0,
        };
        let long = |r| gate_verdict(&r, 10, 100).is_err_and(|x| x.is::<WaitedTooLong>());
        assert!(long(out(11, 11, 50)));
        assert!(long(out(1, 101, 50)));
        assert!(!long(out(1, 1, 0)));
        assert!(gate_verdict(&out(1, 1, 0), 10, 100).is_err());
        assert!(gate_verdict(&out(10, 100, 10), 10, 100).is_ok());
    }
}
