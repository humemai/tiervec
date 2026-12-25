//! `gen`: the exact answers, computed before a run so that the measured process never holds the pool: the checkpoints of the stream (the
//! files of the bake-off), the filtered ones (write mix), and those of the tuning queries over the initial rows.
use crate::Args;
use bakeoff_stream::Res;
use bakeoff_stream::aging::{Aging, AgingSpec, ROWS_PER_CLUSTER, build_pool};
use bakeoff_stream::data::{Bin, K, NCK, Op, Workload, exact, exact_streamed, read_queries};
use bakeoff_stream::filter::{
    FilterSpec, SIZES, Spread, exact_filtered, read_truth_filter, write_truth_filter,
};
use serde_json::json;
use std::collections::HashMap;
use std::io::Write as _;
use std::path::Path;

/// The sizes of user that the filtered searches ask for: about 1, 10 and 50 percent of the rows (indexes into `filter::SIZES`).
pub const FILTER_SIZES: [usize; 3] = [1, 2, 3];
pub fn share(z: usize) -> f64 {
    SIZES[z].0 as f64 / 1000.0
}

pub fn aging_spec(a: &Args) -> Res<AgingSpec> {
    Ok(AgingSpec {
        n: a.num("n", 0)?,
        ops: a.num("ops", 0)?,
        settle_ops: a.num("settle-ops", 18_000)?,
        seed: a.num("seed", 1)?,
        reuse_after: a.num("reuse-after", 0)?,
    })
}

/// The stream of `spec` over the pool file at `pool`. Its updated vectors are the file's last rows: with reused rows the file may hold more
/// rows before them than the stream takes (`aging::pool_ordered`).
pub fn aging_stream(spec: AgingSpec, pool: &str) -> Res<Aging> {
    let bin = Bin::open(pool)?;
    let held = (std::fs::metadata(pool)?.len() as usize).saturating_sub(8) / (bin.d * 4);
    let takes = Aging::layout(spec);
    let base = match spec.reuse_after {
        0 => takes.ordered,
        _ => held.saturating_sub(takes.updates),
    };
    if base < takes.ordered || held < base + takes.updates {
        return Err(format!("{pool}: {held} rows are not the pool of this aging stream").into());
    }
    // the file's last updated vector is the one this stream makes: a pool of another --reuse-after has other vectors under the same rows
    let mut w = Aging::new(spec, base);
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
            return Err(format!("{pool}: made for another stream: give `aging-pool` the same --n, --ops, --seed, and --reuse-after").into());
        }
    }
    Ok(Aging::new(spec, base))
}

pub fn filter_spec<'a>(
    pool: &'a str,
    queries: &'a str,
    a: &Args,
    mix: &'a str,
    l2: bool,
) -> Res<FilterSpec<'a>> {
    Ok(FilterSpec {
        pool,
        queries,
        n: a.num("n", 0)?,
        ops: a.num("ops", 0)?,
        seed: a.num("seed", 1)?,
        mix,
        l2,
        spread: Spread::Random,
    })
}

