//! Filtered search inside SQLite, without writes: `filtertruth` (the filter columns and the exact filtered answers), `filterdb` (one
//! database per engine, used by every case) and `filterrun` (every case, one search thread).
//!
//! The host table is `items(id, r, c, v)` with an index on `r` and on `c` (for `dkm`, whose layer reads `base(id, v)`, the vectors are
//! in `base` and `items` has no `v`). A case allows a share of the rows: `random` is `r < share`
//! (rows spread at random), `near` is `c < share` (the rows most like one of a few center rows, so they lie close together). An engine
//! gets the ids that the condition selects as a set, and the time to read that set from SQLite is part of its search time.
use crate::arms::{self, bytes_of, tx};
use crate::data::{Bin, K, read_queries};
use crate::vec1::{open_vec1, train};
use crate::{Args, Res};
use bakeoff_stream::proc::{cpu_s, status};
use bakeoff_stream::score::{choose_effort, pct};
use diskann3_memory_proto::{Apply, Index};
use rusqlite::{Connection, params};
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;
use tiervec::{IdFilter, Scratch, SearchParams, SqliteIndex};

/// shares of the rows that a filter allows, in thousandths
const SHARES: [u32; 4] = [500, 200, 100, 10];
/// queries that pick the effort without a filter, and queries of a case
const TUNE: usize = 100;
const QUERIES: usize = 200;
const CENTERS: usize = 5;
const TARGET: f64 = 0.97;
/// the candidates of `vec1-ivf` that are ranked again by their exact vectors
const RERANK: usize = 200;
/// efforts tried, above the unfiltered one, when a filtered case is under the target
const HIGHER: [usize; 6] = [64, 96, 140, 240, 480, 1000];

/// The value of the column `r` of a row: uniform in 0..1000, fixed by the id.
fn random_column(id: u32) -> u32 {
    let mut x = u64::from(id).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x ^ (x >> 31)) % 1000) as u32
}

fn normalized(mut v: Vec<f32>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-30);
    v.iter_mut().for_each(|x| *x /= n);
    v
}
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 16];
    let (a16, b16) = (a.as_chunks::<16>(), b.as_chunks::<16>());
    for (x, y) in a16.0.iter().zip(b16.0) {
        for i in 0..16 {
            s[i] += x[i] * y[i];
        }
    }
    s.iter().sum::<f32>() + a16.1.iter().zip(b16.1).map(|(x, y)| x * y).sum::<f32>()
}
/// `f(i)` for `0..n` on every CPU that the process has.
fn parallel<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(1, |p| p.get());
    let step = n.div_ceil(threads).max(1);
    let f = &f;
    std::thread::scope(|s| {
        let parts: Vec<_> = (0..n)
            .step_by(step)
            .map(|from| s.spawn(move || (from..(from + step).min(n)).map(f).collect::<Vec<T>>()))
            .collect();
        parts
            .into_iter()
            .flat_map(|p| p.join().expect("a thread of the truth"))
            .collect()
    })
}

/// One group of queries of one case: the condition, the queries (rows of the query file) and their exact answers.
struct Group {
    case: String,
    group: String,
    /// `r` or `c` and the bound; `None` allows every row
    filter: Option<(char, u32)>,
    queries: Vec<usize>,
    truth: Vec<Vec<u32>>,
}
impl Group {
    fn condition(&self) -> Option<String> {
        self.filter.map(|(col, below)| format!("{col} < {below}"))
    }
}

