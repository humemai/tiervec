//! `MergeMode::Grow`: a seal links its rows into the large graph, deletes and ids that come back are answered, compaction drops the hidden
//! rows, and the tier is saved as normal segment files.

use std::collections::BTreeMap;

use super::*;
use crate::config::MergeMode;

const DIM: usize = 48;

/// a row of one of 40 clusters
fn vector(key: u64) -> Vec<f32> {
    let noise = |seed: u64| {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
        move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 40) as f32 / (1u64 << 24) as f32 - 0.5
        }
    };
    let mut centre = noise(key % 40 + 1);
    let mut own = noise(key + 1000);
    let v: Vec<f32> = (0..DIM).map(|_| centre() + 0.5 * own()).collect();
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.iter().map(|x| x / norm).collect()
}

fn config() -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 64;
    c.graph.sq8 = true;
    c.graph.sq8_only = true;
    c.merge_mode = MergeMode::Grow;
    c.build_threads = 1;
    c.small_limit = 0;
    c.tail_limit = 1_000_000;
    c.tail_age_ms = 0;
    c.dead_fraction = 0.2;
    c
}

/// recall at 10 of `queries` searches against an exact scan of the live rows
fn recall(t: &TieredIndex, live: &BTreeMap<i64, Vec<f32>>, ef: usize) -> f64 {
    let mut scratch = Scratch::new();
    let params = SearchParams::new(10, ef).compact_ef(ef);
    let (mut hit, queries) = (0, 100);
    for q in 0..queries {
        let query = vector(1_000_000 + q);
        let mut exact: Vec<(f32, i64)> = live
            .iter()
            .map(|(&id, v)| (-v.iter().zip(&query).map(|(a, b)| a * b).sum::<f32>(), id))
            .collect();
        exact.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let got = t.search(&query, &params, &mut scratch).unwrap();
        for h in &got {
            assert!(
                live.contains_key(&h.id),
                "a deleted row {} is returned",
                h.id
            );
        }
        hit += exact[..10]
            .iter()
            .filter(|e| got.iter().any(|h| h.id == e.1))
            .count();
    }
    hit as f64 / (10 * queries) as f64
}

struct Stream {
    t: TieredIndex,
    live: BTreeMap<i64, Vec<f32>>,
    key: u64,
    next_id: i64,
    gone: Vec<i64>,
}

impl Stream {
    fn new(cfg: Config, first: i64) -> Stream {
        let mut s = Stream {
            t: TieredIndex::create_with(DIM, Metric::Cosine, cfg, SumOrder::Scalar).unwrap(),
            live: BTreeMap::new(),
            key: 0,
            next_id: 0,
            gone: Vec::new(),
        };
        s.adds(first);
        assert!(s.t.seal_now().unwrap());
        s
    }

    fn put(&mut self, id: i64) {
        let v = vector(self.key);
        self.key += 1;
        self.t.add(id, &v).unwrap();
        self.live.insert(id, v);
    }

    fn adds(&mut self, n: i64) {
        for _ in 0..n {
            self.put(self.next_id);
            self.next_id += 1;
        }
    }

    fn delete(&mut self, id: i64) {
        assert_eq!(self.t.delete(id).unwrap(), self.live.remove(&id).is_some());
        self.gone.push(id);
    }

    /// one round: new rows, rows replaced in place, rows deleted, and deleted ids that come back with another vector
    fn round(&mut self, round: i64) {
        let ids: Vec<i64> = self.live.keys().copied().collect();
        for (i, &id) in ids.iter().enumerate() {
            match (i as i64 * 7 + round) % 40 {
                0 => self.delete(id),
                1 => self.put(id),
                _ => {}
            }
        }
        for _ in 0..30.min(self.gone.len()) {
            let id = self.gone.remove(0);
            self.put(id);
        }
        self.adds(60);
        // deleted and added again inside one tail
        let id = self.next_id - 1;
        self.delete(id);
        self.put(id);
        assert!(self.t.seal_now().unwrap());
    }

