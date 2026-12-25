//! What a run streams (the operations, the rows of the pool file it may read, the queries it scores and tunes on) and the truth file that
//! `gen` writes for it: a header that says all of this, then the exact answers. `run` and `beside` build the same header from their own
//! arguments and refuse a file whose header differs, so that answers of another stream, pool, or query range cannot be scored against.
use crate::Args;
use bakeoff_stream::Res;
use bakeoff_stream::aging::{Aging, AgingSpec};
use bakeoff_stream::data::{
    Bin, K, Op, Workload, check_ops, dot, exact, exact_streamed, read_queries,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;

const MAGIC: &[u8; 4] = b"BKT2";
pub const VERSION: u64 = 2;
/// Rows of the query file. The stream's own searches read the ones that are neither scored nor tuned on (`Ranges::stream_queries`).
const QUERY_ROWS: usize = 5000;

/// The stream: `--n`, `--ops`, `--seed`, `--mix`, and `--settle-ops` of the aging stream.
pub struct Stream {
    pub n: usize,
    pub ops: usize,
    pub seed: u64,
    pub mix: String,
    pub settle_ops: usize,
    /// aging: 0, or the fewest operations between a delete and the return of the deleted row's vector (`--reuse-after`)
    pub reuse_after: usize,
    /// with `reuse_after`: the rows of the pool file from `--first-row` on, which say where its updated vectors start
    pub held: usize,
}

/// Room above the most live rows of the stream in `capacity_hint`, for slots that wait to be reclaimed. The same for every library.
pub const CAPACITY_MARGIN: f64 = 0.05;

/// The `capacity_hint` of a stream whose live rows are at most `peak_live`.
pub fn capacity_hint(peak_live: usize) -> usize {
    (peak_live as f64 * (1.0 + CAPACITY_MARGIN)).ceil() as usize
}

/// What the stream does when it is replayed without an index.
pub struct Shape {
    /// pool rows it reads, from the first row on
    pub rows: usize,
    pub adds: usize,
    pub updates: usize,
    pub deletes: usize,
    pub searches: usize,
}
impl Shape {
    /// The share of the stored rows that are dead at the end in an index that never cleans up.
    pub fn dead_share(&self, n: usize) -> f64 {
        (self.updates + self.deletes) as f64 / (n + self.adds + self.updates).max(1) as f64
    }
    fn count(&mut self, op: Op) {
        match op {
            Op::Search(_) => self.searches += 1,
            Op::Add(..) => self.adds += 1,
            Op::Update(..) => self.updates += 1,
            Op::Delete(_) => self.deletes += 1,
        }
    }
}

impl Stream {
    pub fn aging(&self) -> Option<AgingSpec> {
        (self.mix == "aging").then_some(AgingSpec {
            n: self.n,
            ops: self.ops,
            settle_ops: self.settle_ops,
            seed: self.seed,
            reuse_after: self.reuse_after,
        })
    }
    /// The first pool row of the updated vectors. With reuse the file may hold more rows than the stream takes (`aging::pool_ordered`).
    pub fn upd_base(&self, spec: AgingSpec) -> usize {
        let layout = Aging::layout(spec);
        if spec.reuse_after == 0 {
            layout.ordered
        } else {
            self.held.saturating_sub(layout.updates)
        }
    }
    /// The least share of dead rows the write stream has to reach (`--min-dead-share`, 0.25 for `write`, 0 for the others).
    pub fn min_dead_share(a: &Args, mix: &str) -> f64 {
        a.num(
            "min-dead-share",
            Some(if mix == "write" { 0.25 } else { 0.0 }),
        )
    }
    /// The stream of the arguments. Without `--ops` the write stream takes the fewest operations (a multiple of 10) that reach the dead share;
    /// with fewer than that it is refused, at every size.
    pub fn from_args(a: &Args, mix: &str) -> Res<Stream> {
        let n: usize = a.num("n", None);
        let min = Stream::min_dead_share(a, mix);
        if !(0.0..0.6).contains(&min) {
            return Err("--min-dead-share is at least 0 and below 0.6".into());
        }
        let mut s = Stream {
            n,
            ops: 0,
            seed: a.num("seed", Some(1)),
            mix: mix.to_string(),
            // `run` does not take --settle-ops: the truth file it was given says it
            settle_ops: match (a.get("settle-ops"), a.get("truth")) {
                (None, Some(t)) if mix == "aging" => settle_ops(&t)?,
                _ => a.num("settle-ops", Some(18_000)),
            },
            // the same: `run` takes it from the truth file
            reuse_after: match (a.get("reuse-after"), a.get("truth")) {
                (None, Some(t)) if mix == "aging" => reuse_after(&t)?,
                _ => a.num("reuse-after", Some(0)),
            },
            held: 0,
        };
        if s.reuse_after > 0 && mix != "aging" {
            return Err("--reuse-after is of the aging stream only".into());
        }
        s.ops = match a.get("ops") {
            Some(_) => a.num("ops", None),
            None if mix == "write" && min > 0.0 => s.ops_for(min).ok_or_else(|| {
                format!("--min-dead-share {min}: the stream does not reach it; use a lower share")
            })?,
            None => return Err("--ops is required".into()),
        };
        check_ops(s.ops)?;
        if let Some(spec) = s.aging() {
            spec.validate()?;
            // the reused stream cannot do without the pool file; without reuse a file is checked when one is given
            let pool = if spec.reuse_after > 0 {
                Some(a.req("pool"))
            } else {
                a.get("pool")
            };
            if let Some(pool) = pool {
                let first = a.num("first-row", Some(0usize));
                if spec.reuse_after > 0 && first > 0 {
                    return Err(
                        "--first-row is for `aging-pool`: its output is read from the first row"
                            .into(),
                    );
                }
                let bin = Bin::open(&pool)?;
                let held = pool_rows_in_file(&pool, bin.d)?.saturating_sub(first);
                // a file of another size than the fresh stream needs is refused with the header, which says the size
                if spec.reuse_after > 0 || held == Aging::layout(spec).total() {
                    s.held = held;
                    check_aging_pool(&Bin::open_from(&pool, first)?, spec, s.upd_base(spec))
                        .map_err(|e| format!("{pool}: {e}"))?;
                }
            }
        } else if min > 0.0 {
            let share = s.shape().dead_share(n);
            if share < min {
                return Err(format!(
                    "--ops {}: the dead share ends at {share:.3} of the stored rows, below {min}: a cleanup that waits for that share would never run. {}; --min-dead-share 0 allows it",
                    s.ops,
                    s.ops_for(min).map_or_else(
                        || "The stream does not reach that share: use a lower one".into(),
                        |o| format!("Give at least {o} (or leave --ops out)")
                    )
                )
                .into());
            }
        }
        Ok(s)
    }
    /// The fewest operations, a multiple of 10, after which the dead share is at least `min`.
    fn ops_for(&self, min: f64) -> Option<usize> {
        let mut w = Workload::new(self.seed, self.n, QUERY_ROWS, &self.mix);
        let mut s = self.empty_shape();
        let mut i = 0;
        // the streams that reach a share at all reach it long before this
        while i < 20 * self.n + 1000 {
            s.count(w.next_op());
            i += 1;
            if i % 10 == 0 && s.dead_share(self.n) >= min {
                return Some(i);
            }
        }
        None
    }
    fn empty_shape(&self) -> Shape {
        Shape {
            rows: 0,
            adds: 0,
            updates: 0,
            deletes: 0,
            searches: 0,
        }
    }
    /// The most rows that are live at one time, the load included.
    pub fn peak_live(&self) -> usize {
        fn peak(n: usize, ops: usize, mut next: impl FnMut() -> Op) -> usize {
            let (mut live, mut most) = (n, n);
            for _ in 0..ops {
                match next() {
                    Op::Add(..) => live += 1,
                    Op::Delete(_) => live -= 1,
                    _ => {}
                }
                most = most.max(live);
            }
            most
        }
        if let Some(spec) = self.aging() {
            let mut w = Aging::new(spec, self.upd_base(spec));
            peak(self.n, self.ops, || w.next_op())
        } else {
            let mut w = Workload::new(self.seed, self.n, QUERY_ROWS, &self.mix);
            peak(self.n, self.ops, || w.next_op())
        }
    }
    pub fn shape(&self) -> Shape {
        let mut s = self.empty_shape();
        if let Some(spec) = self.aging() {
            let base = self.upd_base(spec);
            let mut w = Aging::new(spec, base);
            for _ in 0..self.ops {
                s.count(w.next_op());
            }
            s.rows = base + Aging::layout(spec).updates;
        } else {
            let mut w = Workload::new(self.seed, self.n, QUERY_ROWS, &self.mix);
            for _ in 0..self.ops {
                s.count(w.next_op());
            }
            s.rows = self.n + s.adds + s.updates;
        }
        s
    }
}

/// Which pool rows and queries a run reads: `--first-row`, `--first-scored-query`, `--scored-queries`, `--first-tune-query`, `--tune-queries`.
#[derive(Clone, Copy)]
pub struct Ranges {
    pub first_row: usize,
    pub first_scored: usize,
    pub scored: usize,
    pub first_tune: usize,
    pub tune: usize,
}
impl Ranges {
    pub fn from_args(a: &Args) -> Res<Ranges> {
        let scored: usize = a.num("scored-queries", Some(1000));
        let tune: usize = a.num("tune-queries", Some(1000));
        let r = Ranges {
            first_row: a.num("first-row", Some(0)),
            first_scored: a.num("first-scored-query", Some(0)),
            scored,
            first_tune: a.num("first-tune-query", Some(QUERY_ROWS.saturating_sub(tune))),
            tune,
        };
        let fits = |first: usize, n: usize| n > 0 && first.saturating_add(n) <= QUERY_ROWS;
        if !fits(r.first_scored, r.scored) || !fits(r.first_tune, r.tune) {
            return Err(format!(
                "the scored and the tuning queries are non-empty ranges inside the {QUERY_ROWS} queries of the file"
            )
            .into());
        }
        if r.first_scored < r.first_tune + r.tune && r.first_tune < r.first_scored + r.scored {
            return Err("the scored queries and the tuning queries overlap: the effort is never chosen on a scored query".into());
        }
        if r.stream_queries().is_empty() {
            return Err(
                "the scored and the tuning queries leave none for the stream's own searches".into(),
            );
        }
        Ok(r)
    }
    /// The rows of the query file that the stream's searches read: those that are neither scored nor tuned on, so that no checkpoint asks
    /// a query that the index has already answered. The stream's search number `q` reads entry `q % len`.
    pub fn stream_queries(&self) -> Vec<usize> {
        (0..QUERY_ROWS)
            .filter(|i| {
                !(self.first_scored..self.first_scored + self.scored).contains(i)
                    && !(self.first_tune..self.first_tune + self.tune).contains(i)
            })
            .collect()
    }
    /// The (scored, tuning) queries.
    pub fn queries(&self, all: &[Vec<f32>]) -> (Vec<Vec<f32>>, Vec<Vec<f32>>) {
        (
            all[self.first_scored..self.first_scored + self.scored].to_vec(),
            all[self.first_tune..self.first_tune + self.tune].to_vec(),
        )
    }
}

/// A mark of a file: its length and the bytes of a few of its rows. It tells another file apart; it is not a checksum of the whole.
fn fingerprint(path: &str, rows: &[usize]) -> Res<String> {
    let bin = Bin::open(path)?;
    let mut h = 0xcbf29ce484222325u64;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
        }
    };
    eat(&std::fs::metadata(path)?.len().to_le_bytes());
    for &i in rows {
        eat(&bin.bytes(i));
    }
    Ok(format!("{h:016x}"))
}

