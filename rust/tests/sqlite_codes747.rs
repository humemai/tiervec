//! Issue #747: the SQLite adapter builds its graphs from the 8-bit codes when `GraphParams::build_precision` is `None` and the index has codes,
//! reads the host rows one by one, and holds no array of full vectors. Run with `--features sqlite-bundled`.
#![cfg(feature = "sqlite")]

use rusqlite::{Connection, params};
use tiervec::{
    BuildPrecision, Config, EFFORTS, MEASURE_MIN_ROWS, Metric, Scratch, SearchParams, SqliteIndex,
};

/// a generator with a fixed seed (xorshift64*)
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn normal(&mut self) -> f32 {
        (0..4)
            .map(|_| (self.next() >> 40) as f32 / (1u64 << 24) as f32)
            .sum::<f32>()
            - 2.0
    }
}

/// `n` rows of `dim` values in clusters of about 100 rows, unit length for cosine
fn clustered(seed: u64, n: usize, dim: usize, unit: bool) -> Vec<Vec<f32>> {
    let mut rng = Rng(seed | 1);
    let centres: Vec<Vec<f32>> = (0..(n / 100).max(4))
        .map(|_| (0..dim).map(|_| 2.0 * rng.normal()).collect())
        .collect();
    (0..n)
        .map(|_| {
            let c = &centres[(rng.next() % centres.len() as u64) as usize];
            let row: Vec<f32> = c.iter().map(|x| x + 1.0 * rng.normal()).collect();
            let norm = row.iter().map(|x| x * x).sum::<f32>().sqrt();
            if unit {
                row.iter().map(|x| x / norm).collect()
            } else {
                row
            }
        })
        .collect()
}

fn blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn config(precision: Option<BuildPrecision>, threads: u32) -> Config {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.graph.build_precision = precision;
    cfg.build_threads = threads;
    cfg.max_segments = 1000;
    cfg.tail_limit = 10_000_000;
    cfg.hard_tail_factor = 100;
    cfg
}

fn host(c: &Connection, rows: &[Vec<f32>], from: usize) {
    c.execute_batch("CREATE TABLE IF NOT EXISTS h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    let tx = c.unchecked_transaction().unwrap();
    {
        let mut st = tx.prepare("INSERT INTO h (id, v) VALUES (?1, ?2)").unwrap();
        for (i, r) in rows.iter().enumerate() {
            st.execute(params![(from + i) as i64, blob(r)]).unwrap();
        }
    }
    tx.commit().unwrap();
}

fn answers(
    c: &Connection,
    ix: &SqliteIndex,
    queries: &[Vec<f32>],
    ef: usize,
) -> Vec<Vec<(i64, f32)>> {
    let mut s = Scratch::new();
    queries
        .iter()
        .map(|q| {
            ix.search(c, q, &SearchParams::new(10, ef).compact_ef(ef), &mut s)
                .unwrap()
                .iter()
                .map(|h| (h.id, h.score))
                .collect()
        })
        .collect()
}

/// the recall@10 over `queries` against an exact scan of `rows`
fn recall(
    c: &Connection,
    ix: &SqliteIndex,
    rows: &[Vec<f32>],
    queries: &[Vec<f32>],
    metric: Metric,
    ef: usize,
) -> f64 {
    let mut hit = 0;
    for (q, got) in queries.iter().zip(answers(c, ix, queries, ef)) {
        let mut sc: Vec<(f32, usize)> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let d = match metric {
                    Metric::Cosine => -r.iter().zip(q).map(|(a, b)| a * b).sum::<f32>(),
                    _ => r.iter().zip(q).map(|(a, b)| (a - b) * (a - b)).sum::<f32>(),
                };
                (d, i)
            })
            .collect();
        sc.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        hit += got
            .iter()
            .filter(|(id, _)| sc.iter().take(10).any(|x| x.1 as i64 == *id))
            .count();
    }
    hit as f64 / (queries.len() * 10) as f64
}

fn open_index(c: &Connection, dim: usize, metric: Metric, cfg: Config) -> SqliteIndex {
    c.execute_batch("CREATE TABLE IF NOT EXISTS h (id INTEGER PRIMARY KEY, v BLOB)")
        .unwrap();
    SqliteIndex::create_over(c, "x", "h", "v", dim, metric, cfg).unwrap()
}