    fn segments(&self) -> Vec<(usize, usize)> {
        let w = lock(&self.t.write);
        w.segs.iter().map(|p| (p.rows(), p.dead())).collect()
    }
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_grown_graph_answers_through_adds_deletes_returning_ids_and_compaction() {
    let mut s = Stream::new(config(), 3000);
    assert!(recall(&s.t, &s.live, 96) > 0.95);
    let mut compactions = 0;
    for round in 0..30 {
        s.round(round);
        assert_eq!(s.segments().len(), 1, "round {round}: one graph");
        if s.t.merge_if_due().unwrap() {
            compactions += 1;
            assert_eq!(s.segments()[0].1, 0, "round {round}");
        }
        if round % 5 == 4 {
            let r = recall(&s.t, &s.live, 96);
            println!(
                "round {round}: {r:.4} {:?} live {}",
                s.segments(),
                s.live.len()
            );
            assert!(r > 0.95, "round {round}: recall {r}");
        }
    }
    assert!(compactions >= 1, "a compaction ran");
    assert_eq!(s.t.len(), s.live.len());
    // no id twice, and every live row is found by its own vector
    let mut scratch = Scratch::new();
    let params = SearchParams::new(10, 200).compact_ef(200);
    let found = s
        .live
        .iter()
        .filter(|(id, v)| {
            s.t.search(v, &params, &mut scratch)
                .unwrap()
                .iter()
                .any(|h| h.id == **id)
        })
        .count();
    assert!(
        found * 100 >= s.live.len() * 98,
        "{found} of {}",
        s.live.len()
    );
}

#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn growth_is_deterministic_and_saves_as_a_normal_segment() {
    let run = || {
        let mut s = Stream::new(config(), 2500);
        (0..6).for_each(|r| s.round(r));
        s
    };
    let (a, b) = (run(), run());
    let images = |s: &Stream| -> Vec<Vec<u8>> {
        lock(&s.t.write)
            .segs
            .iter()
            .map(|p| p.segment.to_image())
            .collect()
    };
    assert_eq!(images(&a), images(&b));
    let dir = std::env::temp_dir().join(format!("tiervec-grow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    a.t.checkpoint(&dir).unwrap();
    let before = recall(&a.t, &a.live, 96);
    let segments = a.segments();
    a.t.close();
    let Stream {
        live,
        key,
        next_id,
        gone,
        ..
    } = a;
    let t = TieredIndex::open_with(&dir, config(), SumOrder::Scalar).unwrap();
    let mut s = Stream {
        t,
        live,
        key,
        next_id,
        gone,
    };
    assert_eq!(s.segments(), segments);
    assert_eq!(recall(&s.t, &s.live, 96), before);
    // and it grows on
    (6..10).for_each(|r| s.round(r));
    assert_eq!(s.segments().len(), 1);
    assert!(recall(&s.t, &s.live, 96) > 0.95);
    s.t.close();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// the 1-bit records of the large graph are carried by a seal of few rows, not dropped and made again
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_growth_carries_the_one_bit_records() {
    let dim = 512;
    let row = |id: i64| -> Vec<f32> {
        let mut x = (id as u64 + 3).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        (0..dim)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 40) as f32 / (1u64 << 24) as f32 - 0.5
            })
            .collect()
    };
    let t = TieredIndex::create_with(dim, Metric::Cosine, config(), SumOrder::Scalar).unwrap();
    for id in 0..2500 {
        t.add(id, &row(id)).unwrap();
    }
    assert!(t.seal_now().unwrap());
    let records = |t: &TieredIndex| lock(&t.write).segs[0].segment.one_bit_bytes();
    let before = records(&t);
    assert!(before > 0);
    for id in 2500..2600 {
        t.add(id, &row(id)).unwrap();
    }
    t.delete(5).unwrap();
    t.add(5, &row(9000)).unwrap();
    assert!(t.seal_now().unwrap());
    assert!(records(&t) > before);
    assert_eq!(lock(&t.write).segs[0].rows(), 2600);
}

