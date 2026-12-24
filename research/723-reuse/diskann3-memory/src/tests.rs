//! Correctness tests on real vectors: `test --pool P --work DIR --n N --kills K --apply background|commit`, cosine or L2. `killer` is the child that gets SIGKILL.
use crate::arms::{apply_of, is_l2, options};
use crate::data::Bin;
use crate::{Args, Res};
use diskann3_memory_proto::{Apply, Index, Options, vector};
use rusqlite::{Connection, params};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

struct T {
    bin: Bin,
    db: PathBuf,
    n: usize,
    checks: usize,
    failed: usize,
    /// how the runs that are not stepped by hand apply committed rows
    apply: Apply,
}
impl T {
    fn check(&mut self, ok: bool, what: String) {
        println!("{} {what}", if ok { "PASS" } else { "FAIL" });
        self.checks += 1;
        self.failed += usize::from(!ok);
    }
    fn opts(&self) -> Options {
        let mut o = options(self.bin.d);
        o.min_rows = 100;
        o.snapshot_share = 0.1;
        o.consolidate_share = 0.02;
        o.apply = self.apply;
        o
    }
    fn open(&self, o: Options) -> Res<Index> {
        Index::open(&self.db, o).map_err(|e| e.to_string().into())
    }
    fn manual(&self) -> Res<Index> {
        let mut o = self.opts();
        o.apply = Apply::Manual;
        self.open(o)
    }
    fn conn(&self) -> Res<Connection> {
        let c = Connection::open(&self.db)?;
        c.busy_timeout(Duration::from_secs(30))?;
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL")?;
        Ok(c)
    }
    /// A new database with rows 1..=n, from the first n vectors of the pool.
    fn fresh(&self, n: usize) -> Res<Connection> {
        for e in ["", "-wal", "-shm", ".dkindex", ".dkindex.tmp"] {
            let _ = std::fs::remove_file(format!("{}{e}", self.db.display()));
        }
        let c = self.conn()?;
        c.execute_batch("CREATE TABLE base(id INTEGER PRIMARY KEY, v BLOB NOT NULL); BEGIN")?;
        for i in 0..n {
            c.execute(
                "INSERT INTO base VALUES (?1, ?2)",
                params![i as i64 + 1, self.bin.bytes(i)],
            )?;
        }
        c.execute_batch("COMMIT")?;
        Ok(c)
    }
    fn put(&self, c: &Connection, id: i64, pi: usize) -> Res<()> {
        c.execute(
            "INSERT INTO base VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET v = excluded.v",
            params![id, self.bin.bytes(pi)],
        )?;
        Ok(())
    }
    fn del(&self, c: &Connection, id: i64) -> Res<()> {
        c.execute("DELETE FROM base WHERE id = ?1", [id])?;
        Ok(())
    }
    /// Random committed and rolled-back transactions: adds, updates, deletes. `ix` is told of every commit.
    fn churn(&self, c: &Connection, r: &mut Rng, txns: usize, ix: Option<&Index>) -> Res<()> {
        let pool = 8 * self.n as u64;
        for _ in 0..txns {
            c.execute_batch("BEGIN IMMEDIATE")?;
            for _ in 0..1 + r.below(8) {
                let id = 1 + r.below(self.n as u64 * 3 / 2) as i64;
                match r.below(3) {
                    0 => self.del(c, id)?,
                    _ => self.put(c, id, r.below(pool) as usize)?,
                }
            }
            if r.below(6) == 0 {
                c.execute_batch("ROLLBACK")?;
            } else {
                c.execute_batch("COMMIT")?;
                if let Some(ix) = ix {
                    ix.committed();
                }
            }
        }
        Ok(())
    }
    fn ask(&self, ix: &Index, c: &Connection, pi: usize, k: usize) -> Res<Vec<(i64, f32)>> {
        ix.search(c, &self.bin.row(pi), k)
            .map_err(|e| e.to_string().into())
    }
    fn is_at(&self, ix: &Index, c: &Connection, pi: usize, id: i64) -> Res<bool> {
        Ok(self
            .ask(ix, c, pi, 1)?
            .first()
            .is_some_and(|h| h.0 == id && h.1.abs() < 1e-4))
    }
    fn base_ids(c: &Connection) -> Res<Vec<i64>> {
        let mut st = c.prepare("SELECT id FROM base ORDER BY id")?;
        let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(v)
    }
    /// recall@10 of 100 queries against an exact comparison of every row of `base`
    fn recall(&self, ix: &Index, c: &Connection) -> Res<f64> {
        let o = self.opts();
        let mut st = c.prepare("SELECT id, v FROM base")?;
        let mut rows = st.query([])?;
        let mut all = Vec::new();
        while let Some(r) = rows.next()? {
            let v = vector(&o, r.get_ref(1)?.as_blob()?).map_err(|e| e.to_string())?;
            all.push((r.get::<_, i64>(0)?, v));
        }
        let mut hit = 0;
        for i in 0..100 {
            let pi = 9 * self.n + i;
            let q = vector(&o, &self.bin.bytes(pi)).map_err(|e| e.to_string())?;
            let mut d: Vec<(f32, i64)> = all
                .iter()
                .map(|(id, v)| (v.iter().zip(&q).map(|(a, b)| (a - b) * (a - b)).sum(), *id))
                .collect();
            d.sort_by(|a, b| a.0.total_cmp(&b.0));
            let got: HashSet<i64> = self.ask(ix, c, pi, 10)?.iter().map(|h| h.0).collect();
            hit += d.iter().take(10).filter(|x| got.contains(&x.1)).count();
        }
        Ok(hit as f64 / 1000.0)
    }
    /// The index returns exactly the rows of `base`, with their current codes, and finds them (of 100 rows queried by their own
    /// vector, one may be missed: the search is approximate).
    fn state(&mut self, ix: &Index, c: &Connection, what: &str) -> Res<()> {
        let base = Self::base_ids(c)?;
        let (ids, codes) = ix.audit(c).map_err(|e| e.to_string())?;
        let mut miss = 0;
        for &id in base.iter().step_by((base.len() / 100).max(1)) {
            let b: Vec<u8> = c.query_row("SELECT v FROM base WHERE id = ?1", [id], |r| r.get(0))?;
            let q: Vec<f32> = b
                .as_chunks::<4>()
                .0
                .iter()
                .map(|x| f32::from_le_bytes(*x))
                .collect();
            let got = ix.search(c, &q, 10).map_err(|e| e.to_string())?;
            // the same vector may be under two ids, so look for distance 0 as well
            miss += usize::from(!got.iter().any(|h| h.0 == id || h.1.abs() < 1e-5));
        }
        let recall = self.recall(ix, c)?;
        let integrity: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        let s = ix.stats();
        self.check(
            ids == base && codes && miss <= 1 && recall >= 0.95 && integrity == "ok" && s.errors == 0,
            format!(
                "{what}: {} rows, ids equal {}, codes current {codes}, self-search misses {miss}, recall@10 {recall:.3}, integrity {integrity}, errors {} {}, opened from {}",
                base.len(),
                ids == base,
                s.errors,
                s.last_error,
                s.opened_from
            ),
        );
        Ok(())
    }
    fn settle(ix: &Index) -> Res<()> {
        while ix.step().map_err(|e| e.to_string())? {}
        Ok(())
    }

