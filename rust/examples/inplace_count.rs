//! Research only (tiervec#752, `inplace`): the graph that is edited where it lies (`tiervec::inplace`) and the graph that grows by versions
//! (`TieredIndex`, `MergeMode::Grow`) under one write stream, counted alike: instructions of the program by kind of call, bytes from a counting
//! allocator, and recall. Nothing here is a time.
//! `inplace_count --data D --arm inplace|tier [--n N] [--ops K] [--mix write|renew] [--fresh] [--efs 40,80] [--truth DIR] [--onebit AUTO|false]
//! [--rin R] [--rout R] [--onehop] [--threads T]`
//! `write`: 444 adds, 268 updates, 179 deletes, 109 searches in 1000 (`mem_account`). `renew`: as many rows go as come, one update for each pair
//! of a delete and an add; `--ops` counts the rows written.
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use tiervec::inplace::{GraphSettings, InplaceIndex, Scratch as InplaceScratch};
use tiervec::{Config, IdVector, Metric, Scratch, TieredIndex};

const DIM: usize = 768;
const MIB: f64 = 1024.0 * 1024.0;
const SEAL: usize = 500;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

struct Counting;

fn grew(size: usize) {
    let now = LIVE.fetch_add(size, Relaxed) + size;
    PEAK.fetch_max(now, Relaxed);
}

// SAFETY: every call goes to the system allocator with the arguments as they came
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        grew(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        grew(l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        // both blocks can be held while the bytes move
        grew(size);
        let q = unsafe { System.realloc(p, l, size) };
        LIVE.fetch_sub(l.size(), Relaxed);
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn arg(name: &str, default: &str) -> String {
    let mut a = std::env::args().skip_while(|a| a != name);
    a.nth(1).unwrap_or_else(|| default.to_string())
}

fn num(name: &str, default: usize) -> usize {
    arg(name, &default.to_string()).parse().unwrap()
}

fn has(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

/// a line of `/proc/self/status` in MiB
fn status(key: &str) -> f64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    let l = s.lines().find(|l| l.starts_with(key)).unwrap();
    l.split_whitespace().nth(1).unwrap().parse::<f64>().unwrap() / 1024.0
}

/// the rows of a vector file, read one at a time and of length 1, so that a run of 1M rows holds no copy of them
struct Vectors(std::fs::File);

impl Vectors {
    fn open(file: &str) -> Vectors {
        Vectors(std::fs::File::open(file).unwrap())
    }

    fn row(&self, row: usize) -> Vec<f32> {
        // practice rows only
        assert!(row < 5_000_000);
        let mut bytes = [0u8; DIM * 4];
        let at = 8 + (row * DIM * 4) as u64;
        self.0.read_exact_at(&mut bytes, at).unwrap();
        let words = bytes.as_chunks::<4>().0;
        let mut v: Vec<f32> = words.iter().map(|b| f32::from_le_bytes(*b)).collect();
        let len = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-20);
        v.iter_mut().for_each(|x| *x /= len);
        v
    }
}

unsafe extern "C" {
    fn syscall(number: i64, ...) -> i64;
    fn ioctl(fd: i32, request: u64, ...) -> i32;
}

/// the instructions of this thread and of the threads that it starts after this, outside the kernel, while the counter is on; a processor of
/// two kinds of core has one counter for each
struct Instructions(Vec<std::fs::File>);

impl Instructions {
    fn new() -> Instructions {
        let kinds: Vec<u64> = ["cpu_core", "cpu_atom"]
            .iter()
            .filter_map(|p| {
                let file = format!("/sys/bus/event_source/devices/{p}/type");
                std::fs::read_to_string(file).ok()?.trim().parse().ok()
            })
            .collect();
        let kinds = if kinds.is_empty() { vec![0] } else { kinds };
        let open = |kind: u64| {
            // `perf_event_attr`: hardware event, instructions of the PMU `kind`; disabled, inherited, no kernel, no hypervisor
            let mut attr = [0u64; 16];
            attr[0] = 128 << 32;
            attr[1] = kind << 32 | 1;
            attr[5] = 1 | 1 << 1 | 1 << 5 | 1 << 6;
            // SAFETY: x86-64 perf_event_open reads `size` bytes of `attr`
            let fd = unsafe { syscall(298, attr.as_ptr(), 0i32, -1i32, -1i32, 0u64) };
            assert!(fd >= 0, "perf_event_open");
            // SAFETY: a descriptor that was just opened and that only this file owns
            unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd as i32) }
        };
        Instructions(kinds.into_iter().map(open).collect())
    }

    fn switch(&self, request: u64) {
        for f in &self.0 {
            // SAFETY: an ioctl of a perf descriptor without an argument
            unsafe { ioctl(std::os::fd::AsRawFd::as_raw_fd(f), request, 0u64) };
        }
    }

    fn of<T>(&self, f: impl FnOnce() -> T) -> T {
        self.switch(0x2400);
        let out = f();
        self.switch(0x2401);
        out
    }

    /// thousands since the start
    fn k(&self) -> f64 {
        let read = |f: &std::fs::File| {
            let mut n = [0u8; 8];
            std::io::Read::read_exact(&mut &*f, &mut n).unwrap();
            u64::from_ne_bytes(n)
        };
        self.0.iter().map(read).sum::<u64>() as f64 / 1000.0
    }
}