/// the recall of a build from the codes is at most 0.005 below that of a build named `Fp32`, at equal effort
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn the_build_from_codes_keeps_the_recall_of_the_fp32_build() {
    const DIM: usize = 32;
    for metric in [Metric::Cosine, Metric::L2] {
        let unit = metric == Metric::Cosine;
        let rows = clustered(7, 4000, DIM, unit);
        let queries = clustered(8, 200, DIM, unit);
        let mut got = Vec::new();
        for precision in [
            Some(BuildPrecision::Fp32),
            None,
            Some(BuildPrecision::Sq8Sym),
        ] {
            let c = Connection::open_in_memory().unwrap();
            host(&c, &rows, 0);
            let ix = open_index(&c, DIM, metric, config(precision, 1));
            assert!(ix.seal(&c).unwrap());
            got.push((
                ix.segment_count(&c).unwrap(),
                [40, 100].map(|ef| recall(&c, &ix, &rows, &queries, metric, ef)),
                answers(&c, &ix, &queries, 100),
            ));
        }
        for (i, ef) in [40, 100].iter().enumerate() {
            assert!(
                got[1].1[i] + 0.005 >= got[0].1[i],
                "{metric:?} ef {ef}: codes {} against fp32 {}",
                got[1].1[i],
                got[0].1[i]
            );
        }
        // `None` takes the codes of both sides: the same graph as naming it
        assert!(got[1].2 == got[2].2, "{metric:?}: None is Sq8Sym");
    }
}