/// a grown segment that no row was taken out of: a search with no filter walks it as it walks a built one
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_growth_of_new_rows_is_searched() {
    let mut s = Stream::new(config(), 3000);
    s.adds(500);
    assert!(s.t.seal_now().unwrap());
    assert_eq!(lock(&s.t.write).segs[0].dead(), 0);
    let r = recall(&s.t, &s.live, 96);
    assert!(r > 0.95, "recall {r}");
}

/// a budget with no room for the large graph twice: the segments that seals leave are merged among themselves and do not pile up
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn under_a_tight_budget_the_side_segments_do_not_pile_up() {
    let mut s = Stream::new(config(), 3000);
    s.t.set_memory_budget(s.t.bytes_held() + 1_200_000);
    let mut most = 0;
    for _ in 0..30 {
        s.adds(100);
        if s.t.seal_now().is_err() {
            continue;
        }
        s.t.merge_if_due().unwrap();
        most = most.max(lock(&s.t.write).segs.len());
    }
    let segs: Vec<usize> = lock(&s.t.write).segs.iter().map(|p| p.rows()).collect();
    eprintln!("under a tight budget: {segs:?}, most {most}");
    assert!(most <= 10, "{segs:?}, most {most}");
    let r = recall(&s.t, &s.live, 96);
    assert!(r > 0.9, "recall {r}");
}