fn config() -> Config {
    let defaults = Config::defaults().to_map().into_iter();
    let mut map: BTreeMap<String, String> = defaults.map(|(k, v)| (k.to_string(), v)).collect();
    for (k, v) in [
        ("graph.sq8", "true".to_string()),
        ("graph.sq8Only", "true".to_string()),
        ("mergeMode", "GROW".to_string()),
        // the seals are called by the run, every 500 rows, so that a run repeats exactly
        ("tailLimit", "2000000".to_string()),
        ("tailAgeMs", "0".to_string()),
        ("deadFraction", "0.1".to_string()),
        ("buildThreads", arg("--threads", "2")),
        ("oneBitWalk", arg("--onebit", "AUTO")),
        ("graph.flat", "true".to_string()),
        ("graph.prunedDegree", "28".to_string()),
        ("graph.M", "16".to_string()),
        ("graph.efConstruction", "64".to_string()),
        ("graph.alpha", "1.1".to_string()),
    ] {
        map.insert(k.to_string(), v);
    }
    Config::from_map(map).unwrap()
}

#[allow(clippy::large_enum_variant)] // one of each run
enum Arm {
    Tier(TieredIndex, Scratch),
    Inplace(InplaceIndex, InplaceScratch),
}

impl Arm {
    /// loads the rows `(id, row of the file)`
    fn load(pool: &Vectors, rows: &[(i64, usize)]) -> Arm {
        if arg("--arm", "inplace") == "tier" {
            let t = TieredIndex::create(DIM, Metric::Cosine, config()).unwrap();
            t.rebuild_from(rows.iter().map(|&(id, at)| IdVector {
                id,
                v: pool.row(at),
            }))
            .unwrap();
            while t.maintain_step().unwrap().is_some() {}
            return Arm::Tier(t, Scratch::new());
        }
        let step = (rows.len() / 2048).max(1);
        let sample: Vec<Vec<f32>> = rows.iter().step_by(step).map(|r| pool.row(r.1)).collect();
        let base = GraphSettings::default();
        let set = GraphSettings {
            repair_in: num("--rin", base.repair_in),
            repair_out: num("--rout", base.repair_out),
            repair_two_hops: !has("--onehop"),
            degree: num("--degree", base.degree),
            cap: num("--cap", base.cap),
            ef_build: num("--efc", base.ef_build),
            alpha: arg("--alpha", &base.alpha.to_string()).parse().unwrap(),
            ..base
        };
        println!("SETTINGS {set:?}");
        let t = InplaceIndex::new(DIM, Metric::Cosine, set, SEAL, &sample);
        drop(sample);
        let each = rows.iter().map(|&(id, at)| (id, pool.row(at)));
        let c = t.load(each, num("--threads", 2));
        let n = rows.len() as f64;
        println!(
            "WORK load walk {:.1} pair {:.1} prunes {:.2}",
            c.walk as f64 / n,
            c.pair as f64 / n,
            c.prunes as f64 / n
        );
        Arm::Inplace(t, InplaceScratch::default())
    }

