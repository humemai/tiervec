//! Research prototype harness (issue #781): grows a saved graph in place (`Segment::grow`) and compares it with the graph that a merge by
//! insertion makes of the same rows.
//!
//! `grow781 SEGMENT_FILE INDEX_DIR BASE QUERIES ROWS ADD BATCH`: the segment holds pool rows `0..ROWS` as ids `1..=ROWS`; `ADD` more rows
//! of `BASE` (two u32, then f32 rows) are added in batches of `BATCH`. With `ADD` of 20,000 or more, recall is measured too, and
//! `INDEX_DIR` (the index of that one segment, a copy that may be changed) takes the same rows by a merge.
use std::io::{Read, Seek, SeekFrom};
use tiervec::{Config, Scratch, SearchParams, Segment, TieredIndex};

const DIM: usize = 768;

/// the CPU time of this thread in seconds (0 where there is no such clock)
fn cpu() -> f64 {
    #[cfg(unix)]
    {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the call writes the one struct that it is given
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
        t.tv_sec as f64 + t.tv_nsec as f64 * 1e-9
    }
    #[cfg(not(unix))]
    0.0
}

fn rows(path: &str, from: usize, n: usize) -> Vec<f32> {
    let mut f = std::fs::File::open(path).unwrap();
    f.seek(SeekFrom::Start((8 + from * DIM * 4) as u64))
        .unwrap();
    let mut bytes = vec![0u8; n * DIM * 4];
    f.read_exact(&mut bytes).unwrap();
    let mut v: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    for row in v.as_chunks_mut::<DIM>().0 {
        let n = row.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-20);
        row.iter_mut().for_each(|x| *x /= n);
    }
    v
}