/// random writes, seals, merges, checkpoints and reopens on a growing graph, against a plain map: the live ids, the answers, and that a view
/// answers at the end as it did when it was taken, so no growth wrote what an older view reads
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn random_operations_keep_the_live_rows_and_the_older_views() {
    let params = SearchParams::new(10, 2000).compact_ef(2000);
    let dir = std::env::temp_dir().join(format!("tiervec-grow-model-{}", std::process::id()));
    for seed in 0..12u64 {
        let _ = std::fs::remove_dir_all(&dir);
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut draw = move |below: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % below
        };
        let mut t =
            TieredIndex::create_with(DIM, Metric::Cosine, config(), SumOrder::Scalar).unwrap();
        let mut live = BTreeMap::new();
        let mut scratch = Scratch::new();
        let mut kept = Vec::new();
        let mut key = seed * 100_000;
        for id in 0..150i64 {
            key += 1;
            t.add(id, &vector(key)).unwrap();
            live.insert(id, ());
        }
        t.seal_now().unwrap();
        for op in 0..300 {
            let what = format!("seed {seed} op {op}");
            match draw(20) {
                0..=7 => {
                    let id = draw(260) as i64;
                    key += 1;
                    t.add(id, &vector(key)).unwrap();
                    live.insert(id, ());
                }
                8..=10 => {
                    let id = draw(260) as i64;
                    assert_eq!(t.delete(id).unwrap(), live.remove(&id).is_some(), "{what}");
                }
                11..=13 => drop(t.seal_now().unwrap()),
                14 => drop(t.merge_if_due().unwrap()),
                15 => drop(t.merge_now().unwrap()),
                16 => {
                    let query = vector(2_000_000 + op);
                    let view = t.view().unwrap();
                    let hits = view.search(&query, &params, &mut scratch).unwrap();
                    kept.push((view, query, hits));
                }
                17 => t.checkpoint(&dir).unwrap(),
                18 if draw(4) == 0 => {
                    t.checkpoint(&dir).unwrap();
                    t.close();
                    t = TieredIndex::open_with(&dir, config(), SumOrder::Scalar).unwrap();
                    kept.clear();
                }
                _ => {
                    let query = vector(3_000_000 + op);
                    let hits = t.search(&query, &params, &mut scratch).unwrap();
                    assert_eq!(hits.len(), live.len().min(10), "{what}");
                    let mut ids: Vec<i64> = hits.iter().map(|h| h.id).collect();
                    assert!(
                        ids.iter().all(|id| live.contains_key(id)),
                        "{what}: {ids:?}"
                    );
                    ids.sort_unstable();
                    ids.dedup();
                    assert_eq!(ids.len(), hits.len(), "{what}: an id twice");
                }
            }
            assert_eq!(t.len(), live.len(), "{what}");
        }
        for (view, query, hits) in kept {
            let again = view.search(&query, &params, &mut scratch).unwrap();
            assert_eq!(again, hits, "seed {seed}: a view changed");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// searches and views beside a writer that seals by growth and merges
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn searches_run_beside_growths() {
    let mut s = Stream::new(config(), 3000);
    let over = std::sync::atomic::AtomicBool::new(false);
    let t = &s.t;
    std::thread::scope(|scope| {
        let readers: Vec<_> = (0..3)
            .map(|r| {
                let over = &over;
                scope.spawn(move || {
                    let params = SearchParams::new(10, 64).compact_ef(64);
                    let mut scratch = Scratch::new();
                    let mut q = r * 1_000;
                    while !over.load(std::sync::atomic::Ordering::Acquire) {
                        q += 1;
                        let query = vector(4_000_000 + q);
                        let view = t.view().unwrap();
                        let first = view.search(&query, &params, &mut scratch).unwrap();
                        assert_eq!(first.len(), 10);
                        std::thread::yield_now();
                        let again = view.search(&query, &params, &mut scratch).unwrap();
                        assert_eq!(first, again, "a view changed");
                    }
                })
            })
            .collect();
        let mut key = 5_000_000;
        for round in 0..60i64 {
            for i in 0..100 {
                key += 1;
                // a third of the rows come back, the others are new
                let id = if i % 3 == 0 {
                    (round * 131 + i) % 3000
                } else {
                    10_000 + round * 100 + i
                };
                t.add(id, &vector(key)).unwrap();
            }
            t.delete((round * 17) % 3000).unwrap();
            t.seal_now().unwrap();
            t.merge_if_due().unwrap();
        }
        over.store(true, std::sync::atomic::Ordering::Release);
        for r in readers {
            r.join().unwrap();
        }
    });
    s.live.clear();
}

/// fails at one of its file operations, a write after half of its bytes
struct FailsAt(std::sync::atomic::AtomicUsize);

impl FailsAt {
    fn tick(&self) -> std::io::Result<bool> {
        Ok(self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1)
    }
    fn broken() -> std::io::Error {
        std::io::Error::other("injected fault")
    }
}

impl crate::fs::Fs for FailsAt {
    fn write_file(&self, path: &std::path::Path, bytes: &[u8], fresh: bool) -> std::io::Result<()> {
        if self.tick()? {
            crate::fs::StdFs.write_file(path, &bytes[..bytes.len() / 2], fresh)?;
            return Err(Self::broken());
        }
        crate::fs::StdFs.write_file(path, bytes, fresh)
    }
    fn write_at(&self, path: &std::path::Path, at: u64, bytes: &[u8]) -> std::io::Result<()> {
        if self.tick()? {
            crate::fs::StdFs.write_at(path, at, &bytes[..bytes.len() / 2])?;
            return Err(Self::broken());
        }
        crate::fs::StdFs.write_at(path, at, bytes)
    }
    fn sync_file(&self, path: &std::path::Path) -> std::io::Result<()> {
        if self.tick()? {
            return Err(Self::broken());
        }
        crate::fs::StdFs.sync_file(path)
    }
    fn rename(&self, from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
        if self.tick()? {
            return Err(Self::broken());
        }
        crate::fs::StdFs.rename(from, to)
    }
    fn sync_dir(&self, dir: &std::path::Path) -> std::io::Result<()> {
        if self.tick()? {
            return Err(Self::broken());
        }
        crate::fs::StdFs.sync_dir(dir)
    }
    fn remove(&self, path: &std::path::Path) -> std::io::Result<bool> {
        crate::fs::StdFs.remove(path)
    }
    fn create_dir(&self, path: &std::path::Path) -> std::io::Result<()> {
        crate::fs::StdFs.create_dir(path)
    }
}

/// a checkpoint of a grown graph whose file is written in several pieces, failed at each of its operations in turn: the directory holds the
/// generation before or the new one, and the call works when it is made again
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_checkpoint_of_a_grown_graph_fails_at_any_operation_and_keeps_a_generation() {
    let dir = std::env::temp_dir().join(format!("tiervec-grow-cut-{}", std::process::id()));
    let copy = dir.with_extension("copy");
    let _ = std::fs::remove_dir_all(&dir);
    let dim = 256;
    let long = |key: u64| -> Vec<f32> {
        (0..dim as u64 / DIM as u64 + 1)
            .flat_map(|part| vector(key * 64 + part))
            .take(dim)
            .collect()
    };
    let t = TieredIndex::create_with(dim, Metric::Cosine, config(), SumOrder::Scalar).unwrap();
    for id in 0..5000 {
        t.add(id, &long(id as u64)).unwrap();
    }
    t.seal_now().unwrap();
    t.checkpoint(&dir).unwrap();
    for id in 5000..5200 {
        t.add(id, &long(id as u64)).unwrap();
    }
    t.delete(7).unwrap();
    t.seal_now().unwrap();
    assert!(lock(&t.write).segs[0].segment.grown.is_some());
    let mut operations = 0;
    for at in 1.. {
        let fails = FailsAt(std::sync::atomic::AtomicUsize::new(at));
        if t.checkpoint_with(&dir, &fails, &|_| Ok(())).is_ok() {
            break;
        }
        operations = at;
        let _ = std::fs::remove_dir_all(&copy);
        std::fs::create_dir_all(&copy).unwrap();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), copy.join(entry.file_name())).unwrap();
        }
        let opened = TieredIndex::open_with(&copy, config(), SumOrder::Scalar)
            .unwrap_or_else(|e| panic!("after a failure at operation {at}: {e}"));
        assert!(
            opened.len() == 5000 || opened.len() == 5199,
            "operation {at}: {} rows",
            opened.len()
        );
    }
    assert!(operations > 4, "{operations} operations");
    t.close();
    let opened = TieredIndex::open_with(&dir, config(), SumOrder::Scalar).unwrap();
    assert_eq!(opened.len(), 5199);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&copy);
}

