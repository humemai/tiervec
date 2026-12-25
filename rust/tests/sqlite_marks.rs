//! The marks that hide rows must not cost a search the history of the index (issue #742): the first search after a change reads what
//! changed since the last publish, not every row that was ever changed or deleted. Run with `--features sqlite-bundled`.
//!
//! The cost is counted, not timed: `SqliteIndex::marks_read` is the number of rows of `<name>_tv_del` that the snapshots of a handle have read.
#![cfg(feature = "sqlite")]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{Connection, params};
use tiervec::{Config, Hit, Metric, Scratch, SearchParams, SqliteIndex};

const DIM: usize = 8;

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

fn config(tail_limit: u32) -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.graph.m = 8;
    cfg.graph.ef_construction = 40;
    cfg.build_threads = 1;
    cfg.tail_limit = tail_limit;
    cfg
}

struct Db(PathBuf);

impl Db {
    fn new(name: &str) -> Db {
        let db =
            Db(std::env::temp_dir().join(format!("tiervec-742-{}-{name}.db", std::process::id())));
        db.remove_files();
        db
    }

    fn remove_files(&self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut p = self.0.clone().into_os_string();
            p.push(suffix);
            let _ = std::fs::remove_file(p);
        }
    }

    fn open(&self) -> Connection {
        let c = Connection::open(&self.0).unwrap();
        c.pragma_update(None, "journal_mode", "WAL").unwrap();
        c.busy_timeout(std::time::Duration::from_secs(30)).unwrap();
        c
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        self.remove_files();
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn put(c: &Connection, id: i64, seed: u64) {
    c.execute(
        "INSERT OR REPLACE INTO h (id, v) VALUES (?1, ?2)",
        params![id, blob(&vector(seed))],
    )
    .unwrap();
}

fn search(ix: &SqliteIndex, c: &Connection, q: &[f32], k: usize) -> Vec<Hit> {
    ix.search(c, q, &SearchParams::new(k, 80), &mut Scratch::new())
        .unwrap()
}

fn ids_scores(hits: &[Hit]) -> Vec<(i64, u32)> {
    hits.iter().map(|h| (h.id, h.score.to_bits())).collect()
}

/// the answer of a handle that has read nothing yet: the same connection, the same moment
fn cold(c: &Connection, cfg: &Config, q: &[f32]) -> Vec<(i64, u32)> {
    let ix = SqliteIndex::open(c, "ix", cfg.clone()).unwrap();
    ids_scores(&search(&ix, c, q, 10))
}

fn live(c: &Connection) -> BTreeSet<i64> {
    let mut st = c.prepare("SELECT id FROM h").unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

/// every hit is a live host row, and the kept handle answers as a cold one
fn exact(ix: &SqliteIndex, c: &Connection, cfg: &Config, seed: u64, why: &str) {
    let alive = live(c);
    for s in [seed, seed + 1, seed + 2] {
        let q = vector(s);
        let hits = search(ix, c, &q, 10);
        for h in &hits {
            assert!(
                alive.contains(&h.id),
                "{why}: hit {} is not a live row",
                h.id
            );
        }
        let mut seen = BTreeSet::new();
        assert!(
            hits.iter().all(|h| seen.insert(h.id)),
            "{why}: a duplicate hit"
        );
        assert_eq!(ids_scores(&hits), cold(c, cfg, &q), "{why}: query {s}");
    }
}

/// `rows` host rows, all sealed into one segment
fn loaded(c: &Connection, cfg: &Config, rows: i64) -> SqliteIndex {
    c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    c.execute_batch("BEGIN").unwrap();
    for i in 0..rows {
        put(c, i, i as u64);
    }
    c.execute_batch("COMMIT").unwrap();
    let ix = SqliteIndex::create_over(c, "ix", "h", "v", DIM, Metric::L2, cfg.clone()).unwrap();
    assert!(ix.seal(c).unwrap());
    ix
}

fn marks(c: &Connection, seg_clause: &str) -> i64 {
    c.query_row(
        &format!("SELECT count(*) FROM ix_tv_del WHERE {seg_clause}"),
        [],
        |r| r.get(0),
    )
    .unwrap()
}

/// `changes` random writes: an update of a live row, a delete of one, or an insert of a key that was deleted (its seed is new). `deletes_only`:
/// deletes only. The maintenance runs after every `every` writes.
fn churn(
    c: &Connection,
    ix: &SqliteIndex,
    rng: &mut Rng,
    seed: &mut u64,
    changes: usize,
    every: usize,
    deletes_only: bool,
) {
    let mut alive: Vec<i64> = live(c).into_iter().collect();
    let mut dead: Vec<i64> = Vec::new();
    for n in 0..changes {
        *seed += 1;
        let op = if deletes_only { 1 } else { rng.below(3) };
        if (op == 0 || alive.is_empty()) && !dead.is_empty() {
            let id = dead.swap_remove(rng.below(dead.len() as u64) as usize);
            put(c, id, *seed);
            alive.push(id);
        } else if op == 1 && alive.len() > 50 {
            let id = alive.swap_remove(rng.below(alive.len() as u64) as usize);
            c.execute("DELETE FROM h WHERE id = ?1", [id]).unwrap();
            dead.push(id);
        } else {
            let id = alive[rng.below(alive.len() as u64) as usize];
            put(c, id, *seed);
        }
        if (n + 1) % every == 0 {
            let t = std::time::Instant::now();
            let m = ix.maintain(c).unwrap();
            if std::env::var("TV742_LOG").is_ok() {
                eprintln!("maintain {n}: {m:?} in {:?}", t.elapsed());
            }
        }
    }
}

/// the rows that the first search after one more change reads
fn first_search_reads(c: &Connection, ix: &SqliteIndex, seed: u64) -> u64 {
    // a search after the last publish has read the marks of the segments; the one that is measured follows one more change, of a row that
    // is live, and no publish
    search(ix, c, &vector(2), 10);
    let id: i64 = c
        .query_row("SELECT id FROM h ORDER BY id LIMIT 1", [], |r| r.get(0))
        .unwrap();
    put(c, id, seed);
    let before = ix.marks_read();
    search(ix, c, &vector(1), 10);
    ix.marks_read() - before
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_search_after_a_change_does_not_read_the_history() {
    let db = Db::new("history");
    let c = db.open();
    let cfg = config(100);
    let ix = loaded(&c, &cfg, 8_000);
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let mut seed = 10_000;
    churn(&c, &ix, &mut rng, &mut seed, 1_000, 50, false);
    let after_2k = first_search_reads(&c, &ix, 77_000);
    let marks_2k = marks(&c, "seg = 0");
    churn(&c, &ix, &mut rng, &mut seed, 9_000, 50, false);
    let after_20k = first_search_reads(&c, &ix, 77_001);
    let marks_20k = marks(&c, "seg = 0");
    println!(
        "marks read by the first search after a change: {after_2k} after 1,000 changes, {after_20k} after 10,000; marks with seg = 0: {marks_2k} and {marks_20k}"
    );
    // the same order of magnitude, whatever the history: the allowance is what changed since the last publish
    assert!(
        after_20k <= 2 * after_2k + 3 * 100,
        "{after_20k} marks read after 20,000 changes, {after_2k} after 2,000"
    );
    assert!(
        after_20k <= 3 * 100,
        "{after_20k} marks read by the first search after a change"
    );
    assert!(
        marks_20k <= 3 * 100,
        "{marks_20k} marks with seg = 0 after 20,000 changes"
    );
    exact(&ix, &c, &cfg, 5000, "after 20,000 changes");
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_workload_of_deletes_only_stays_bounded() {
    let db = Db::new("deletes");
    let c = db.open();
    let cfg = config(100);
    let ix = loaded(&c, &cfg, 4_000);
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut seed = 20_000;
    let mut settled = 0;
    // 2,000 deletes fill no tail: no seal is due, and the marks must still not pile up
    let mut alive: Vec<i64> = (0..4_000).collect();
    for n in 0..2_000 {
        let id = alive.swap_remove(rng.below(alive.len() as u64) as usize);
        c.execute("DELETE FROM h WHERE id = ?1", [id]).unwrap();
        if (n + 1) % 50 == 0 {
            settled += ix.maintain(&c).unwrap().settled;
            assert!(
                marks(&c, "seg = 0") <= 2 * 100,
                "{} marks with seg = 0",
                marks(&c, "seg = 0")
            );
        }
    }
    assert!(settled > 0, "no settle ran");
    let reads = first_search_reads(&c, &ix, seed);
    seed += 1;
    assert!(
        reads <= 3 * 100,
        "{reads} marks read by the first search after a change"
    );
    exact(&ix, &c, &cfg, seed, "after 2,000 deletes");
}

/// the hits of the query of row `id` (written as `vector(id)`) must not name any of `ids`
fn gone(ix: &SqliteIndex, c: &Connection, ids: &[i64], why: &str) {
    for &id in ids {
        let hits = search(ix, c, &vector(id as u64), 10);
        assert!(
            !hits.iter().any(|h| h.id == id),
            "{why}: deleted row {id} is a hit"
        );
    }
}

/// 300 rows sealed, ten of them deleted, one updated (so that a seal has a tail)
fn with_deletes(c: &Connection, cfg: &Config) -> (SqliteIndex, Vec<i64>) {
    let ix = loaded(c, cfg, 300);
    let deleted: Vec<i64> = (10..20).collect();
    for id in &deleted {
        c.execute("DELETE FROM h WHERE id = ?1", [id]).unwrap();
    }
    put(c, 30, 9_030);
    (ix, deleted)
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_rolled_back_seal_brings_no_deleted_row_back() {
    let db = Db::new("rollback");
    let c = db.open();
    let cfg = config(1000);
    let (ix, deleted) = with_deletes(&c, &cfg);
    exact(&ix, &c, &cfg, 100, "before");
    gone(&ix, &c, &deleted, "before");
    let seg0 = marks(&c, "seg = 0");
    c.execute_batch("BEGIN").unwrap();
    assert!(ix.seal(&c).unwrap());
    assert!(marks(&c, "seg = 0") < seg0, "the seal settled nothing");
    exact(&ix, &c, &cfg, 200, "inside the seal");
    gone(&ix, &c, &deleted, "inside the seal");
    c.execute_batch("ROLLBACK").unwrap();
    assert_eq!(marks(&c, "seg = 0"), seg0);
    exact(&ix, &c, &cfg, 300, "after the rollback");
    gone(&ix, &c, &deleted, "after the rollback");
    // a rollback to a savepoint, with a settle inside it
    c.execute_batch("BEGIN; SAVEPOINT s").unwrap();
    assert!(ix.settle(&c).unwrap());
    exact(&ix, &c, &cfg, 400, "inside the savepoint");
    gone(&ix, &c, &deleted, "inside the savepoint");
    c.execute_batch("ROLLBACK TO s; RELEASE s").unwrap();
    exact(&ix, &c, &cfg, 500, "after the rollback to the savepoint");
    gone(&ix, &c, &deleted, "after the rollback to the savepoint");
    c.execute_batch("COMMIT").unwrap();
    assert_eq!(marks(&c, "seg = 0"), seg0);
    // and the same publish, committed
    assert!(ix.seal(&c).unwrap());
    exact(&ix, &c, &cfg, 600, "committed");
    gone(&ix, &c, &deleted, "committed");
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn two_connections_see_each_others_settles_seals_and_merges() {
    let db = Db::new("two");
    let a = db.open();
    let cfg = config(1000);
    let (ixa, deleted) = with_deletes(&a, &cfg);
    let b = db.open();
    let ixb = SqliteIndex::open(&b, "ix", cfg.clone()).unwrap();
    exact(&ixa, &a, &cfg, 100, "a before");
    gone(&ixa, &a, &deleted, "a before");
    // b settles, and a (which kept what it read) answers from what b committed
    assert!(ixb.settle(&b).unwrap());
    exact(&ixa, &a, &cfg, 200, "a after the settle of b");
    gone(&ixa, &a, &deleted, "a after the settle of b");
    // b deletes more rows and seals; a answers
    let more: Vec<i64> = (40..50).collect();
    for id in &more {
        b.execute("DELETE FROM h WHERE id = ?1", [id]).unwrap();
    }
    put(&b, 60, 9_060);
    assert!(ixb.seal(&b).unwrap());
    exact(&ixa, &a, &cfg, 300, "a after the seal of b");
    gone(&ixa, &a, &deleted, "a after the seal of b");
    gone(&ixa, &a, &more, "a after the seal of b");
    assert!(ixb.merge_now(&b).unwrap());
    exact(&ixa, &a, &cfg, 400, "a after the merge of b");
    gone(&ixa, &a, &deleted, "a after the merge of b");
    gone(&ixa, &a, &more, "a after the merge of b");
    // a deleted row inserted again by a, after the others settled
    put(&a, 12, 9_012);
    let top = search(&ixa, &a, &vector(9_012), 3);
    assert_eq!(top[0].id, 12);
    let other = search(&ixb, &b, &vector(9_012), 3);
    assert_eq!(other[0].id, 12);
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_deleted_key_inserted_again_is_the_new_row_before_and_after_a_seal() {
    let db = Db::new("again");
    let c = db.open();
    let cfg = config(1000);
    let ix = loaded(&c, &cfg, 300);
    // before a seal: deleted, inserted again with another vector, then sealed
    c.execute("DELETE FROM h WHERE id = 5", []).unwrap();
    put(&c, 5, 9_005);
    assert!(ix.seal(&c).unwrap());
    let top = search(&ix, &c, &vector(9_005), 5);
    assert_eq!(top[0].id, 5);
    assert_ne!(
        search(&ix, &c, &vector(5), 1)[0].id,
        5,
        "the old vector of row 5 answers"
    );
    exact(&ix, &c, &cfg, 10, "inserted again before the seal");
    // after a seal: deleted, a seal settles the mark, then inserted again
    c.execute("DELETE FROM h WHERE id = 6", []).unwrap();
    put(&c, 40, 9_040);
    assert!(ix.seal(&c).unwrap());
    assert_eq!(
        marks(&c, "seg = 0 AND id = 6"),
        0,
        "the mark of row 6 was not settled"
    );
    gone(&ix, &c, &[6], "settled");
    put(&c, 6, 9_006);
    assert_eq!(search(&ix, &c, &vector(9_006), 5)[0].id, 6);
    assert_ne!(
        search(&ix, &c, &vector(6), 1)[0].id,
        6,
        "the old vector of row 6 answers"
    );
    exact(&ix, &c, &cfg, 20, "inserted again after the seal");
    // sealed again and merged: still the new rows
    assert!(ix.seal(&c).unwrap());
    assert!(ix.merge_now(&c).unwrap());
    assert_eq!(search(&ix, &c, &vector(9_006), 5)[0].id, 6);
    assert_eq!(search(&ix, &c, &vector(9_005), 5)[0].id, 5);
    assert_ne!(search(&ix, &c, &vector(6), 1)[0].id, 6);
    exact(&ix, &c, &cfg, 30, "after the merge");
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_seal_publishes_while_a_merge_is_built_and_the_results_stay_exact() {
    let db = Db::new("during");
    let c = db.open();
    let cfg = config(1000);
    let ix = loaded(&c, &cfg, 400);
    for i in 400..500 {
        put(&c, i, i as u64);
    }
    assert!(ix.seal(&c).unwrap());
    assert_eq!(ix.segment_count(&c).unwrap(), 2);
    // the merge is planned from this state
    let plan = ix.prepare_merge(&c, true).unwrap().expect("a merge is due");
    // then rows of both inputs change, and a seal publishes before the merge does
    put(&c, 3, 9_003);
    put(&c, 450, 9_450);
    c.execute("DELETE FROM h WHERE id IN (8, 460)", []).unwrap();
    for i in 600..620 {
        put(&c, i, i as u64);
    }
    assert!(
        ix.seal(&c).unwrap(),
        "the seal did not publish during the merge"
    );
    assert_eq!(ix.segment_count(&c).unwrap(), 3);
    // more changes after the seal and before the merge
    put(&c, 7, 9_007);
    c.execute("DELETE FROM h WHERE id = 470", []).unwrap();
    assert!(
        ix.publish_merge(&c, &plan).unwrap(),
        "the merge was refused"
    );
    gone(&ix, &c, &[8, 460, 470], "after the merge");
    for (id, seed) in [(3, 9_003), (450, 9_450), (7, 9_007)] {
        assert_eq!(search(&ix, &c, &vector(seed), 3)[0].id, id);
        assert_ne!(
            search(&ix, &c, &vector(id as u64), 1)[0].id,
            id,
            "old vector of {id}"
        );
    }
    exact(&ix, &c, &cfg, 50, "after the merge");
    // the segments that arrived during the merge are merged afterwards
    while ix.merge_now(&c).unwrap() {}
    exact(&ix, &c, &cfg, 60, "after the merges");
    gone(&ix, &c, &[8, 460, 470], "after the merges");
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_database_without_the_token_row_still_answers() {
    let db = Db::new("token");
    let c = db.open();
    let cfg = config(1000);
    let (ix, deleted) = with_deletes(&c, &cfg);
    assert!(ix.seal(&c).unwrap());
    // a database that an older release made has no token row
    c.execute("DELETE FROM ix_tv_del WHERE seg = -2", [])
        .unwrap();
    let reopened = SqliteIndex::open(&c, "ix", cfg.clone()).unwrap();
    exact(&reopened, &c, &cfg, 100, "no token");
    gone(&reopened, &c, &deleted, "no token");
    c.execute("DELETE FROM h WHERE id = 100", []).unwrap();
    put(&c, 101, 9_101);
    assert!(reopened.seal(&c).unwrap());
    exact(&reopened, &c, &cfg, 200, "token made again");
}

/// A connection whose authorizer masks the key of the host table reads every row as gone: a settle or a publish that went on would drop the
/// mark of an updated row, and its new vector would be in no segment and not in the tail.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_masked_host_key_refuses_the_settle_and_the_publish() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let db = Db::new("masked");
    let mut c = db.open();
    let cfg = config(1000);
    let (ix, deleted) = with_deletes(&c, &cfg);
    let seg0 = marks(&c, "seg = 0");
    let mut plan = ix.prepare_seal(&c).unwrap().expect("a tail to seal");
    ix.stage_seal(&c, &mut plan).unwrap();
    c.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
        AuthAction::Read {
            table_name: "h",
            column_name: "id",
        } => Authorization::Ignore,
        _ => Authorization::Allow,
    }))
    .unwrap();
    let settled = ix.settle(&c);
    let published = ix.publish(&c, &plan);
    c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    assert!(settled.is_err(), "a settle ran over a masked key");
    assert!(published.is_err(), "a seal was published over a masked key");
    assert_eq!(marks(&c, "seg = 0"), seg0, "a mark was dropped");
    assert_eq!(search(&ix, &c, &vector(9_030), 1)[0].id, 30);
    exact(&ix, &c, &cfg, 100, "after the refusals");
    // with the key readable again, the deleted rows settle and the updated row stays
    assert!(ix.settle(&c).unwrap());
    assert!(marks(&c, "seg = 0") < seg0, "the settle settled nothing");
    assert_eq!(search(&ix, &c, &vector(9_030), 1)[0].id, 30);
    gone(&ix, &c, &deleted, "settled");
    exact(&ix, &c, &cfg, 200, "settled");
}

/// The seal and the merge of a host run on two threads: the staging of a seal deletes what earlier stagings left, but not the image of the
/// merge that is staged and waits for its publish. What a dropped plan left is deleted.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_staged_merge_survives_the_staging_of_a_seal() {
    let db = Db::new("staged");
    let c = db.open();
    let cfg = config(1000);
    let ix = loaded(&c, &cfg, 400);
    for i in 400..500 {
        put(&c, i, i as u64);
    }
    assert!(ix.seal(&c).unwrap());
    let images = |c: &Connection| -> i64 {
        c.query_row("SELECT count(DISTINCT seg) FROM ix_tv_img", [], |r| {
            r.get(0)
        })
        .unwrap()
    };
    let mut merge = ix.prepare_merge(&c, true).unwrap().expect("a merge is due");
    assert!(ix.stage_merge(&c, &mut merge).unwrap());
    for i in 600..620 {
        put(&c, i, i as u64);
    }
    let mut seal = ix.prepare_seal(&c).unwrap().expect("a tail to seal");
    assert!(ix.stage_seal(&c, &mut seal).unwrap());
    assert!(ix.publish(&c, &seal).unwrap(), "the seal was refused");
    assert!(
        ix.publish_merge(&c, &merge).unwrap(),
        "the staging of the seal took the image of the merge"
    );
    drop((seal, merge));
    exact(&ix, &c, &cfg, 70, "both published");
    assert_eq!(images(&c), ix.segment_count(&c).unwrap() as i64);
    // a plan that is staged and dropped: the next staging deletes its image
    put(&c, 700, 700);
    let mut dropped = ix.prepare_seal(&c).unwrap().expect("a tail to seal");
    assert!(ix.stage_seal(&c, &mut dropped).unwrap());
    assert_eq!(images(&c), ix.segment_count(&c).unwrap() as i64 + 1);
    drop(dropped);
    let mut plan = ix.prepare_seal(&c).unwrap().expect("a tail to seal");
    assert!(ix.stage_seal(&c, &mut plan).unwrap());
    assert!(ix.publish(&c, &plan).unwrap());
    assert_eq!(images(&c), ix.segment_count(&c).unwrap() as i64);
    exact(&ix, &c, &cfg, 80, "after the dropped plan");
}

/// A connection that may read only `seg` and `id` of the marks still searches, and sees what is hidden.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_search_needs_no_right_to_read_the_token() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let db = Db::new("rights");
    let mut c = db.open();
    let cfg = config(1000);
    let (ix, deleted) = with_deletes(&c, &cfg);
    for denied in [Authorization::Deny, Authorization::Ignore] {
        // a write, so that the search reads its snapshot again
        put(&c, 31, 9_031);
        c.authorizer(Some(move |ctx: AuthContext<'_>| match ctx.action {
            AuthAction::Read {
                table_name: "ix_tv_del",
                column_name: "ver",
            } => denied,
            _ => Authorization::Allow,
        }))
        .unwrap();
        gone(&ix, &c, &deleted, "the token is not readable");
        let top = search(&ix, &c, &vector(9_031), 1)[0].id;
        c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
            .unwrap();
        assert_eq!(top, 31);
        assert!(ix.settle(&c).is_ok());
    }
}

/// Issue #747: the marks of deleted rows are read before the write lock. What another connection changes between that read and the lock
/// still counts: a deleted key that is inserted again keeps its mark (the new row is found), and a row deleted only then is settled too.
#[test]
fn a_row_changed_after_the_read_ahead_is_settled_as_it_is_now() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    // "masked": a merge on a connection that cannot read the id of the change log, so it reads every mark under the lock; "masked-seal":
    // a seal there is refused by the message that names the column, not by a column type error
    for case in ["settle", "merge", "seal", "masked", "masked-seal"] {
        let db = Db::new(&format!("ahead-{case}"));
        let mut c = db.open();
        c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
            .unwrap();
        let ix = Arc::new(
            SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, config(1000))
                .unwrap(),
        );
        for id in 0..200i64 {
            c.execute(
                "INSERT INTO h VALUES (?1, ?2)",
                params![id, blob(&vector(id as u64))],
            )
            .unwrap();
        }
        assert!(ix.seal(&c).unwrap());
        c.execute_batch("DELETE FROM h WHERE id < 50").unwrap();
        let sealing = matches!(case, "seal" | "masked-seal");
        let last = if sealing { 260 } else { 200 };
        for id in 200..last {
            c.execute(
                "INSERT INTO h VALUES (?1, ?2)",
                params![id, blob(&vector(id as u64))],
            )
            .unwrap();
        }
        let merge = matches!(case, "merge" | "masked")
            .then(|| ix.prepare_merge(&c, true).unwrap().unwrap());
        let seal = sealing.then(|| {
            let mut plan = ix.prepare_seal(&c).unwrap().expect("a tail to seal");
            ix.stage_seal(&c, &mut plan).unwrap();
            plan
        });

        let path = db.0.clone();
        let ran = Arc::new(AtomicBool::new(false));
        let done = Arc::clone(&ran);
        ix.on_maintenance_check(move |at| {
            if at == "gone_ahead" && !done.swap(true, Ordering::Relaxed) {
                let other = Connection::open(&path).unwrap();
                other
                    .execute("INSERT INTO h VALUES (7, ?1)", [blob(&vector(1007))])
                    .unwrap();
                other.execute("DELETE FROM h WHERE id = 120", []).unwrap();
            }
        });
        if case.starts_with("masked") {
            c.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
                AuthAction::Read {
                    table_name: "ix_tv_log",
                    column_name: "id",
                } => Authorization::Ignore,
                _ => Authorization::Allow,
            }))
            .unwrap();
        }
        if case == "masked-seal" {
            let refused = ix.publish(&c, seal.as_ref().unwrap()).unwrap_err();
            assert!(refused.to_string().contains("ix_tv_log"), "{refused}");
            continue;
        }
        match (&merge, &seal) {
            (Some(plan), _) => assert!(ix.publish_merge(&c, plan).unwrap(), "{case}"),
            (_, Some(plan)) => assert!(ix.publish(&c, plan).unwrap(), "{case}"),
            _ => assert!(ix.settle(&c).unwrap(), "{case}"),
        }
        c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
            .unwrap();
        assert!(ran.load(Ordering::Relaxed), "the hook did not run");
        // the marks that were read ahead were used: they were not all read again under the lock
        assert_eq!(ix.gone_read_locked(), u64::from(case == "masked"), "{case}");

        let marks: Vec<i64> = c
            .prepare("SELECT id FROM ix_tv_del WHERE seg = 0 ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(marks, [7], "{case}");
        let mut scratch = Scratch::new();
        let params = SearchParams::new(300, 600);
        let found: BTreeSet<i64> = ix
            .search(&c, &vector(1007), &params, &mut scratch)
            .unwrap()
            .iter()
            .map(|h| h.id)
            .collect();
        let live: BTreeSet<i64> = std::iter::once(7)
            .chain((50..last).filter(|&id| id != 120))
            .collect();
        assert_eq!(found, live, "{case}");
    }
}

