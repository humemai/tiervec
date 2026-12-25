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

/// A search on one thread beside updates, deletes, batches and repairs on others: a row that is always there is always found, once, and a
/// deleted one never comes back.
#[test]
fn a_search_beside_writes_and_maintenance() {
    use std::sync::atomic::{AtomicBool, AtomicI64};
    let dim = 6;
    let (rounds, rows) = if cfg!(miri) { (30, 6) } else { (20_000, 60) };
    let t = index(dim, Metric::L2, 5).repair_later(8);
    let mut x = 3;
    let first: Vec<Vec<f32>> = (0..rows).map(|_| vector(&mut x, dim)).collect();
    for (id, v) in first.iter().enumerate() {
        t.add(id as i64, v);
    }
    let stop = AtomicBool::new(false);
    // ids from `rows` on live once, in order: those below this one are gone
    let gone = AtomicI64::new(rows as i64);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                t.repair_now(3);
                if t.pending() >= 5 {
                    t.seal_now();
                }
                std::thread::yield_now();
            }
        });
        for seed in 0..2u64 {
            let (t, stop, gone) = (&t, &stop, &gone);
            scope.spawn(move || {
                let mut x = 77 + seed;
                let mut s = Scratch::default();
                while !stop.load(Ordering::Relaxed) {
                    let low = gone.load(Ordering::Acquire);
                    let hits = t.search(&vector(&mut x, dim), rows + 20, 300, &mut s);
                    let mut ids: Vec<i64> = hits.iter().map(|h| h.id).collect();
                    ids.sort_unstable();
                    let all = ids.len();
                    ids.dedup();
                    assert_eq!(ids.len(), all, "an id twice");
                    let kept = ids.iter().filter(|&&id| id < rows as i64).count();
                    assert_eq!(kept, rows, "a row that was always there is missing");
                    let back = ids.iter().find(|&&id| id >= rows as i64 && id < low);
                    assert_eq!(back, None, "a deleted row, below {low}");
                }
            });
        }
        for round in 0..rounds {
            t.add((x >> 33) as i64 % rows as i64, &vector(&mut x, dim));
            let new = rows as i64 + round;
            t.add(new, &vector(&mut x, dim));
            if round >= 10 {
                assert!(t.delete(new - 10));
                gone.store(new - 9, Ordering::Release);
            }
        }
        stop.store(true, Ordering::Relaxed);
    });
    t.repair_now(usize::MAX);
    t.seal_now();
    let shape = t.shape();
    assert_eq!(shape.live, t.len());
    assert_eq!((shape.unreachable, shape.broken), (0, 0));
}

/// The tier with `graph.inPlace`: the calls of a program that times it, and what it saved comes back.
#[test]
#[cfg_attr(miri, ignore)] // files
fn a_tier_runs_on_the_graph_in_place() {
    use crate::{Config, IdVector, SearchParams, TieredIndex};
    let cfg = Config::from_map([
        ("graph.inPlace", "true"),
        ("graph.sq8", "true"),
        ("graph.sq8Only", "true"),
        ("graph.prunedDegree", "28"),
        ("tailLimit", "50"),
        ("smallLimit", "100"),
    ])
    .unwrap();
    let dim = 12;
    let mut x = 4;
    let mut sc = crate::Scratch::default();
    for start in [0usize, 700] {
        let t = TieredIndex::create(dim, Metric::Cosine, cfg.clone()).unwrap();
        let mut want: HashMap<i64, Vec<f32>> = HashMap::new();
        for id in 0..start as i64 {
            want.insert(id, vector(&mut x, dim));
        }
        let rows = |w: &HashMap<i64, Vec<f32>>| -> Vec<IdVector> {
            w.iter()
                .map(|(&id, v)| IdVector { id, v: v.clone() })
                .collect()
        };
        if start > 0 {
            t.rebuild_from(rows(&want)).unwrap();
            let twice = rows(&want).into_iter().chain(rows(&want));
            assert!(t.rebuild_from(twice).is_err());
        }
        for id in 700..1300 {
            let v = vector(&mut x, dim);
            t.add(id, &v).unwrap();
            want.insert(id, v);
            if id % 3 == 0 {
                assert_eq!(
                    t.delete(id - 650).unwrap(),
                    want.remove(&(id - 650)).is_some()
                );
            }
            t.maintain_step().unwrap();
        }
        while t.maintain_step().unwrap().is_some() {}
        assert!(t.stats().seals > 5);
        let check = |t: &TieredIndex, sc: &mut crate::Scratch, x: &mut u64| {
            assert_eq!(t.len(), want.len());
            let q = vector(x, dim);
            let all = t
                .search(&q, &SearchParams::new(want.len(), 2000), sc)
                .unwrap();
            assert_eq!(all.len(), want.len());
            assert!(all.iter().all(|h| want.contains_key(&h.id)));
            let third = |id: i64| id % 3 == 1;
            let some = SearchParams::new(10, 40).filter(&third);
            let some = t.search(&q, &some, sc).unwrap();
            assert_eq!(some.len(), 10);
            assert!(some.iter().all(|h| third(h.id)));
        };
        check(&t, &mut sc, &mut x);
        let dir =
            std::env::temp_dir().join(format!("tiervec-inplace-{start}-{}", std::process::id()));
        t.checkpoint(&dir).unwrap();
        let back = TieredIndex::open(&dir, cfg.clone()).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        check(&back, &mut sc, &mut x);
        back.add(5000, &want[&1299]).unwrap();
        assert!(back.delete(5000).unwrap());
        check(&back, &mut sc, &mut x);
    }
}

