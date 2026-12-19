//! Counts for the fall of recall under updates (issue #736): a seeded update stream over the SQLite adapter, and at each checkpoint the
//! recall of every search effort, where the answers that a search misses were lost (the walk of the segment that holds them, or the
//! pooling of the candidates of all segments), and the same index built fresh from the live rows. Tests only, ignored by default:
//!
//! ```text
//! DIAG_POOL=<big-ann .bin> DIAG_QUERIES=<.bin> DIAG_WORK=<dir> DIAG_METRIC=l2|cos DIAG_N=100000 DIAG_OPS=150000 DIAG_MIX=write \
//!   cargo test --release --features sqlite-bundled --lib diag_stream -- --ignored --nocapture
//! ```
//!
//! Other variables: `DIAG_NORM=1` (normalise every vector first), `DIAG_EFS=20,40,80,160`, `DIAG_FRESH=1,5,10` (checkpoints that also
//! build a fresh index), `DIAG_CKPTS=10`, `DIAG_SEED=1`, `DIAG_NQ=100` (queries), `DIAG_THREADS=2` (build threads of the fresh builds).
//! The work of a search counts the distances of the segments (walk and rescore), not the exact scan of the tail.

use super::*;
use crate::graph::{self, Found};
use std::fs::File;
use std::os::unix::fs::FileExt;

fn env(k: &str, d: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| d.to_string())
}

struct Pool {
    f: File,
    d: usize,
    norm: bool,
}
impl Pool {
    fn open(p: &str, norm: bool) -> Pool {
        let f = File::open(p).expect("pool");
        let mut h = [0u8; 8];
        f.read_exact_at(&mut h, 0).unwrap();
        Pool {
            f,
            d: u32::from_le_bytes(h[4..8].try_into().unwrap()) as usize,
            norm,
        }
    }
    fn row(&self, i: usize) -> Vec<f32> {
        let mut b = vec![0u8; self.d * 4];
        self.f
            .read_exact_at(&mut b, 8 + (i * self.d * 4) as u64)
            .unwrap();
        let mut v: Vec<f32> = b
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        if self.norm {
            let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-20);
            v.iter_mut().for_each(|x| *x /= n);
        }
        v
    }
}