fn log_rows(c: &Connection) -> Vec<(i64, i64, i64)> {
    c.prepare("SELECT seq, id, token FROM ix_tv_log ORDER BY seq")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn one_number(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn stamp_of(c: &Connection) -> i64 {
    one_number(c, "SELECT stamp FROM ix_tv_manifest WHERE k = 1")
}

fn writes_of(c: &Connection) -> i64 {
    one_number(c, "SELECT total_changes()")
}

/// A cut of the change log keeps the last entry of each tail row as it was, both when the log is dropped and written again (few tail rows)
/// and when it is cut in place (more than 10,000). A connection that cannot read the watermark drops none of those entries.
/// A connection whose authorizer denies or ignores an insert into the log, and a trigger of the host on the log that keeps some entries, get
/// the cut in place, as before; and a cut that has nothing to remove writes nothing.
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_cut_of_the_log_keeps_the_last_entry_of_each_tail_row() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    for (rows, case) in [
        (200i64, "plain"),
        (200, "masked"),
        (200, "insert-denied"),
        (200, "insert-ignored"),
        (200, "trigger"),
        (10_500, "plain"),
    ] {
        let db = Db::new(&format!("cut-{rows}-{case}"));
        let mut c = db.open();
        c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
            .unwrap();
        let ix = SqliteIndex::create_over(&c, "ix", "h", "v", DIM, Metric::Cosine, config(20_000))
            .unwrap();
        let insert = |from: i64, to: i64| {
            c.execute_batch("BEGIN").unwrap();
            for id in from..to {
                c.execute(
                    "INSERT INTO h VALUES (?1, ?2)",
                    params![id, blob(&vector(id as u64))],
                )
                .unwrap();
            }
            c.execute_batch("COMMIT").unwrap();
        };
        insert(0, rows);
        // the small index has a segment below its watermark, the large one is all tail
        let small = rows == 200;
        if small {
            assert!(ix.seal(&c).unwrap());
            insert(200, 210);
        }
        // 61 twice with another vector each time, so that it has a superseded entry
        for (id, seed) in [(60i64, 1_060u64), (61, 1_061), (61, 2_061)] {
            c.execute(
                "UPDATE h SET v = ?2 WHERE id = ?1",
                params![id, blob(&vector(seed))],
            )
            .unwrap();
        }
        // a settle of a deleted row logs a change, so a connection that may not insert into the log never could run it: none there
        if !case.starts_with("insert-") {
            c.execute_batch("DELETE FROM h WHERE id < 50").unwrap();
        }

        let tail = |id: i64| {
            if small {
                id == 60 || id == 61 || id >= 200
            } else {
                id >= 50
            }
        };
        let before = log_rows(&c);
        let want: Vec<(i64, i64, i64)> = before
            .iter()
            .enumerate()
            .filter(|&(at, e)| tail(e.1) && !before[at + 1..].iter().any(|later| later.1 == e.1))
            .map(|(_, &e)| e)
            .collect();
        c.execute("INSERT INTO h VALUES (?1, NULL)", [1_000_000])
            .unwrap();
        c.execute("DELETE FROM h WHERE id = 1000000", []).unwrap();
        let rowid = c.last_insert_rowid();
        match case {
            "masked" => c
                .authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
                    AuthAction::Read {
                        table_name: "ix_tv_manifest",
                        column_name: "watermark",
                    } => Authorization::Ignore,
                    _ => Authorization::Allow,
                }))
                .unwrap(),
            "insert-denied" | "insert-ignored" => {
                let answer = if case == "insert-denied" {
                    Authorization::Deny
                } else {
                    Authorization::Ignore
                };
                c.authorizer(Some(move |ctx: AuthContext<'_>| match ctx.action {
                    AuthAction::Insert {
                        table_name: "ix_tv_log",
                    } => answer,
                    _ => Authorization::Allow,
                }))
                .unwrap();
            }
            // it keeps the superseded entry of a tail row: the cut in place still drops the ids that are no tail row, and restamps
            "trigger" => c
                .execute_batch(
                    "CREATE TRIGGER host_keeps BEFORE DELETE ON ix_tv_log WHEN old.id = 61 BEGIN SELECT RAISE(IGNORE); END",
                )
                .unwrap(),
            _ => {}
        }
        let stamped = stamp_of(&c);
        let settled = ix.settle(&c);
        c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
            .unwrap();
        if case == "masked" {
            // whether it settles or refuses, the entries of the tail rows stay
            let after = log_rows(&c);
            assert!(want.iter().all(|e| after.contains(e)), "{settled:?}");
            continue;
        }
        assert!(settled.expect(case), "{case}");
        assert_ne!(stamp_of(&c), stamped, "{case}");
        if case == "trigger" {
            let after = log_rows(&c);
            assert!(want.iter().all(|e| after.contains(e)));
            assert!(
                after.iter().all(|e| tail(e.1)),
                "an id that is no tail row stayed"
            );
            assert!(after.len() > want.len(), "the trigger kept nothing");
            continue;
        }
        assert_eq!(c.last_insert_rowid(), rowid, "{case}");
        assert_eq!(log_rows(&c), want, "{rows} rows, {case}");
        // nothing to cut: nothing is written, not even to be rolled back
        let written = writes_of(&c);
        assert!(!ix.settle(&c).unwrap(), "{case}");
        assert_eq!(writes_of(&c), written, "{rows} rows, {case}");
    }
}
