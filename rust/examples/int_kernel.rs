//! The integer dot of SQ8 codes beside the float kernel (tiervec#752, a research tool, not for the library). The forms are in
//! `src/intq8_forms.rs`; all integer forms give the same bits, which both parts check.
//!
//! `int_kernel kernel`: nanoseconds a row of each form, one row and four rows a call, over 16 rows that stay in the cache and over 256 MB
//! of rows in a random order, without and with a prefetch of the next rows.
//! `int_kernel walk --pool FILE --queries FILE --dir NEW_DIR [--rows N] [--threads T]`: an index of the first `N` rows of the pool (two
//! graphs and 2,000 rows in the tail), then the first 500 queries with each form, the forms taking turns in blocks of 50 queries: recall@10
//! and the CPU time of a search, on the graphs alone (`sealed`) and with the tail (`fresh`). The form of the walk and the form of the
//! tail's scan are set apart: with the tail, each integer form is measured in both places and in the tail alone (the walk in float).
use std::collections::BTreeMap;
use std::hint::black_box;
use std::io::Read;
use std::time::{Duration, Instant};

use tiervec::kernel_bench::{FORMS, Query, available, set_forms};
use tiervec::{Config, Freshness, IdVector, Metric, Scratch, TieredIndex};

fn arg(name: &str, default: &str) -> String {
    let mut a = std::env::args().skip_while(|a| a != name);
    a.nth(1).unwrap_or_else(|| default.to_string())
}

/// xorshift64*
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// nanoseconds a row: `order` is taken `group` rows a call, again and again for about `budget`
fn time(
    q: &Query,
    codes: &[i8],
    dim: usize,
    order: &[usize],
    group: usize,
    ahead: bool,
    budget: Duration,
) -> f64 {
    let row = |i: usize| &codes[i * dim..(i + 1) * dim];
    let start = Instant::now();
    let (mut rows, mut at) = (0usize, 0usize);
    loop {
        for _ in 0..256 {
            if at + 8 > order.len() {
                at = 0;
            }
            if ahead {
                for &i in &order[at + 4..at + 8] {
                    prefetch(row(i));
                }
            }
            let four = [0, 1, 2, 3].map(|k| row(order[at + k]));
            if group == 4 {
                black_box(q.dot4(black_box(four)));
            } else {
                for r in four {
                    black_box(q.dot(black_box(r)));
                }
            }
            at += 4;
            rows += 4;
        }
        let spent = start.elapsed();
        if spent >= budget {
            return spent.as_nanos() as f64 / rows as f64;
        }
    }
}

fn prefetch(row: &[i8]) {
    #[cfg(target_arch = "x86_64")]
    for line in row.chunks(64) {
        use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
        // SAFETY: a hint, it reads nothing
        unsafe { _mm_prefetch::<_MM_HINT_T0>(line.as_ptr()) };
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = row;
}

fn kernel() {
    let forms: Vec<usize> = (0..FORMS.len()).filter(|&f| available(f)).collect();
    let mut rng = Rng(752);
    let large = 256 << 20;
    let codes: Vec<i8> = (0..large).map(|_| (rng.next() >> 56) as u8 as i8).collect();
    let budget = Duration::from_millis(arg("--ms", "30").parse().unwrap());
    let reps: usize = arg("--reps", "5").parse().unwrap();
    println!("part\tdim\trows\tper_call\tform\tns_per_row_median\tmin\tmax");
    for dim in [768usize, 1024, 771] {
        let q: Vec<f32> = (0..dim)
            .map(|_| (rng.next() % 2001) as f32 / 1000.0 - 1.0)
            .collect();
        let queries: Vec<Query> = forms.iter().map(|&f| Query::new(&q, f)).collect();
        // the integer forms give one result
        let four = [0usize, 1, 2, 3].map(|i| &codes[i * dim..(i + 1) * dim]);
        let want = queries[1].dot4(four).map(f32::to_bits);
        for (q, &f) in queries.iter().zip(&forms).skip(1) {
            assert_eq!(q.dot4(four).map(f32::to_bits), want, "{}", FORMS[f]);
        }
        let n = large / dim;
        // `time` takes four rows and looks four ahead, so the first four come again at the end
        let cached: Vec<usize> = (0..16).chain(0..4).collect();
        let straight: Vec<usize> = (0..n).collect();
        let mut memory: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            memory.swap(i, (rng.next() % (i as u64 + 1)) as usize);
        }
        for (name, order, ahead) in [
            ("cache", &cached, false),
            ("straight", &straight, false),
            ("memory", &memory, false),
            ("memory-prefetch", &memory, true),
        ] {
            if ahead && !cfg!(target_arch = "x86_64") {
                continue;
            }
            for group in [1usize, 4] {
                let mut ns = vec![Vec::new(); forms.len()];
                for _ in 0..reps {
                    for (k, q) in queries.iter().enumerate() {
                        ns[k].push(time(q, &codes, dim, order, group, ahead, budget));
                    }
                }
                for (k, &f) in forms.iter().enumerate() {
                    let m = median(&mut ns[k]);
                    println!(
                        "kernel\t{dim}\t{name}\t{group}\t{}\t{m:.2}\t{:.2}\t{:.2}",
                        FORMS[f],
                        ns[k][0],
                        ns[k][reps - 1]
                    );
                }
            }
        }
    }
}

