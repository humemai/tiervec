//! PROTOTYPE (#803): the walk on 8-bit codes against the walk on 1-bit codes, recall and time over a range of efforts, in turn.
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::time::Instant;
use tiervec::{Config, IdVector, Metric, Scratch, SearchParams, TieredIndex, proto};

fn arg(name: &str, default: &str) -> String {
    let mut a = std::env::args().skip_while(|a| a != name);
    a.nth(1).unwrap_or_else(|| default.to_string())
}

/// `count` rows of `dim` fp32 from byte `at`, normalized
fn rows(file: &str, at: usize, count: usize, dim: usize) -> Vec<f32> {
    let mut f = std::fs::File::open(file).expect("the data file");
    f.seek(SeekFrom::Start(at as u64)).unwrap();
    let mut b = vec![0u8; count * dim * 4];
    f.read_exact(&mut b).expect("enough rows");
    let mut v: Vec<f32> = b.as_chunks::<4>().0.iter().map(|&x| f32::from_le_bytes(x)).collect();
    for r in v.chunks_mut(dim) {
        let n = r.iter().map(|x| x * x).sum::<f32>().sqrt();
        r.iter_mut().for_each(|x| *x /= n.max(f32::MIN_POSITIVE));
    }
    v
}

fn main() {
    let dim: usize = arg("--dim", "768").parse().unwrap();
    let n: usize = arg("--n", "100000").parse().unwrap();
    let nq: usize = arg("--queries", "500").parse().unwrap();
    let rounds: usize = arg("--rounds", "5").parse().unwrap();
    let skip: usize = arg("--skip", "8").parse().unwrap();
    let data = arg("--data", "");
    let qfile = arg("--qfile", &data);
    let qskip: usize = arg("--qskip", &(8 + 900_000 * dim * 4).to_string()).parse().unwrap();
    let dir = std::path::PathBuf::from(arg("--dir", ""));
    let all = rows(&data, skip, n, dim);
    let queries = rows(&qfile, qskip, nq, dim);

    let mut map: BTreeMap<String, String> = Config::defaults().to_map().into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    for (k, v) in [("graph.sq8", "true"), ("graph.sq8Only", "true"), ("graph.sq8Centered", "true"), ("tailLimit", "1000000"), ("buildThreads", "4")] {
        map.insert(k.to_string(), v.to_string());
    }
    let cfg = || Config::from_map(map.clone()).unwrap();
    if !dir.join("built").exists() {
        let t = TieredIndex::create(dim, Metric::Cosine, cfg()).unwrap();
        t.rebuild_from(all.chunks_exact(dim).enumerate().map(|(i, v)| IdVector { id: i as i64, v: v.to_vec() })).unwrap();
        t.checkpoint(&dir).unwrap();
        std::fs::write(dir.join("built"), "").unwrap();
    }
    let tier = TieredIndex::open(&dir, cfg()).unwrap();

    let truth: Vec<Vec<i64>> = std::thread::scope(|sc| {
        let parts: Vec<_> = queries.chunks(dim * nq.div_ceil(4)).map(|part| {
            let all = &all;
            sc.spawn(move || part.chunks_exact(dim).map(|q| {
                let mut top: Vec<(f32, i64)> = Vec::with_capacity(11);
                for (i, r) in all.chunks_exact(dim).enumerate() {
                    let d: f32 = q.iter().zip(r).map(|(a, b)| a * b).sum();
                    if top.len() < 10 || d > top[9].0 {
                        top.insert(top.partition_point(|x| x.0 >= d), (d, i as i64));
                        top.truncate(10);
                    }
                }
                top.iter().map(|x| x.1).collect::<Vec<_>>()
            }).collect::<Vec<_>>())
        }).collect();
        parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
    });

    // name, results kept in 8 bits (0: today's walk), bound scale
    let modes: Vec<(String, usize, f32)> = arg("--modes", "base:0:1,r10:10:1,r40:40:1,rEF:1000000:1").split(',').map(|m| {
        let p: Vec<&str> = m.split(':').collect();
        (p[0].to_string(), p[1].parse().unwrap(), p[2].parse().unwrap())
    }).collect();
    let efs: Vec<usize> = arg("--efs", "20,40,80,120,200,320,480").split(',').map(|x| x.parse().unwrap()).collect();
    let mut s = Scratch::new();
    proto::set(10, 1.0);
    tier.search(&queries[..dim], &SearchParams::new(10, 40).compact_ef(40), &mut s).unwrap();
    println!("round\tmode\tef\trecall\tp50_us\tmean_us\test\td8\twork");
    for round in 0..rounds {
        for &ef in &efs {
            let params = SearchParams::new(10, ef).compact_ef(ef);
            for m in 0..modes.len() {
                let (name, r, scale) = &modes[(m + round) % modes.len()];
                proto::set(*r, *scale);
                proto::take();
                let before = s.distance_work();
                let mut times = Vec::with_capacity(nq);
                let mut found = 0;
                for (q, want) in queries.chunks_exact(dim).zip(&truth) {
                    let t = Instant::now();
                    let hits = tier.search(q, &params, &mut s).unwrap();
                    times.push(t.elapsed().as_secs_f64() * 1e6);
                    found += hits.iter().filter(|h| want.contains(&h.id)).count();
                }
                let mean = times.iter().sum::<f64>() / nq as f64;
                times.sort_by(f64::total_cmp);
                let (est, d8) = proto::take();
                let q = nq as u64;
                println!("{round}\t{name}\t{ef}\t{:.4}\t{:.1}\t{mean:.1}\t{}\t{}\t{}", found as f64 / (10 * nq) as f64, times[nq / 2], est / q, d8 / q, (s.distance_work() - before) / q);
            }
        }
    }
}
