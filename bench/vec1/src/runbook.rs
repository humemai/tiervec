//! The churn runbook of humemai/tiervec#632: the generator of the removed Java `Runbook` (java-final branch, commit a178fa60^) ported to Rust,
//! and a reader that indexes a runbook file for the replay. The bytes written are those of the Java writer for the same parameters:
//! `write_runbook` called with the Java defaults of `AgentMemoryTimed --write-runbook` gives the same file (the test `java_bytes` pins the
//! SHA-256 of one small file that the Java program wrote; the kit README names the larger comparisons).
//!
//! The file (format 2, big-endian): magic `TVMR`, format, seed, dim, rows, collections, turnover, clusters, searchesPerWrite, checkpoints,
//! queries, maxBatch, latent; then per collection the number of operations and the operations. An operation is a byte (CREATE 0, UPDATE 1,
//! DELETE 2, REUSE 3, BATCH 4, SEARCH 5, CHECKPOINT 6) and its payload: a write has an i64 id and, unless it is a delete, `dim` f32; a batch
//! has an i32 count and writes; a search has `dim` f32; a checkpoint has an i32 count and that many vectors. Only format 2 is written (no
//! filtered searches, restarts or kills), and one collection.

use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::rc::Rc;

pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

const MAGIC: i32 = 0x54564D52;
const FORMAT: i32 = 2;
const BATCH_START: f64 = 0.04;
const SPREAD: f64 = 0.8;
const QUERY_NOISE: f64 = 0.3;
pub const CREATE: u8 = 0;
pub const UPDATE: u8 = 1;
pub const DELETE: u8 = 2;
pub const REUSE: u8 = 3;
pub const BATCH: u8 = 4;
pub const SEARCH: u8 = 5;
pub const CHECKPOINT: u8 = 6;

// ---- java.util.SplittableRandom (JDK 17 and later) ----

