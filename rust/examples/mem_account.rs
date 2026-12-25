//! Research only (tiervec#752): where the memory of one tier goes, under a write stream shaped as the comparison's write test.
//! `mem_account --data D [--n N] [--ops K] [--flat] [--pruned R] [--m M] [--efc E] [--alpha A] [--onebit AUTO|false] [--dead F] [--trim]
//! [--sites SEAL]`. Bytes come from a counting allocator; nothing here is a time.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::os::unix::fs::FileExt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use tiervec::{Config, IdVector, Metric, Scratch, TieredIndex};

const DIM: usize = 768;
const MIB: f64 = 1024.0 * 1024.0;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static SITES_ON: AtomicBool = AtomicBool::new(false);

thread_local! { static INSIDE: Cell<bool> = const { Cell::new(false) }; }

#[derive(Default)]
struct Sites {
    held: HashMap<usize, (usize, String)>,
    best: usize,
    at_best: BTreeMap<String, (usize, usize)>,
    now: usize,
}

static SITES: Mutex<Option<Sites>> = Mutex::new(None);

/// the two innermost frames of the library
fn site() -> String {
    let text = std::backtrace::Backtrace::force_capture().to_string();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out = Vec::new();
    for w in lines.windows(2) {
        if let Some(at) = w[1].strip_prefix("at ")
            && at.contains("/rust/src/")
        {
            let file = at.rsplit("/rust/src/").next().unwrap_or(at);
            out.push(file.rsplit_once(':').map_or(file, |x| x.0).to_string());
            if out.len() == 4 {
                break;
            }
        }
    }
    out.join(" < ")
}

fn note(ptr: usize, size: usize, freed: Option<usize>) {
    INSIDE.with(|inside| {
        if inside.replace(true) {
            return;
        }
        let at = (size >= 1024).then(site);
        if let Some(s) = SITES.lock().unwrap().as_mut() {
            if let Some(old) = freed
                && let Some((n, _)) = s.held.remove(&old)
            {
                s.now -= n;
            }
            if let Some(at) = at {
                s.held.insert(ptr, (size, at));
                s.now += size;
                if s.now > s.best + (2 << 20) {
                    s.best = s.now;
                    s.at_best.clear();
                    for (n, at) in s.held.values() {
                        let e = s.at_best.entry(at.clone()).or_default();
                        e.0 += n;
                        e.1 += 1;
                    }
                }
            }
        }
        inside.set(false);
    });
}

struct Counting;

fn grew(size: usize) {
    let now = LIVE.fetch_add(size, Relaxed) + size;
    PEAK.fetch_max(now, Relaxed);
}

// SAFETY: every call goes to the system allocator with the arguments as they came
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        grew(l.size());
        if SITES_ON.load(Relaxed) {
            note(p as usize, l.size(), None);
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(l) };
        grew(l.size());
        if SITES_ON.load(Relaxed) {
            note(p as usize, l.size(), None);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        if SITES_ON.load(Relaxed) {
            note(0, 0, Some(p as usize));
        }
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, size) };
        // both blocks can be held while the bytes move
        grew(size);
        LIVE.fetch_sub(l.size(), Relaxed);
        if SITES_ON.load(Relaxed) {
            note(q as usize, size, Some(p as usize));
        }
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[repr(C)]
struct Mallinfo2 {
    f: [usize; 10],
}

unsafe extern "C" {
    fn mallinfo2() -> Mallinfo2;
    fn malloc_trim(pad: usize) -> i32;
}

fn rss_anon() -> f64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    let l = s.lines().find(|l| l.starts_with("RssAnon")).unwrap();
    l.split_whitespace().nth(1).unwrap().parse::<f64>().unwrap() / 1024.0
}

/// the resident high-water mark of anonymous and file memory since the last reset, MiB
fn hwm() -> f64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    let l = s.lines().find(|l| l.starts_with("VmHWM")).unwrap();
    l.split_whitespace().nth(1).unwrap().parse::<f64>().unwrap() / 1024.0
}

fn reset_hwm() {
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
}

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

/// the rows of a vector file, read one at a time and of length 1, so that a run of 1M rows holds no copy of them
struct Vectors(std::fs::File);

impl Vectors {
    fn open(file: &str) -> Vectors {
        Vectors(std::fs::File::open(file).unwrap())
    }

    fn row(&self, row: usize) -> Vec<f32> {
        let mut bytes = [0u8; DIM * 4];
        self.0
            .read_exact_at(&mut bytes, 8 + (row * DIM * 4) as u64)
            .unwrap();
        let mut v: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let len = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-20);
        v.iter_mut().for_each(|x| *x /= len);
        v
    }
}

