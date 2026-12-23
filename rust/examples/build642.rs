//! The Rust form of the construction precision screen S46 (issue #642, `docs/SCREEN-IDEAS.md`, "The construction precision screen"). It reads the
//! data of the Java screen `BuildPrecisionScreen` (a directory of `RealData`: `meta.properties`, `vectors.f32`, `queries.f32`), cuts the vectors to
//! `--dim` and makes them unit vectors again, puts the rows in the order that the Java screen draws from the seed, builds one sealed graph of
//! `--rows` rows with `BuildPrecision` `--arm` (`fp32`, `fp16`, `sq8`, `sq8sym`, and `rabitq1`, `rabitq2`, `rabitq4`, which walk on RaBitQ codes (issue #74, screen S47)), adding the rows one after another in one thread, and searches it at
//! every `ef` of the grid (SQ8 walk, fp32 rerank, the same for every arm). The recall@10 is against an exact scan. It writes `arm.tsv` and
//! `curve.tsv` to `--out`, in the columns of the Java screen, with the columns `arch`, `kernel` (the kernel that ran) and `cpu` after them;
//! `results/642/report.py` judges them.
//!
//! ```text
//! cargo build --release --locked --example build642
//! build642 --arm fp32 --data DIR --dim 768 --name dbpedia768 --rows 100000 --queries 1000 --seed 1 --out OUT/fp32
//! ```
//!
//! Screen S48 (issue #779, `graph.sq8Centered`) adds arms that keep the graph of `fp32` or `sq8sym` and change the codes: `fp32-centered`,
//! `fp32-only` (`graph.sq8Only`), `fp32-only-centered`, and `sq8sym-centered`. With `--s33 1` the grid of `ef` goes to 3200 and each arm also
//! writes `s33.tsv` (recall, code distances per query, and the largest difference of a returned score from the exact one), which
//! `research/779-sq8-mean/report_screen.py` judges as screen S33 did (issue #562).
//!
//! The environment variable `TIERVEC_QUANT_KERNEL=portable` makes the `fp16` and `sq8sym` arms run their portable forms (`arm.tsv` says so).

// Unix only (`/proc`), and not under loom or shuttle, which replace the primitives of the library.
#[cfg(all(unix, not(any(loom, shuttle))))]
fn main() -> std::process::ExitCode {
    driver::main()
}

#[cfg(not(all(unix, not(any(loom, shuttle)))))]
fn main() {}

#[cfg(all(unix, not(any(loom, shuttle))))]
mod driver {
    use std::collections::{HashMap, HashSet};
    use std::fs;
    use std::path::Path;
    use std::process::ExitCode;
    use std::time::Instant;

    use tiervec::{
        BuildPrecision, Config, Metric, Quant, Scratch, SearchParams, SumOrder, TieredIndex,
        build_kernel_name, rabitq_kernel_name,
    };

    const K: usize = 10;
    const GRID: [usize; 13] = [10, 20, 30, 40, 60, 80, 100, 140, 200, 280, 400, 560, 800];
    /// the further `ef` of screen S33 (`--s33 1`)
    const GRID_S33: [usize; 4] = [1100, 1600, 2200, 3200];

    pub fn main() -> ExitCode {
        match run() {
            Ok(code) => code,
            Err(e) => {
                eprintln!("build642: {e}");
                ExitCode::FAILURE
            }
        }
    }

    type Res<T> = Result<T, String>;

    fn e<T: std::fmt::Display>(x: T) -> String {
        x.to_string()
    }

    /// `java.util.Random`, for the order of the rows: the same draw as the Java screen
    struct JavaRandom(u64);

    impl JavaRandom {
        fn new(seed: i64) -> Self {
            JavaRandom((seed as u64 ^ 0x5DEE_CE66D) & ((1 << 48) - 1))
        }

        fn next(&mut self, bits: u32) -> i32 {
            self.0 = (self.0.wrapping_mul(0x5DEE_CE66D).wrapping_add(0xB)) & ((1 << 48) - 1);
            (self.0 >> (48 - bits)) as i32
        }

        fn next_int(&mut self, bound: i32) -> i32 {
            let mut r = self.next(31);
            let m = bound - 1;
            if bound & m == 0 {
                return ((i64::from(bound) * i64::from(r)) >> 31) as i32;
            }
            let mut u = r;
            loop {
                r = u % bound;
                if u.wrapping_sub(r).wrapping_add(m) >= 0 {
                    return r;
                }
                u = self.next(31);
            }
        }
    }

