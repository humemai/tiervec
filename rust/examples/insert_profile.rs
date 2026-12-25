//! Research only (tiervec#752): instructions and distances of each part of a stream of the kit's write mix on the one graph that grows.
//! Of 100 operations 11 are searches, and of the 89 writes half are adds, 30 percent updates and 20 percent deletes.
//! (after one growth of 500 replaced rows, reported apart)
//! `insert_profile --data D [--n N] [--ops K] [--bulk] [--flat] [--pruned R] [--m M] [--efc E] [--alpha A] [--set k=v]`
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

fn normalize(v: &mut [f32]) {
    for v in v.as_chunks_mut::<DIM>().0 {
        let len = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-20);
        v.iter_mut().for_each(|x| *x /= len);
    }
}

fn report(name: &str, per: usize) {
    let parts = tiervec::take_parts();
    let total: u64 = parts.iter().map(|p| p.1[0]).sum();
    println!(
        "PHASE {name}: part, kinstr, share, fp32 distances, int8 distances, 1-bit estimates, reverse prunes (each per one of {per})"
    );
    for (part, c) in parts {
        if c != [0; 5] {
            let p = |x: u64| x as f64 / per as f64;
            println!(
                "PART {name} {part} {:.1} {:.1}% {:.1} {:.1} {:.1} {:.2}",
                p(c[0]) / 1000.0,
                100.0 * c[0] as f64 / total as f64,
                p(c[1]),
                p(c[2]),
                p(c[3]),
                p(c[4])
            );
        }
    }
    println!(
        "PART {name} total {:.1}",
        total as f64 / per as f64 / 1000.0
    );
}

fn main() {
    let data = arg("--data", "");
    let (n, ops) = (num("--n", 100_000), num("--ops", 20_000));
    let pool_rows = n + ops;
    let queries = {
        let mut q = read(&format!("{data}/q.bin"), 1500, 1000);
        normalize(&mut q);
        q
    };
    let t = TieredIndex::create(DIM, Metric::Cosine, config()).unwrap();
    tiervec::take_parts();
    let mut pool = read(&format!("{data}/base.bin"), 0, pool_rows);
    normalize(&mut pool);
    if std::env::args().any(|a| a == "--bulk") {
        t.rebuild_from((0..n).map(|i| IdVector {
            id: i as i64,
            v: pool[i * DIM..(i + 1) * DIM].to_vec(),
        }))
        .unwrap();
    } else {
        for i in 0..n {
            t.add(i as i64, &pool[i * DIM..(i + 1) * DIM]).unwrap();
            if i % 500 == 499 {
                t.seal_now().unwrap();
                t.merge_if_due().unwrap();
            }
        }
        t.seal_now().unwrap();
    }
    report("load", n);
    // one growth before the stream, so that what only the first growth after a load does (layer 0 into slots) is not counted with it
    let warm = read(&format!("{data}/base.bin"), 0, 500);
    let mut warm = warm;
    normalize(&mut warm);
    for (i, v) in warm.as_chunks::<DIM>().0.iter().enumerate() {
        t.add((i * 97 % n) as i64, v).unwrap();
    }
    t.seal_now().unwrap();
    report("warm", 500);
    let mut live: Vec<i64> = (0..n as i64).collect();
    let mut s = Scratch::new();
    let params = t.default_params(10).compact_ef(num("--ef", 80));
    let (mut next_id, mut next_row, mut pending) = (n as i64, n, 0);
    let mut seed = 1u64;
    let mut random = move || {
        seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
        (seed >> 33) as usize
    };
    let mut done = [0usize; 4];
    for _ in 0..ops {
        let r = random() % 1000;
        if r < 110 {
            let q = random() % 1000;
            t.search(&queries[q * DIM..(q + 1) * DIM], &params, &mut s)
                .unwrap();
            done[0] += 1;
            continue;
        }
        let v = |row: usize| &pool[row * DIM..(row + 1) * DIM];
        if r < 555 {
            t.add(next_id, v(next_row)).unwrap();
            live.push(next_id);
            (next_id, next_row, pending) = (next_id + 1, next_row + 1, pending + 1);
            done[1] += 1;
        } else if r < 822 {
            let id = live[random() % live.len()];
            t.add(id, v(next_row)).unwrap();
            (next_row, pending) = (next_row + 1, pending + 1);
            done[2] += 1;
        } else {
            let id = live.swap_remove(random() % live.len());
            t.delete(id).unwrap();
            done[3] += 1;
        }
        if pending == 500 {
            t.seal_now().unwrap();
            t.merge_if_due().unwrap();
            pending = 0;
        }
    }
    println!(
        "STREAM {ops} ops: {} searches, {} adds, {} updates, {} deletes",
        done[0], done[1], done[2], done[3]
    );
    report("stream", ops);
}
