//! Against the wrapped copies that test.sh makes: a differential test against brute force, the limit, a search during moves, a panic at the
//! boundary, and recall with a full list against an empty one on real vectors.
#[path = "../../../src/ffi.rs"]
#[allow(dead_code)]
mod ffi;

use ffi::{Adapter, Index};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

const DIM: usize = 24;
const THREADS: u32 = 2;

fn var(k: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| panic!("{k} is not set: run test.sh"))
}
/// The wrapped adapters under test: FAISS (searches and moves take turns) and diskann3-store (searches beside writes).
fn wrapped() -> Vec<Arc<Adapter>> {
    ["WRAP_FAISS", "WRAP_DISKANN"]
        .iter()
        .map(|k| Adapter::load(&var(k)).unwrap())
        .collect()
}
// scalar_std: the codes of diskann3-store clip at that many standard deviations, and the made-up rows reach 3.5 of them
fn params(a: &Adapter, extra: &str) -> String {
    let inner = if a.caps.name.starts_with("faiss") {
        r#""index":"hnswsq","M":16,"rerank_k":0,"ef_construction":200"#
    } else {
        r#""repr":"scalar","bits":8,"rerank":"none","R":28,"max_degree":32,"L_build":100,"alpha":1.2,"scalar_std":6.0,"capacity_hint":40000"#
    };
    format!("{{{inner}{extra}}}")
}
fn max_effort(a: &Adapter) -> f64 {
    a.caps
        .effort_grid
        .iter()
        .copied()
        .fold(0.0, f64::max)
        .min(768.0)
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn vector(&mut self) -> Vec<f32> {
        (0..DIM)
            .map(|_| {
                let u: f32 = (0..4)
                    .map(|_| (self.next() >> 40) as f32 / (1u64 << 24) as f32)
                    .sum();
                (u - 2.0) * 1.7
            })
            .collect()
    }
}

fn dist(a: &[f32], b: &[f32], cos: bool) -> f64 {
    let dot: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| f64::from(*x) * f64::from(*y))
        .sum();
    if cos {
        let l = |v: &[f32]| v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
        1.0 - dot / (l(a) * l(b))
    } else {
        a.iter()
            .zip(b)
            .map(|(x, y)| f64::from(*x - *y).powi(2))
            .sum()
    }
}

/// id -> (vector, tag)
type Model = BTreeMap<u64, (Vec<f32>, Option<u32>)>;

fn truth(m: &Model, q: &[f32], k: usize, cos: bool, tag: Option<u32>) -> Vec<u64> {
    let mut d: Vec<(f64, u64)> = m
        .iter()
        .filter(|(_, v)| tag.is_none() || v.1 == tag)
        .map(|(id, v)| (dist(q, &v.0, cos), *id))
        .collect();
    d.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    d.iter().take(k).map(|x| x.1).collect()
}

fn stat(ix: &Index, k: &str) -> u64 {
    let v: serde_json::Value = serde_json::from_str(&ix.stats().unwrap()).unwrap();
    v[k].as_u64().unwrap_or_else(|| panic!("no {k} in {v}"))
}

/// Every result is a live row (of the tag), once, with the distance of its CURRENT vector; returns the recall of this query.
fn check(a: &Adapter, ix: &Index, m: &Model, q: &[f32], cos: bool, tag: Option<u32>) -> f64 {
    let k = 10;
    let (ids, ds) = match tag {
        None => ix.search(q, k, max_effort(a)).unwrap(),
        Some(t) => {
            let ids = ix.search_filtered(q, k, max_effort(a), t).unwrap();
            let ds = ids.iter().map(|i| dist(q, &m[i].0, cos) as f32).collect();
            (ids, ds)
        }
    };
    assert_eq!(
        ids.iter().collect::<HashSet<_>>().len(),
        ids.len(),
        "an id twice"
    );
    // the driver's loader returns no distances for a filtered search, so those above are exact ones, in the order of the adapter's own
    assert!(
        tag.is_some() || ds.windows(2).all(|w| w[0] <= w[1]),
        "not ascending: {ds:?}"
    );
    for (id, d) in ids.iter().zip(&ds) {
        let row = m
            .get(id)
            .unwrap_or_else(|| panic!("removed id {id} returned"));
        if let Some(t) = tag {
            assert_eq!(row.1, Some(t), "id {id} has another tag");
        }
        let exact = dist(q, &row.0, cos);
        assert!(
            (f64::from(*d) - exact).abs() <= 0.02 + 0.08 * exact,
            "id {id}: distance {d}, its vector is at {exact}: an old vector?"
        );
    }
    let t = truth(m, q, k, cos, tag);
    if t.is_empty() {
        return 1.0;
    }
    t.iter().filter(|i| ids.contains(i)).count() as f64 / t.len() as f64
}