/// the first `n` rows of a file of two u32 (the second is the dimension) and then fp32 rows, one after another
fn read_rows(file: &str, n: usize) -> (Vec<f32>, usize) {
    let mut r = std::fs::File::open(file).unwrap_or_else(|e| panic!("{file}: {e}"));
    let mut h = [0u8; 8];
    r.read_exact(&mut h).unwrap();
    let dim = u32::from_le_bytes(h[4..8].try_into().unwrap()) as usize;
    let mut bytes = vec![0u8; 4 * dim * n];
    r.read_exact(&mut bytes).unwrap();
    let words = bytes.as_chunks::<4>().0.iter();
    (words.map(|&x| f32::from_le_bytes(x)).collect(), dim)
}

/// the ids of the 10 rows with the largest cosine
fn truth(base: &[f32], lengths: &[f32], q: &[f32]) -> Vec<i64> {
    let mut all: Vec<(f32, i64)> = base
        .chunks_exact(q.len())
        .zip(lengths)
        .enumerate()
        .map(|(i, (row, &len))| {
            let mut lanes = [0.0f32; 8];
            let ((a, ta), (b, tb)) = (q.as_chunks::<8>(), row.as_chunks::<8>());
            let rest: f32 = ta.iter().zip(tb).map(|(x, y)| x * y).sum();
            for (x, y) in a.iter().zip(b) {
                for j in 0..8 {
                    lanes[j] += x[j] * y[j];
                }
            }
            (
                (lanes.iter().sum::<f32>() + rest) / len.max(f32::MIN_POSITIVE),
                i as i64,
            )
        })
        .collect();
    all.select_nth_unstable_by(9, |a, b| b.0.total_cmp(&a.0));
    all[..10].iter().map(|&(_, id)| id).collect()
}

/// the CPU time of this thread in microseconds
fn cpu_us() -> f64 {
    #[cfg(unix)]
    {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the call writes the one struct that it is given
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
        t.tv_sec as f64 * 1e6 + t.tv_nsec as f64 / 1e3
    }
    #[cfg(not(unix))]
    0.0
}

