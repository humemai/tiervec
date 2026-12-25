//! A growth of a graph (`MergeMode::Grow`, `graph.flat`) loses no part of the rows (issue #752). In rows like text embeddings all vectors share
//! a large common part, and the row nearest to it is the entry of the graph. Rows that are near nothing else get one link, to that entry.
//! When one seal brought many of them, 0b6425f3 gave them all the slots of the entry's own list: no way from the entry to the other rows was
//! left, and a search with any beam found about 30 rows of 5,000. The stream has no kill, no save and no second thread.

use std::collections::BTreeMap;

use tiervec::{Config, MergeMode, Metric, Scratch, SearchParams, TieredIndex};

const DIM: usize = 64;
const TOPICS: u64 = 60;
/// Rows with this key or a higher one come with a change: one in four of them is near nothing but the common part.
const CHANGED: u64 = 1_000_000;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// About normal, of variance 1.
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

/// The common part, a topic, and noise of the row's own. Row 0 is almost the common part itself.
fn vector(key: u64) -> Vec<f32> {
    let (common, own) = (direction(1), direction(10_000 + key));
    let topic = direction(100 + key.wrapping_mul(0x9E37_79B9) % TOPICS);
    let alone = key >= CHANGED && key.wrapping_mul(2_654_435_761) >> 7 & 3 == 0;
    let (t, o) = match (key, alone) {
        (0, _) => (0.0, 0.05),
        (_, true) => (0.0, 1.0),
        _ => (0.7, 0.45),
    };
    (0..DIM)
        .map(|i| 2.0 * common[i] + t * topic[i] + o * own[i])
        .collect()
}

fn config() -> Config {
    let mut c = Config::defaults();
    c.graph.m = 16;
    c.graph.ef_construction = 64;
    c.graph.sq8 = true;
    c.graph.sq8_only = true;
    c.graph.flat = true;
    c.graph.pruned_degree = 28;
    c.graph.alpha = 1.1;
    c.merge_mode = MergeMode::Grow;
    c.dead_fraction = 0.1;
    c.build_threads = 1;
    c.tail_limit = 1_000_000;
    c.tail_age_ms = 0;
    c
}

fn build(rows: &BTreeMap<i64, u64>) -> TieredIndex {
    let t = TieredIndex::create(DIM, Metric::Cosine, config()).unwrap();
    for (&id, &key) in rows {
        t.add(id, &vector(key)).unwrap();
    }
    assert!(t.seal_now().unwrap());
    t
}

/// How many live rows a search for their own vector does not give among 10. The beam is half of the rows, so a row that it misses is one that
/// a walk hardly comes to.
fn lost(t: &TieredIndex, live: &BTreeMap<i64, u64>) -> usize {
    let beam = live.len() / 2;
    let params = SearchParams::new(10, beam).compact_ef(beam);
    let mut s = Scratch::new();
    live.iter()
        .filter(|&(&id, &key)| {
            let hits = t.search(&vector(key), &params, &mut s).unwrap();
            hits.iter().all(|h| h.id != id)
        })
        .count()
}

fn stream(rows: i64, seed: u64) {
    let mut live: BTreeMap<i64, u64> = (0..rows).map(|id| (id, id as u64)).collect();
    let t = build(&live);
    let mut rng = Rng(seed.wrapping_mul(0xBF58_476D_1CE4_E5B9) | 1);
    let mut ids: Vec<i64> = live.keys().copied().collect();
    let mut next = rows;
    for change in 0..rows / 8 {
        let at = (rng.next() >> 8) as usize % ids.len();
        let id = match rng.next() >> 20 & 15 {
            0..=5 => {
                next += 1;
                ids.push(next);
                next
            }
            6..=10 => ids[at],
            _ => {
                let id = ids.swap_remove(at);
                t.delete(id).unwrap();
                live.remove(&id);
                continue;
            }
        };
        let key = CHANGED * seed + change as u64;
        t.add(id, &vector(key)).unwrap();
        live.insert(id, key);
    }
    assert!(t.seal_now().unwrap());
    while t.maintain_step().unwrap().is_some() {}
    let (grown, fresh) = (lost(&t, &live), lost(&build(&live), &live));
    println!(
        "rows {rows}, seed {seed}: of {} rows a grown graph loses {grown}, a new build {fresh}",
        live.len()
    );
    assert!(
        grown <= fresh + live.len() / 100,
        "rows {rows}, seed {seed}: of {} rows a grown graph loses {grown}, a new build {fresh}",
        live.len()
    );
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_growth_with_many_rows_near_nothing_keeps_the_others_in_reach() {
    for (rows, seed) in [(2000, 1), (5000, 1)] {
        stream(rows, seed);
    }
}
