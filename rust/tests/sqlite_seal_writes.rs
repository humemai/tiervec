//! A seal of the SQLite adapter reads the rows of the tail and writes nothing while it does. SQLite writes a temporary file when it has to
//! sort more than its memory holds, and a sort of the tail query carries the vectors (the updated rows of a tail were written twice over,
//! once for the mean of the codes and once for the codes). Linux only: the bytes are read from `/proc/thread-self/io`.
#![cfg(all(feature = "sqlite", target_os = "linux"))]

use rusqlite::{Connection, params};
use tiervec::{Config, Metric, SqliteIndex};

const DIM: usize = 768;

fn written_by_this_thread() -> u64 {
    std::fs::read_to_string("/proc/thread-self/io")
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("wchar: "))
        .unwrap()
        .parse()
        .unwrap()
}

fn blob(seed: usize) -> Vec<u8> {
    (0..DIM)
        .flat_map(|d| (((seed * 31 + d * 7) % 101) as f32 - 50.0).to_le_bytes())
        .collect()
}

#[test]
fn preparing_a_seal_of_updated_rows_writes_no_temporary_file() {
    let path = std::env::temp_dir().join(format!("tiervec-seal-writes-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.graph.sq8_only = true;
    cfg.graph.sq8_centered = Some(true);
    cfg.build_threads = 1;
    let ix = SqliteIndex::create_over(&conn, "x", "h", "v", DIM, Metric::Cosine, cfg).unwrap();
    let put = |sql: &str, rows: usize, shift: usize| {
        conn.execute_batch("BEGIN").unwrap();
        for id in 0..rows {
            conn.execute(sql, params![id as i64, blob(id + shift)])
                .unwrap();
        }
        conn.execute_batch("COMMIT").unwrap();
    };
    put("INSERT INTO h (id, v) VALUES (?1, ?2)", 1200, 0);
    let plan = ix.prepare_seal(&conn).unwrap().unwrap();
    assert!(ix.publish(&conn, &plan).unwrap());
    // rows before the watermark that changed: the arm of the tail query that reads them by their marks
    put("UPDATE h SET v = ?2 WHERE id = ?1", 1000, 5000);
    // little memory for SQLite, so that a sort of 3 MB of vectors would have to go to a file
    conn.execute_batch("PRAGMA cache_size = 10; PRAGMA temp_store = FILE")
        .unwrap();

    let before = written_by_this_thread();
    assert!(ix.prepare_seal(&conn).unwrap().is_some());
    let written = written_by_this_thread() - before;

    drop(conn);
    let _ = std::fs::remove_file(&path);
    assert!(written < 64 << 10, "the seal's read wrote {written} bytes");
}