fn config() -> Config {
    let mut map: BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    for (k, v) in [
        ("graph.sq8", "true".to_string()),
        ("graph.sq8Only", "true".to_string()),
        ("mergeMode", "GROW".to_string()),
        ("tailLimit", "2000000".to_string()),
        ("tailAgeMs", "0".to_string()),
        ("deadFraction", arg("--dead", "0.1")),
        ("buildThreads", "2".to_string()),
        ("oneBitWalk", arg("--onebit", "AUTO")),
        ("graph.flat", has("--flat").to_string()),
        ("graph.prunedDegree", arg("--pruned", "0")),
        ("graph.M", arg("--m", "16")),
        ("graph.efConstruction", arg("--efc", "140")),
        ("graph.alpha", arg("--alpha", "1.0")),
        ("growLinkChunkRows", arg("--link-rows", "0")),
        ("growCodeChunkRows", arg("--code-rows", "0")),
        ("growDecodedRows", arg("--decoded", "0")),
    ] {
        map.insert(k.to_string(), v);
    }
    Config::from_map(map).unwrap()
}

unsafe extern "C" {
    fn syscall(number: i64, ...) -> i64;
    fn ioctl(fd: i32, request: u64, ...) -> i32;
}

/// the user-space instructions of this thread and of the threads that it starts after this, in the windows between `on` and `off`; a
/// processor of two kinds of core has one counter for each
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

    fn on(&self) {
        self.switch(0x2400);
    }

    fn off(&self) {
        self.switch(0x2401);
    }

    fn read(&self) -> u64 {
        self.0
            .iter()
            .map(|f| {
                let mut n = [0u8; 8];
                std::io::Read::read_exact(&mut &*f, &mut n).unwrap();
                u64::from_ne_bytes(n)
            })
            .sum()
    }
}

struct Meter {
    base: usize,
    rss_base: f64,
}

impl Meter {
    fn live(&self) -> f64 {
        LIVE.load(Relaxed).saturating_sub(self.base) as f64 / MIB
    }

    fn reset_peak(&self) {
        PEAK.store(LIVE.load(Relaxed), Relaxed);
    }

    fn peak(&self) -> f64 {
        PEAK.load(Relaxed).saturating_sub(self.base) as f64 / MIB
    }

    /// live bytes of the index, what the index says it holds, and what malloc holds beside the live bytes
    fn line(&self, what: &str, t: &TieredIndex) {
        // SAFETY: glibc's own calls, on no memory of this program
        let i = unsafe { mallinfo2() };
        let (arena, mapped, used, free) = (i.f[0], i.f[4], i.f[7], i.f[8]);
        let (rows, links, _) = t.link_stats();
        println!(
            "MEM {what} live {:.1} held {:.1} rss {:.1} arena {:.1} mmapped {:.1} used {:.1} free {:.1} rows {rows} len {} links {links}",
            self.live(),
            t.bytes_held() as f64 / MIB,
            rss_anon() - self.rss_base,
            arena as f64 / MIB,
            mapped as f64 / MIB,
            used as f64 / MIB,
            free as f64 / MIB,
            t.len()
        );
    }
}

