//! Research only (tiervec#752): one flat graph over a long stream of replaced rows. Counts per replaced row, and recall at fixed effort
//! against a fresh build of the same live rows.
//! `vamana_age --data D --name N --mode same|new|topic|delete [--repair] --n N --rounds R --replace K --at 5,10 [--fresh] [--topic]`
use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Seek, SeekFrom};

use tiervec::{Config, Metric, Scratch, TieredIndex};

const DIM: usize = 768;

fn arg(name: &str, default: &str) -> String {
    let mut a = std::env::args().skip_while(|a| a != name);
    a.nth(1).unwrap_or_else(|| default.to_string())
}

fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

fn num(name: &str, default: usize) -> usize {
    arg(name, &default.to_string()).parse().unwrap()
}

/// `n` rows from row `from`, normalized
fn read(file: &str, from: usize, n: usize) -> Vec<f32> {
    let mut f = std::fs::File::open(file).unwrap();
    f.seek(SeekFrom::Start(8 + (from * DIM * 4) as u64))
        .unwrap();
    let mut bytes = vec![0u8; n * DIM * 4];
    f.read_exact(&mut bytes).unwrap();
    let (words, _) = bytes.as_chunks::<4>();
    let mut out: Vec<f32> = words.iter().map(|&x| f32::from_le_bytes(x)).collect();
    for v in out.as_chunks_mut::<DIM>().0 {
        let len = dot(v, v).sqrt().max(1e-20);
        v.iter_mut().for_each(|x| *x /= len);
    }
    out
}

fn config() -> Config {
    let mut map: BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, v) in [
        ("graph.sq8", "true".to_string()),
        ("graph.sq8Only", "true".to_string()),
        ("mergeMode", "GROW".to_string()),
        // the seals are called by the run, every 500 rows, so that a run repeats exactly
        ("tailLimit", "2000000".to_string()),
        ("tailAgeMs", "0".to_string()),
        ("deadFraction", "0.1".to_string()),
        ("buildThreads", "1".to_string()),
        ("graph.flat", "true".to_string()),
        // the walks on the 8-bit codes alone, so that one count holds all that a search scores
        ("oneBitWalk", "false".to_string()),
        ("repairDeletes", flag("--repair").to_string()),
        ("graph.prunedDegree", arg("--pruned", "28")),
        ("graph.M", arg("--m", "16")),
        ("graph.efConstruction", arg("--efc", "64")),
        ("graph.alpha", arg("--alpha", "1.1")),
    ] {
        map.insert(k.to_string(), v);
    }
    Config::from_map(map).unwrap()
}

/// distances of construction and of walks
fn take() -> u64 {
    static LAST: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
    let mut last = LAST.lock().unwrap();
    let now = tiervec::distances::total();
    let built = now - *last;
    *last = now;
    let w = tiervec::walk_counts::take();
    built + w[2] + w[3]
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

fn row(pool: &[f32], at: usize) -> &[f32] {
    &pool[at * DIM..(at + 1) * DIM]
}

/// the ten nearest ids of every query among the live rows (id, pool row), cached in `cache` when it has a name
fn truth(pool: &[f32], queries: &[f32], live: &BTreeMap<i64, usize>, cache: &str) -> Vec<Vec<i64>> {
    if let Ok(text) = std::fs::read_to_string(cache) {
        return text
            .lines()
            .map(|l| l.split(' ').map(|v| v.parse().unwrap()).collect())
            .collect();
    }
    let out: Vec<Vec<i64>> = queries
        .as_chunks::<DIM>()
        .0
        .iter()
        .map(|q| {
            let mut best: Vec<(f32, i64)> = Vec::new();
            for (&id, &at) in live {
                let s = dot(q, row(pool, at));
                if best.len() < 10 || s > best[9].0 {
                    let i = best.partition_point(|x| x.0 > s);
                    best.insert(i, (s, id));
                    best.truncate(10);
                }
            }
            best.into_iter().map(|x| x.1).collect()
        })
        .collect();
    if !cache.is_empty() {
        let text: String = out
            .iter()
            .map(|r| r.iter().map(i64::to_string).collect::<Vec<_>>().join(" ") + "\n")
            .collect();
        let tmp = format!("{cache}.{}", std::process::id());
        std::fs::write(&tmp, text).unwrap();
        std::fs::rename(tmp, cache).unwrap();
    }
    out
}

fn search(t: &TieredIndex, queries: &[f32], truth: &[Vec<i64>], name: &str, state: &str) {
    let mut s = Scratch::new();
    let nq = truth.len();
    for ef in arg("--efs", "20,30,40,60,80,120,160,240").split(',') {
        let params = t.default_params(10).compact_ef(ef.parse().unwrap());
        take();
        let mut found = 0;
        for (q, want) in queries.as_chunks::<DIM>().0.iter().zip(truth) {
            let got = t.search(q, &params, &mut s).unwrap();
            found += got.iter().filter(|h| want.contains(&h.id)).count();
        }
        let d = take();
        println!(
            "SEARCH {name} {state} {ef} {:.4} {:.1}",
            found as f64 / (10 * nq) as f64,
            d as f64 / nq as f64
        );
    }
}

fn held(t: &TieredIndex, name: &str, state: &str) {
    let (rows, links, most) = t.link_stats();
    println!(
        "HELD {name} {state} bytes_row {:.1} links_row {:.2} longest {most} rows {rows} live {} unreachable {}",
        t.bytes_held() as f64 / t.len() as f64,
        links as f64 / rows as f64,
        t.len(),
        t.unreachable_rows()
    );
}

/// a line of `/proc/self/status` in MiB
fn rss(key: &str) -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse::<f64>().ok())
        .map_or(0.0, |kb| kb / 1024.0)
}

