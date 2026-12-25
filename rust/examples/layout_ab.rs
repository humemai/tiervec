//! Research only (tiervec#752, ideas #25 and #26): one built graph, searched in several memory layouts held side by side in one process.
//!
//! `layout_ab --data DIR --n N --dir INDEX [--layouts base,bfs,gorder] [--efs 60,120] [--rounds R] [--queries Q] [--count]
//!  [--renumber SPEC] [--churn 25,50,100]`
//!
//! `DIR` holds `base.bin` and `q.bin` (two u32, the second the dimension, then fp32 rows). The graph of the first `N` rows is built into
//! `INDEX` when that is not there yet (setting v64a11), and opened else. A layout is an order (`base`, `random`, `bfs`, `rcm`, `gorder`)
//! with `+one` (each array in one piece) or `+huge` (that, on 2 MiB pages) behind it.
//!
//! Without `--count`: every round searches all queries once per layout in the given order and once in the reverse order (A, B, B, A); the
//! first round warms up. Prints the median and mean CPU time of a query per layout, the median over rounds of each layout's time over the
//! first one's, and how many queries gave other ids or score bits than the first layout. With `PERF_CTL` naming the control fifo of
//! `perf stat -D -1`, only the searches are counted (give one layout then).
//! With `--count`: the 64 byte lines and 4 KiB pages that a walk reads, per query, and the share of links that stay near.
//! `--renumber SPEC` puts that layout in the place of the graph before anything else; `--churn` then replaces that share of the rows,
//! cumulative (it needs that many more rows in `base.bin`), and counts after each step.
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};

use tiervec::{Config, IdVector, Metric, Scratch, Segment, TieredIndex};

fn arg(name: &str, default: &str) -> String {
    let mut a = std::env::args().skip_while(|a| a != name);
    a.nth(1).unwrap_or_else(|| default.to_string())
}

fn num(name: &str, default: usize) -> usize {
    arg(name, &default.to_string()).parse().unwrap()
}

struct Data {
    file: std::fs::File,
    dim: usize,
}

impl Data {
    fn open(file: &str) -> Data {
        let mut f = std::fs::File::open(file).unwrap_or_else(|e| panic!("{file}: {e}"));
        let mut h = [0u8; 8];
        f.read_exact(&mut h).unwrap();
        let dim = u32::from_le_bytes(h[4..].try_into().unwrap()) as usize;
        Data { file: f, dim }
    }

    fn row(&mut self, i: usize) -> Vec<f32> {
        let len = self.dim * 4;
        self.file
            .seek(SeekFrom::Start(8 + (i * len) as u64))
            .unwrap();
        let mut bytes = vec![0u8; len];
        self.file.read_exact(&mut bytes).unwrap();
        let (words, _) = bytes.as_chunks::<4>();
        words.iter().map(|&x| f32::from_le_bytes(x)).collect()
    }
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
        ("mergeMode", "GROW"),
        // the seals are called by the run, every 500 rows, so that a run repeats exactly
        ("tailLimit", "2000000"),
        ("tailAgeMs", "0"),
        ("deadFraction", "0.1"),
        ("graph.efConstruction", "64"),
        ("graph.M", "16"),
        ("graph.flat", "true"),
        ("graph.prunedDegree", "28"),
        ("graph.alpha", "1.1"),
    ] {
        map.insert(k.to_string(), v.to_string());
    }
    map.insert("buildThreads".to_string(), arg("--threads", "2"));
    Config::from_map(map).unwrap()
}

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
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// ids and score bits of the hits of every query
type Answers = Vec<Vec<(i64, u32)>>;

fn answers(seg: &Segment, queries: &[Vec<f32>], ef: usize, t: &TieredIndex) -> Answers {
    let params = t.default_params(10).compact_ef(ef);
    let mut s = Scratch::new();
    queries
        .iter()
        .map(|q| {
            let hits = seg.search(q, &params, &mut s).unwrap();
            hits.iter().map(|h| (h.id, h.score.to_bits())).collect()
        })
        .collect()
}

fn count(t: &TieredIndex, spec: &str, queries: &[Vec<f32>], ef: usize, state: &str) {
    let seg = t.research_layout(spec);
    let params = t.default_params(10).compact_ef(ef);
    let mut s = Scratch::new();
    s.research_record();
    let mut sum = [[0usize; 2]; 4];
    let (mut expanded, mut scored) = (0, 0);
    for q in queries {
        seg.search(q, &params, &mut s).unwrap();
        let (e, c) = s.research_record();
        expanded += e.len();
        scored += c.len();
        for (to, from) in sum.iter_mut().zip(seg.research_touched(&e, &c)) {
            to[0] += from[0];
            to[1] += from[1];
        }
    }
    let n = queries.len() as f64;
    let m = |x: usize| x as f64 / n;
    let [r, c, l, v] = sum.map(|a| [m(a[0]), m(a[1])]);
    println!(
        "COUNT\t{state}\t{spec}\tef {ef}\texpanded {:.0} scored {:.0}\tlines rec {:.0} code {:.0} link {:.0} mark {:.0} all {:.0}\t\
         pages rec {:.0} code {:.0} link {:.0} mark {:.0} all {:.0}\tnear256 {:.3}",
        m(expanded),
        m(scored),
        r[0],
        c[0],
        l[0],
        v[0],
        r[0] + c[0] + l[0] + v[0],
        r[1],
        c[1],
        l[1],
        v[1],
        r[1] + c[1] + l[1] + v[1],
        seg.research_near(256),
    );
}