#[test]
fn a_delta_replays_its_growth_and_refuses_a_cut_or_changed_one() {
    use crate::grow::delta::{apply, encode};
    let t = TieredIndex::create_with(DIM, Metric::Cosine, config(), SumOrder::Scalar).unwrap();
    for id in 0..600 {
        t.add(id, &vector(id as u64)).unwrap();
    }
    t.seal_now().unwrap();
    let part = lock(&t.write).segs[0].clone();
    let base = &part.segment;
    let image = |s: &crate::segment::Segment| {
        let mut out = Vec::new();
        s.emit_image::<()>(|b| {
            out.extend_from_slice(b);
            Ok(())
        })
        .unwrap();
        out
    };
    // the rows of 20 ids are hidden and come back with new vectors, and 100 new rows come
    let mut dead = vec![0u64; base.info().n.div_ceil(64)];
    for id in 0..20 {
        let r = base.row_of(id * 7).unwrap();
        dead[r >> 6] |= 1 << (r & 63);
    }
    let rows: Vec<(i64, Vec<f32>)> = (0..20)
        .map(|id| id * 7)
        .chain(600..700)
        .map(|id| (id, vector(5_000 + id as u64)))
        .collect();
    let added: Vec<crate::grow::Added<'_>> =
        rows.iter().map(|(id, v)| (*id, 9, v.as_slice())).collect();
    let (grown, taken) = base
        .grow(&added, &dead, 64, None, 0, false, &|_| Ok(()))
        .unwrap();
    let delta = encode(base, &grown, &taken).unwrap();
    let again = apply(base, &delta).unwrap();
    assert!(
        image(&again) == image(&grown),
        "the replay gives another segment"
    );
    // a second growth, from the slots, and its replay on the replayed one
    let added: Vec<crate::grow::Added<'_>> = (700..760)
        .map(|id| (id, vector(id as u64)))
        .collect::<Vec<_>>()
        .leak()
        .iter()
        .map(|(id, v)| (*id, 10, v.as_slice()))
        .collect();
    let (second, taken) = grown
        .grow(&added, &[], 64, None, 0, false, &|_| Ok(()))
        .unwrap();
    let next = encode(&grown, &second, &taken).unwrap();
    assert!(image(&apply(&again, &next).unwrap()) == image(&second));
    // cut, changed, and of another segment
    for cut in [0, 3, 40, delta.len() / 2, delta.len() - 1] {
        assert!(apply(base, &delta[..cut]).is_err(), "cut to {cut}");
    }
    for at in (0..delta.len()).step_by(97) {
        let mut changed = delta.clone();
        changed[at] ^= 4;
        assert!(apply(base, &changed).is_err(), "changed at {at}");
    }
    assert!(apply(&grown, &delta).is_err());
    assert!(apply(base, &next).is_err());
}