fn main() {
    let data = arg("--data", "");
    let (n, ops) = (num("--n", 100_000), num("--ops", 60_000));
    // before any thread is started, so that the threads of every build are counted
    let (inserting, searching) = (Instructions::new(), Instructions::new());
    let sites = num("--sites", 0);
    let pool = Vectors::open(&format!("{data}/base.bin"));
    let queries = Vectors::open(&format!("{data}/q.bin"));
    let queries: Vec<Vec<f32>> = (1500..1600).map(|i| queries.row(i)).collect();
    let mut live: Vec<i64> = Vec::with_capacity(n + ops);
    live.extend(0..n as i64);
    let m = Meter {
        base: LIVE.load(Relaxed),
        rss_base: rss_anon(),
    };
    let t = TieredIndex::create(DIM, Metric::Cosine, config()).unwrap();
    m.reset_peak();
    if has("--sites-load") {
        *SITES.lock().unwrap() = Some(Sites::default());
        SITES_ON.store(true, Relaxed);
    }
    reset_hwm();
    let resident = hwm();
    t.rebuild_from((0..n).map(|i| IdVector {
        id: i as i64,
        v: pool.row(i),
    }))
    .unwrap();
    SITES_ON.store(false, Relaxed);
    println!(
        "PEAK load {:.1} resident rise {:.1}",
        m.peak(),
        hwm() - resident
    );
    print_sites("load", 0.0);
    while t.maintain_step().unwrap().is_some() {}
    m.line("load", &t);
    if has("--trim") {
        // SAFETY: as above
        unsafe { malloc_trim(0) };
        m.line("load-trimmed", &t);
    }
    let mut s = Scratch::new();
    let params = t.default_params(10).compact_ef(120);
    let (mut next, mut fresh, mut pending, mut seals, mut x) = (n as i64, n, 0, 0usize, 7u64);
    let mut worst = (0.0f64, 0.0f64, 0usize);
    let mut later = (0.0f64, 0.0f64);
    let mut worst_resident = 0.0f64;
    for op in 0..ops {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        let (kind, pick) = ((x >> 40) % 1000, (x >> 3) as usize % live.len());
        // the mix of the write test: 444 adds, 268 updates, 179 deletes, 109 searches in 1000
        if kind < 444 {
            t.add(next, &pool.row(fresh)).unwrap();
            live.push(next);
            (next, fresh, pending) = (next + 1, fresh + 1, pending + 1);
        } else if kind < 712 {
            t.add(live[pick], &pool.row(fresh)).unwrap();
            (fresh, pending) = (fresh + 1, pending + 1);
        } else if kind < 891 {
            t.delete(live[pick]).unwrap();
            live.swap_remove(pick);
        } else {
            t.search(&queries[op % 100], &params, &mut s).unwrap();
        }
        if pending == 500 || op + 1 == ops {
            pending = 0;
            seals += 1;
            let before = m.live();
            m.reset_peak();
            reset_hwm();
            let resident = hwm();
            if seals == sites {
                *SITES.lock().unwrap() = Some(Sites::default());
                SITES_ON.store(true, Relaxed);
            }
            inserting.on();
            t.seal_now().unwrap();
            inserting.off();
            let sealed = m.peak();
            let risen = hwm() - resident;
            worst_resident = worst_resident.max(risen);
            // the first seal after a load also turns the loaded links into slots: the later ones are reported alone too
            if seals > 1 {
                later = (later.0.max(sealed - before), later.1.max(risen));
            }
            if seals == sites {
                SITES_ON.store(false, Relaxed);
                print_sites("seal", before);
            }
            m.reset_peak();
            let merged = t.merge_if_due().unwrap();
            if merged {
                println!(
                    "MERGE at op {op} before {before:.1} peak {:.1} after {:.1}",
                    m.peak(),
                    m.live()
                );
            }
            while t.maintain_step().unwrap().is_some() {}
            if sealed - before > worst.0 - worst.1 {
                worst = (sealed, before, seals);
            }
        }
        if (op + 1) % (ops / 6).max(1) == 0 {
            m.line(&format!("op{}", op + 1), &t);
        }
    }
    println!(
        "INSTR seal {} per written row of {} seals",
        inserting.read() / (fresh - n).max(1) as u64,
        seals
    );
    let asked = 5000;
    let mut found = 0usize;
    searching.on();
    for i in 0..asked {
        found += t.search(&queries[i % 100], &params, &mut s).unwrap().len();
    }
    searching.off();
    println!(
        "INSTR search {} per search, {found} hits",
        searching.read() / asked as u64
    );
    println!("PEAK seal resident rise {worst_resident:.1}");
    println!(
        "PEAK later seals rise {:.1} resident {:.1}",
        later.0, later.1
    );
    println!(
        "PEAK seal {:.1} from {:.1} at seal {} of {seals}",
        worst.0, worst.1, worst.2
    );
    if has("--trim") {
        // SAFETY: as above
        unsafe { malloc_trim(0) };
        m.line("end-trimmed", &t);
    }
    // deletes until the graph is compacted: what the cleanup holds beside the old graph
    let before = m.live();
    for i in 0.. {
        let pick = i * 7919 % live.len();
        t.delete(live[pick]).unwrap();
        live.swap_remove(pick);
        if i % 500 == 499 {
            m.reset_peak();
            let from = m.live();
            reset_hwm();
            let resident = hwm();
            if sites > 0 {
                *SITES.lock().unwrap() = Some(Sites::default());
                SITES_ON.store(true, Relaxed);
            }
            let merged = t.merge_if_due().unwrap();
            SITES_ON.store(false, Relaxed);
            if merged {
                println!("CLEANUP resident rise {:.1}", hwm() - resident);
                print_sites("cleanup", from);
                println!(
                    "CLEANUP after {} deletes: from {from:.1} peak {:.1} after {:.1} (stream end {before:.1})",
                    i + 1,
                    m.peak(),
                    m.live()
                );
                break;
            }
        }
    }
    m.line("cleaned", &t);
    drop(s);
    drop(t);
    println!(
        "MEM dropped live {:.1} rss {:.1}",
        m.live(),
        rss_anon() - m.rss_base
    );
}

fn print_sites(what: &str, before: f64) {
    let Some(s) = SITES.lock().unwrap().take() else {
        return;
    };
    let mut all: Vec<_> = s.at_best.into_iter().collect();
    all.sort_by_key(|x| std::cmp::Reverse(x.1.0));
    println!(
        "SITES {what}: live before {before:.1}; new and held at the peak {:.1} MiB",
        s.best as f64 / MIB
    );
    for (at, (bytes, count)) in all.into_iter().take(25) {
        println!("SITE {:.2} MiB x{count} {at}", bytes as f64 / MIB);
    }
}
