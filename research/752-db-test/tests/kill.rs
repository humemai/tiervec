//! The harness end to end on a few thousand small vectors, with kill -9 at random moments. The common way needs a built adapter:
//! `BK_TIERVEC` is the path of libbk_tiervec.so (run_check.sh sets it); `BK_FAISS` and `BK_DISKANN3` add those when set.
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const DIM: usize = 32;
const N: usize = 3000;
const OPS: usize = 1000;

fn vectors(path: &Path, rows: usize, mut seed: u64) {
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5
    };
    // clusters, so that a graph index has something to walk
    let centers: Vec<Vec<f32>> = (0..40).map(|_| (0..DIM).map(|_| rnd()).collect()).collect();
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    out.write_all(&(rows as u32).to_le_bytes()).unwrap();
    out.write_all(&(DIM as u32).to_le_bytes()).unwrap();
    for i in 0..rows {
        for c in &centers[i.wrapping_mul(2_654_435_761) % centers.len()] {
            out.write_all(&(c + 0.4 * rnd()).to_le_bytes()).unwrap();
        }
    }
}

struct Data {
    dir: PathBuf,
}
impl Data {
    fn new(name: &str) -> Data {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        vectors(&dir.join("pool.bin"), 12_000, 7);
        vectors(&dir.join("queries.bin"), 5000, 7_000_003);
        Data { dir }
    }
    fn path(&self, f: &str) -> String {
        self.dir.join(f).to_str().unwrap().into()
    }
    fn args(&self) -> Vec<String> {
        let pairs = [
            ("pool", self.path("pool.bin")),
            ("queries", self.path("queries.bin")),
            ("truth-dir", self.path("truth")),
            ("dir", self.path("db")),
            ("out", self.path("result.jsonl")),
            ("n", N.to_string()),
            ("ops", OPS.to_string()),
            ("mix", "write".into()),
            ("tune-queries", "100".into()),
        ];
        pairs
            .into_iter()
            .flat_map(|(k, v)| [format!("--{k}"), v])
            .collect()
    }
    fn dbtest(&self, sub: &str, more: &[&str]) -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_dbtest"))
            .arg(sub)
            .args(self.args())
            .args(more)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{sub} {more:?}: {text}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        text.lines()
            .last()
            .map_or(Value::Null, |l| serde_json::from_str(l).unwrap())
    }
}

fn check_open(o: &Value, what: &str, floor: f64) {
    for k in [
        "committed_rows_wrong",
        "rows_not_committed",
        "deleted_returned",
    ] {
        assert_eq!(o[k], 0, "{what}: {k} in {o}");
    }
    assert!(o["recall"].as_f64().unwrap() >= floor, "{what}: {o}");
    // an approximate index may miss a row at any effort; a lost change would miss many
    let (asked, lost) = (
        o["self_asked"].as_u64().unwrap(),
        o["self_not_found"].as_u64().unwrap(),
    );
    assert!(lost * 50 <= asked, "{what}: {o}");
}

fn whole_run(name: &str, engine: &[&str]) -> Data {
    // DiskANN3 on 8-bit codes with no second ranking tops out near 0.8 on this synthetic data; the test is about lost changes
    let floor = if name.ends_with("diskann3") { 0.7 } else { 0.9 };
    let d = Data::new(name);
    d.dbtest("gen", &[]);
    let mut args = engine.to_vec();
    args.extend([
        "--kills",
        "4",
        "--kill-window-ms",
        "1500",
        "--save-every",
        "300",
        "--rate",
        "2000",
    ]);
    let r = d.dbtest("run", &args);
    assert_eq!(r["checks"]["rolled_back_leaves_no_trace"], true, "{r}");
    assert_eq!(r["checks"]["mixed_commit_seen_whole"], true, "{r}");
    assert_eq!(r["stream"]["deleted_returned"], 0, "{r}");
    assert_eq!(r["stream"]["ops_done"], OPS, "{r}");
    assert!(r["recall_min"].as_f64().unwrap() >= floor, "{r}");
    check_open(&r["open_after_close"], "clean close", floor);
    let kills = r["kill"].as_array().unwrap();
    assert_eq!(kills.len(), 4);
    for k in kills {
        check_open(k, "after kill -9", floor);
    }
    d
}

fn adapter(var: &str) -> Option<String> {
    std::env::var(var).ok().filter(|v| !v.is_empty())
}
const TV_PARAMS: &str = r#"{"graph.sq8": true, "graph.sq8Only": true, "mergeMode": "INSERT"}"#;

#[test]
fn tiervec_own_way_survives_kills() {
    whole_run("own", &["--mode", "own"]);
}

