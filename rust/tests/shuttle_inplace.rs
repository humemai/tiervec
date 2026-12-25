//! Shuttle on the graph that is edited where it lies (tiervec#752, research), under many random schedules:
//! `RUSTFLAGS="--cfg shuttle" cargo test --release --test shuttle_inplace`.
//!
//! Two writers, a maintainer (repairs and batches) and a searcher. The rows 0 to 7 are updated and are there at every moment; the rows from
//! 100 on live for a while each.
#![cfg(shuttle)]

use shuttle::sync::Arc;
use shuttle::sync::atomic::{AtomicI64, Ordering};
use shuttle::thread;
use tiervec::Metric;
use tiervec::inplace::{GraphSettings, InplaceIndex, Scratch};

const KEPT: i64 = 8;

fn row(x: i64) -> [f32; 2] {
    let a = (x * 37 % 101) as f32 / 16.0;
    [a, (x * 53 % 97) as f32 / 16.0]
}

fn schedule() {
    let set = GraphSettings {
        degree: 3,
        cap: 4,
        ef_build: 8,
        ..GraphSettings::default()
    };
    let sample: Vec<Vec<f32>> = (0..4).map(|x| row(x).to_vec()).collect();
    let t = InplaceIndex::new(2, Metric::L2, set, 3, &sample).repair_later(2);
    for id in 0..KEPT {
        t.add(id, &row(id));
    }
    t.seal_now();
    let t = Arc::new(t);
    let gone = Arc::new(AtomicI64::new(100));
    let updates = {
        let t = t.clone();
        thread::spawn(move || {
            for i in 0..8 {
                t.add(i * 3 % KEPT, &row(200 + i));
            }
        })
    };
    let passing = {
        let (t, gone) = (t.clone(), gone.clone());
        thread::spawn(move || {
            for id in 100..106 {
                t.add(id, &row(id));
                if id >= 102 {
                    assert!(t.delete(id - 2));
                    gone.store(id - 1, Ordering::Release);
                }
            }
        })
    };
    let care = {
        let t = t.clone();
        thread::spawn(move || {
            for _ in 0..4 {
                t.repair_now(2);
                t.seal_now();
            }
        })
    };
    let mut s = Scratch::default();
    for i in 0..6 {
        let low = gone.load(Ordering::Acquire);
        let hits = t.search(&row(300 + i), 40, 40, &mut s);
        let mut ids: Vec<i64> = hits.iter().map(|h| h.id).collect();
        ids.sort_unstable();
        assert!(ids.windows(2).all(|w| w[0] < w[1]), "an id twice: {ids:?}");
        assert_eq!(
            ids.iter().filter(|&&id| id < KEPT).count(),
            KEPT as usize,
            "a row that is always there is missing: {ids:?}"
        );
        assert!(
            !ids.iter().any(|&id| (100..low).contains(&id)),
            "a deleted row came back: {ids:?}, below {low}"
        );
    }
    for h in [updates, passing, care] {
        h.join().unwrap();
    }
    t.repair_now(usize::MAX);
    t.seal_now();
    let shape = t.shape();
    assert_eq!(
        (shape.live, shape.unreachable, shape.broken),
        (t.len(), 0, 0)
    );
}

#[test]
fn searches_beside_writes_batches_and_repairs() {
    shuttle::check_random(schedule, 4000);
}