pub fn pool_rows_in_file(path: &str, dim: usize) -> Res<usize> {
    Ok((std::fs::metadata(path)?.len() as usize).saturating_sub(8) / (dim * 4))
}

/// The header of the truth file of this stream over these files. Fails when the pool file does not hold the rows the stream reads.
pub fn header(
    s: &Stream,
    shape: &Shape,
    r: &Ranges,
    pool: &str,
    queries: &str,
    metric: &str,
) -> Res<Value> {
    let dim = Bin::open(pool)?.d;
    if Bin::open(queries)?.d != dim {
        return Err(format!("{queries}: another dimension than the pool ({dim})").into());
    }
    let held = pool_rows_in_file(pool, dim)?;
    if r.first_row + shape.rows > held {
        return Err(format!(
            "the pool file holds {held} rows: the stream reads {} from row {} on",
            shape.rows, r.first_row
        )
        .into());
    }
    if s.aging().is_some() && held != r.first_row + shape.rows {
        return Err(format!("{pool} holds {held} rows, the aging stream needs {} (made by `aging-pool` for the same --n, --ops, --seed, and --reuse-after)", shape.rows).into());
    }
    let q_held = pool_rows_in_file(queries, dim)?;
    if q_held < QUERY_ROWS {
        return Err(format!("{queries}: {q_held} queries, {QUERY_ROWS} are needed").into());
    }
    let first = r.first_row;
    let checkpoints = 1 + s.aging().map_or(10, |spec| spec.checkpoints().len());
    let mut head = json!({
        "version": VERSION, "n": s.n, "ops": s.ops, "seed": s.seed, "mix": s.mix, "metric": metric, "dim": dim, "k": K,
        "settle_ops": s.aging().map(|spec| spec.settle_ops), "checkpoints": checkpoints,
        "first_row": first, "rows": shape.rows,
        "first_scored_query": r.first_scored, "scored_queries": r.scored, "first_tune_query": r.first_tune, "tune_queries": r.tune,
        "stream_queries": "neither scored nor tuned on",
        "pool": fingerprint(pool, &[first, first + shape.rows / 2, first + shape.rows - 1])?,
        "queries": fingerprint(queries, &[r.first_scored, r.first_tune, QUERY_ROWS - 1])?,
    });
    // only when it is used, so that the files of a stream without it are what they were
    if s.reuse_after > 0 {
        head["reuse_after"] = json!(s.reuse_after);
    }
    Ok(head)
}