fn measure(
    name: &str,
    queries: &[f32],
    truth: &[Vec<i64>],
    mut search: impl FnMut(&[f32], &SearchParams<'_>, &mut Scratch) -> Vec<i64>,
) {
    for ef in [160, 192] {
        let params = SearchParams::new(10, ef).compact_ef(ef);
        let mut scratch = Scratch::new();
        let (mut times, mut found) = (Vec::new(), 0);
        for round in 0..6 {
            let c = cpu();
            found = 0;
            for (q, want) in queries.as_chunks::<DIM>().0.iter().zip(truth) {
                let got = search(q, &params, &mut scratch);
                found += got.iter().filter(|id| want.contains(id)).count();
            }
            if round > 0 {
                times.push((cpu() - c) / truth.len() as f64 * 1e6);
            }
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{name} ef {ef}: cpu_us {:.0} recall {:.4}",
            times[2],
            found as f64 / (truth.len() * 10) as f64
        );
    }
}

/// deletes: a tenth, then a fifth of the rows deleted, as tombstones alone and with the lists cut after every `batch` deletes
fn dead(grown: Segment, queries: &[f32], base: &str, n: usize, add: usize, batch: usize) {
    let total = n + add;
    let all = rows(base, 0, total);
    let mut bits = vec![0u64; total.div_ceil(64)];
    let mut cut = grown.grow(&[], 1).unwrap();
    let (mut x, mut gone) = (0x9E37_79B9_7F4A_7C15u64, 0usize);
    // DEAD=tombstones measures the tombstones alone, which is quicker
    let repair = std::env::var("DEAD").is_ok_and(|v| v != "tombstones");
    for share in [0.0, 0.1, 0.2, 0.3] {
        let mut spent = 0.0;
        while gone < (total as f64 * share) as usize {
            let mut here = 0;
            while here < batch {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let r = (x % total as u64) as usize;
                if bits[r >> 6] >> (r & 63) & 1 == 0 {
                    bits[r >> 6] |= 1 << (r & 63);
                    here += 1;
                    gone += 1;
                }
            }
            if repair {
                let c = cpu();
                cut = cut.cut(&bits).unwrap();
                spent += cpu() - c;
            }
        }
        println!(
            "cut the lists up to {:.0}% deleted: cpu {spent:.2} s",
            share * 100.0
        );
        let truth: Vec<Vec<i64>> = queries
            .as_chunks::<DIM>()
            .0
            .iter()
            .map(|q| {
                let mut top: Vec<(f32, i64)> = Vec::new();
                for (i, v) in all.as_chunks::<DIM>().0.iter().enumerate() {
                    if bits[i >> 6] >> (i & 63) & 1 != 0 {
                        continue;
                    }
                    let s: f32 = q.iter().zip(v).map(|(a, b)| a * b).sum();
                    if top.len() < 10 || s > top[9].0 {
                        let at = top.partition_point(|x| x.0 > s);
                        top.insert(at, (s, i as i64 + 1));
                        top.truncate(10);
                    }
                }
                top.into_iter().map(|x| x.1).collect()
            })
            .collect();
        let name = format!("{:.0}% deleted, tombstones only", share * 100.0);
        measure(&name, queries, &truth, |q, p, s| {
            grown
                .search_hidden(q, p, &bits, s)
                .iter()
                .map(|h| h.id)
                .collect()
        });
        if !repair {
            continue;
        }
        let name = format!("{:.0}% deleted, lists cut", share * 100.0);
        measure(&name, queries, &truth, |q, p, s| {
            cut.search_hidden(q, p, &bits, s)
                .iter()
                .map(|h| h.id)
                .collect()
        });
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (file, dir, base, queries) = (&a[0], &a[1], &a[2], &a[3]);
    let [n, add, batch] = [4, 5, 6].map(|i| a[i].parse::<usize>().unwrap());
    let old = Segment::load(file).unwrap();
    let queries = rows(queries, 1000, 500);
    let new = rows(base, n, add);
    let params = SearchParams::new(10, 192).compact_ef(192);
    let answers = |s: &Segment| -> Vec<Vec<(i64, u32)>> {
        let mut scratch = Scratch::new();
        queries
            .as_chunks::<DIM>()
            .0
            .iter()
            .map(|q| {
                s.search(q, &params, &mut scratch)
                    .unwrap()
                    .iter()
                    .map(|h| (h.id, h.score.to_bits()))
                    .collect()
            })
            .collect()
    };
    let before = answers(&old);
    // the first growth turns the lists into slots, once
    let c = cpu();
    let mut grown = old.grow(&[], 200).unwrap();
    println!("lists into slots, once: cpu {:.3} s", cpu() - c);
    let c = cpu();
    drop(grown.grow(&[], 200).unwrap());
    println!("a new version with no row: cpu {:.3} s", cpu() - c);
    let mut spent = Vec::new();
    for (b, part) in new.chunks(batch * DIM).enumerate() {
        let added: Vec<(i64, i64, &[f32])> = part
            .as_chunks::<DIM>()
            .0
            .iter()
            .enumerate()
            .map(|(i, v)| ((n + b * batch + i + 1) as i64, 1, v.as_slice()))
            .collect();
        let c = cpu();
        grown = grown.grow(&added, 200).unwrap();
        spent.push(cpu() - c);
    }
    let total: f64 = spent.iter().sum();
    spent.sort_by(f64::total_cmp);
    println!(
        "grew {add} rows in batches of {batch}: cpu {total:.2} s, median batch {:.3} s, {:.2} ms a row",
        spent[spent.len() / 2],
        total / add as f64 * 1e3
    );
    assert!(before == answers(&old), "the old segment answers as before");
    println!("the old segment answers as before");
    if add < 20_000 {
        return;
    }
    if std::env::var_os("DEAD").is_some() {
        return dead(grown, &queries, base, n, add, batch);
    }
    let all = rows(base, 0, n + add);
    let truth: Vec<Vec<i64>> = queries
        .as_chunks::<DIM>()
        .0
        .iter()
        .map(|q| {
            let mut top: Vec<(f32, i64)> = Vec::new();
            for (i, v) in all.as_chunks::<DIM>().0.iter().enumerate() {
                let s: f32 = q.iter().zip(v).map(|(a, b)| a * b).sum();
                if top.len() < 10 || s > top[9].0 {
                    let at = top.partition_point(|x| x.0 > s);
                    top.insert(at, (s, i as i64 + 1));
                    top.truncate(10);
                }
            }
            top.into_iter().map(|x| x.1).collect()
        })
        .collect();
    measure("as loaded", &queries, &truth, |q, p, s| {
        old.search(q, p, s).unwrap().iter().map(|h| h.id).collect()
    });
    let slots = old.grow(&[], 200).unwrap();
    measure("as loaded, lists as slots", &queries, &truth, |q, p, s| {
        slots
            .search(q, p, s)
            .unwrap()
            .iter()
            .map(|h| h.id)
            .collect()
    });
    measure("grown in place", &queries, &truth, |q, p, s| {
        grown
            .search(q, p, s)
            .unwrap()
            .iter()
            .map(|h| h.id)
            .collect()
    });
    let mut map: std::collections::BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, v) in [
        ("graph.sq8", "true"),
        ("graph.sq8Only", "true"),
        ("mergeMode", "INSERT"),
        ("tailLimit", "1000000"),
        ("maxSegments", "1"),
        ("buildThreads", "1"),
        ("oneBitWalk", "false"),
    ] {
        map.insert(k.into(), v.into());
    }
    let t = TieredIndex::open(dir, Config::from_map(map).unwrap()).unwrap();
    for (b, part) in new.chunks(batch * DIM).enumerate() {
        for (i, v) in part.as_chunks::<DIM>().0.iter().enumerate() {
            t.add((n + b * batch + i + 1) as i64, v).unwrap();
        }
    }
    let c = cpu();
    t.seal_now().unwrap();
    t.merge_now().unwrap();
    println!(
        "the same rows sealed and merged at once: cpu {:.2} s, segments {:?}",
        cpu() - c,
        t.stats().segment_sizes
    );
    measure("merged by insertion", &queries, &truth, |q, p, s| {
        t.search(q, p, s).unwrap().iter().map(|h| h.id).collect()
    });
}
