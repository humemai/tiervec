//! A state is a folder with `db.sqlite` (and for dkm `db.sqlite.dkindex`), `meta.json`, and `changes.json`: the rows changed since the
//! index was built. Made by `load`, then `backlog`; `check` compares its answers with exact search.
use crate::arms::{self, EFFORTS, Engine, Kind};
use crate::{Args, Res, line};
use bakeoff_stream::data::{Bin, K, NCK, Op, Workload, exact, read_queries};
use diskann3_memory_proto::Apply;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// the recall on the tuning queries (0..100) that the effort has to reach, as in kit-sqlmem
pub const TARGET: f64 = 0.97;

pub struct State {
    pub kind: Kind,
    pub db: PathBuf,
    pub n: usize,
    pub effort: usize,
    /// ids and pool indexes of the rows added, (id, new pool index) updated, (id, old pool index) deleted
    pub added: Vec<(u32, usize)>,
    pub updated: Vec<(u32, usize)>,
    pub deleted: Vec<(u32, usize)>,
}

fn pairs(v: &Value) -> Vec<(u32, usize)> {
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|p| {
                    (
                        p[0].as_u64().unwrap() as u32,
                        p[1].as_u64().unwrap() as usize,
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

impl State {
    pub fn read(dir: &str) -> Res<State> {
        let d = Path::new(dir);
        let m: Value = serde_json::from_slice(&std::fs::read(d.join("meta.json"))?)?;
        let c: Value = std::fs::read(d.join("changes.json"))
            .ok()
            .map(|b| serde_json::from_slice(&b))
            .transpose()?
            .unwrap_or_default();
        Ok(State {
            kind: Kind::parse(m["arm"].as_str().ok_or("meta.json: arm")?),
            db: d.join("db.sqlite"),
            n: m["n"].as_u64().ok_or("meta.json: n")? as usize,
            effort: m["effort"].as_u64().ok_or("meta.json: effort")? as usize,
            added: pairs(&c["added"]),
            updated: pairs(&c["updated"]),
            deleted: pairs(&c["deleted"]),
        })
    }
    /// id -> pool index of the live rows
    pub fn live(&self) -> HashMap<u32, usize> {
        let mut m: HashMap<u32, usize> = (0..self.n).map(|i| (i as u32 + 1, i)).collect();
        m.extend(self.added.iter().copied());
        m.extend(self.updated.iter().copied());
        for (id, _) in &self.deleted {
            m.remove(id);
        }
        m
    }
}

/// The mean share of the exact top 10 that the answers hold.
pub fn recall(got: &[Vec<u32>], truth: &[Vec<u32>]) -> f64 {
    let hit: usize = got
        .iter()
        .zip(truth)
        .map(|(g, t)| t.iter().filter(|x| g.contains(x)).count())
        .sum();
    hit as f64 / (truth.len() * K) as f64
}

/// `load --arm A --n N --dir D --pool P --queries Q`: a new state of the first N pool rows (ids from 1), and the effort: the least of the
/// grid with recall@10 of at least 0.97 on the 100 tuning queries, else the least within 0.002 of the best.
pub fn load_cmd(a: &Args) -> Res<()> {
    let kind = Kind::parse(&a.req("arm"));
    let n: usize = a.num("n", None);
    let dir = PathBuf::from(a.req("dir"));
    std::fs::create_dir_all(&dir)?;
    let db = dir.join("db.sqlite");
    for f in arms::files(&db) {
        std::fs::remove_file(f)?;
    }
    let bin = Bin::open(&a.req("pool"))?;
    let rows: Vec<(u32, usize)> = (0..n).map(|i| (i as u32 + 1, i)).collect();
    let (load_s, build_s) = arms::load(kind, &db, &bin, &rows)?;
    let load_peak = bakeoff_stream::proc::status("VmHWM:") / 1024;

    let qs = read_queries(&a.req("queries"), NCK)?;
    let truth = exact(&bin, &qs, &rows.iter().copied().collect(), false);
    let c = arms::open_db(kind, &db)?;
    let mut e = Engine::open(kind, &c, &db, bin.d, Apply::Manual)?;
    let mut tried: Vec<(usize, f64)> = Vec::new();
    // vec1's flat scan has no effort
    let grid: &[usize] = if kind == Kind::Vec1 { &[0] } else { &EFFORTS };
    for &ef in grid {
        let got: Vec<Vec<u32>> = qs.iter().map(|q| e.search(&c, q, ef)).collect::<Res<_>>()?;
        tried.push((ef, recall(&got, &truth)));
        if tried.last().is_some_and(|t| t.1 >= TARGET) {
            break;
        }
    }
    let best = tried.iter().fold(0.0f64, |m, t| m.max(t.1));
    let want = TARGET.min(best - 0.002);
    let &(effort, rec) = tried.iter().find(|t| t.1 >= want).ok_or("no effort")?;
    drop(e);
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    drop(c);
    let bytes: u64 = arms::files(&db)
        .iter()
        .map(|f| std::fs::metadata(f).map_or(0, |m| m.len()))
        .sum();
    let meta = json!({"t": "load", "arm": kind.name(), "n": n, "effort": effort, "recall": rec,
        "load_s": load_s, "build_s": build_s, "peak_mib": load_peak, "disk_mb": bytes / 1_000_000});
    std::fs::write(dir.join("meta.json"), meta.to_string())?;
    let _ = std::fs::remove_file(dir.join("changes.json"));
    line(&a.req("out"), meta)
}

pub fn copy_state(from: &Path, to: &Path) -> Res<()> {
    std::fs::create_dir_all(to)?;
    for f in std::fs::read_dir(to)? {
        std::fs::remove_file(f?.path())?;
    }
    for f in std::fs::read_dir(from)? {
        let f = f?;
        std::fs::copy(f.path(), to.join(f.file_name()))?;
    }
    Ok(())
}

fn rnd(s: &mut u64) -> u64 {
    *s = s.wrapping_add(0x9E3779B97F4A7C15);
    let mut z = *s;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
    z ^ (z >> 31)
}

/// `backlog --from D --dir E --pool P (--stream N | --new N)`: a copy of the state D with changes that no thread and no call has merged
/// into the index. `--stream N`: the first N writes of the stream of #723 (write mix: 50 percent add, 30 update, 20 delete). `--new N`:
/// N new rows, and N/10 old rows updated and N/10 deleted.
pub fn backlog_cmd(a: &Args) -> Res<()> {
    let (from, dir) = (a.req("from"), PathBuf::from(a.req("dir")));
    copy_state(Path::new(&from), &dir)?;
    let s = State::read(dir.to_str().ok_or("path")?)?;
    let n = s.n;
    let mut ops: Vec<Op> = Vec::new();
    if let Some(k) = a.get("stream") {
        let k: usize = k.parse()?;
        let mut w = Workload::new(1, n, 5000, "write");
        while ops.len() < k {
            match w.next_op() {
                Op::Search(_) => {}
                op => ops.push(op),
            }
        }
    } else {
        let k: usize = a.num("new", None);
        let mut seed = 7u64;
        let mut cursor = n;
        for i in 0..k {
            ops.push(Op::Add((n + 1 + i) as u32, cursor));
            cursor += 1;
        }
        let mut used = HashSet::new();
        while used.len() < 2 * (k / 10) {
            let id = 1 + (rnd(&mut seed) % n as u64) as u32;
            if used.insert(id) {
                if used.len() % 2 == 1 {
                    ops.push(Op::Update(id, cursor));
                    cursor += 1;
                } else {
                    ops.push(Op::Delete(id));
                }
            }
        }
    }
    let bin = Bin::open(&a.req("pool"))?;
    let c = arms::open_db(s.kind, &s.db)?;
    let (mut added, mut updated, mut deleted) = (HashMap::new(), HashMap::new(), Vec::new());
    let tx = c.unchecked_transaction()?;
    for op in &ops {
        match *op {
            Op::Add(id, pi) => {
                arms::write(&tx, arms::sql_add(s.kind), id, Some(&bin.bytes(pi)))?;
                added.insert(id, pi);
            }
            Op::Update(id, pi) => {
                arms::write(&tx, arms::sql_update(s.kind), id, Some(&bin.bytes(pi)))?;
                if let Some(v) = added.get_mut(&id) {
                    *v = pi;
                } else {
                    updated.insert(id, pi);
                }
            }
            Op::Delete(id) => {
                arms::write(&tx, arms::sql_delete(s.kind), id, None)?;
                let was = added
                    .remove(&id)
                    .or_else(|| updated.remove(&id))
                    .unwrap_or(id as usize - 1);
                deleted.push((id, was));
            }
            Op::Search(_) => {}
        }
    }
    tx.commit()?;
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    let mut added: Vec<(u32, usize)> = added.into_iter().collect();
    let mut updated: Vec<(u32, usize)> = updated.into_iter().collect();
    added.sort_unstable();
    updated.sort_unstable();
    std::fs::write(
        dir.join("changes.json"),
        json!({"added": added, "updated": updated, "deleted": deleted}).to_string(),
    )?;
    Ok(())
}

/// `check --dir D --pool P --queries Q`: recall@10 on 100 queries against exact search over the live rows, up to 200 new or updated rows
/// searched by their own vector (must be found), up to 200 deleted rows searched by their old vector (must not come back).
pub fn check_cmd(a: &Args) -> Res<()> {
    let s = State::read(&a.req("dir"))?;
    let bin = Bin::open(&a.req("pool"))?;
    let qs = read_queries(&a.req("queries"), NCK)?;
    let truth = exact(&bin, &qs, &s.live(), false);
    let c = arms::open_db(s.kind, &s.db)?;
    // dkm: no background thread, so the check writes no snapshot and the state stays as it is
    let mut e = Engine::open(s.kind, &c, &s.db, bin.d, Apply::Manual)?;
    let gone: HashSet<u32> = s.deleted.iter().map(|x| x.0).collect();
    let (mut deleted_returned, mut missing) = (0usize, 0usize);
    let mut got = Vec::new();
    for q in &qs {
        let r = e.search(&c, q, s.effort)?;
        deleted_returned += r.iter().filter(|x| gone.contains(x)).count();
        got.push(r);
    }
    let fresh: Vec<(u32, usize)> = s.added.iter().chain(&s.updated).copied().collect();
    let step = fresh.len().div_ceil(200).max(1);
    let mut probed = 0;
    for &(id, pi) in fresh.iter().step_by(step) {
        probed += 1;
        missing += usize::from(!e.search(&c, &bin.row(pi), s.effort)?.contains(&id));
    }
    let step = s.deleted.len().div_ceil(200).max(1);
    for &(_, pi) in s.deleted.iter().step_by(step) {
        let r = e.search(&c, &bin.row(pi), s.effort)?;
        deleted_returned += r.iter().filter(|x| gone.contains(x)).count();
    }
    line(
        &a.req("out"),
        json!({"t": "check", "arm": s.kind.name(), "n": s.n, "state": a.req("state"), "effort": s.effort,
            "recall": recall(&got, &truth), "new_probed": probed, "new_missing": missing,
            "deleted_returned": deleted_returned, "added": s.added.len(), "updated": s.updated.len(), "deleted": s.deleted.len()}),
    )
}
