//! `MergeMode::Grow` in the SQLite adapter: a seal grows the graph of a segment and writes a delta of what it changed. What is checked: the
//! answers are those of the live rows, also from a handle that opens the database anew; an older snapshot keeps its own vectors; a delta
//! that is cut, changed or gone is an error; the image is written anew when the deltas reach their share; and an index changes between the
//! modes without a step of its own.
#![cfg(feature = "sqlite")]

use std::collections::BTreeMap;
use std::path::PathBuf;

use rusqlite::Connection;
use tiervec::{Config, MergeMode, Metric, Scratch, SearchParams, SqliteIndex};

const DIM: usize = 24;

fn vector(i: u64) -> Vec<f32> {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    (0..DIM)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            ((x >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        })
        .collect()
}

fn blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn config(mode: MergeMode) -> Config {
    let mut c = Config::defaults();
    c.graph.sq8 = true;
    c.graph.sq8_only = true;
    c.graph.m = 8;
    c.graph.ef_construction = 64;
    c.build_threads = 1;
    c.tail_limit = 50;
    c.merge_mode = mode;
    c
}

/// `config(Grow)` as one flat graph (`graph.flat`) under the link rule of DiskANN, with at most `pruned` links after a prune
fn flat(pruned: u32) -> Config {
    let mut c = config(MergeMode::Grow);
    c.graph.flat = true;
    c.graph.alpha = 1.2;
    c.graph.pruned_degree = pruned;
    c
}

struct Db(PathBuf);

impl Db {
    fn new(name: &str) -> Db {
        let db = Db(std::env::temp_dir().join(format!(
            "tiervec-sqlite-grow-{name}-{}.db",
            std::process::id()
        )));
        db.remove();
        db
    }

    fn open(&self) -> Connection {
        let c = Connection::open(&self.0).unwrap();
        c.pragma_update(None, "journal_mode", "WAL").unwrap();
        c.pragma_update(None, "synchronous", "NORMAL").unwrap();
        c.busy_timeout(std::time::Duration::from_secs(30)).unwrap();
        c
    }

    fn remove(&self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut p = self.0.clone().into_os_string();
            p.push(suffix);
            let _ = std::fs::remove_file(p);
        }
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        self.remove();
    }
}

struct World {
    hosted: bool,
    db: Db,
    conn: Connection,
    ix: SqliteIndex,
    /// id and the number its vector was made from
    live: BTreeMap<i64, u64>,
    /// the state of the stream of changes: no two writes of a run get the same vector
    x: u64,
}

impl World {
    fn new(name: &str, hosted: bool, mode: MergeMode) -> World {
        World::with(name, hosted, config(mode))
    }

    fn with(name: &str, hosted: bool, config: Config) -> World {
        let db = Db::new(&format!("{name}-{hosted}"));
        let conn = db.open();
        let ix = if hosted {
            conn.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
                .unwrap();
            SqliteIndex::create_over(&conn, "x", "h", "v", DIM, Metric::Cosine, config).unwrap()
        } else {
            SqliteIndex::create(&conn, "x", DIM, Metric::Cosine, config).unwrap()
        };
        World {
            hosted,
            db,
            conn,
            ix,
            live: BTreeMap::new(),
            x: 7,
        }
    }

    fn put(&mut self, id: i64, seed: u64) {
        let v = vector(seed);
        if self.hosted {
            self.conn
                .execute(
                    "INSERT INTO h (id, v) VALUES (?1, ?2) ON CONFLICT (id) DO UPDATE SET v = excluded.v",
                    rusqlite::params![id, blob(&v)],
                )
                .unwrap();
        } else {
            self.ix.add(&self.conn, id, &v).unwrap();
        }
        self.live.insert(id, seed);
    }

    fn remove(&mut self, id: i64) {
        if self.hosted {
            self.conn
                .execute("DELETE FROM h WHERE id = ?1", [id])
                .unwrap();
        } else {
            assert!(self.ix.delete(&self.conn, id).unwrap());
        }
        assert!(self.live.remove(&id).is_some());
    }

    /// `rounds` of `writes` changes each (new rows, updates, deletes, and ids that come back), `maintain` after each
    fn churn(&mut self, rounds: u64, writes: u64, check_every: u64) {
        let mut next = self.live.keys().last().map_or(0, |&k| k + 1);
        for round in 0..rounds {
            for _ in 0..writes {
                self.x = self.x.wrapping_mul(6364136223846793005).wrapping_add(1);
                let x = self.x;
                let held = self
                    .live
                    .keys()
                    .nth((x >> 33) as usize % self.live.len().max(1));
                match (x % 10, held.copied()) {
                    (0..=2, Some(id)) => self.put(id, x >> 8),
                    (3, Some(id)) => self.remove(id),
                    // deleted and written again before any seal: it takes its row back
                    (4, Some(id)) => {
                        self.remove(id);
                        self.put(id, x >> 8);
                    }
                    _ => {
                        self.put(next, x >> 8);
                        next += 1;
                    }
                }
            }
            self.ix.maintain(&self.conn).unwrap();
            if round % check_every == 0 {
                self.check(&self.conn, &self.ix);
            }
        }
    }

