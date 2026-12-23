//! Resting memory per vector of the SQLite adapter (issue #164): the hosted arms of the Java driver `MemRss`, with the same `STAGE` lines
//! (one JSON object each: the whole of `/proc/self/smaps_rollup`, the cgroup's memory files, the bytes that the process has read) so that
//! one report reads both. Nothing here reads a clock. It is not part of the library.
//!
//! ```text
//! cargo build --release --locked --features bench-trace --example mem164
//! mem164 build   --db F --data BASE.bin --rows N --arm ARM [--seg-rows 100000] [--threads T]
//! mem164 measure --db F --queries Q.bin --truth T --rows N --arm ARM [--queries-n 1000] [--efs 50,100,200,400] [--k 10] [--label L]
//! ```
//!
//! Arms: `store-once` (create_over a host column, SQ8 codes, rescore from the host column: #577), `store-once-sq8only` (the same with
//! `graph.sq8Only`: no rescore of sealed rows), `own` (the adapter keeps its own fp32 copy, `_tv_vec`). The host table is `h (id INTEGER PRIMARY KEY, v BLOB)`.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::trace::{TraceEvent, TraceEventCodes};
use rusqlite::{Connection, params};
use tiervec::{Config, Metric, Scratch, SearchParams, SqliteIndex};

/// rows that the host-column rescore has fetched (`SELECT "v" FROM "main"."h" WHERE "id" = ?1`, one row per candidate), counted by the SQLite trace
/// callback on the connection; the library fetches no other row from `h` during a search
static HOST_ROWS: AtomicU64 = AtomicU64::new(0);

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mem164: {e}");
            ExitCode::FAILURE
        }
    }
}

fn config(arm: &str, threads: u32) -> Result<Config, String> {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.build_threads = threads;
    // segments of 100,000 rows are sealed one by one; no merge is wanted, so the segment limit is out of the way
    cfg.max_segments = 1000;
    match arm {
        "store-once" | "own" => {}
        "store-once-sq8only" => {
            cfg.graph.sq8_only = true;
            cfg.graph.sq8_centered = Some(false); // as in the published runs, not the default of a new cosine index (#779)
        }
        _ => return Err("arm is store-once, store-once-sq8only, or own".into()),
    }
    Ok(cfg)
}

fn opts(args: &[String]) -> Result<HashMap<String, String>, String> {
    let mut m = HashMap::new();
    let mut i = 1;
    while i < args.len() {
        let k = args[i].strip_prefix("--").ok_or("flags are --name value")?;
        m.insert(
            k.to_string(),
            args.get(i + 1).ok_or("a flag has no value")?.clone(),
        );
        i += 2;
    }
    Ok(m)
}

fn req<'a>(o: &'a HashMap<String, String>, k: &str) -> Result<&'a str, String> {
    o.get(k)
        .map(String::as_str)
        .ok_or_else(|| format!("--{k} is required"))
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let o = opts(&args)?;
    match args.first().map(String::as_str) {
        Some("build") => build(&o),
        Some("measure") => measure(&o),
        _ => Err("use: build | measure (see the top of examples/mem164.rs)".into()),
    }
}

/// a `.fbin`: uint32 rows, uint32 dim, then fp32 rows
struct Fbin {
    f: File,
    rows: usize,
    dim: usize,
}

impl Fbin {
    fn open(p: &str) -> Result<Fbin, String> {
        let mut f = File::open(p).map_err(|e| format!("{p}: {e}"))?;
        let mut h = [0u8; 8];
        f.read_exact(&mut h).map_err(|e| e.to_string())?;
        let rows = u32::from_le_bytes(h[..4].try_into().unwrap()) as usize;
        let dim = u32::from_le_bytes(h[4..].try_into().unwrap()) as usize;
        let size = f.metadata().map_err(|e| e.to_string())?.len() as usize;
        Ok(Fbin {
            f,
            rows: rows.min((size - 8) / (dim * 4)),
            dim,
        })
    }
    /// rows `from..from+n` as little-endian bytes (the host column format) and as floats
    fn read(&mut self, from: usize, n: usize) -> Result<Vec<u8>, String> {
        let mut b = vec![0u8; n * self.dim * 4];
        self.f
            .seek(SeekFrom::Start(8 + (from * self.dim * 4) as u64))
            .map_err(|e| e.to_string())?;
        self.f.read_exact(&mut b).map_err(|e| e.to_string())?;
        Ok(b)
    }
}

