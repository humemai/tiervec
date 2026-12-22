//! Peak memory of the in-memory tier's builds with an fp16 copy and codes (tiervec#642): a bulk load (`rebuild_from`) and one big merge, with
//! recall@10 against an exact scan and the distances of each build. One JSON line per event. It times nothing that may be quoted.
//!
//! Arguments: `pool.bin queries.bin codes(sq8|rabitq4) mode(rebuild|insert) rows seed`. The pool and query files are `u32 n, u32 d`, then
//! `n * d` little-endian f32. With `ACCOUNT=1` it also prints the live heap allocations at the peak of each build, by the place that made them
//! (requested bytes, not resident ones); the backtraces cost time and memory, so do not read the other figures of such a run.

#![allow(clippy::chunks_exact_to_as_chunks)]

use std::alloc::{GlobalAlloc, Layout as Alloc, System};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tiervec::{Config, IdVector, MergeMode, Metric, Scratch, SearchParams, TieredIndex, distances};

/// an allocation of at least this many bytes is listed with the place that made it
const BIG: usize = 1 << 20;

static TRACK: AtomicBool = AtomicBool::new(false);
static LIVE: AtomicUsize = AtomicUsize::new(0);
static SNAPPED: AtomicUsize = AtomicUsize::new(0);
/// live bytes and blocks of the small allocations, by the power of two above their size
static SMALL: [(AtomicUsize, AtomicUsize); 21] =
    [const { (AtomicUsize::new(0), AtomicUsize::new(0)) }; 21];
/// the live big allocations: address to size and place
type Bigs = Option<HashMap<usize, (usize, Arc<str>)>>;
static BIGS: Mutex<Bigs> = Mutex::new(None);
/// place, requested bytes, blocks
type Books = Vec<(String, usize, usize)>;
static PEAK: Mutex<Books> = Mutex::new(Vec::new());

thread_local! {
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

struct Tracking;

/// the frames of this crate that are on the stack, innermost first
fn place() -> Arc<str> {
    let text = std::backtrace::Backtrace::force_capture().to_string();
    let mut frames: Vec<String> = Vec::new();
    for l in text.lines() {
        let l = l.trim();
        let Some((_, name)) = l.split_once(": ") else {
            continue;
        };
        if (name.contains("tiervec::") || name.contains("build_mem::"))
            && !name.contains("Tracking")
            && !name.contains("build_mem::place")
            && !name.contains("build_mem::note")
        {
            frames.push(name.replace("tiervec::", ""));
            if frames.len() == 3 {
                break;
            }
        }
    }
    frames.join(" < ").into()
}

/// keeps the books of one allocation (`add`) or free, and copies the table of the live ones when the total is 32 MiB above the last copy
fn note(ptr: usize, size: usize, add: bool) {
    if !TRACK.load(Ordering::Relaxed) || INSIDE.with(Cell::get) {
        return;
    }
    INSIDE.with(|c| c.set(true));
    if size >= BIG {
        let mut bigs = BIGS.lock().unwrap();
        let map = bigs.get_or_insert_with(HashMap::new);
        if add {
            map.insert(ptr, (size, place()));
            LIVE.fetch_add(size, Ordering::Relaxed);
        } else if let Some((s, _)) = map.remove(&ptr) {
            LIVE.fetch_sub(s, Ordering::Relaxed);
        }
    } else {
        let class = (usize::BITS - size.max(1).leading_zeros()) as usize;
        let (bytes, blocks) = &SMALL[class.min(20)];
        if add {
            bytes.fetch_add(size, Ordering::Relaxed);
            blocks.fetch_add(1, Ordering::Relaxed);
            LIVE.fetch_add(size, Ordering::Relaxed);
        } else {
            // a block from before the tracking began is not on the books
            let known = bytes.try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                v.checked_sub(size)
            });
            if known.is_ok() {
                blocks.fetch_sub(1, Ordering::Relaxed);
                LIVE.fetch_sub(size, Ordering::Relaxed);
            }
        }
    }
    let now = LIVE.load(Ordering::Relaxed);
    if add && now > SNAPPED.load(Ordering::Relaxed) + (32 << 20) {
        SNAPPED.store(now, Ordering::Relaxed);
        let mut by_place: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for (size, at) in BIGS.lock().unwrap().iter().flat_map(|m| m.values()) {
            let e = by_place.entry(at.to_string()).or_default();
            e.0 += size;
            e.1 += 1;
        }
        for (class, (bytes, blocks)) in SMALL.iter().enumerate() {
            let b = bytes.load(Ordering::Relaxed);
            if b >= 16 << 20 {
                by_place.insert(
                    format!("small blocks under {} bytes", 1usize << class),
                    (b, blocks.load(Ordering::Relaxed)),
                );
            }
        }
        *PEAK.lock().unwrap() = by_place.into_iter().map(|(k, v)| (k, v.0, v.1)).collect();
    }
    INSIDE.with(|c| c.set(false));
}