    /// the live rows are found by their own vectors, with the score of the vector that they hold now, and no other row is returned
    fn check(&self, conn: &Connection, ix: &SqliteIndex) {
        let mut scratch = Scratch::new();
        let (mut found, mut asked) = (0, 0);
        for (&id, &seed) in self.live.iter().step_by(3) {
            let hits = ix
                .search(
                    conn,
                    &vector(seed),
                    &SearchParams::new(5, 400).compact_ef(400),
                    &mut scratch,
                )
                .unwrap();
            assert!(
                hits.iter().all(|h| self.live.contains_key(&h.id)),
                "a row that is gone"
            );
            asked += 1;
            found += usize::from(hits.first().is_some_and(|h| h.id == id && h.score > 0.99));
        }
        assert!(
            found * 100 >= asked * 98,
            "{found} of {asked} rows found by their vectors"
        );
        assert_eq!(ix.len(conn).unwrap(), self.live.len());
    }

    fn scalar(&self, sql: &str) -> i64 {
        self.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn fingerprint(&self) -> String {
        self.conn
            .query_row("SELECT fingerprint FROM x_tv_manifest", [], |r| r.get(0))
            .unwrap()
    }

    fn filled(name: &str, hosted: bool, mode: MergeMode, rows: i64) -> World {
        let mut w = World::new(name, hosted, mode);
        for id in 0..rows {
            w.put(id, id as u64);
        }
        assert!(w.ix.seal(&w.conn).unwrap());
        w
    }
}

#[test]
fn a_graph_grows_under_writes_and_a_new_handle_reads_it() {
    for hosted in [true, false] {
        let mut w = World::filled("model", hosted, MergeMode::Grow, 600);
        let image_parts = w.scalar("SELECT count(*) FROM x_tv_img");
        let before = w.fingerprint();
        w.put(1000, 1000);
        for id in 1001..1060 {
            w.put(id, id as u64);
        }
        w.ix.maintain(&w.conn).unwrap();
        // the growth wrote a delta and no image
        assert_eq!(w.ix.segment_count(&w.conn).unwrap(), 1);
        assert_eq!(w.scalar("SELECT count(*) FROM x_tv_img"), image_parts);
        assert_eq!(w.scalar("SELECT count(DISTINCT seq) FROM x_tv_delta"), 1);
        assert!(w.fingerprint().starts_with(&before) && w.fingerprint().contains(";deltas="));
        w.check(&w.conn, &w.ix);
        let reader = w.db.open();
        let second = SqliteIndex::open(&reader, "x", config(MergeMode::Grow)).unwrap();
        w.check(&reader, &second);
        // the second handle holds a segment now and takes the deltas that follow
        let reads = second.image_reads();
        w.churn(12, 60, 3);
        w.check(&reader, &second);
        let third = SqliteIndex::open(&reader, "x", config(MergeMode::Grow)).unwrap();
        w.check(&reader, &third);
        assert!(
            second.image_reads() <= reads + w.scalar("SELECT next_seg FROM x_tv_manifest") as u64
        );
        SqliteIndex::drop_index(&w.conn, "x").unwrap();
        assert_eq!(
            w.scalar("SELECT count(*) FROM sqlite_master WHERE name LIKE 'x_tv_%'"),
            0
        );
    }
}

#[test]
fn deltas_that_reach_their_share_are_folded_into_a_new_image() {
    for hosted in [true, false] {
        let mut w = World::filled("fold", hosted, MergeMode::Grow, 500);
        let mut folded = false;
        for round in 0..40 {
            w.churn(1, 60, 100);
            folded = w
                .scalar("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'x_tv_base')")
                == 1
                && w.scalar("SELECT count(*) FROM x_tv_base WHERE img <> seg") > 0;
            if folded {
                assert!(round > 0);
                break;
            }
        }
        assert!(folded, "no image was written anew");
        // nothing that no one names is left
        assert_eq!(
            w.scalar("SELECT count(*) FROM x_tv_img WHERE seg NOT IN (SELECT img FROM x_tv_base) AND (seg NOT IN (SELECT id FROM x_tv_seg) OR seg IN (SELECT seg FROM x_tv_base))"),
            0
        );
        assert_eq!(
            w.scalar("SELECT count(*) FROM x_tv_delta AS d WHERE d.seg NOT IN (SELECT id FROM x_tv_seg) OR d.seq <= (SELECT seq FROM x_tv_base AS b WHERE b.seg = d.seg)"),
            0
        );
        let reader = w.db.open();
        let second = SqliteIndex::open(&reader, "x", config(MergeMode::Grow)).unwrap();
        w.check(&reader, &second);
        w.churn(6, 60, 2);
        w.check(&reader, &second);
    }
}

/// The id of row 7 gets a new vector, and the growth puts it in the row that the old one had. A search on a snapshot from before, on the
/// handle that grew the graph or on one that is opened under that snapshot, scores the old vector.
#[test]
fn an_older_snapshot_keeps_the_old_vector_of_a_row_that_is_taken_again() {
    for hosted in [true, false] {
        let mut w = World::filled("snapshot", hosted, MergeMode::Grow, 400);
        // a delta before the snapshot, so that the snapshot holds one too
        for id in 400..460 {
            w.put(id, id as u64);
        }
        w.ix.maintain(&w.conn).unwrap();
        let params = SearchParams::new(1, 400).compact_ef(400);
        let score = |conn: &Connection, ix: &SqliteIndex, seed: u64| {
            let hits = ix
                .search(conn, &vector(seed), &params, &mut Scratch::new())
                .unwrap();
            (hits[0].id, hits[0].score.to_bits())
        };
        let old = w.db.open();
        old.execute_batch("BEGIN").unwrap();
        let before = score(&old, &w.ix, 7);
        assert_eq!(before.0, 7);
        let after_seed = 90_000;
        w.put(7, after_seed);
        for id in 460..520 {
            w.put(id, id as u64);
        }
        let segments = w.ix.segment_count(&w.conn).unwrap();
        w.ix.maintain(&w.conn).unwrap();
        assert_eq!(w.ix.segment_count(&w.conn).unwrap(), segments);
        let new = score(&w.conn, &w.ix, after_seed);
        assert_eq!(new.0, 7);
        assert_eq!(score(&old, &w.ix, 7), before, "the handle that grew");
        let reopened = SqliteIndex::open(&old, "x", config(MergeMode::Grow)).unwrap();
        assert_eq!(score(&old, &reopened, 7), before, "a reopened handle");
        assert_ne!(score(&old, &reopened, after_seed).0, 7);
        assert_eq!(score(&w.conn, &reopened, after_seed), new);
        assert_eq!(score(&w.conn, &w.ix, after_seed), new);
        assert_eq!(score(&old, &reopened, 7), before);
        old.execute_batch("COMMIT").unwrap();
        assert_eq!(score(&old, &reopened, after_seed), new);
    }
}

#[test]
fn a_delta_that_is_cut_changed_or_gone_is_an_error() {
    let mut w = World::filled("damage", true, MergeMode::Grow, 400);
    for round in 0..3 {
        for id in 0..60 {
            w.put(1000 * (round + 1) + id, (1000 * (round + 1) + id) as u64);
        }
        // a seal and not `maintain`, which would fold the deltas away
        assert!(w.ix.seal(&w.conn).unwrap());
    }
    assert_eq!(w.scalar("SELECT count(DISTINCT seq) FROM x_tv_delta"), 3);
    let damaged = |sql: &str, says: &str| {
        w.conn.execute_batch("BEGIN").unwrap();
        assert!(w.conn.execute(sql, []).unwrap() > 0, "{sql}");
        let fresh = SqliteIndex::open(&w.conn, "x", config(MergeMode::Grow)).unwrap();
        let e = fresh
            .search(
                &w.conn,
                &vector(1),
                &SearchParams::new(5, 100),
                &mut Scratch::new(),
            )
            .expect_err(sql)
            .to_string();
        assert!(e.contains(says), "{sql}: {e}");
        w.conn.execute_batch("ROLLBACK").unwrap();
    };
    damaged(
        "UPDATE x_tv_delta SET bytes = substr(bytes, 1, length(bytes) - 5) WHERE seq = 2",
        "checksum",
    );
    damaged(
        "UPDATE x_tv_delta SET bytes = CAST(substr(bytes, 1, 100) || x'00' || substr(bytes, 102) AS BLOB) WHERE seq = 1 AND substr(bytes, 101, 1) <> x'00'",
        "checksum",
    );
    damaged("DELETE FROM x_tv_delta WHERE seq = 1", "missing");
    damaged("DELETE FROM x_tv_delta WHERE seq = 2", "missing");
    damaged("DELETE FROM x_tv_delta WHERE seq = 3", "do not reach");
    w.check(&w.conn, &w.ix);
}

#[test]
fn an_index_changes_between_the_modes() {
    for hosted in [true, false] {
        // made and filled under INSERT: the tables and the fingerprint of the other modes
        let mut w = World::filled("modes", hosted, MergeMode::Insert, 500);
        let before = w.fingerprint();
        w.churn(3, 60, 1);
        assert_eq!(w.fingerprint(), before);
        assert_eq!(
            w.scalar(
                "SELECT count(*) FROM sqlite_master WHERE name IN ('x_tv_delta', 'x_tv_base')"
            ),
            0
        );
        w.ix = SqliteIndex::open(&w.conn, "x", config(MergeMode::Grow)).unwrap();
        w.churn(8, 60, 2);
        assert!(w.fingerprint().contains(";deltas="));
        w.ix = SqliteIndex::open(&w.conn, "x", config(MergeMode::Insert)).unwrap();
        w.check(&w.conn, &w.ix);
        w.churn(12, 60, 3);
        w.ix.merge_now(&w.conn).unwrap();
        w.check(&w.conn, &w.ix);
        w.ix = SqliteIndex::open(&w.conn, "x", config(MergeMode::Grow)).unwrap();
        w.churn(6, 60, 2);
    }
}

#[test]
fn a_growth_that_is_rolled_back_leaves_the_index_as_it_was() {
    for hosted in [true, false] {
        let mut w = World::filled("rollback", hosted, MergeMode::Grow, 400);
        for id in 400..460 {
            w.put(id, id as u64);
        }
        w.ix.maintain(&w.conn).unwrap();
        for id in 0..60 {
            w.put(id, 5000 + id as u64);
        }
        w.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(w.ix.seal(&w.conn).unwrap());
        w.check(&w.conn, &w.ix);
        w.conn.execute_batch("ROLLBACK").unwrap();
        w.check(&w.conn, &w.ix);
        w.ix.maintain(&w.conn).unwrap();
        w.check(&w.conn, &w.ix);
        // the segment that the search of the rolled back transaction cached is replaced by the first load, not read anew at every search
        w.put(9000, 9000);
        w.check(&w.conn, &w.ix);
        let reads = w.ix.image_reads();
        for id in 9001..9004 {
            w.put(id, id as u64);
            w.check(&w.conn, &w.ix);
        }
        assert_eq!(w.ix.image_reads(), reads);
    }
}

#[test]
fn searches_and_writes_go_on_beside_growths_and_folds() {
    let w = World::filled("beside", true, MergeMode::Grow, 500);
    let stop = std::sync::atomic::AtomicBool::new(false);
    let ix = &w.ix;
    let db = &w.db;
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| {
                let c = db.open();
                let mut scratch = Scratch::new();
                let mut q = 0;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    q = (q + 1) % 200;
                    // the first 200 rows are never written: each is found by its vector in every snapshot
                    let hits = ix
                        .search(
                            &c,
                            &vector(q),
                            &SearchParams::new(3, 300).compact_ef(300),
                            &mut scratch,
                        )
                        .unwrap();
                    if hits[0].id != q as i64 {
                        // a graph that grew can leave a row that no walk reaches, so the exact search (`k` above the rows) says
                        // whether the row is there with its vector
                        let all = ix
                            .search(
                                &c,
                                &vector(q),
                                &SearchParams::new(100_000, 100_000).compact_ef(100_000),
                                &mut scratch,
                            )
                            .unwrap();
                        assert_eq!(all[0].id, q as i64);
                        assert!(all[0].score > 0.99);
                    }
                }
            });
        }
        s.spawn(|| {
            let c = db.open();
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                ix.maintain(&c).unwrap();
            }
        });
        let c = db.open();
        for i in 0..6000i64 {
            let id = 200 + i % 900;
            c.execute(
                "INSERT INTO h (id, v) VALUES (?1, ?2) ON CONFLICT (id) DO UPDATE SET v = excluded.v",
                rusqlite::params![id, blob(&vector((10_000 + i) as u64))],
            )
            .unwrap();
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    w.ix.maintain(&w.conn).unwrap();
}

