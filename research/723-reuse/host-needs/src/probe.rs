//! `probe`: one whole process of a short command-line program: open the database, open the index, (write a few rows,) search, search
//! again, close. `reps`: runs it many times, warm and with the files of the state out of the page cache.
use crate::arms::{self, Engine, Kind};
use crate::states::State;
use crate::{Args, Res, line};
use bakeoff_stream::data::{Bin, read_queries};
use diskann3_memory_proto::Apply;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// `probe --dir D --pool P --queries Q --query I [--add ID --pi P1 --upd ID --del ID] [--end drop|exit]`
pub fn probe_cmd(a: &Args, start: Instant) -> Res<()> {
    let s = State::read(&a.req("dir"))?;
    let bin = Bin::open(&a.req("pool"))?;
    let qi: usize = a.num("query", None);
    let qfile = Bin::open(&a.req("queries"))?;
    let (q1, q2) = (qfile.row(qi), qfile.row(qi + 1));
    // the vectors of the rows to write are read before the clock starts
    let write: Option<(u32, usize, u32, u32)> = a.get("add").map(|_| {
        (
            a.num("add", None),
            a.num("pi", None),
            a.num("upd", None),
            a.num("del", None),
        )
    });
    let vectors: Vec<Vec<u8>> =
        write.map_or(Vec::new(), |w| (0..3).map(|i| bin.bytes(w.1 - i)).collect());

    let t0 = Instant::now();
    let c = arms::open_db(s.kind, &s.db)?;
    // the first statement reads the schema
    c.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))?;
    let db_ms = ms(t0);
    let t = Instant::now();
    let mut e = Engine::open(s.kind, &c, &s.db, bin.d, Apply::Background)?;
    let open_ms = ms(t);
    let t = Instant::now();
    if let Some((add, _, upd, del)) = write {
        arms::write(&c, arms::sql_add(s.kind), add, Some(&vectors[0]))?;
        arms::write(&c, arms::sql_add(s.kind), add + 1, Some(&vectors[1]))?;
        arms::write(&c, arms::sql_update(s.kind), upd, Some(&vectors[2]))?;
        arms::write(&c, arms::sql_delete(s.kind), del, None)?;
    }
    let write_ms = ms(t);
    let t = Instant::now();
    let r1 = e.search(&c, &q1, s.effort)?;
    let first_ms = ms(t);
    let total_ms = ms(t0);
    let t = Instant::now();
    let r2 = e.search(&c, &q2, s.effort)?;
    let second_ms = ms(t);
    let peak_kib = bakeoff_stream::proc::status("VmHWM:");
    if r1.len() != 10 || r2.len() != 10 {
        return Err(format!("{} and {} hits", r1.len(), r2.len()).into());
    }
    let end_exit = a.get("end").as_deref() == Some("exit");
    let t = Instant::now();
    let close_ms = if end_exit {
        None
    } else {
        drop(e);
        drop(c);
        Some(ms(t))
    };
    println!(
        "{}",
        json!({"db_ms": db_ms, "open_ms": open_ms, "write_ms": write_ms, "first_ms": first_ms, "total_ms": total_ms,
            "second_ms": second_ms, "peak_mib": peak_kib as f64 / 1024.0, "close_ms": close_ms,
            "main_ms": ms(start), "read_bytes": read_bytes()})
    );
    use std::io::Write;
    std::io::stdout().flush()?;
    if end_exit {
        // leaves without waiting for any thread, as a program that returns from main does
        std::process::exit(0);
    }
    Ok(())
}