    fn unit(v: &mut [f32]) {
        let mut nn = 0.0f64;
        for &x in v.iter() {
            nn += f64::from(x) * f64::from(x);
        }
        if nn > 0.0 {
            let inv = (1.0 / nn.sqrt()) as f32;
            v.iter_mut().for_each(|x| *x *= inv);
        }
    }

    /// the first `count` rows of a file of `data_dim` floats per row, each cut to `dim` and made a unit vector again; one row is read at a time, so
    /// the peak is the cut rows and not the whole file (a million rows of 1,536 floats are 6 GB)
    fn read_rows(path: &Path, count: usize, data_dim: usize, dim: usize) -> Res<Vec<Vec<f32>>> {
        use std::io::Read;
        let file = fs::File::open(path).map_err(|x| format!("{}: {x}", path.display()))?;
        let mut reader = std::io::BufReader::with_capacity(1 << 20, file);
        let mut raw = vec![0u8; data_dim * 4];
        let mut rows = Vec::with_capacity(count);
        for _ in 0..count {
            reader
                .read_exact(&mut raw)
                .map_err(|_| format!("{} holds fewer than {count} vectors", path.display()))?;
            let mut v: Vec<f32> = raw[..dim * 4]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            unit(&mut v);
            rows.push(v);
        }
        Ok(rows)
    }

    /// the dimension that `--dim` and a label ending in digits ask for (0: none)
    fn wanted_dim(dim: usize, name: &str) -> Res<usize> {
        let digits: String = name
            .chars()
            .rev()
            .take_while(char::is_ascii_digit)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let label: usize = digits.parse().unwrap_or(0);
        if dim != 0 && label != 0 && dim != label {
            return Err(format!("--dim {dim} does not match the label {name}"));
        }
        Ok(if dim != 0 { dim } else { label })
    }

