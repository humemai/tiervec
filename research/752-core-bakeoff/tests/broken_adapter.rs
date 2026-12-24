//! An adapter that returns deleted rows, or loses new ones, when a search runs beside the write (tests/broken_adapter.c) must be caught by
//! `conformance` and counted by `beside` (humemai/tiervec#800), as must one that returns another user's row from a
//! filtered search (`conformance` and `filtered`). Needs a C compiler (`CC`, default `cc`).
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const DIM: usize = 8;

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn adapter(d: &Path) -> String {
    let so = d.join("libbk_broken.so");
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/broken_adapter.c");
    let ok = Command::new(std::env::var("CC").unwrap_or_else(|_| "cc".into()))
        .args(["-O1", "-std=gnu11", "-fPIC", "-shared", "-pthread", "-o"])
        .args([&so, &src])
        .status()
        .unwrap()
        .success();
    assert!(ok, "the broken adapter does not compile");
    so.to_str().unwrap().to_string()
}

fn bakeoff(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bakeoff"))
        .args(args)
        .output()
        .unwrap()
}

/// A big-ann style file of `n` pseudo-random rows.
fn vectors(path: &Path, n: usize, seed: u64) {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    f.write_all(&(n as u32).to_le_bytes()).unwrap();
    f.write_all(&(DIM as u32).to_le_bytes()).unwrap();
    let mut x = seed;
    for _ in 0..n * DIM {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        f.write_all(&((x >> 40) as f32 / (1u64 << 24) as f32).to_le_bytes())
            .unwrap();
    }
}

#[test]
fn conformance_catches_what_only_shows_beside_writes() {
    let d = dir("broken-conformance");
    let so = adapter(&d);
    for (fault, says) in [
        ("none", None),
        ("deleted", Some("after the delete of")),
        ("lost_new", Some("was not found by a search")),
    ] {
        let params = format!("{{\"fault\":\"{fault}\"}}");
        let out = bakeoff(&[
            "conformance",
            "--adapter",
            &so,
            "--work",
            d.to_str().unwrap(),
            "--params",
            &params,
            "--only",
            "beside writes",
        ]);
        let text = String::from_utf8_lossy(&out.stdout);
        match says {
            None => assert!(
                out.status.success() && text.contains("1 passed, 0 failed"),
                "{text}"
            ),
            Some(s) => assert!(!out.status.success() && text.contains(s), "{fault}: {text}"),
        }
    }
}

