//! The Rust driver of the timed comparison of the Rust build with the Java build (issue #639, `research/639-rust-vs-java/PREREG.md`). The Java
//! driver `ai.humem.tiervec.Cmp639` does the same steps in the same order with the same arguments and prints the same JSON lines, so one script
//! (`research/639-rust-vs-java/summarize.py`) reads both. It is not part of the library.
//!
//! ```text
//! cargo build --release --locked --example cmp639
//! cmp639 build  --data BASE.bin --n N --metric l2|cosine --codes fp32|sq8 --layout one|four --threads T --reps R [--label L]
//! cmp639 search --index DIR --queries Q.bin --truth T.bin --nq NQ --metric M --efs 10,20,... [--warm 3] [--ef0 100] [--dump-ef E --dump FILE]
//! cmp639 churn  --index DIR --data BASE.bin --n N --codes C --ops M --seed S --metric M [--label L]
//! ```
//!
//! `build` times the adds, the seal (and for the layout `four`, four seals of a quarter of the rows and one merge), once per rep in one process;
//! rep 0 is the cold one. `search` opens a sealed index directory (written by the Java driver: `--checkpoint`), reports the open and the first
//! query apart, warms, and sweeps the beam. `churn` replays a seeded sequence of adds, replacements and deletes on a copy of the index.

// Unix only (positional reads), and not under loom or shuttle, which replace the primitives of the library and remove the merge worker.
#[cfg(all(unix, not(any(loom, shuttle))))]
fn main() -> std::process::ExitCode {
    driver::main()
}

#[cfg(not(all(unix, not(any(loom, shuttle)))))]
fn main() {}

#[cfg(all(unix, not(any(loom, shuttle))))]
mod driver {
    use std::collections::HashMap;
    use std::fs::{self, File};
    use std::io::Write;
    use std::os::unix::fs::FileExt;
    use std::process::ExitCode;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use tiervec::{
        Config, Metric, Quant, Scratch, SealedIndex, SearchParams, SumOrder, TieredIndex,
    };