    fn transactions(&mut self, apply: Apply) -> Res<()> {
        let n = self.n;
        let c = self.fresh(n)?;
        let mut o = self.opts();
        o.apply = apply;
        let ix = self.open(o)?;
        let tag = format!("apply {apply:?}");
        let (new, id, victim, upd) = (n + 1, n as i64 + 1, 7i64, 11i64);

        c.execute_batch("BEGIN IMMEDIATE")?;
        self.put(&c, id, new)?;
        let added = self.is_at(&ix, &c, new, id)?;
        self.del(&c, id)?;
        let gone = !self.ask(&ix, &c, new, 10)?.iter().any(|h| h.0 == id);
        self.del(&c, victim)?;
        let victim_gone = !self
            .ask(&ix, &c, victim as usize - 1, 10)?
            .iter()
            .any(|h| h.0 == victim);
        self.put(&c, upd, n + 2)?;
        let by_new = self.is_at(&ix, &c, n + 2, upd)?;
        let not_by_old = !self.is_at(&ix, &c, upd as usize - 1, upd)?;
        self.check(
            added && gone && victim_gone && by_new && not_by_old,
            format!("own transaction ({tag}): add seen {added}, delete of it seen {gone}, old row deleted {victim_gone}, update found by new vector {by_new} and not by old {not_by_old}"),
        );
        c.execute_batch("ROLLBACK")?;
        let back = self.is_at(&ix, &c, victim as usize - 1, victim)?
            && self.is_at(&ix, &c, upd as usize - 1, upd)?
            && !self.is_at(&ix, &c, n + 2, upd)?;
        self.check(
            back,
            format!("rollback ({tag}): deleted row and old vector are back {back}"),
        );
        // the log numbers of the rolled-back rows are handed out again, with other vectors
        c.execute_batch("BEGIN IMMEDIATE")?;
        self.put(&c, id, n + 3)?;
        let reused = self.is_at(&ix, &c, n + 3, id)? && !self.is_at(&ix, &c, new, id)?;
        c.execute_batch("COMMIT")?;
        ix.committed();
        if apply == Apply::Commit {
            let left = ix.waiting(&c).map_err(|e| e.to_string())?;
            let found = self.is_at(&ix, &c, n + 3, id)?;
            self.check(
                left == 0 && found,
                format!("after `committed` ({tag}): {left} ids left in the list, the row is found in the graph {found}"),
            );
        }
        self.check(
            reused,
            format!(
                "same id and log numbers after a rollback ({tag}): the new vector is used {reused}"
            ),
        );

        c.execute_batch("BEGIN IMMEDIATE")?;
        self.put(&c, id + 1, n + 4)?;
        c.execute_batch("SAVEPOINT s")?;
        self.put(&c, id + 2, n + 5)?;
        self.del(&c, 20)?;
        let inside = self.is_at(&ix, &c, n + 5, id + 2)? && !self.is_at(&ix, &c, 19, 20)?;
        c.execute_batch("ROLLBACK TO s; RELEASE s")?;
        let after = self.is_at(&ix, &c, n + 4, id + 1)?
            && self.is_at(&ix, &c, 19, 20)?
            && !self.is_at(&ix, &c, n + 5, id + 2)?;
        c.execute_batch("COMMIT")?;
        ix.committed();
        self.check(inside && after, format!("savepoint rollback ({tag}): seen inside {inside}, dropped and the earlier add kept {after}"));
        if apply == Apply::Manual {
            Self::settle(&ix)?;
        }
        self.state(&ix, &c, &format!("after the transactions ({tag})"))
    }

