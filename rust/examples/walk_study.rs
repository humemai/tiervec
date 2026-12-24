//! Where the time of a walk goes (tiervec#752, a research tool, not for the library).
//!
//! `walk_study build --data DIR --dir INDEX [--hold H] [--tiers-dir INDEX2]`: `DIR` holds `base.bin` and `q.bin` (two u32, then the rows in
//! fp32; the rows are counted by the length of the file) and `gt.bin` (two u32, then 10 ids a query as u32; `run --gt NAME` takes another, for a graph
//! that holds only part of the rows). The graph holds all rows but
//! the last `H`; `INDEX` is that one sealed graph without a tail. With `--tiers-dir`, the held rows are then added: all but the last 2,000
//! are sealed into a second graph, and 2,000 stay in the tail.
//! `walk_study run --data DIR --dir INDEX [--efs a,b] [--rounds R] [--sealed-only]`: recall@10, the median CPU time of a query, and, with
//! `--features walk-count`, the counts of a walk on 1-bit records
//! (a walk on the 8-bit codes counts only its upper layers). With `PERF_CTL` naming the control fifo of `perf stat`, only the searches are counted.
use std::collections::BTreeMap;
use std::io::{Read, Write};

use tiervec::{BuildPrecision, Config, Freshness, Metric, Scratch, TieredIndex};

fn arg(name: &str, default: &str) -> String {
    let mut a = std::env::args().skip_while(|a| a != name);
    a.nth(1).unwrap_or_else(|| default.to_string())
}

/// the rows of a data file, read one by one, and their dimension
fn rows(file: &str) -> (impl Iterator<Item = Vec<f32>> + use<>, usize, usize) {
    let f = std::fs::File::open(file).unwrap_or_else(|e| panic!("{file}: {e}"));
    let len = f.metadata().unwrap().len() as usize;
    let mut r = std::io::BufReader::with_capacity(1 << 20, f);
    let mut h = [0u8; 8];
    r.read_exact(&mut h).unwrap();
    let dim = u32::from_le_bytes(h[4..8].try_into().unwrap()) as usize;
    let n = (len - 8) / (4 * dim);
    let mut buf = vec![0u8; 4 * dim];
    let it = (0..n).map(move |_| {
        r.read_exact(&mut buf).unwrap();
        let words = buf.as_chunks::<4>().0.iter();
        words.map(|&x| f32::from_le_bytes(x)).collect()
    });
    (it, n, dim)
}

fn config() -> Config {
    let mut map: BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, v) in [
        ("graph.sq8", "true"),
        ("graph.sq8Only", "true"),
        ("tailLimit", "2000000"),
        ("tailAgeMs", "0"),
        ("buildThreads", "3"),
    ] {
        map.insert(k.to_string(), v.to_string());
    }
    let mut cfg = Config::from_map(map).unwrap();
    // what the graph is built from: `--build-fp32` holds the fp32 rows while it builds
    if std::env::args().any(|a| a == "--build-fp32") {
        cfg.graph.build_precision = Some(BuildPrecision::Fp32);
    }
    cfg
}

/// the CPU time of this thread in microseconds (0 where there is no such clock)
fn cpu_us() -> f64 {
    #[cfg(unix)]
    {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the call writes the one struct that it is given
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
        t.tv_sec as f64 * 1e6 + t.tv_nsec as f64 / 1e3
    }
    #[cfg(not(unix))]
    0.0
}

