//! The chunks of SQ8 codes of the SQLite adapter (`<name>_tv_chunk` and `<name>_tv_ref`, section 7 of `docs/SQLITE-ADAPTER-DESIGN.md`): a
//! merge that keeps a graph writes only the chunks that changed, a chunk goes when no segment names it, and neither a rollback, a second
//! handle, nor a killed process leaves a segment with another chunk or none. Run with `--features sqlite-bundled`; the kill test also needs
//! `kill-points`.
#![cfg(feature = "sqlite")]

use std::path::{Path, PathBuf};

use rusqlite::limits::Limit;
use rusqlite::{Connection, params};
use tiervec::{Config, MergeMode, Metric, Scratch, SearchParams, SqliteIndex};

const DIM: usize = 8;
/// one full chunk of 16,384 rows and one that is less than half full
const ROWS: i64 = 20_000;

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

fn config() -> Config {
    let mut c = Config::defaults();
    c.graph.sq8 = true;
    c.graph.sq8_only = true;
    c.graph.m = 8;
    c.graph.ef_construction = 40;
    c.build_threads = 1;
    c.max_segments = 1;
    c.merge_trigger_ratio = 0.0;
    c.merge_mode = MergeMode::Insert;
    c.tail_limit = 100_000;
    c
}

/// a connection whose values are short, so that a chunk and an image have several parts
fn connect(path: &Path) -> Connection {
    let c = Connection::open(path).unwrap();
    c.pragma_update(None, "journal_mode", "WAL").unwrap();
    c.set_limit(Limit::SQLITE_LIMIT_LENGTH, 100_000).unwrap();
    c
}

fn put(c: &Connection, ids: std::ops::Range<i64>) {
    c.execute_batch("SAVEPOINT put").unwrap();
    let mut st = c
        .prepare("INSERT OR REPLACE INTO h (id, v) VALUES (?1, ?2)")
        .unwrap();
    for id in ids {
        st.execute(params![id, blob(&vector(id as u64))]).unwrap();
    }
    c.execute_batch("RELEASE put").unwrap();
}

struct Db(PathBuf);

impl Db {
    /// a database with one segment of `ROWS` rows
    fn new(name: &str) -> Db {
        let path =
            std::env::temp_dir().join(format!("tiervec-chunks-{name}-{}.db", std::process::id()));
        let db = Db(path);
        db.clean();
        let c = connect(&db.0);
        c.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
            .unwrap();
        let ix = SqliteIndex::create_over(&c, "x", "h", "v", DIM, Metric::L2, config()).unwrap();
        put(&c, 0..ROWS);
        assert!(ix.seal(&c).unwrap());
        db
    }

    fn open(&self) -> (Connection, SqliteIndex) {
        let c = connect(&self.0);
        let ix = SqliteIndex::open(&c, "x", config()).unwrap();
        (c, ix)
    }

    fn clean(&self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut p = self.0.clone().into_os_string();
            p.push(suffix);
            let _ = std::fs::remove_file(p);
        }
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        self.clean();
    }
}

/// 500 new rows, sealed, so that a merge is due, and a few deletes in both chunks
fn change(c: &Connection, ix: &SqliteIndex) {
    put(c, ROWS..ROWS + 500);
    c.execute("DELETE FROM h WHERE id % 997 = 3", []).unwrap();
    assert!(ix.seal(c).unwrap());
}

fn answers(c: &Connection, ix: &SqliteIndex) -> Vec<Vec<(i64, u32)>> {
    (0..100u64)
        .map(|q| {
            ix.search(
                c,
                &vector(q * 211),
                &SearchParams::new(5, 100),
                &mut Scratch::new(),
            )
            .unwrap()
            .iter()
            .map(|h| (h.id, h.score.to_bits()))
            .collect()
        })
        .collect()
}

