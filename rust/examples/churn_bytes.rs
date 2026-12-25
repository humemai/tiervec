//! Bytes that the SQLite adapter writes per added or updated row under churn, over a host column (codes only, centered, `MergeMode::Insert`).
//!
//! `churn_bytes load pool.bin db` builds the index over `ROWS` rows (default 100,000) and then changes `CHANGES` rows (default `ROWS`) in
//! batches of `BATCH` (5,000): 60% updates, 20% adds, 20% deletes, with `maintain` after each batch. `GRAPHS=1` keeps one segment.
//! `GROW=1` takes the flat graph that grows (tiervec#752) with `REPAIR=1` for `repairDeletes`; `MIX=same` makes every change an update,
//! `MIX=new` a delete and then an add.
//! `churn_bytes open db` opens the database in a new process and runs one search: time, memory, and the hits of 100 queries.
//! Linux only (`/proc`). The pool file is `u32 n, u32 d`, then `n * d` little-endian f32.

use std::os::unix::fs::FileExt;
use std::time::Instant;

use rusqlite::{Connection, params};
use tiervec::{Config, MergeMode, Metric, Scratch, SearchParams, SqliteIndex};

fn setting(name: &str, default: usize) -> usize {
    std::env::var(name).map_or(default, |v| v.parse().unwrap())
}

fn config() -> Config {
    let mut c = Config::defaults();
    c.graph.sq8 = true;
    c.graph.sq8_only = true;
    c.graph.sq8_centered = Some(true);
    c.merge_mode = MergeMode::Insert;
    c.build_threads = 3;
    if std::env::var("GRAPHS").as_deref() == Ok("1") {
        c.max_segments = 1;
        c.tail_limit = 5000;
    }
    if std::env::var("GROW").as_deref() == Ok("1") {
        c.graph.sq8_centered = None;
        c.graph.flat = true;
        c.graph.ef_construction = 64;
        c.graph.pruned_degree = 28;
        c.graph.alpha = 1.1;
        c.merge_mode = MergeMode::Grow;
        c.tail_limit = 500;
        c.dead_fraction = 0.1;
        c.build_threads = 1;
        c.repair_deletes = std::env::var("REPAIR").as_deref() == Ok("1");
    }
    c
}