#[test]
fn common_way_survives_kills() {
    let tiervec = adapter("BK_TIERVEC")
        .expect("BK_TIERVEC is the path of the built tiervec adapter (run_check.sh)");
    whole_run(
        "common-tiervec",
        &[
            "--mode",
            "common",
            "--adapter",
            &tiervec,
            "--params",
            TV_PARAMS,
        ],
    );
    if let Some(p) = adapter("BK_FAISS") {
        whole_run(
            "common-faiss",
            &[
                "--mode",
                "common",
                "--adapter",
                &p,
                "--params",
                r#"{"index":"hnswsq","M":16}"#,
            ],
        );
    }
    if let Some(p) = adapter("BK_DISKANN3") {
        let params =
            r#"{"repr":"scalar","bits":8,"rerank":"none","R":28,"max_degree":32,"L_build":100}"#;
        whole_run(
            "common-diskann3",
            &["--mode", "common", "--adapter", &p, "--params", params],
        );
    }
}

/// The tables of the index against the table of rows: every row is in exactly one of the two places, no node holds an id without a row, and
/// the graph reaches the nodes that hold rows.
fn check_tables(d: &Data) {
    let c = rusqlite::Connection::open(d.dir.join("db/test.db")).unwrap();
    let p: String = c
        .query_row("SELECT v FROM meta WHERE k = 'index'", [], |r| r.get(0))
        .unwrap();
    let count = |sql: &str| -> i64 {
        c.query_row(&sql.replace('#', &p), [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(
        count(
            "SELECT count(*) FROM items i WHERE (SELECT count(*) FROM #_code c WHERE c.id = i.id) \
             + (SELECT count(*) FROM #_new n WHERE n.id = i.id) != 1"
        ),
        0,
        "rows that are not in one place"
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM #_code WHERE id IS NOT NULL AND id NOT IN (SELECT id FROM items)"
        ),
        0,
        "ids without a row"
    );
    let links: std::collections::HashMap<u32, Vec<u8>> = c
        .prepare(&format!("SELECT slot, links FROM {p}_link"))
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut seen = std::collections::HashSet::from([0u32]);
    let mut todo = vec![0u32];
    while let Some(s) = todo.pop() {
        for w in links.get(&s).into_iter().flat_map(|l| l.as_chunks::<4>().0) {
            let n = u32::from_le_bytes(*w);
            if seen.insert(n) {
                todo.push(n);
            }
        }
    }
    let held: Vec<u32> = c
        .prepare(&format!("SELECT slot FROM {p}_code WHERE id IS NOT NULL"))
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let lost = held.iter().filter(|s| !seen.contains(s)).count();
    println!("{lost} of {} rows of the graph are not reached", held.len());
    assert!(
        lost * 100 <= held.len(),
        "{lost} of {} not reached",
        held.len()
    );
}

#[test]
fn diskann3_own_way_survives_kills() {
    let d = whole_run("own-diskann3", &["--mode", "own-diskann3"]);
    check_tables(&d);
}

#[test]
fn vec1_reference_survives_kills() {
    whole_run("vec1", &["--mode", "vec1"]);
}

#[test]
fn a_save_newer_than_the_table_is_not_used() {
    let tiervec = adapter("BK_TIERVEC")
        .expect("BK_TIERVEC is the path of the built tiervec adapter (run_check.sh)");
    let d = Data::new("newer");
    let engine = [
        "--mode",
        "common",
        "--adapter",
        &tiervec,
        "--params",
        TV_PARAMS,
    ];
    let mut args = engine.to_vec();
    args.extend(["--kills", "1", "--kill-window-ms", "200"]);
    d.dbtest("gen", &[]);
    d.dbtest("killtest", &args);
    let index = d.dir.join("db/index");
    let save = std::fs::read_dir(&index)
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with("save-"))
        .unwrap();
    std::fs::rename(save.path(), index.join("save-999999999")).unwrap();
    let o = d.dbtest("open", &engine);
    assert!(o["source"].as_str().unwrap().contains("newer"), "{o}");
}

#[test]
fn a_damaged_save_means_a_rebuild() {
    let tiervec = adapter("BK_TIERVEC")
        .expect("BK_TIERVEC is the path of the built tiervec adapter (run_check.sh)");
    let d = Data::new("damaged");
    let engine = [
        "--mode",
        "common",
        "--adapter",
        &tiervec,
        "--params",
        TV_PARAMS,
    ];
    // builds the database and its first save, then one kill
    let mut args = engine.to_vec();
    args.extend(["--kills", "1", "--kill-window-ms", "200"]);
    d.dbtest("killtest", &args);
    let index = d.dir.join("db/index");
    let save = std::fs::read_dir(&index)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("save-")
        })
        .expect("a save");
    let mut files = vec![save.join("data")];
    while let Some(p) = files.pop() {
        if p.is_dir() {
            files.extend(std::fs::read_dir(&p).unwrap().flatten().map(|e| e.path()));
            continue;
        }
        let mut bytes = std::fs::read(&p).unwrap();
        if let Some(b) = bytes.len().checked_sub(1) {
            bytes[b / 2] ^= 0x40;
        }
        std::fs::write(&p, bytes).unwrap();
    }
    let mut open = engine.to_vec();
    open.extend(["--effort", "120"]);
    let o = d.dbtest("open", &open);
    assert!(
        o["source"]
            .as_str()
            .unwrap()
            .starts_with("rebuild (no usable save"),
        "{o}"
    );
    check_open(&o, "damaged save", 0.9);
}