/// The names of SQLite's tables have no case, so a handle of another spelling reads the deltas.
#[test]
fn a_handle_that_spells_the_name_in_another_case_reads_the_deltas() {
    let mut w = World::filled("case", true, MergeMode::Grow, 300);
    for id in 300..340 {
        w.put(id, id as u64);
    }
    assert!(w.ix.seal(&w.conn).unwrap());
    let other = SqliteIndex::open(&w.conn, "X", config(MergeMode::Grow)).unwrap();
    w.check(&w.conn, &other);
}

/// The first growth makes the tables of the deltas; rolled back, it takes them with it, and the handle that made them goes on.
#[test]
fn a_first_growth_that_is_rolled_back_leaves_a_handle_that_searches() {
    for hosted in [true, false] {
        let mut w = World::filled("first", hosted, MergeMode::Grow, 300);
        for id in 300..340 {
            w.put(id, id as u64);
        }
        w.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(w.ix.seal(&w.conn).unwrap());
        w.check(&w.conn, &w.ix);
        w.conn.execute_batch("ROLLBACK").unwrap();
        w.check(&w.conn, &w.ix);
        assert!(w.ix.seal(&w.conn).unwrap());
        w.check(&w.conn, &w.ix);
    }
}

/// A version without deltas drops an index and leaves the two tables behind. They say nothing about the index that is made next under the
/// same name, and its first growth makes them anew.
#[test]
fn tables_left_behind_by_another_index_are_not_read() {
    let mut w = World::filled("left", true, MergeMode::Grow, 300);
    w.conn
        .execute_batch(
            "CREATE TABLE x_tv_base (seg INTEGER PRIMARY KEY, img INTEGER, uid INTEGER, seq INTEGER, bytes INTEGER);
             CREATE TABLE x_tv_delta (seg INTEGER, seq INTEGER, part INTEGER, uid INTEGER, bytes BLOB);
             INSERT INTO x_tv_base SELECT id, 999, 1, 7, 1 FROM x_tv_seg;",
        )
        .unwrap();
    let reader = w.db.open();
    let second = SqliteIndex::open(&reader, "x", config(MergeMode::Grow)).unwrap();
    w.check(&reader, &second);
    for id in 300..340 {
        w.put(id, id as u64);
    }
    assert!(w.ix.seal(&w.conn).unwrap());
    w.check(&reader, &second);
    assert_eq!(
        w.scalar("SELECT count(*) FROM x_tv_base WHERE img <> seg"),
        0
    );
}

