//! What `run` reports, against an adapter whose costs are known (tests/fake_adapter.c): the CPU of the stream without the driver's untimed
//! searches and with the maintenance that is still owed at its end, the second probe, the effort between two grid values, the adapter's own
//! mapped file in its memory, and the vectors a borrowing adapter leaves to its caller. Needs a C compiler (`CC`, default `cc`).
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const DIM: usize = 8;

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn compile(d: &Path, extra: &[&str]) -> String {
    let so = d.join("libbk_fake.so");
    let ok = Command::new(std::env::var("CC").unwrap_or_else(|_| "cc".into()))
        .args(["-O1", "-std=gnu11", "-fPIC", "-shared", "-pthread"])
        .args(extra)
        .arg("-o")
        .arg(&so)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_adapter.c"))
        .arg("-lm")
        .status()
        .unwrap()
        .success();
    assert!(ok, "the fake adapter does not compile");
    so.to_str().unwrap().to_string()
}

fn vectors(path: &Path, n: usize, seed: u64) {
    vectors_of(path, n, seed, DIM);
}

fn vectors_of(path: &Path, n: usize, seed: u64, dim: usize) {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    f.write_all(&(n as u32).to_le_bytes()).unwrap();
    f.write_all(&(dim as u32).to_le_bytes()).unwrap();
    let mut x = seed;
    for _ in 0..n * dim {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        f.write_all(&((x >> 40) as f32 / (1u64 << 24) as f32 - 0.5).to_le_bytes())
            .unwrap();
    }
}

