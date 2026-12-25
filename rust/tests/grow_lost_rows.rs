//! Every live row is found by its own vector while a graph grows (`MergeMode::Grow`, tiervec#752). An ordinary stream of adds, updates and
//! deletes, sealed in batches, on rows like those of a text embedding: clusters around a common mean, and some rows far from all others,
//! whose nearest row is one near the mean. Such a row gets one link, to a row that every other one of them links to too.

use std::collections::BTreeMap;

use tiervec::{Config, MergeMode, Metric, Scratch, SearchParams, TieredIndex};

const DIM: usize = 64;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// about normal, of variance 1
    fn normal(&mut self) -> f32 {
        let sum: f32 = (0..6)
            .map(|_| (self.next() >> 40) as f32 / (1u64 << 24) as f32)
            .sum();
        (sum - 3.0) * std::f32::consts::SQRT_2
    }
}

fn direction(key: u64) -> Vec<f32> {
    let mut rng = Rng(key.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03);
    (0..DIM).map(|_| rng.normal()).collect()
}

/// the row `key`: the mean of all, one of 60 topics, and noise of its own; one in eight has much of it and no topic
fn vector(key: u64) -> Vec<f32> {
    let (mean, topic, own) = (
        direction(1),
        direction(100 + key.wrapping_mul(0x9E37_79B9) % 60),
        direction(10_000 + key),
    );
    let far = key.wrapping_mul(2_654_435_761) >> 7 & 7 == 0;
    let (t, o) = if far { (0.0, 1.0) } else { (0.7, 0.45) };
    (0..DIM)
        .map(|i| 0.8 * mean[i] + t * topic[i] + o * own[i])
        .collect()
}

fn config(flat: bool) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 16;
    c.graph.ef_construction = 64;
    c.graph.sq8 = true;
    c.graph.sq8_only = true;
    if flat {
        c.graph.flat = true;
        c.graph.pruned_degree = 28;
        c.graph.alpha = 1.1;
    }
    c.merge_mode = MergeMode::Grow;
    c.dead_fraction = 0.1;
    c.build_threads = 1;
    c.tail_limit = 1_000_000;
    c.tail_age_ms = 0;
    c
}

/// the ids that a search for their own vector does not give among 10
fn lost(t: &TieredIndex, live: &BTreeMap<i64, u64>, beam: usize) -> Vec<i64> {
    let params = SearchParams::new(10, beam).compact_ef(beam);
    let mut s = Scratch::new();
    live.iter()
        .filter(|&(&id, &key)| {
            let hits = t.search(&vector(key), &params, &mut s).unwrap();
            assert!(hits.iter().all(|h| live.contains_key(&h.id)));
            hits.iter().all(|h| h.id != id)
        })
        .map(|(&id, _)| id)
        .collect()
}

fn stream(rows: i64, flat: bool, seed: u64) {
    let t = TieredIndex::create(DIM, Metric::Cosine, config(flat)).unwrap();
    let mut live: BTreeMap<i64, u64> = (0..rows).map(|id| (id, id as u64)).collect();
    for (&id, &key) in &live {
        t.add(id, &vector(key)).unwrap();
    }
    t.seal_now().unwrap();
    let mut rng = Rng(seed.wrapping_mul(0xBF58_476D_1CE4_E5B9) | 1);
    let mut next = rows;
    let mut key = 1_000_000 * seed;
    let mut ids: Vec<i64> = live.keys().copied().collect();
    let batch = (rows / 8).clamp(200, 700);
    for round in 0..8 {
        for _ in 0..batch {
            let at = (rng.next() >> 8) as usize % ids.len();
            key += 1;
            let id = match rng.next() >> 20 & 15 {
                0..=5 => {
                    ids.push(next);
                    next += 1;
                    next - 1
                }
                6..=10 => ids[at],
                _ => {
                    let id = ids.swap_remove(at);
                    t.delete(id).unwrap();
                    live.remove(&id);
                    continue;
                }
            };
            t.add(id, &vector(key)).unwrap();
            live.insert(id, key);
        }
        t.seal_now().unwrap();
        while t.maintain_step().unwrap().is_some() {}
        if round != 0 && round != 7 {
            continue;
        }
        let counts: Vec<usize> = [10, 32, 64, 128, 320]
            .map(|b| lost(&t, &live, b).len())
            .into();
        if round != 0 && round != 7 {
            continue;
        }
        let fresh = TieredIndex::create(DIM, Metric::Cosine, config(flat)).unwrap();
        for (&id, &key) in &live {
            fresh.add(id, &vector(key)).unwrap();
        }
        fresh.seal_now().unwrap();
        let built: Vec<usize> = [10, 32, 64, 128, 320]
            .map(|b| lost(&fresh, &live, b).len())
            .into();
        println!("FRESH {built:?}");
        println!(
            "rows {rows} flat {flat} seed {seed} round {round} live {} lost at beam 10,32,64,128,320: {counts:?}",
            live.len()
        );
    }
}

#[test]
fn explore() {
    for rows in [1000, 5000] {
        for flat in [true, false] {
            stream(rows, flat, 1);
        }
    }
}