/// an authorizer that reads the manifest fingerprint as NULL
#[cfg(feature = "sqlite-bundled")]
fn mask_fingerprint(c: &mut Connection) {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    c.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
        AuthAction::Read {
            table_name: "x_tv_manifest",
            column_name: "fingerprint",
        } => Authorization::Ignore,
        _ => Authorization::Allow,
    }))
    .unwrap();
}

/// A connection that cannot read the fingerprint cannot tell the deltas of this index from tables that a dropped one left behind, so it
/// says so where such tables exist, and reads them as nothing where none do.
#[cfg(feature = "sqlite-bundled")]
#[test]
fn a_masked_fingerprint_never_takes_left_tables_for_deltas() {
    let mut w = World::filled("masked-left", true, MergeMode::Grow, 500);
    for id in 500..560 {
        w.put(id, id as u64);
    }
    assert!(w.ix.seal(&w.conn).unwrap());
    // a version that does not know the two tables drops the index, and it is made anew under the same name
    let tables: Vec<String> = w
        .conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'x_tv_%' AND name NOT IN ('x_tv_base', 'x_tv_delta')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for t in tables {
        w.conn
            .execute_batch(&format!("DROP TABLE \"{t}\""))
            .unwrap();
    }
    let triggers: Vec<String> = w
        .conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'x_tv_%'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for t in triggers {
        w.conn
            .execute_batch(&format!("DROP TRIGGER \"{t}\""))
            .unwrap();
    }
    w.conn
        .execute_batch("DROP TABLE h; CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    w.live.clear();
    w.ix = SqliteIndex::create_over(
        &w.conn,
        "x",
        "h",
        "v",
        DIM,
        Metric::Cosine,
        config(MergeMode::Grow),
    )
    .unwrap();
    for id in 0..300 {
        w.put(id, 10_000 + id as u64);
    }
    assert!(w.ix.seal(&w.conn).unwrap());
    assert_eq!(
        w.scalar("SELECT count(*) FROM sqlite_master WHERE name = 'x_tv_base'"),
        1
    );
    w.check(&w.conn, &w.ix);
    let mut c = w.db.open();
    let ix = SqliteIndex::open(&c, "x", config(MergeMode::Grow)).unwrap();
    mask_fingerprint(&mut c);
    let e = ix
        .search(
            &c,
            &vector(10_007),
            &SearchParams::new(5, 400),
            &mut Scratch::new(),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("fingerprint` is hidden"), "{e}");
}

/// Where no graph has grown, a search needs no fingerprint, and a growth on a connection that cannot read it says what it needs.
#[cfg(feature = "sqlite-bundled")]
#[test]
fn a_masked_fingerprint_searches_and_refuses_the_first_growth_by_name() {
    let mut w = World::filled("masked-first", true, MergeMode::Grow, 400);
    for id in 400..420 {
        w.put(id, id as u64);
    }
    let mut c = w.db.open();
    let ix = SqliteIndex::open(&c, "x", config(MergeMode::Grow)).unwrap();
    mask_fingerprint(&mut c);
    let hits = ix
        .search(
            &c,
            &vector(7),
            &SearchParams::new(5, 400),
            &mut Scratch::new(),
        )
        .unwrap();
    assert_eq!(hits[0].id, 7);
    let e = ix.seal(&c).unwrap_err().to_string();
    assert!(e.contains("fingerprint` is hidden"), "{e}");
    w.check(&w.conn, &w.ix);
    // once the graph has grown, the deltas are never passed over in silence
    assert!(w.ix.seal(&w.conn).unwrap());
    assert_eq!(w.scalar("SELECT count(*) > 0 FROM x_tv_delta"), 1);
    let mut cold = w.db.open();
    let ix = SqliteIndex::open(&cold, "x", config(MergeMode::Grow)).unwrap();
    mask_fingerprint(&mut cold);
    let e = ix
        .search(
            &cold,
            &vector(7),
            &SearchParams::new(5, 400),
            &mut Scratch::new(),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("fingerprint` is hidden"), "{e}");
}

#[test]
fn a_tail_larger_than_the_segment_is_built_and_not_grown() {
    let mut w = World::filled("backlog", true, MergeMode::Grow, 100);
    for id in 100..500 {
        w.put(id, id as u64);
    }
    assert!(w.ix.seal(&w.conn).unwrap());
    assert_eq!(w.ix.segment_count(&w.conn).unwrap(), 2);
    assert_eq!(
        w.scalar("SELECT count(*) FROM sqlite_master WHERE name = 'x_tv_delta'"),
        0
    );
    w.check(&w.conn, &w.ix);
}

/// A growth of another connection between the staging of a compaction and its publish: the image is published, and the delta of that
/// growth applies on it.
#[test]
fn a_compaction_is_published_though_the_graph_grew_while_it_was_staged() {
    for hosted in [true, false] {
        let mut w = World::filled("late", hosted, MergeMode::Grow, 500);
        let mut next = 500;
        while !w.ix.seal(&w.conn).unwrap()
            || w.scalar("SELECT sum(length(bytes)) FROM x_tv_delta") * 2
                < w.scalar("SELECT sum(bytes) FROM x_tv_base")
        {
            for _ in 0..40 {
                w.put(next, next as u64);
                next += 1;
            }
        }
        for id in next..next + 40 {
            w.put(id, id as u64);
        }
        let other = w.db.open();
        let writer = SqliteIndex::open(&other, "x", config(MergeMode::Grow)).unwrap();
        assert!(
            w.ix.compact_deltas_observed(&w.conn, &|| assert!(writer.seal(&other).unwrap()))
                .unwrap()
        );
        assert_eq!(
            w.scalar("SELECT count(*) FROM x_tv_base WHERE img <> seg"),
            1
        );
        assert_eq!(w.scalar("SELECT count(DISTINCT seq) FROM x_tv_delta"), 1);
        w.check(&w.conn, &w.ix);
        let reader = w.db.open();
        let second = SqliteIndex::open(&reader, "x", config(MergeMode::Grow)).unwrap();
        w.check(&reader, &second);
    }
}

/// A process that is killed inside a growth or a compaction (the harness of `tests/sqlite_crash.rs`): the reopened database answers as it
/// did before the call, or, after the commit, as the call that ran to its end, and the same call then runs.
#[cfg(all(feature = "kill-points", unix))]
mod steps {
    use super::*;
    use rusqlite::limits::Limit;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};

    /// values of at most 2048 bytes, so that an image and a delta are several parts
    fn small(db: &Db) -> Connection {
        let c = db.open();
        c.set_limit(Limit::SQLITE_LIMIT_LENGTH, 2048).unwrap();
        c
    }

    /// a segment of 300 rows and 40 changes in the tail; with `deltas`, growths first until the deltas have passed their share of the image
    fn setup(name: &str, hosted: bool, deltas: bool) -> World {
        let mut w = World::new(name, hosted, MergeMode::Grow);
        w.conn = small(&w.db);
        for id in 0..300 {
            w.put(id, id as u64);
        }
        assert!(w.ix.seal(&w.conn).unwrap());
        let mut next = 300;
        let mut more = |w: &mut World| {
            for _ in 0..38 {
                w.put(next, next as u64);
                next += 1;
            }
            w.put(next % 290, 90_000 + next as u64);
            w.remove(next % 280 + 1);
        };
        if deltas {
            for _ in 0..5 {
                more(&mut w);
                assert!(w.ix.seal(&w.conn).unwrap());
            }
        }
        more(&mut w);
        w
    }

    #[test]
    #[ignore = "run by the test that starts a child process"]
    fn child() {
        let path = PathBuf::from(std::env::var("TIERVEC_CHILD_DB").unwrap());
        let op = std::env::var("TIERVEC_CHILD_OP").unwrap();
        let db = std::mem::ManuallyDrop::new(Db(path));
        let mut c = small(&db);
        let ix = SqliteIndex::open(&c, "x", config(MergeMode::Grow)).unwrap();
        match op.as_str() {
            "grow" => assert!(ix.seal(&c).unwrap()),
            "grow_in_transaction" => {
                let tx = c.transaction().unwrap();
                assert!(ix.seal(&tx).unwrap());
                tx.commit().unwrap();
            }
            "compact" => assert!(ix.compact_deltas(&c).unwrap()),
            other => panic!("{other}"),
        }
    }

    fn kill_at(db: &Db, op: &str, point: &str) -> bool {
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "steps::child", "--ignored", "--nocapture"])
            .env("TIERVEC_CHILD_DB", &db.0)
            .env("TIERVEC_CHILD_OP", op)
            .env("TIERVEC_KILL_AT", point)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .status()
            .unwrap();
        match status.signal() {
            Some(libc::SIGKILL) => true,
            Some(s) => panic!("{op} at {point}: killed by signal {s}"),
            None => {
                assert!(
                    status.success(),
                    "{op} at {point}: the child failed: {status}"
                );
                false
            }
        }
    }

    /// what a new handle reads: the number of rows, the tail, and the answers with their scores
    fn state(db: &Db) -> String {
        let c = small(db);
        let ok: String = c
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ok, "ok");
        let ix = SqliteIndex::open(&c, "x", config(MergeMode::Grow)).unwrap();
        let mut scratch = Scratch::new();
        let answers: Vec<String> = (0..100u64)
            .map(|q| {
                let hits = ix
                    .search(
                        &c,
                        &vector(q * 5),
                        &SearchParams::new(5, 400).compact_ef(400),
                        &mut scratch,
                    )
                    .unwrap();
                format!(
                    "{:?}",
                    hits.iter()
                        .map(|h| (h.id, h.score.to_bits()))
                        .collect::<Vec<_>>()
                )
            })
            .collect();
        format!(
            "len {} tail {} {}",
            ix.len(&c).unwrap(),
            ix.tail_rows(&c).unwrap(),
            answers.join(";")
        )
    }

    fn check_after(w: &World) {
        let c = small(&w.db);
        let ix = SqliteIndex::open(&c, "x", config(MergeMode::Grow)).unwrap();
        w.check(&c, &ix);
    }

    #[test]
    fn a_kill_at_each_step_of_a_growth_leaves_the_state_before_the_call() {
        for hosted in [true, false] {
            for op in ["grow", "grow_in_transaction"] {
                // the first growth of an index also makes the tables of the deltas; a later one finds them
                for deltas in [false, true] {
                    let w = setup(&format!("kill-{op}-{deltas}"), hosted, deltas);
                    let before = state(&w.db);
                    let mut points = vec!["seal.bumped", "seal.end"];
                    if hosted {
                        points.push("seal.marks_settled");
                    }
                    points.extend([
                        "grow.delta_part.0",
                        "grow.delta_part.1",
                        "grow.delta_part.2",
                    ]);
                    for point in points {
                        assert!(
                            kill_at(&w.db, op, point),
                            "{op} (hosted {hosted}) never reached {point}"
                        );
                        assert_eq!(state(&w.db), before, "{op} (hosted {hosted}) at {point}");
                    }
                    assert!(!kill_at(&w.db, op, "none"));
                    assert_ne!(state(&w.db), before);
                    check_after(&w);
                }
            }
        }
    }

    #[test]
    fn a_kill_at_each_step_of_a_compaction_changes_no_answer() {
        for hosted in [true, false] {
            let w = setup("kill-compact", hosted, true);
            // the tail stays a tail: a compaction folds what the segment holds
            let before = state(&w.db);
            let images = |w: &World| {
                w.scalar("SELECT count(*) FROM x_tv_img WHERE seg NOT IN (SELECT img FROM x_tv_base) AND seg NOT IN (SELECT id FROM x_tv_seg)")
            };
            for point in [
                "rebase.reserved",
                "rebase.image_part.0",
                "rebase.image_part.3",
                "rebase.staged",
                "rebase.repointed",
                "rebase.published",
            ] {
                assert!(
                    kill_at(&w.db, "compact", point),
                    "(hosted {hosted}) never reached {point}"
                );
                assert_eq!(state(&w.db), before, "(hosted {hosted}) at {point}");
                if point == "rebase.published" {
                    break;
                }
                assert_eq!(
                    w.scalar("SELECT count(*) FROM x_tv_base WHERE img <> seg"),
                    0
                );
            }
            assert_eq!(
                w.scalar("SELECT count(*) FROM x_tv_base WHERE img <> seg"),
                1
            );
            // what the kills left behind goes with the next staging
            assert!(w.ix.seal(&w.conn).unwrap());
            w.ix.maintain(&w.conn).unwrap();
            let mut w = w;
            w.churn(8, 60, 2);
            assert_eq!(images(&w), 0, "staged rows that no one names");
            check_after(&w);
        }
    }
}