fn read_bytes() -> u64 {
    std::fs::read_to_string("/proc/self/io")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("read_bytes:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}

/// Pages of the file that are in the page cache (mincore on a map of it, which loads nothing).
fn resident_pages(p: &Path) -> Res<(usize, usize)> {
    let f = File::open(p)?;
    let len = f.metadata()?.len() as usize;
    if len == 0 {
        return Ok((0, 0));
    }
    // SAFETY: a shared read-only map of the whole file, unmapped below; `vec` has one byte per page
    unsafe {
        let page = libc::sysconf(libc::_SC_PAGESIZE) as usize;
        let m = libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ,
            libc::MAP_SHARED,
            f.as_raw_fd(),
            0,
        );
        if m == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut vec = vec![0u8; len.div_ceil(page)];
        let rc = libc::mincore(m, len, vec.as_mut_ptr().cast());
        libc::munmap(m, len);
        if rc != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok((vec.iter().filter(|b| *b & 1 == 1).count(), vec.len()))
    }
}

/// Syncs the files of the state and asks the kernel to drop their pages; returns the pages that are still cached, and all pages.
fn evict(db: &Path) -> Res<(usize, usize)> {
    let (mut left, mut all) = (0, 0);
    for p in arms::files(db) {
        let f = File::open(&p)?;
        f.sync_all()?;
        // SAFETY: an open descriptor; offset 0 and length 0 mean the whole file
        let rc = unsafe { libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
        if rc != 0 {
            return Err(std::io::Error::from_raw_os_error(rc).into());
        }
        let (l, n) = resident_pages(&p)?;
        left += l;
        all += n;
    }
    Ok((left, all))
}

fn read_through(db: &Path) -> Res<()> {
    let mut buf = vec![0u8; 1 << 20];
    for p in arms::files(db) {
        let mut f = File::open(p)?;
        while f.read(&mut buf)? > 0 {}
    }
    Ok(())
}

/// `reps --dir D --pool P --queries Q --out F --q 1|3|close --state NAME --reps COLD --warm WARM [--write 1] [--end drop|exit]`
/// (with `--q close` the first round is counted too: it is the process that finds the backlog).
pub fn reps_cmd(a: &Args) -> Res<()> {
    let s = State::read(&a.req("dir"))?;
    let reps: usize = a.num("reps", Some(20));
    let write = a.get("write").is_some();
    let end = a.get("end").unwrap_or_else(|| "drop".into());
    let exe = std::env::current_exe()?;
    let bin = Bin::open(&a.req("pool"))?;
    let pool_rows = (std::fs::metadata(a.req("pool"))?.len() as usize - 8) / (bin.d * 4);
    // fail early on a short query file
    read_queries(
        &a.req("queries"),
        102 + 2 * reps.max(a.num("warm", Some(reps))),
    )?;
    let gone: HashSet<u32> = s.deleted.iter().map(|x| x.0).collect();
    let snap = format!("{}.dkindex", s.db.display());
    let modified = |p: &str| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let mut old = (1..=s.n as u32).filter(|id| !gone.contains(id));
    let mut serial = 0usize;
    // what the processes wrote, checked after all of them: (id, pool index) added or updated, and deleted ids
    let (mut wrote, mut removed) = (Vec::new(), HashSet::new());
    let at_start = modified(&snap);
    let warm: usize = a.num("warm", Some(reps));
    let keep_first = a.req("q") == "close";
    for (cache, reps) in [("warm", warm), ("cold", reps)] {
        if reps == 0 {
            continue;
        }
        // the first round of each kind is not counted: it warms the program itself
        for rep in 0..=reps {
            serial += 1;
            let mut cmd = Command::new(&exe);
            cmd.arg("probe")
                .args(["--dir", &a.req("dir"), "--pool", &a.req("pool")])
                .args(["--queries", &a.req("queries"), "--end", &end])
                .args(["--query", &(100 + 2 * rep).to_string()]);
            if write {
                let add = (50_000_000 + 2 * serial).to_string();
                let pi = (pool_rows - 1 - 3 * serial).to_string();
                let upd = old.next().ok_or("too few old rows")?.to_string();
                let del = old.next().ok_or("too few old rows")?.to_string();
                cmd.args(["--add", &add, "--pi", &pi, "--upd", &upd, "--del", &del]);
                // the probe writes the pool rows pi, pi - 1 (added) and pi - 2 (updated)
                let (add, pi, upd, del): (u32, usize, u32, u32) =
                    (add.parse()?, pi.parse()?, upd.parse()?, del.parse()?);
                wrote.extend([(add, pi), (add + 1, pi - 1), (upd, pi - 2)]);
                removed.insert(del);
            }
            let cached = if cache == "cold" {
                let (left, all) = evict(&s.db)?;
                json!({"resident_pages": left, "pages": all})
            } else {
                read_through(&s.db)?;
                json!({})
            };
            let before = modified(&snap);
            let t = Instant::now();
            let o = cmd.output()?;
            let wall_ms = ms(t);
            if !o.status.success() {
                return Err(format!("probe: {}", String::from_utf8_lossy(&o.stderr)).into());
            }
            if rep == 0 && !keep_first {
                continue;
            }
            let mut v: Value = serde_json::from_slice(&o.stdout)?;
            let m = v.as_object_mut().ok_or("probe line")?;
            m.insert("t".into(), "probe".into());
            m.insert("q".into(), a.req("q").into());
            m.insert("arm".into(), s.kind.name().into());
            m.insert("n".into(), s.n.into());
            m.insert("state".into(), a.req("state").into());
            m.insert("cache".into(), cache.into());
            m.insert("end".into(), end.clone().into());
            m.insert("rep".into(), rep.into());
            m.insert("wall_ms".into(), wall_ms.into());
            m.insert(
                "snapshot_written".into(),
                (s.kind == Kind::Dkm && modified(&snap) != before).into(),
            );
            m.insert(
                "new_snapshot_since_start".into(),
                (s.kind == Kind::Dkm && modified(&snap) != at_start).into(),
            );
            if let Some(c) = cached.as_object() {
                m.extend(c.clone());
            }
            line(&a.req("out"), v)?;
        }
    }
    if write && a.req("q") == "3" {
        // the rows of the processes, seen by one more process: up to 20 written and 20 deleted ones
        let c = arms::open_db(s.kind, &s.db)?;
        let mut e = Engine::open(s.kind, &c, &s.db, bin.d, Apply::Manual)?;
        let step = wrote.len().div_ceil(20).max(1);
        let (mut probed, mut missing, mut back) = (0, 0, 0);
        for &(id, pi) in wrote.iter().step_by(step) {
            let hit = e.search(&c, &bin.row(pi), s.effort)?;
            probed += 1;
            missing += usize::from(!hit.contains(&id));
            back += hit.iter().filter(|x| removed.contains(x)).count();
        }
        let gone: Vec<u32> = removed.iter().copied().collect();
        for &id in gone.iter().take(20) {
            let pi = s.live().get(&id).copied().unwrap_or(id as usize - 1);
            back += usize::from(e.search(&c, &bin.row(pi), s.effort)?.contains(&id));
        }
        line(
            &a.req("out"),
            json!({"t": "own", "arm": s.kind.name(), "n": s.n, "state": a.req("state"), "probed": probed, "missing": missing,
                "deleted_returned": back}),
        )?;
    }
    Ok(())
}
