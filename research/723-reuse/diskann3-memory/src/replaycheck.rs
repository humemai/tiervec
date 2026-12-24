//! `replaycheck --pool P --work DIR --n N`: the time to open after a tenth of the rows changed since the last save (half updates, a
//! quarter adds, a quarter deletes), as after a crash, with `DKM_THREADS` threads; and the save file's bytes.
use crate::arms::{open_db, options};
use crate::data::Bin;
use crate::{Args, Res};
use diskann3_memory_proto::{Apply, Index};
use rusqlite::params;
use std::path::PathBuf;

pub fn replaycheck_cmd(a: &Args) -> Res<()> {
    let bin = Bin::open(&a.req("pool"))?;
    let n: usize = a.num("n", None);
    let work = PathBuf::from(a.req("work"));
    std::fs::create_dir_all(&work)?;
    let db = work.join(format!("replay-{n}.db"));
    let file = PathBuf::from(format!("{}.dkindex", db.display()));
    let keep = work.join("keep");
    let mut o = options(bin.d);
    o.apply = Apply::Manual;
    if !keep.exists() {
        let c = open_db(&db)?;
        c.execute_batch("CREATE TABLE base(id INTEGER PRIMARY KEY, v BLOB NOT NULL); BEGIN")?;
        for i in 0..n {
            c.execute(
                "INSERT INTO base VALUES (?1, ?2)",
                params![i as i64 + 1, bin.bytes(i)],
            )?;
        }
        c.execute_batch("COMMIT")?;
        drop(Index::open(&db, o.clone()).map_err(|e| e.to_string())?);
        c.execute_batch("BEGIN")?;
        let m = n / 10;
        for i in 0..m / 2 {
            c.execute(
                "UPDATE base SET v = ?2 WHERE id = ?1",
                params![(i * 17 % n) as i64 + 1, bin.bytes(n + i)],
            )?;
        }
        for i in 0..m / 4 {
            c.execute(
                "INSERT INTO base VALUES (?1, ?2)",
                params![(n + i) as i64 + 1, bin.bytes(n + m + i)],
            )?;
            c.execute(
                "DELETE FROM base WHERE id = ?1",
                [(n - 1 - i * 13 % n) as i64 + 1],
            )?;
        }
        c.execute_batch("COMMIT; PRAGMA wal_checkpoint(TRUNCATE)")?;
        drop(c);
        std::fs::copy(&db, &keep)?;
        std::fs::copy(&file, work.join("keep.dkindex"))?;
    }
    // every open starts from the same database and save file
    for e in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{e}", db.display()));
    }
    std::fs::copy(&keep, &db)?;
    std::fs::copy(work.join("keep.dkindex"), &file)?;
    let ix = Index::open(&db, o).map_err(|e| e.to_string())?;
    let s = ix.stats();
    println!(
        "n {n} threads {}: open {:.0} ms, {} log rows replayed, opened from {}, save file {} bytes",
        options(bin.d).threads,
        s.open_ms,
        s.replayed,
        s.opened_from,
        std::fs::metadata(&file)?.len()
    );
    Ok(())
}