fn count(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// the chunk ids that the segments name
fn named(c: &Connection) -> Vec<i64> {
    c.prepare("SELECT chunk FROM x_tv_ref WHERE seg IN (SELECT id FROM x_tv_seg) ORDER BY seg, k")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// no ref row and no image of a segment that is gone, no chunk that nothing names, and no ref without its chunk
fn assert_nothing_left(c: &Connection) {
    for (sql, what) in [
        (
            "SELECT count(*) FROM x_tv_img WHERE seg NOT IN (SELECT id FROM x_tv_seg)",
            "images of no segment",
        ),
        (
            "SELECT count(*) FROM x_tv_ref WHERE seg NOT IN (SELECT id FROM x_tv_seg)",
            "ref rows of no segment",
        ),
        (
            "SELECT count(*) FROM x_tv_chunk WHERE id NOT IN (SELECT chunk FROM x_tv_ref)",
            "chunks that nothing names",
        ),
        (
            "SELECT count(*) FROM x_tv_ref WHERE chunk NOT IN (SELECT id FROM x_tv_chunk)",
            "ref rows without a chunk",
        ),
    ] {
        assert_eq!(count(c, sql), 0, "{what}");
    }
}

/// the answers of a new handle, which reads every segment from the database
fn reread(db: &Db) -> Vec<Vec<(i64, u32)>> {
    let (c, ix) = db.open();
    answers(&c, &ix)
}

#[test]
fn a_merge_that_keeps_the_graph_writes_only_the_chunks_that_changed() {
    let db = Db::new("shared");
    let (c, ix) = db.open();
    let before = named(&c);
    assert_eq!(before.len(), 2);
    assert!(
        count(&c, "SELECT count(*) FROM x_tv_chunk WHERE part > 0") > 0,
        "a chunk of several parts"
    );
    change(&c, &ix);
    let written = count(&c, "SELECT next_chunk FROM x_tv_manifest");
    let mut plan = ix.prepare_merge(&c, false).unwrap().unwrap();
    assert!(plan.inserted().is_some(), "not an insert merge");
    assert!(ix.stage_merge(&c, &mut plan).unwrap());
    assert!(ix.publish_merge(&c, &plan).unwrap());
    let after = named(&c);
    assert_eq!(after[0], before[0], "the full chunk is the same row");
    assert!(!after.contains(&before[1]), "the small chunk was copied");
    assert_eq!(
        count(&c, "SELECT next_chunk FROM x_tv_manifest") - written,
        after.len() as i64 - 1,
        "every other chunk is new, and the first was not written again"
    );
    assert_nothing_left(&c);
    assert_eq!(reread(&db), answers(&c, &ix));
    // a handle that read the segment from the database names the same chunks in its merge
    let (c, ix) = db.open();
    answers(&c, &ix);
    put(&c, 30_000..30_500);
    assert!(ix.seal(&c).unwrap());
    assert!(ix.merge(&c).unwrap());
    assert_eq!(named(&c)[0], before[0]);
    assert_nothing_left(&c);
    assert_eq!(reread(&db), answers(&c, &ix));
}

#[test]
fn a_rolled_back_publish_leaves_no_tag_that_is_believed() {
    let db = Db::new("rollback");
    let (mut c, ix) = db.open();
    change(&c, &ix);
    let plan = ix.prepare_merge(&c, false).unwrap().unwrap();
    let tx = c.transaction().unwrap();
    assert!(ix.publish_merge(&tx, &plan).unwrap());
    tx.rollback().unwrap();
    // the ids of the chunks that the transaction wrote are given out again, to the chunks of other rows
    put(&c, 40_000..40_100);
    assert!(ix.seal(&c).unwrap());
    // the same plan again: its segment remembers chunks that are gone or another's
    assert!(ix.publish_merge(&c, &plan).unwrap());
    assert_eq!(reread(&db), answers(&c, &ix));
    ix.maintain(&c).unwrap();
    assert_eq!(reread(&db), answers(&c, &ix));
}

#[test]
fn a_stale_staging_of_another_handle_loses_its_chunks_and_is_refused() {
    let db = Db::new("two");
    let (ca, a) = db.open();
    let (cb, b) = db.open();
    change(&ca, &a);
    let before = answers(&ca, &a);
    let mut first = a.prepare_merge(&ca, false).unwrap().unwrap();
    assert!(a.stage_merge(&ca, &mut first).unwrap());
    // the staging of the other handle deletes what the older one staged: its ref rows, and with them the chunks that only it named
    let mut second = b.prepare_merge(&cb, false).unwrap().unwrap();
    assert!(b.stage_merge(&cb, &mut second).unwrap());
    assert!(!a.publish_merge(&ca, &first).unwrap());
    assert_eq!(answers(&ca, &a), before);
    assert!(b.publish_merge(&cb, &second).unwrap());
    assert_nothing_left(&cb);
    assert_eq!(reread(&db), answers(&cb, &b));
    // the first handle goes on: its chunks in memory have tags of rows that are gone, and are written again
    put(&ca, 50_000..50_500);
    assert!(a.seal(&ca).unwrap());
    assert!(a.merge(&ca).unwrap());
    assert_nothing_left(&ca);
    assert_eq!(reread(&db), answers(&ca, &a));
}

#[test]
fn a_chunk_that_is_not_the_one_of_the_image_is_refused() {
    let db = Db::new("corrupt");
    let (c, _) = db.open();
    c.execute(
        "UPDATE x_tv_chunk SET bytes = zeroblob(length(bytes)) WHERE part = 0",
        [],
    )
    .unwrap();
    let (c, ix) = db.open();
    let error = ix
        .search(
            &c,
            &vector(1),
            &SearchParams::new(5, 100),
            &mut Scratch::new(),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("SQ8_CHUNKS"), "{error}");
}

#[test]
fn an_index_without_the_chunk_tables_is_refused() {
    let db = Db::new("old");
    let c = connect(&db.0);
    c.execute_batch("ALTER TABLE x_tv_manifest DROP COLUMN next_chunk")
        .unwrap();
    let error = SqliteIndex::open(&c, "x", config())
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("x_tv_chunk"), "{error}");
    SqliteIndex::drop_index(&c, "x").unwrap();
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM sqlite_master WHERE name LIKE 'x_tv_%'"
        ),
        0
    );
}