#[test]
fn beside_counts_what_a_broken_adapter_returns_and_loses() {
    let d = dir("broken-beside");
    let so = adapter(&d);
    let p = |n: &str| d.join(n).to_str().unwrap().to_string();
    let (pool, queries, truth) = (p("pool.bin"), p("queries.bin"), p("truth.bin"));
    vectors(Path::new(&pool), 2500, 1);
    vectors(Path::new(&queries), 5000, 2);
    let stream = [
        "--n", "600", "--ops", "2000", "--mix", "write", "--metric", "l2",
    ];
    let out = bakeoff(
        &[
            &[
                "gen",
                "--pool",
                &pool,
                "--queries",
                &queries,
                "--out",
                &truth,
            ],
            &stream[..],
        ]
        .concat(),
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let run_with = |fault: &str, searchers: &str| -> serde_json::Value {
        let params = format!("{{\"fault\":\"{fault}\"}}");
        let result = p(&format!("{fault}-{searchers}.jsonl"));
        let out = bakeoff(
            &[
                &[
                    "beside",
                    "--adapter",
                    &so,
                    "--pool",
                    &pool,
                    "--queries",
                    &queries,
                    "--truth",
                    &truth,
                    "--work",
                    d.to_str().unwrap(),
                    "--out",
                    &result,
                    "--params",
                    &params,
                    "--rate",
                    "2000",
                    "--tune-queries",
                    "10",
                    "--effort",
                    "1",
                    "--search-threads",
                    searchers.trim_end_matches('k'),
                    "--extra-keys",
                    if searchers == "1k" { "1" } else { "0" },
                ],
                &stream[..],
            ]
            .concat(),
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_str(&std::fs::read_to_string(result).unwrap()).unwrap()
    };
    let run = |fault: &str| run_with(fault, "1");
    let sound = run("none");
    assert_eq!(sound["violations_deleted_returned"], 0);
    assert_eq!(sound["probe_not_found"], 0);
    assert_eq!(sound["recall_min"], 1.0);
    assert_eq!(sound["lock"], "none");
    assert_eq!(sound["checkpoints"].as_array().unwrap().len(), 11);
    assert!(sound["search_beside"]["n"].as_u64().unwrap() > 0);
    let n = |v: &serde_json::Value| v["n"].as_u64().unwrap();
    assert_eq!(
        n(&sound["search_beside"]) + n(&sound["search_beside_tail"]),
        n(&sound["search_quiet"])
    );
    // several searching threads: each runs the whole list, and the run records what one thread has no use for
    let four = run_with("none", "4");
    assert_eq!(four["search_threads"], 4);
    assert_eq!(four["search_lock"], "none");
    assert_eq!(n(&four["search_quiet"]), 4 * n(&sound["search_quiet"]));
    assert_eq!(
        n(&four["search_beside"]) + n(&four["search_beside_tail"]),
        n(&four["search_quiet"])
    );
    assert_eq!(four["writes_done"], sound["writes_done"]);
    assert_eq!(four["violations_deleted_returned"], 0);
    assert_eq!(four["recall_min"], 1.0);
    for key in [
        "write_behind_beside",
        "write_behind_alone",
        "lock_wait_s",
        "cpu_s",
    ] {
        assert!(four[key].is_object(), "{key}");
        assert!(sound[key].is_null(), "{key}");
    }
    assert!(sound["search_threads"].is_null() && sound["search_lock"].is_null());
    assert!(
        run_with("deleted", "4")["violations_deleted_returned"]
            .as_u64()
            .unwrap()
            > 0
    );
    // one thread, with the same columns asked for
    let keys = run_with("none", "1k");
    assert!(keys["cpu_s"].is_object() && keys["write_behind_beside"].is_object());
    assert_eq!(keys["search_threads"], 1);
    // writes that take longer than their schedule: the searches end first, and the writes go on by themselves
    let slow = run("slow_writes");
    let share = |v: &serde_json::Value, side: &str| v["overlap"][side].as_f64().unwrap();
    assert!(share(&slow, "write") < 0.6, "{}", slow["overlap"]);
    assert!(share(&slow, "search") > 0.9, "{}", slow["overlap"]);
    assert_eq!(
        n(&slow["write_beside"]["all"])
            + n(&slow["write_beside_tail"]["all"])
            + n(&slow["write_alone"]["all"]),
        slow["writes_done"].as_u64().unwrap()
    );
    // writes that hold the adapter's lock: the searches queue up behind them, many start only when the writes are over. They were due
    // while the writes ran, so they count, and their wait shows
    let queued = run("locking_writes");
    assert_eq!(
        n(&queued["search_beside"]),
        n(&queued["search_quiet"]),
        "{}",
        queued["overlap"]
    );
    assert_eq!(n(&queued["search_beside_tail"]), 0);
    let p99 = |v: &serde_json::Value| v["sched_p99_us"].as_u64().unwrap();
    assert!(
        p99(&queued["search_beside"]) > 100_000,
        "{}",
        queued["search_beside"]
    );
    assert!(
        run("deleted")["violations_deleted_returned"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(run("lost_new")["probe_not_found"].as_u64().unwrap() > 0);
}

#[test]
fn another_users_row_is_caught_by_conformance_and_counted_by_filtered() {
    let d = dir("broken-filtered");
    let so = adapter(&d);
    for (fault, ok) in [("none", true), ("other_user", false)] {
        let params = format!("{{\"fault\":\"{fault}\"}}");
        let out = bakeoff(&[
            "conformance",
            "--adapter",
            &so,
            "--work",
            d.to_str().unwrap(),
            "--params",
            &params,
            "--only",
            "filtered",
        ]);
        let text = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.success(), ok, "{text}");
        assert_eq!(text.contains("of owner"), !ok, "{text}");
    }
    let p = |n: &str| d.join(n).to_str().unwrap().to_string();
    let (pool, queries, truth) = (p("pool.bin"), p("queries.bin"), p("truth.bin"));
    vectors(Path::new(&pool), 4000, 1);
    vectors(Path::new(&queries), 5000, 2);
    let stream = [
        "--n", "2000", "--ops", "1000", "--mix", "even", "--metric", "l2", "--layout", "topic",
    ];
    let out = bakeoff(
        &[
            &[
                "gen",
                "--pool",
                &pool,
                "--queries",
                &queries,
                "--out",
                &truth,
            ],
            &stream[..],
        ]
        .concat(),
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let run = |name: &str, fault: &str, filter: &str| -> serde_json::Value {
        let params = format!("{{\"fault\":\"{fault}\"}}");
        let result = p(&format!("{name}.jsonl"));
        let out = bakeoff(
            &[
                &[
                    "filtered",
                    "--adapter",
                    &so,
                    "--pool",
                    &pool,
                    "--queries",
                    &queries,
                    "--truth",
                    &truth,
                    "--work",
                    d.to_str().unwrap(),
                    "--out",
                    &result,
                    "--params",
                    &params,
                    "--filter",
                    filter,
                    "--rate",
                    "2000",
                    "--tune-queries",
                    "10",
                    "--effort",
                    "1",
                ],
                &stream[..],
            ]
            .concat(),
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_str(&std::fs::read_to_string(result).unwrap()).unwrap()
    };
    // a brute force finds every exact answer, by its own filter and by the driver's
    for filter in ["native", "post"] {
        let r = run(filter, "none", filter);
        assert_eq!(r["violations_other_user_returned"], 0, "{filter}");
        assert_eq!(r["violations_deleted_returned"], 0, "{filter}");
        assert_eq!(r["probe_not_found"], 0, "{filter}");
        let sizes = r["sizes"].as_array().unwrap();
        assert_eq!(sizes.len(), 4);
        for s in sizes {
            // the post-filter asks for twice the rows that hold ten on average, so it may miss some of a topic user
            if filter == "native" {
                assert_eq!(s["recall_min"], 1.0, "{}", s["percent"]);
                assert_eq!(s["returned_fewer_than_ten"], 0, "{}", s["percent"]);
            }
            assert!(s["search"]["n"].as_u64().unwrap() > 0);
            assert_eq!(s["checkpoints"].as_array().unwrap().len(), 11);
        }
    }
    let r = run("other", "other_user", "native");
    assert!(r["violations_other_user_returned"].as_u64().unwrap() > 0);
    assert_eq!(r["meets_limits"], false);
}
