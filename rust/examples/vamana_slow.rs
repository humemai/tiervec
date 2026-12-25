//! Research only (tiervec#752): why an aged one-graph index searches slower than a fresh build over the same rows. It runs the bake-off's
//! own aging stream (`bakeoff_stream::aging`), then compares at the same effort what walks touch: aged, fresh, and fresh with one dead row.
//! `vamana_slow --src SRC --pool POOL --queries Q --n N --ops O --settle S [--repair] [--fresh]`
use std::io::Read;
use std::os::unix::fs::FileExt;

use bakeoff_stream::aging::{Aging, AgingSpec, build_pool};
use bakeoff_stream::data::Op;
use tiervec::{Config, IdVector, Metric, Scratch, SearchParams, TieredIndex, walk_counts};

const DIM: usize = 768;

fn arg(name: &str, default: &str) -> String {
    let mut a = std::env::args().skip_while(|a| a != name);
    a.nth(1).unwrap_or_else(|| default.to_string())
}

fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 16];
    for (x, y) in a.as_chunks::<16>().0.iter().zip(b.as_chunks::<16>().0) {
        for i in 0..16 {
            s[i] += x[i] * y[i];
        }
    }
    s.iter().sum()
}

/// row `at` of a big-ann file, normalized
fn row(f: &std::fs::File, at: usize) -> Vec<f32> {
    let mut bytes = vec![0u8; DIM * 4];
    f.read_exact_at(&mut bytes, 8 + (at * DIM * 4) as u64)
        .unwrap();
    let (words, _) = bytes.as_chunks::<4>();
    let mut v: Vec<f32> = words.iter().map(|&x| f32::from_le_bytes(x)).collect();
    let len = dot(&v, &v).sqrt().max(1e-20);
    v.iter_mut().for_each(|x| *x /= len);
    v
}

/// the set v64a11, with the walk on the 1-bit records as released
fn config() -> Config {
    let mut map: std::collections::BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, v) in [
        ("graph.sq8", "true".to_string()),
        ("graph.sq8Only", "true".to_string()),
        ("mergeMode", "GROW".to_string()),
        ("tailLimit", "2000000".to_string()),
        ("tailAgeMs", "0".to_string()),
        ("deadFraction", "0.1".to_string()),
        ("buildThreads", arg("--threads", "1")),
        ("graph.flat", "true".to_string()),
        ("graph.prunedDegree", "28".to_string()),
        ("graph.M", "16".to_string()),
        ("graph.efConstruction", "64".to_string()),
        ("graph.alpha", "1.1".to_string()),
        ("repairDeletes", flag("--repair").to_string()),
    ] {
        map.insert(k.to_string(), v);
    }
    Config::from_map(map).unwrap()
}

/// a hardware counter of this thread on the kind of core that it runs on (hybrid hosts have two); closed when dropped, since counters
/// that stay open take turns and then each counts only a part of the time
struct Counter(i32);

impl Counter {
    fn open(kind: u32, config: u64) -> Counter {
        let pmu = |name: &str| {
            std::fs::read_to_string(format!("/sys/bus/event_source/devices/{name}/type"))
                .ok()
                .and_then(|t| t.trim().parse::<u64>().ok())
        };
        // SAFETY: asks which core this thread is on
        let cpu = unsafe { libc::sched_getcpu() };
        let atom = std::fs::read_to_string("/sys/devices/cpu_atom/cpus")
            .ok()
            .is_some_and(|list| {
                list.trim().split(',').any(|r| {
                    let (a, b) = r.split_once('-').unwrap_or((r, r));
                    (a.parse().unwrap_or(1)..=b.parse().unwrap_or(0)).contains(&cpu)
                })
            });
        let core = pmu(if atom { "cpu_atom" } else { "cpu_core" }).unwrap_or(0);
        let mut attr = [0u64; 16];
        attr[0] = u64::from(kind) | (128u64 << 32);
        attr[1] = config | (core << 32);
        attr[4] = 1 | 2; // read with the time it was enabled and the time it ran
        attr[5] = 1 << 5 | 1 << 6; // user space only
        // SAFETY: a perf_event_attr of 128 bytes, for this thread on any core
        let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 0) };
        Counter(fd as i32)
    }

    /// the count, the time enabled, and the time that it counted
    fn read(&self) -> [u64; 3] {
        let mut v = [0u64; 3];
        // SAFETY: three words of a counter
        if self.0 < 0 || unsafe { libc::read(self.0, v.as_mut_ptr().cast(), 24) } != 24 {
            return [0; 3];
        }
        v
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        // SAFETY: a descriptor that this value alone holds
        unsafe { libc::close(self.0) };
    }
}