fn bakeoff(args: &[&str]) {
    let out = Command::new(env!("CARGO_BIN_EXE_bakeoff"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `gen` and `run` of 2,000 rows of the write stream at its default length, unpaced.
fn run(d: &Path, so: &str, params: &str) -> Value {
    let p = |x: &str| d.join(x).to_str().unwrap().to_string();
    let (pool, q, truth, out) = (p("pool.bin"), p("q.bin"), p("truth.bin"), p("out.jsonl"));
    vectors(Path::new(&pool), 4000, 1);
    vectors(Path::new(&q), 5000, 2);
    let same = [
        "--pool",
        &pool,
        "--queries",
        &q,
        "--n",
        "2000",
        "--mix",
        "write",
        "--scored-queries",
        "100",
        "--tune-queries",
        "50",
    ];
    bakeoff(&[&["gen"], &same[..], &["--out", &truth]].concat());
    bakeoff(
        &[
            &["run"],
            &same[..],
            &[
                "--truth",
                &truth,
                "--adapter",
                so,
                "--params",
                params,
                "--work",
                d.to_str().unwrap(),
                "--out",
                &out,
                "--rate",
                "0",
                "--late-probe-writes",
                "100",
            ],
        ]
        .concat(),
    );
    serde_json::from_str(std::fs::read_to_string(out).unwrap().trim()).unwrap()
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

#[test]
fn cpu_counts_the_stream_and_the_owed_maintenance_only() {
    let d = dir("measures-cpu");
    let so = compile(&d, &[]);
    let r = run(
        &d,
        &so,
        r#"{"search_us":1000,"maint_us":3000,"need_effort":57}"#,
    );
    // the effort: the grid gives 80, the bisection the first integer within 2 percent above 57
    assert_eq!(f(&r["setting"]), 57.0, "{}", r["sweep"]);
    assert!((f(&r["effort_tune_recall"]) - 1.0).abs() < 1e-9);
    assert_eq!(r["target_met"], true);
    assert_eq!(r["recall_min"], 1.0);
    let searches = f(&r["search"]["n"]);
    let owed = f(&r["update"]["n"]) + f(&r["delete"]["n"]);
    let known = searches * 0.001 + owed * 0.003;
    let ops = f(&r["ops_done"]);
    let cpu = f(&r["cpu_s_per_1000_ops"]) * ops / 1000.0;
    assert!(
        cpu > 0.95 * known && cpu < 1.3 * known + 0.2,
        "{cpu} s against {known} s of known work: {}",
        r["cpu"]
    );
    // ten checkpoints of 300 searches, and a probe for each probed write
    let untimed = 0.001 * (3000.0 + f(&r["probe_checked"]) + f(&r["late_probe_checked"]));
    assert!(
        (f(&r["cpu"]["untimed_s"]) - untimed).abs() < 0.3 * untimed,
        "{}",
        r["cpu"]
    );
    // unpaced, the stream is much shorter than the maintenance it causes: most of it is done after the last operation
    assert!(f(&r["maintain"]["drain"]["cpu_s"]) > 0.3 * owed * 0.003);
    assert_eq!(r["maintain"]["drain"]["complete"], true);
    assert_eq!(r["adapter_stats_end"]["pending"], 0);
    assert!(f(&r["maintain"]["full_cleanups"]) >= 1.0);
    assert!(f(&r["maintain"]["cpu_s"]) > 0.9 * owed * 0.003);
    assert!(f(&r["probe_checked"]) > 0.0 && f(&r["late_probe_checked"]) > 0.0);
    assert_eq!(r["late_probe_not_found"], 0);
    assert_eq!(r["vectors_caller_must_keep_bytes_end"], 0);
}

/// Searches on threads of the library's own, beside maintenance that never stops: the untimed ones are still taken out in full.
#[test]
fn untimed_searches_on_the_librarys_own_threads_are_taken_out_beside_maintenance() {
    let d = dir("measures-own-threads");
    let so = compile(&d, &["-DOWN_THREADS"]);
    let r = run(
        &d,
        &so,
        r#"{"search_us":1000,"maint_us":3000,"pool_search":1}"#,
    );
    let untimed = 0.001 * (3000.0 + f(&r["probe_checked"]) + f(&r["late_probe_checked"]));
    assert!(
        (f(&r["cpu"]["untimed_s"]) - untimed).abs() < 0.3 * untimed,
        "{}",
        r["cpu"]
    );
    assert!(f(&r["cpu"]["untimed_blocks_measured_as_process_less_maintenance_thread"]) > 0.0);
    // the hint follows the stream: the most live rows and 5 percent
    let peak = f(&r["peak_live_rows"]);
    assert_eq!(f(&r["capacity_hint"]), (peak * 1.05).ceil());
    assert!(peak >= f(&r["live_end"]) && peak < 2000.0 + f(&r["add"]["n"]) + 1.0);
    assert_eq!(r["dead_rows_after_drain"], 0);
    assert!(r["dead_rows_at_stream_end"].as_u64().is_some());
}

/// Drops the pages of a file from the page cache (it is written out first, so that they are clean).
fn drop_pages(path: &str) {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn posix_fadvise(fd: i32, offset: i64, len: i64, advice: i32) -> i32;
    }
    const DONTNEED: i32 = 4;
    let file = std::fs::File::open(path).unwrap();
    file.sync_all().unwrap();
    // SAFETY: an open file; 0, 0 is all of it
    assert_eq!(
        unsafe { posix_fadvise(file.as_raw_fd(), 0, 0, DONTNEED) },
        0
    );
}

/// A row of the pool that is on disk only is read before the timer: its major fault is the driver's, and no call has one.
#[test]
fn a_page_fault_of_the_pool_is_not_the_librarys_time() {
    let d = dir("measures-faults");
    let so = compile(&d, &["-DDIM=768"]);
    let p = |x: &str| d.join(x).to_str().unwrap().to_string();
    let (pool, q, truth, out) = (p("pool.bin"), p("q.bin"), p("truth.bin"), p("out.jsonl"));
    vectors_of(Path::new(&pool), 5000, 1, 768);
    vectors_of(Path::new(&q), 5000, 2, 768);
    let same = [
        "--pool",
        &pool,
        "--queries",
        &q,
        "--n",
        "1000",
        "--ops",
        "2000",
        "--min-dead-share",
        "0",
        "--mix",
        "write",
        "--scored-queries",
        "10",
        "--tune-queries",
        "10",
    ];
    bakeoff(&[&["gen"], &same[..], &["--out", &truth]].concat());
    drop_pages(&pool);
    // the initial rows are read back in, as a sequential read of the file leaves them, so that the build does not read ahead into the rows
    // that the stream adds
    {
        use std::io::Read;
        let mut first = vec![0u8; 8 + 1000 * 768 * 4];
        std::fs::File::open(&pool)
            .unwrap()
            .read_exact(&mut first)
            .unwrap();
    }
    bakeoff(
        &[
            &["run"],
            &same[..],
            &[
                "--truth",
                &truth,
                "--adapter",
                &so,
                "--work",
                d.to_str().unwrap(),
                "--out",
                &out,
                "--rate",
                "0",
                "--effort",
                "10",
            ],
        ]
        .concat(),
    );
    let r: Value = serde_json::from_str(std::fs::read_to_string(out).unwrap().trim()).unwrap();
    // the rows are read, not mapped: the pool's pages, dropped or reclaimed, are never in the process's memory
    assert_eq!(
        r["pool_pages"]["in_process_rss"], false,
        "{}",
        r["pool_pages"]
    );
    // 1,000 initial rows of 768 numbers, in a block of the driver's own that the build is given
    assert_eq!(r["mem"]["driver_load_block_kib"], 1000 * 768 * 4 / 1024);
    assert_eq!(r["mem"]["driver_kept_rows_kib"], 0);
    assert_eq!(r["add"]["call_major_faults"], 0, "{}", r["add"]);
    assert_eq!(r["update"]["call_major_faults"], 0, "{}", r["update"]);
    assert_eq!(f(&r["add"]["driver_read"]["n"]), f(&r["add"]["n"]));
}

#[test]
fn memory_the_late_probe_and_the_borrowed_vectors() {
    let d = dir("measures-memory");
    let so = compile(&d, &["-DBORROWS"]);
    let file = d.join("own.map");
    let params = format!(
        "{{\"map_mib\":64,\"map_path\":\"{}\",\"fade_writes\":50}}",
        file.display()
    );
    let r = run(&d, &so, &params);
    let lib = &r["mem"]["library_peak_stream"];
    assert!(f(&lib["file_kib"]) >= 64.0 * 1024.0, "{lib}");
    assert!(f(&lib["total_kib"]) >= 64.0 * 1024.0, "{lib}");
    assert!(
        f(&r["mem"]["library_peak_load"]["total_kib"]) < 100.0 * 1024.0,
        "{}",
        r["mem"]
    );
    // a row that fades 50 writes after its write is found at once and lost 100 writes later
    assert_eq!(r["probe_not_found"], 0);
    assert!(f(&r["late_probe_checked"]) > 0.0);
    assert_eq!(r["late_probe_not_found"], r["late_probe_checked"]);
    assert_eq!(
        f(&r["vectors_caller_must_keep_bytes_after_load"]),
        (2000 * DIM * 4) as f64
    );
    assert_eq!(
        f(&r["vectors_caller_must_keep_bytes_end"]),
        f(&r["live_end"]) * (DIM * 4) as f64
    );
}

/// A checkpoint's searches are timed after the maintenance call that was running has ended, and not beside it.
#[test]
fn a_checkpoint_waits_for_the_running_maintenance_call() {
    let d = dir("measures-quiet");
    let so = compile(&d, &[]);
    // unpaced: maintenance is owed all the time, so a call is running when a checkpoint comes
    let r = run(
        &d,
        &so,
        r#"{"search_us":100,"maint_sleep_us":30000,"busy_search_us":20000}"#,
    );
    let ck = r["checkpoints"].as_array().unwrap();
    assert_eq!(ck.len(), 11);
    for c in ck {
        assert_eq!(c["quiet_wait_ended"], true, "{c}");
        assert!(f(&c["idle_p99_us"]) < 10_000.0, "{c}");
    }
    assert!(ck.iter().any(|c| f(&c["quiet_wait_s"]) > 0.001), "{ck:?}");
    let waited: f64 = ck[1..].iter().map(|c| f(&c["quiet_wait_s"])).sum();
    assert!(
        (f(&r["maintain"]["checkpoint_wait_s"]) - waited).abs() < 1e-6,
        "{}",
        r["maintain"]
    );
}

/// The flush inside a build is apart from the load time, and the search time at equal recall is taken at the end.
#[test]
fn the_flush_is_not_load_time_and_equal_recall_is_measured_at_the_end() {
    let d = dir("measures-flush");
    let so = compile(&d, &[]);
    let r = run(
        &d,
        &so,
        r#"{"search_us":100,"flush_us":1500000,"need_effort":57}"#,
    );
    assert_eq!(r["result_version"], 3);
    assert_eq!(r["truth"]["version"], 2);
    assert!((f(&r["load_flush_s"]) - 1.5).abs() < 1e-9);
    assert!(f(&r["load_wall_s"]) >= 1.5);
    assert!(f(&r["load_s"]) < 1.0, "{}", r["load_s"]);
    let e = &r["equal_recall_end"];
    assert_eq!(e["effort"], 57.0, "{e}");
    assert_eq!(e["used"]["effort"], 57.0);
    assert!(
        f(&e["lo"]["effort"]) < 57.0 && f(&e["lo"]["recall"]) < 0.97,
        "{e}"
    );
    let (lo, hi, at) = (&e["lo"], &e["hi"], f(&e["p50_us_at_target"]));
    let (a, b) = (f(&lo["p50_us"]), f(&hi["p50_us"]));
    assert!(at >= a.min(b) - 1.0 && at <= a.max(b) + 1.0, "{e}");
    for k in ["library_end", "library_end_trimmed"] {
        assert!(r["mem"][k]["total_kib"].as_u64().is_some(), "{}", r["mem"]);
    }
    assert!(
        r["checkpoints"][10]["library"]["anon_kib"]
            .as_u64()
            .is_some()
    );
    assert!(r["pool_pages"]["major_faults_run"].as_u64().is_some());
    assert!(r["maintain"]["idle_polls"].as_u64().unwrap() > 0);
    assert!(r["disk_io"]["tune"]["write_bytes"].as_u64().is_some());
    // `gen` left the tuning queries' answers beside the truth file
    assert_eq!(r["tune_truth_from_file"], true);
    assert!(r["mem"]["driver_peak_before_open_kib"].as_u64().is_some());
    assert!(d.join("truth.bin.tune").is_file());
}

/// A peak that lasts 2 ms is in the figure, the driver's own threads are not in the CPU, and a library without files says so.
#[test]
fn short_peaks_idle_polls_and_no_files() {
    let d = dir("measures-peaks");
    let so = compile(&d, &[]);
    let r = run(
        &d,
        &so,
        r#"{"search_us":300,"spike_mib":50,"idle_poll_us":200}"#,
    );
    let load = &r["mem"]["library_peak_load"];
    assert!(f(&load["total_kib"]) >= 50.0 * 1024.0, "{load}");
    for (phase, over) in r["mem"]["sampled_over_hwm_kib"].as_object().unwrap() {
        assert!(f(over) <= 8192.0, "{phase}: {}", r["mem"]);
    }
    let c = &r["cpu"];
    assert_eq!(c["idle_polls_taken_out"], true, "{c}");
    assert!(
        f(&c["idle_polls_s"]) > 0.0 && f(&c["sampler_thread_s"]) > 0.0,
        "{c}"
    );
    let cpu = f(&r["cpu_s_per_1000_ops"]) * f(&r["ops_done"]) / 1000.0;
    let own = f(&c["stream_s"])
        - f(&c["untimed_s"])
        - f(&c["driver_reads_s"])
        - f(&c["sampler_thread_s"])
        - f(&c["idle_polls_s"])
        + f(&c["drain_s"])
        - f(&c["drain_sampler_thread_s"]);
    assert!((cpu - own).abs() < 0.01, "{cpu} against {own}: {c}");
    assert!(
        r["live_files"]["peak_bytes_sampled"].is_null(),
        "{}",
        r["live_files"]
    );
    assert!(r["live_files"]["reason"].as_str().is_some());
    assert!(f(&r["open_s"]) >= 0.0 && f(&r["load_cpu_s"]) >= 0.0);
}

#[test]
fn the_librarys_live_files_are_counted() {
    let d = dir("measures-live");
    let so = compile(&d, &[]);
    let r = run(&d, &so, r#"{"live_mib":8}"#);
    let l = &r["live_files"];
    assert!(f(&l["end_bytes"]) >= 8.0 * 1048576.0, "{l}");
    assert!(f(&l["peak_bytes_sampled"]) >= f(&l["end_bytes"]), "{l}");
}

/// The initial rows read a block at a time give the same index, from a block of that size.
#[test]
fn the_load_reads_a_block_at_a_time() {
    let d = dir("measures-blocks");
    let so = compile(&d, &[]);
    let p = |x: &str| d.join(x).to_str().unwrap().to_string();
    let (pool, q, truth, out) = (p("pool.bin"), p("q.bin"), p("truth.bin"), p("out.jsonl"));
    vectors(Path::new(&pool), 4000, 1);
    vectors(Path::new(&q), 5000, 2);
    let same = [
        "--pool",
        &pool,
        "--queries",
        &q,
        "--n",
        "2000",
        "--mix",
        "write",
        "--scored-queries",
        "100",
        "--tune-queries",
        "50",
    ];
    bakeoff(
        &[
            &["gen"],
            &same[..],
            &["--exact-threads", "3", "--out", &truth],
        ]
        .concat(),
    );
    bakeoff(
        &[
            &["run"],
            &same[..],
            &[
                "--truth",
                &truth,
                "--adapter",
                &so,
                "--work",
                d.to_str().unwrap(),
                "--out",
                &out,
                "--rate",
                "0",
                "--load-block",
                "600",
            ],
        ]
        .concat(),
    );
    let r: Value = serde_json::from_str(std::fs::read_to_string(out).unwrap().trim()).unwrap();
    assert_eq!(r["recall_min"], 1.0);
    assert_eq!(r["mem"]["load_block_rows"], 600);
    assert!(r["load_driver_read_bytes"].as_u64().unwrap() > 0, "{r}");
    assert_eq!(
        r["mem"]["driver_load_block_kib"],
        (600 * DIM * 4).div_ceil(4096) * 4
    );
}

/// New rows from deleted ones: the driver reads the rows that return with the answers computed for them.
#[test]
fn a_reused_aging_stream_runs_from_reads_of_the_pool() {
    let d = dir("measures-reuse");
    let so = compile(&d, &[]);
    let p = |x: &str| d.join(x).to_str().unwrap().to_string();
    let (src, pool, q, truth, out, live) = (
        p("src.bin"),
        p("pool.bin"),
        p("q.bin"),
        p("truth.bin"),
        p("out.jsonl"),
        p("live"),
    );
    vectors(Path::new(&src), 12000, 1);
    vectors(Path::new(&q), 5000, 2);
    let stream = [
        "--n",
        "2000",
        "--ops",
        "20000",
        "--settle-ops",
        "500",
        "--seed",
        "3",
        "--reuse-after",
        "200",
    ];
    bakeoff(&[&["aging-pool", "--pool", &src, "--out", &pool], &stream[..]].concat());
    let same = [
        "--pool",
        &pool,
        "--queries",
        &q,
        "--mix",
        "aging",
        "--scored-queries",
        "100",
        "--tune-queries",
        "50",
    ];
    bakeoff(
        &[
            &["gen"],
            &same[..],
            &stream[..],
            &["--exact-threads", "2", "--out", &truth],
        ]
        .concat(),
    );
    bakeoff(
        &[
            &["run"],
            &same[..],
            &[
                "--n",
                "2000",
                "--ops",
                "20000",
                "--seed",
                "3",
                "--truth",
                &truth,
                "--adapter",
                &so,
                "--work",
                d.to_str().unwrap(),
                "--out",
                &out,
                "--rate",
                "0",
                "--load-block",
                "500",
                "--exact-threads",
                "2",
                "--live-rows-dir",
                &live,
            ],
        ]
        .concat(),
    );
    let r: Value = serde_json::from_str(std::fs::read_to_string(out).unwrap().trim()).unwrap();
    assert_eq!(r["aging"]["new_rows_source"], "reused", "{}", r["aging"]);
    assert!(f(&r["aging"]["rows_returned"]) > 0.0);
    assert_eq!(r["recall_min"], 1.0, "{}", r["checkpoints"]);
    assert_eq!(r["equal_recall_end"]["recall"], 1.0);
    assert!(
        f(&r["aging"]["fresh_recall"]) > 0.999,
        "{}",
        r["aging"]["fresh_control"]
    );
}