/// each chunk of codes of the database: its id and its length
fn chunks(w: &World) -> BTreeMap<i64, i64> {
    w.conn
        .prepare("SELECT id, sum(length(bytes)) FROM x_tv_chunk GROUP BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn the_codes_of_a_growing_index_lie_in_small_chunks() {
    let w = World::filled("chunks-grow", true, MergeMode::Grow, 3000);
    let of = chunks(&w);
    assert_eq!(of.len(), 3000_usize.div_ceil(256));
    assert!(of.values().all(|&b| b <= 256 * DIM as i64), "{of:?}");
    let w = World::filled("chunks-insert", true, MergeMode::Insert, 3000);
    assert_eq!(
        chunks(&w).values().collect::<Vec<_>>(),
        [&(3000 * DIM as i64)]
    );
}

#[test]
fn a_compaction_writes_only_the_chunks_that_growths_changed() {
    let mut w = World::filled("chunks-touched", true, MergeMode::Grow, 3000);
    let before = chunks(&w);
    // the rows that come back take the rows of the first chunk that these leave
    let mut next = 100_000;
    let mut compacted = false;
    for round in 0..96 {
        for id in round * 8..round * 8 + 8 {
            w.remove(id);
        }
        for _ in 0..8 {
            w.put(next, next as u64 * 31);
            next += 1;
        }
        w.ix.seal(&w.conn).unwrap();
        if w.ix.compact_deltas(&w.conn).unwrap() {
            compacted = true;
            break;
        }
    }
    w.check(&w.conn, &w.ix);
    if compacted {
        let after = chunks(&w);
        let new: i64 = after
            .iter()
            .filter(|(id, _)| !before.contains_key(id))
            .map(|(_, &b)| b)
            .sum();
        let kept = after.keys().filter(|id| before.contains_key(id)).count();
        assert!(
            kept >= before.len() - 4,
            "{kept} of {} chunks kept",
            before.len()
        );
        assert!(new <= 4 * 256 * DIM as i64, "{new} bytes of new chunks");
    }
    assert!(compacted, "no compaction was due");
    let db = w.db.open();
    let ix = SqliteIndex::open(&db, "x", config(MergeMode::Grow)).unwrap();
    w.check(&db, &ix);
}

/// One flat graph grows under writes and deletes, a second connection and a reopened handle read it, and a handle whose settings would make
/// links by another rule is refused and changes nothing.
#[test]
fn a_flat_graph_grows_is_read_anew_and_keeps_its_link_rule() {
    for hosted in [true, false] {
        let mut w = World::with("flat", hosted, flat(12));
        for id in 0..600 {
            w.put(id, id as u64);
        }
        assert!(w.ix.seal(&w.conn).unwrap());
        let made = w.fingerprint();
        assert!(
            made.contains(";graph.flat=true;graph.prunedDegree=12;"),
            "{made}"
        );
        let reader = w.db.open();
        let second = SqliteIndex::open(&reader, "x", flat(12)).unwrap();
        w.check(&reader, &second);
        w.churn(12, 60, 3);
        assert!(w.fingerprint().contains(";deltas="));
        w.check(&reader, &second);
        let third = SqliteIndex::open(&reader, "x", flat(12)).unwrap();
        w.check(&reader, &third);
        for other in [flat(10), flat(0), config(MergeMode::Grow)] {
            let Err(e) = SqliteIndex::open(&reader, "x", other) else {
                panic!("a graph of another link rule opened");
            };
            let e = e.to_string();
            assert!(
                e.contains("was made with") && e.contains("graph.prunedDegree=12"),
                "{e}"
            );
        }
        w.churn(3, 60, 1);
        w.check(&reader, &third);
    }
}

/// `repairDeletes`: new ids take the rows of deleted ones. The deltas say so, a handle that is open and one that opens anew read it, the
/// graph stays near the size of the live rows, and the marks of the ids that lost their rows go.
#[test]
fn new_ids_take_the_rows_of_deleted_ones() {
    for hosted in [true, false] {
        let mut cfg = flat(12);
        cfg.repair_deletes = true;
        let mut w = World::with("repair", hosted, cfg.clone());
        for id in 0..600 {
            w.put(id, id as u64);
        }
        assert!(w.ix.seal(&w.conn).unwrap());
        let reader = w.db.open();
        let second = SqliteIndex::open(&reader, "x", cfg.clone()).unwrap();
        w.check(&reader, &second);
        for round in 0..40 {
            for _ in 0..50 {
                let old = *w.live.keys().next().unwrap();
                w.remove(old);
            }
            for _ in 0..50 {
                w.x += 1;
                let id = 600 + w.x as i64;
                w.put(id, w.x);
            }
            w.ix.maintain(&w.conn).unwrap();
            if round % 5 == 0 {
                w.check(&w.conn, &w.ix);
                w.check(&reader, &second);
            }
        }
        let third = SqliteIndex::open(&reader, "x", cfg).unwrap();
        w.check(&reader, &third);
        let rows = w.scalar("SELECT sum(n) FROM x_tv_seg");
        assert!(rows < 850, "{rows} rows for 600 live ones");
        // hosted: a delete leaves a mark of every segment, which only a merge takes away
        if !hosted {
            let marks = w.scalar("SELECT count(*) FROM x_tv_del");
            assert!(marks < 250, "{marks} marks");
        }
    }
}
