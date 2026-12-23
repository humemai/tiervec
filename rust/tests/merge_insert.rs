//! Merge by insertion (`mergeMode INSERT`, issue #446), as `MergeInsertTest` of the Java build checks it: over generations that each add a tenth
//! of the first size, with and without deletes and replaces in the large segment, the recall at 10 of the tier that inserts is at most `BOUND`
//! below the recall of a tier that rebuilds at every merge, on the same writes; every live id answers with its own vector and no deleted id
//! answers at all. A check of the graph at a small size: nothing here measures time or memory.

use std::collections::BTreeMap;

use tiervec::{Config, MergeMode, Metric, Scratch, SearchParams, SumOrder, TieredIndex};

const DIM: usize = 32;
const BASE: usize = 2000;
const PER_GENERATION: usize = BASE / 10;
const GENERATIONS: usize = 6;
const QUERIES: usize = 100;
const K: usize = 10;
const EF: usize = 40;
const BOUND: f64 = 0.02;

/// splitmix64 stream, one vector per serial number
fn vec_of(serial: u64) -> Vec<f32> {
    let mut z = serial.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x1234;
    (0..DIM)
        .map(|_| {
            z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = z;
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            x ^= x >> 31;
            ((x >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

fn tier(mode: MergeMode, sq8: bool) -> TieredIndex {
    let mut c = Config::defaults();
    c.build_threads = 1;
    c.merge_mode = mode;
    c.graph.ef_construction = 100;
    c.graph.sq8 = sq8;
    TieredIndex::create_with(DIM, Metric::Cosine, c, SumOrder::Scalar).unwrap()
}

fn cosine(a: &[f32], b: &[f32]) -> f64 {
    let dot: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| f64::from(*x) * f64::from(*y))
        .sum();
    let na: f64 = a.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    let nb: f64 = b.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    dot / (na * nb)
}

fn recall(t: &TieredIndex, live: &BTreeMap<i64, Vec<f32>>) -> f64 {
    let mut s = Scratch::new();
    let mut found = 0;
    for q in 0..QUERIES {
        let query = vec_of(5_000_000 + q as u64);
        let mut best: Vec<f64> = live.values().map(|v| cosine(&query, v)).collect();
        best.sort_by(f64::total_cmp);
        let kth = best[best.len() - K];
        for h in t.search(&query, &SearchParams::new(K, EF), &mut s).unwrap() {
            if cosine(&query, &live[&h.id]) >= kth - 1e-6 {
                found += 1;
            }
        }
    }
    found as f64 / (QUERIES * K) as f64
}

/// every live id answers with its own vector, and no id of `gone` answers at all
fn holds(
    t: &TieredIndex,
    live: &BTreeMap<i64, Vec<f32>>,
    gone: &BTreeMap<i64, Vec<f32>>,
    what: &str,
) {
    assert_eq!(t.len(), live.len(), "{what}: size");
    let mut s = Scratch::new();
    for (id, v) in live {
        let own = t.search(v, &SearchParams::new(5, 200), &mut s).unwrap();
        assert!(
            own.iter().any(|h| h.id == *id),
            "{what}: live id {id} is not found"
        );
    }
    for (id, v) in gone {
        let hits = t.search(v, &SearchParams::new(5, 200), &mut s).unwrap();
        assert!(
            hits.iter().all(|h| h.id != *id),
            "{what}: deleted id {id} is returned"
        );
    }
}

fn run(deletes: usize, sq8: bool) {
    let insert = tier(MergeMode::Insert, sq8);
    let rebuild = tier(MergeMode::Rebuild, sq8);
    let both = [&insert, &rebuild];
    let mut live: BTreeMap<i64, Vec<f32>> = BTreeMap::new();
    let mut gone: BTreeMap<i64, Vec<f32>> = BTreeMap::new();
    let (mut next_id, mut serial) = (0i64, 0u64);
    for _ in 0..BASE {
        let v = vec_of(serial);
        serial += 1;
        live.insert(next_id, v.clone());
        for t in both {
            t.add(next_id, &v).unwrap();
        }
        next_id += 1;
    }
    for t in both {
        t.seal_now().unwrap();
    }
    let mut z = 16u64;
    let mut pick = |n: usize| {
        z = z
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (z >> 33) as usize % n
    };
    for g in 1..=GENERATIONS {
        if deletes > 0 {
            let mut ids: Vec<i64> = live.keys().copied().collect();
            for i in 0..deletes + deletes / 5 {
                let j = i + pick(ids.len() - i);
                ids.swap(i, j);
            }
            for &id in &ids[..deletes] {
                gone.insert(id, live.remove(&id).unwrap());
                for t in both {
                    assert!(t.delete(id).unwrap());
                }
            }
            for &id in &ids[deletes..deletes + deletes / 5] {
                let v = vec_of(serial); // a replace: the new vector is in another input of the merge
                serial += 1;
                live.insert(id, v.clone());
                for t in both {
                    t.add(id, &v).unwrap();
                }
            }
        }
        for _ in 0..PER_GENERATION {
            let v = vec_of(serial);
            serial += 1;
            live.insert(next_id, v.clone());
            for t in both {
                t.add(next_id, &v).unwrap();
            }
            next_id += 1;
        }
        for t in both {
            t.seal_now().unwrap();
            assert!(t.merge_now().unwrap());
            assert_eq!(t.segment_count(), 1);
        }
        holds(&insert, &live, &gone, &format!("insert, generation {g}"));
        let (a, b) = (recall(&insert, &live), recall(&rebuild, &live));
        assert!(
            a >= b - BOUND,
            "generation {g}: recall {a:.4} of insert, {b:.4} of rebuild"
        );
    }
}

#[test]
fn recall_of_insert_stays_within_the_bound_of_a_rebuild_without_deletes() {
    run(0, false);
}

#[test]
fn recall_of_insert_stays_within_the_bound_of_a_rebuild_with_deletes_and_replaces() {
    run(100, false);
}

#[test]
fn recall_of_insert_stays_within_the_bound_of_a_rebuild_with_sq8_codes() {
    run(100, true);
}

/// Issue #809: a large segment and many merges of small ones beside it, with deletes and updates of both. Each of these merges copies the
/// graph of the small segment that the last one made.
#[test]
fn many_small_merges_stay_within_the_bound_of_rebuilds() {
    const LARGE: i64 = 4000;
    const ROUNDS: usize = 55;
    let small_tier = |mode| {
        let mut c = Config::defaults();
        c.build_threads = 1;
        c.merge_mode = mode;
        c.graph.ef_construction = 100;
        c.merge_trigger_ratio = 0.0; // the large segment stays as it is
        TieredIndex::create_with(DIM, Metric::Cosine, c, SumOrder::Scalar).unwrap()
    };
    let insert = small_tier(MergeMode::Insert);
    let rebuild = small_tier(MergeMode::Rebuild);
    let both = [&insert, &rebuild];
    let mut live: BTreeMap<i64, Vec<f32>> = BTreeMap::new();
    let mut gone: BTreeMap<i64, Vec<f32>> = BTreeMap::new();
    let (mut next_id, mut serial) = (0i64, 0u64);
    let mut add = |live: &mut BTreeMap<i64, Vec<f32>>, id: i64| {
        let v = vec_of(serial);
        serial += 1;
        live.insert(id, v.clone());
        for t in both {
            t.add(id, &v).unwrap();
        }
    };
    while next_id < LARGE {
        add(&mut live, next_id);
        next_id += 1;
    }
    for t in both {
        t.seal_now().unwrap();
    }
    for round in 0..=ROUNDS {
        for _ in 0..40 {
            add(&mut live, next_id);
            next_id += 1;
        }
        // updates and deletes, most of them of rows of the small segments
        let recent = (next_id - LARGE) as u64;
        for k in 0..12u64 {
            let mixed = (round as u64 * 97 + k * 7919).wrapping_mul(0x9E37_79B9) >> 7;
            let id = if k % 4 == 0 {
                (mixed % LARGE as u64) as i64
            } else {
                LARGE + (mixed % recent) as i64
            };
            if !live.contains_key(&id) {
                continue;
            }
            if k % 2 == 0 {
                add(&mut live, id);
            } else {
                gone.insert(id, live.remove(&id).unwrap());
                for t in both {
                    assert!(t.delete(id).unwrap());
                }
            }
        }
        for t in both {
            t.seal_now().unwrap();
            assert_eq!(t.merge_if_due().unwrap(), round > 0, "round {round}");
            assert_eq!(t.segment_count(), 2);
        }
        if round % 5 == 0 {
            let what = format!("insert, round {round}");
            holds(&insert, &live, &gone, &what);
            let (a, b) = (recall(&insert, &live), recall(&rebuild, &live));
            assert!(a >= b - BOUND, "{what}: recall {a:.4}, of rebuild {b:.4}");
        }
    }
    assert_eq!(
        insert.stats().big_merges,
        0,
        "a merge took the large segment"
    );
    let (copied, built) = (
        insert.stats().merged_vectors,
        rebuild.stats().merged_vectors,
    );
    assert!(
        copied * 2 < built,
        "the graphs were not kept: {copied} rows inserted, {built} by rebuilds"
    );
}