/// The last updated vector of the pool file is the one this stream makes: a pool file made for another `--reuse-after` (or without
/// it) holds other vectors under the same row numbers.
fn check_aging_pool(bin: &Bin, spec: AgingSpec, upd_base: usize) -> Res<()> {
    let takes = Aging::layout(spec).ordered;
    if upd_base < takes {
        return Err(format!(
            "the pool file has {upd_base} rows before its updated vectors, the stream takes {takes}"
        )
        .into());
    }
    let mut w = Aging::new(spec, upd_base);
    for _ in 0..spec.ops {
        w.next_op();
    }
    if let Some(b) = w.blends.last() {
        let new: Vec<f32> = bin
            .row(b.old)
            .iter()
            .zip(&bin.row(b.fresh))
            .map(|(o, f)| (1.0 - b.t) * o + b.t * f)
            .collect();
        if new != bin.row(b.index) {
            return Err("made for another stream: give `aging-pool` the same --n, --ops, --seed, and --reuse-after".into());
        }
    }
    Ok(())
}

/// Rows of the pool that `exact_blocks` normalizes at a time.
const BLOCK: usize = 1000;

/// `bakeoff_stream::data::exact` without a copy of the live rows: they are read from the pool file a block at a time into one buffer. The
/// same arithmetic, and every query meets the rows in the same order (ascending ids), so the ids are the same, ties included.
pub fn exact_blocks(
    pool: &Bin,
    qs: &[Vec<f32>],
    live: &HashMap<u32, usize>,
    l2: bool,
) -> Vec<Vec<u32>> {
    let mut ids: Vec<u32> = live.keys().copied().collect();
    ids.sort();
    let inverse_length = |v: &[f32]| {
        if l2 {
            1.0
        } else {
            1.0 / dot(v, v).sqrt().max(1e-20)
        }
    };
    let unit: Vec<Vec<f32>> = qs
        .iter()
        .map(|q| {
            let qn = inverse_length(q);
            q.iter().map(|x| x * qn).collect()
        })
        .collect();
    let mut tops: Vec<Vec<(f32, u32)>> = vec![Vec::with_capacity(K + 1); qs.len()];
    let d = pool.d;
    let mut flat = Vec::<f32>::with_capacity(BLOCK * d);
    let mut sq = Vec::<f32>::with_capacity(BLOCK);
    for block in ids.chunks(BLOCK) {
        flat.clear();
        sq.clear();
        for id in block {
            let v = pool.row(live[id]);
            let inv = inverse_length(&v);
            flat.extend(v.iter().map(|x| x * inv));
            sq.push(dot(&v, &v));
        }
        for (q, top) in unit.iter().zip(&mut tops) {
            for (j, row) in flat.chunks_exact(d).enumerate() {
                let s = if l2 {
                    2.0 * dot(q, row) - sq[j]
                } else {
                    dot(q, row)
                };
                if top.len() < K || s > top[K - 1].0 {
                    top.push((s, block[j]));
                    top.sort_by(|a, b| b.0.total_cmp(&a.0));
                    top.truncate(K);
                }
            }
        }
    }
    tops.iter()
        .map(|t| t.iter().map(|x| x.1).collect())
        .collect()
}

