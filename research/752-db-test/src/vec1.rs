//! SQLite's `vec1`, as HumemDB ships it: the reference row, not a candidate. A `vec1` table beside `items` holds a second copy of each
//! vector and the owner; triggers on `items` keep it in the row's transaction. `{"index":"flat"}` (the default, what HumemDB makes) scans
//! every row; `{"index":"ivf"}` is the trained index that `vec1` offers (sqrt(n) buckets, OPQ codes of 64 bytes, the candidates ranked again
//! by their exact vectors), which HumemDB does not make by itself. A build or a retrain is one write transaction: writes wait for it.
use crate::db::{self, Change};
use crate::engine::{Config, Engine, Filter, Opened};
use bakeoff_stream::Res;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::thread::JoinHandle;

/// candidates that a search of the trained index ranks again by their exact vectors
const RERANK: usize = 200;

pub struct Vec1 {
    cfg: Config,
    ivf: bool,
    w: Connection,
    r: Connection,
    building: Option<JoinHandle<Result<(), String>>>,
    buckets: usize,
}

fn distance(cfg: &Config) -> &'static str {
    if cfg.metric == "l2" { "l2" } else { "cos" }
}

/// Makes the index, or makes it anew, on its own connection.
fn build(cfg: Config, ivf: bool) -> Res<()> {
    let c = db::open(&db::file(&cfg.dir), cfg.sync, true)?;
    c.query_row("SELECT vec1_config('nthread', ?1)", [cfg.threads], |_| {
        Ok(())
    })?;
    let n: i64 = c.query_row("SELECT count(*) FROM items", [], |r| r.get(0))?;
    // the model is trained before the write lock is taken
    let arg: rusqlite::types::Value = if ivf {
        let nbucket = ((n as f64).sqrt().round() as i64).max(2);
        let spec = format!(
            "{{nbucket:{nbucket}, codesize:64, quantizer:\"opq\", distance:\"{}\", nthread:{}}}",
            distance(&cfg),
            cfg.threads
        );
        let stride = (n / (100 * nbucket)).max(1);
        let model: Vec<u8> = c.query_row(
            "SELECT vec1_train(v, ?1) FROM items WHERE id % ?2 = 0",
            params![spec, stride],
            |r| r.get(0),
        )?;
        model.into()
    } else {
        format!("{{index:\"flat\", distance:\"{}\"}}", distance(&cfg)).into()
    };
    let exists: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'v')",
        [],
        |r| r.get(0),
    )?;
    while let Err(e) = c.execute_batch("BEGIN IMMEDIATE") {
        if e.sqlite_error_code() != Some(rusqlite::ErrorCode::DatabaseBusy) {
            return Err(e.into());
        }
    }
    if !exists {
        c.execute_batch(
            "CREATE VIRTUAL TABLE v USING vec1(vector, owner);
             INSERT INTO v(rowid, vector, owner) SELECT id, v, owner FROM items;
             CREATE TRIGGER ix_ai AFTER INSERT ON items BEGIN INSERT INTO v(rowid, vector, owner) VALUES (new.id, new.v, new.owner); END;
             CREATE TRIGGER ix_au AFTER UPDATE OF v, owner ON items BEGIN UPDATE v SET vector = new.v, owner = new.owner WHERE rowid = new.id; END;
             CREATE TRIGGER ix_ad AFTER DELETE ON items BEGIN DELETE FROM v WHERE rowid = old.id; END;",
        )?;
    }
    c.execute("INSERT INTO v(cmd, arg) VALUES ('rebuild', ?1)", [arg])?;
    c.execute_batch("COMMIT")?;
    Ok(())
}

impl Vec1 {
    pub fn open(cfg: &Config, fresh: bool) -> Res<(Vec1, Opened)> {
        let p: Value = serde_json::from_str(&cfg.params)?;
        let ivf = match p["index"].as_str().unwrap_or("flat") {
            "flat" => false,
            "ivf" => true,
            _ => return Err("--params index is flat or ivf".into()),
        };
        let mut e = Vec1 {
            cfg: cfg.clone(),
            ivf,
            w: db::open(&db::file(&cfg.dir), cfg.sync, true)?,
            r: db::open(&db::file(&cfg.dir), cfg.sync, false)?,
            building: None,
            buckets: 0,
        };
        if !fresh {
            e.count_buckets()?;
        }
        Ok((
            e,
            Opened {
                source: if fresh {
                    String::new()
                } else {
                    "native".into()
                },
                replayed: 0,
            },
        ))
    }

    fn count_buckets(&mut self) -> Res<()> {
        if self.ivf {
            let n: i64 = self
                .r
                .query_row("SELECT count(*) FROM items", [], |r| r.get(0))?;
            self.buckets = ((n as f64).sqrt().round() as usize).max(2);
        }
        Ok(())
    }