/// `filtertruth --pool P --queries Q --n N --dir D`: `c.bin` (the column `c`, u16 per row) and `groups.tsv`.
pub fn truth_cmd(a: &Args) -> Res<()> {
    let bin = Bin::open(&a.req("pool"))?;
    let n: usize = a.num("n", None);
    let dir = PathBuf::from(a.req("dir"));
    let qs: Vec<Vec<f32>> = read_queries(&a.req("queries"), 5000)?
        .into_iter()
        .map(normalized)
        .collect();
    let centers: Vec<Vec<f32>> = (0..CENTERS)
        .map(|k| normalized(bin.row(n * k / CENTERS + 7)))
        .collect();
    let closeness = |v: &[f32]| centers.iter().map(|c| dot(c, v)).fold(f32::MIN, f32::max);
    let rows: Vec<Vec<f32>> = parallel(n, |i| normalized(bin.row(i)));
    let close = parallel(n, |i| closeness(&rows[i]));
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&x, &y| close[y].total_cmp(&close[x]).then(x.cmp(&y)));
    let mut column = vec![0u16; n];
    for (rank, &i) in order.iter().enumerate() {
        column[i] = (rank * 1000 / n) as u16;
    }
    // the queries that point at the centers, and those that point elsewhere
    let mut rest: Vec<usize> = (TUNE + QUERIES..qs.len()).collect();
    rest.sort_by(|&x, &y| {
        closeness(&qs[y])
            .total_cmp(&closeness(&qs[x]))
            .then(x.cmp(&y))
    });
    let near = rest[..QUERIES / 2].to_vec();
    let far = rest[rest.len() - QUERIES / 2..].to_vec();
    let group = |case: &str, group: &str, filter, queries: Vec<usize>| Group {
        case: case.into(),
        group: group.into(),
        filter,
        queries,
        truth: Vec::new(),
    };
    let same: Vec<usize> = (TUNE..TUNE + QUERIES).collect();
    let mut groups = vec![
        group("tune", "tune", None, (0..TUNE).collect()),
        group("none", "all", None, same.clone()),
    ];
    for s in SHARES {
        let pct = s / 10;
        groups.push(group(
            &format!("random-{pct}"),
            "all",
            Some(('r', s)),
            same.clone(),
        ));
        groups.push(group(
            &format!("near-{pct}"),
            "near",
            Some(('c', s)),
            near.clone(),
        ));
        groups.push(group(
            &format!("near-{pct}"),
            "far",
            Some(('c', s)),
            far.clone(),
        ));
    }
    let mut out = String::new();
    for g in &groups {
        let allowed: Vec<usize> = (0..n)
            .filter(|&i| match g.filter {
                None => true,
                Some(('r', below)) => random_column(i as u32 + 1) < below,
                Some((_, below)) => u32::from(column[i]) < below,
            })
            .collect();
        let answers = parallel(g.queries.len(), |j| {
            let q = &qs[g.queries[j]];
            let mut top: Vec<(f32, u32)> = Vec::with_capacity(K + 1);
            for &i in &allowed {
                let s = dot(q, &rows[i]);
                if top.len() < K || s > top[K - 1].0 {
                    let at = top.partition_point(|t| t.0 >= s);
                    top.insert(at, (s, i as u32 + 1));
                    top.truncate(K);
                }
            }
            top.into_iter().map(|t| t.1).collect::<Vec<_>>()
        });
        for (q, ids) in g.queries.iter().zip(answers) {
            let ids: Vec<String> = ids.iter().map(u32::to_string).collect();
            let (col, below) = g.filter.unwrap_or(('-', 0));
            writeln!(
                out,
                "{}\t{}\t{col}\t{below}\t{q}\t{}",
                g.case,
                g.group,
                ids.join(",")
            )?;
        }
        eprintln!("{} {}: {} rows allowed", g.case, g.group, allowed.len());
    }
    let bytes: Vec<u8> = column.iter().flat_map(|c| c.to_le_bytes()).collect();
    std::fs::write(dir.join("c.bin"), bytes)?;
    std::fs::write(dir.join("groups.tsv"), out)?;
    Ok(())
}

fn read_groups(dir: &Path) -> Res<Vec<Group>> {
    let mut groups: Vec<Group> = Vec::new();
    for line in std::fs::read_to_string(dir.join("groups.tsv"))?.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let [case, group, col, below, q, ids] = f[..] else {
            return Err("groups.tsv: not six fields".into());
        };
        if groups
            .last()
            .is_none_or(|g| g.case != case || g.group != group)
        {
            let filter = match col {
                "-" => None,
                c => Some((c.chars().next().ok_or("no column")?, below.parse()?)),
            };
            groups.push(Group {
                case: case.into(),
                group: group.into(),
                filter,
                queries: Vec::new(),
                truth: Vec::new(),
            });
        }
        let g = groups.last_mut().ok_or("no group")?;
        g.queries.push(q.parse()?);
        g.truth.push(
            ids.split(',')
                .filter(|x| !x.is_empty())
                .map(str::parse)
                .collect::<Result<_, _>>()?,
        );
    }
    Ok(groups)
}