fn walk() {
    let n: usize = arg("--rows", "100000").parse().unwrap();
    let (base, dim) = read_rows(&arg("--pool", ""), n);
    let (queries, qdim) = read_rows(&arg("--queries", ""), 500);
    assert_eq!(dim, qdim);
    // the 2,000 rows of the tail are scanned on codes, and so with the integer dots, only from 2^20 values on
    assert!(
        n > 5_000 && 2_000 * dim >= 1 << 20,
        "--rows above 5000 and at least 525 dimensions"
    );
    let dir = arg("--dir", "");
    assert!(
        !dir.is_empty() && !std::path::Path::new(&dir).exists(),
        "--dir names a folder that is not there yet"
    );
    let mut map: BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    let threads = arg("--threads", "4");
    for (k, v) in [
        ("graph.sq8", "true"),
        ("graph.sq8Only", "true"),
        ("tailLimit", "2000000"),
        ("tailAgeMs", "0"),
        ("buildThreads", threads.as_str()),
    ] {
        map.insert(k.to_string(), v.to_string());
    }
    let cfg = Config::from_map(map).unwrap();
    // the last 5,000 rows are added after the build: 3,000 of them are sealed into a second graph and 2,000 stay in the tail
    let first = n - 5_000;
    let t = TieredIndex::create(dim, Metric::Cosine, cfg.clone()).unwrap();
    let rows = base.chunks_exact(dim).enumerate();
    t.rebuild_from(rows.clone().take(first).map(|(i, v)| IdVector {
        id: i as i64,
        v: v.to_vec(),
    }))
    .unwrap();
    for (i, v) in rows.skip(first) {
        t.add(i as i64, v).unwrap();
        if i + 2_001 == n {
            assert!(t.seal_now().unwrap());
        }
    }
    t.checkpoint(&dir).unwrap();
    drop(t);
    // a tier that was opened makes its 1-bit records in maintenance steps
    let t = TieredIndex::open(&dir, cfg).unwrap();
    while let Some(work) = t.maintain_step().unwrap() {
        eprintln!("maintenance: {work:?}");
    }
    eprintln!(
        "segments {:?}, tail {}",
        t.segments_measured(),
        t.pending_tail()
    );
    assert_eq!(t.pending_tail(), 2_000);
    let lengths: Vec<f32> = base
        .chunks_exact(dim)
        .map(|r| r.iter().map(|x| x * x).sum::<f32>().sqrt())
        .collect();
    // a `sealed` search cannot return the 2,000 rows of the tail: its recall is against the other rows
    let [sealed_want, fresh_want] = [n - 2_000, n].map(|rows| {
        queries
            .chunks_exact(dim)
            .map(|q| truth(&base[..rows * dim], &lengths, q))
            .collect::<Vec<_>>()
    });
    let queries: Vec<&[f32]> = queries.chunks_exact(dim).collect();
    let forms: Vec<usize> = (0..FORMS.len()).filter(|&f| available(f)).collect();
    let mut s = Scratch::new();
    println!("part\tsearch\teffort\twalk\ttail\trecall\tp50_us\tmean_us\tsame_answers");
    for (name, sealed_only) in [("sealed", true), ("fresh", false)] {
        // (form of the walk, form of the tail's scan); `float` with `float` is the build before the integer dots, `avx2` with `avx2`
        // the build with them
        let mut pairs: Vec<(usize, usize)> = forms.iter().map(|&f| (f, f)).collect();
        if !sealed_only {
            pairs.extend(forms.iter().skip(1).map(|&f| (0, f)));
            pairs.push((1, 0));
        }
        let np = pairs.len();
        let want = if sealed_only {
            &sealed_want
        } else {
            &fresh_want
        };
        // every pair takes every block of queries equally often
        let rounds = arg("--rounds", "40")
            .parse::<usize>()
            .unwrap()
            .next_multiple_of(np);
        for effort in arg("--efs", "96,320").split(',') {
            let mut params = t.default_params(10).compact_ef(effort.parse().unwrap());
            if sealed_only {
                params = params.freshness(Freshness::SealedOnly);
            }
            let answer = |q: &[f32], s: &mut Scratch| {
                let hits = t.search(q, &params, s).unwrap();
                hits.iter()
                    .map(|h| (h.id, h.score.to_bits()))
                    .collect::<Vec<_>>()
            };
            // every integer form gives the answers of the others, and the form of the tail changes none: one reference for a float walk
            // and one for an integer walk
            let reference = [0, 1].map(|f| {
                set_forms(f, f);
                queries
                    .iter()
                    .map(|q| answer(q, &mut s))
                    .collect::<Vec<_>>()
            });
            let mut same = vec![0usize; np];
            let mut found = vec![0usize; np];
            for (k, &(walk, tail)) in pairs.iter().enumerate() {
                set_forms(walk, tail);
                for (i, q) in queries.iter().enumerate() {
                    let got = answer(q, &mut s);
                    found[k] += got.iter().filter(|h| want[i].contains(&h.0)).count();
                    same[k] += usize::from(got == reference[usize::from(walk != 0)][i]);
                }
                assert!(
                    same[k] == queries.len(),
                    "walk {} tail {} answers differently",
                    FORMS[walk],
                    FORMS[tail]
                );
            }
            let mut times = vec![Vec::new(); np];
            for round in 0..rounds {
                for (i, block) in queries.chunks(50).enumerate() {
                    let k = (i + round) % np;
                    set_forms(pairs[k].0, pairs[k].1);
                    for q in block {
                        let at = cpu_us();
                        black_box(t.search(q, &params, &mut s).unwrap());
                        times[k].push(cpu_us() - at);
                    }
                }
            }
            for (k, &(walk, tail)) in pairs.iter().enumerate() {
                let mean = times[k].iter().sum::<f64>() / times[k].len() as f64;
                println!(
                    "walk\t{name}\t{effort}\t{}\t{}\t{:.4}\t{:.1}\t{mean:.1}\t{}/{}",
                    FORMS[walk],
                    FORMS[tail],
                    found[k] as f64 / (10 * queries.len()) as f64,
                    median(&mut times[k]),
                    same[k],
                    queries.len()
                );
            }
        }
    }
    set_forms(1, 1);
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("kernel") => kernel(),
        Some("walk") => walk(),
        _ => panic!("kernel or walk"),
    }
}