/// one flat graph: it grows with no upper layer, and its entry is a live row
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_flat_graph_grows_and_keeps_a_live_entry() {
    let mut cfg = config();
    cfg.graph.flat = true;
    let mut s = Stream::new(cfg, 3000);
    for round in 0..20 {
        s.round(round);
        s.t.merge_if_due().unwrap();
        let w = lock(&s.t.write);
        let p = &w.segs[0];
        let info = p.segment.info();
        assert_eq!((info.max_level, info.flat), (0, true), "round {round}");
        assert!(
            p.has_visible(p.segment.ids[info.entry_row]),
            "round {round}"
        );
    }
    {
        let w = lock(&s.t.write);
        let segment = &w.segs[0].segment;
        let entry = segment.info().entry_row;
        let near = segment.links0(entry).to_vec();
        let none = |_: usize| false;
        assert_eq!(segment.walk_start(&near, &none, &none), Some(entry));
        // the entry is taken: one of its neighbours, and when they are all taken too, another row
        let start = segment.walk_start(&near, &|r| r == entry, &none).unwrap();
        assert!(start != entry && near.contains(&(start as u32)));
        let all = |r: usize| r == entry || near.contains(&(r as u32));
        let start = segment.walk_start(&near, &all, &none).unwrap();
        assert!(!all(start));
    }
    // the row that comes back is the entry itself
    let id = {
        let w = lock(&s.t.write);
        let p = &w.segs[0];
        p.segment.ids[p.segment.info().entry_row]
    };
    let v = vector(id as u64 + 500_000);
    s.t.add(id, &v).unwrap();
    s.live.insert(id, v);
    assert!(s.t.seal_now().unwrap());
    {
        let w = lock(&s.t.write);
        let p = &w.segs[0];
        let entry = p.segment.info().entry_row;
        assert!(p.has_visible(p.segment.ids[entry]));
        assert!(!p.segment.links0(entry).is_empty());
    }
    let r = recall(&s.t, &s.live, 96);
    assert!(r > 0.95, "recall {r}");
}

/// one flat graph under the link rule of DiskANN (`graph.prunedDegree`): no list is longer than the cap, the lists are pruned below it, and
/// rows are found after growths, replaces and merges
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_flat_graph_with_pruned_lists_grows() {
    let mut cfg = config();
    cfg.graph.flat = true;
    cfg.graph.alpha = 1.2;
    cfg.graph.pruned_degree = cfg.graph.m * 3 / 2;
    let cap = 2 * cfg.graph.m as usize;
    let mut s = Stream::new(cfg, 3000);
    for round in 0..20 {
        s.round(round);
        s.t.merge_if_due().unwrap();
        let w = lock(&s.t.write);
        let segment = &w.segs[0].segment;
        let rows = segment.info().n;
        // the orphan repair may exceed the cap by one (`force_into`)
        let longest = (0..rows).map(|r| segment.links0(r).len()).max().unwrap();
        assert!(longest <= cap + 1, "round {round}: {longest}");
        let mean = (0..rows).map(|r| segment.links0(r).len()).sum::<usize>() as f64 / rows as f64;
        assert!(mean < cap as f64 - 0.5, "round {round}: {mean}");
    }
    let r = recall(&s.t, &s.live, 96);
    assert!(r > 0.95, "recall {r}");
}

fn repairing() -> Config {
    let mut cfg = config();
    cfg.graph.flat = true;
    cfg.repair_deletes = true;
    cfg
}

/// deletes the `k` oldest live ids, adds `k` new ones, seals and merges when due; true when a merge ran
fn replace_round(s: &mut Stream, k: usize) -> bool {
    let old: Vec<i64> = s.live.keys().copied().take(k).collect();
    for id in old {
        s.delete(id);
    }
    s.adds(k as i64);
    assert!(s.t.seal_now().unwrap());
    s.t.merge_if_due().unwrap()
}