/// Streams of updates and of deletes, one at a time and many at once: every row stays within reach of the start, at every step.
#[test]
fn every_row_stays_within_reach() {
    let seeds = if cfg!(miri) { 1 } else { 60 };
    for seed in 0..seeds {
        // tight groups, which the neighbor rule links among themselves
        let dim = 4;
        let n = if cfg!(miri) { 40 } else { 600 };
        let mut x = 1000 + seed;
        let near = |x: &mut u64, group: u64| -> Vec<f32> {
            let mut c = group * 77 + 5;
            let (at, off) = (vector(&mut c, dim), vector(x, dim));
            at.iter()
                .zip(off)
                .map(|(a, b)| a * 10.0 + b * 0.01)
                .collect()
        };
        let set = GraphSettings {
            degree: 4,
            cap: 5,
            ef_build: 8,
            ..GraphSettings::default()
        };
        let sample = vec![near(&mut x, 0)];
        let t = InplaceIndex::new(dim, Metric::L2, set, 50, &sample).repair_later(200);
        let whole = |t: &InplaceIndex, what: &str| {
            let s = t.shape();
            assert_eq!(
                (s.unreachable, s.broken),
                (0, 0),
                "seed {seed}, {what}: {s:?}"
            );
        };
        for id in 0..n {
            t.add(id, &near(&mut x, id as u64 % 9));
            if id % 50 == 49 {
                t.seal_now();
            }
        }
        whole(&t, "loaded");
        for step in 0..8 {
            for _ in 0..n / 4 {
                let group = x >> 40 & 15;
                let v = near(&mut x, group);
                t.add((x >> 33) as i64 % n, &v);
            }
            t.seal_now();
            whole(&t, "updated");
            t.repair_now(usize::MAX);
            whole(&t, "repaired");
            // a whole group, or half of the rows, at once
            let goes = |id: i64| match step % 2 {
                0 => id % 9 == step / 2,
                _ => id % 2 == 0,
            };
            let gone: Vec<i64> = (0..n).filter(|&id| goes(id)).collect();
            t.apply(&[], &gone);
            whole(&t, "deleted");
            for id in gone {
                t.add(id, &near(&mut x, id as u64 % 9));
            }
            t.seal_now();
            whole(&t, "added again");
        }
    }
}

/// The code of a deleted row is gone from its slot once no search is inside that could read it.
#[test]
fn a_deleted_vector_leaves_no_code() {
    let t = index(12, Metric::L2, 10);
    let mut x = 8;
    for id in 0..30 {
        t.add(id, &vector(&mut x, 12));
        t.seal_now();
    }
    let inside = t.graph.store.enter();
    let slot = lock(&t.writer)
        .slots
        .get(17, |s| t.view.load().table.id(s))
        .unwrap();
    assert!(t.delete(17));
    let view = t.view.load();
    // SAFETY: nothing writes in this test
    let code = || unsafe { view.table.code(slot) }.to_vec();
    assert!(code().iter().any(|&c| c != 0));
    drop(inside);
    t.repair_now(0);
    assert!(code().iter().all(|&c| c == 0));
}