const TUNE_MAGIC: &[u8; 4] = b"BKTU";
/// The version of the file of the tuning queries' answers; not the truth file's.
const TUNE_VERSION: u64 = 1;

/// The file of the tuning queries' exact answers at the load, beside the truth file.
pub fn tune_path(truth: &str) -> String {
    format!("{truth}.tune")
}

/// What that file has to have been made from: the initial rows (ids 1 to n over the pool rows from `first_row` on) and the tuning queries.
pub fn tune_key(pool: &str, queries: &str, r: &Ranges, n: usize, metric: &str) -> Res<Value> {
    let rows = [r.first_row, r.first_row + n / 2, r.first_row + n.max(1) - 1];
    Ok(json!({
        "pool_mark": fingerprint(pool, &rows)?,
        "queries_mark": fingerprint(queries, &[r.first_tune, r.first_tune + r.tune - 1])?,
        "version": TUNE_VERSION, "pool": std::fs::canonicalize(pool)?.to_string_lossy(), "pool_bytes": std::fs::metadata(pool)?.len(),
        "dim": Bin::open(pool)?.d, "first_row": r.first_row, "n": n, "metric": metric,
        "first_tune_query": r.first_tune, "tune_queries": r.tune, "k": K,
    }))
}

pub fn write_tune(path: &str, key: &Value, answers: &[Vec<u32>]) -> Res<()> {
    let head = key.to_string();
    let mut out = Vec::new();
    out.extend_from_slice(TUNE_MAGIC);
    out.extend_from_slice(&(head.len() as u32).to_le_bytes());
    out.extend_from_slice(head.as_bytes());
    for id in answers.iter().flatten() {
        out.extend_from_slice(&id.to_le_bytes());
    }
    let tmp = format!("{path}.partial");
    std::fs::write(&tmp, out)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// The answers in the file, or `None` when there is no file. A file made for something else is an error.
pub fn read_tune(path: &str, key: &Value) -> Res<Option<Vec<Vec<u32>>>> {
    let b = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{path}: {e}").into()),
    };
    let bad = || format!("{path}: not a file of tuning answers, or cut short (remove it)");
    if b.len() < 8 || &b[..4] != TUNE_MAGIC {
        return Err(bad().into());
    }
    let len = u32::from_le_bytes(b[4..8].try_into()?) as usize;
    let head = b.get(8..8usize.saturating_add(len)).ok_or_else(bad)?;
    let head: Value = serde_json::from_slice(head).map_err(|_| bad())?;
    if head != *key {
        return Err(
            format!("{path}: made for another run (it says {head}, this run {key})").into(),
        );
    }
    let per_query = K.min(key["n"].as_u64().unwrap_or(0) as usize);
    let queries = key["tune_queries"].as_u64().unwrap_or(0) as usize;
    let body = &b[8 + len..];
    if per_query == 0 || body.len() != queries * per_query * 4 {
        return Err(bad().into());
    }
    Ok(Some(
        body.chunks_exact(per_query * 4)
            .map(|q| {
                q.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| u32::from_le_bytes(*c))
                    .collect()
            })
            .collect(),
    ))
}