fn config() -> tiervec::Config {
    crate::tv::config("tv-segments-recheck")
}

fn known(engine: &str) -> Res<()> {
    match engine {
        "exact" | "tiervec" | "vec1-flat" | "vec1-ivf" | "dkm" => Ok(()),
        _ => Err("--engine is exact, tiervec, vec1-flat, vec1-ivf or dkm".into()),
    }
}

/// The layer of the arm `dkm`, with its settings; nothing is written during the cases, so no background thread.
fn open_layer(db: &Path, dim: usize) -> Res<Index> {
    let mut o = arms::options(dim);
    o.apply = Apply::Manual;
    o.threads = 3;
    Ok(Index::open(db, o).map_err(|e| e.to_string())?)
}

/// `filterdb --engine E --pool P --n N --dir D --db F`
pub fn db_cmd(a: &Args) -> Res<()> {
    let engine = a.req("engine");
    known(&engine)?;
    let bin = Bin::open(&a.req("pool"))?;
    let n: usize = a.num("n", None);
    let dir = PathBuf::from(a.req("dir"));
    let db = PathBuf::from(a.req("db"));
    for e in ["", "-wal", "-shm", ".dkindex", ".dkindex.lock"] {
        let _ = std::fs::remove_file(format!("{}{e}", db.display()));
    }
    let column = std::fs::read(dir.join("c.bin"))?;
    if column.len() != n * 2 {
        return Err("c.bin is not for this --n".into());
    }
    let c = open_vec1(&db)?;
    let started = Instant::now();
    let is_vec1 = engine.starts_with("vec1");
    let dkm = engine == "dkm";
    c.execute_batch(if dkm {
        "CREATE TABLE items(id INTEGER PRIMARY KEY, r INTEGER NOT NULL, c INTEGER NOT NULL);
         CREATE TABLE base(id INTEGER PRIMARY KEY, v BLOB NOT NULL)"
    } else {
        "CREATE TABLE items(id INTEGER PRIMARY KEY, r INTEGER NOT NULL, c INTEGER NOT NULL, v BLOB NOT NULL)"
    })?;
    if is_vec1 {
        // the filter columns are also metadata columns of vec1, so that its own filtered scan can be measured
        c.execute_batch("CREATE VIRTUAL TABLE v USING vec1(vector, r, c)")?;
    }
    tx(&c, || {
        let mut st = c.prepare(if dkm {
            "INSERT INTO items(id, r, c) VALUES (?1, ?2, ?3)"
        } else {
            "INSERT INTO items(id, r, c, v) VALUES (?1, ?2, ?3, ?4)"
        })?;
        for i in 0..n {
            let id = i as u32 + 1;
            let near = u16::from_le_bytes([column[2 * i], column[2 * i + 1]]);
            if dkm {
                st.execute(params![id, random_column(id), near])?;
                c.prepare_cached("INSERT INTO base(id, v) VALUES (?1, ?2)")?
                    .execute(params![id, bin.bytes(i)])?;
            } else {
                st.execute(params![id, random_column(id), near, bin.bytes(i)])?;
            }
        }
        if is_vec1 {
            c.execute_batch("INSERT INTO v(rowid, vector, r, c) SELECT id, v, r, c FROM items")?;
        }
        Ok(())
    })?;
    c.execute_batch("CREATE INDEX items_r ON items(r); CREATE INDEX items_c ON items(c)")?;
    match engine.as_str() {
        "vec1-ivf" => {
            train(&c)?;
        }
        "vec1-flat" => {
            c.execute(
                "INSERT INTO v(cmd, arg) VALUES ('rebuild', ?1)",
                ["{index:\"flat\", distance:\"cos\"}"],
            )?;
        }
        "tiervec" => {
            let ix = SqliteIndex::create_over(
                &c,
                "ix",
                "items",
                "v",
                bin.d,
                tiervec::Metric::Cosine,
                config(),
            )?;
            while ix.tail_rows(&c)? > 0 {
                if !ix.seal(&c)? {
                    break;
                }
            }
            ix.maintain(&c)?;
        }
        "dkm" => {
            // the graph is built at the first open and saved, so that a run loads it
            let ix = open_layer(&db, bin.d)?;
            ix.snapshot().map_err(|e| e.to_string())?;
        }
        _ => {}
    }
    let build_s = started.elapsed().as_secs_f64();
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    let saved = std::fs::metadata(format!("{}.dkindex", db.display())).map_or(0, |m| m.len());
    println!(
        "{{\"engine\":\"{engine}\",\"n\":{n},\"build_s\":{build_s:.1},\"db_bytes\":{},\"vmhwm_kib\":{}}}",
        std::fs::metadata(&db)?.len() + saved,
        status("VmHWM:")
    );
    Ok(())
}

