//! Research only (tiervec#752): distances per search, per inserted row, per replace and per bulk build of one graph form.
//! `--set k=v` (any number) sets more settings, `--sorted` loads the rows in order of their cluster (a load sorted by topic).
//! `vamana_count --data D --name N [--flat] [--pruned R] [--m M] [--efc E] [--alpha A] [--n N] [--more K] [--replace K] [--bulk]`
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};

use tiervec::{Config, IdVector, Metric, Scratch, TieredIndex};

const DIM: usize = 768;

fn arg(name: &str, default: &str) -> String {
    let mut a = std::env::args().skip_while(|a| a != name);
    a.nth(1).unwrap_or_else(|| default.to_string())
}

fn num(name: &str, default: usize) -> usize {
    arg(name, &default.to_string()).parse().unwrap()
}

/// `n` rows from row `from`
fn read(file: &str, from: usize, n: usize) -> Vec<f32> {
    let mut f = std::fs::File::open(file).unwrap();
    f.seek(SeekFrom::Start(8 + (from * DIM * 4) as u64))
        .unwrap();
    let mut bytes = vec![0u8; n * DIM * 4];
    f.read_exact(&mut bytes).unwrap();
    let (words, _) = bytes.as_chunks::<4>();
    words.iter().map(|&x| f32::from_le_bytes(x)).collect()
}

fn config() -> Config {
    let mut map: BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    let flat = std::env::args().any(|a| a == "--flat").to_string();
    for (k, v) in [
        ("graph.sq8", "true".to_string()),
        ("graph.sq8Only", "true".to_string()),
        ("mergeMode", "GROW".to_string()),
        // the seals are called by the run, every 500 rows, so that a run repeats exactly
        ("tailLimit", "2000000".to_string()),
        ("tailAgeMs", "0".to_string()),
        ("deadFraction", "0.1".to_string()),
        ("buildThreads", "1".to_string()),
        ("graph.flat", flat),
        ("graph.prunedDegree", arg("--pruned", "0")),
        ("graph.M", arg("--m", "16")),
        ("graph.efConstruction", arg("--efc", "140")),
        ("graph.alpha", arg("--alpha", "1.0")),
    ] {
        map.insert(k.to_string(), v);
    }
    let args: Vec<String> = std::env::args().collect();
    for w in args.windows(2).filter(|w| w[0] == "--set") {
        let (k, v) = w[1].split_once('=').expect("--set key=value");
        map.insert(k.to_string(), v.to_string());
    }
    Config::from_map(map).unwrap()
}

/// distances of construction, and of walks (1-bit estimates apart)
fn take() -> (u64, u64) {
    static LAST: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
    let mut last = LAST.lock().unwrap();
    let now = tiervec::distances::total();
    let built = now - *last;
    *last = now;
    let w = tiervec::walk_counts::take();
    (built + w[2] + w[3], w[1])
}

/// instructions of the calling thread since the last call, in thousands a row of `rows`
fn kilo_instructions(rows: usize) -> f64 {
    tiervec::take_parts().iter().map(|p| p.1[0]).sum::<u64>() as f64 / rows as f64 / 1000.0
}

/// the first `n` rows of the pool grouped by the nearest of 64 rows taken as centers, after four rounds of k-means
fn by_topic(pool: &mut [f32], n: usize) {
    let mut centers: Vec<Vec<f32>> = (0..64)
        .map(|c| pool[c * (n / 64) * DIM..(c * (n / 64) + 1) * DIM].to_vec())
        .collect();
    let mut of = vec![0usize; n];
    for _ in 0..4 {
        for (i, o) in of.iter_mut().enumerate() {
            let v = &pool[i * DIM..(i + 1) * DIM];
            *o = (0..64)
                .max_by(|&a, &b| dot(v, &centers[a]).total_cmp(&dot(v, &centers[b])))
                .unwrap();
        }
        for (c, center) in centers.iter_mut().enumerate() {
            center.fill(0.0);
            for i in (0..n).filter(|&i| of[i] == c) {
                center
                    .iter_mut()
                    .zip(&pool[i * DIM..])
                    .for_each(|(a, b)| *a += b);
            }
            let len = dot(center, center).sqrt().max(1e-20);
            center.iter_mut().for_each(|x| *x /= len);
        }
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| (of[i], i));
    let old = pool[..n * DIM].to_vec();
    for (at, &i) in order.iter().enumerate() {
        pool[at * DIM..(at + 1) * DIM].copy_from_slice(&old[i * DIM..(i + 1) * DIM]);
    }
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

/// the ten nearest ids of every query among the live rows (id, pool row), cached in `cache`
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
            for (&id, &row) in live {
                let s = dot(q, &pool[row * DIM..(row + 1) * DIM]);
                if best.len() < 10 || s > best[9].0 {
                    let at = best.partition_point(|x| x.0 > s);
                    best.insert(at, (s, id));
                    best.truncate(10);
                }
            }
            best.into_iter().map(|x| x.1).collect()
        })
        .collect();
    let text: String = out
        .iter()
        .map(|r| r.iter().map(i64::to_string).collect::<Vec<_>>().join(" ") + "\n")
        .collect();
    std::fs::write(cache, text).unwrap();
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
        let (d, est) = take();
        println!(
            "SEARCH {name} {state} {ef} {:.4} {:.1} {:.1}",
            found as f64 / (10 * nq) as f64,
            d as f64 / nq as f64,
            est as f64 / nq as f64
        );
    }
}