    fn status(key: &str) -> i64 {
        fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|t| {
                t.lines()
                    .find_map(|l| l.strip_prefix(key))
                    .and_then(|v| v.split_whitespace().next())
                    .and_then(|v| v.parse::<i64>().ok())
            })
            .map_or(-1, |kib| kib * 1024)
    }

    /// the model of the CPU as the kernel names it, with tabs and newlines removed
    fn cpu_model() -> String {
        let text = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        let field = |names: &[&str]| {
            text.lines().find_map(|l| {
                let (k, v) = l.split_once(':')?;
                names.contains(&k.trim()).then(|| v.trim().to_string())
            })
        };
        let model = field(&["model name", "Model name", "Model"]).unwrap_or_else(|| {
            // an Arm CPU names no model: its implementer and part say which core it is
            let (i, p) = (
                field(&["CPU implementer"]).unwrap_or_default(),
                field(&["CPU part"]).unwrap_or_default(),
            );
            format!("{} implementer {i} part {p}", std::env::consts::ARCH)
        });
        model.replace(['\t', '\n', '\r'], " ")
    }

    fn f(x: f64, digits: usize) -> String {
        format!("{x:.digits$}")
    }

    fn run() -> Res<ExitCode> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut o: HashMap<String, String> = [
            ("arm", ""),
            ("data", ""),
            ("rows", "100000"),
            ("queries", "1000"),
            ("seed", "1"),
            ("dim", "0"),
            ("name", ""),
            ("out", "target/build-precision/out"),
            ("s33", "0"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let mut i = 0;
        while i < args.len() {
            let k = args[i].strip_prefix("--").unwrap_or("");
            if !o.contains_key(k) || i + 1 >= args.len() {
                return Err(format!("unknown option or missing value: {}", args[i]));
            }
            o.insert(k.to_string(), args[i + 1].clone());
            i += 2;
        }
        let name = o["arm"].as_str();
        let s33 = o["s33"] == "1";
        // the arms of screen S48: the graph of the arm before the suffix, with other codes
        let (graph_arm, centered) = match name.strip_suffix("-centered") {
            Some(a) => (a, true),
            None => (name, false),
        };
        let (graph_arm, only) = match graph_arm.strip_suffix("-only") {
            Some(a) => (a, true),
            None => (graph_arm, false),
        };
        // the arms rabitq1, rabitq2 and rabitq4 (screen S47, issue #74) build from fp32 and walk on RaBitQ codes of that many bits instead of SQ8
        let rabitq_bits: u8 = match graph_arm {
            "rabitq1" => 1,
            "rabitq2" => 2,
            "rabitq4" => 4,
            _ => 0,
        };
        let precision = match graph_arm {
            "rabitq1" | "rabitq2" | "rabitq4" => BuildPrecision::Fp32,
            "fp32" => BuildPrecision::Fp32,
            "fp16" => BuildPrecision::Fp16,
            "sq8" => BuildPrecision::Sq8,
            "sq8sym" => BuildPrecision::Sq8Sym,
            _ => {
                eprintln!(
                    "--arm is fp32, fp16, sq8, sq8sym, rabitq1, rabitq2, or rabitq4, with -only and -centered as in screen S48"
                );
                return Ok(ExitCode::from(2));
            }
        };
        let rows: usize = o["rows"].parse().map_err(e)?;
        let nq: usize = o["queries"].parse().map_err(e)?;
        let seed: i64 = o["seed"].parse().map_err(e)?;
        let wanted = match wanted_dim(o["dim"].parse().map_err(e)?, &o["name"]) {
            Ok(w) => w,
            Err(m) => {
                eprintln!("{m}");
                return Ok(ExitCode::from(2));
            }
        };

        let dir = Path::new(&o["data"]);
        let meta: HashMap<String, String> = fs::read_to_string(dir.join("meta.properties"))
            .map_err(e)?
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        let data_dim: usize = meta
            .get("dim")
            .ok_or("meta.properties has no dim")?
            .parse()
            .map_err(e)?;
        if meta.get("metric").is_some_and(|m| m != "cosine") {
            return Err("this screen reads unit vectors for the cosine".into());
        }
        if wanted > data_dim {
            return Err(format!(
                "the data has {data_dim} dimensions, {wanted} asked"
            ));
        }
        let dim = if wanted != 0 { wanted } else { data_dim };
        let mut base = read_rows(&dir.join("vectors.f32"), rows, data_dim, dim)?;
        let asked = read_rows(&dir.join("queries.f32"), nq, data_dim, dim)?;
        // the order of the rows depends on the seed only, so the arms add the same rows in the same order
        let mut random = JavaRandom::new(seed * 7919 + 1);
        for i in (1..rows).rev() {
            let j = random.next_int(i as i32 + 1) as usize;
            base.swap(i, j);
        }
        println!("DATA rows={rows} dim={dim} queries={nq} arm={name} seed={seed}");

        // the truth: an exact scan in fp32 (not timed)
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let mut truth: Vec<Vec<i64>> = vec![Vec::new(); nq];
        std::thread::scope(|s| {
            let per = nq.div_ceil(threads).max(1);
            for (chunk, qs) in truth.chunks_mut(per).zip(asked.chunks(per)) {
                let base = &base;
                s.spawn(move || {
                    for (slot, q) in chunk.iter_mut().zip(qs) {
                        let mut best: Vec<(f32, i64)> = Vec::with_capacity(K + 1);
                        for (r, v) in base.iter().enumerate() {
                            let d: f32 = q.iter().zip(v).map(|(a, b)| a * b).sum();
                            if best.len() < K || d > best[K - 1].0 {
                                let at = best.partition_point(|&(x, _)| x >= d);
                                best.insert(at, (d, r as i64));
                                best.truncate(K);
                            }
                        }
                        *slot = best.into_iter().map(|(_, r)| r).collect();
                    }
                });
            }
        });

        // one tier that holds every row in its tail until `seal_now`, and one thread for the build
        let mut cfg = Config::defaults();
        cfg.tail_limit = (rows + 1).max(1_000_000) as u32;
        cfg.tail_age_ms = 0;
        cfg.small_limit = 0;
        cfg.max_segments = 100;
        cfg.merge_rate_per_sec = 0;
        cfg.tail_quant = Some(Quant::None);
        cfg.build_threads = 1;
        cfg.graph.sq8 = rabitq_bits == 0;
        cfg.graph.rabitq_bits = rabitq_bits;
        cfg.graph.build_precision = Some(precision);
        cfg.graph.sq8_only = only;
        cfg.graph.sq8_centered = Some(centered);

        let _ = fs::write("/proc/self/clear_refs", "5"); // the peak of the resident set starts here
        let before = status("VmRSS:");
        let t0 = Instant::now();
        let tier = TieredIndex::create(dim, Metric::Cosine, cfg).map_err(e)?;
        for (id, v) in base.iter().enumerate() {
            tier.add(id as i64, v).map_err(e)?;
        }
        tier.seal_now().map_err(e)?;
        let build_seconds = t0.elapsed().as_secs_f64();
        let (after, peak) = (status("VmRSS:") - before, status("VmHWM:"));
        if tier.len() != rows || tier.segment_count() != 1 || tier.pending_tail() != 0 {
            return Err(format!(
                "the tier holds {} rows in {} segments, {} in its tail",
                tier.len(),
                tier.segment_count(),
                tier.pending_tail()
            ));
        }

        // bytes of one vector in the arrays that construction reads, from the layout
        let read_bytes = match precision {
            BuildPrecision::Fp32 => 4.0 * dim as f64,
            BuildPrecision::Fp16 => 2.0 * dim as f64,
            BuildPrecision::Sq8 => dim as f64 + 12.0,
            // the codes with base, delta, and norm, and the sum of the codes (an i32)
            BuildPrecision::Sq8Sym => dim as f64 + 16.0,
        };
        // a RaBitQ arm names the kernel of its walk (the construction reads fp32 whatever the arm)
        let kernel = if rabitq_bits == 0 {
            build_kernel_name(precision, SumOrder::jvm_default())
        } else {
            format!("rabitq-{}", rabitq_kernel_name())
        };
        let cpu = cpu_model();
        let mut arm = vec![
            "arm\trows\tdim\tseed\tbuildSeconds\tconstructionReadBytesPerVector\theapAfterBuild\theapPeakDuringBuild\tname\tarch\tkernel\tcpu".to_string(),
        ];
        arm.push(
            [
                name.to_string(),
                rows.to_string(),
                dim.to_string(),
                seed.to_string(),
                f(build_seconds, 2),
                f(read_bytes, 1),
                after.to_string(),
                peak.to_string(),
                o["name"].clone(),
                std::env::consts::ARCH.to_string(),
                kernel.clone(),
                cpu.clone(),
            ]
            .join("\t"),
        );
        let mut curve = vec!["arm\tef\trecall".to_string()];
        let mut scratch = Scratch::new();
        let mut screen =
            vec!["arm\tef\trecall\tcodeDistances\tfp32Distances\tlargestScoreError".to_string()];
        let grid = GRID.into_iter().chain(GRID_S33.into_iter().filter(|_| s33));
        for ef in grid {
            let p = SearchParams::new(K, ef).compact_ef(ef);
            let mut sum = 0.0f64;
            let (work, mut fp32, mut worst) = (scratch.distance_work(), 0u64, 0.0f64);
            for (q, t) in asked.iter().zip(&truth) {
                let hits = tier.search(q, &p, &mut scratch).map_err(e)?;
                fp32 += scratch.fp32_reads();
                for h in &hits {
                    let exact: f64 = q
                        .iter()
                        .zip(&base[h.id as usize])
                        .map(|(&a, &b)| f64::from(a) * f64::from(b))
                        .sum();
                    worst = worst.max((f64::from(h.score) - exact).abs());
                }
                let want: HashSet<i64> = t.iter().copied().collect();
                let hit = hits.iter().filter(|h| want.contains(&h.id)).count();
                sum += hit as f64 / K as f64;
            }
            curve.push(format!("{name}\t{ef}\t{}", f(sum / nq as f64, 5)));
            screen.push(format!(
                "{name}\t{ef}\t{}\t{}\t{}\t{}",
                f(sum / nq as f64, 5),
                f(
                    (scratch.distance_work() - work - fp32) as f64 / nq as f64,
                    2
                ),
                f(fp32 as f64 / nq as f64, 2),
                f(worst, 6)
            ));
            println!(
                "RECALL arm={name} ef={ef} recall@10={}",
                f(sum / nq as f64, 5)
            );
        }
        println!(
            "BUILD arm={name} seconds={} readBytesPerVector={} rssAfter={after} peakRss={peak} kernel={kernel} cpu={cpu}",
            f(build_seconds, 2),
            f(read_bytes, 1)
        );
        let out = Path::new(&o["out"]);
        fs::create_dir_all(out).map_err(e)?;
        fs::write(out.join("arm.tsv"), arm.join("\n") + "\n").map_err(e)?;
        fs::write(out.join("curve.tsv"), curve.join("\n") + "\n").map_err(e)?;
        if s33 {
            fs::write(out.join("s33.tsv"), screen.join("\n") + "\n").map_err(e)?;
        }
        Ok(ExitCode::SUCCESS)
    }
}