#[test]
fn a_cleanup_that_cannot_read_the_chunk_names_deletes_no_chunk() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    for (table, column) in [("x_tv_ref", "chunk"), ("x_tv_chunk", "id")] {
        let db = Db::new(&format!("masked-{table}"));
        let (mut c, ix) = db.open();
        put(&c, ROWS..ROWS + 500);
        let before = answers(&c, &ix);
        let chunks = count(&c, "SELECT count(*) FROM x_tv_chunk");
        let mut plan = ix.prepare_seal(&c).unwrap().unwrap();
        c.authorizer(Some(move |ctx: AuthContext<'_>| match ctx.action {
            AuthAction::Read {
                table_name,
                column_name,
            } if table_name == table && column_name == column => Authorization::Ignore,
            _ => Authorization::Allow,
        }))
        .unwrap();
        let error = ix.stage_seal(&c, &mut plan).unwrap_err().to_string();
        assert!(error.contains(table) && error.contains(column), "{error}");
        c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
            .unwrap();
        assert_eq!(count(&c, "SELECT count(*) FROM x_tv_chunk"), chunks);
        assert_eq!(reread(&db), before);
    }
}

/// An unstaged publish whose write to a table of the index a host trigger ignores is refused and rolled back.
#[test]
fn an_unstaged_publish_that_loses_a_write_is_rolled_back() {
    for (table, when) in [
        ("x_tv_ref", "1"),
        ("x_tv_chunk", "new.part = 0"),
        ("x_tv_chunk", "new.part > 0"),
        ("x_tv_img", "1"),
    ] {
        let db = Db::new(&format!("ignored-{table}-{}", when.len()));
        let (c, ix) = db.open();
        // enough rows that the chunk the merge writes, the copy of the small one and these, has several parts
        put(&c, ROWS + 500..ROWS + 4500);
        change(&c, &ix);
        let before = answers(&c, &ix);
        let plan = ix.prepare_merge(&c, false).unwrap().unwrap();
        c.execute_batch(&format!(
            "CREATE TRIGGER lose BEFORE INSERT ON {table} WHEN {when} BEGIN SELECT RAISE(IGNORE); END"
        ))
        .unwrap();
        let Err(error) = ix.publish_merge(&c, &plan) else {
            panic!("{table} {when}: published")
        };
        let error = error.to_string();
        assert!(error.contains(table), "{table} {when}: {error}");
        assert_eq!(ix.segment_count(&c).unwrap(), 2, "{table} {when}");
        assert_eq!(reread(&db), before, "{table} {when}");
        c.execute_batch("DROP TRIGGER lose").unwrap();
        assert!(ix.publish_merge(&c, &plan).unwrap());
        assert_eq!(reread(&db), answers(&c, &ix), "{table} {when}");
    }
}