    fn churn_and_snapshots(&mut self) -> Res<()> {
        let c = self.fresh(self.n)?;
        // with `commit` the churn goes through `committed`; otherwise it is stepped by hand, so that the counts are the same every run
        let ix = if self.apply == Apply::Commit {
            self.open(self.opts())?
        } else {
            self.manual()?
        };
        let (_, _, _, _, degree) = ix.shape();
        println!(
            "NOTE mean degree after the build (alpha {}): {degree:.1}",
            self.opts().build.alpha
        );
        self.state(&ix, &c, "after the build")?;
        let mut r = Rng(11);
        for _ in 0..30 {
            self.churn(&c, &mut r, self.n / 45, Some(&ix))?;
            ix.step().map_err(|e| e.to_string())?;
        }
        Self::settle(&ix)?;
        let s = ix.stats();
        let (live, slots, free, retired, degree) = ix.shape();
        self.check(
            s.snapshots >= 2 && s.passes >= 1,
            format!("churn: {} snapshots, {} cleaning passes, {live} live, {slots} slots, {free} free, {retired} retired, mean degree {degree:.1}", s.snapshots, s.passes),
        );
        self.state(&ix, &c, "after the churn")?;

        // a snapshot, then rows that only the log has
        ix.snapshot().map_err(|e| e.to_string())?;
        drop(ix);
        self.churn(&c, &mut r, self.n / 20, None)?;
        let ix = self.manual()?;
        let s = ix.stats();
        self.check(
            s.opened_from == "snapshot" && s.replayed > 0,
            format!(
                "open from snapshot and log: opened from {}, {} log rows applied",
                s.opened_from, s.replayed
            ),
        );
        self.state(&ix, &c, "after the replay")?;
        drop(ix);

        let file = PathBuf::from(format!("{}.dkindex", self.db.display()));
        let good = std::fs::read(&file)?;
        let mut bad = good.clone();
        bad[good.len() / 2] ^= 1;
        for (what, bytes) in [
            ("one flipped bit", Some(&bad[..])),
            ("cut short", Some(&good[..good.len() / 3])),
            ("missing", None),
        ] {
            match bytes {
                Some(b) => std::fs::write(&file, b)?,
                None => std::fs::remove_file(&file)?,
            }
            let ix = self.manual()?;
            let from = ix.stats().opened_from;
            self.check(
                from != "snapshot",
                format!("snapshot {what}: rebuilt, reason: {from}"),
            );
            self.state(&ix, &c, &format!("after the rebuild ({what})"))?;
        }

        c.execute_batch("DROP TRIGGER dk_log_delete")?;
        self.del(&c, Self::base_ids(&c)?[0])?;
        let ix = self.manual()?;
        let from = ix.stats().opened_from;
        self.check(
            from != "snapshot",
            format!("a trigger was dropped: rebuilt, reason: {from}"),
        );
        self.state(&ix, &c, "after the rebuild (trigger)")
    }

