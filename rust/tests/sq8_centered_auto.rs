//! `graph.sq8Centered` left to the library (issue #779): a new index is centered when its metric is cosine and it keeps the codes alone,
//! an index that exists keeps what it was made with, and a named value wins. An index made before the setting could be left open is one
//! made with `false`, which was the default: its files and its fingerprint are those of `Some(false)`.

#![cfg(not(any(loom, shuttle)))]

use std::fs;
use std::path::{Path, PathBuf};

use tiervec::{
    Config, IdVector, MergeMode, Metric, RecordSource, Scratch, SearchParams, SegmentInfo,
    SumOrder, TieredIndex, VectorStorage,
};

const DIM: usize = 24;
const SQ8_MEAN: u16 = 17;

fn vector(id: i64) -> Vec<f32> {
    let mut x = (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    (0..DIM)
        .map(|j| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let noise = (x >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
            if j == 0 { 4.0 + 0.1 * noise } else { noise }
        })
        .collect()
}

fn config(centered: Option<bool>, only: bool) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 64;
    c.graph.sq8 = true;
    c.graph.sq8_only = only;
    c.graph.sq8_centered = centered;
    c.build_threads = 1;
    c.small_limit = 0;
    c.tail_limit = 1_000_000;
    c.tail_age_ms = 0;
    c.merge_trigger_ratio = 0.0;
    c.max_segments = 1;
    c
}

fn new_tier(metric: Metric, cfg: Config) -> TieredIndex {
    TieredIndex::create_with(DIM, metric, cfg, SumOrder::Scalar).unwrap()
}

fn open(dir: &Path, cfg: Config) -> TieredIndex {
    TieredIndex::open_with(dir, cfg, SumOrder::Scalar).unwrap()
}

fn add_and_seal(t: &TieredIndex, from: i64, rows: i64) {
    for id in from..from + rows {
        t.add(id, &vector(id)).unwrap();
    }
    assert!(t.seal_now().unwrap());
}

fn answers(t: &TieredIndex) -> Vec<Vec<(i64, u32)>> {
    (0..10)
        .map(|i| {
            t.search(
                &vector(5_000_000 + i),
                &SearchParams::new(10, 400).compact_ef(400),
                &mut Scratch::new(),
            )
            .unwrap()
            .iter()
            .map(|h| (h.id, h.score.to_bits()))
            .collect()
        })
        .collect()
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tiervec-auto779-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Whether each segment has a mean, from a checkpoint into `dir`. A tier goes on from the directory of its last checkpoint (a mapped
/// segment reads its file there), so a test keeps one directory for a tier and removes it at the end.
fn means(t: &TieredIndex, dir: &Path) -> Vec<bool> {
    t.checkpoint(dir).unwrap();
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "tvs"))
        .map(|p| {
            SegmentInfo::inspect(&p)
                .unwrap()
                .section(SQ8_MEAN)
                .is_some()
        })
        .collect()
}

/// an index with one sealed segment and a few rows in the tail, checkpointed and closed; its answers
fn saved(dir: &Path, metric: Metric, cfg: Config) -> Vec<Vec<(i64, u32)>> {
    let t = new_tier(metric, cfg);
    add_and_seal(&t, 0, 500);
    for id in 500..520 {
        t.add(id, &vector(id)).unwrap();
    }
    let out = answers(&t);
    t.checkpoint(dir).unwrap();
    t.close();
    out
}

/// a new index: centered for cosine codes alone, and for nothing else
#[test]
fn a_new_index_is_centered_for_cosine_codes_alone() {
    for metric in [Metric::Cosine, Metric::Dot, Metric::L2] {
        for only in [false, true] {
            let what = format!("{metric:?}-{only}");
            let want = metric == Metric::Cosine && only;
            let t = new_tier(metric, config(None, only));
            assert_eq!(t.config().graph.sq8_centered, Some(want), "{what}");
            add_and_seal(&t, 0, 400);
            let dir = scratch_dir(&what);
            assert_eq!(means(&t, &dir), [want], "{what}");
            // the map that the tier was made with is still accepted, and so is the one that it reports
            t.reconfigure(config(None, only).to_map()).unwrap();
            t.reconfigure(t.config().to_map()).unwrap();
            t.close();
            fs::remove_dir_all(&dir).unwrap();
        }
    }
    let mut no_codes = Config::defaults();
    no_codes.small_limit = 0;
    assert_eq!(
        new_tier(Metric::Cosine, no_codes)
            .config()
            .graph
            .sq8_centered,
        Some(false)
    );
}