/// The child of the kill test: a staged merge of the database that the parent made.
#[cfg(feature = "kill-points")]
#[test]
#[ignore = "run by the test that starts a child process"]
fn child_merges() {
    let path = PathBuf::from(std::env::var("TIERVEC_CHILD_DB").unwrap());
    let c = connect(&path);
    let ix = SqliteIndex::open(&c, "x", config()).unwrap();
    let mut plan = ix.prepare_merge(&c, false).unwrap().unwrap();
    assert!(ix.stage_merge(&c, &mut plan).unwrap());
    assert!(ix.publish_merge(&c, &plan).unwrap());
}

/// A kill while the chunks are staged, between the staging and the publish, and between the publish and the cleanup: the database opens,
/// answers as before the publish or after it, and the next maintenance leaves nothing behind.
#[cfg(all(feature = "kill-points", unix))]
#[test]
#[cfg_attr(miri, ignore = "starts a process")]
fn a_kill_around_a_staged_merge_leaves_a_correct_index() {
    use std::os::unix::process::ExitStatusExt;

    for (point, published) in [
        ("stage.chunk_kept.0", false),
        ("stage.chunk_first.1", false),
        ("stage.chunk.1", false),
        ("stage.done", false),
        ("merge.segment_row.0", false),
        ("merge.published", true),
    ] {
        let db = Db::new(&format!("kill-{point}"));
        let before = {
            let (c, ix) = db.open();
            change(&c, &ix);
            answers(&c, &ix)
        };
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "child_merges", "--ignored", "--nocapture"])
            .env("TIERVEC_CHILD_DB", &db.0)
            .env("TIERVEC_KILL_AT", point)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{point}: {status}");
        let (c, ix) = db.open();
        let check: String = c
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(check, "ok");
        let segments = if published { 1 } else { 2 };
        assert_eq!(ix.segment_count(&c).unwrap(), segments, "{point}");
        let reopened = answers(&c, &ix);
        if !published {
            assert_eq!(reopened, before, "{point}");
        }
        assert!(
            reopened.iter().all(|hits| hits.len() == 5),
            "{point}: a search lost rows"
        );
        if published {
            // nothing to merge until there is a new segment
            put(&c, 60_000..60_100);
            assert!(ix.seal(&c).unwrap());
        }
        // a staging deletes what the kill left (a publish alone leaves a newer staged segment to the next staging)
        let mut plan = ix.prepare_merge(&c, false).unwrap().unwrap();
        assert!(ix.stage_merge(&c, &mut plan).unwrap());
        assert!(ix.publish_merge(&c, &plan).unwrap());
        assert_nothing_left(&c);
        assert_eq!(reread(&db), answers(&c, &ix), "{point}");
    }
}