fn replace(ix: &Index, a: &Adapter, id: u64, v: &[f32], tag: Option<u32>) {
    if a.caps.native_update {
        ix.update(id, v).unwrap();
    } else {
        ix.remove(id).unwrap();
        match tag {
            Some(t) => ix.add_tagged(id, v, t).unwrap(),
            None => ix.add(id, v).unwrap(),
        }
    }
}

#[test]
fn differential() {
    let dir = std::path::PathBuf::from(var("TEST_DIR"));
    for a in wrapped() {
        for cos in [false, true] {
            let tagged = a.tagged.is_some();
            let mut r = Rng(7 + u64::from(cos));
            let p = params(&a, r#","list_limit":64"#);
            let mut ix = a.open(DIM as u32, i32::from(cos), &p, THREADS).unwrap();
            let mut m = Model::new();
            let (mut ids, mut vs, mut tags) = (Vec::new(), Vec::new(), Vec::new());
            for id in 0..600u64 {
                // rows at the ends of the range, for L2 (all 3.4) and for cosine (one dimension each): the inner library trains its codes on
                // these rows, and a later value outside what it saw would be clipped, which looks like the distance of an old vector
                let v = match id as usize {
                    i if i < 2 * DIM => {
                        let mut v = vec![0.0; DIM];
                        v[i / 2] = if i % 2 == 0 { 3.4 } else { -3.4 };
                        v
                    }
                    i if i == 2 * DIM => vec![3.4; DIM],
                    i if i == 2 * DIM + 1 => vec![-3.4; DIM],
                    _ => r.vector(),
                };
                let tag = (id % 3) as u32;
                ids.push(id);
                vs.extend_from_slice(&v);
                tags.push(tag);
                m.insert(id, (v, tagged.then_some(tag)));
            }
            if tagged {
                ix.build_tagged(&ids, &vs, &tags).unwrap();
            } else {
                ix.build(&ids, &vs).unwrap();
            }
            let (mut next, mut sum, mut n, mut saves, mut gone) = (600u64, 0.0, 0, 0, Vec::new());
            for op in 0..6000 {
                let live = |r: &mut Rng, m: &Model| *m.keys().nth(r.below(m.len())).unwrap();
                match r.below(100) {
                    0..30 => {
                        // half of the time an id that was removed before comes back with another vector
                        let id = match gone.pop() {
                            Some(id) if r.below(2) == 0 => id,
                            _ => {
                                next += 1;
                                next
                            }
                        };
                        let v = r.vector();
                        let tag = tagged.then(|| r.below(3) as u32);
                        // a row of a plain bk_add has owner 0
                        match tag {
                            Some(t) if t > 0 => ix.add_tagged(id, &v, t).unwrap(),
                            _ => ix.add(id, &v).unwrap(),
                        }
                        m.insert(id, (v, tag));
                    }
                    30..50 => {
                        let id = live(&mut r, &m);
                        let v = r.vector();
                        let tag = m[&id].1;
                        replace(&ix, &a, id, &v, tag);
                        m.insert(id, (v, tag));
                    }
                    50..70 => {
                        let id = live(&mut r, &m);
                        ix.remove(id).unwrap();
                        m.remove(&id);
                        gone.push(id);
                        assert_eq!(ix.remove(id).unwrap_err().code, ffi::E_NOT_FOUND);
                    }
                    70..85 => {
                        ix.maintain(1 + r.below(2000) as u64).unwrap();
                    }
                    _ => {
                        let q = r.vector();
                        // owners need not survive a save and load (bakeoff.h), and FAISS does not keep them: filtered searches until then
                        let tag =
                            (tagged && saves == 0 && r.below(3) == 0).then(|| r.below(3) as u32);
                        sum += check(&a, &ix, &m, &q, cos, tag);
                        n += 1;
                        // the newest rows answer for their own vector
                        let id = live(&mut r, &m);
                        sum += check(&a, &ix, &m, &m[&id].0, cos, None);
                        n += 1;
                    }
                }
                assert!(stat(&ix, "list_rows") <= 64);
                assert_eq!(stat(&ix, "live"), m.len() as u64);
                if op > 3000 && op % 700 == 699 && a.caps.persist {
                    let path = dir.join(format!("diff-{}-{cos}-{saves}", a.caps.name));
                    let _ = std::fs::remove_dir_all(&path);
                    let path = path.to_str().unwrap().to_string();
                    let held = stat(&ix, "list_rows");
                    ix.save(&path).unwrap();
                    assert!(ix.save(&path).is_err(), "a save over a save");
                    drop(ix);
                    ix = a
                        .load_index(&path, DIM as u32, i32::from(cos), &p, THREADS)
                        .unwrap();
                    assert_eq!(stat(&ix, "list_rows"), held);
                    saves += 1;
                    std::fs::remove_dir_all(&path).unwrap();
                }
            }
            for _ in 0..100 {
                if !ix.maintain(50_000).unwrap() {
                    break;
                }
            }
            assert_eq!(stat(&ix, "list_rows"), 0);
            for _ in 0..50 {
                sum += check(&a, &ix, &m, &r.vector(), cos, None);
                n += 1;
            }
            let recall = sum / f64::from(n);
            println!(
                "{} cos={cos}: recall@10 {recall:.4} over {n} searches, {saves} reopens",
                a.caps.name
            );
            assert!(recall >= 0.95, "{}: recall {recall}", a.caps.name);
        }
    }
}

/// Rows that are all still in the list are answered exactly as brute force answers.
#[test]
fn the_list_is_exact_and_bounded() {
    for a in wrapped() {
        for cos in [false, true] {
            let mut r = Rng(41);
            let p = params(&a, r#","list_limit":2000"#);
            let ix = a.open(DIM as u32, i32::from(cos), &p, THREADS).unwrap();
            let mut m = Model::new();
            let first = r.vector();
            ix.build(&[0], &first).unwrap();
            m.insert(0, (first, None));
            for id in 1..1500u64 {
                let v = r.vector();
                ix.add(id, &v).unwrap();
                m.insert(id, (v, None));
            }
            assert_eq!(stat(&ix, "list_rows"), 1499);
            for _ in 0..100 {
                let q = r.vector();
                let got = ix.search(&q, 10, max_effort(&a)).unwrap().0;
                let want = truth(&m, &q, 10, cos, None);
                // the one row in the library has its code distance, so it alone may differ
                let off = want.iter().filter(|i| !got.contains(i)).count();
                assert!(
                    off == 0 || (off == 1 && (want.contains(&0) || got.contains(&0))),
                    "{got:?} {want:?}"
                );
            }
            // the limit: the writer moves one row for each row beyond it
            let p = params(&a, r#","list_limit":5"#);
            let ix = a.open(DIM as u32, i32::from(cos), &p, THREADS).unwrap();
            ix.build(&[0], &r.vector()).unwrap();
            for id in 1..=100u64 {
                ix.add(id, &r.vector()).unwrap();
                assert!(stat(&ix, "list_rows") <= 5);
            }
            assert_eq!(stat(&ix, "list_moved_by_writer"), 95);
            assert_eq!(stat(&ix, "list_moved_by_maintain"), 0);
        }
    }
}

/// A library with a fixed room: the writer is told when it is full, and goes on once rows are deleted, because the library's own
/// maintenance, which gives the slots back, runs on the writer's path too.
#[test]
fn a_full_library_recovers() {
    let a = Adapter::load(&var("WRAP_DISKANN")).unwrap();
    let mut r = Rng(17);
    let p = params(&a, r#","list_limit":10"#)
        .replace("\"capacity_hint\":40000", "\"capacity_hint\":200");
    let ix = a.open(DIM as u32, 0, &p, THREADS).unwrap();
    let base: Vec<Vec<f32>> = (0..150).map(|_| r.vector()).collect();
    let ids: Vec<u64> = (0..150).collect();
    ix.build(&ids, &base.concat()).unwrap();
    let full = (1000..1200u64)
        .find_map(|id| ix.add(id, &r.vector()).err())
        .expect("200 slots do not hold 350 rows");
    assert_eq!(full.code, -7, "{full}");
    assert_eq!(stat(&ix, "list_rows"), 10);
    for id in 0..100u64 {
        ix.remove(id).unwrap();
    }
    for id in 2000..2050u64 {
        ix.add(id, &r.vector()).unwrap();
    }
    for _ in 0..100 {
        if !ix.maintain(50_000).unwrap() {
            break;
        }
    }
    assert_eq!(stat(&ix, "list_rows"), 0);
}

/// While one thread moves 300 rows out of the list, every search for one of them finds it exactly once. Where the library searches beside
/// writes, a third thread removes and adds other rows at the same time.
#[test]
fn a_search_during_a_move_sees_each_row_once() {
    for a in wrapped() {
        for round in 0..5u64 {
            let mut r = Rng(100 + round);
            let p = params(&a, r#","list_limit":400"#);
            let ix = a.open(DIM as u32, 0, &p, THREADS).unwrap();
            let base: Vec<Vec<f32>> = (0..2000).map(|_| r.vector()).collect();
            let ids: Vec<u64> = (0..2000).collect();
            ix.build(&ids, &base.concat()).unwrap();
            let moving: Vec<(u64, Vec<f32>)> = (0..300).map(|i| (10_000 + i, r.vector())).collect();
            for (id, v) in &moving {
                ix.add(*id, v).unwrap();
            }
            let done = AtomicBool::new(false);
            let during = AtomicUsize::new(0);
            let mut missed = HashSet::new();
            std::thread::scope(|s| {
                s.spawn(|| {
                    // the oldest are moved first: the first 300 moves are the watched rows, whatever is written after them
                    while stat(&ix, "list_moved_by_maintain") + stat(&ix, "list_moved_by_writer")
                        < 300
                    {
                        ix.maintain(1).unwrap();
                        std::thread::sleep(std::time::Duration::from_micros(200));
                    }
                    done.store(true, SeqCst);
                });
                if a.caps.search_beside_write {
                    s.spawn(|| {
                        let mut r = Rng(5);
                        while !done.load(SeqCst) {
                            let id = r.below(2000) as u64;
                            if ix.remove(id).is_ok() {
                                ix.add(id, &r.vector()).unwrap();
                            }
                        }
                    });
                }
                while !done.load(SeqCst) {
                    for (id, v) in &moving {
                        let got = ix.search(v, 10, max_effort(&a)).unwrap().0;
                        let times = got.iter().filter(|x| *x == id).count();
                        assert!(times <= 1, "id {id} twice: {got:?}");
                        if times == 0 {
                            missed.insert(*id);
                        }
                        if !done.load(SeqCst) {
                            during.fetch_add(1, SeqCst);
                        }
                    }
                }
            });
            // a row the graph does not reach is missed with or without a move. Where the graph stands still (no writes beside the moves),
            // only such rows may have been missed
            if !a.caps.search_beside_write {
                for id in &missed {
                    let v = &moving[(*id - 10_000) as usize].1;
                    let got = ix.search(v, 10, max_effort(&a)).unwrap().0;
                    assert!(!got.contains(id), "id {id} was missing during a move only");
                }
            }
            assert!(
                missed.len() <= 3,
                "{}: {} rows missed",
                a.caps.name,
                missed.len()
            );
            assert!(during.load(SeqCst) > 50, "no search ran beside the moves");
            println!(
                "{} round {round}: {} searches beside moves, {} missed",
                a.caps.name,
                during.load(SeqCst),
                missed.len()
            );
        }
    }
}

#[test]
fn a_panic_is_an_error_code() {
    let a = Adapter::load(&var("WRAP_PANIC")).unwrap();
    for at in ["search", "move"] {
        let mut r = Rng(3);
        let p = params(&a, &format!(r#","list_test_panic":"{at}""#));
        let ix = a.open(DIM as u32, 0, &p, THREADS).unwrap();
        ix.build(&[0], &r.vector()).unwrap();
        ix.add(1, &r.vector()).unwrap();
        let e = if at == "search" {
            ix.search(&r.vector(), 2, 64.0).unwrap_err()
        } else {
            ix.maintain(1000).unwrap_err()
        };
        assert_eq!(e.code, -8, "{e}");
        assert!(e.msg.contains("test panic"), "{e}");
        // the handle still works
        ix.add(2, &r.vector()).unwrap();
        assert_eq!(stat(&ix, "list_rows"), 2);
        ix.remove(1).unwrap();
    }
}

fn fbin(path: &str, skip: usize, rows: usize) -> (usize, Vec<f32>) {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).unwrap();
    let mut head = [0u8; 8];
    f.read_exact(&mut head).unwrap();
    let dim = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
    f.seek(SeekFrom::Start(8 + (skip * dim * 4) as u64))
        .unwrap();
    let mut b = vec![0u8; rows * dim * 4];
    f.read_exact(&mut b).unwrap();
    (
        dim,
        b.as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect(),
    )
}

/// Recall@10 with 500 new rows in the list against the same rows moved into the library: the merge compares exact distances with the
/// library's code distances, and a bias in it would show as a difference.
#[test]
fn recall_with_a_full_list_and_an_empty_one() {
    const BASE: usize = 20_000;
    const NEW: usize = 500;
    const Q: usize = 1000;
    let (dim, rows) = fbin(&var("POOL"), 0, BASE + NEW);
    let (_, queries) = fbin(&var("QUERIES"), 0, Q);
    let ids: Vec<u64> = (0..(BASE + NEW) as u64).collect();
    // the truth, by cosine
    let unit: Vec<f32> = rows
        .chunks_exact(dim)
        .flat_map(|v| {
            let l = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            v.iter().map(move |x| x / l)
        })
        .collect();
    let truth: Vec<Vec<u64>> = queries
        .chunks_exact(dim)
        .map(|q| {
            let mut d: Vec<(f32, u64)> = unit
                .chunks_exact(dim)
                .zip(&ids)
                .map(|(v, id)| (-v.iter().zip(q).map(|(a, b)| a * b).sum::<f32>(), *id))
                .collect();
            d.select_nth_unstable_by(9, |a, b| a.0.total_cmp(&b.0));
            d[..10].iter().map(|x| x.1).collect()
        })
        .collect();
    let new_in_truth: usize = truth
        .iter()
        .flatten()
        .filter(|i| **i >= BASE as u64)
        .count();
    for a in wrapped() {
        let p =
            params(&a, r#","list_limit":500"#).replace("\"scalar_std\":6.0", "\"scalar_std\":2.0");
        let open = || {
            let ix = a.open(dim as u32, 1, &p, THREADS).unwrap();
            ix.build(&ids[..BASE], &rows[..BASE * dim]).unwrap();
            for i in BASE..BASE + NEW {
                ix.add(ids[i], &rows[i * dim..(i + 1) * dim]).unwrap();
            }
            ix
        };
        let full = open();
        assert_eq!(stat(&full, "list_rows"), NEW as u64);
        let empty = open();
        while empty.maintain(100_000).unwrap() && stat(&empty, "list_rows") > 0 {}
        assert_eq!(stat(&empty, "list_rows"), 0);
        // the library's own distances against exact ones, over what it returns: a mean below zero puts its rows before the list's
        let (mut n, mut sum, mut squares) = (0.0f64, 0.0f64, 0.0f64);
        for q in queries.chunks_exact(dim) {
            let (got, d) = empty.search(q, 10, 128.0).unwrap();
            for (id, d) in got.iter().zip(d) {
                let at = *id as usize * dim;
                let e = f64::from(d) - dist(q, &rows[at..at + dim], true);
                (n, sum, squares) = (n + 1.0, sum + e, squares + e * e);
            }
        }
        println!(
            "{} distance minus exact over {n} results: mean {:.5}, root mean square {:.5}",
            a.caps.name,
            sum / n,
            (squares / n).sqrt()
        );
        for effort in a
            .caps
            .effort_grid
            .iter()
            .copied()
            .filter(|e| [16.0, 48.0, 128.0].contains(e))
        {
            // recall over all rows, over the truth's new rows, and over the truth's old rows
            let recall = |ix: &Index| {
                let (mut all, mut new, mut old) = (0, 0, 0);
                for (q, t) in queries.chunks_exact(dim).zip(&truth) {
                    let got = ix.search(q, 10, effort).unwrap().0;
                    for id in t.iter().filter(|i| got.contains(i)) {
                        all += 1;
                        if *id >= BASE as u64 {
                            new += 1;
                        } else {
                            old += 1;
                        }
                    }
                }
                [
                    all as f64 / (10 * Q) as f64,
                    new as f64 / new_in_truth as f64,
                    old as f64 / (10 * Q - new_in_truth) as f64,
                ]
            };
            let (f, e) = (recall(&full), recall(&empty));
            println!(
                "{} effort {effort}: recall@10 full list {:.4} (new rows {:.4}, old {:.4}), empty list {:.4} (new {:.4}, old {:.4})",
                a.caps.name, f[0], f[1], f[2], e[0], e[1], e[2]
            );
            assert!((f[0] - e[0]).abs() < 0.01, "full {} empty {}", f[0], e[0]);
            assert!(
                (f[2] - e[2]).abs() < 0.01,
                "old rows: full {} empty {}",
                f[2],
                e[2]
            );
        }
    }
}