fn bytes_of(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

enum Op {
    Search,
    Add(i64, usize),
    Update(i64, usize),
    Delete(i64),
}

/// the stream of research/723-reuse (same mix and proportions: 50 percent add, 30 update, 20 delete among the writes), from a seed
struct Stream {
    rng: u64,
    live: Vec<i64>,
    pos: HashMap<i64, usize>,
    map: HashMap<i64, usize>,
    next_id: i64,
    cursor: usize,
    sp: u64,
}
impl Stream {
    fn new(seed: u64, n: usize, mix: &str) -> Stream {
        let mut s = Stream {
            rng: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03,
            live: vec![],
            pos: HashMap::new(),
            map: HashMap::new(),
            next_id: 1,
            cursor: 0,
            sp: if mix == "read" { 800 } else { 111 },
        };
        for _ in 0..n {
            let (id, pi) = (s.next_id, s.cursor);
            s.put(id, pi);
            s.next_id += 1;
            s.cursor += 1;
        }
        s
    }
    fn rnd(&mut self) -> u64 {
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn put(&mut self, id: i64, pi: usize) {
        if self.map.insert(id, pi).is_none() {
            self.pos.insert(id, self.live.len());
            self.live.push(id);
        }
    }
    fn next(&mut self) -> Op {
        if self.rnd() % 1000 < self.sp {
            return Op::Search;
        }
        let r = self.rnd() % 100;
        if r < 50 || self.live.len() < 10 {
            let (id, pi) = (self.next_id, self.cursor);
            self.next_id += 1;
            self.cursor += 1;
            self.put(id, pi);
            return Op::Add(id, pi);
        }
        let j = (self.rnd() % self.live.len() as u64) as usize;
        let id = self.live[j];
        if r < 80 {
            let pi = self.cursor;
            self.cursor += 1;
            self.map.insert(id, pi);
            Op::Update(id, pi)
        } else {
            self.map.remove(&id);
            let p = self.pos.remove(&id).unwrap();
            let last = self.live.pop().unwrap();
            if last != id {
                self.live[p] = last;
                self.pos.insert(last, p);
            }
            Op::Delete(id)
        }
    }
}

fn dotp(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// the exact top 10 by the metric of the index, over the live rows: `(id, vector as stored in the host)`
fn exact(metric: Metric, rows: &[(i64, Vec<f32>)], queries: &[Vec<f32>]) -> Vec<Vec<i64>> {
    let prepared: Vec<(i64, Vec<f32>, f32)> = rows
        .iter()
        .map(|(id, v)| {
            let n = dotp(v, v);
            if metric == Metric::Cosine {
                let inv = 1.0 / n.sqrt().max(1e-20);
                (*id, v.iter().map(|x| x * inv).collect(), 1.0)
            } else {
                (*id, v.clone(), n)
            }
        })
        .collect();
    queries
        .iter()
        .map(|q| {
            let q: Vec<f32> = if metric == Metric::Cosine {
                let inv = 1.0 / dotp(q, q).sqrt().max(1e-20);
                q.iter().map(|x| x * inv).collect()
            } else {
                q.clone()
            };
            let mut top: Vec<(f32, i64)> = Vec::with_capacity(11);
            for (id, v, n) in &prepared {
                let s = if metric == Metric::Cosine {
                    dotp(&q, v)
                } else {
                    2.0 * dotp(&q, v) - n
                };
                if top.len() < 10 || s > top[9].0 {
                    top.push((s, *id));
                    top.sort_by(|a, b| b.0.total_cmp(&a.0));
                    top.truncate(10);
                }
            }
            top.into_iter().map(|t| t.1).collect()
        })
        .collect()
}

/// what the layer-0 graph of a segment looks like: the entry, the levels, the degrees, and how much of it a walk from the entry reaches
fn graph_stats(s: &Segment) -> String {
    let n = s.info().n;
    let mut indeg = vec![0u32; n];
    let mut deg_sum = 0usize;
    for r in 0..n {
        let (a, b) = (s.off0[r] as usize, s.off0[r + 1] as usize);
        deg_sum += b - a;
        for &x in &s.edges0[a..b] {
            indeg[x as usize] += 1;
        }
    }
    let mut seen = vec![false; n];
    let mut stack = vec![s.info().entry_row as u32];
    seen[s.info().entry_row] = true;
    let mut reached = 1usize;
    while let Some(c) = stack.pop() {
        let (a, b) = (s.off0[c as usize] as usize, s.off0[c as usize + 1] as usize);
        for &x in &s.edges0[a..b] {
            if !seen[x as usize] {
                seen[x as usize] = true;
                reached += 1;
                stack.push(x);
            }
        }
    }
    let mut per_level = vec![0usize; s.info().max_level + 1];
    for &l in &s.level {
        per_level[(l as usize).min(s.info().max_level)] += 1;
    }
    let mut sorted = indeg.clone();
    sorted.sort_unstable();
    format!(
        "entry row {} level {} rows per level {:?} mean degree {:.2} in-degree 0: {} below 3: {} p50 {} p99 {} max {}; reached from entry {} of {}",
        s.info().entry_row,
        s.info().max_level,
        per_level,
        deg_sum as f64 / n as f64,
        sorted.iter().filter(|&&d| d == 0).count(),
        sorted.iter().filter(|&&d| d < 3).count(),
        sorted[n / 2],
        sorted[n * 99 / 100],
        sorted[n - 1],
        reached,
        n
    )
}

struct Cfg {
    name: String,
    ef: usize,
    efc: usize,
}

fn make_index(conn: &Connection, dim: usize, metric: Metric, threads: u32) -> SqliteIndex {
    let mut cfg = Config::defaults();
    cfg.graph.sq8 = true;
    cfg.build_threads = threads;
    let ix = SqliteIndex::create_over(conn, "ix", "base", "v", dim, metric, cfg).unwrap();
    while ix.tail_rows(conn).unwrap() > 0 {
        if !ix.seal(conn).unwrap() {
            break;
        }
    }
    ix.maintain(conn).unwrap();
    ix
}

fn open_conn(p: &std::path::Path) -> Connection {
    let _ = std::fs::remove_file(p);
    let c = Connection::open(p).unwrap();
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=OFF; PRAGMA cache_size=-1500000;")
        .unwrap();
    c.execute_batch("CREATE TABLE base (id INTEGER PRIMARY KEY, v BLOB NOT NULL)")
        .unwrap();
    c
}

/// recall of every effort on `ix`, with the work of the search (fp32 rows rescored and, from the scratch counter, rows scored on codes)
fn recalls(
    ix: &SqliteIndex,
    conn: &Connection,
    queries: &[Vec<f32>],
    truth: &[Vec<i64>],
    cfgs: &[Cfg],
) -> Vec<(f64, f64)> {
    let mut sc = Scratch::new();
    cfgs.iter()
        .map(|c| {
            let (mut hit, mut work) = (0usize, 0u64);
            for (q, t) in queries.iter().zip(truth) {
                let before = sc.distance_work();
                let h = ix
                    .search(
                        conn,
                        q,
                        &SearchParams::new(10, c.ef).compact_ef(c.efc),
                        &mut sc,
                    )
                    .unwrap();
                work += sc.distance_work() - before;
                hit += h.iter().filter(|x| t.contains(&x.id)).count();
            }
            (
                hit as f64 / (10 * queries.len()) as f64,
                work as f64 / queries.len() as f64,
            )
        })
        .collect()
}

#[test]
#[ignore]
fn diag_stream() {
    let metric = if env("DIAG_METRIC", "l2") == "l2" {
        Metric::L2
    } else {
        Metric::Cosine
    };
    let pool = Pool::open(&env("DIAG_POOL", ""), env("DIAG_NORM", "0") == "1");
    let qpool = Pool::open(&env("DIAG_QUERIES", ""), env("DIAG_NORM", "0") == "1");
    let n: usize = env("DIAG_N", "100000").parse().unwrap();
    let ops: usize = env("DIAG_OPS", "150000").parse().unwrap();
    let nck: usize = env("DIAG_CKPTS", "10").parse().unwrap();
    let nq: usize = env("DIAG_NQ", "100").parse().unwrap();
    let work = std::path::PathBuf::from(env("DIAG_WORK", "."));
    let efs: Vec<usize> = env("DIAG_EFS", "20,40,80,160")
        .split(',')
        .map(|x| x.parse().unwrap())
        .collect();
    let fresh_at: Vec<usize> = env("DIAG_FRESH", "")
        .split(',')
        .filter_map(|x| x.parse().ok())
        .collect();
    let mut cfgs: Vec<Cfg> = efs
        .iter()
        .map(|&e| Cfg {
            name: format!("ef{e}"),
            ef: e,
            efc: e,
        })
        .collect();
    let d = Config::defaults();
    cfgs.push(Cfg {
        name: format!("lib{}c{}", d.graph.ef_search, d.compact_ef_search),
        ef: d.graph.ef_search as usize,
        efc: d.compact_ef_search as usize,
    });
    // the beam that the library carried before issue #736, beside the one it carries now
    cfgs.push(Cfg {
        name: "old200c70".to_string(),
        ef: 200,
        efc: 70,
    });
    let queries: Vec<Vec<f32>> = (0..nq).map(|i| qpool.row(i)).collect();
    let dim = pool.d;
    let mut st = Stream::new(
        env("DIAG_SEED", "1").parse().unwrap(),
        n,
        &env("DIAG_MIX", "write"),
    );
    let conn = open_conn(&work.join("diag.db"));
    {
        let tx = conn.unchecked_transaction().unwrap();
        let mut ids: Vec<_> = st.map.iter().map(|(a, b)| (*a, *b)).collect();
        ids.sort();
        for (id, pi) in ids {
            tx.execute(
                "INSERT INTO base(id, v) VALUES (?1, ?2)",
                params![id, bytes_of(&pool.row(pi))],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    let t0 = std::time::Instant::now();
    let ix = make_index(&conn, dim, metric, 2);
    eprintln!("DIAG load built in {:.0}s", t0.elapsed().as_secs_f64());
    let step = (ops / nck).max(1);
    let mut writes = 0usize;
    for i in 0..=ops {
        if i > 0 {
            let op = st.next();
            let wrote = match op {
                Op::Search => false,
                Op::Add(id, pi) => {
                    conn.execute(
                        "INSERT INTO base(id, v) VALUES (?1, ?2)",
                        params![id, bytes_of(&pool.row(pi))],
                    )
                    .unwrap();
                    true
                }
                Op::Update(id, pi) => {
                    conn.execute(
                        "UPDATE base SET v = ?2 WHERE id = ?1",
                        params![id, bytes_of(&pool.row(pi))],
                    )
                    .unwrap();
                    true
                }
                Op::Delete(id) => {
                    conn.execute("DELETE FROM base WHERE id = ?1", params![id])
                        .unwrap();
                    true
                }
            };
            if wrote {
                writes += 1;
                ix.maintain(&conn).unwrap();
            }
        }
        if i % step != 0 {
            continue;
        }
        let ck = i / step;
        let live: Vec<(i64, Vec<f32>)> = {
            let mut st2 = conn.prepare("SELECT id, v FROM base ORDER BY id").unwrap();
            st2.query_map([], |r| {
                let b: Vec<u8> = r.get(1)?;
                Ok((
                    r.get::<_, i64>(0)?,
                    b.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                        .collect::<Vec<f32>>(),
                ))
            })
            .unwrap()
            .map(|x| x.unwrap())
            .collect()
        };
        let truth = exact(metric, &live, &queries);
        // structure
        let segs = ix.segments(&conn, &mut || false).unwrap().unwrap();
        let mut owner: HashMap<i64, usize> = HashMap::new();
        let mut shape = String::new();
        let mut hidden_sets = Vec::new();
        for (si, (id, s)) in segs.iter().enumerate() {
            let (bits, dead) = ix.hidden_bits(&conn, *id, s).unwrap();
            for (row, &rid) in s.ids.iter().enumerate() {
                if bits[row >> 6] >> (row & 63) & 1 == 0 {
                    owner.insert(rid, si);
                }
            }
            shape.push_str(&format!(" seg{id}(n={} hidden={dead})", s.info().n));
            hidden_sets.push(bits);
        }
        for (id, sg) in &segs {
            shape.push_str(&format!("\nDIAG   graph of seg{id}: {}", graph_stats(sg)));
        }
        let tail = live
            .iter()
            .filter(|(id, _)| !owner.contains_key(id))
            .count();
        let rec = recalls(&ix, &conn, &queries, &truth, &cfgs);
        let mut line = format!(
            "DIAG ckpt={ck} writes={writes} live={} tail={tail} segments={}{shape}\nDIAG   recall/work:",
            live.len(),
            segs.len()
        );
        for (c, (r, w)) in cfgs.iter().zip(&rec) {
            line.push_str(&format!(" {}={:.3}/{:.0}", c.name, r, w));
        }
        // where the answers are lost, for each effort: in the walk of the segment that holds the answer, or in the pooling of the candidates
        let host = ix.host.as_ref().unwrap();
        let rows_src = HostRows {
            conn: &conn,
            sql: format!(
                "SELECT {} FROM {} WHERE {} = ?1",
                host.col, host.table, host.id
            ),
            prec: host.prec,
            error: RefCell::new(None),
        };
        let mut sc = Scratch::new();
        for c in &cfgs {
            let (mut in_tail, mut walk_hit, mut walk_miss, mut pooled_out, mut found) =
                (0, 0, 0, 0, 0);
            let mut per_seg: Vec<(usize, usize)> = vec![(0, 0); segs.len()];
            for (q, t) in queries.iter().zip(&truth) {
                let params = SearchParams::new(10, c.ef)
                    .compact_ef(c.efc)
                    .vectors(&rows_src);
                let got: HashSet<i64> = ix
                    .search(
                        &conn,
                        q,
                        &SearchParams::new(10, c.ef).compact_ef(c.efc),
                        &mut sc,
                    )
                    .unwrap()
                    .iter()
                    .map(|h| h.id)
                    .collect();
                let mut cand: Vec<HashSet<i64>> = Vec::new();
                for (si, (_, s)) in segs.iter().enumerate() {
                    let hidden = Some(graph::Hidden::Bits(&hidden_sets[si]));
                    let mut ids = HashSet::new();
                    match graph::search_found(s, q, &params, c.efc.max(10), hidden, &mut sc, true) {
                        Found::Codes { rows, .. } => rows.iter().for_each(|&r| {
                            ids.insert(s.ids[r as usize]);
                        }),
                        Found::Hits(h) => h.iter().for_each(|x| {
                            ids.insert(x.id);
                        }),
                    }
                    cand.push(ids);
                }
                for id in t {
                    if got.contains(id) {
                        found += 1;
                    }
                    match owner.get(id) {
                        None => {
                            in_tail += 1;
                        }
                        Some(&si) => {
                            per_seg[si].0 += 1;
                            if cand[si].contains(id) {
                                per_seg[si].1 += 1;
                                walk_hit += 1;
                                if !got.contains(id) {
                                    pooled_out += 1;
                                }
                            } else {
                                walk_miss += 1;
                            }
                        }
                    }
                }
            }
            let total = (10 * queries.len()) as f64;
            line.push_str(&format!(
                "\nDIAG   {}: found {:.3}; answers in tail {}, in segments {}: walk had {} ({:.3} of them), walk missed {}, pooling dropped {}; per segment (answers, walk had):{}",
                c.name,
                found as f64 / total,
                in_tail,
                walk_hit + walk_miss,
                walk_hit,
                walk_hit as f64 / (walk_hit + walk_miss).max(1) as f64,
                walk_miss,
                pooled_out,
                per_seg.iter().map(|(a, b)| format!(" {a}/{b}")).collect::<String>()
            ));
        }
        // the same live rows, built fresh
        if fresh_at.contains(&ck) {
            for threads in env("DIAG_THREADS", "2")
                .split(',')
                .map(|x| x.parse::<u32>().unwrap())
            {
                let c2 = open_conn(&work.join("fresh.db"));
                {
                    let tx = c2.unchecked_transaction().unwrap();
                    for (id, v) in &live {
                        tx.execute(
                            "INSERT INTO base(id, v) VALUES (?1, ?2)",
                            params![id, bytes_of(v)],
                        )
                        .unwrap();
                    }
                    tx.commit().unwrap();
                }
                let fx = make_index(&c2, dim, metric, threads);
                let fsegs = fx.segments(&c2, &mut || false).unwrap().unwrap();
                let fr = recalls(&fx, &c2, &queries, &truth, &cfgs);
                for (_, sg) in &fsegs {
                    line.push_str(&format!(
                        "\nDIAG   graph of the fresh build: {}",
                        graph_stats(sg)
                    ));
                }
                line.push_str(&format!("\nDIAG   fresh build, {threads} threads, of the same live rows ({} segments {:?}) recall/work:", fsegs.len(), fsegs.iter().map(|s| s.1.info().n).collect::<Vec<_>>()));
                for (c, (r, w)) in cfgs.iter().zip(&fr) {
                    line.push_str(&format!(" {}={:.3}/{:.0}", c.name, r, w));
                }
            }
        }
        eprintln!("{line}");
    }
}