fn floats(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

fn build(o: &HashMap<String, String>) -> Result<(), String> {
    let (arm, db) = (req(o, "arm")?, req(o, "db")?);
    let rows: usize = req(o, "rows")?.parse().map_err(|_| "rows")?;
    let seg: usize = o
        .get("seg-rows")
        .map_or(Ok(100_000), |s| s.parse())
        .map_err(|_| "seg-rows")?;
    let threads: u32 = o
        .get("threads")
        .map_or(Ok(4), |s| s.parse())
        .map_err(|_| "threads")?;
    if seg == 0 {
        return Err("--seg-rows must be above 0".into());
    }
    let mut data = Fbin::open(req(o, "data")?)?;
    if rows > data.rows {
        return Err(format!("the data holds {} rows", data.rows));
    }
    // the configuration is checked before the old database is removed: a typo in --arm or a zero in --threads must leave it in place
    let cfg = config(arm, threads)?;
    cfg.validate().map_err(|e| e.to_string())?;
    for ext in ["", "-wal", "-shm", "-journal"] {
        let _ = fs::remove_file(format!("{db}{ext}"));
    }
    let conn = Connection::open(db).map_err(|e| e.to_string())?;
    conn.execute_batch(
        "PRAGMA synchronous=OFF; CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB NOT NULL);",
    )
    .map_err(|e| e.to_string())?;
    let ix = if arm == "own" {
        SqliteIndex::create(&conn, "x", data.dim, Metric::Dot, cfg)
    } else {
        SqliteIndex::create_over(&conn, "x", "h", "v", data.dim, Metric::Dot, cfg)
    }
    .map_err(|e| e.to_string())?;
    let mut done = 0;
    while done < rows {
        let n = seg.min(rows - done);
        let bytes = data.read(done, n)?;
        let vl = data.dim * 4;
        conn.execute_batch("BEGIN").map_err(|e| e.to_string())?;
        if arm == "own" {
            for i in 0..n {
                ix.add(
                    &conn,
                    (done + i) as i64,
                    &floats(&bytes[i * vl..(i + 1) * vl]),
                )
                .map_err(|e| e.to_string())?;
            }
        } else {
            let mut st = conn
                .prepare("INSERT INTO h (id, v) VALUES (?1, ?2)")
                .map_err(|e| e.to_string())?;
            for i in 0..n {
                st.execute(params![(done + i) as i64, &bytes[i * vl..(i + 1) * vl]])
                    .map_err(|e| e.to_string())?;
            }
        }
        conn.execute_batch("COMMIT").map_err(|e| e.to_string())?;
        ix.seal(&conn).map_err(|e| e.to_string())?;
        done += n;
    }
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")
        .ok();
    println!(
        "MEMRSS-BUILD arm={arm} dim={} rows={rows} live={} segments={} tail={}",
        data.dim,
        ix.len(&conn).map_err(|e| e.to_string())?,
        ix.segment_count(&conn).map_err(|e| e.to_string())?,
        ix.tail_rows(&conn).map_err(|e| e.to_string())?
    );
    Ok(())
}

// ---------------------------------------------------------------- what the operating system says

fn kb_lines(path: &str) -> Vec<(String, u64)> {
    let mut v = Vec::new();
    for line in fs::read_to_string(path).unwrap_or_default().lines() {
        if let Some((k, rest)) = line.split_once(':')
            && let Some(n) = rest
                .trim()
                .strip_suffix("kB")
                .and_then(|n| n.trim().parse::<u64>().ok())
        {
            v.push((k.to_string(), n * 1024));
        }
    }
    v
}

fn cgroup_dir() -> String {
    let c = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    let p = c.lines().find_map(|l| l.strip_prefix("0::")).unwrap_or("");
    format!("/sys/fs/cgroup{p}")
}

fn cgroup_file(name: &str) -> String {
    fs::read_to_string(format!("{}/{name}", cgroup_dir()))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "unavailable".into())
}