/// no list leads to a row that a growth has seen deleted
fn no_link_to_a_deleted_row(t: &TieredIndex) {
    let w = lock(&t.write);
    let p = &w.segs[0];
    let segment = &p.segment;
    let gone =
        |r: usize| !p.has_visible(segment.ids[r]) || segment.row_of(segment.ids[r]) != Some(r);
    for r in 0..p.rows() {
        for &x in segment.links0(r) {
            assert!(!gone(x as usize), "{r} links to the deleted {x}");
        }
    }
}

/// `repairDeletes`: deleted rows lose every link, their slots go to new ids, so the graph stays near the size of the live rows with no merge,
/// no deleted id comes back, and the rows are found
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn repaired_slots_go_to_new_ids() {
    let mut s = Stream::new(repairing(), 3000);
    for round in 0..30 {
        assert!(!replace_round(&mut s, 100), "round {round}: a merge ran");
        no_link_to_a_deleted_row(&s.t);
        let rows = lock(&s.t.write).segs[0].rows();
        assert!(rows <= 3000 + 3000 / 50 + 200, "round {round}: {rows}");
    }
    let mut scratch = Scratch::new();
    let params = SearchParams::new(10, 200).compact_ef(200);
    // the vectors of the first ids, which are deleted and whose slots others hold now
    for id in 0..300i64 {
        let hits =
            s.t.search(&vector(id as u64), &params, &mut scratch)
                .unwrap();
        assert!(hits.iter().all(|h| s.live.contains_key(&h.id)), "id {id}");
    }
    assert_eq!(s.t.len(), s.live.len());
    let r = recall(&s.t, &s.live, 96);
    assert!(r > 0.95, "recall {r}");
}

/// a view that is held across growths that repair and reuse slots answers as it did
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_held_view_answers_the_same_across_repairs() {
    let mut s = Stream::new(repairing(), 3000);
    let params = SearchParams::new(10, 200).compact_ef(200);
    let mut scratch = Scratch::new();
    let queries: Vec<Vec<f32>> = (0..20).map(|q| vector(2_000_000 + q)).collect();
    let mut kept = Vec::new();
    for round in 0..12 {
        if round % 4 == 1 {
            // taken between the deletes and the growth that repairs them
            for id in s.live.keys().copied().take(20).collect::<Vec<_>>() {
                s.delete(id);
            }
        }
        let view = s.t.view().unwrap();
        let hits: Vec<_> = queries
            .iter()
            .map(|q| view.search(q, &params, &mut scratch).unwrap())
            .collect();
        kept.push((view, hits));
        replace_round(&mut s, 100);
        for (at, (view, hits)) in kept.iter().enumerate() {
            for (q, was) in queries.iter().zip(hits) {
                let now = view.search(q, &params, &mut scratch).unwrap();
                assert_eq!(&now, was, "round {round}: the view of round {at} changed");
            }
        }
    }
}

/// an id that was deleted, whose slot another id took, and that is added again is found with its new vector, once
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_deleted_id_comes_back_after_its_slot_was_reused() {
    let mut s = Stream::new(repairing(), 3000);
    for _ in 0..8 {
        replace_round(&mut s, 100);
    }
    for id in 0..50 {
        s.put(id);
    }
    assert!(s.t.seal_now().unwrap());
    let mut scratch = Scratch::new();
    let params = SearchParams::new(10, 200).compact_ef(200);
    for id in 0..50i64 {
        let hits = s.t.search(&s.live[&id], &params, &mut scratch).unwrap();
        assert_eq!(hits.iter().filter(|h| h.id == id).count(), 1, "id {id}");
    }
    assert_eq!(s.t.len(), s.live.len());
}