/// what the maintenance of one round did
#[derive(Default)]
struct Round {
    merges: u64,
    copied: u64,
    held_most: u64,
    added: usize,
}

impl Round {
    fn maintain(&mut self, t: &TieredIndex) {
        t.seal_now().unwrap();
        if t.merge_if_due().unwrap() {
            self.merges += 1;
            self.copied += t.len() as u64;
        }
        self.held_most = self.held_most.max(t.bytes_held());
    }

    fn add(&mut self, t: &TieredIndex, id: i64, v: &[f32]) {
        t.add(id, v).unwrap();
        self.added += 1;
        if self.added.is_multiple_of(500) {
            self.maintain(t);
        }
    }
}

/// the `k` live ids nearest to the vector of a live row, which `seed` picks
fn topic(pool: &[f32], live: &BTreeMap<i64, usize>, seed: u64, k: usize) -> Vec<i64> {
    let at = (seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 17) as usize % live.len();
    let anchor = row(pool, *live.values().nth(at).unwrap());
    let mut all: Vec<(f32, i64)> = live
        .iter()
        .map(|(&id, &r)| (dot(anchor, row(pool, r)), id))
        .collect();
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    all.into_iter().take(k).map(|x| x.1).collect()
}

fn main() {
    let data = arg("--data", "");
    let name = arg("--name", "x");
    let mode = arg("--mode", "same");
    let (n, rounds, replace) = (
        num("--n", 20_000),
        num("--rounds", 10),
        num("--replace", 2000),
    );
    let at: Vec<usize> = arg("--at", "")
        .split(',')
        .filter_map(|x| x.parse().ok())
        .collect();
    let adds = if mode == "delete" { 0 } else { replace };
    let pool = read(&format!("{data}/base.bin"), 0, n + rounds * adds);
    let queries = read(&format!("{data}/q.bin"), 1500, 1000);
    let t = TieredIndex::create(DIM, Metric::Cosine, config()).unwrap();
    take();
    let mut load = Round::default();
    for i in 0..n {
        load.add(&t, i as i64, row(&pool, i));
    }
    load.maintain(&t);
    println!("WORK {name} load {n} {:.1}", take() as f64 / n as f64);
    let mut live: BTreeMap<i64, usize> = (0..n).map(|i| (i as i64, i)).collect();
    let by_topic = mode == "topic" || flag("--topic");
    let key = format!("{data}/truth-{mode}{}-{n}-{replace}", u8::from(by_topic));
    held(&t, &name, "load");
    if flag("--load-search") {
        let want = truth(&pool, &queries, &live, &format!("{data}/truth-{n}.txt"));
        search(&t, &queries, &want, &name, "load");
    }
    let mut next = n;
    // the ids in the order in which a random stream takes them
    let mut order: VecDeque<i64> = (0..n).map(|i| ((i * 7919) % n) as i64).collect();
    let mut total = (0u64, [0u64; 4], 0u64, 0u64, 0usize);
    for r in 1..=rounds {
        take();
        tiervec::distances::take_grown();
        let before = rss("VmRSS:");
        let _ = std::fs::write("/proc/self/clear_refs", "5");
        let mut round = Round::default();
        let mut hole = Vec::new();
        let old: Vec<i64> = if by_topic {
            topic(&pool, &live, r as u64, replace)
        } else {
            order.drain(..replace).collect()
        };
        if mode == "new" {
            // one row out, one row in, as a memory that changes all day
            for &gone in &old {
                assert!(t.delete(gone).unwrap());
                live.remove(&gone);
                let id = next as i64;
                live.insert(id, next);
                order.push_back(id);
                round.add(&t, id, row(&pool, next));
                next += 1;
            }
        } else if mode == "same" {
            for &id in &old {
                let v = row(&pool, next);
                live.insert(id, next);
                order.push_back(id);
                next += 1;
                round.add(&t, id, v);
            }
        } else {
            for &id in &old {
                assert!(t.delete(id).unwrap());
                hole.push(live.remove(&id).unwrap());
            }
            if mode == "delete" {
                // the clean-up runs when the dead share asks for it
                if t.merge_if_due().unwrap() {
                    round.merges += 1;
                    round.copied += t.len() as u64;
                }
            }
            for _ in 0..adds {
                let id = next as i64;
                live.insert(id, next);
                order.push_back(id);
                round.add(&t, id, row(&pool, next));
                next += 1;
            }
        }
        round.maintain(&t);
        let d = take();
        let g = tiervec::distances::take_grown();
        let rss_above = rss("VmHWM:") - before;
        let unreachable = t.unreachable_rows();
        total.0 += d;
        for i in 0..4 {
            total.1[i] += g[i];
        }
        total.2 += round.merges;
        total.3 += round.copied;
        total.4 = total.4.max(unreachable);
        let per = replace as f64;
        println!(
            "ROUND {name} {r} dist {:.1} lists {:.2} newlinks {:.2} merges {} copied {:.2} held_most {:.1} rss_above {:.1} unreachable {unreachable}",
            d as f64 / per,
            g[1] as f64 / per,
            g[3] as f64 / per,
            round.merges,
            round.copied as f64 / per,
            round.held_most as f64 / 1048576.0,
            rss_above
        );
        if !at.contains(&r) {
            continue;
        }
        let all = (r * replace) as f64;
        // lists written: the changed ones of the growths, and every list of a graph that a clean-up made
        println!(
            "TOTAL {name} {r} replaced {all} dist {:.1} lists {:.2} copied {:.2} written {:.2} merges {} unreachable_most {}",
            total.0 as f64 / all,
            total.1[1] as f64 / all,
            total.3 as f64 / all,
            (total.1[1] + total.3) as f64 / all,
            total.2,
            total.4
        );
        let state = format!("r{r}");
        held(&t, &name, &state);
        let want = truth(&pool, &queries, &live, &format!("{key}-{r}.txt"));
        search(&t, &queries, &want, &name, &state);
        let holeq: Vec<f32> = hole
            .iter()
            .step_by((hole.len() / 300).max(1))
            .flat_map(|&h| row(&pool, h).iter().copied())
            .collect();
        let holet = truth(&pool, &holeq, &live, "");
        if by_topic && !holeq.is_empty() {
            search(&t, &holeq, &holet, &name, &format!("hole{r}"));
        }
        if flag("--fresh") {
            let f = TieredIndex::create(DIM, Metric::Cosine, config()).unwrap();
            let mut load = Round::default();
            for (&id, &at) in &live {
                load.add(&f, id, row(&pool, at));
            }
            load.maintain(&f);
            held(&f, &name, &format!("fresh{r}"));
            search(&f, &queries, &want, &name, &format!("fresh{r}"));
            if by_topic && !holeq.is_empty() {
                search(&f, &holeq, &holet, &name, &format!("freshhole{r}"));
            }
        }
    }
}