/// the same rows through a seal and through a merge give the same graph on codes, and a reopened index answers as before. The merge shares
/// the codes of its largest input and inserts that input's rows first, so the larger input holds the lower ids: the order of the seal
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_seal_and_a_merge_of_the_same_rows_give_the_same_graph_on_codes() {
    const DIM: usize = 16;
    for metric in [Metric::Cosine, Metric::L2] {
        let unit = metric == Metric::Cosine;
        let rows = clustered(3, 3000, DIM, unit);
        let queries = clustered(4, 100, DIM, unit);
        let dir = std::env::temp_dir().join(format!("tv747-{}-{metric:?}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (fa, fb) = (dir.join("a.db"), dir.join("b.db"));
        let a = Connection::open(&fa).unwrap();
        host(&a, &rows, 0);
        let ia = open_index(&a, DIM, metric, config(None, 1));
        assert!(ia.seal(&a).unwrap());
        let b = Connection::open(&fb).unwrap();
        host(&b, &rows[..2000], 0);
        let ib = open_index(&b, DIM, metric, config(None, 1));
        assert!(ib.seal(&b).unwrap());
        host(&b, &rows[2000..], 2000);
        assert!(ib.seal(&b).unwrap());
        assert_eq!(ib.segment_count(&b).unwrap(), 2);
        let plan = ib.prepare_merge(&b, true).unwrap().unwrap();
        assert!(ib.publish_merge(&b, &plan).unwrap());
        assert_eq!(ib.segment_count(&b).unwrap(), 1);
        for ef in [20, 80, 300] {
            assert!(
                answers(&a, &ia, &queries, ef) == answers(&b, &ib, &queries, ef),
                "{metric:?} ef {ef}"
            );
        }
        let before = answers(&a, &ia, &queries, 100);
        drop((ia, ib));
        let ia = SqliteIndex::open(&a, "x", config(None, 1)).unwrap();
        assert!(
            answers(&a, &ia, &queries, 100) == before,
            "{metric:?}: after a reopen"
        );
        drop((ia, a, b));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// a value that is not a number, an infinite one and a zero vector are built and answered as before (a build named `Fp32` takes them too);
/// a short blob stops the seal, and a row that is gone or short stops the merge, with the same message in both arms
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn rows_that_are_not_finite_or_not_there_behave_as_before() {
    const DIM: usize = 8;
    for metric in [Metric::Cosine, Metric::L2] {
        let unit = metric == Metric::Cosine;
        let mut rows = clustered(5, 600, DIM, unit);
        rows[10][3] = f32::NAN;
        rows[20][0] = f32::INFINITY;
        rows[30] = vec![0.0; DIM];
        let queries = clustered(6, 20, DIM, unit);
        let mut errors = Vec::new();
        for precision in [Some(BuildPrecision::Fp32), None] {
            let c = Connection::open_in_memory().unwrap();
            host(&c, &rows, 0);
            let ix = open_index(&c, DIM, metric, config(precision, 2));
            assert!(ix.seal(&c).unwrap(), "{metric:?} {precision:?}");
            let hits = answers(&c, &ix, &queries, 80);
            assert!(
                hits.iter().all(|h| !h.is_empty()),
                "{metric:?} {precision:?}"
            );
            // a row that is gone from the host (no mark) and one that is short (no mark) refuse the merge, and a short one in the tail the seal
            host(&c, &rows[..50], 600);
            assert!(ix.seal(&c).unwrap());
            // the host's triggers are dropped, so that a change of the host table leaves no mark and the merge has to read the row
            let triggers: Vec<String> = c
                .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger'")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert!(!triggers.is_empty());
            for t in triggers {
                c.execute_batch(&format!("DROP TRIGGER \"{t}\"")).unwrap();
            }
            c.execute("DELETE FROM h WHERE id = 5", []).unwrap();
            errors.push(ix.prepare_merge(&c, true).err().map(|e| e.to_string()));
            c.execute("INSERT INTO h (id, v) VALUES (5, x'0000')", [])
                .unwrap();
            errors.push(ix.prepare_merge(&c, true).err().map(|e| e.to_string()));
            // a short blob in the tail stops the seal
            c.execute("INSERT INTO h (id, v) VALUES (9000, x'0000')", [])
                .unwrap();
            errors.push(ix.seal(&c).err().map(|e| e.to_string()));
        }
        assert!(errors.iter().all(Option::is_some), "{metric:?}: {errors:?}");
        assert_eq!(errors[..3], errors[3..], "{metric:?}");
    }
}

/// at the least rows the segment is measured on its codes, without rows: a seal and a merge into two pieces, with rows that are not
/// finite among them, and the build threads of the scan
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_segment_built_on_codes_is_measured_without_holding_its_rows() {
    const DIM: usize = 8;
    let n = 2 * MEASURE_MIN_ROWS + 20_000;
    let mut rows = clustered(11, n, DIM, false);
    for i in (0..n).step_by(997) {
        match i % 3 {
            0 => rows[i][1] = f32::NAN,
            1 => rows[i][2] = f32::INFINITY,
            _ => rows[i] = vec![0.0; DIM],
        }
    }
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("PRAGMA synchronous=OFF").unwrap();
    let mut cfg = config(None, 3);
    cfg.max_segment_rows = (n / 2) as u32;
    let ix = open_index(&c, DIM, Metric::L2, cfg);
    // three seals of a size below the least: not measured
    for p in 0..3 {
        let part = &rows[n * p / 3..n * (p + 1) / 3];
        host(&c, part, n * p / 3);
        assert!(ix.seal(&c).unwrap());
    }
    assert!(ix.segments_measured(&c).unwrap().iter().all(|s| s.1 == 0));
    // a merge into two pieces of n / 2 rows each: each is measured with its own sample
    let plan = ix.prepare_merge(&c, true).unwrap().unwrap();
    assert!(ix.publish_merge(&c, &plan).unwrap());
    let after = ix.segments_measured(&c).unwrap();
    assert_eq!(after.len(), 2, "{after:?}");
    for (rows, effort) in after {
        assert_eq!(rows, n / 2);
        assert!(EFFORTS.contains(&(effort as usize)), "effort {effort}");
    }
    // a seal of one segment of the least rows is measured
    let c = Connection::open_in_memory().unwrap();
    host(&c, &rows[..MEASURE_MIN_ROWS], 0);
    let ix = open_index(&c, DIM, Metric::L2, config(None, 3));
    assert!(ix.seal(&c).unwrap());
    let one = ix.segments_measured(&c).unwrap();
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].0, MEASURE_MIN_ROWS);
    assert!(EFFORTS.contains(&(one[0].1 as usize)), "{one:?}");
}

/// issue #746: rows that are updated and deleted while a merge builds and measures do not take the measurement away: the merged segment
/// keeps a measured effort (before, one changed row left it at the default, 0 in the footer)
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_merge_under_changes_is_still_measured() {
    const DIM: usize = 8;
    let n = 2 * MEASURE_MIN_ROWS;
    let rows = clustered(21, n, DIM, false);
    let dir = std::env::temp_dir().join(format!("tv746-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.db");
    let c = Connection::open(&file).unwrap();
    c.execute_batch("PRAGMA synchronous=OFF").unwrap();
    c.busy_timeout(std::time::Duration::from_secs(60)).unwrap();
    let ix = open_index(&c, DIM, Metric::L2, config(None, 2));
    for half in 0..2 {
        host(&c, &rows[half * n / 2..(half + 1) * n / 2], half * n / 2);
        assert!(ix.seal(&c).unwrap());
    }
    assert!(
        ix.segments_measured(&c)
            .unwrap()
            .iter()
            .all(|s| s.1 > 0 && s.0 == n / 2)
    );
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let (stop, file) = (stop.clone(), file.clone());
        std::thread::spawn(move || {
            let w = Connection::open(file).unwrap();
            w.busy_timeout(std::time::Duration::from_secs(60)).unwrap();
            w.execute_batch("PRAGMA synchronous=OFF").unwrap();
            let mut i = 0usize;
            let mut changed = 0usize;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let id = ((i * 7919) % n) as i64;
                let done = if i.is_multiple_of(3) {
                    w.execute("DELETE FROM h WHERE id = ?1", [id])
                } else {
                    w.execute(
                        "UPDATE h SET v = ?2 WHERE id = ?1",
                        params![id, blob(&[0.5; DIM])],
                    )
                };
                changed += usize::from(done.unwrap_or(0) > 0);
                i += 1;
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            changed
        })
    };
    let plan = ix.prepare_merge(&c, true).unwrap().unwrap();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let changed = writer.join().unwrap();
    assert!(changed > 0, "the writer changed no row");
    assert!(ix.publish_merge(&c, &plan).unwrap());
    let after = ix.segments_measured(&c).unwrap();
    assert_eq!(after.len(), 1, "{after:?}");
    assert!(
        EFFORTS.contains(&(after[0].1 as usize)),
        "effort {} after {changed} changes",
        after[0].1
    );
    drop((ix, c));
    let _ = std::fs::remove_dir_all(&dir);
}
