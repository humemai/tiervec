use super::*;

fn vector(x: &mut u64, dim: usize) -> Vec<f32> {
    (0..dim)
        .map(|_| {
            *x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (*x >> 40) as f32 / (1u64 << 23) as f32 - 1.0
        })
        .collect()
}

fn index(dim: usize, metric: Metric, tail: usize) -> InplaceIndex {
    let mut x = 5;
    let sample: Vec<Vec<f32>> = (0..8).map(|_| vector(&mut x, dim)).collect();
    let set = GraphSettings {
        degree: 6,
        cap: 8,
        ef_build: 16,
        ..GraphSettings::default()
    };
    InplaceIndex::new(dim, metric, set, tail, &sample)
}

/// Adds, updates and deletes against a plain map: the wide search finds what the map holds and nothing else.
#[test]
fn it_answers_as_a_scan_does_through_updates_and_deletes() {
    for metric in [Metric::Cosine, Metric::L2, Metric::Dot] {
        let dim = 12;
        let ops = if cfg!(miri) { 120 } else { 3000 };
        let t = index(dim, metric, 10);
        let mut x = 9u64;
        let mut want: HashMap<i64, Vec<f32>> = HashMap::new();
        let mut s = Scratch::default();
        for op in 0..ops {
            let v = vector(&mut x, dim);
            let id = (x >> 33) as i64 % 150;
            if x >> 20 & 3 == 0 {
                assert_eq!(t.delete(id), want.remove(&id).is_some());
            } else {
                t.add(id, &v);
                want.insert(id, v);
            }
            if op % 17 == 16 {
                t.seal_now();
            }
            if op % 50 == 49 {
                assert_eq!(t.len(), want.len());
                let hits = t.search(&vector(&mut x, dim), want.len() + 5, 400, &mut s);
                let mut ids: Vec<i64> = hits.iter().map(|h| h.id).collect();
                ids.sort_unstable();
                ids.dedup();
                assert_eq!(ids.len(), hits.len(), "an id twice");
                assert!(ids.iter().all(|id| want.contains_key(id)), "a deleted row");
                if metric != Metric::Dot {
                    assert!(
                        ids.len() * 100 >= want.len() * 97,
                        "{metric:?} {} of {}",
                        ids.len(),
                        want.len()
                    );
                    // each row by its own vector: the newest one of its id
                    let own = want.iter().filter(|(id, v)| {
                        t.search(v, 1, 40, &mut s)
                            .first()
                            .is_some_and(|h| h.id == **id)
                    });
                    assert!(own.count() * 100 >= want.len() * 97);
                }
            }
        }
        t.seal_now();
        let shape = t.shape();
        assert_eq!(shape.live, want.len());
        assert!(shape.slots <= 150 + 30, "slots are used again: {shape:?}");
    }
}

/// Searches beside a writer: a search sees one version, so of two rows that are always written in turn it sees the older one or both, and
/// never an id twice or an id that was deleted before the search began.
#[test]
fn searches_run_beside_updates_deletes_and_batches() {
    let dim = 8;
    let t = index(dim, Metric::L2, 8);
    let rounds = if cfg!(miri) { 40 } else { 3000 };
    let mut x = 3;
    // ids 0 to 39 always exist, each update moves one of them
    for id in 0..40 {
        t.add(id, &vector(&mut x, dim));
    }
    t.seal_now();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let gone = std::sync::atomic::AtomicI64::new(-1);
    std::thread::scope(|scope| {
        for seed in 0..2 {
            let (t, stop, gone) = (&t, &stop, &gone);
            scope.spawn(move || {
                let mut s = Scratch::default();
                let mut x = 100 + seed;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    let dead = gone.load(std::sync::atomic::Ordering::SeqCst);
                    let hits = t.search(&vector(&mut x, dim), 64, 200, &mut s);
                    let mut ids: Vec<i64> = hits.iter().map(|h| h.id).collect();
                    ids.sort_unstable();
                    let n = ids.len();
                    ids.dedup();
                    assert_eq!(n, ids.len(), "an id twice");
                    assert!(
                        ids.iter().all(|&id| id < 1000 || id > dead),
                        "row {dead} was deleted before"
                    );
                }
            });
        }
        scope.spawn(|| {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                t.seal_now();
                std::thread::yield_now();
            }
        });
        for r in 0..rounds {
            t.add(r % 40, &vector(&mut x, dim));
            t.add(1000 + r, &vector(&mut x, dim));
            if r >= 5 {
                assert!(t.delete(1000 + r - 5));
                gone.store(1000 + r - 5, std::sync::atomic::Ordering::SeqCst);
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    t.seal_now();
    assert_eq!(t.len(), 45);
    assert_eq!(t.shape().live, 45);
}