/// the free slots are read from the segment, so a saved and reopened tier goes on giving them out
#[test]
#[cfg_attr(miri, ignore = "builds graphs and writes files")]
fn free_slots_survive_a_save_and_reopen() {
    let dir = std::env::temp_dir().join(format!("tiervec-repair-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = Stream::new(repairing(), 3000);
    for _ in 0..8 {
        replace_round(&mut s, 100);
    }
    s.t.checkpoint(&dir).unwrap();
    s.t.close();
    s.t = TieredIndex::open_with(&dir, repairing(), SumOrder::Scalar).unwrap();
    for _ in 0..8 {
        replace_round(&mut s, 100);
        no_link_to_a_deleted_row(&s.t);
    }
    let rows = lock(&s.t.write).segs[0].rows();
    assert!(rows <= 3000 + 3000 / 50 + 200, "{rows}");
    assert_eq!(s.t.len(), s.live.len());
    let r = recall(&s.t, &s.live, 96);
    assert!(r > 0.95, "recall {r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// deletes alone start no growth, so nothing is repaired and the merge of the dead fraction runs as it does without the key; so does a burst
/// of deletes that reaches the fraction before the next growth
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn deletes_alone_and_bursts_still_compact() {
    let mut s = Stream::new(repairing(), 3000);
    let mut merged = 0;
    for _ in 0..10 {
        for id in s.live.keys().copied().take(100).collect::<Vec<_>>() {
            s.delete(id);
        }
        assert!(!s.t.seal_now().unwrap(), "nothing to seal");
        merged += usize::from(s.t.merge_if_due().unwrap());
    }
    assert!(
        merged > 0,
        "deletes alone are compacted by the dead fraction"
    );
    assert_eq!(s.t.len(), s.live.len());
    // a burst at the fraction: the merge runs before any growth could repair
    let burst = s.live.len() / 5 + 1;
    for id in s.live.keys().copied().take(burst).collect::<Vec<_>>() {
        s.delete(id);
    }
    assert!(s.t.merge_if_due().unwrap());
    for _ in 0..4 {
        replace_round(&mut s, 100);
        no_link_to_a_deleted_row(&s.t);
    }
    let r = recall(&s.t, &s.live, 96);
    assert!(r > 0.95, "recall {r}");
}

/// a delta of a growth in which new ids took the slots of deleted rows replays to the same segment, ids and order by id included
#[test]
#[cfg_attr(miri, ignore = "builds graphs")]
fn a_delta_with_reused_slots_replays_its_growth() {
    use crate::grow::delta::{apply, encode};
    let s = Stream::new(repairing(), 3000);
    let base = Arc::clone(&lock(&s.t.write).segs[0]);
    let mut dead = vec![0u64; base.rows().div_ceil(64)];
    for r in 0..200 {
        dead[r >> 6] |= 1 << (r & 63);
    }
    let vectors: Vec<Vec<f32>> = (0..100).map(|i| vector(9_000_000 + i)).collect();
    let grow = |seg: &crate::segment::Segment, first: i64, dead: &[u64]| {
        let added: Vec<crate::grow::Added<'_>> = vectors
            .iter()
            .enumerate()
            .map(|(i, v)| (first + i as i64, first as u64 + i as u64, v.as_slice()))
            .collect();
        seg.grow(&added, dead, 64, None, 0, true, &|_| Ok(()))
            .unwrap()
    };
    // the first growth repairs, the second gives free slots away
    let (one, taken_one) = grow(&base.segment, 10_000, &dead);
    let (two, taken_two) = grow(&one, 20_000, &dead);
    assert!(!taken_two.is_empty(), "no slot was given away");
    let a = encode(&base.segment, &one, &taken_one).unwrap();
    let b = encode(&one, &two, &taken_two).unwrap();
    let back = apply(&apply(&base.segment, &a).unwrap(), &b).unwrap();
    let n = two.info().n;
    assert_eq!(back.info().n, n);
    for r in 0..n {
        assert_eq!(back.ids[r], two.ids[r], "row {r}");
        assert_eq!(back.links0(r), two.links0(r), "row {r}");
        assert_eq!(back.row_of(two.ids[r]), two.row_of(two.ids[r]), "row {r}");
    }
    for &r in &taken_two {
        assert_eq!(back.row_of(base.segment.ids[r as usize]), None, "row {r}");
    }
    s.t.close();
}