// SAFETY: every call goes to the system allocator with the same arguments; the books beside it do not touch the blocks
unsafe impl GlobalAlloc for Tracking {
    unsafe fn alloc(&self, l: Alloc) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        note(p as usize, l.size(), true);
        p
    }
    unsafe fn alloc_zeroed(&self, l: Alloc) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(l) };
        note(p as usize, l.size(), true);
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Alloc) {
        note(p as usize, l.size(), false);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Alloc, size: usize) -> *mut u8 {
        note(p as usize, l.size(), false);
        let q = unsafe { System.realloc(p, l, size) };
        note(q as usize, size, true);
        q
    }
}

#[global_allocator]
static GLOBAL: Tracking = Tracking;

struct Pool {
    file: File,
    n: usize,
    dim: usize,
}

impl Pool {
    fn open(path: &str) -> Pool {
        let file = File::open(path).unwrap();
        let mut h = [0u8; 8];
        file.read_exact_at(&mut h, 0).unwrap();
        Pool {
            file,
            n: u32::from_le_bytes(h[..4].try_into().unwrap()) as usize,
            dim: u32::from_le_bytes(h[4..].try_into().unwrap()) as usize,
        }
    }

    fn rows(&self, row: usize, rows: usize) -> Vec<f32> {
        assert!(row + rows <= self.n, "the pool is too small");
        let mut b = vec![0u8; rows * self.dim * 4];
        self.file
            .read_exact_at(&mut b, 8 + (row * self.dim * 4) as u64)
            .unwrap();
        b.chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect()
    }
}

fn unit(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 16];
    let (xs, ys) = (a.chunks_exact(16), b.chunks_exact(16));
    let rest = xs.remainder().iter().zip(ys.remainder());
    let rest: f32 = rest.map(|(x, y)| x * y).sum();
    for (x, y) in xs.zip(ys) {
        for i in 0..16 {
            acc[i] += x[i] * y[i];
        }
    }
    acc.iter().sum::<f32>() + rest
}