/// The allowed ids as bits.
struct Set {
    bits: Vec<u64>,
    count: u64,
}
impl Set {
    fn read(c: &Connection, condition: &str, n: usize) -> Res<Set> {
        let mut set = Set {
            bits: vec![0; n / 64 + 1],
            count: 0,
        };
        let mut st = c.prepare_cached(&format!("SELECT id FROM items WHERE {condition}"))?;
        let mut rows = st.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            set.bits[id as usize / 64] |= 1 << (id % 64);
            set.count += 1;
        }
        Ok(set)
    }
}
impl IdFilter for Set {
    fn allows(&self, id: i64) -> bool {
        self.bits
            .get(id as usize / 64)
            .is_some_and(|w| w >> (id % 64) & 1 == 1)
    }
    fn allowed_count(&self) -> Option<u64> {
        Some(self.count)
    }
}

struct Engine {
    c: Connection,
    name: String,
    n: usize,
    ix: Option<SqliteIndex>,
    layer: Option<Index>,
    scratch: Scratch,
}
impl Engine {
    /// The ways in which the engine answers a filtered search.
    fn methods(&self) -> &'static [&'static str] {
        match self.name.as_str() {
            "exact" => &["sql"],
            "tiervec" | "dkm" => &["filter"],
            // vec1's own filter in the scan, and what HumemDB does for a large selection: all rows in order, the first that pass
            _ => &["metadata", "all-rows"],
        }
    }
    fn has_effort(&self) -> bool {
        matches!(self.name.as_str(), "tiervec" | "dkm" | "vec1-ivf")
    }
    /// One search: the ids, and the microseconds that reading the row set took.
    fn search(
        &mut self,
        method: &str,
        q: &[f32],
        condition: Option<&str>,
        effort: usize,
    ) -> Res<(Vec<u32>, u64)> {
        let blob = bytes_of(q);
        let ivf = self.name == "vec1-ivf";
        let started = Instant::now();
        // the layer of `dkm` takes the ids ascending: the sort is part of building the set
        let list = match condition {
            Some(cond) if self.layer.is_some() => {
                let mut st = self
                    .c
                    .prepare_cached(&format!("SELECT id FROM items WHERE {cond}"))?;
                let rows = st.query_map([], |r| r.get::<_, i64>(0))?;
                let mut list = rows.collect::<Result<Vec<_>, _>>()?;
                list.sort_unstable();
                Some(list)
            }
            _ => None,
        };
        let set = match condition {
            Some(cond) if self.layer.is_none() && (method == "filter" || method == "all-rows") => {
                Some(Set::read(&self.c, cond, self.n)?)
            }
            _ => None,
        };
        let set_us = if set.is_some() || list.is_some() {
            started.elapsed().as_micros() as u64
        } else {
            0
        };
        let ids = |sql: &str, p: &[&dyn rusqlite::ToSql]| -> Res<Vec<u32>> {
            let mut st = self.c.prepare_cached(sql)?;
            let rows = st.query_map(p, |r| r.get(0))?;
            Ok(rows.collect::<Result<_, _>>()?)
        };
        let found = if let Some(layer) = &self.layer {
            layer.set_effort(effort, arms::options(1).rerank.min(effort));
            let hits = match &list {
                Some(allowed) => layer.search_filtered(&self.c, q, K, allowed),
                None => layer.search(&self.c, q, K),
            };
            hits.map_err(|e| e.to_string())?
                .into_iter()
                .map(|h| h.0 as u32)
                .collect()
        } else if let Some(ix) = &self.ix {
            let mut p = SearchParams::new(K, effort).compact_ef(effort);
            if let Some(set) = &set {
                p = p.filter(set);
            }
            ix.search(&self.c, q, &p, &mut self.scratch)?
                .iter()
                .map(|h| h.id as u32)
                .collect()
        } else if self.name == "exact" {
            let wher = condition.map_or(String::new(), |c| format!("WHERE {c} "));
            ids(
                &format!("SELECT id FROM items {wher}ORDER BY vec1_cos_distance(?1, v) LIMIT {K}"),
                &[&blob],
            )?
        } else if let Some(set) = &set {
            // every row that vec1 has, in its order: the first that pass, and for codes their exact order
            let arg = format!("{{K:{}, nprobe:{}}}", self.n, effort.max(1));
            let mut st = self.c.prepare_cached("SELECT rowid FROM v(?1, ?2)")?;
            let mut rows = st.query(params![blob, arg])?;
            let want = if ivf { RERANK } else { K };
            let mut got: Vec<u32> = Vec::with_capacity(want);
            while got.len() < want {
                let Some(row) = rows.next()? else { break };
                let id: u32 = row.get(0)?;
                if set.allows(i64::from(id)) {
                    got.push(id);
                }
            }
            if ivf {
                let mut st = self
                    .c
                    .prepare_cached("SELECT vec1_cos_distance(?1, v) FROM items WHERE id = ?2")?;
                let mut ranked = Vec::with_capacity(got.len());
                for id in got {
                    let d: f64 = st.query_row(params![blob, id], |r| r.get(0))?;
                    ranked.push((d, id));
                }
                ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
                ranked.into_iter().take(K).map(|x| x.1).collect()
            } else {
                got
            }
        } else {
            let wher = condition.map_or(String::new(), |c| format!("WHERE {c} "));
            let (sql, arg) = if ivf {
                (
                    format!(
                        "SELECT rowid FROM v(?1, ?2) {wher}ORDER BY vec1_cos_distance(?1, vector) LIMIT {K}"
                    ),
                    format!("{{K:{RERANK}, nprobe:{effort}}}"),
                )
            } else {
                (
                    format!("SELECT rowid FROM v(?1, ?2) {wher}"),
                    format!("{{K:{K}}}"),
                )
            };
            ids(&sql, &[&blob, &arg])?
        };
        Ok((found, set_us))
    }
}