pub fn gen_cmd(a: &Args) -> Res<()> {
    let (pool, queries, mix) = (a.req("pool")?, a.req("queries")?, a.req("mix")?);
    let l2 = a.get("metric").as_deref() == Some("l2");
    let dir = a.req("truth-dir")?;
    std::fs::create_dir_all(&dir)?;
    let (n, ops, seed): (usize, usize, u64) = (a.num("n", 0)?, a.num("ops", 0)?, a.num("seed", 1)?);
    let (scored, tune_n) = ranges(a)?;
    if mix != "aging" && a.num("reuse-after", 0usize)? > 0 {
        return Err("--reuse-after is of the aging mix only".into());
    }
    // 0: the live rows are copied into memory, as ever; more: they are read from the file, the queries divided over that many threads
    let threads: usize = a.num("exact-threads", 0)?;
    let bin = Bin::open(&pool)?;
    let all = read_queries(&queries, 5000)?;
    let tune = &all[all.len() - tune_n..];
    let path = |f: &str| Path::new(&dir).join(f).to_string_lossy().into_owned();
    // key.json is written last, so a folder of a stopped gen has none and `run` refuses it; arguments that are refused leave it
    if mix == "aging" {
        aging_spec(a)?.validate()?;
        aging_stream(aging_spec(a)?, &pool)?;
    }
    let _ = std::fs::remove_file(path("key.json"));
    let initial: HashMap<u32, usize>;
    let mut filtered_tune = Vec::new();
    let settle = if mix == "aging" {
        aging_spec(a)?.settle_ops
    } else {
        0
    };
    if mix == "aging" {
        let spec = aging_spec(a)?;
        spec.validate()?;
        let mut w = aging_stream(spec, &pool)?;
        initial = w.initial().into_iter().collect();
        let mut out = Answers::new(&bin, &all[..scored], l2, settle).threads(threads);
        // parts of another build of this harness are not taken up
        let mut kept = key(a)?;
        kept["harness"] = json!(env!("DBTEST_VERSION"));
        out.keep_parts(&path("parts"), &kept)?;
        out.add(&w.map)?;
        let checkpoints = spec.checkpoints();
        let mut next = 0;
        let (mut adds, mut updates, mut deletes, mut searches) = (0usize, 0, 0, 0);
        for i in 1..=spec.ops {
            match w.next_op() {
                Op::Add(..) => adds += 1,
                Op::Update(..) => updates += 1,
                Op::Delete(_) => deletes += 1,
                Op::Search(_) => searches += 1,
            }
            if checkpoints.get(next).is_some_and(|c| c.0 == i) {
                out.add(&w.map)?;
                next += 1;
            }
        }
        out.write(&path("truth.bin"))?;
        let stream = json!({"rows_loaded": spec.n, "operations": spec.ops, "adds": adds, "updates": updates, "deletes": deletes,
            "searches": searches, "rows_returned": w.returned, "reuse_after": spec.reuse_after});
        std::fs::write(path("stream.json"), format!("{stream}\n"))?;
    } else {
        let spec = filter_spec(&pool, &queries, a, &mix, l2)?;
        write_truth_filter(&spec, &path("filter.bin"))?;
        let (tags, _) = read_truth_filter(&path("filter.bin"), &spec)?;
        let mut w = Workload::new(seed, n, 5000, &mix);
        initial = w.initial().into_iter().collect();
        let by_size = exact_filtered(&bin, tune, &initial, &tags, l2);
        filtered_tune = FILTER_SIZES.iter().map(|z| by_size[*z].clone()).collect();
        let mut out = Answers::new(&bin, &all[..scored], l2, 0).threads(threads);
        out.add(&w.map)?;
        for i in 1..=ops {
            w.next_op();
            if i % (ops / 10) == 0 {
                out.add(&w.map)?;
            }
        }
        out.write(&path("truth.bin"))?;
    }
    let unfiltered = match threads {
        0 => exact(&bin, tune, &initial, l2),
        t => exact_streamed(&bin, tune, &initial, l2, t),
    };
    let j = json!({"unfiltered": unfiltered, "filtered": filtered_tune});
    std::fs::write(path("tune.json"), j.to_string())?;
    std::fs::write(path("key.json"), key(a)?.to_string())?;
    let _ = std::fs::remove_dir_all(path("parts"));
    Ok(())
}

/// `aging-pool`: the pool file of the aging stream, made from `--pool` into `--out` (the bake-off's own function).
pub fn aging_pool_cmd(a: &Args) -> Res<()> {
    let r = build_pool(
        &a.req("pool")?,
        &a.req("out")?,
        aging_spec(a)?,
        a.num("rows-per-cluster", ROWS_PER_CLUSTER)?,
        a.num("first-row", 0)?,
    )?;
    eprintln!("{r:?}");
    Ok(())
}

/// (scored queries, tuning queries): the scored ones are the first of the query file, the tuning ones the last; the stream's searches read the
/// ones between.
pub fn ranges(a: &Args) -> Res<(usize, usize)> {
    let (scored, tune) = (a.num("scored", 1000)?, a.num("tune-queries", 1000)?);
    if scored < NCK || tune == 0 || scored + tune >= 5000 {
        return Err(
            "--scored is at least 100, and the scored and tuning queries leave some for the stream"
                .into(),
        );
    }
    Ok((scored, tune))
}

/// Everything that decides the bytes of the exact answers. `gen` writes it beside them and `run` refuses answers of another key.
pub fn key(a: &Args) -> Res<serde_json::Value> {
    let (scored, tune) = ranges(a)?;
    let mix = a.req("mix")?;
    let pool = a.req("pool")?;
    let bin = Bin::open(&pool)?;
    let len = std::fs::metadata(&pool)?.len();
    let rows = (len as usize - 8) / (bin.d * 4);
    // the file's size and a thousand rows spread over it: another range or pool differs
    let pool_mark = (0..1000).fold(FNV, |h, i| fnv(h, &bin.bytes(i * (rows - 1) / 999)));
    let mut key = json!({
        "n": a.num("n", 0usize)?, "ops": a.num("ops", 0usize)?, "seed": a.num("seed", 1u64)?, "mix": mix,
        "settle_ops": (mix == "aging").then_some(a.num("settle-ops", 18_000usize)?), "metric": a.get("metric").unwrap_or_else(|| "cos".into()),
        "scored": scored, "tune": tune, "pool_bytes": len, "pool_rows": format!("{pool_mark:016x}"),
        "queries": format!("{:016x}", fnv(FNV, &std::fs::read(a.req("queries")?)?)),
    });
    // only when rows return, so that the keys of the other streams stay as they were
    let reuse: usize = a.num("reuse-after", 0)?;
    if mix == "aging" && reuse > 0 {
        key["reuse_after"] = json!(reuse);
    }
    Ok(key)
}
const FNV: u64 = 0xcbf2_9ce4_8422_2325;
fn fnv(h: u64, b: &[u8]) -> u64 {
    b.iter()
        .fold(h, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3))
}

