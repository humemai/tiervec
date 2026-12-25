//! Research (tiervec#752): `TV_RENUMBER` a rebuild other row numbers and the same answers, also after adds, deletes, and a reopen.
//! Its own binary, because the switch is read once a process.
use std::collections::BTreeMap;

use tiervec::{Config, IdVector, Metric, Scratch, TieredIndex};

const DIM: usize = 512;
const N: usize = 12_000;

fn row(i: usize) -> Vec<f32> {
    let mut x = (i as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mut v: Vec<f32> = (0..DIM)
        .map(|d| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % 1000) as f32 / 1000.0 - 0.5 + ((i % 40 + d) % 40) as f32 / 40.0
        })
        .collect();
    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.iter_mut().for_each(|x| *x /= len);
    v
}

fn config() -> Config {
    let mut map: BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, v) in [
        ("graph.sq8", "true"),
        ("graph.sq8Only", "true"),
        ("mergeMode", "GROW"),
        ("tailLimit", "2000000"),
        ("tailAgeMs", "0"),
        ("buildThreads", "1"),
        ("graph.flat", "true"),
        ("graph.efConstruction", "64"),
        ("graph.M", "16"),
        ("graph.prunedDegree", "28"),
        ("graph.alpha", "1.1"),
    ] {
        map.insert(k.to_string(), v.to_string());
    }
    Config::from_map(map).unwrap()
}

/// ids and score bits of 50 searches
fn answers(t: &TieredIndex) -> Vec<Vec<(i64, u32)>> {
    let mut s = Scratch::new();
    let params = t.default_params(10).compact_ef(60);
    (0..50)
        .map(|q| {
            let hits = t.search(&row(100_000 + q), &params, &mut s).unwrap();
            hits.iter().map(|h| (h.id, h.score.to_bits())).collect()
        })
        .collect()
}

type Answers = Vec<Vec<(i64, u32)>>;

fn run(switch: &str) -> Vec<Answers> {
    // SAFETY: the one test of this binary, before the library reads it
    unsafe { std::env::set_var("TV_RENUMBER", switch) };
    let t = TieredIndex::create(DIM, Metric::Cosine, config()).unwrap();
    t.rebuild_from((0..N).map(|i| IdVector {
        id: i as i64,
        v: row(i),
    }))
    .unwrap();
    let mut out = vec![answers(&t)];
    for i in 0..1_000 {
        t.add((i * 7) as i64, &row(N + i)).unwrap();
        t.add((N + i) as i64, &row(2 * N + i)).unwrap();
    }
    t.seal_now().unwrap();
    t.merge_if_due().unwrap();
    for i in 0..300 {
        assert!(t.delete((i * 11) as i64).unwrap());
    }
    let after = answers(&t);
    assert!(after.iter().flatten().all(|h| h.0 >= 3300 || h.0 % 11 != 0));
    out.push(after);
    let dir = std::env::temp_dir().join(format!("tv-renumber-{}-{switch}", std::process::id()));
    t.checkpoint(&dir).unwrap();
    drop(t);
    let t = TieredIndex::open(&dir, config()).unwrap();
    while t.maintain_step().unwrap().is_some() {}
    out.push(answers(&t));
    drop(t);
    std::fs::remove_dir_all(&dir).unwrap();
    out
}

#[test]
fn renumbered_rows_give_the_same_answers() {
    // the switch is read once: this process runs one value, and a child runs the other
    if let Ok(path) = std::env::var("TV_RENUMBER_OUT") {
        let got = run(&std::env::var("TV_RENUMBER_AS").unwrap());
        let lines: String = got
            .iter()
            .flat_map(|phase| {
                phase.iter().map(|hits| {
                    let hits = hits.iter().map(|h| format!("{}:{}", h.0, h.1));
                    hits.collect::<Vec<_>>().join(" ") + "\n"
                })
            })
            .collect();
        std::fs::write(path, lines).unwrap();
        return;
    }
    let of = |switch: &str| {
        let path =
            std::env::temp_dir().join(format!("tv-renumber-{}-{switch}.txt", std::process::id()));
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .env("TV_RENUMBER_OUT", &path)
            .env("TV_RENUMBER_AS", switch)
            .status()
            .unwrap();
        assert!(status.success());
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        text.lines().map(str::to_string).collect::<Vec<_>>()
    };
    let plain = of("");
    assert_eq!(plain.len(), 150);
    for switch in ["bfs", "gorder"] {
        let got = of(switch);
        // right after the rebuild the graph is the same one: the same ids and score bits
        assert_eq!(got[..50], plain[..50], "{switch}");
        // later rows are linked from other row numbers (the entry is picked from a sample of rows), so only nearly the same
        let ids = |line: &str| -> Vec<String> {
            line.split(' ')
                .map(|h| h.split(':').next().unwrap().to_string())
                .collect()
        };
        for phase in [50..100, 100..150] {
            let same: usize = got[phase.clone()]
                .iter()
                .zip(&plain[phase.clone()])
                .map(|(a, b)| ids(a).iter().filter(|x| ids(b).contains(x)).count())
                .sum();
            println!("{switch} rows {phase:?}: {same} of 500 ids as without the switch");
            assert!(same >= 450, "{switch} {phase:?}: {same}");
        }
    }
}