    /// The database is restored from a backup while the newer snapshot stays beside it.
    fn restored_backup(&mut self) -> Res<()> {
        let c = self.fresh(self.n)?;
        let ix = self.manual()?;
        let mut r = Rng(23);
        self.churn(&c, &mut r, 20, None)?;
        Self::settle(&ix)?;
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
        let backup = std::fs::read(&self.db)?;
        self.churn(&c, &mut r, 60, None)?;
        Self::settle(&ix)?;
        ix.snapshot().map_err(|e| e.to_string())?;
        drop(ix);
        drop(c);
        for diverged in [false, true] {
            let keep = std::fs::read(format!("{}.dkindex", self.db.display()))?;
            for e in ["-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{e}", self.db.display()));
            }
            std::fs::write(&self.db, &backup)?;
            std::fs::write(format!("{}.dkindex", self.db.display()), &keep)?;
            let c = self.conn()?;
            if diverged {
                // other writes reach the same log numbers as the snapshot and pass them
                self.churn(&c, &mut Rng(99), 200, None)?;
            }
            let ix = self.manual()?;
            let from = ix.stats().opened_from;
            self.check(
                from.contains("history"),
                format!(
                    "restored backup{}: the newer snapshot is not used, reason: {from}",
                    if diverged { ", then other writes" } else { "" }
                ),
            );
            self.state(&ix, &c, "after the restore")?;
            // make the file of the newer history again for the second round
            std::fs::write(format!("{}.dkindex", self.db.display()), &keep)?;
        }
        Ok(())
    }

    /// Issue #723: a search that leaves candidates unread answers as one that reads the whole candidate list, and reads far fewer rows.
    /// The bound is statistical (4 standard deviations), so a tiny share may differ: fewer than 1 hit in 1,000, as in tiervec's test.
    fn bounded_recheck(&mut self) -> Res<()> {
        let c = self.fresh(self.n)?;
        let ix = self.manual()?;
        for changed in [false, true] {
            if changed {
                // rows that only the log has: they are compared first and tighten the k-th distance
                self.churn(&c, &mut Rng(31), 40, None)?;
            }
            for (k, l) in [(1, 80), (10, 40), (10, 200), (100, 200)] {
                let (mut hits, mut differ, mut full_reads, mut reads) = (0, 0, 0, 0);
                let (mut seen, mut beyond) = (0usize, 0usize);
                ix.set_effort(l, usize::MAX);
                for i in 0..100 {
                    let pi = 9 * self.n + i;
                    let ask = |sigmas: f32, reads: &mut u64| -> Res<Vec<(i64, f32)>> {
                        ix.set_sigmas(sigmas);
                        let before = ix.rows_read();
                        let got = self.ask(&ix, &c, pi, k)?;
                        *reads += ix.rows_read() - before;
                        Ok(got)
                    };
                    let full = ask(0.0, &mut full_reads)?;
                    let got = ask(4.0, &mut reads)?;
                    hits += full.len();
                    differ += full.iter().filter(|h| !got.contains(h)).count();
                    let z = ix
                        .bound_errors(&c, &self.bin.row(pi))
                        .map_err(|e| e.to_string())?;
                    seen += z.len();
                    beyond += z.iter().filter(|z| **z > 4.0).count();
                }
                // for k near the size of the list there is little to leave unread
                let fewer = if k <= 10 {
                    reads * 4 <= full_reads * 3
                } else {
                    reads <= full_reads
                };
                self.check(
                    differ * 1000 < hits && beyond * 1000 < seen && fewer,
                    format!("bounded recheck (k {k}, list {l}, changed rows {changed}): {differ} of {hits} hits differ from the full recheck, {reads} rows read for {full_reads}, {beyond} of {seen} candidates beyond 4 deviations"),
                );
            }
        }
        Ok(())
    }

    /// L2, a quantizer trained on 1,000 rows, then a cluster far above the trained maximum in a third of the dimensions: its codes clamp and
    /// its estimates lie far above the exact distances. The bounded recheck has to find what the full recheck of the same list finds.
    fn drifted_cluster(&mut self) -> Res<()> {
        const OLD: usize = 1000;
        const NEW: usize = 600;
        let c = self.fresh(OLD)?;
        let mut o = self.opts();
        o.apply = Apply::Manual;
        o.l2 = true;
        // the graph and the quantizer are built at the open, over the old rows only
        let ix = self.open(o)?;
        let shifted = |pi: usize| -> Vec<f32> {
            let mut v = self.bin.row(pi);
            v.iter_mut().step_by(3).for_each(|x| *x += 2.0);
            v
        };
        let bytes = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        for i in 0..NEW {
            c.execute(
                "INSERT INTO base VALUES (?1, ?2)",
                params![(OLD + i) as i64 + 1, bytes(&shifted(OLD + i))],
            )?;
        }
        Self::settle(&ix)?;
        let mut all = Vec::new();
        let mut st = c.prepare("SELECT id, v FROM base")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let v: Vec<f32> = r
                .get_ref(1)?
                .as_blob()?
                .as_chunks::<4>()
                .0
                .iter()
                .map(|x| f32::from_le_bytes(*x))
                .collect();
            all.push((r.get::<_, i64>(0)?, v));
        }
        let mut results = Vec::new();
        for (k, l) in [(1, 80), (10, 40), (10, 200)] {
            ix.set_effort(l, usize::MAX);
            let (mut full_hits, mut hits, mut full_reads, mut reads) = (0, 0, 0, 0);
            for i in 0..100 {
                let q = shifted(9 * self.n + i);
                let mut d: Vec<(f32, i64)> = all
                    .iter()
                    .map(|(id, v)| (v.iter().zip(&q).map(|(a, b)| (a - b) * (a - b)).sum(), *id))
                    .collect();
                d.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (sigmas, found, read) in [
                    (0.0, &mut full_hits, &mut full_reads),
                    (4.0, &mut hits, &mut reads),
                ] {
                    ix.set_sigmas(sigmas);
                    let before = ix.rows_read();
                    let got = ix.search(&c, &q, k).map_err(|e| e.to_string())?;
                    *read += ix.rows_read() - before;
                    *found += d
                        .iter()
                        .take(k)
                        .filter(|x| got.iter().any(|h| h.0 == x.1))
                        .count();
                }
            }
            let of = (100 * k) as f64;
            let (full, bounded) = (full_hits as f64 / of, hits as f64 / of);
            results.push((
                full - bounded <= 0.002 && full > 0.5,
                format!("drifted cluster (L2, k {k}, list {l}): recall {bounded:.4} with the bound, {full:.4} with the full recheck, {reads} rows read for {full_reads}"),
            ));
        }
        for (ok, what) in results {
            self.check(ok, what);
        }
        Ok(())
    }

    /// How many of `rows` (row id, pool index of the vector the row holds in this connection's view) a search finds by that vector.
    fn found(&self, ix: &Index, c: &Connection, rows: &[(i64, usize)]) -> Res<usize> {
        let mut n = 0;
        for &(id, pi) in rows {
            n += usize::from(
                self.ask(ix, c, pi, 5)?
                    .iter()
                    .any(|h| h.0 == id && h.1.abs() < 1e-4),
            );
        }
        Ok(n)
    }

    /// A connection with an open read transaction while others commit: a search answers for the rows that this connection sees.
    fn old_reader(&mut self) -> Res<()> {
        let n = self.n;
        let c = self.fresh(n)?;
        let ix = self.manual()?;
        let reader = self.conn()?;
        reader.execute_batch("BEGIN")?;
        let ids = Self::base_ids(&reader)?;
        // update a third of the rows, delete a third, add as many as the table holds
        c.execute_batch("BEGIN")?;
        for i in 1..=n / 3 {
            self.put(&c, i as i64, n + i)?;
            self.del(&c, (n / 3 + i) as i64)?;
        }
        for i in 1..=n {
            self.put(&c, (n + i) as i64, 2 * n + i)?;
        }
        c.execute_batch("COMMIT")?;
        let old: Vec<(i64, usize)> = (1..=10)
            .chain(n as i64 / 3 + 1..=n as i64 / 3 + 10)
            .map(|id| (id, id as usize - 1))
            .collect();
        for settled in [false, true] {
            if settled {
                Self::settle(&ix)?;
            }
            let found = self.found(&ix, &reader, &old)?;
            let mut foreign = 0;
            for i in 1..=20 {
                for h in self.ask(&ix, &reader, 2 * n + i, 10)? {
                    foreign += usize::from(!ids.contains(&h.0));
                }
            }
            let recall = self.recall(&ix, &reader)?;
            self.check(
                found == old.len() && foreign == 0 && recall >= 0.95,
                format!("old read view (graph changed {settled}): {found} of {} old rows found, {foreign} rows of later commits returned, recall@10 {recall:.3}", old.len()),
            );
        }
        let st = ix.stats();
        self.check(
            st.full_scans == 0,
            format!(
                "old read view: answered through the graph, {} full scans",
                st.full_scans
            ),
        );
        reader.execute_batch("COMMIT")?;
        self.state(&ix, &reader, "the reader after its transaction")?;
        // a view older than the opened index: nothing names what changed, so every row is compared
        reader.execute_batch("BEGIN")?;
        let ids = Self::base_ids(&reader)?;
        let by_vector: Vec<(i64, usize)> = (1..=10).map(|i| (i as i64, n + i)).collect();
        for &(id, _) in &by_vector {
            self.del(&c, id)?;
        }
        // saved after the reader's view: the loaded graph no longer has these rows, and nothing names them
        Self::settle(&ix)?;
        ix.snapshot().map_err(|e| e.to_string())?;
        drop(ix);
        let ix = self.manual()?;
        let found = self.found(&ix, &reader, &by_vector)?;
        let foreign = self
            .ask(&ix, &reader, 0, 10)?
            .iter()
            .filter(|h| !ids.contains(&h.0))
            .count();
        let st = ix.stats();
        self.check(
            found == 10 && foreign == 0 && st.full_scans > 0,
            format!("view older than the open: {found} of 10 rows found, {foreign} foreign, {} full scans", st.full_scans),
        );
        reader.execute_batch("COMMIT")?;
        Ok(())
    }

    /// A second `Index` on the database, as a second process that only reads has it: the first applies, saves, and trims the log.
    fn second_index(&mut self) -> Res<()> {
        let n = self.n;
        let c = self.fresh(n)?;
        let first = self.manual()?;
        let second = self.manual()?;
        let mut rows = Vec::new();
        for round in 0..3 {
            c.execute_batch("BEGIN")?;
            for i in 0..300 {
                let pi = (round + 1) * n + i;
                self.put(&c, (pi + 1) as i64, pi)?;
                rows.push(((pi + 1) as i64, pi));
            }
            c.execute_batch("COMMIT")?;
            Self::settle(&first)?;
            first.snapshot().map_err(|e| e.to_string())?;
            let found = self.found(&second, &c, &rows)?;
            self.check(
                found == rows.len(),
                format!(
                    "second index, round {round}, before it applied: {found} of {} new rows found",
                    rows.len()
                ),
            );
        }
        Self::settle(&second)?;
        self.state(&second, &c, "the second index")?;
        let st = second.stats();
        self.check(
            st.reloads >= 1 && st.snapshots == 0,
            format!(
                "second index: {} reloads after the log was trimmed past it, {} files saved by it",
                st.reloads, st.snapshots
            ),
        );
        // a connection that cannot write: the search needs no write
        let ro = Connection::open_with_flags(&self.db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let found = self.found(&second, &ro, &rows)?;
        self.check(
            found == rows.len(),
            format!("read-only connection: {found} of {} rows found", rows.len()),
        );
        drop(ro);
        drop(first);
        drop(second);
        let ix = self.manual()?;
        self.state(&ix, &c, "after both closed")
    }

    /// The saved file is written while committed rows wait, so it holds rows as they are later than its log position. A backup from
    /// between the two is then restored beside it.
    fn backup_older_than_the_saved_rows(&mut self) -> Res<()> {
        let c = self.fresh(self.n)?;
        let ix = self.manual()?;
        c.execute_batch("BEGIN")?;
        for i in 0..300 {
            self.put(&c, i as i64 + 1, self.n + i)?;
        }
        c.execute_batch("COMMIT; PRAGMA wal_checkpoint(TRUNCATE)")?;
        let backup = std::fs::read(&self.db)?;
        for i in 0..50 {
            self.del(&c, i + 1)?;
        }
        // one batch: the first 256 log rows, with the rows as they are now
        ix.step().map_err(|e| e.to_string())?;
        ix.snapshot().map_err(|e| e.to_string())?;
        let file = format!("{}.dkindex", self.db.display());
        let keep = std::fs::read(&file)?;
        drop(ix);
        drop(c);
        for e in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{e}", self.db.display()));
        }
        std::fs::write(&self.db, &backup)?;
        std::fs::write(&file, &keep)?;
        let c = self.conn()?;
        let ix = self.manual()?;
        let rows: Vec<(i64, usize)> = (0..50).map(|i| (i as i64 + 1, self.n + i)).collect();
        let found = self.found(&ix, &c, &rows)?;
        let from = ix.stats().opened_from;
        self.check(
            found == 50,
            format!(
                "a backup older than the saved rows: {found} of 50 rows found, opened from {from}"
            ),
        );
        Self::settle(&ix)?;
        self.state(&ix, &c, "after that restore")
    }

    /// A filtered search returns only allowed rows and `k` of them, also for rows that the graph does not have yet or has newer than
    /// the view.
    fn filtered(&mut self) -> Res<()> {
        let n = self.n;
        let c = self.fresh(n)?;
        for (exact, what) in [(0, "graph walk"), (usize::MAX, "exact")] {
            let mut o = self.opts();
            o.apply = Apply::Manual;
            o.filter_exact = exact;
            let ix = self.open(o)?;
            let reader = self.conn()?;
            reader.execute_batch("BEGIN")?;
            let before = Self::base_ids(&reader)?;
            // not in the graph: new rows, some allowed and some not; deleted and changed rows
            let first = 1 + Self::base_ids(&c)?.last().copied().unwrap_or(0);
            c.execute_batch("BEGIN")?;
            for i in 0..200 {
                self.put(&c, first + i, n + i as usize)?;
            }
            for &id in before.iter().step_by(7) {
                self.del(&c, id)?;
            }
            c.execute_batch("COMMIT")?;
            for settled in [false, true] {
                if settled {
                    Self::settle(&ix)?;
                }
                for (name, view) in [("the old view", &reader), ("now", &c)] {
                    let ids = Self::base_ids(view)?;
                    let allowed: Vec<i64> = ids.iter().copied().filter(|i| i % 3 == 0).collect();
                    let (mut wrong, mut short, mut own) = (0, 0, 0);
                    for i in 0..50 {
                        // rows by their own vector: every third one is allowed
                        let id = ids[i * ids.len() / 50];
                        let b: Vec<u8> =
                            view.query_row("SELECT v FROM base WHERE id = ?1", [id], |r| r.get(0))?;
                        let q: Vec<f32> = b
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|x| f32::from_le_bytes(*x))
                            .collect();
                        let got = ix
                            .search_filtered(view, &q, 10, &allowed)
                            .map_err(|e| e.to_string())?;
                        short += usize::from(got.len() != 10);
                        wrong += got
                            .iter()
                            .filter(|h| allowed.binary_search(&h.0).is_err())
                            .count();
                        own += usize::from(id % 3 == 0 && !got.iter().any(|h| h.1.abs() < 1e-4));
                    }
                    self.check(
                        wrong == 0 && short == 0 && own <= 1,
                        format!("filtered {what}, {name} (graph changed {settled}): {wrong} rows not allowed, {short} searches short of 10, {own} own rows missed"),
                    );
                }
            }
            reader.execute_batch("COMMIT")?;
            let few: Vec<i64> = Self::base_ids(&c)?.into_iter().take(4).collect();
            let got = ix
                .search_filtered(&c, &self.bin.row(0), 10, &few)
                .map_err(|e| e.to_string())?;
            self.check(
                got.len() == 4,
                format!("filtered {what}: {} rows for 4 allowed", got.len()),
            );
        }
        Ok(())
    }

    /// A clean close saves what changed, so the next open replays nothing.
    fn save_on_close(&mut self) -> Res<()> {
        let c = self.fresh(self.n)?;
        let ix = self.manual()?;
        self.churn(&c, &mut Rng(41), 40, None)?;
        Self::settle(&ix)?;
        drop(ix);
        let ix = self.manual()?;
        let s = ix.stats();
        self.check(
            s.opened_from == "snapshot" && s.replayed == 0,
            format!(
                "open after a close: opened from {}, {} log rows applied",
                s.opened_from, s.replayed
            ),
        );
        self.state(&ix, &c, "after the close and open")
    }

    fn growing_from_empty(&mut self) -> Res<()> {
        let c = self.fresh(0)?;
        let ix = self.manual()?;
        self.put(&c, 1, 0)?;
        let before = self.is_at(&ix, &c, 0, 1)?;
        for i in 1..300 {
            self.put(&c, i as i64 + 1, i)?;
        }
        Self::settle(&ix)?;
        let (live, ..) = ix.shape();
        self.check(before && live == 300, format!("an empty table: the first row is found without a graph {before}, graph of {live} rows built at 100 and up"));
        self.state(&ix, &c, "after growing from empty")
    }

    fn kills(&mut self, work: &Path, kills: usize) -> Res<()> {
        let c = self.fresh(self.n)?;
        drop(self.manual()?);
        let mut r = Rng(5);
        let mut points = vec![
            "snapshot-mid",
            "snapshot-before-rename",
            "snapshot-before-trim",
            "replay-mid",
            "replay-mid",
        ];
        if self.apply == Apply::Commit {
            // between the SQLite commit and the graph update
            points.extend(["committed", "committed"]);
        }
        let apply = match self.apply {
            Apply::Commit => "commit".to_string(),
            Apply::Upto(n) => n.to_string(),
            _ => "background".to_string(),
        };
        for round in 0..kills + points.len() {
            let point = points
                .get(round.wrapping_sub(kills))
                .copied()
                .unwrap_or("random");
            if point == "replay-mid" {
                // writes while no index is open: only the triggers see them
                self.churn(&c, &mut r, 200, None)?;
            }
            let mut child = Command::new(std::env::current_exe()?)
                .args(["killer", "--metric", if is_l2() { "l2" } else { "cos" }])
                .args(["--apply", &apply])
                .args(["--pool", &work.join("pool").display().to_string()])
                .args(["--db", &self.db.display().to_string()])
                .args([
                    "--n",
                    &self.n.to_string(),
                    "--seed",
                    &(round + 1).to_string(),
                ])
                .env("DKM_HOOK", point)
                .stdout(Stdio::piped())
                .spawn()?;
            let mut lines = BufReader::new(child.stdout.take().ok_or("no pipe")?).lines();
            // wait for the point, or for the writes to start and then a random moment
            let want = if point == "random" {
                "WRITING".to_string()
            } else {
                format!("AT {point}")
            };
            let mut reached = false;
            for line in lines.by_ref() {
                if line? == want {
                    reached = true;
                    break;
                }
            }
            if point == "random" {
                std::thread::sleep(Duration::from_millis(20 + r.below(1500)));
            }
            let running = child.try_wait()?.is_none();
            child.kill()?;
            child.wait()?;
            let ix = self.manual()?;
            self.check(
                reached && running,
                format!("SIGKILL round {round} ({point}): the child was at the point and alive"),
            );
            self.state(&ix, &c, &format!("after SIGKILL round {round} ({point})"))?;
        }
        Ok(())
    }
}