#[test]
fn a_kill_inside_the_publishing_of_a_save_loses_nothing() {
    let tiervec = adapter("BK_TIERVEC")
        .expect("BK_TIERVEC is the path of the built tiervec adapter (run_check.sh)");
    // after bk_save, after the checksums, after the rename, and after the older save is gone (the log not yet cut); then both sides of the
    // swap when a clean close saves a position that has a save already
    for stage in [
        "saved",
        "summed",
        "renamed",
        "removed",
        "replacing",
        "replaced",
    ] {
        let d = Data::new(&format!("die-{stage}"));
        d.dbtest("gen", &[]);
        let r = d.dbtest(
            "killtest",
            &[
                "--mode",
                "common",
                "--adapter",
                &tiervec,
                "--params",
                TV_PARAMS,
                "--kills",
                "2",
                "--kill-save-every",
                "300",
                "--die-in-save",
                stage,
            ],
        );
        for k in r.as_array().unwrap() {
            assert_eq!(k["died_in_save"], true, "{stage}: {k}");
            assert_eq!(k["source"], "save+replay", "{stage}: {k}");
            check_open(k, stage, 0.9);
        }
    }
}

/// Qdrant's own folder: kills at random moments, inside `bk_flush`, between it and the position, inside an optimize, with rolled back
/// transactions among the writes; then another boot. BK_QDRANT is the path of the built Qdrant adapter.
#[test]
fn qdrant_own_survives_kills() {
    let Some(qdrant) = adapter("BK_QDRANT") else {
        return;
    };
    // small segments, so that optimizes run all through the stream
    let params = r#"{"m":16,"quantization":"tq8only","rescore":false,"indexing_threshold_kb":20}"#;
    let mut report = Vec::new();
    let stages = [
        "",
        "flushing:200",
        "flushing:2000",
        "flushing:10000",
        "flushed",
        "positioned",
        "optimizing:0",
        "optimizing:3000",
        "optimizing:20000",
    ];
    for stage in stages {
        let d = Data::new(&format!("qown-{}", stage.replace(':', "-")));
        d.dbtest("gen", &[]);
        let mut args = vec![
            "--mode",
            "qdrant-own",
            "--adapter",
            &qdrant,
            "--params",
            params,
            "--threads",
            "1",
            "--kills",
            "4",
            "--kill-save-every",
            "300",
            "--kill-window-ms",
            "2000",
        ];
        if !stage.is_empty() {
            args.extend(["--die-in-save", stage]);
        }
        let r = d.dbtest("killtest", &args);
        for k in r.as_array().unwrap() {
            report.push(format!("{stage}\t{k}"));
            assert_eq!(
                k["source"], "folder+replay (not closed, same boot)",
                "{stage}: {k}"
            );
            check_open(k, stage, 0.9);
            let c = &k["index_check"];
            for field in [
                "ids_missing",
                "ids_extra",
                "ids_repeated",
                "result_ids_repeated",
                "vectors_stale",
                // what an interrupted optimize left is removed at the open
                "temp_segments_left",
            ] {
                assert_eq!(c[field], 0, "{stage}: {field} in {k}");
            }
        }
        // the folder as another boot would find it: unclean, so it is built again
        if stage.is_empty() {
            let p = d.dir.join("db/index-own/position");
            let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            v["clean"] = false.into();
            v["boot"] = "another".into();
            std::fs::write(&p, v.to_string()).unwrap();
            let k = d.dbtest(
                "open",
                &[
                    "--mode",
                    "qdrant-own",
                    "--adapter",
                    &qdrant,
                    "--params",
                    params,
                ],
            );
            assert_eq!(k["source"], "rebuild (not closed, another boot)", "{k}");
            check_open(&k, "another boot", 0.9);
            // and a clean one is trusted on any boot
            let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            v["clean"] = true.into();
            v["boot"] = "another".into();
            std::fs::write(&p, v.to_string()).unwrap();
            let k = d.dbtest(
                "open",
                &[
                    "--mode",
                    "qdrant-own",
                    "--adapter",
                    &qdrant,
                    "--params",
                    params,
                ],
            );
            assert_eq!(k["source"], "folder+replay (closed clean)", "{k}");
            check_open(&k, "closed clean", 0.9);
        }
    }
    std::fs::write(
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("qdrant-own-kills.txt"),
        report.join("\n"),
    )
    .unwrap();
    // the windows were hit: a machine where every flush or optimize ends before its timer proves nothing about them
    for hit in ["bk_flush was running", "an optimize was writing a segment"] {
        assert!(report.iter().any(|l| l.contains(hit)), "no kill: {hit}");
    }
}