/// per query: cycles, instructions, last-level cache misses, and data TLB load misses of one pass over the queries, and the smallest
/// share of the time in which a counter counted
fn hardware(t: &TieredIndex, queries: &[Vec<f32>], params: &SearchParams<'_>) -> ([f64; 4], f64) {
    let mut s = Scratch::new();
    for q in queries {
        std::hint::black_box(t.search(q, params, &mut s).unwrap());
    }
    let hw = [
        Counter::open(0, 0),
        Counter::open(0, 1),
        Counter::open(0, 3),
        Counter::open(3, 3 | (1 << 16)),
    ];
    let before: Vec<[u64; 3]> = hw.iter().map(Counter::read).collect();
    for q in queries {
        std::hint::black_box(t.search(q, params, &mut s).unwrap());
    }
    let mut share = 1.0f64;
    let mut out = [0.0; 4];
    for (i, (c, b)) in hw.iter().zip(&before).enumerate() {
        let now = c.read();
        let ran = (now[2] - b[2]).max(1) as f64 / (now[1] - b[1]).max(1) as f64;
        share = share.min(ran);
        out[i] = (now[0] - b[0]) as f64 / ran / queries.len() as f64;
    }
    (out, share)
}

fn measure(t: &TieredIndex, queries: &[Vec<f32>], truth: &[Vec<i64>], state: &str) {
    let mut s = Scratch::new();
    let nq = queries.len();
    for ef in arg("--efs", "64,160,320").split(',') {
        let ef: usize = ef.parse().unwrap();
        let params = SearchParams::new(10, ef).compact_ef(ef);
        // once for the caches, then the counters, then the trace
        let mut found = 0;
        for (q, want) in queries.iter().zip(truth) {
            let got = t.search(q, &params, &mut s).unwrap();
            found += got.iter().filter(|h| want.contains(&h.id)).count();
        }
        walk_counts::take();
        walk_counts::take_more();
        walk_counts::take();
        walk_counts::take_more();
        for q in queries {
            std::hint::black_box(t.search(q, &params, &mut s).unwrap());
        }
        let w = walk_counts::take();
        let m = walk_counts::take_more();
        let per = |x: u64| x as f64 / nq as f64;
        println!(
            "SEARCH {state} ef {ef} recall {:.4} expanded {:.1} est {:.1} q8 {:.1} upper {:.1} marks_read {:.1} heap_push {:.1}",
            found as f64 / (10 * nq) as f64,
            per(w[0]),
            per(w[1]),
            per(w[2]),
            per(w[3]),
            per(m[0]),
            per(m[1]),
        );
        // what one query touches, summed over the queries and then divided
        let mut sum: std::collections::BTreeMap<String, f64> = Default::default();
        let mut order = Vec::new();
        for q in queries.iter().take(100) {
            walk_counts::trace(true);
            t.search(q, &params, &mut s).unwrap();
            let line = t.walk_shape(&walk_counts::trace(false));
            let mut words = line.split(' ');
            while let (Some(k), Some(v)) = (words.next(), words.next()) {
                if !sum.contains_key(k) {
                    order.push(k.to_string());
                }
                *sum.entry(k.to_string()).or_default() += v.parse::<f64>().unwrap() / 100.0;
            }
        }
        let shape: Vec<String> = order.iter().map(|k| format!("{k} {:.1}", sum[k])).collect();
        println!("SHAPE {state} ef {ef} {}", shape.join(" "));
    }
}

fn held(t: &TieredIndex, state: &str) {
    let (rows, links, most) = t.link_stats();
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let rss = status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .unwrap_or("")
        .trim();
    println!(
        "HELD {state} bytes {} bytes_live_row {:.1} graph_rows {rows} live {} links_row {:.2} longest {most} unreachable {} rss {rss}",
        t.bytes_held(),
        t.bytes_held() as f64 / t.len() as f64,
        t.len(),
        links as f64 / rows.max(1) as f64,
        t.unreachable_rows()
    );
}