/// an index made before the change opens with the default, answers the same, and no later seal or merge centers any of it
#[test]
fn an_uncentered_index_stays_uncentered_under_the_default() {
    for mode in [MergeMode::Rebuild, MergeMode::Insert] {
        for only in [false, true] {
            for storage in [VectorStorage::Heap, VectorStorage::Mapped] {
                let what = format!("old-{mode:?}-{only}-{storage:?}");
                let cfg = |c| {
                    let mut cfg = config(c, only);
                    cfg.merge_mode = mode;
                    cfg.vector_storage = storage;
                    cfg
                };
                let dir = scratch_dir(&what);
                let before = saved(&dir, Metric::Cosine, cfg(Some(false)));
                // what a host compares before it opens is the text it was before the change
                let fingerprint = |c| cfg(c).fingerprint(DIM, Metric::Cosine).unwrap();
                assert_eq!(fingerprint(None), fingerprint(Some(false)), "{what}");
                let t = open(&dir, cfg(None));
                assert_eq!(t.config().graph.sq8_centered, Some(false), "{what}");
                assert_eq!(answers(&t), before, "{what}");
                add_and_seal(&t, 1000, 100);
                assert_eq!(means(&t, &dir), [false, false], "{what}");
                assert!(t.merge_now().unwrap(), "{what}");
                assert_eq!(means(&t, &dir), [false], "{what}");
                t.close();
                fs::remove_dir_all(&dir).unwrap();
            }
        }
    }
}

/// a centered index is still centered after it is closed and opened, and so are its later seals and merges
#[test]
fn a_centered_index_stays_centered_under_the_default() {
    for mode in [MergeMode::Rebuild, MergeMode::Insert] {
        // cosine codes alone is centered by the library; L2 with a rescore only because the host once said so
        for (metric, only, made) in [
            (Metric::Cosine, true, None),
            (Metric::L2, false, Some(true)),
        ] {
            let what = format!("centered-{mode:?}-{metric:?}");
            let cfg = |c| {
                let mut cfg = config(c, only);
                cfg.merge_mode = mode;
                cfg
            };
            let dir = scratch_dir(&what);
            let before = saved(&dir, metric, cfg(made));
            let t = open(&dir, cfg(None));
            assert_eq!(t.config().graph.sq8_centered, Some(true), "{what}");
            assert_eq!(answers(&t), before, "{what}");
            add_and_seal(&t, 1000, 100);
            assert_eq!(means(&t, &dir), [true, true], "{what}");
            assert!(t.merge_now().unwrap(), "{what}");
            assert_eq!(means(&t, &dir), [true], "{what}");
            t.close();
            fs::remove_dir_all(&dir).unwrap();
        }
    }
}

/// a named value is used as named, whatever the index was made with
#[test]
fn a_named_value_wins_over_the_index() {
    for (made, named) in [(true, false), (false, true)] {
        let what = format!("named-{named}");
        let dir = scratch_dir(&what);
        saved(&dir, Metric::Cosine, config(Some(made), true));
        let t = open(&dir, config(Some(named), true));
        assert_eq!(t.config().graph.sq8_centered, Some(named), "{what}");
        add_and_seal(&t, 1000, 100);
        let mut got = means(&t, &dir);
        got.sort_unstable();
        assert_eq!(got, [false, true], "{what}");
        t.close();
        fs::remove_dir_all(&dir).unwrap();
    }
}

struct Records(i64);

impl RecordSource for Records {
    fn epoch(&self) -> i64 {
        1
    }
    fn all_live(&self) -> Box<dyn Iterator<Item = IdVector> + '_> {
        Box::new((0..self.0).map(|id| IdVector { id, v: vector(id) }))
    }
    fn live_above(&self, id: i64) -> Box<dyn Iterator<Item = IdVector> + '_> {
        Box::new((id + 1..self.0).map(|id| IdVector { id, v: vector(id) }))
    }
    fn is_live(&self, id: i64) -> bool {
        (0..self.0).contains(&id)
    }
    fn recovered_max(&self) -> Option<i64> {
        Some(self.0 - 1)
    }
}

/// a hosted open reads an uncentered directory as it is, and a build from the records alone is a new index
#[test]
fn a_hosted_open_keeps_what_it_reads_and_centers_a_new_build() {
    let dir = scratch_dir("hosted");
    let records = Records(500);
    let open = |cfg| TieredIndex::open_records(&dir, DIM, Metric::Cosine, cfg, &records).unwrap();
    let t = open(config(Some(false), true));
    t.checkpoint(&dir).unwrap();
    t.close();
    let t = open(config(None, true));
    assert!(t.open_fallback_cause().is_none());
    assert_eq!(t.config().graph.sq8_centered, Some(false));
    t.close();
    fs::remove_dir_all(&dir).unwrap();
    let t = open(config(None, true));
    assert!(t.open_fallback_cause().is_some());
    assert_eq!(t.config().graph.sq8_centered, Some(true));
    t.close();
    let _ = fs::remove_dir_all(&dir);
}

/// a directory with no codes yet says nothing of how it was made: it is decided as a new index, and no segment of it can differ
#[test]
fn a_directory_without_segments_is_decided_as_a_new_index() {
    let dir = scratch_dir("tail-only");
    let t = new_tier(Metric::Cosine, config(Some(false), true));
    for id in 0..50 {
        t.add(id, &vector(id)).unwrap();
    }
    let before = answers(&t);
    t.checkpoint(&dir).unwrap();
    t.close();
    let t = open(&dir, config(None, true));
    assert_eq!(t.config().graph.sq8_centered, Some(true));
    assert_eq!(answers(&t), before);
    assert!(t.seal_now().unwrap());
    assert_eq!(means(&t, &dir), [true]);
    t.close();
    fs::remove_dir_all(&dir).unwrap();
}