    /// The `k` nearest of the table function, of one owner when given (vec1's own filter on its meta column).
    fn query(&self, q: &[f32], k: usize, effort: f64, owner: Option<u32>) -> Res<Vec<u64>> {
        let filter = if owner.is_some() {
            " WHERE owner = ?3"
        } else {
            ""
        };
        let (sql, arg) = if self.ivf {
            (
                format!(
                    "SELECT rowid FROM v(?1, ?2){filter} ORDER BY vec1_{}_distance(?1, vector) LIMIT {k}",
                    distance(&self.cfg)
                ),
                format!("{{K:{}, nprobe:{}}}", k.max(RERANK), effort as usize),
            )
        } else {
            (
                format!("SELECT rowid FROM v(?1, ?2){filter}"),
                format!("{{K:{k}}}"),
            )
        };
        let mut s = self.r.prepare_cached(&sql)?;
        let q = db::blob(q);
        let map = |r: &rusqlite::Row| r.get::<_, i64>(0);
        let rows = match owner {
            Some(o) => s
                .query_map(params![q, arg, o], map)?
                .collect::<Result<Vec<_>, _>>()?,
            None => s
                .query_map(params![q, arg], map)?
                .collect::<Result<Vec<_>, _>>()?,
        };
        Ok(rows.into_iter().map(|i| i as u64).collect())
    }
}

impl Engine for Vec1 {
    fn update_in_place(&self) -> &'static str {
        // vec1's xUpdate deletes the row from its tables and writes a new one
        "delete and add"
    }
    fn search_beside_writer(&mut self, changes: &[Change], q: &[f32]) -> Res<&'static str> {
        let mut found = false;
        db::rolled_back(&self.w, changes, || {
            let effort = self.effort_grid().first().copied().unwrap_or(0.0);
            found = self
                .query(q, 10, effort, None)
                .inspect_err(|e| eprintln!("search beside a writer: {e}"))
                .is_ok();
            Ok(())
        })?;
        Ok(if found { "works" } else { "fails" })
    }
    fn write(&mut self, changes: &[Change]) -> Res<()> {
        db::transaction(&self.w, changes)
    }
    fn write_rolled_back(&mut self, changes: &[Change]) -> Res<()> {
        db::rolled_back(&self.w, changes, || Ok(()))
    }
    fn search(&mut self, q: &[f32], k: usize, effort: f64) -> Res<Vec<u64>> {
        self.query(q, k, effort, None)
    }
    fn search_filtered(
        &mut self,
        q: &[f32],
        k: usize,
        effort: f64,
        owner: u32,
        share: f64,
        how: Filter,
    ) -> Res<Vec<u64>> {
        match how {
            Filter::Tag => self.query(q, k, effort, Some(owner)),
            Filter::Post => {
                let wide = ((2.0 * k as f64 / share).ceil() as usize).max(k);
                let ids = self.query(q, wide, effort, None)?;
                db::keep_allowed(&self.r, &ids, owner, k)
            }
            Filter::Set => Err("vec1 has no id-set filter here".into()),
        }
    }
    fn filters(&self) -> Vec<Filter> {
        vec![Filter::Post, Filter::Tag]
    }
    fn effort_grid(&self) -> Vec<f64> {
        if !self.ivf {
            return vec![0.0];
        }
        [1, 2, 4, 8, 16, 32, 64, 128, 256, 512]
            .into_iter()
            .filter(|e| *e < self.buckets)
            .chain([self.buckets])
            .map(|e| e as f64)
            .collect()
    }
    fn start_build(&mut self) -> Res<()> {
        let (cfg, ivf) = (self.cfg.clone(), self.ivf);
        self.building = Some(std::thread::spawn(move || {
            build(cfg, ivf).map_err(|e| e.to_string())
        }));
        Ok(())
    }
    fn build_step(&mut self) -> Res<bool> {
        if self.building.as_ref().is_some_and(|h| !h.is_finished()) {
            return Ok(false);
        }
        if let Some(h) = self.building.take() {
            h.join().map_err(|_| "the build thread panicked")??;
            self.count_buckets()?;
        }
        Ok(true)
    }
    fn pending(&mut self) -> Res<u64> {
        Ok(0) // writes wait for the build's lock: nothing queues inside the database
    }
    fn settle(&mut self) -> Res<()> {
        while !self.build_step()? {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Ok(())
    }
    fn close(&mut self) -> Res<Value> {
        self.settle()?;
        Ok(json!({}))
    }
    fn stats(&mut self) -> Res<Value> {
        Ok(
            json!({"adapter": "vec1", "index": if self.ivf { "ivf" } else { "flat" }, "buckets": self.buckets}),
        )
    }
    fn files_bytes(&self) -> u64 {
        0
    }
}
