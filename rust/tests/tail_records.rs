//! Research arm: the tail of a `graph.sq8` index scans 1-bit records first and then fp32.
use tiervec::{Config, Metric, Scratch, SearchParams, TieredIndex};

const DIM: usize = 512;

fn vector(i: u64) -> Vec<f32> {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..DIM)
        .map(|j| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % 2001) as f32 / 1000.0 - 1.0 + if j % 3 == 0 { 0.5 } else { 0.0 }
        })
        .collect()
}

#[test]
fn answers_as_the_fp32_tail() {
    for metric in [Metric::Cosine, Metric::L2, Metric::Dot] {
        let tier = |sq8: bool| {
            let mut map: Vec<(&str, String)> = Config::default().to_map();
            for (k, v) in &mut map {
                match *k {
                    "graph.sq8" => *v = sq8.to_string(),
                    "tailLimit" => *v = "1000000".into(),
                    "tailAgeMs" => *v = "0".into(),
                    _ => {}
                }
            }
            TieredIndex::create(DIM, metric, Config::from_map(map).unwrap()).unwrap()
        };
        // without graph.sq8 the tail is scanned in fp32
        let (plain, coded) = (tier(false), tier(true));
        for t in [&plain, &coded] {
            (0..700).for_each(|i| t.add(i, &vector(i as u64)).unwrap());
            (0..700).step_by(7).for_each(|i| {
                t.delete(i).unwrap();
            });
            (1..700)
                .step_by(11)
                .for_each(|i| t.add(i, &vector(5000 + i as u64)).unwrap());
        }
        let mut s = Scratch::new();
        let params = SearchParams::new(10, 40);
        for q in 0..30 {
            let q = vector(1_000_000 + q);
            let a = plain.search(&q, &params, &mut s).unwrap();
            let b = coded.search(&q, &params, &mut s).unwrap();
            let ids = |h: &[tiervec::Hit]| {
                h.iter()
                    .map(|h| (h.id, h.score.to_bits()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(ids(&a), ids(&b), "{metric:?}");
        }
    }
}