#[cfg(feature = "sqlite")]
mod sqlite {
    use super::*;
    use rusqlite::Connection;
    use tiervec::SqliteIndex;

    fn create(conn: &Connection, host: bool, metric: Metric, cfg: Config) -> SqliteIndex {
        if host {
            conn.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
                .unwrap();
            SqliteIndex::create_over(conn, "x", "h", "v", DIM, metric, cfg).unwrap()
        } else {
            SqliteIndex::create(conn, "x", DIM, metric, cfg).unwrap()
        }
    }

    fn batch(ix: &SqliteIndex, conn: &Connection, host: bool, from: i64, rows: i64) {
        for id in from..from + rows {
            if host {
                let blob: Vec<u8> = vector(id).iter().flat_map(|x| x.to_le_bytes()).collect();
                conn.execute(
                    "INSERT INTO h (id, v) VALUES (?1, ?2)",
                    rusqlite::params![id, blob],
                )
                .unwrap();
            } else {
                ix.add(conn, id, &vector(id)).unwrap();
            }
        }
        assert!(ix.seal(conn).unwrap());
    }

    fn answers(ix: &SqliteIndex, conn: &Connection) -> Vec<Vec<(i64, u32)>> {
        (0..10)
            .map(|i| {
                ix.search(
                    conn,
                    &vector(5_000_000 + i),
                    &SearchParams::new(10, 400).compact_ef(400),
                    &mut Scratch::new(),
                )
                .unwrap()
                .iter()
                .map(|h| (h.id, h.score.to_bits()))
                .collect()
            })
            .collect()
    }

    fn means(conn: &Connection) -> Vec<bool> {
        let segs: Vec<i64> = conn
            .prepare("SELECT id FROM x_tv_seg ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let dir = scratch_dir("image");
        let out = segs
            .iter()
            .map(|seg| {
                let image: Vec<u8> = conn
                    .prepare("SELECT bytes FROM x_tv_img WHERE seg = ?1 ORDER BY part")
                    .unwrap()
                    .query_map([seg], |r| r.get::<_, Vec<u8>>(0))
                    .unwrap()
                    .flat_map(Result::unwrap)
                    .collect();
                let file = dir.join(format!("{seg}.tvs"));
                fs::write(&file, image).unwrap();
                SegmentInfo::inspect(&file)
                    .unwrap()
                    .section(SQ8_MEAN)
                    .is_some()
            })
            .collect();
        fs::remove_dir_all(&dir).unwrap();
        out
    }

    fn stored(conn: &Connection) -> String {
        conn.query_row("SELECT fingerprint FROM x_tv_manifest", [], |r| r.get(0))
            .unwrap()
    }

    /// new indexes of every kind, and existing ones of both kinds under the default, through seals and merges
    #[test]
    fn a_new_index_is_decided_and_an_existing_one_is_kept() {
        for host in [false, true] {
            for mode in [MergeMode::Rebuild, MergeMode::Insert] {
                for (metric, only, made) in [
                    (Metric::Cosine, true, None),
                    (Metric::Cosine, false, None),
                    (Metric::Dot, true, None),
                    (Metric::L2, true, None),
                    (Metric::Cosine, true, Some(false)),
                    (Metric::L2, false, Some(true)),
                ] {
                    let what = format!("host={host} {mode:?} {metric:?} only={only} {made:?}");
                    let want = made.unwrap_or(metric == Metric::Cosine && only);
                    let cfg = |c| {
                        let mut cfg = config(c, only);
                        cfg.merge_mode = mode;
                        cfg
                    };
                    let conn = Connection::open_in_memory().unwrap();
                    let ix = create(&conn, host, metric, cfg(made));
                    let text = stored(&conn);
                    assert_eq!(text.contains("graph.sq8Centered=true"), want, "{what}");
                    batch(&ix, &conn, host, 0, 300);
                    assert_eq!(means(&conn), [want], "{what}");
                    let before = answers(&ix, &conn);
                    drop(ix);
                    let ix = SqliteIndex::open(&conn, "x", cfg(None)).unwrap();
                    assert_eq!(answers(&ix, &conn), before, "{what}");
                    batch(&ix, &conn, host, 1000, 100);
                    assert_eq!(means(&conn), [want, want], "{what}");
                    assert!(ix.merge_now(&conn).unwrap(), "{what}");
                    assert_eq!(means(&conn), [want], "{what}");
                    assert_eq!(stored(&conn), text, "{what}");
                }
            }
        }
    }

    /// a named value opens the index only when it was made with it, as before
    #[test]
    fn a_named_value_must_match_the_index() {
        for made in [false, true] {
            let conn = Connection::open_in_memory().unwrap();
            create(&conn, false, Metric::Cosine, config(Some(made), true));
            assert!(SqliteIndex::open(&conn, "x", config(Some(made), true)).is_ok());
            let err = SqliteIndex::open(&conn, "x", config(Some(!made), true))
                .err()
                .unwrap()
                .to_string();
            assert!(err.contains("was made with"), "{err}");
        }
    }
}