    pub fn main() -> ExitCode {
        match run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("cmp639: {e}");
                ExitCode::FAILURE
            }
        }
    }

    type Res<T> = Result<T, String>;

    fn e<T: std::fmt::Display>(x: T) -> String {
        x.to_string()
    }

    fn run() -> Res<()> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let cmd = args
            .first()
            .ok_or("usage: cmp639 build|search|churn --key value ...")?
            .clone();
        let mut o: HashMap<String, String> = HashMap::new();
        let mut i = 1;
        while i < args.len() {
            let k = args[i].strip_prefix("--").ok_or("flags are --name value")?;
            o.insert(
                k.to_string(),
                args.get(i + 1).ok_or("a flag has no value")?.clone(),
            );
            i += 2;
        }
        match cmd.as_str() {
            "build" => build(&o),
            "search" => search(&o),
            "churn" => churn(&o),
            _ => Err("the command is build, search, or churn".into()),
        }
    }

    fn need<'a>(o: &'a HashMap<String, String>, k: &str) -> Res<&'a str> {
        o.get(k)
            .map(|s| s.as_str())
            .ok_or_else(|| format!("--{k} is missing"))
    }

    fn num<T: std::str::FromStr>(o: &HashMap<String, String>, k: &str, d: Option<T>) -> Res<T> {
        match o.get(k) {
            Some(v) => v.parse().map_err(|_| format!("--{k}: not a number: {v}")),
            None => d.ok_or_else(|| format!("--{k} is missing")),
        }
    }

    fn metric_of(s: &str) -> Res<Metric> {
        match s {
            "l2" => Ok(Metric::L2),
            "cosine" => Ok(Metric::Cosine),
            _ => Err("metric is l2 or cosine".into()),
        }
    }

    /// a `.bin` file of the benchmark data: u32 rows, u32 dimension, then float32 rows
    struct Bin {
        f: File,
        n: usize,
        d: usize,
    }

    impl Bin {
        fn open(p: &str) -> Res<Bin> {
            let f = File::open(p).map_err(|x| format!("{p}: {x}"))?;
            let mut h = [0u8; 8];
            f.read_exact_at(&mut h, 0).map_err(e)?;
            let n = u32::from_le_bytes(h[0..4].try_into().unwrap()) as usize;
            let d = u32::from_le_bytes(h[4..8].try_into().unwrap()) as usize;
            Ok(Bin { f, n, d })
        }

        /// rows `from..from + count` (wrapping at the end of the file) into one vector
        fn rows(&self, from: usize, count: usize) -> Res<Vec<f32>> {
            let mut out = Vec::with_capacity(count * self.d);
            let mut buf = vec![0u8; self.d * 4];
            for r in from..from + count {
                self.f
                    .read_exact_at(&mut buf, 8 + ((r % self.n) * self.d * 4) as u64)
                    .map_err(e)?;
                out.extend(
                    buf.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b)),
                );
            }
            Ok(out)
        }
    }

    fn status(key: &str) -> i64 {
        fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|t| {
                t.lines()
                    .find_map(|l| l.strip_prefix(key))
                    .and_then(|v| v.split_whitespace().next())
                    .and_then(|v| v.parse().ok())
            })
            .unwrap_or(-1)
    }

    /// the nearest-rank percentile of a sorted slice
    fn pct(sorted: &[u128], p: f64) -> f64 {
        if sorted.is_empty() {
            return 0.0;
        }
        let rank = ((p / 100.0) * sorted.len() as f64).ceil().max(1.0) as usize;
        sorted[rank.min(sorted.len()) - 1] as f64 / 1000.0
    }

    fn ms(d: Duration) -> f64 {
        d.as_secs_f64() * 1000.0
    }

    /// the settings of a tier that holds all its rows in the tail until `seal_now` (as `Pilot71Prepare` layout `one`), so that the segments are
    /// the ones asked for: the Java driver has the same line
    fn build_config(n: usize, codes: &str, threads: u32) -> Config {
        let mut c = Config::defaults();
        c.tail_limit = (n + 1).max(1_000_000) as u32;
        c.tail_age_ms = 0;
        c.small_limit = 0;
        c.max_segments = 100;
        c.merge_fan = 4;
        c.dead_fraction = 2.0;
        c.merge_rate_per_sec = 0;
        c.hard_tail_factor = 4;
        c.tail_quant = Quant::None;
        c.graph.sq8 = codes == "sq8";
        if threads > 0 {
            c.build_threads = threads;
        }
        c
    }

    fn build(o: &HashMap<String, String>) -> Res<()> {
        let bin = Bin::open(need(o, "data")?)?;
        let n: usize = num(o, "n", None)?;
        let metric = metric_of(need(o, "metric")?)?;
        let (codes, layout) = (need(o, "codes")?, need(o, "layout")?);
        let threads: u32 = num(o, "threads", Some(0))?;
        let reps: usize = num(o, "reps", Some(1))?;
        let label = o.get("label").map(|s| s.as_str()).unwrap_or("");
        let ckpt = o.get("checkpoint");
        let parts = match layout {
            "one" => 1,
            "four" => 4,
            _ => return Err("layout is one or four".into()),
        };
        if !n.is_multiple_of(parts) || n > bin.n {
            return Err("n is not a multiple of the parts, or the file has fewer rows".into());
        }
        let cfg = build_config(n, codes, threads);
        for rep in 0..reps {
            let t = TieredIndex::create(bin.d, metric, cfg.clone()).map_err(e)?;
            let (mut add, mut seal) = (Duration::ZERO, Duration::ZERO);
            let wall = Instant::now();
            for p in 0..parts {
                let per = n / parts;
                let mut done = 0;
                while done < per {
                    let take = (per - done).min(10_000);
                    let rows = bin.rows(p * per + done, take)?; // read before the clock: the file is not what is compared
                    let a = Instant::now();
                    for (j, v) in rows.chunks_exact(bin.d).enumerate() {
                        t.add((p * per + done + j) as i64, v).map_err(e)?;
                    }
                    add += a.elapsed();
                    done += take;
                }
                let a = Instant::now();
                t.seal_now().map_err(e)?; // synchronous: the seal has finished when it returns
                if t.pending_tail() != 0 {
                    return Err("a tail is left after the seal".into());
                }
                seal += a.elapsed();
            }
            let segments_before = t.segment_count();
            let a = Instant::now();
            if parts > 1 {
                t.merge_now().map_err(e)?; // synchronous too
            }
            let merge = a.elapsed();
            let total = wall.elapsed();
            let mut ck = 0.0;
            if rep == 0
                && let Some(dir) = ckpt
            {
                let a = Instant::now();
                t.checkpoint(dir).map_err(e)?;
                ck = ms(a.elapsed());
            }
            println!(
                "{{\"kind\":\"build\",\"impl\":\"rust\",\"label\":\"{label}\",\"n\":{n},\"codes\":\"{codes}\",\"layout\":\"{layout}\",\"threads\":{},\"rep\":{rep},\"add_ms\":{:.1},\"seal_ms\":{:.1},\"merge_ms\":{:.1},\"total_ms\":{:.1},\"segments_before_merge\":{segments_before},\"segments\":{},\"size\":{},\"checkpoint_ms\":{ck:.1}}}",
                cfg.build_threads,
                ms(add),
                ms(seal),
                ms(merge),
                ms(total),
                t.segment_count(),
                t.len()
            );
        }
        Ok(())
    }

    fn read_truth(path: &str, nq: usize, k: usize) -> Res<Vec<Vec<u32>>> {
        let b = fs::read(path).map_err(|x| format!("{path}: {x}"))?;
        let (tq, tk) = (
            u32::from_le_bytes(b[0..4].try_into().unwrap()) as usize,
            u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize,
        );
        if tq < nq || tk < k {
            return Err("the truth file has fewer queries or a smaller k".into());
        }
        Ok((0..nq)
            .map(|q| {
                (0..k)
                    .map(|j| {
                        let at = 8 + (q * tk + j) * 4;
                        u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) - 1 // the truth tool of bench/vec1 writes the row index + 1
                    })
                    .collect()
            })
            .collect())
    }

    fn search(o: &HashMap<String, String>) -> Res<()> {
        let nq: usize = num(o, "nq", None)?;
        let k = 10usize;
        let efs: Vec<usize> = need(o, "efs")?
            .split(',')
            .map(|x| x.parse().map_err(e))
            .collect::<Res<_>>()?;
        let warm: usize = num(o, "warm", Some(3))?;
        let ef0: usize = num(o, "ef0", Some(100))?;
        let label = o.get("label").map(|s| s.as_str()).unwrap_or("");
        let _ = metric_of(need(o, "metric")?)?;
        let qb = Bin::open(need(o, "queries")?)?;
        let flat = qb.rows(0, nq)?;
        let queries: Vec<&[f32]> = flat.chunks_exact(qb.d).collect();
        let truth = read_truth(need(o, "truth")?, nq, k)?;

        let rss0 = status("VmRSS:");
        let a = Instant::now();
        let index =
            SealedIndex::open_with(need(o, "index")?, SumOrder::jvm_default()).map_err(e)?;
        let open_ms = ms(a.elapsed());
        let rows = index.len();
        let mut sc = Scratch::new();
        let pa = SearchParams::new(k, ef0);
        let a = Instant::now();
        let first = index.search(queries[0], &pa, &mut sc).map_err(e)?;
        let first_us = a.elapsed().as_nanos() as f64 / 1000.0;
        if first.is_empty() {
            return Err("query 0 found nothing".into());
        }
        let a = Instant::now();
        for q in &queries[1..nq.min(100)] {
            index.search(q, &pa, &mut sc).map_err(e)?;
        }
        let first100_ms = ms(a.elapsed()) + first_us / 1000.0;
        let rss1 = status("VmRSS:");
        for _ in 0..warm {
            for q in &queries {
                index.search(q, &pa, &mut sc).map_err(e)?;
            }
        }
        let (rss2, anon, file, hwm) = (
            status("VmRSS:"),
            status("RssAnon:"),
            status("RssFile:"),
            status("VmHWM:"),
        );
        println!(
            "{{\"kind\":\"open\",\"impl\":\"rust\",\"label\":\"{label}\",\"rows\":{rows},\"segments\":{},\"open_ms\":{open_ms:.2},\"first_query_us\":{first_us:.1},\"first100_ms\":{first100_ms:.2},\"rss_before_open_kib\":{rss0},\"rss_after_open_kib\":{rss1},\"rss_after_warm_kib\":{rss2},\"rss_anon_kib\":{anon},\"rss_file_kib\":{file},\"peak_rss_kib\":{hwm},\"bytes_per_row\":{:.1}}}",
            index.segment_count(),
            (rss2 - rss0) as f64 * 1024.0 / rows as f64
        );
        for &ef in &efs {
            let p = SearchParams::new(k, ef);
            for q in &queries {
                index.search(q, &p, &mut sc).map_err(e)?; // one untimed pass at this beam
            }
            let (mut lat, mut hit, mut dump) = (Vec::with_capacity(nq), 0usize, String::new());
            let pass = Instant::now();
            let mut answers = Vec::with_capacity(nq);
            for q in &queries {
                let a = Instant::now();
                let h = index.search(q, &p, &mut sc).map_err(e)?;
                lat.push(a.elapsed().as_nanos());
                answers.push(h);
            }
            let pass_s = pass.elapsed().as_secs_f64();
            for (qi, h) in answers.iter().enumerate() {
                hit += h
                    .iter()
                    .filter(|x| truth[qi].contains(&(x.id as u32)))
                    .count();
                if o.get("dump-ef").is_some_and(|d| d == &ef.to_string()) {
                    let line: Vec<String> = h
                        .iter()
                        .map(|x| format!("{}:{:x}", x.id, x.score.to_bits()))
                        .collect();
                    dump.push_str(&(line.join(",") + "\n"));
                }
            }
            if let Some(path) = o.get("dump")
                && !dump.is_empty()
            {
                fs::write(path, dump).map_err(e)?;
            }
            lat.sort_unstable();
            println!(
                "{{\"kind\":\"sweep\",\"impl\":\"rust\",\"label\":\"{label}\",\"ef\":{ef},\"recall\":{:.5},\"p50_us\":{:.1},\"p99_us\":{:.1},\"mean_us\":{:.1},\"qps1\":{:.1},\"queries\":{nq}}}",
                hit as f64 / (nq * k) as f64,
                pct(&lat, 50.0),
                pct(&lat, 99.0),
                lat.iter().sum::<u128>() as f64 / nq as f64 / 1000.0,
                nq as f64 / pass_s
            );
        }
        std::io::stdout().flush().map_err(e)
    }

    /// the same generator in the Java driver (`Cmp639.next`)
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
    }

    fn churn(o: &HashMap<String, String>) -> Res<()> {
        let bin = Bin::open(need(o, "data")?)?;
        let n: usize = num(o, "n", None)?;
        let ops: usize = num(o, "ops", None)?;
        let seed: u64 = num(o, "seed", Some(1))?;
        let codes = need(o, "codes")?;
        let label = o.get("label").map(|s| s.as_str()).unwrap_or("");
        let _ = metric_of(need(o, "metric")?)?;
        let mut cfg = Config::defaults(); // the library defaults: seals and merges come from the writes
        cfg.graph.sq8 = codes == "sq8";
        let t = Arc::new(TieredIndex::open(need(o, "index")?, cfg).map_err(e)?);
        let _worker = t.spawn_merge_worker(Duration::from_millis(100));
        if !t.await_idle(Duration::from_secs(600)) {
            return Err("the tier is not idle after the open".into());
        }
        let size0 = t.len();
        // the plan: 40 percent adds of a new id, 40 percent replacements of a live id, 20 percent deletes of a live id
        let mut rng = Rng(seed);
        let mut live: Vec<i64> = (0..n as i64).collect();
        let mut next_id = n as i64;
        let mut plan: Vec<(u8, i64)> = Vec::with_capacity(ops);
        for _ in 0..ops {
            let kind = (rng.next() % 10) as u8;
            if kind < 4 {
                plan.push((0, next_id));
                live.push(next_id);
                next_id += 1;
            } else if kind < 8 {
                let at = (rng.next() % live.len() as u64) as usize;
                plan.push((1, live[at]));
            } else {
                let at = (rng.next() % live.len() as u64) as usize;
                plan.push((2, live.swap_remove(at)));
            }
        }
        // the vectors of op j are row n + j of the file (wrapping), read before the clock
        let need_rows = plan.iter().filter(|p| p.0 < 2).count();
        let mut vecs = Vec::with_capacity(need_rows * bin.d);
        for (j, p) in plan.iter().enumerate() {
            if p.0 < 2 {
                vecs.extend(bin.rows(n + j, 1)?);
            }
        }
        let mut lat: [Vec<u128>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        let (mut at, mut deleted_live) = (0usize, 0usize);
        let wall = Instant::now();
        for &(kind, id) in &plan {
            let a = Instant::now();
            if kind < 2 {
                t.add(id, &vecs[at * bin.d..(at + 1) * bin.d]).map_err(e)?;
                at += 1;
            } else if t.delete(id).map_err(e)? {
                deleted_live += 1;
            }
            lat[kind as usize].push(a.elapsed().as_nanos());
        }
        let window = wall.elapsed();
        let a = Instant::now();
        let idle = t.await_idle(Duration::from_secs(3600));
        let drain = a.elapsed();
        for l in lat.iter_mut() {
            l.sort_unstable();
        }
        let total = (window + drain).as_secs_f64();
        println!(
            "{{\"kind\":\"churn\",\"impl\":\"rust\",\"label\":\"{label}\",\"ops\":{ops},\"adds\":{},\"replaces\":{},\"deletes\":{},\"deleted_live\":{deleted_live},\"window_ms\":{:.1},\"drain_ms\":{:.1},\"idle\":{idle},\"ops_per_s\":{:.1},\"add_p50_us\":{:.1},\"add_p99_us\":{:.1},\"replace_p50_us\":{:.1},\"replace_p99_us\":{:.1},\"delete_p50_us\":{:.1},\"delete_p99_us\":{:.1},\"expected_live\":{},\"size\":{},\"size_before\":{size0},\"segments\":{},\"rss_kib\":{}}}",
            lat[0].len(),
            lat[1].len(),
            lat[2].len(),
            ms(window),
            ms(drain),
            ops as f64 / total,
            pct(&lat[0], 50.0),
            pct(&lat[0], 99.0),
            pct(&lat[1], 50.0),
            pct(&lat[1], 99.0),
            pct(&lat[2], 50.0),
            pct(&lat[2], 99.0),
            live.len(),
            t.len(),
            t.segment_count(),
            status("VmRSS:")
        );
        Ok(())
    }
}