/// One person's rows go, 1% and then 10% of all: after the maintenance, a save, and a close, no file holds a code, a vector, or an id of them.
#[test]
#[cfg_attr(miri, ignore)] // files
fn a_removed_person_is_in_no_file() {
    use crate::{Config, IdVector, SearchParams, TieredIndex};
    let cfg = Config::from_map([
        ("graph.inPlace", "true"),
        ("graph.sq8", "true"),
        ("graph.sq8Only", "true"),
        ("graph.prunedDegree", "28"),
        ("tailLimit", "300"),
    ])
    .unwrap();
    let (dim, n) = (64, 4000i64);
    let id = |i: i64| 0x5EED_1DEA_0000_0000 + i;
    let mut x = 21;
    let mut rows: Vec<(i64, Vec<f32>)> = (0..n).map(|i| (id(i), vector(&mut x, dim))).collect();
    let dir = std::env::temp_dir().join(format!("tiervec-person-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut t = TieredIndex::create(dim, Metric::Cosine, cfg.clone()).unwrap();
    // the last rows stay in the tail
    let (built, added) = rows.split_at(3800);
    let each = built.iter().map(|(id, v)| IdVector {
        id: *id,
        v: v.clone(),
    });
    t.rebuild_from(each).unwrap();
    for (id, v) in added {
        t.add(*id, v).unwrap();
    }
    for every in [100, 10] {
        let index = t.inplace_index().unwrap();
        // what a file could hold of a row: its code, or its vector as the tail keeps it, and its id
        let mut parts: Vec<Vec<u8>> = Vec::new();
        let tail: HashMap<i64, Vec<f32>> = index.tail_live().into_iter().collect();
        let mut kept = Vec::new();
        let mut gone = 0;
        for (i, (id, v)) in rows.drain(..).enumerate() {
            if i % every != 0 {
                kept.push((id, v));
                continue;
            }
            match tail.get(&id) {
                Some(v) => parts.push(v.iter().flat_map(|x| x.to_le_bytes()).collect()),
                None => {
                    let table = Arc::clone(&index.view.load().table);
                    let slot = lock(&index.writer).slots.get(id, |s| table.id(s)).unwrap();
                    // SAFETY: nothing writes in this test
                    let code = unsafe { table.code(slot) };
                    parts.push(code.iter().map(|&c| c as u8).collect());
                }
            }
            parts.push(id.to_le_bytes().to_vec());
            assert!(t.delete(id).unwrap());
            gone += 1;
        }
        rows = kept;
        assert!(gone * every >= rows.len());
        drop(index);
        // how many of the parts are somewhere in the files
        let found = |parts: &[Vec<u8>]| -> usize {
            let mut by: HashMap<&[u8], Vec<usize>> = HashMap::new();
            for (i, p) in parts.iter().enumerate() {
                by.entry(&p[..8]).or_default().push(i);
            }
            let mut seen = std::collections::HashSet::new();
            for f in std::fs::read_dir(&dir).unwrap() {
                let bytes = std::fs::read(f.unwrap().path()).unwrap();
                for at in 0..bytes.len().saturating_sub(7) {
                    for &i in by.get(&bytes[at..at + 8]).into_iter().flatten() {
                        if bytes[at..].starts_with(&parts[i]) {
                            seen.insert(i);
                        }
                    }
                }
            }
            seen.len()
        };
        while t.maintain_step().unwrap().is_some() {}
        t.checkpoint(&dir).unwrap();
        t.close();
        drop(t);
        assert_eq!(found(&parts), 0, "{gone} rows are gone");
        // the search for them works: an id that stays is there
        assert_eq!(found(&[rows[5].0.to_le_bytes().to_vec()]), 1);
        t = TieredIndex::open(&dir, cfg.clone()).unwrap();
        assert_eq!(t.len(), rows.len());
        let mut s = crate::Scratch::default();
        for (id, v) in rows.iter().step_by(97) {
            let hit = t.search(v, &SearchParams::new(1, 60), &mut s).unwrap();
            assert_eq!(hit[0].id, *id);
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