/// `gen`'s file of the tuning answers, for the initial rows.
pub fn write_tune_of(
    n: usize,
    r: &Ranges,
    pool: &str,
    queries: &str,
    metric: &str,
    truth: &str,
    exact_threads: usize,
) -> Res<()> {
    let t = std::time::Instant::now();
    let (_, tune) = r.queries(&read_queries(queries, QUERY_ROWS)?);
    let live: HashMap<u32, usize> = (0..n).map(|i| (i as u32 + 1, i)).collect();
    let bin = Bin::open_from(pool, r.first_row)?;
    if r.first_row + n > pool_rows_in_file(pool, bin.d)? {
        return Err(format!("{pool}: fewer than {n} rows from row {}", r.first_row).into());
    }
    let l2 = metric == "l2";
    let answers = match exact_threads {
        0 => exact_blocks(&bin, &tune, &live, l2),
        t => exact_streamed(&bin, &tune, &live, l2, t),
    };
    let key = tune_key(pool, queries, r, n, metric)?;
    write_tune(&tune_path(truth), &key, &answers)?;
    eprintln!("tuning queries: exact in {:.1}s", t.elapsed().as_secs_f64());
    Ok(())
}

/// `gen`: the header, then for the load and for each checkpoint `scored_queries * K` u32 ids, the exact top ten over the live rows.
pub fn write(
    s: &Stream,
    r: &Ranges,
    pool: &str,
    queries: &str,
    metric: &str,
    out_path: &str,
    exact_threads: usize,
) -> Res<()> {
    let shape = s.shape();
    let head = header(s, &shape, r, pool, queries, metric)?.to_string();
    let bin = Bin::open_from(pool, r.first_row)?;
    let (qs, _) = r.queries(&read_queries(queries, QUERY_ROWS)?);
    let l2 = metric == "l2";
    let tmp = format!("{out_path}.partial");
    let mut out = std::io::BufWriter::new(File::create(&tmp)?);
    out.write_all(MAGIC)?;
    out.write_all(&(head.len() as u32).to_le_bytes())?;
    out.write_all(head.as_bytes())?;
    let mut answers = |live: &std::collections::HashMap<u32, usize>, name: &str| -> Res<()> {
        let t = std::time::Instant::now();
        let found = if exact_threads == 0 {
            exact(&bin, &qs, live, l2)
        } else {
            exact_streamed(&bin, &qs, live, l2, exact_threads)
        };
        for q in found {
            for i in 0..K {
                out.write_all(&q.get(i).copied().unwrap_or(0).to_le_bytes())?;
            }
        }
        eprintln!(
            "checkpoint {name}: live {} exact in {:.1}s",
            live.len(),
            t.elapsed().as_secs_f64()
        );
        Ok(())
    };
    if let Some(spec) = s.aging() {
        let mut w = Aging::new(spec, s.upd_base(spec));
        answers(&w.map, "load")?;
        let cks = spec.checkpoints();
        let mut next = 0;
        for i in 1..=s.ops {
            w.next_op();
            if next < cks.len() && cks[next].0 == i {
                answers(&w.map, &format!("{} at operation {i}", cks[next].1))?;
                next += 1;
            }
        }
    } else {
        let mut w = Workload::new(s.seed, s.n, QUERY_ROWS, &s.mix);
        answers(&w.map, "load")?;
        for i in 1..=s.ops {
            w.next_op();
            if i % (s.ops / 10) == 0 {
                answers(&w.map, &format!("at operation {i}"))?;
            }
        }
    }
    out.flush()?;
    drop(out);
    // before the truth file is in place: a finished truth file has its tuning answers beside it
    write_tune_of(s.n, r, pool, queries, metric, out_path, exact_threads)?;
    std::fs::rename(&tmp, out_path)?;
    Ok(())
}