fn main() {
    let spec = AgingSpec {
        n: arg("--n", "200000").parse().unwrap(),
        ops: arg("--ops", "810000").parse().unwrap(),
        settle_ops: arg("--settle", "36000").parse().unwrap(),
        seed: 1,
    };
    let layout = Aging::layout(spec);
    let path = arg("--pool", "aging-pool.bin");
    if !std::path::Path::new(&path).exists() {
        build_pool(&arg("--src", ""), &path, spec, 4000).unwrap();
    }
    let pool = std::fs::File::open(&path).unwrap();
    let mut head = [0u8; 4];
    pool.read_exact_at(&mut head, 0).unwrap();
    assert_eq!(
        u32::from_le_bytes(head) as usize,
        layout.ordered + layout.updates,
        "this pool file is of another stream"
    );
    let mut qfile = std::fs::File::open(arg("--queries", "")).unwrap();
    let mut skip = [0u8; 8];
    qfile.read_exact(&mut skip).unwrap();
    let queries: Vec<Vec<f32>> = (0..500).map(|i| row(&qfile, i)).collect();

    let mut st = Aging::new(spec, layout.ordered);
    let t = TieredIndex::create(DIM, Metric::Cosine, config()).unwrap();
    t.rebuild_from(st.initial().into_iter().map(|(id, at)| IdVector {
        id: i64::from(id),
        v: row(&pool, at),
    }))
    .unwrap();
    println!("LOADED {}", t.len());
    held(&t, "load");
    let (mut writes, mut merges) = (0usize, 0usize);
    let mut maintain = |t: &TieredIndex| {
        t.seal_now().unwrap();
        if t.merge_if_due().unwrap() {
            merges += 1;
        }
    };
    for i in 0..spec.ops {
        match st.next_op() {
            Op::Search(_) => continue,
            Op::Add(id, at) | Op::Update(id, at) => t.add(i64::from(id), &row(&pool, at)).unwrap(),
            Op::Delete(id) => assert!(t.delete(i64::from(id)).unwrap()),
        }
        writes += 1;
        if writes.is_multiple_of(500) {
            maintain(&t);
        }
        if (i + 1).is_multiple_of(spec.ops / 10) {
            println!("AGED {} of {} live {}", i + 1, spec.ops, t.len());
        }
    }
    maintain(&t);
    println!("STREAM writes {writes} merges {merges}");
    let mut live: Vec<(u32, usize)> = st.map.iter().map(|(&a, &b)| (a, b)).collect();
    live.sort_unstable();
    // the ten nearest live ids of every query, on two threads
    let mut truth: Vec<Vec<(f32, i64)>> = vec![Vec::new(); queries.len()];
    let near = |best: &mut Vec<(f32, i64)>, s: f32, id: i64| {
        if best.len() < 10 || s > best[9].0 {
            let at = best.partition_point(|x| x.0 > s);
            best.insert(at, (s, id));
            best.truncate(10);
        }
    };
    std::thread::scope(|scope| {
        let parts: Vec<_> = live
            .chunks(live.len().div_ceil(2))
            .map(|part| {
                let (queries, pool) = (&queries, &pool);
                scope.spawn(move || {
                    let mut best: Vec<Vec<(f32, i64)>> = vec![Vec::new(); queries.len()];
                    for &(id, at) in part {
                        let v = row(pool, at);
                        for (q, best) in queries.iter().zip(&mut best) {
                            near(best, dot(q, &v), i64::from(id));
                        }
                    }
                    best
                })
            })
            .collect();
        for part in parts {
            for (all, part) in truth.iter_mut().zip(part.join().unwrap()) {
                for (s, id) in part {
                    near(all, s, id);
                }
            }
        }
    });
    let truth: Vec<Vec<i64>> = truth
        .into_iter()
        .map(|r| r.into_iter().map(|x| x.1).collect())
        .collect();
    held(&t, "aged");
    measure(&t, &queries, &truth, "aged");
    if !flag("--fresh") {
        return;
    }
    let build = || {
        let f = TieredIndex::create(DIM, Metric::Cosine, config()).unwrap();
        f.rebuild_from(live.iter().map(|&(id, at)| IdVector {
            id: i64::from(id),
            v: row(&pool, at),
        }))
        .unwrap();
        f
    };
    let f = build();
    held(&f, "fresh");
    measure(&f, &queries, &truth, "fresh");
    // one dead row and nothing else: the walk now asks which rows are hidden
    let one = build();
    let spare = live
        .iter()
        .map(|&(id, _)| i64::from(id))
        .find(|id| truth.iter().all(|t| !t.contains(id)))
        .unwrap();
    assert!(one.delete(spare).unwrap());
    measure(&one, &queries, &truth, "fresh1dead");
    // the hardware counts of the states by turns, three times, so that what else the host does falls on all of them
    for turn in 1..=3 {
        for ef in arg("--efs", "64,160,320").split(',') {
            let ef: usize = ef.parse().unwrap();
            let params = SearchParams::new(10, ef).compact_ef(ef);
            for (state, index, blind) in [
                ("aged", &t, false),
                ("aged-blind", &t, true),
                ("fresh", &f, false),
                ("fresh1dead", &one, false),
            ] {
                walk_counts::set_blind(blind);
                let (hw, share) = hardware(index, &queries, &params);
                println!(
                    "HW turn {turn} {state} ef {ef} cycles {:.0} instr {:.0} llc_miss {:.0} dtlb_miss {:.0} counted {share:.2}",
                    hw[0], hw[1], hw[2], hw[3]
                );
                walk_counts::set_blind(false);
            }
        }
    }
}