    fn add(&self, id: i64, v: &[f32]) {
        match self {
            Arm::Tier(t, _) => t.add(id, v).unwrap(),
            Arm::Inplace(t, _) => t.add(id, v),
        }
    }

    fn delete(&self, id: i64) {
        assert!(match self {
            Arm::Tier(t, _) => t.delete(id).unwrap(),
            Arm::Inplace(t, _) => t.delete(id),
        });
    }

    fn seal(&self) {
        match self {
            Arm::Tier(t, _) => {
                t.seal_now().unwrap();
                t.merge_if_due().unwrap();
                while t.maintain_step().unwrap().is_some() {}
            }
            Arm::Inplace(t, _) => t.seal_now(),
        }
    }

    fn search(&mut self, q: &[f32], ef: usize) -> Vec<i64> {
        let hits = match self {
            Arm::Tier(t, s) => {
                let params = t.default_params(10).compact_ef(ef);
                t.search(q, &params, s).unwrap()
            }
            Arm::Inplace(t, s) => t.search(q, 10, ef, s),
        };
        hits.iter().map(|h| h.id).collect()
    }

    /// distances on the 8-bit codes and 1-bit estimates of the searches since the last call
    fn scored(&mut self) -> (u64, u64) {
        match self {
            #[cfg(feature = "walk-count")]
            Arm::Tier(..) => {
                let c = tiervec::walk_counts::take();
                (c[2], c[3])
            }
            #[cfg(not(feature = "walk-count"))]
            Arm::Tier(..) => (0, 0),
            Arm::Inplace(_, s) => (std::mem::take(&mut s.counts).walk, 0),
        }
    }