/// The header of a truth file, and the bytes after it.
fn open(path: &str) -> Res<(Value, Vec<u8>)> {
    let b = std::fs::read(path)?;
    let old = || format!("{path}: not a truth file of this driver (make it again with `gen`)");
    if b.len() < 8 || &b[..4] != MAGIC {
        return Err(old().into());
    }
    let len = u32::from_le_bytes(b[4..8].try_into()?) as usize;
    let head = b.get(8..8usize.saturating_add(len)).ok_or_else(old)?;
    let head: Value = serde_json::from_slice(head).map_err(|_| old())?;
    Ok((head, b[8 + len..].to_vec()))
}

/// The `settle_ops` a truth file of the aging stream was made with (`run` does not take it as an argument).
pub fn settle_ops(path: &str) -> Res<usize> {
    Ok(open(path)?.0["settle_ops"]
        .as_u64()
        .ok_or_else(|| format!("{path}: not a truth file of the aging stream"))? as usize)
}

/// The `reuse_after` a truth file of the aging stream was made with, 0 for a stream without it.
pub fn reuse_after(path: &str) -> Res<usize> {
    Ok(open(path)?.0["reuse_after"].as_u64().unwrap_or(0) as usize)
}

/// The answers, one list per checkpoint (the load first). Refuses a file whose header is not `expect`, and names what differs.
pub fn read(path: &str, expect: &Value) -> Res<Vec<Vec<Vec<u32>>>> {
    let (head, body) = open(path)?;
    if head != *expect {
        let differs: Vec<String> = expect
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, v)| head[k.as_str()] != **v)
            .map(|(k, v)| format!("{k}: the file has {}, this run {v}", head[k.as_str()]))
            .chain(
                head.as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| expect.get(k.as_str()).is_none())
                    .map(|(k, v)| format!("{k}: the file has {v}, this run none")),
            )
            .collect();
        return Err(format!("{path}: made for another run ({})", differs.join("; ")).into());
    }
    let num = |k: &str| head[k].as_u64().unwrap_or(0) as usize;
    let (cks, scored) = (num("checkpoints"), num("scored_queries"));
    if scored == 0 || body.len() != cks * scored * K * 4 {
        return Err(format!(
            "{path}: {} bytes of answers, {} expected",
            body.len(),
            cks * scored * K * 4
        )
        .into());
    }
    let ids: Vec<u32> = body
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    Ok(ids
        .chunks(scored * K)
        .map(|c| c.chunks(K).map(|q| q.to_vec()).collect())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors(path: &std::path::Path, rows: usize, seed: u64) {
        let mut f = std::io::BufWriter::new(File::create(path).unwrap());
        f.write_all(&(rows as u32).to_le_bytes()).unwrap();
        f.write_all(&8u32.to_le_bytes()).unwrap();
        let mut x = seed;
        for _ in 0..rows * 8 {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            f.write_all(&(((x >> 40) as f32 / (1u64 << 24) as f32) - 0.5).to_le_bytes())
                .unwrap();
        }
    }

    fn args(pairs: &[(&str, &str)]) -> Args {
        Args(
            pairs
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
        )
    }

    /// The write stream reaches the dead share at its default length, a shorter one is refused, and `--min-dead-share 0` allows it.
    #[test]
    fn the_write_stream_is_long_enough_to_clean_up() {
        for n in ["1000", "20000", "100000"] {
            let s = Stream::from_args(&args(&[("n", n)]), "write").unwrap();
            assert!(s.ops.is_multiple_of(10));
            let share = s.shape().dead_share(s.n);
            assert!((0.25..0.255).contains(&share), "{n}: {share} at {}", s.ops);
            let ratio = s.ops as f64 / s.n as f64;
            assert!((0.85..1.05).contains(&ratio), "{n}: ops / n = {ratio}");
        }
        let short = args(&[("n", "1000"), ("ops", "600")]);
        assert!(Stream::from_args(&short, "write").is_err());
        let allowed = args(&[("n", "1000"), ("ops", "600"), ("min-dead-share", "0")]);
        assert_eq!(Stream::from_args(&allowed, "write").unwrap().ops, 600);
        assert!(Stream::from_args(&short, "read").is_ok());
    }

    #[test]
    fn query_ranges_must_not_overlap() {
        let r = Ranges::from_args(&args(&[])).unwrap();
        assert_eq!((r.first_scored, r.scored, r.first_tune), (0, 1000, 4000));
        let stream = r.stream_queries();
        assert_eq!((stream.len(), stream[0], stream[2999]), (3000, 1000, 3999));
        assert!(Ranges::from_args(&args(&[("first-tune-query", "999")])).is_err());
        assert!(Ranges::from_args(&args(&[("first-scored-query", "4500")])).is_err());
        assert!(
            Ranges::from_args(&args(&[
                ("first-scored-query", "3000"),
                ("first-tune-query", "1000")
            ]))
            .is_ok()
        );
    }

    /// The file is read back by the run it was made for, and refused by a run with another n, ops, seed, mix, row range, query range, or file.
    #[test]
    fn a_truth_file_of_another_run_is_refused() {
        let d = std::env::temp_dir().join(format!("bk-truth-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = |x: &str| d.join(x).to_str().unwrap().to_string();
        vectors(&d.join("pool.bin"), 3000, 1);
        vectors(&d.join("other.bin"), 3000, 2);
        vectors(&d.join("q.bin"), 5000, 3);
        let base = [
            ("n", "500"),
            ("ops", "1000"),
            ("scored-queries", "7"),
            ("min-dead-share", "0"),
        ];
        let of = |extra: &[(&str, &str)], mix: &str, pool: &str| -> Value {
            let mut a: Vec<(&str, &str)> = extra.to_vec();
            a.extend(base);
            let a = args(&a);
            let s = Stream::from_args(&a, mix).unwrap();
            let r = Ranges::from_args(&a).unwrap();
            header(&s, &s.shape(), &r, &p(pool), &p("q.bin"), "cosine").unwrap()
        };
        let a = args(&base);
        let s = Stream::from_args(&a, "write").unwrap();
        let r = Ranges::from_args(&a).unwrap();
        write(
            &s,
            &r,
            &p("pool.bin"),
            &p("q.bin"),
            "cosine",
            &p("t.bin"),
            0,
        )
        .unwrap();
        let answers = read(&p("t.bin"), &of(&[], "write", "pool.bin")).unwrap();
        assert_eq!(
            (answers.len(), answers[0].len(), answers[0][0].len()),
            (11, 7, K)
        );
        for (name, wrong) in [
            ("n", of(&[("n", "501")], "write", "pool.bin")),
            ("ops", of(&[("ops", "1010")], "write", "pool.bin")),
            ("seed", of(&[("seed", "2")], "write", "pool.bin")),
            ("mix", of(&[], "read", "pool.bin")),
            ("first_row", of(&[("first-row", "10")], "write", "pool.bin")),
            (
                "first_scored_query",
                of(&[("first-scored-query", "10")], "write", "pool.bin"),
            ),
            (
                "first_tune_query",
                of(&[("first-tune-query", "2000")], "write", "pool.bin"),
            ),
            ("pool", of(&[], "write", "other.bin")),
        ] {
            let e = read(&p("t.bin"), &wrong).unwrap_err().to_string();
            assert!(e.contains(name), "{name}: {e}");
        }
        // a first row moves the rows that the answers are computed over
        let later = args(&[&base[..], &[("first-row", "100")]].concat());
        let rl = Ranges::from_args(&later).unwrap();
        write(
            &s,
            &rl,
            &p("pool.bin"),
            &p("q.bin"),
            "cosine",
            &p("l.bin"),
            0,
        )
        .unwrap();
        let moved = read(
            &p("l.bin"),
            &of(&[("first-row", "100")], "write", "pool.bin"),
        )
        .unwrap();
        assert_ne!(answers, moved);
        // the old format has no header
        std::fs::write(p("old.bin"), vec![0u8; 11 * 100 * K * 4]).unwrap();
        assert!(read(&p("old.bin"), &of(&[], "write", "pool.bin")).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_aging_truth_has_a_list_for_every_checkpoint() {
        let d = std::env::temp_dir().join(format!("bk-truth-age-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = |x: &str| d.join(x).to_str().unwrap().to_string();
        vectors(&d.join("src.bin"), 3000, 4);
        vectors(&d.join("q.bin"), 5000, 5);
        let a = args(&[
            ("n", "300"),
            ("ops", "3000"),
            ("settle-ops", "300"),
            ("seed", "3"),
            ("scored-queries", "5"),
        ]);
        let s = Stream::from_args(&a, "aging").unwrap();
        let r = Ranges::from_args(&a).unwrap();
        bakeoff_stream::aging::build_pool(
            &p("src.bin"),
            &p("aged.bin"),
            s.aging().unwrap(),
            100,
            0,
        )
        .unwrap();
        write(
            &s,
            &r,
            &p("aged.bin"),
            &p("q.bin"),
            "cosine",
            &p("t.bin"),
            0,
        )
        .unwrap();
        assert_eq!(settle_ops(&p("t.bin")).unwrap(), 300);
        let h = header(&s, &s.shape(), &r, &p("aged.bin"), &p("q.bin"), "cosine").unwrap();
        assert_eq!(read(&p("t.bin"), &h).unwrap().len(), 13);
        // the source file is not the pool of the aging stream
        assert!(header(&s, &s.shape(), &r, &p("src.bin"), &p("q.bin"), "cosine").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod tune_tests {
    use super::*;

    #[test]
    fn exact_in_blocks_gives_the_ids_of_exact_ties_included() {
        let dir = std::env::temp_dir().join(format!("bk-exact-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pool.bin").to_str().unwrap().to_string();
        let (rows, d) = (2600usize, 11usize);
        let mut x = 7u64;
        let mut rnd = move || {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            x >> 40
        };
        // every row is one of 200 vectors, so most scores are tied, within a block and across blocks
        let base: Vec<Vec<f32>> = (0..200)
            .map(|_| {
                (0..d)
                    .map(|_| rnd() as f32 / (1u64 << 24) as f32 - 0.5)
                    .collect()
            })
            .collect();
        let mut bytes = [(rows as u32).to_le_bytes(), (d as u32).to_le_bytes()].concat();
        for _ in 0..rows {
            for v in &base[rnd() as usize % base.len()] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        std::fs::write(&path, bytes).unwrap();
        // ids in another order than the rows, some rows not live
        let live: HashMap<u32, usize> = (0..rows)
            .filter(|i| i % 7 != 0)
            .map(|i| (((i * 1009) % rows) as u32 + 1, i))
            .collect();
        let qs: Vec<Vec<f32>> = base[..40].to_vec();
        let pool = Bin::open(&path).unwrap();
        for l2 in [false, true] {
            let want = exact(&Bin::open(&path).unwrap(), &qs, &live, l2);
            assert_eq!(exact_blocks(&pool, &qs, &live, l2), want, "l2 {l2}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_tuning_file_is_read_back_only_under_its_key() {
        let path = std::env::temp_dir().join(format!("bk-tune-{}", std::process::id()));
        let path = path.to_str().unwrap();
        let key = json!({"n": 3, "tune_queries": 2});
        assert!(read_tune(path, &key).unwrap().is_none());
        let answers = vec![vec![3, 1, 2], vec![2, 3, 1]];
        write_tune(path, &key, &answers).unwrap();
        assert_eq!(read_tune(path, &key).unwrap(), Some(answers));
        assert!(read_tune(path, &json!({"n": 4, "tune_queries": 2})).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