/// `settle_ops` (0 for the write mix), the number of scored queries, then `scored * K` ids for the load and each checkpoint.
struct Answers<'a> {
    bin: &'a Bin,
    qs: &'a [Vec<f32>],
    l2: bool,
    bytes: Vec<u8>,
    threads: usize,
    /// where each finished set is kept until the file is whole, and how many sets have been asked for
    parts: Option<std::path::PathBuf>,
    sets: usize,
}
impl<'a> Answers<'a> {
    fn new(bin: &'a Bin, qs: &'a [Vec<f32>], l2: bool, settle: usize) -> Self {
        let bytes = [settle as u32, qs.len() as u32]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        Answers {
            bin,
            qs,
            l2,
            bytes,
            threads: 0,
            parts: None,
            sets: 0,
        }
    }
    fn threads(mut self, threads: usize) -> Self {
        self.threads = threads;
        self
    }
    /// Keeps each set in `dir` as it is finished, and takes those that a stopped `gen` of the same `key` left there.
    fn keep_parts(&mut self, dir: &str, key: &serde_json::Value) -> Res<()> {
        let dir = std::path::PathBuf::from(dir);
        let held = std::fs::read_to_string(dir.join("key.json")).ok();
        if held.as_deref() != Some(key.to_string().as_str()) {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join("key.json"), key.to_string())?;
        }
        self.parts = Some(dir);
        Ok(())
    }
    fn add(&mut self, live: &HashMap<u32, usize>) -> Res<()> {
        let set = self.sets;
        self.sets += 1;
        let part = self.parts.as_ref().map(|d| d.join(set.to_string()));
        let len = self.qs.len() * K * 4;
        if let Some(b) = part.as_ref().and_then(|p| std::fs::read(p).ok())
            && b.len() == len
        {
            self.bytes.extend(b);
            return Ok(());
        }
        let t = std::time::Instant::now();
        let answers = match self.threads {
            0 => exact(self.bin, self.qs, live, self.l2),
            n => exact_streamed(self.bin, self.qs, live, self.l2, n),
        };
        let at = self.bytes.len();
        for q in answers {
            for i in 0..K {
                self.bytes
                    .extend(q.get(i).copied().unwrap_or(0).to_le_bytes());
            }
        }
        if let Some(p) = part {
            let tmp = p.with_extension("tmp");
            std::fs::write(&tmp, &self.bytes[at..])?;
            std::fs::rename(&tmp, &p)?;
        }
        eprintln!(
            "exact answers, set {set}: {} live rows in {:.1}s",
            live.len(),
            t.elapsed().as_secs_f64()
        );
        Ok(())
    }
    fn write(self, out: &str) -> Res<()> {
        Ok(std::fs::write(out, self.bytes)?)
    }
}

/// `settle_ops` and the answers of a file of [`Answers`].
pub fn read_answers(path: &str) -> Res<(usize, Vec<Vec<Vec<u32>>>)> {
    let b = std::fs::read(path)?;
    let ids: Vec<u32> = b
        .as_chunks::<4>()
        .0
        .iter()
        .map(|x| u32::from_le_bytes(*x))
        .collect();
    let [settle, scored, body @ ..] = ids.as_slice() else {
        return Err("an empty truth file".into());
    };
    let scored = *scored as usize;
    if scored == 0 || !body.len().is_multiple_of(scored * K) {
        return Err("not a truth file of this harness".into());
    }
    Ok((
        *settle as usize,
        body.chunks(scored * K)
            .map(|c| c.chunks(K).map(<[u32]>::to_vec).collect())
            .collect(),
    ))
}

/// `slice`: rows of a big-ann file, `--ranges first:count,first:count,...` in that order, as a new file. The main runs read rows from far
/// into the pool and their own query ranges this way, and nothing else has to know.
pub fn slice_cmd(a: &Args) -> Res<()> {
    let bin = Bin::open(&a.req("in")?)?;
    let mut ranges = Vec::new();
    for r in a.req("ranges")?.split(',') {
        let (first, count) = r.split_once(':').ok_or("--ranges first:count,...")?;
        ranges.push((first.parse::<usize>()?, count.parse::<usize>()?));
    }
    let total: usize = ranges.iter().map(|r| r.1).sum();
    let out = a.req("out")?;
    let mut w = std::io::BufWriter::new(std::fs::File::create(&out)?);
    w.write_all(&(total as u32).to_le_bytes())?;
    w.write_all(&(bin.d as u32).to_le_bytes())?;
    for (first, count) in ranges {
        for i in first..first + count {
            w.write_all(&bin.bytes(i))?;
        }
    }
    w.flush()?;
    Ok(())
}