    fn line(&self, what: &str, base: usize, rss: f64) {
        let live = (LIVE.load(Relaxed) - base) as f64 / MIB;
        print!(
            "MEM {what} live {live:.1} rss {:.1}",
            status("RssAnon") - rss
        );
        match self {
            Arm::Tier(t, _) => {
                let (rows, links, longest) = t.link_stats();
                let held = t.bytes_held() as f64 / MIB;
                println!(
                    " held {held:.1} rows {rows} len {} links {links} longest {longest}",
                    t.len()
                );
            }
            Arm::Inplace(t, _) => println!(" {:?}", t.shape()),
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn dot_fast(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 32];
    for (x, y) in a.as_chunks::<32>().0.iter().zip(b.as_chunks::<32>().0) {
        for i in 0..32 {
            s[i] = x[i].mul_add(y[i], s[i]);
        }
    }
    s.iter().sum()
}

/// the ten nearest ids of every query among `live`, kept in the file `cache`
fn truth(
    pool: &Vectors,
    queries: &[Vec<f32>],
    live: &[(i64, usize)],
    cache: &str,
) -> Vec<Vec<i64>> {
    let parse = |l: &str| l.split(' ').map(|v| v.parse().unwrap()).collect();
    if let Ok(text) = std::fs::read_to_string(cache) {
        return text.lines().map(parse).collect();
    }
    assert!(
        std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
    );
    let half = |part: &[(i64, usize)]| {
        let mut best: Vec<Vec<(f32, i64)>> = vec![Vec::new(); queries.len()];
        for &(id, at) in part {
            let v = pool.row(at);
            for (q, b) in queries.iter().zip(&mut best) {
                // SAFETY: the features were just looked for
                let s = unsafe { dot_fast(q, &v) };
                if b.len() < 10 || s > b[9].0 {
                    let i = b.partition_point(|x| x.0 > s);
                    b.insert(i, (s, id));
                    b.truncate(10);
                }
            }
        }
        best
    };
    let (a, b) = live.split_at(live.len() / 2);
    let (mut a, b) = std::thread::scope(|s| {
        let b = s.spawn(|| half(b));
        (half(a), b.join().unwrap())
    });
    for (a, b) in a.iter_mut().zip(b) {
        a.extend(b);
        a.sort_by(|x, y| y.0.total_cmp(&x.0));
        a.truncate(10);
    }
    let out: Vec<Vec<i64>> = a
        .into_iter()
        .map(|r| r.into_iter().map(|x| x.1).collect())
        .collect();
    let line = |r: &Vec<i64>| r.iter().map(i64::to_string).collect::<Vec<_>>().join(" ") + "\n";
    let tmp = format!("{cache}.{}", std::process::id());
    std::fs::write(&tmp, out.iter().map(line).collect::<String>()).unwrap();
    std::fs::rename(tmp, cache).unwrap();
    out
}

fn recall(arm: &mut Arm, queries: &[Vec<f32>], want: &[Vec<i64>], state: &str) {
    for ef in arg("--efs", "20,30,40,60,80,120,160,240").split(',') {
        let ef: usize = ef.parse().unwrap();
        arm.scored();
        let count = Instructions::new();
        let mut found = 0;
        for (q, want) in queries.iter().zip(want) {
            let got = count.of(|| arm.search(q, ef));
            found += got.iter().filter(|id| want.contains(id)).count();
        }
        let n = queries.len() as f64;
        let (codes, bits) = arm.scored();
        println!(
            "SEARCH {state} {ef} recall {:.4} kinstr {:.1} codes {:.1} bits {:.1}",
            found as f64 / (10.0 * n),
            count.k() / n,
            codes as f64 / n,
            bits as f64 / n
        );
    }
}

/// `--mix reach`: many small streams, each with other rows, and after each step how many rows no walk can reach. The steps: load, a stream of
/// `n` updates and pairs of a delete and an add, then the rows most like one row at once (a tenth of all, then half of the rest), each before
/// and after the repair, then as many new rows. A search that ends in a group that is cut off shows as a low worst recall of 50 queries.
fn reach(pool: &Vectors, queries: &[Vec<f32>], n: usize) {
    let seeds = num("--seeds", 10);
    let mut worst: BTreeMap<&str, (usize, usize, usize, f64, f64)> = BTreeMap::new();
    let mut steps = 0;
    for seed in 0..seeds {
        let first = seed * 3 * n % 4_000_000;
        let row = |at: usize| pool.row(first + at);
        let mut live: Vec<(i64, usize)> = (0..n).map(|i| (i as i64, i)).collect();
        let sample: Vec<Vec<f32>> = (0..n).step_by((n / 1000).max(1)).map(row).collect();
        let set = GraphSettings::default();
        let t = InplaceIndex::new(DIM, Metric::Cosine, set, SEAL, &sample).repair_later(n);
        t.load(
            live.iter().map(|&(id, at)| (id, row(at))),
            num("--threads", 2),
        );
        let mut s = InplaceScratch::default();
        let mut look = |what: &'static str, live: &[(i64, usize)]| {
            let shape = t.shape();
            assert_eq!(shape.live, live.len());
            let rows: Vec<Vec<f32>> = live.iter().map(|r| row(r.1)).collect();
            let mut least = 1.0f64;
            let mut sum = 0.0;
            for q in &queries[..50] {
                let mut all: Vec<(f32, i64)> = rows
                    .iter()
                    .zip(live)
                    // SAFETY: AVX2 and FMA were looked for
                    .map(|(v, r)| (-unsafe { dot_fast(q, v) }, r.0))
                    .collect();
                all.select_nth_unstable_by(9, |a, b| a.0.total_cmp(&b.0));
                let got = t.search(q, 10, 80, &mut s);
                let hit = |h: &&tiervec::Hit| all[..10].iter().any(|a| a.1 == h.id);
                let found = got.iter().filter(hit).count() as f64 / 10.0;
                (least, sum) = (least.min(found), sum + found / 50.0);
            }
            let w = worst.entry(what).or_insert((0, 0, 0, 1.0, 1.0));
            w.0 += shape.unreachable;
            w.1 += shape.broken;
            w.2 = w.2.max(shape.depth);
            (w.3, w.4) = (w.3.min(sum), w.4.min(least));
            steps += 1;
        };
        look("1 loaded", &live);
        let (mut fresh, mut x) = (n, seed as u64 + 99);
        for _ in 0..n {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
            let pick = (x >> 3) as usize % live.len();
            if x >> 40 & 1 == 0 {
                live[pick].1 = fresh;
                t.add(live[pick].0, &row(fresh));
            } else {
                t.delete(live.swap_remove(pick).0);
                live.push((fresh as i64, fresh));
                t.add(fresh as i64, &row(fresh));
            }
            fresh += 1;
            if fresh % SEAL == 0 {
                t.repair_now(usize::MAX);
                t.seal_now();
            }
        }
        t.repair_now(usize::MAX);
        t.seal_now();
        look("2 stream", &live);
        for (share, before, after, again) in [
            (10, "3 tenth gone", "4 tenth repaired", "5 tenth back"),
            (2, "6 half gone", "7 half repaired", "8 half back"),
        ] {
            let pivot = row(live[x as usize % live.len()].1);
            // SAFETY: as above
            let like = |r: &(i64, usize)| -unsafe { dot_fast(&pivot, &row(r.1)) };
            live.sort_by_cached_key(|r| (like(r) * 1e6) as i64);
            let gone: Vec<i64> = live.drain(..live.len() / share).map(|r| r.0).collect();
            t.apply(&[], &gone);
            look(before, &live);
            t.repair_now(usize::MAX);
            look(after, &live);
            for (i, id) in gone.iter().enumerate() {
                live.push((*id, fresh % (3 * n)));
                t.add(*id, &row(fresh % (3 * n)));
                fresh += 1;
                if i % SEAL == SEAL - 1 {
                    t.seal_now();
                }
            }
            t.seal_now();
            look(again, &live);
        }
        let (c, r) = t.take_counts();
        if seed == 0 {
            println!("REACH-WORK {n} batch {c:?} repair {r:?}");
        }
    }
    for (what, (cut, broken, depth, mean, least)) in worst {
        println!(
            "REACH {n} seeds {seeds} step {what}: cut off {cut} broken {broken} deepest {depth} recall worst seed {mean:.3} worst query {least:.1}"
        );
    }
    println!("REACH-DONE {n} steps {steps}");
}

fn main() {
    let data = arg("--data", "");
    let (n, ops) = (num("--n", 100_000), num("--ops", 60_000));
    let renew = arg("--mix", "write") == "renew";
    let key = format!(
        "{}/truth-{}-{n}-{ops}",
        arg("--truth", &data),
        arg("--mix", "write")
    );
    let pool = Vectors::open(&format!("{data}/base.bin"));
    let file = Vectors::open(&format!("{data}/q.bin"));
    let queries: Vec<Vec<f32>> = (1500..2500).map(|i| file.row(i)).collect();
    if arg("--mix", "write") == "reach" {
        assert!(std::arch::is_x86_feature_detected!("avx2"));
        assert!(std::arch::is_x86_feature_detected!("fma"));
        return reach(&pool, &queries, n);
    }
    let mut live: Vec<(i64, usize)> = Vec::with_capacity(n + ops);
    live.extend((0..n).map(|i| (i as i64, i)));
    let reset = || {
        PEAK.store(LIVE.load(Relaxed), Relaxed);
        std::fs::write("/proc/self/clear_refs", "5").unwrap();
        status("VmHWM")
    };

    let (base, rss) = (LIVE.load(Relaxed), status("RssAnon"));
    let peak = || (PEAK.load(Relaxed) - base) as f64 / MIB;
    let count = Instructions::new();
    let resident = reset();
    let mut arm = count.of(|| Arm::load(&pool, &live));
    println!(
        "LOAD kinstr {:.1} per row, peak {:.1} resident rise {:.1}",
        count.k() / n as f64,
        peak(),
        status("VmHWM") - resident
    );
    arm.line("load", base, rss);
    if has("--load-search") {
        let want = truth(&pool, &queries, &live, &format!("{key}-load.txt"));
        recall(&mut arm, &queries, &want, "load");
    }

    let [adds, deletes, seals, searches] = [(); 4].map(|()| Instructions::new());
    let (mut fresh, mut pending, mut x) = (n, 0, 7u64);
    let (mut deleted, mut asked) = (0usize, 0usize);
    let mut worst = (0.0f64, 0.0f64);
    for op in 0..ops {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        let (kind, pick) = ((x >> 40) % 1000, (x >> 3) as usize % live.len());
        let (gone, update, new, ask) = match renew {
            true => (kind >= 500, kind < 500, kind >= 500, false),
            false => (
                (712..891).contains(&kind),
                (444..712).contains(&kind),
                kind < 444,
                kind >= 891,
            ),
        };
        if gone {
            let (id, _) = live.swap_remove(pick);
            deletes.of(|| arm.delete(id));
            deleted += 1;
        }
        if update || new {
            let v = pool.row(fresh);
            let id = if update { live[pick].0 } else { fresh as i64 };
            if update {
                live[pick].1 = fresh;
            } else {
                live.push((id, fresh));
            }
            adds.of(|| arm.add(id, &v));
            (fresh, pending) = (fresh + 1, pending + 1);
        }
        if ask {
            searches.of(|| arm.search(&queries[op % 100], 120));
            asked += 1;
        }
        if pending == SEAL || op + 1 == ops {
            pending = 0;
            let resident = reset();
            let before = peak();
            seals.of(|| arm.seal());
            worst.0 = worst.0.max(peak() - before);
            worst.1 = worst.1.max(status("VmHWM") - resident);
        }
        if (op + 1) % (ops / 6).max(1) == 0 {
            arm.line(&format!("op{}", op + 1), base, rss);
        }
    }
    let written = (fresh - n).max(1) as f64;
    println!(
        "WRITE kinstr per written row: all {:.1} add {:.1} delete {:.1} seal {:.1}; written {written} deleted {deleted}",
        (adds.k() + deletes.k() + seals.k()) / written,
        adds.k() / written,
        deletes.k() / written,
        seals.k() / written
    );
    println!(
        "STREAM-SEARCH kinstr {:.1} of {asked}",
        searches.k() / asked.max(1) as f64
    );
    println!("PEAK seal rise live {:.1} resident {:.1}", worst.0, worst.1);
    if let Arm::Inplace(t, _) = &arm {
        let (c, r) = t.take_counts();
        println!(
            "WORK batch per written row: walk {:.1} pair {:.1} prunes {:.2} dead links met {:.2} lists {:.2} of {:.1} links",
            c.walk as f64 / written,
            c.pair as f64 / written,
            c.prunes as f64 / written,
            c.dead_links as f64 / written,
            c.lists as f64 / written,
            c.links as f64 / c.lists.max(1) as f64
        );
        let k = r.repairs.max(1) as f64;
        println!(
            "WORK repair of {k}: pair {:.1} prunes {:.2} led to it {:.2} lists {:.2} children moved {:.3} tried {:.3} steps up {:.2}",
            r.pair as f64 / k,
            r.prunes as f64 / k,
            r.found_in as f64 / k,
            r.lists as f64 / k,
            r.moved as f64 / k,
            r.tried as f64 / k,
            r.climbed as f64 / k
        );
    }
    let want = truth(&pool, &queries, &live, &format!("{key}-end.txt"));
    recall(&mut arm, &queries, &want, "end");
    if has("--fresh") {
        drop(arm);
        live.sort_unstable();
        let mut arm = Arm::load(&pool, &live);
        arm.line("fresh", base, rss);
        recall(&mut arm, &queries, &want, "fresh");
    }
}