fn perf(command: &str) {
    if let Ok(path) = std::env::var("PERF_CTL") {
        let mut f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        writeln!(f, "{command}").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn save(t: &TieredIndex, dir: &str, n: usize) {
    // only an index that was saved before is replaced
    let path = std::path::Path::new(dir);
    // `LOCK` alone is not enough: other stores have a file of that name
    let index = path.join("LOCK").exists()
        && std::fs::read_dir(path).is_ok_and(|d| {
            d.flatten().any(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name.starts_with("manifest-") && name.ends_with(".tvm")
            })
        });
    if index {
        std::fs::remove_dir_all(path).unwrap();
    }
    assert!(!path.exists(), "{dir} exists and is not an index");
    t.checkpoint(dir).unwrap();
    eprintln!(
        "{dir}: segments {:?}, tail {}, bytes a row {:.1}",
        t.segments_measured(),
        t.pending_tail(),
        t.bytes_held() as f64 / n as f64
    );
}

fn build() {
    let (mut base, n, dim) = rows(&format!("{}/base.bin", arg("--data", "")));
    let hold: usize = arg("--hold", "0").parse().unwrap();
    let tiers = arg("--tiers-dir", "");
    // the second graph is sealed when 2,000 of the held rows are left for the tail
    assert!(
        hold < n && (tiers.is_empty() || hold > 2_001),
        "--hold must be below the {n} rows, and above 2001 with --tiers-dir"
    );
    let first = n - hold;
    let t = TieredIndex::create(dim, Metric::Cosine, config()).unwrap();
    t.rebuild_from(
        base.by_ref()
            .take(first)
            .enumerate()
            .map(|(i, v)| tiervec::IdVector { id: i as i64, v }),
    )
    .unwrap();
    save(&t, &arg("--dir", "walk-index"), first);
    if !tiers.is_empty() {
        for (i, v) in (first..).zip(base) {
            t.add(i as i64, &v).unwrap();
            if i + 2_001 == n {
                assert!(t.seal_now().unwrap());
            }
        }
        save(&t, &tiers, n);
    }
}

fn run() {
    let data = arg("--data", "");
    let (queries, _, dim) = rows(&format!("{data}/q.bin"));
    let queries: Vec<f32> = queries.flatten().collect();
    let nq = queries.len() / dim;
    let rounds: usize = arg("--rounds", "3").parse().unwrap();
    let efs: Vec<usize> = arg("--efs", "40,80,120,160,192,240,320")
        .split(',')
        .map(|x| x.parse().unwrap())
        .collect();
    let gt = std::fs::read(format!("{data}/{}", arg("--gt", "gt.bin"))).unwrap();
    let ids: Vec<i64> = gt[8..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&x| i64::from(u32::from_le_bytes(x)))
        .collect();
    let truth: &[[i64; 10]] = ids.as_chunks::<10>().0;
    assert_eq!(truth.len(), nq);
    let t = TieredIndex::open(arg("--dir", "walk-index"), config()).unwrap();
    // a tier that was opened makes its 1-bit records in maintenance steps; `--no-records` walks on the 8-bit codes alone
    if !std::env::args().any(|a| a == "--no-records") {
        while let Some(work) = t.maintain_step().unwrap() {
            eprintln!("maintenance: {work:?}");
        }
    }
    eprintln!(
        "segments {}, bytes held {}",
        t.segment_count(),
        t.bytes_held()
    );
    let mut s = Scratch::new();
    let sealed_only = std::env::args().any(|a| a == "--sealed-only");
    println!("ef\trecall\tp50_us\tmean_us\texpanded\test1\tdist8\tupper8");
    // a first pass that is not counted: the records are read and the pages are touched
    for q in queries.chunks_exact(dim) {
        t.search(q, &t.default_params(10), &mut s).unwrap();
    }
    let all = |_: i64| true;
    for &ef in &efs {
        let mut params = t.default_params(10).compact_ef(ef);
        params = params.one_bit_descent(std::env::args().any(|a| a == "--upper1bit"));
        params = params.early_marks(std::env::args().any(|a| a == "--marks"));
        params = params.integer_tail(!std::env::args().any(|a| a == "--tail-float"));
        // `--scan`: no walk, an exact scan on the codes; what the codes alone can reach
        if std::env::args().any(|a| a == "--scan") {
            params = params.filter(&all).walk_first(false).scan_below(1.0);
        }
        if sealed_only {
            params = params.freshness(Freshness::SealedOnly);
        }
        let mut found = 0;
        let mut times = Vec::with_capacity(rounds * nq);
        #[cfg(feature = "walk-count")]
        tiervec::walk_counts::take();
        perf("enable");
        for round in 0..rounds {
            for (q, want) in queries.chunks_exact(dim).zip(truth) {
                let at = cpu_us();
                let hits = t.search(q, &params, &mut s).unwrap();
                times.push(cpu_us() - at);
                if round == 0 {
                    found += hits.iter().filter(|h| want.contains(&h.id)).count();
                }
            }
        }
        perf("disable");
        if ef == efs[0] {
            let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
            for l in rollup
                .lines()
                .filter(|l| l.starts_with("Rss") || l.starts_with("AnonHuge"))
            {
                eprintln!("{l}");
            }
        }
        #[cfg(feature = "walk-count")]
        let counts = tiervec::walk_counts::take().map(|c| c as f64 / (rounds * nq) as f64);
        #[cfg(not(feature = "walk-count"))]
        let counts = [0.0f64; 4];
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        times.sort_by(f64::total_cmp);
        println!(
            "{ef}\t{:.4}\t{:.1}\t{mean:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.1}",
            found as f64 / (10 * nq) as f64,
            times[times.len() / 2],
            counts[0],
            counts[1],
            counts[2],
            counts[3],
        );
    }
}

/// `walk_study ab`: the queries run without and with the switch `--b` in blocks of 100, the two taking turns, and a block takes the other
/// one in the next round (with `--no-records` as in `run`; always with the tail), so that neither reads what the other has just read and both see the same machine. The mean CPU time of a query.
fn ab() {
    let (queries, _, dim) = rows(&format!("{}/q.bin", arg("--data", "")));
    let queries: Vec<f32> = queries.flatten().collect();
    // an even number: each variant then takes every block equally often
    let rounds = arg("--rounds", "10")
        .parse::<usize>()
        .unwrap()
        .next_multiple_of(2);
    let t = TieredIndex::open(arg("--dir", "walk-index"), config()).unwrap();
    if !std::env::args().any(|a| a == "--no-records") {
        while t.maintain_step().unwrap().is_some() {}
    }
    let mut s = Scratch::new();
    // `--layout SPEC`: B is the same index opened with another memory layout (`TV_LAYOUT`)
    let spec = arg("--layout", "none");
    let tb = if spec == "none" {
        None
    } else {
        // SAFETY: no other thread reads the environment
        unsafe { std::env::set_var("TV_LAYOUT", &spec) };
        let tb = TieredIndex::open(arg("--dir-b", "walk-index-b"), config()).unwrap();
        while tb.maintain_step().unwrap().is_some() {}
        Some(tb)
    };
    let tb = tb.as_ref().unwrap_or(&t);
    let gt = std::fs::read(format!("{}/{}", arg("--data", ""), arg("--gt", "gt.bin"))).unwrap();
    let truth: Vec<i64> = gt[8..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&x| i64::from(u32::from_le_bytes(x)))
        .collect();
    println!("ef\ta_mean_us\tb_mean_us\tb_over_a\ta_recall\tb_recall");
    for ef in arg("--efs", "192").split(',') {
        let a = t.default_params(10).compact_ef(ef.parse().unwrap());
        let b = match arg("--b", "same").as_str() {
            "upper1bit" => a.one_bit_descent(true),
            "marks" => a.early_marks(true),
            "tailfloat" => a.integer_tail(false),
            "same" | "marks-off" => a,
            other => panic!("--b {other}"),
        };
        let both = [a, b];
        let (mut sum, mut count) = ([0.0; 2], [0usize; 2]);
        for round in 0..=rounds {
            for (i, block) in queries.chunks(100 * dim).enumerate() {
                let v = (i + round) % 2;
                let at = cpu_us();
                for q in block.chunks_exact(dim) {
                    [&t, tb][v].search(q, &both[v], &mut s).unwrap();
                }
                if round > 0 {
                    sum[v] += cpu_us() - at;
                    count[v] += block.len() / dim;
                }
            }
        }
        let [x, y] = [0, 1].map(|v| sum[v] / count[v] as f64);
        let recall = [0, 1].map(|v| {
            let mut found = 0;
            for (q, want) in queries.chunks_exact(dim).zip(truth.as_chunks::<10>().0) {
                let hits = [&t, tb][v].search(q, &both[v], &mut s).unwrap();
                found += hits.iter().filter(|h| want.contains(&h.id)).count();
            }
            found as f64 / (queries.len() / dim * 10) as f64
        });
        let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
        for l in rollup
            .lines()
            .filter(|l| l.starts_with("Rss") || l.starts_with("AnonHuge"))
        {
            eprintln!("{l}");
        }
        println!(
            "{ef}\t{x:.1}\t{y:.1}\t{:.3}\t{:.4}\t{:.4}",
            y / x,
            recall[0],
            recall[1]
        );
    }
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("build") => build(),
        Some("run") => run(),
        Some("ab") => ab(),
        _ => panic!("build, run or ab"),
    }
}