pub fn killer_cmd(a: &Args) -> Res<()> {
    let bin = Bin::open(&a.req("pool"))?;
    let t = T {
        bin,
        db: PathBuf::from(a.req("db")),
        n: a.num("n", None),
        checks: 0,
        failed: 0,
        apply: apply_of(&a.req("apply")),
    };
    let mut o = t.opts();
    o.snapshot_share = 0.02;
    o.hook = |p| {
        if std::env::var("DKM_HOOK").is_ok_and(|w| w == p) {
            println!("AT {p}");
            let _ = std::io::stdout().flush();
            std::thread::sleep(Duration::from_secs(600));
        }
    };
    let c = t.conn()?;
    let ix = t.open(o)?;
    println!("WRITING");
    std::io::stdout().flush()?;
    let mut r = Rng(1000 + a.num::<u64>("seed", None));
    // ends by the parent's SIGKILL; the bound keeps a lost child from running on
    let end = std::time::Instant::now() + Duration::from_secs(300);
    while std::time::Instant::now() < end {
        t.churn(&c, &mut r, 1, Some(&ix))?;
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

pub fn test_cmd(a: &Args) -> Res<()> {
    let work = PathBuf::from(a.req("work"));
    std::fs::create_dir_all(&work)?;
    let pool = a.req("pool");
    // the child opens the pool under one name
    let link = work.join("pool");
    let _ = std::fs::remove_file(&link);
    #[cfg(unix)]
    std::os::unix::fs::symlink(std::fs::canonicalize(&pool)?, &link)?;
    #[cfg(windows)]
    std::fs::hard_link(&pool, &link)?;
    let mut t = T {
        bin: Bin::open(&pool)?,
        db: work.join("t.db"),
        n: a.num("n", Some(1500)),
        checks: 0,
        failed: 0,
        apply: apply_of(&a.get("apply").unwrap_or_else(|| "background".into())),
    };
    t.transactions(Apply::Manual)?;
    t.transactions(t.apply)?;
    t.churn_and_snapshots()?;
    t.restored_backup()?;
    t.old_reader()?;
    t.second_index()?;
    t.backup_older_than_the_saved_rows()?;
    t.filtered()?;
    t.save_on_close()?;
    t.bounded_recheck()?;
    t.drifted_cluster()?;
    t.growing_from_empty()?;
    t.kills(&work, a.num("kills", Some(12)))?;
    println!(
        "SUMMARY {} checks, {} failed ({}, apply {:?})",
        t.checks,
        t.failed,
        if is_l2() { "l2" } else { "cos" },
        t.apply
    );
    if t.failed > 0 {
        return Err("a check failed".into());
    }
    Ok(())
}