/// the exact 10 nearest ids of each query by cosine over `live` (id to pool row)
fn exact(pool: &Pool, queries: &[Vec<f32>], live: &BTreeMap<i64, usize>) -> Vec<Vec<i64>> {
    let mut rows: Vec<(usize, i64)> = live.iter().map(|(&id, &row)| (row, id)).collect();
    rows.sort_unstable();
    let parts: Vec<Vec<Vec<(f32, i64)>>> = std::thread::scope(|s| {
        let handles: Vec<_> = rows
            .chunks(rows.len().div_ceil(3))
            .map(|chunk| {
                s.spawn(move || {
                    let mut best = vec![Vec::<(f32, i64)>::new(); queries.len()];
                    let mut i = 0;
                    while i < chunk.len() {
                        let first = chunk[i].0;
                        let mut j = i + 1;
                        while j < chunk.len() && chunk[j].0 < first + 512 {
                            j += 1;
                        }
                        let block = pool.rows(first, chunk[j - 1].0 - first + 1);
                        for &(row, id) in &chunk[i..j] {
                            let at = (row - first) * pool.dim;
                            let mut v = block[at..at + pool.dim].to_vec();
                            unit(&mut v);
                            for (q, b) in queries.iter().zip(&mut best) {
                                let d = -dot(q, &v);
                                if b.len() < 10 || d < b[9].0 {
                                    let p = b.partition_point(|x| x.0 <= d);
                                    b.insert(p, (d, id));
                                    b.truncate(10);
                                }
                            }
                        }
                        i = j;
                    }
                    best
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    (0..queries.len())
        .map(|q| {
            let mut all: Vec<(f32, i64)> =
                parts.iter().flat_map(|p| p[q].iter().copied()).collect();
            all.sort_by(|a, b| a.0.total_cmp(&b.0));
            all.into_iter().take(10).map(|x| x.1).collect()
        })
        .collect()
}

/// recall@10 at the default effort and at beams 100 and 400
fn recall(t: &TieredIndex, queries: &[Vec<f32>], truth: &[Vec<i64>]) -> [f64; 3] {
    let params = [
        t.default_params(10),
        SearchParams::new(10, 100).compact_ef(100),
        SearchParams::new(10, 400).compact_ef(400),
    ];
    let mut scratch = Scratch::new();
    params.map(|p| {
        let mut found = 0;
        for (q, want) in queries.iter().zip(truth) {
            let hits = t.search(q, &p, &mut scratch).unwrap();
            found += hits.iter().filter(|h| want.contains(&h.id)).count();
        }
        found as f64 / (10 * queries.len()) as f64
    })
}

fn anon_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("RssAnon:"))
        .and_then(|v| v.split_whitespace().next().map(|n| n.parse().unwrap()))
        .unwrap()
}

fn cpu_s() -> f64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid pointer to a timespec
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) };
    t.tv_sec as f64 + t.tv_nsec as f64 / 1e9
}

/// runs a build and returns its figures as the body of a JSON object; prints the account when it is asked for
fn measured(what: &str, account: bool, build: impl FnOnce()) -> String {
    // SAFETY: no preconditions
    unsafe { libc::malloc_trim(0) };
    let before = anon_kib();
    let stop = Arc::new(AtomicBool::new(false));
    let peak = Arc::new(AtomicU64::new(before));
    let (s, p) = (stop.clone(), peak.clone());
    let sampler = std::thread::spawn(move || {
        while !s.load(Ordering::Relaxed) {
            p.fetch_max(anon_kib(), Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    });
    SNAPPED.store(LIVE.load(Ordering::Relaxed), Ordering::Relaxed);
    let (dist, cpu, wall) = (distances::total(), cpu_s(), std::time::Instant::now());
    build();
    let (dist, cpu, wall) = (
        distances::total() - dist,
        cpu_s() - cpu,
        wall.elapsed().as_secs_f64(),
    );
    stop.store(true, Ordering::Relaxed);
    sampler.join().unwrap();
    if account {
        let rows = std::mem::take(&mut *PEAK.lock().unwrap());
        let mut rows = rows;
        rows.sort_by_key(|r| std::cmp::Reverse(r.1));
        eprintln!(
            "--- {what}: live heap at the peak, {} MiB over the start of the tracking",
            SNAPPED.load(Ordering::Relaxed) >> 20
        );
        for (place, bytes, blocks) in rows.iter().take(14) {
            eprintln!("{:>7} MiB {blocks:>9} blocks  {place}", bytes >> 20);
        }
    }
    format!(
        "\"anon_before_kib\":{before},\"anon_peak_kib\":{},\"anon_after_kib\":{},\"distances\":{dist},\"cpu_s\":{cpu:.1},\"wall_s\":{wall:.1}",
        peak.load(Ordering::Relaxed),
        anon_kib()
    )
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [pool_path, query_path, codes, mode, rows, seed] = &a[..] else {
        panic!("pool queries sq8|rabitq4 rebuild|insert rows seed");
    };
    let account = std::env::var_os("ACCOUNT").is_some();
    TRACK.store(account, Ordering::Relaxed);
    let n: usize = rows.parse().unwrap();
    let pool = Pool::open(pool_path);
    let query_pool = Pool::open(query_path);
    let queries: Vec<Vec<f32>> = (0..1000)
        .map(|i| {
            let mut q = query_pool.rows(i, 1);
            unit(&mut q);
            q
        })
        .collect();
    let mut cfg = Config::defaults();
    match codes.as_str() {
        "sq8" => cfg.graph.sq8 = true,
        "rabitq4" => cfg.graph.rabitq_bits = 4,
        other => panic!("codes {other}"),
    }
    cfg.graph.fp16 = true;
    cfg.graph.seed = seed.parse().unwrap();
    cfg.build_threads = 3;
    cfg.merge_mode = match mode.as_str() {
        "rebuild" => MergeMode::Rebuild,
        "insert" => MergeMode::Insert,
        other => panic!("mode {other}"),
    };
    // one tail holds the whole stream, and the merge is the one that the program asks for
    cfg.tail_limit = 1_000_000;
    cfg.tail_age_ms = 0;
    cfg.merge_trigger_ratio = 0.0;
    cfg.max_segments = 8;
    cfg.merge_rate_per_sec = 0;
    let t = TieredIndex::create(pool.dim, Metric::Cosine, cfg).unwrap();
    let tag = format!("\"codes\":\"{codes}\",\"mode\":\"{mode}\",\"rows\":{n},\"seed\":{seed}");

    let load = measured("load", account, || {
        t.rebuild_from((0..n).map(|i| IdVector {
            id: i as i64,
            v: pool.rows(i, 1),
        }))
        .unwrap();
    });
    let mut live: BTreeMap<i64, usize> = (0..n).map(|i| (i as i64, i)).collect();
    let truth = exact(&pool, &queries, &live);
    let [auto, b100, b400] = recall(&t, &queries, &truth);
    println!(
        "{{\"event\":\"load\",{tag},{load},\"bytes_held\":{},\"recall_auto\":{auto:.4},\"recall_100\":{b100:.4},\"recall_400\":{b400:.4}}}",
        t.bytes_held()
    );

    // 20 % new rows, 5 % updates and 5 % deletes of the loaded ones, then one seal: a big segment with a tenth hidden and a small one
    let mut next = n;
    for i in 0..n / 5 {
        let id = (n + i) as i64;
        t.add(id, &pool.rows(next, 1)).unwrap();
        live.insert(id, next);
        next += 1;
    }
    for i in 0..n / 20 {
        let id = (i * 20 + 3) as i64;
        t.add(id, &pool.rows(next, 1)).unwrap();
        live.insert(id, next);
        next += 1;
    }
    for i in 0..n / 20 {
        let id = (i * 20 + 11) as i64;
        assert!(t.delete(id).unwrap());
        live.remove(&id);
    }
    assert!(t.seal_now().unwrap());
    assert_eq!(t.segment_count(), 2);
    let held_before = t.bytes_held();
    let merge = measured("merge", account, || {
        assert!(t.merge_now().unwrap());
    });
    assert_eq!((t.segment_count(), t.len()), (1, live.len()));
    let truth = exact(&pool, &queries, &live);
    let [auto, b100, b400] = recall(&t, &queries, &truth);
    println!(
        "{{\"event\":\"merge\",{tag},{merge},\"live\":{},\"bytes_held_before\":{held_before},\"bytes_held\":{},\"recall_auto\":{auto:.4},\"recall_100\":{b100:.4},\"recall_400\":{b400:.4}}}",
        live.len(),
        t.bytes_held()
    );
}