pub struct Rng {
    seed: u64,
}
const GAMMA: u64 = 0x9e37_79b9_7f4a_7c15;
impl Rng {
    pub fn new(seed: i64) -> Rng {
        Rng { seed: seed as u64 }
    }
    fn next_seed(&mut self) -> u64 {
        self.seed = self.seed.wrapping_add(GAMMA);
        self.seed
    }
    fn mix64(mut z: u64) -> u64 {
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn mix32(mut z: u64) -> i32 {
        z = (z ^ (z >> 33)).wrapping_mul(0x62a9_d9ed_7997_05f5);
        (((z ^ (z >> 28)).wrapping_mul(0xcb24_d0a5_c88c_35b3)) >> 32) as i32
    }
    pub fn next_long(&mut self) -> i64 {
        let s = self.next_seed();
        Rng::mix64(s) as i64
    }
    pub fn next_int(&mut self) -> i32 {
        let s = self.next_seed();
        Rng::mix32(s)
    }
    /// `nextInt(bound)` of `RandomSupport.boundedNextInt`
    pub fn below(&mut self, bound: i32) -> i32 {
        assert!(bound > 0);
        let mut r = self.next_int();
        let m = bound - 1;
        if bound & m == 0 {
            r &= m;
        } else {
            let mut u = ((r as u32) >> 1) as i32;
            loop {
                r = u % bound;
                if u.wrapping_add(m).wrapping_sub(r) >= 0 {
                    break;
                }
                u = ((self.next_int() as u32) >> 1) as i32;
            }
        }
        r
    }
    pub fn next_double(&mut self) -> f64 {
        ((self.next_long() as u64) >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }
}

/// `Bench.mix`
pub fn mix(z: i64) -> i64 {
    let mut z = (z as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (z ^ (z >> 31)) as i64
}

/// `Bench.Gen.gauss`, with fdlibm's log and cos as `StrictMath` has them
fn gauss(r: &mut Rng) -> f64 {
    let u = 1.0 - r.next_double();
    let v = r.next_double();
    (-2.0 * libm::log(u)).sqrt() * libm::cos(2.0 * std::f64::consts::PI * v)
}

/// `Bench.Gen.norm`
fn norm(v: &mut [f32]) {
    let mut n = 0f64;
    for &x in v.iter() {
        n += x as f64 * x as f64;
    }
    let inv = (1.0 / n.sqrt()) as f32;
    for x in v.iter_mut() {
        *x *= inv;
    }
}

// ---- parameters ----

#[derive(Clone, Debug)]
pub struct Params {
    pub seed: i64,
    pub dim: i32,
    pub rows: i32,
    pub turnover: f64,
    pub clusters: i32,
    pub searches_per_write: f64,
    pub checkpoints: i32,
    pub queries: i32,
    pub max_batch: i32,
    pub latent: i32,
}
impl Params {
    fn retire(rows: i32) -> i32 {
        (rows / 10).max(4)
    }
    fn rounds(rows: i32, turnover: f64) -> i32 {
        ((turnover * rows as f64) / Self::retire(rows) as f64).ceil() as i32
    }
    pub fn validate(&self) -> Res<()> {
        let ok = self.dim >= 2
            && self.rows >= 4
            && self.turnover >= 0.0
            && self.turnover < 1000.0
            && self.clusters >= 2
            && self.searches_per_write >= 0.0
            && self.searches_per_write < 1000.0
            && self.checkpoints >= 1
            && self.queries >= 1
            && self.max_batch >= 0
            && self.latent >= 0
            && self.latent <= self.dim;
        if ok {
            Ok(())
        } else {
            Err("bad runbook parameters".into())
        }
    }
    pub fn describe(&self) -> String {
        // Java prints doubles with Double.toString: 0.1, 4.0, 0.125, 3.0
        let d = |x: f64| {
            if x.fract() == 0.0 {
                format!("{x:.1}")
            } else {
                format!("{x}")
            }
        };
        format!(
            "seed={} dim={} rows={} collections=1 turnover={} clusters={} searchesPerWrite={} checkpoints={} queries={} maxBatch={} latent={}",
            self.seed,
            self.dim,
            self.rows,
            d(self.turnover),
            self.clusters,
            d(self.searches_per_write),
            self.checkpoints,
            self.queries,
            self.max_batch,
            self.latent
        )
    }
}

// ---- the pool of real vectors (RealPool), by cluster; a vector is its row number in pool.f32 ----

pub const POOL_DIM: usize = 768;
pub const POOL_CLUSTERS: usize = 8;
const FILTERED: usize = 25;

pub struct Pool {
    free: Vec<Vec<u32>>,
    queries: Vec<Vec<u32>>,
    pub meta: String,
}
impl Pool {
    pub fn open(dir: &Path, seed: i64, held: usize) -> Res<Pool> {
        let meta_text = fs::read_to_string(dir.join("meta.properties"))?;
        let mut props: Vec<(String, String)> = meta_text
            .lines()
            .filter_map(|l| {
                l.split_once('=')
                    .map(|(k, v)| (k.to_string(), v.to_string()))
            })
            .collect();
        props.sort();
        let get = |k: &str| -> Res<usize> {
            Ok(props
                .iter()
                .find(|(a, _)| a == k)
                .ok_or(format!("meta.properties has no {k}"))?
                .1
                .trim()
                .parse()?)
        };
        let (count, dim, clusters) = (get("count")?, get("dim")?, get("clusters")?);
        if dim != POOL_DIM || clusters != POOL_CLUSTERS {
            return Err(format!(
                "the set needs {POOL_DIM} dimensions and {POOL_CLUSTERS} clusters"
            )
            .into());
        }
        let label = fs::read(dir.join("cluster.u8"))?;
        if label.len() != count {
            return Err(format!(
                "cluster.u8 has {} bytes, the set {count} vectors",
                label.len()
            )
            .into());
        }
        if fs::metadata(dir.join("pool.f32"))?.len() != (count * dim * 4) as u64 {
            return Err("pool.f32 has the wrong size".into());
        }
        let mut meta: String = props.iter().map(|(k, v)| format!("{k}={v} ")).collect();
        let mut of: Vec<Vec<u32>> = vec![Vec::new(); clusters];
        for (i, &l) in label.iter().enumerate() {
            if l as usize >= clusters {
                return Err(format!(
                    "cluster.u8 row {i} holds the label {l}, the set has {clusters} clusters"
                )
                .into());
            }
            of[l as usize].push(i as u32);
        }
        let (mut free, mut queries) = (Vec::new(), Vec::new());
        for (i, mine) in of.iter_mut().enumerate() {
            if mine.len() <= FILTERED + held {
                return Err(format!("cluster {i} has only {} vectors", mine.len()).into());
            }
            let mut r = Rng::new(18_000_000i64 + 1000 * seed + i as i64);
            for j in 0..FILTERED + held {
                let k = j + r.below((mine.len() - j) as i32) as usize;
                mine.swap(j, k);
            }
            queries.push(mine[FILTERED..FILTERED + held].to_vec());
            let rest = mine[FILTERED + held..].to_vec();
            meta.push_str(&format!("pool{i}={} ", rest.len()));
            free.push(rest);
        }
        meta.push_str(&format!(
            "filteredPerCluster={FILTERED} heldPerCluster={held}"
        ));
        Ok(Pool {
            free,
            queries,
            meta,
        })
    }
    fn take(&mut self, c: usize, r: &mut Rng) -> Res<u32> {
        let mine = &mut self.free[c];
        if mine.is_empty() {
            return Err(format!("the pool of cluster {c} is empty").into());
        }
        let i = r.below(mine.len() as i32) as usize;
        let v = mine[i];
        let last = mine.pop().unwrap();
        if i < mine.len() {
            mine[i] = last;
        }
        Ok(v)
    }
    fn give(&mut self, c: usize, v: u32) {
        self.free[c].push(v);
    }
    fn query(&self, c: usize, r: &mut Rng) -> u32 {
        let q = &self.queries[c];
        q[r.below(q.len() as i32) as usize]
    }
}

// ---- operations, written as they are made ----

#[derive(Clone)]
enum V {
    Pool(u32),
    Own(Rc<Vec<f32>>),
}
enum Op {
    Write(u8, i64, Option<V>),
    Batch(Vec<Op>),
    Search(V),
    Checkpoint(Vec<V>),
}

struct Sink {
    w: BufWriter<File>,
    pool: Option<File>,
    buf: Vec<u8>,
    n: i32,
}
impl Sink {
    fn vector(&mut self, v: &V) -> Res<()> {
        match v {
            V::Pool(i) => {
                let pool = self.pool.as_ref().ok_or("a pool vector without a pool")?;
                let off = *i as u64 * self.buf.len() as u64;
                pool.read_exact_at(&mut self.buf, off)?;
                // pool.f32 is little endian, the runbook big endian
                for c in self.buf.chunks_exact_mut(4) {
                    c.reverse();
                }
                self.w.write_all(&self.buf)?;
            }
            V::Own(x) => {
                for f in x.iter() {
                    self.w.write_all(&f.to_be_bytes())?;
                }
            }
        }
        Ok(())
    }
    fn op(&mut self, op: &Op) -> Res<()> {
        match op {
            Op::Write(kind, id, v) => {
                self.w.write_all(&[*kind])?;
                self.w.write_all(&id.to_be_bytes())?;
                if let Some(v) = v {
                    self.vector(v)?;
                }
            }
            Op::Batch(ws) => {
                self.w.write_all(&[BATCH])?;
                self.w.write_all(&(ws.len() as i32).to_be_bytes())?;
                for w in ws {
                    self.op(w)?;
                }
            }
            Op::Search(v) => {
                self.w.write_all(&[SEARCH])?;
                self.vector(v)?;
            }
            Op::Checkpoint(qs) => {
                self.w.write_all(&[CHECKPOINT])?;
                self.w.write_all(&(qs.len() as i32).to_be_bytes())?;
                for q in qs {
                    self.vector(q)?;
                }
            }
        }
        Ok(())
    }
    fn top(&mut self, op: &Op) -> Res<()> {
        self.n += 1;
        self.op(op)
    }
}

#[derive(Clone)]
struct Row {
    cluster: usize,
    v: V,
}

/// the live rows in the order in which their ids were added (an updated id keeps its place, a reused id moves to the end)
#[derive(Default)]
struct Live {
    map: HashMap<i64, (usize, Row)>,
    order: Vec<i64>,
    dead: usize,
}
impl Live {
    fn put(&mut self, id: i64, row: Row) -> Option<Row> {
        if let Some(e) = self.map.get_mut(&id) {
            return Some(std::mem::replace(&mut e.1, row));
        }
        self.map.insert(id, (self.order.len(), row));
        self.order.push(id);
        None
    }
    fn remove(&mut self, id: i64) -> Option<Row> {
        let (pos, row) = self.map.remove(&id)?;
        self.order[pos] = 0;
        self.dead += 1;
        if self.dead > 1024 && self.dead * 2 > self.order.len() {
            let kept: Vec<i64> = self.order.iter().copied().filter(|&i| i != 0).collect();
            for (p, i) in kept.iter().enumerate() {
                self.map.get_mut(i).unwrap().0 = p;
            }
            self.order = kept;
            self.dead = 0;
        }
        Some(row)
    }
    fn iter(&self) -> impl Iterator<Item = (i64, &Row)> {
        self.order
            .iter()
            .filter(|&&i| i != 0)
            .map(|&i| (i, &self.map[&i].1))
    }
}

#[derive(Clone, Copy)]
struct Planned {
    kind: u8,
    id: i64,
}

struct Generator {
    p: Params,
    r: Rng,
    centres: Vec<Vec<f32>>,
    directions: Option<Vec<Vec<f32>>>,
    pool: Option<Pool>,
    live: Live,
    ids: Vec<i64>,
    at: HashMap<i64, usize>,
    next_id: i64,
    owed: f64,
    sink: Sink,
    /// operations before the first checkpoint, checkpoints not counted
    load_ops: i32,
    checkpoints: i32,
}

impl Generator {
    fn random_unit(&mut self, n: usize) -> Vec<Vec<f32>> {
        let dim = self.p.dim as usize;
        let mut all = vec![vec![0f32; dim]; n];
        for v in all.iter_mut() {
            for x in v.iter_mut() {
                *x = gauss(&mut self.r) as f32;
            }
            norm(v);
        }
        all
    }

    fn near(&mut self, v: &[f32], noise: f64) -> Vec<f32> {
        let scale = (noise / (v.len() as f64).sqrt()) as f32;
        let mut w = vec![0f32; v.len()];
        for i in 0..v.len() {
            w[i] = v[i] + scale * gauss(&mut self.r) as f32;
        }
        norm(&mut w);
        w
    }

    fn draw(&mut self, cluster: usize) -> Vec<f32> {
        match self.directions.take() {
            None => {
                let c = self.centres[cluster].clone();
                self.near(&c, SPREAD)
            }
            Some(dirs) => {
                let scale = (SPREAD / (dirs.len() as f64).sqrt()) as f32;
                let mut w = self.centres[cluster].clone();
                for d in &dirs {
                    let g = scale * gauss(&mut self.r) as f32;
                    for i in 0..w.len() {
                        w[i] += g * d[i];
                    }
                }
                norm(&mut w);
                self.directions = Some(dirs);
                w
            }
        }
    }

    fn put(&mut self, kind: u8, id: i64, cluster: usize) -> Res<Op> {
        let v = match self.pool.as_mut() {
            None => V::Own(Rc::new(self.draw(cluster))),
            Some(pool) => V::Pool(pool.take(cluster, &mut self.r)?),
        };
        let old = self.live.put(
            id,
            Row {
                cluster,
                v: v.clone(),
            },
        );
        match old {
            None => {
                self.at.insert(id, self.ids.len());
                self.ids.push(id);
            }
            Some(old) => {
                if let (Some(pool), V::Pool(i)) = (self.pool.as_mut(), &old.v) {
                    pool.give(old.cluster, *i);
                }
            }
        }
        Ok(Op::Write(kind, id, Some(v)))
    }

    fn remove(&mut self, id: i64) {
        let old = self.live.remove(id).expect("remove of a live id");
        if let (Some(pool), V::Pool(i)) = (self.pool.as_mut(), &old.v) {
            pool.give(old.cluster, *i);
        }
        let i = self.at.remove(&id).unwrap();
        let last = self.ids.pop().unwrap();
        if last != id {
            self.ids[i] = last;
            self.at.insert(last, i);
        }
    }

    fn pick_other(&mut self, chosen: &mut HashSet<i64>) -> i64 {
        loop {
            let id = self.ids[self.r.below(self.ids.len() as i32) as usize];
            if chosen.insert(id) {
                return id;
            }
        }
    }

    fn query(&mut self) -> V {
        let id = self.ids[self.r.below(self.ids.len() as i32) as usize];
        let row = self.live.map[&id].1.clone();
        if let Some(pool) = self.pool.as_ref() {
            return V::Pool(pool.query(row.cluster, &mut self.r));
        }
        if self.p.latent == 0 {
            let V::Own(x) = &row.v else { unreachable!() };
            V::Own(Rc::new(self.near(x, QUERY_NOISE)))
        } else {
            V::Own(Rc::new(self.draw(row.cluster)))
        }
    }

    fn searches(&mut self, written: usize) -> Res<()> {
        self.owed += written as f64 * self.p.searches_per_write;
        while self.owed >= 1.0 {
            self.owed -= 1.0;
            if !self.ids.is_empty() {
                let q = self.query();
                self.sink.top(&Op::Search(q))?;
            }
        }
        Ok(())
    }

    fn checkpoint(&mut self) -> Res<()> {
        let mut qs = Vec::new();
        for _ in 0..self.p.queries {
            qs.push(self.query());
        }
        if self.load_ops == 0 {
            self.load_ops = self.sink.n;
        }
        self.checkpoints += 1;
        self.sink.top(&Op::Checkpoint(qs))
    }

    fn emit(&mut self, x: Planned, grows: usize) -> Res<Op> {
        let id = if x.kind == CREATE {
            let i = self.next_id;
            self.next_id += 1;
            i
        } else {
            x.id
        };
        if x.kind == DELETE {
            self.remove(id);
            return Ok(Op::Write(DELETE, id, None));
        }
        self.put(x.kind, id, grows)
    }

    fn run(&mut self) -> Res<()> {
        let half = (self.p.clusters / 2).max(1);
        for _ in 0..self.p.rows {
            let cluster = self.r.below(half) as usize;
            let id = self.next_id;
            self.next_id += 1;
            let op = self.put(CREATE, id, cluster)?;
            self.sink.top(&op)?;
            self.searches(1)?;
        }
        self.checkpoint()?;
        let retire = Params::retire(self.p.rows);
        let rounds = Params::rounds(self.p.rows, self.p.turnover);
        let points = self.p.checkpoints.min(rounds);
        let clusters = self.p.clusters;
        for round in 0..rounds {
            self.round(
                retire,
                ((half + round) % clusters) as usize,
                (round % clusters) as usize,
            )?;
            if ((round as i64 + 1) * points as i64) / rounds as i64
                > (round as i64 * points as i64) / rounds as i64
            {
                self.checkpoint()?;
            }
        }
        Ok(())
    }

    fn round(&mut self, retire: i32, grows: usize, shrinks: usize) -> Res<()> {
        let expire = ((retire * 3) / 10) as usize;
        let drop_n = ((retire * 3) / 10) as usize;
        let update = ((retire * 3) / 10) as usize;
        let reuse = retire as usize - expire - drop_n - update;
        let mut chosen: HashSet<i64> = HashSet::new();
        let mut plan: Vec<Planned> = Vec::new();
        for (id, _) in self.live.iter() {
            if chosen.len() == expire {
                break;
            }
            chosen.insert(id);
            plan.push(Planned { kind: DELETE, id });
        }
        let mut of_cluster: Vec<i64> = self
            .live
            .iter()
            .filter(|(id, row)| row.cluster == shrinks && !chosen.contains(id))
            .map(|(id, _)| id)
            .collect();
        for i in 0..drop_n {
            let id;
            if i < of_cluster.len() {
                let j = i + self.r.below((of_cluster.len() - i) as i32) as usize;
                of_cluster.swap(i, j);
                id = of_cluster[i];
                chosen.insert(id);
            } else {
                id = self.pick_other(&mut chosen);
            }
            plan.push(Planned { kind: DELETE, id });
        }
        for _ in 0..update {
            let id = self.pick_other(&mut chosen);
            plan.push(Planned { kind: UPDATE, id });
        }
        for _ in 0..reuse {
            let id = self.pick_other(&mut chosen);
            plan.push(Planned { kind: REUSE, id });
            plan.push(Planned { kind: REUSE, id });
        }
        for _ in 0..expire + drop_n {
            plan.push(Planned {
                kind: CREATE,
                id: 0,
            });
        }
        for i in (1..plan.len()).rev() {
            let j = self.r.below(i as i32 + 1) as usize;
            plan.swap(i, j);
        }
        let mut deleted_for_reuse: HashSet<i64> = HashSet::new();
        for x in plan.iter_mut() {
            if x.kind == REUSE && deleted_for_reuse.insert(x.id) {
                x.kind = DELETE;
            }
        }
        let mut i = 0;
        while i < plan.len() {
            if self.p.max_batch > 0 && self.r.next_double() < BATCH_START {
                let length = 1 + self.r.below(self.p.max_batch) as usize;
                let mut batch: Vec<Op> = Vec::new();
                let mut in_batch: HashSet<i64> = HashSet::new();
                while batch.len() < length && i < plan.len() {
                    let x = plan[i];
                    if x.kind != CREATE && !in_batch.insert(x.id) {
                        break;
                    }
                    let op = self.emit(x, grows)?;
                    batch.push(op);
                    i += 1;
                }
                let n = batch.len();
                self.sink.top(&Op::Batch(batch))?;
                self.searches(n)?;
            } else {
                let op = self.emit(plan[i], grows)?;
                self.sink.top(&op)?;
                i += 1;
                self.searches(1)?;
            }
        }
        Ok(())
    }
}

/// Writes the runbook of `p` to `file` (one collection; `pool` for the vectors of a real set, otherwise generated ones) and returns its SHA-256.
/// Returns the SHA-256, the pool's description, and the operations after the first checkpoint (the load).
pub fn write_runbook(
    p: &Params,
    pool_dir: Option<&Path>,
    file: &Path,
    min_window_ops: i32,
) -> Res<(String, String, i32)> {
    p.validate()?;
    if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let pool = match pool_dir {
        Some(d) => {
            if p.dim as usize != POOL_DIM || p.clusters as usize != POOL_CLUSTERS {
                return Err("a pool needs dim 768 and 8 clusters".into());
            }
            Some(Pool::open(d, p.seed, 2000)?)
        }
        None => None,
    };
    let meta = pool.as_ref().map(|x| x.meta.clone()).unwrap_or_default();
    let dim = p.dim as usize;
    // written beside the requested name and renamed when whole: a failure leaves an earlier runbook alone
    let tmp = file.with_extension("rb.tmp");
    let mut f = File::create(&tmp)?;
    // header, and the count of operations after it (patched at the end)
    let mut hdr: Vec<u8> = Vec::new();
    hdr.extend(MAGIC.to_be_bytes());
    hdr.extend(FORMAT.to_be_bytes());
    hdr.extend(p.seed.to_be_bytes());
    hdr.extend(p.dim.to_be_bytes());
    hdr.extend(p.rows.to_be_bytes());
    hdr.extend(1i32.to_be_bytes());
    hdr.extend(p.turnover.to_be_bytes());
    hdr.extend(p.clusters.to_be_bytes());
    hdr.extend(p.searches_per_write.to_be_bytes());
    hdr.extend(p.checkpoints.to_be_bytes());
    hdr.extend(p.queries.to_be_bytes());
    hdr.extend(p.max_batch.to_be_bytes());
    hdr.extend(p.latent.to_be_bytes());
    hdr.extend(0i32.to_be_bytes());
    f.write_all(&hdr)?;
    let count_at = hdr.len() as u64 - 4;
    let mut g = Generator {
        p: p.clone(),
        r: Rng::new(mix(mix(p.seed).wrapping_add(0))),
        centres: Vec::new(),
        directions: None,
        pool,
        live: Live::default(),
        ids: Vec::new(),
        at: HashMap::new(),
        next_id: 1,
        owed: 0.0,
        load_ops: 0,
        checkpoints: 0,
        sink: Sink {
            w: BufWriter::with_capacity(1 << 20, f.try_clone()?),
            pool: match pool_dir {
                Some(d) => Some(File::open(d.join("pool.f32"))?),
                None => None,
            },
            buf: vec![0u8; dim * 4],
            n: 0,
        },
    };
    if g.pool.is_none() {
        g.centres = g.random_unit(p.clusters as usize);
        if p.latent > 0 && p.latent < p.dim {
            g.directions = Some(g.random_unit(p.latent as usize));
        }
    }
    g.run()?;
    g.sink.w.flush()?;
    let n = g.sink.n;
    let after_load = n - g.load_ops - g.checkpoints;
    drop(g);
    f.seek(SeekFrom::Start(count_at))?;
    f.write_all(&n.to_be_bytes())?;
    f.sync_all()?;
    drop(f);
    if after_load < min_window_ops {
        let _ = fs::remove_file(&tmp);
        return Err(format!("the runbook has {after_load} operations after the load and the window needs {min_window_ops}: raise --turnover (nothing written)").into());
    }
    let sha = sha256_file(&tmp)?;
    fs::rename(&tmp, file)?;
    Ok((sha, meta, after_load))
}

pub fn sha256_file(path: &Path) -> Res<String> {
    let mut h = Sha256::new();
    let mut f = File::open(path)?;
    let mut buf = vec![0u8; 1 << 22];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

// ---- reading a runbook file for the replay ----

/// One write inside an operation: kind, id, offset of its vector in the file (None for a delete).
#[derive(Clone, Copy)]
pub struct W {
    pub kind: u8,
    pub id: i64,
    pub off: Option<u64>,
}
pub enum RbOp {
    Search(u64),
    Write(Vec<W>),
}

/// The runbook as the replay needs it: the writes of the load, the operations of the window, the offsets of every search (load included, for
/// the scored queries), and the live rows at the end of the window. The searches of the load are counted and not kept as operations.
pub struct Runbook {
    pub dim: usize,
    pub load_ops: usize,
    pub load: Vec<W>,
    pub window: Vec<RbOp>,
    pub searches: Vec<u64>,
    pub live: HashMap<i64, u64>,
    pub max_id: i64,
    file: File,
}

fn rd<const N: usize>(f: &mut impl Read) -> Res<[u8; N]> {
    let mut b = [0u8; N];
    f.read_exact(&mut b)?;
    Ok(b)
}

impl Runbook {
    /// Reads the file up to the end of the window (`window_ops` operations after the load, 0 for the whole file).
    pub fn open(path: &Path, window_ops: usize) -> Res<Runbook> {
        let file = File::open(path)?;
        let file_len = file.metadata()?.len();
        let mut f = std::io::BufReader::with_capacity(1 << 20, file.try_clone()?);
        if i32::from_be_bytes(rd(&mut f)?) != MAGIC || i32::from_be_bytes(rd(&mut f)?) != FORMAT {
            return Err(format!("{} is not a runbook of format 2", path.display()).into());
        }
        let _seed = i64::from_be_bytes(rd(&mut f)?);
        let dim = i32::from_be_bytes(rd(&mut f)?) as usize;
        let _rows = i32::from_be_bytes(rd(&mut f)?);
        let collections = i32::from_be_bytes(rd(&mut f)?);
        if collections != 1 {
            return Err("this harness replays one collection".into());
        }
        let _ = rd::<8>(&mut f)?; // turnover
        let _ = rd::<4>(&mut f)?; // clusters
        let _ = rd::<8>(&mut f)?; // searchesPerWrite
        let _ = rd::<16>(&mut f)?; // checkpoints, queries, maxBatch, latent
        let total = i32::from_be_bytes(rd(&mut f)?) as usize;
        let vb = (dim * 4) as u64;
        let mut pos: u64 = 4 + 4 + 8 + 4 + 4 + 4 + 8 + 4 + 8 + 16 + 4;
        let mut rb = Runbook {
            dim,
            load_ops: usize::MAX,
            load: Vec::new(),
            window: Vec::new(),
            searches: Vec::new(),
            live: HashMap::new(),
            max_id: 0,
            file,
        };
        let mut n_ops = 0usize; // operations so far, searches of the load included, checkpoints not
        let mut end = usize::MAX;
        let flen = file_len;
        // every skipped payload must lie inside the file: a truncated runbook is an error, not a short replay
        let skip = |f: &mut std::io::BufReader<File>, n: u64, pos: &mut u64| -> Res<()> {
            let to = pos
                .checked_add(n)
                .filter(|&t| t <= flen)
                .ok_or("a record of the runbook ends past the end of the file")?;
            f.seek_relative(n as i64)?;
            *pos = to;
            Ok(())
        };
        let check_id = |id: i64| -> Res<()> {
            if id >= 1 {
                Ok(())
            } else {
                Err(format!("a write names the id {id}: the replay needs ids of 1 or more").into())
            }
        };
        for _ in 0..total {
            let kind = rd::<1>(&mut f)?[0];
            pos += 1;
            let in_load = rb.load_ops == usize::MAX;
            let one = |rb: &mut Runbook, w: Vec<W>, n_ops: usize| {
                for x in &w {
                    rb.max_id = rb.max_id.max(x.id);
                    match (x.kind, x.off) {
                        (DELETE, _) => {
                            rb.live.remove(&x.id);
                        }
                        (_, Some(o)) => {
                            rb.live.insert(x.id, o);
                        }
                        _ => {}
                    }
                }
                if in_load {
                    rb.load.extend(w);
                } else {
                    rb.window.push(RbOp::Write(w));
                }
                let _ = n_ops;
            };
            match kind {
                CREATE | UPDATE | REUSE => {
                    let id = i64::from_be_bytes(rd(&mut f)?);
                    check_id(id)?;
                    pos += 8;
                    let w = vec![W {
                        kind,
                        id,
                        off: Some(pos),
                    }];
                    skip(&mut f, vb, &mut pos)?;
                    one(&mut rb, w, n_ops);
                    n_ops += 1;
                }
                DELETE => {
                    let id = i64::from_be_bytes(rd(&mut f)?);
                    check_id(id)?;
                    pos += 8;
                    one(
                        &mut rb,
                        vec![W {
                            kind,
                            id,
                            off: None,
                        }],
                        n_ops,
                    );
                    n_ops += 1;
                }
                BATCH => {
                    let m = i32::from_be_bytes(rd(&mut f)?);
                    if m < 0 {
                        return Err("a batch with a negative count".into());
                    }
                    pos += 4;
                    let mut ws = Vec::new();
                    for _ in 0..m {
                        let k2 = rd::<1>(&mut f)?[0];
                        if k2 > REUSE {
                            return Err(format!(
                                "operation {k2} inside a batch: only writes are allowed"
                            )
                            .into());
                        }
                        let id = i64::from_be_bytes(rd(&mut f)?);
                        check_id(id)?;
                        pos += 9;
                        if k2 == DELETE {
                            ws.push(W {
                                kind: k2,
                                id,
                                off: None,
                            });
                        } else {
                            ws.push(W {
                                kind: k2,
                                id,
                                off: Some(pos),
                            });
                            skip(&mut f, vb, &mut pos)?;
                        }
                    }
                    one(&mut rb, ws, n_ops);
                    n_ops += 1;
                }
                SEARCH => {
                    rb.searches.push(pos);
                    if !in_load {
                        rb.window.push(RbOp::Search(pos));
                    }
                    skip(&mut f, vb, &mut pos)?;
                    n_ops += 1;
                }
                CHECKPOINT => {
                    if in_load {
                        rb.load_ops = n_ops;
                        end = if window_ops == 0 {
                            usize::MAX
                        } else {
                            n_ops + window_ops
                        };
                    }
                    let m = i32::from_be_bytes(rd(&mut f)?);
                    if m < 0 {
                        return Err("a checkpoint with a negative count".into());
                    }
                    pos += 4;
                    skip(&mut f, m as u64 * vb, &mut pos)?;
                }
                other => return Err(format!("unknown operation {other}").into()),
            }
            if n_ops >= end {
                break;
            }
        }
        if rb.load_ops == usize::MAX {
            rb.load_ops = n_ops;
        }
        Ok(rb)
    }

    /// a vector as f32 (little endian in memory)
    pub fn vec(&self, off: u64, out: &mut [f32]) -> Res<()> {
        let mut b = vec![0u8; self.dim * 4];
        self.file.read_exact_at(&mut b, off)?;
        for (x, c) in out.iter_mut().zip(b.chunks_exact(4)) {
            *x = f32::from_be_bytes(c.try_into().unwrap());
        }
        Ok(())
    }
    /// the bytes of a vector as stored in the runbook (big endian), for tests
    pub fn vec_vec(&self, off: u64) -> Res<Vec<f32>> {
        let mut v = vec![0f32; self.dim];
        self.vec(off, &mut v)?;
        Ok(v)
    }
    pub fn n_ops(&self) -> usize {
        self.load_ops + self.window.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file that the Java `AgentMemoryTimed --write-runbook` wrote on 2026-12-18 with `--rows 500 --dim 16 --mix read --seed 7 --turnover 0.3`
    /// (read mix: 4 searches per written row; 16 clusters of generated data, latent 0) has this SHA-256.
    #[test]
    fn java_bytes() {
        let p = Params {
            seed: 7,
            dim: 16,
            rows: 500,
            turnover: 0.3,
            clusters: 16,
            searches_per_write: 4.0,
            checkpoints: 10,
            queries: 50,
            max_batch: 50,
            latent: 0,
        };
        let dir = std::env::temp_dir().join(format!("rb-test-{}", std::process::id()));
        let file = dir.join("java.rb");
        let (sha, _, _) = write_runbook(&p, None, &file, 0).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(
            sha,
            "5e3349f79795d516ea767ce98bf015d42dc9a3b7120e2c12748a27f64626f119"
        );
    }

    #[test]
    fn rng_range() {
        let mut r = Rng::new(1);
        for b in [1, 2, 3, 7, 8, 1000, 99_999] {
            for _ in 0..1000 {
                let x = r.below(b);
                assert!((0..b).contains(&x));
            }
        }
        let d = r.next_double();
        assert!((0.0..1.0).contains(&d));
    }
}