fn jstr(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// bytes under the mapped files of `prefix`, from /proc/self/smaps: (size, rss, pss)
fn mapped_files(prefix: &str) -> (u64, u64, u64) {
    let (mut size, mut rss, mut pss, mut inside) = (0, 0, 0, false);
    for line in fs::read_to_string("/proc/self/smaps")
        .unwrap_or_default()
        .lines()
    {
        let first = line.split(' ').next().unwrap_or("");
        if first.contains('-')
            && line.contains(':')
            && first.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
        {
            inside = line.contains(prefix);
        } else if inside
            && let Some((k, rest)) = line.split_once(':')
            && let Some(n) = rest
                .trim()
                .strip_suffix("kB")
                .and_then(|n| n.trim().parse::<u64>().ok())
        {
            match k {
                "Size" => size += n * 1024,
                "Rss" => rss += n * 1024,
                "Pss" => pss += n * 1024,
                _ => {}
            }
        }
    }
    (size, rss, pss)
}

fn stage(name: &str, head: &[(String, String)], db: &str, extra: &[(String, String)]) {
    let mut m: Vec<(String, String)> = vec![("stage".into(), jstr(name))];
    m.extend(head.iter().cloned());
    for (k, v) in kb_lines("/proc/self/smaps_rollup") {
        m.push((format!("smaps_rollup_{k}"), v.to_string()));
    }
    let (size, rss, pss) = mapped_files(
        &fs::canonicalize(db)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or(db.into()),
    );
    m.push(("segfiles_size".into(), size.to_string()));
    m.push(("segfiles_rss".into(), rss.to_string()));
    m.push(("segfiles_pss".into(), pss.to_string()));
    for f in ["memory.current", "memory.peak"] {
        m.push((
            format!("cgroup_{}", f.replace('.', "_")),
            jstr(&cgroup_file(f)),
        ));
    }
    for line in cgroup_file("memory.stat").lines() {
        if let Some((k, v)) = line.split_once(' ')
            && ["anon", "file", "file_mapped", "shmem", "file_dirty"].contains(&k)
        {
            m.push((format!("cgroup_stat_{k}"), v.to_string()));
        }
    }
    // the bytes that read() calls have returned to this process (a read of a page that the operating system holds counts), and those that came from the disk
    for l in fs::read_to_string("/proc/self/io")
        .unwrap_or_default()
        .lines()
    {
        if let Some((k, v)) = l.split_once(": ")
            && (k == "rchar" || k == "syscr" || k == "read_bytes")
        {
            m.push((format!("io_{k}"), v.trim().to_string()));
        }
    }
    m.extend(extra.iter().cloned());
    let body: Vec<String> = m.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
    println!("STAGE {{{}}}", body.join(","));
}

/// (rchar, syscr, read_bytes) of this process
fn proc_io() -> (u64, u64, u64) {
    let (mut c, mut s, mut b) = (0, 0, 0);
    for l in fs::read_to_string("/proc/self/io")
        .unwrap_or_default()
        .lines()
    {
        if let Some((k, v)) = l.split_once(": ") {
            let v: u64 = v.trim().parse().unwrap_or(0);
            match k {
                "rchar" => c = v,
                "syscr" => s = v,
                "read_bytes" => b = v,
                _ => {}
            }
        }
    }
    (c, s, b)
}

fn measure(o: &HashMap<String, String>) -> Result<(), String> {
    let (arm, db) = (req(o, "arm")?, req(o, "db")?);
    let rows: usize = req(o, "rows")?.parse().map_err(|_| "rows")?;
    // a missing database would be created empty by the open below, and the error would name something else
    if !std::path::Path::new(db).is_file() {
        return Err(format!("the database {db} does not exist: run build first"));
    }
    let nq: usize = o
        .get("queries-n")
        .map_or(Ok(1000), |s| s.parse())
        .map_err(|_| "queries-n")?;
    let k: usize = o.get("k").map_or(Ok(10), |s| s.parse()).map_err(|_| "k")?;
    let efs: Vec<usize> = o
        .get("efs")
        .map(String::as_str)
        .unwrap_or("50,100,200,400")
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    let label = o.get("label").cloned().unwrap_or_else(|| arm.to_string());
    let mut qf = Fbin::open(req(o, "queries")?)?;
    let dim = qf.dim;
    let measured: Vec<Vec<f32>> = floats(&qf.read(0, nq)?)
        .chunks(dim)
        .map(<[f32]>::to_vec)
        .collect();
    let warm: Vec<Vec<f32>> = floats(&qf.read(nq, nq)?)
        .chunks(dim)
        .map(<[f32]>::to_vec)
        .collect();
    // the published answers: uint32 queries, uint32 width, then queries x width ids
    let mut t = File::open(req(o, "truth")?).map_err(|e| e.to_string())?;
    let mut h = [0u8; 8];
    t.read_exact(&mut h).map_err(|e| e.to_string())?;
    let width = u32::from_le_bytes(h[4..].try_into().unwrap()) as usize;
    let mut raw = vec![0u8; nq * width * 4];
    t.read_exact(&mut raw).map_err(|e| e.to_string())?;
    if k > width {
        return Err(format!(
            "the truth holds {width} ids per query, below k={k}"
        ));
    }
    let mut truth: Vec<HashSet<i64>> = Vec::with_capacity(nq);
    for q in 0..nq {
        let mut want = HashSet::new();
        for j in 0..k {
            let id = u32::from_le_bytes(raw[(q * width + j) * 4..][..4].try_into().unwrap()) as i64;
            // the answers of a larger prefix name rows that this index does not hold: that is not a miss, it is the wrong truth file
            if id as usize >= rows {
                return Err(format!(
                    "truth of query {q} names id {id}, outside the {rows} indexed rows: use the truth of this prefix"
                ));
            }
            want.insert(id);
        }
        truth.push(want);
    }
    let cfg = config(arm, 1)?;
    let mut head: Vec<(String, String)> = vec![
        ("label".into(), jstr(&label)),
        ("arm".into(), jstr(arm)),
        ("rows".into(), rows.to_string()),
        ("dim".into(), dim.to_string()),
        ("k".into(), k.to_string()),
        ("queries".into(), nq.to_string()),
        ("efSearch".into(), cfg.graph.ef_search.to_string()),
        ("compactEfSearch".into(), cfg.compact_ef_search.to_string()),
        (
            "cgroup".into(),
            jstr(cgroup_dir().trim_start_matches("/sys/fs/cgroup")),
        ),
        ("cgroup_memory_max".into(), jstr(&cgroup_file("memory.max"))),
        ("cgroup_cpu_max".into(), jstr(&cgroup_file("cpu.max"))),
        ("jvm_args".into(), jstr("none (Rust, mem164 example)")),
        ("java".into(), jstr("none")),
    ];
    stage("baseline", &head, db, &[]);
    let mut conn = Connection::open(db).map_err(|e| e.to_string())?;
    conn.trace_v2(
        TraceEventCodes::SQLITE_TRACE_ROW,
        Some(|e: TraceEvent<'_>| {
            if let TraceEvent::Row(st) = e
                && st.sql().contains(r#""h" WHERE "id" = ?1"#)
            {
                HOST_ROWS.fetch_add(1, Ordering::Relaxed);
            }
        }),
    )
    .map_err(|e| e.to_string())?;
    let page: i64 = conn
        .query_row("PRAGMA page_size", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let cache: i64 = conn
        .query_row("PRAGMA cache_size", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let mmap: i64 = conn
        .query_row("PRAGMA mmap_size", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    head.push(("sqlite_page_size".into(), page.to_string()));
    head.push(("sqlite_cache_size".into(), cache.to_string()));
    head.push(("sqlite_mmap_size".into(), mmap.to_string()));
    let ix = SqliteIndex::open(&conn, "x", cfg).map_err(|e| e.to_string())?;
    // the fingerprint of `store-once` and `own` is the same, so the stored host mode is read from the manifest: the arm that is reported must
    // be the arm that is measured (the sq8Only flag is in the fingerprint, and `open` has refused a mismatch)
    let host: Option<String> = conn
        .query_row(
            r#"SELECT host_table FROM "main"."x_tv_manifest" WHERE k = 1"#,
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if host.is_some() != (arm != "own") {
        return Err(format!(
            "--arm {arm} but the database was built {}: build and measure must name the same arm",
            if host.is_some() {
                "over a host column (store-once)"
            } else {
                "with its own vector copy (own)"
            }
        ));
    }
    let live = ix.len(&conn).map_err(|e| e.to_string())?;
    if live != rows {
        return Err(format!(
            "--rows {rows} but the index holds {live} live rows: every per-vector figure would be wrong"
        ));
    }
    let info = vec![
        (
            "segments".into(),
            jstr(&format!(
                "{}",
                ix.segment_count(&conn).map_err(|e| e.to_string())?
            )),
        ),
        (
            "live".into(),
            ix.len(&conn).map_err(|e| e.to_string())?.to_string(),
        ),
        (
            "tail_rows".into(),
            ix.tail_rows(&conn).map_err(|e| e.to_string())?.to_string(),
        ),
    ];
    stage("loaded", &head, db, &info);
    let mut scratch = Scratch::new();
    let default_params = || SearchParams::new(k, cfg_ef()).compact_ef(60);
    for q in &warm {
        ix.search(&conn, q, &default_params(), &mut scratch)
            .map_err(|e| e.to_string())?;
    }
    stage("warm", &head, db, &info);
    let mut rec: Vec<(String, String)> = info.clone();
    let mut run = |params: &dyn Fn() -> SearchParams<'static>| -> Result<f64, String> {
        let mut sum = 0.0;
        for (q, want) in measured.iter().zip(&truth) {
            let hits = ix
                .search(&conn, q, &params(), &mut scratch)
                .map_err(|e| e.to_string())?;
            sum += hits.iter().filter(|h| want.contains(&h.id)).count() as f64 / k as f64;
        }
        Ok(sum / measured.len() as f64)
    };
    // the default pass: /proc/self/io and the host-row counter are read at the two ends of the loop and nowhere inside it, so that the
    // delta holds the search (SQLite's snapshot reads and the rescore) and none of the stage reporting; the rescore is counted apart
    let (io0, h0) = (proc_io(), HOST_ROWS.load(Ordering::Relaxed));
    let r = run(&|| default_params())?;
    let (io1, h1) = (proc_io(), HOST_ROWS.load(Ordering::Relaxed));
    rec.push(("recall_default".into(), format!("{r:.6}")));
    for (k, a, b) in [
        ("rchar", io0.0, io1.0),
        ("syscr", io0.1, io1.1),
        ("read_bytes", io0.2, io1.2),
    ] {
        rec.push((format!("loop_io_{k}"), (b - a).to_string()));
    }
    rec.push(("loop_host_rows".into(), (h1 - h0).to_string()));
    stage("default-pass", &head, db, &rec);
    for ef in efs {
        let r = run(&|| SearchParams::new(k, ef))?;
        rec.push((format!("recall_ef{ef}"), format!("{r:.6}")));
    }
    stage("after-recall", &head, db, &rec);
    Ok(())
}

/// the beam of a search that names none (`graph.efSearch` of the library's defaults)
fn cfg_ef() -> usize {
    Config::defaults().graph.ef_search as usize
}
