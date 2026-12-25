//! `SearchParams::integer_tail` (on by default in this research arm): the scan of the unsealed rows returns the same ids and score bits with it on and off.
use tiervec::{Config, IdFilter, Metric, Scratch, SearchParams, TieredIndex};

fn vector(dim: usize, i: u64) -> Vec<f32> {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..dim)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % 2001) as f32 / 1000.0 - 1.0
        })
        .collect()
}

#[test]
fn the_hits_are_the_same() {
    for dim in [7usize, 64, 300] {
        for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
            let mut map: Vec<(&str, String)> = Config::default().to_map();
            for (k, v) in &mut map {
                match *k {
                    "tailQuant" => *v = "SQ8".into(),
                    "tailLimit" => *v = "1000000".into(),
                    "tailAgeMs" => *v = "0".into(),
                    _ => {}
                }
            }
            let t = TieredIndex::create(dim, metric, Config::from_map(map).unwrap()).unwrap();
            for i in 0..3000u64 {
                // every third row lies close to the one before it: intervals that overlap at the edge of the k best
                let mut v = vector(dim, i - u64::from(i % 3 == 2));
                v[i as usize % dim] += 1e-4;
                t.add(i as i64, &v).unwrap();
            }
            for i in (0..3000).step_by(11) {
                t.delete(i).unwrap();
            }
            let mut s = Scratch::new();
            let odd = |id: i64| id % 2 == 1;
            for q in 0..60 {
                let q = vector(dim, if q % 2 == 0 { q * 17 } else { 100_000 + q });
                for k in [1, 10, 50] {
                    for filter in [None, Some(&odd as &dyn IdFilter)] {
                        let mut p = SearchParams::new(k, 100).integer_tail(false);
                        if let Some(f) = filter {
                            p = p.filter(f);
                        }
                        let bits = |p: &SearchParams<'_>, s: &mut Scratch| {
                            let hits = t.search(&q, p, s).unwrap();
                            hits.iter()
                                .map(|h| (h.id, h.score.to_bits()))
                                .collect::<Vec<_>>()
                        };
                        let off = bits(&p, &mut s);
                        assert_eq!(
                            off,
                            bits(&p.integer_tail(true), &mut s),
                            "{dim} {metric:?} {k}"
                        );
                        assert!(!off.is_empty());
                    }
                }
            }
        }
    }
}