fn main() {
    let data = arg("--data", "");
    let n = num("--n", 100_000);
    let dir = arg("--dir", "layout-index");
    let mut base = Data::open(&format!("{data}/base.bin"));
    let mut q = Data::open(&format!("{data}/q.bin"));
    let queries: Vec<Vec<f32>> = (0..num("--queries", 1000)).map(|i| q.row(i)).collect();
    let t = if std::path::Path::new(&dir).join("LOCK").exists() {
        let t = TieredIndex::open(&dir, config()).unwrap();
        while t.maintain_step().unwrap().is_some() {}
        t
    } else {
        let t = TieredIndex::create(base.dim, Metric::Cosine, config()).unwrap();
        let at = std::time::Instant::now();
        t.rebuild_from((0..n).map(|i| IdVector {
            id: i as i64,
            v: base.row(i),
        }))
        .unwrap();
        eprintln!("built {n} rows in {:.0} s", at.elapsed().as_secs_f64());
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            for l in status.lines().filter(|l| l.starts_with("VmHWM")) {
                eprintln!("after the build: {l}");
            }
        }
        t.checkpoint(&dir).unwrap();
        t
    };
    assert_eq!((t.len(), t.pending_tail(), t.segment_count()), (n, 0, 1));
    let renumber = arg("--renumber", "");
    if !renumber.is_empty() {
        let at = std::time::Instant::now();
        t.research_apply(&renumber);
        eprintln!(
            "renumbered ({renumber}) in {:.1} s",
            at.elapsed().as_secs_f64()
        );
    }
    let layouts: Vec<String> = arg("--layouts", "base,bfs,gorder")
        .split(',')
        .map(str::to_string)
        .collect();
    let efs: Vec<usize> = arg("--efs", "80")
        .split(',')
        .map(|v| v.parse().unwrap())
        .collect();
    if std::env::args().any(|a| a == "--count") {
        for &ef in &efs {
            for l in &layouts {
                count(&t, l, &queries, ef, "load");
            }
        }
        let mut done = 0;
        for pct in arg("--churn", "").split(',').filter(|p| !p.is_empty()) {
            let upto = n * pct.parse::<usize>().unwrap() / 100;
            for i in done..upto {
                // every id once, in an order that jumps about
                let id = (i * 7919) % n;
                t.add(id as i64, &base.row(n + i)).unwrap();
                if (i + 1) % 500 == 0 || i + 1 == upto {
                    t.seal_now().unwrap();
                    t.merge_if_due().unwrap();
                }
            }
            done = upto;
            eprintln!(
                "after {pct}%: live {}, segments {}",
                t.len(),
                t.segment_count()
            );
            for &ef in &efs {
                for l in &layouts {
                    count(&t, l, &queries, ef, &format!("churn{pct}"));
                }
            }
        }
        return;
    }
    let rounds = num("--rounds", 8);
    let segs: Vec<Segment> = layouts
        .iter()
        .map(|l| {
            let at = std::time::Instant::now();
            let seg = t.research_layout(l);
            eprintln!("layout {l} made in {:.1} s", at.elapsed().as_secs_f64());
            seg
        })
        .collect();
    let mut scratch: Vec<Scratch> = layouts
        .iter()
        .map(|l| {
            let mut s = Scratch::new();
            if l.ends_with("+huge") {
                s.research_huge_marks(n);
            }
            s
        })
        .collect();
    for &ef in &efs {
        let first = answers(&segs[0], &queries, ef, &t);
        let differ: Vec<usize> = segs
            .iter()
            .map(|seg| {
                let got = answers(seg, &queries, ef, &t);
                got.iter().zip(&first).filter(|(a, b)| a != b).count()
            })
            .collect();
        let params = t.default_params(10).compact_ef(ef);
        let mut times = vec![Vec::new(); segs.len()];
        let mut ratios = vec![Vec::new(); segs.len()];
        perf("enable");
        for round in 0..=rounds {
            let mut block = vec![0.0; segs.len()];
            let order = (0..segs.len()).chain((0..segs.len()).rev());
            for v in order {
                let mut last = cpu_us();
                for q in &queries {
                    std::hint::black_box(segs[v].search(q, &params, &mut scratch[v]).unwrap());
                    let now = cpu_us();
                    if round > 0 {
                        times[v].push(now - last);
                        block[v] += now - last;
                    }
                    last = now;
                }
            }
            if round > 0 {
                for v in 0..segs.len() {
                    ratios[v].push(block[v] / block[0]);
                }
            }
        }
        perf("disable");
        for (v, l) in layouts.iter().enumerate() {
            let mean = times[v].iter().sum::<f64>() / times[v].len().max(1) as f64;
            println!(
                "TIME\t{l}\tef {ef}\tp50_us {:.1}\tmean_us {mean:.1}\tover_first {:.3}\tother_answers {}",
                median(&mut times[v]),
                median(&mut ratios[v]),
                differ[v]
            );
        }
    }
    if let Ok(status) = std::fs::read_to_string("/proc/self/smaps_rollup") {
        for l in status
            .lines()
            .filter(|l| l.starts_with("Rss") || l.starts_with("AnonHuge"))
        {
            println!("MEM\t{l}");
        }
    }
}
