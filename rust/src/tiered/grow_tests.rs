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
        let start = segment
            .walk_start(&near, &|r| r == entry, &none)
            .unwrap();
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