fn held(t: &TieredIndex, name: &str, state: &str) {
    let (rows, links, most) = t.link_stats();
    println!(
        "HELD {name} {state} bytes_row {:.1} links_row {:.2} longest {most} rows {rows} live {}",
        t.bytes_held() as f64 / t.len() as f64,
        links as f64 / rows as f64,
        t.len()
    );
}

/// writes rows, sealing every 500 of them
fn write(t: &TieredIndex, rows: impl Iterator<Item = (i64, usize)>, pool: &[f32]) {
    let mut at = 0;
    for (id, row) in rows {
        t.add(id, &pool[row * DIM..(row + 1) * DIM]).unwrap();
        at += 1;
        if at % 500 == 0 {
            t.seal_now().unwrap();
            t.merge_if_due().unwrap();
        }
    }
    t.seal_now().unwrap();
    t.merge_if_due().unwrap();
}

fn main() {
    let data = arg("--data", "");
    let name = arg("--name", "x");
    let (n, more, replace) = (
        num("--n", 100_000),
        num("--more", 10_000),
        num("--replace", 10_000),
    );
    let mut pool = read(&format!("{data}/base.bin"), 0, n + more + replace);
    for v in pool.as_chunks_mut::<DIM>().0 {
        let len = dot(v, v).sqrt().max(1e-20);
        v.iter_mut().for_each(|x| *x /= len);
    }
    let sorted = std::env::args().any(|a| a == "--sorted");
    if sorted {
        by_topic(&mut pool, n);
    }
    // queries 1500..2499: none of the ranges that are held back
    let queries = read(&format!("{data}/q.bin"), 1500, 1000);
    let t = TieredIndex::create(DIM, Metric::Cosine, config()).unwrap();
    take();
    kilo_instructions(1);
    if std::env::args().any(|a| a == "--bulk") {
        t.rebuild_from((0..n).map(|i| IdVector {
            id: i as i64,
            v: pool[i * DIM..(i + 1) * DIM].to_vec(),
        }))
        .unwrap();
        let (d, est) = take();
        println!(
            "WORK {name} bulk {n} {:.1} {:.1}",
            d as f64 / n as f64,
            est as f64 / n as f64
        );
    } else {
        write(&t, (0..n).map(|i| (i as i64, i)), &pool);
        let (d, est) = take();
        println!(
            "WORK {name} load {n} {:.1} {:.1} kinstr {:.1}",
            d as f64 / n as f64,
            est as f64 / n as f64,
            kilo_instructions(n)
        );
    }
    let mut live: BTreeMap<i64, usize> = (0..n).map(|i| (i as i64, i)).collect();
    held(&t, &name, "load");
    let want = truth(
        &pool,
        &queries,
        &live,
        &format!(
            "{data}/truth-{n}{}.txt",
            if sorted { "-sorted" } else { "" }
        ),
    );
    search(&t, &queries, &want, &name, "load");
    if more > 0 {
        take();
        kilo_instructions(1);
        write(&t, (n..n + more).map(|i| (i as i64, i)), &pool);
        let (d, est) = take();
        println!(
            "WORK {name} insert {more} {:.1} {:.1} kinstr {:.1}",
            d as f64 / more as f64,
            est as f64 / more as f64,
            kilo_instructions(more)
        );
        live.extend((n..n + more).map(|i| (i as i64, i)));
    }
    if replace > 0 {
        // every 7th id of the loaded rows gets a new vector
        let new: Vec<(i64, usize)> = (0..replace)
            .map(|i| (((i * 7) % n) as i64, n + more + i))
            .collect();
        take();
        kilo_instructions(1);
        write(&t, new.iter().copied(), &pool);
        let (d, est) = take();
        println!(
            "WORK {name} replace {replace} {:.1} {:.1} kinstr {:.1}",
            d as f64 / replace as f64,
            est as f64 / replace as f64,
            kilo_instructions(replace)
        );
        live.extend(new);
        held(&t, &name, "churn");
        let cache = format!(
            "{data}/truth-{n}-{more}-{replace}{}.txt",
            if sorted { "-sorted" } else { "" }
        );
        let want = truth(&pool, &queries, &live, &cache);
        search(&t, &queries, &want, &name, "churn");
    }
}