/// a value in kB of `/proc/self/status`
fn status(name: &str) -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = s.lines().find(|l| l.starts_with(name)).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn written() -> u64 {
    let s = std::fs::read_to_string("/proc/self/io").unwrap();
    let line = s.lines().find(|l| l.starts_with("write_bytes:")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn connect(db: &str) -> Connection {
    let c = Connection::open(db).unwrap();
    c.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA wal_autocheckpoint=4000;",
    )
    .unwrap();
    c
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args[1].as_str() {
        "load" => load(&args[2], &args[3]),
        "open" => open(&args[2]),
        other => panic!("unknown command {other}"),
    }
}

fn load(pool: &str, db: &str) {
    let file = std::fs::File::open(pool).unwrap();
    let mut h = [0u8; 8];
    file.read_exact_at(&mut h, 0).unwrap();
    // from the length: the header can name the whole set that a prefix file was cut from
    let dim = u32::from_le_bytes(h[4..].try_into().unwrap()) as usize;
    let n = (file.metadata().unwrap().len() as usize - 8) / (dim * 4);
    let mut next = 0usize;
    let mut vector = move || {
        let mut b = vec![0u8; dim * 4];
        file.read_exact_at(&mut b, 8 + ((next % n) * dim * 4) as u64)
            .unwrap();
        next += 1;
        b
    };
    let rows = setting("ROWS", 100_000);
    let changes = setting("CHANGES", rows);
    let batch = setting("BATCH", 5000);
    let c = connect(db);
    c.execute_batch("CREATE TABLE base (id INTEGER PRIMARY KEY, v BLOB NOT NULL)")
        .unwrap();
    let ix =
        SqliteIndex::create_over(&c, "ix", "base", "v", dim, Metric::Cosine, config()).unwrap();
    c.execute_batch("BEGIN").unwrap();
    for id in 0..rows {
        c.prepare_cached("INSERT INTO base VALUES (?1, ?2)")
            .unwrap()
            .execute(params![id as i64, vector()])
            .unwrap();
    }
    c.execute_batch("COMMIT").unwrap();
    ix.maintain(&c).unwrap();
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();

    let mut live: Vec<i64> = (0..rows as i64).collect();
    let mut new_id = rows as i64;
    let (mut changed, mut host, mut index, mut merges, mut seals) = (0usize, 0u64, 0u64, 0, 0);
    let mut random = 0x9E37_79B9_7F4A_7C15u64;
    let mut pick = move |len: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % len as u64) as usize
    };
    let mix = std::env::var("MIX").unwrap_or_default();
    while changed < changes {
        let start = written();
        c.execute_batch("BEGIN").unwrap();
        for k in 0..batch {
            let what = match mix.as_str() {
                "same" => 0,
                // a delete, then an add
                "new" => 4 - (k % 2),
                _ => k % 5,
            };
            match what {
                0..=2 => {
                    let id = live[pick(live.len())];
                    c.prepare_cached("UPDATE base SET v = ?2 WHERE id = ?1")
                        .unwrap()
                        .execute(params![id, vector()])
                        .unwrap();
                    changed += 1;
                }
                3 => {
                    c.prepare_cached("INSERT INTO base VALUES (?1, ?2)")
                        .unwrap()
                        .execute(params![new_id, vector()])
                        .unwrap();
                    live.push(new_id);
                    new_id += 1;
                    changed += 1;
                }
                _ => {
                    let id = live.swap_remove(pick(live.len()));
                    c.prepare_cached("DELETE FROM base WHERE id = ?1")
                        .unwrap()
                        .execute([id])
                        .unwrap();
                }
            }
        }
        c.execute_batch("COMMIT").unwrap();
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        let middle = written();
        let done = ix.maintain(&c).unwrap();
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        host += middle - start;
        index += written() - middle;
        merges += done.merged;
        seals += done.sealed;
    }
    let size = std::fs::metadata(db).unwrap().len();
    println!(
        "rows={rows} changed={changed} batch={batch} seals={seals} merges={merges} segments={} host_kB_per_row={:.1} index_kB_per_row={:.1} total_kB_per_row={:.1} peak_MiB={} db_MiB={}",
        ix.segment_count(&c).unwrap(),
        host as f64 / changed as f64 / 1000.0,
        index as f64 / changed as f64 / 1000.0,
        (host + index) as f64 / changed as f64 / 1000.0,
        status("VmHWM:") / 1024,
        size >> 20,
    );
}

fn open(db: &str) {
    let c = connect(db);
    let dim: i64 = c
        .query_row("SELECT dim FROM ix_tv_manifest", [], |r| r.get(0))
        .unwrap();
    let start = Instant::now();
    let ix = SqliteIndex::open(&c, "ix", config()).unwrap();
    let mut scratch = Scratch::new();
    let params = SearchParams::new(10, 100);
    let query = |id: i64| {
        let b: Vec<u8> = c
            .query_row(
                "SELECT v FROM base WHERE id >= ?1 ORDER BY id LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .unwrap();
        b.chunks(4)
            .map(|x| f32::from_le_bytes(x.try_into().unwrap()))
            .collect::<Vec<f32>>()
    };
    let first = query(0);
    assert_eq!(first.len(), dim as usize);
    ix.search(&c, &first, &params, &mut scratch).unwrap();
    let opened = start.elapsed();
    let (rss, peak) = (status("VmRSS:") / 1024, status("VmHWM:") / 1024);
    let mut hash = 0u64;
    let mut found = 0;
    for q in 0..100 {
        let hits = ix
            .search(&c, &query(q * 997), &params, &mut scratch)
            .unwrap();
        found += hits.len();
        for h in hits {
            hash = hash.wrapping_mul(0x100_0000_01b3)
                ^ h.id as u64
                ^ u64::from(h.score.to_bits()) << 32;
        }
    }
    println!(
        "open_and_first_search_ms={} rss_MiB={rss} peak_MiB={peak} hits={found} hash={hash:016x} segments={}",
        opened.as_millis(),
        ix.segment_count(&c).unwrap()
    );
}