/// Recall@10 and the number of queries with fewer rows than the exact answer has.
fn score(got: &[Vec<u32>], truth: &[Vec<u32>]) -> (f64, usize) {
    let (mut hit, mut of, mut short) = (0, 0, 0);
    for (g, t) in got.iter().zip(truth) {
        hit += g.iter().filter(|id| t.contains(id)).count();
        of += t.len();
        short += usize::from(g.len() < t.len());
    }
    (hit as f64 / of.max(1) as f64, short)
}

/// `filterrun --engine E --db F --dir D --queries Q --n N --out R`: one JSON line per case, group, method and effort.
pub fn run_cmd(a: &Args) -> Res<()> {
    let name = a.req("engine");
    known(&name)?;
    let dir = PathBuf::from(a.req("dir"));
    let db = PathBuf::from(a.req("db"));
    let n: usize = a.num("n", None);
    let groups = read_groups(&dir)?;
    let qs = read_queries(&a.req("queries"), 5000)?;
    let c = open_vec1(&db)?;
    let ix = if name == "tiervec" {
        Some(SqliteIndex::open(&c, "ix", config())?)
    } else {
        None
    };
    let layer = if name == "dkm" {
        Some(open_layer(&db, qs[0].len())?)
    } else {
        None
    };
    let mut e = Engine {
        c,
        name: name.clone(),
        n,
        ix,
        layer,
        scratch: Scratch::new(),
    };
    let tune = groups
        .iter()
        .find(|g| g.case == "tune")
        .ok_or("no tune group")?;
    let recall_at = |e: &mut Engine, g: &Group, method: &str, effort: usize| -> Res<(f64, usize)> {
        let cond = g.condition();
        let mut got = Vec::new();
        for &q in &g.queries {
            got.push(e.search(method, &qs[q], cond.as_deref(), effort)?.0);
        }
        Ok(score(&got, &g.truth))
    };
    // vec1-ivf cannot probe more buckets than it has
    let max = if name == "vec1-ivf" {
        ((n as f64).sqrt().round() as usize).max(2)
    } else {
        usize::MAX
    };
    let mut higher: Vec<usize> = HIGHER.iter().copied().filter(|x| *x < max).collect();
    if HIGHER.iter().any(|x| *x >= max) {
        higher.push(max);
    }
    // the effort without a filter: the least of the grid that reaches the target on the tuning queries
    let base = if e.has_effort() {
        let mut sweep = Vec::new();
        for x in arms::EFFORTS.iter().filter(|x| (**x as usize) <= max) {
            let first = e.methods()[0];
            let r = recall_at(&mut e, tune, first, *x as usize)?.0;
            sweep.push((*x, r));
            if r >= TARGET {
                break;
            }
        }
        choose_effort(&sweep, TARGET).ok_or("no effort")?.0 as usize
    } else {
        0
    };
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(a.req("out"))?;
    for g in groups.iter().filter(|g| g.case != "tune") {
        for &method in e.methods() {
            // without a filter the two ways of vec1 are the plain search
            if g.filter.is_none() && method == "all-rows" {
                continue;
            }
            let mut efforts = vec![base];
            if e.has_effort() && recall_at(&mut e, g, method, base)?.0 < TARGET {
                for x in higher.iter().filter(|x| **x > base) {
                    if recall_at(&mut e, g, method, *x)?.0 >= TARGET {
                        efforts.push(*x);
                        break;
                    }
                }
            }
            for (at, &effort) in efforts.iter().enumerate() {
                let cond = g.condition();
                for &q in g.queries.iter().take(20) {
                    e.search(method, &qs[q], cond.as_deref(), effort)?;
                }
                // the peak of this case alone
                let reset = std::fs::write("/proc/self/clear_refs", "5").is_ok();
                let cpu = cpu_s();
                let (mut us, mut set_us, mut got) = (Vec::new(), Vec::new(), Vec::new());
                for &q in &g.queries {
                    let t = Instant::now();
                    let (ids, set) = e.search(method, &qs[q], cond.as_deref(), effort)?;
                    us.push(t.elapsed().as_micros() as u64);
                    set_us.push(set);
                    got.push(ids);
                }
                let cpu_ms = (cpu_s() - cpu) / g.queries.len() as f64 * 1000.0;
                let (recall, short) = score(&got, &g.truth);
                writeln!(
                    out,
                    "{{\"engine\":\"{name}\",\"method\":\"{method}\",\"case\":\"{}\",\"group\":\"{}\",\"effort\":{effort},\"at\":\"{}\",\"queries\":{},\"recall\":{recall:.4},\"short\":{short},\"p50_us\":{},\"p99_us\":{},\"set_p50_us\":{},\"cpu_ms\":{cpu_ms:.3},\"peak_kib\":{},\"peak_of_case\":{reset}}}",
                    g.case,
                    g.group,
                    if at == 0 { "unfiltered" } else { "raised" },
                    g.queries.len(),
                    pct(&mut us, 0.5),
                    pct(&mut us, 0.99),
                    pct(&mut set_us, 0.5),
                    status("VmHWM:")
                )?;
            }
        }
    }
    Ok(())
}
