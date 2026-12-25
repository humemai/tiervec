//! DiskANN3 in the database (`own-diskann3`): its graph in tables of the same file, a memory copy that the searches walk, triggers on
//! `items`, and maintenance on a second thread with its own connection. The index is `index.rs`; the provider on the crate `diskann` is
//! `graph.rs` and `store.rs`.
mod graph;
mod index;
mod store;

use crate::db::{self, Change};
use crate::engine::{Config, Engine, Filter, Opened};
use bakeoff_stream::Res;
use index::{Index, Settings, Shared};
use parking_lot::Mutex;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Weak};
use std::time::Duration;

type Registry = HashMap<(PathBuf, String), Weak<Shared>>;
static OPEN: LazyLock<Mutex<Registry>> = LazyLock::new(Default::default);

const CURRENT: &str = "SELECT v FROM meta WHERE k = 'index'";

pub struct DiskAnn {
    cfg: Config,
    s: Settings,
    w: Connection,
    r: Connection,
    cur: Option<Arc<Shared>>,
    next: Option<Arc<Shared>>,
    /// the owner of each live id, what the tag filter walks with: read at the first tag search, then kept by this handle's writes
    owners: HashMap<u64, u32>,
}

impl DiskAnn {
    pub fn open(cfg: &Config, fresh: bool) -> Res<(DiskAnn, Opened)> {
        let w = db::open(&db::file(&cfg.dir), cfg.sync, true)?;
        let r = db::open(&db::file(&cfg.dir), cfg.sync, false)?;
        let s = Settings::parse(cfg.dim, &cfg.metric, cfg.threads, &cfg.params)?;
        let mut e = DiskAnn {
            cfg: cfg.clone(),
            s,
            w,
            r,
            cur: None,
            next: None,
            owners: HashMap::new(),
        };
        if fresh {
            return Ok((e, Opened::default()));
        }
        let name: String = e.w.query_row(CURRENT, [], |r| r.get(0))?;
        // a kill during a rebuild leaves the unfinished index behind
        let other = if name == "dann" { "dann2" } else { "dann" };
        let key = (db::file(&cfg.dir), other.to_string());
        if index::has_index(&e.w, other)? && OPEN.lock().get(&key).and_then(Weak::upgrade).is_none()
        {
            index::drop_tables(&e.w, other)?;
        }
        e.cur = Some(e.shared(&name, true)?);
        Ok((
            e,
            Opened {
                source: "native".into(),
                replayed: 0,
            },
        ))
    }

    /// The open index of this name, or a new memory copy of it with its maintenance thread.
    fn shared(&self, name: &str, built: bool) -> Res<Arc<Shared>> {
        let key = (db::file(&self.cfg.dir), name.to_string());
        let mut open = OPEN.lock();
        // `built` is false for an index that was just created: an old memory copy of the name is of other tables
        if built && let Some(s) = open.get(&key).and_then(Weak::upgrade) {
            return Ok(s);
        }
        let ix = Index::load(&self.r, name, &self.s, built)?;
        let conn = db::open(&db::file(&self.cfg.dir), self.cfg.sync, true)?;
        let shared = Arc::new(Shared::start(ix, conn));
        open.insert(key, Arc::downgrade(&shared));
        Ok(shared)
    }

    fn load_owners(&mut self) -> Res<()> {
        if !self.owners.is_empty() {
            return Ok(());
        }
        let mut s = self.r.prepare("SELECT id, owner FROM items")?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            self.owners.insert(r.get::<_, i64>(0)? as u64, r.get(1)?);
        }
        Ok(())
    }

    fn cur(&self) -> Res<&Arc<Shared>> {
        self.cur.as_ref().ok_or_else(|| "no index".into())
    }

    fn check(&self) -> Res<()> {
        for one in [&self.cur, &self.next].into_iter().flatten() {
            one.check()?;
        }
        Ok(())
    }
}

impl Engine for DiskAnn {
    fn update_in_place(&self) -> &'static str {
        "delete and add"
    }

    fn search_beside_writer(&mut self, changes: &[Change], q: &[f32]) -> Res<&'static str> {
        let ix = self.cur()?.ix.clone();
        let mut found = false;
        db::rolled_back(&self.w, changes, || {
            found = ix
                .search(&self.r, q, 10, 80, None)
                .inspect_err(|e| eprintln!("search beside a writer: {e}"))
                .is_ok();
            Ok(())
        })?;
        Ok(if found { "works" } else { "fails" })
    }

    fn write_rolled_back(&mut self, changes: &[Change]) -> Res<()> {
        let ix = self.cur()?.ix.clone();
        let v = changes.iter().find_map(|c| match c {
            Change::Add { v, .. } | Change::Update { v, .. } => Some(v.clone()),
            _ => None,
        });
        // a search inside the open transaction, so that the handle has seen what is then rolled back
        db::rolled_back(&self.w, changes, || {
            if let Some(v) = &v {
                ix.search(&self.w, v, 10, 80, None)?;
            }
            Ok(())
        })
    }

    fn write(&mut self, changes: &[Change]) -> Res<()> {
        db::transaction(&self.w, changes)?;
        if !self.owners.is_empty() {
            for ch in changes {
                match ch {
                    Change::Add { id, owner, .. } => {
                        self.owners.insert(*id, *owner);
                    }
                    Change::Delete { id } => {
                        self.owners.remove(id);
                    }
                    Change::Update { .. } | Change::Doc { .. } => {}
                }
            }
        }
        self.check()?;
        if let Some(cur) = &self.cur
            && cur.ix.tail_rows(&self.w)? > cur.ix.s.tail_limit
        {
            // the maintenance thread is behind: this writer takes a batch itself
            cur.ix.step(&self.w, true)?;
            cur.ix.writer_stepped();
        }
        Ok(())
    }

    fn search(&mut self, q: &[f32], k: usize, effort: f64) -> Res<Vec<u64>> {
        self.cur()?.ix.search(&self.r, q, k, effort as usize, None)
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
            Filter::Post => {
                let wide = ((2.0 * k as f64 / share).ceil() as usize).max(k);
                let ids = self.search(q, wide, effort.max(wide as f64))?;
                db::keep_allowed(&self.r, &ids, owner, k)
            }
            Filter::Set => {
                let set = db::allowed(&self.r, owner)?;
                let ix = &self.cur()?.ix;
                ix.search(
                    &self.r,
                    q,
                    k,
                    effort as usize,
                    Some(&|id: u64| set.contains(&id)),
                )
            }
            Filter::Tag => {
                self.load_owners()?;
                let ix = &self.cur()?.ix;
                let owners = &self.owners;
                let allows = |id: u64| owners.get(&id) == Some(&owner);
                ix.search(&self.r, q, k, effort as usize, Some(&allows))
            }
        }
    }

    fn filters(&self) -> Vec<Filter> {
        vec![Filter::Post, Filter::Tag, Filter::Set]
    }

    fn start_build(&mut self) -> Res<()> {
        let name = match &self.cur {
            Some(c) if c.ix.name == "dann" => "dann2",
            _ => "dann",
        };
        index::create(&self.w, name, &self.s)?;
        self.next = Some(self.shared(name, false)?);
        Ok(())
    }

    fn build_step(&mut self) -> Res<bool> {
        let Some(next) = &self.next else {
            return Ok(true);
        };
        next.check()?;
        // current once the graph holds the table, and maintenance has brought the new rows down to an ordinary tail
        if !next.ix.built() || next.ix.tail_rows(&self.r)? > 2 * next.ix.s.tail_limit {
            return Ok(false);
        }
        let next = self.next.take().ok_or("no build")?;
        db::retry(|| {
            self.w.execute(
                "INSERT INTO meta(k, v) VALUES('index', ?1) ON CONFLICT(k) DO UPDATE SET v = ?1",
                [&next.ix.name],
            )
        })?;
        if let Some(old) = self.cur.replace(next) {
            let name = old.ix.name.clone();
            drop(old);
            index::drop_tables(&self.w, &name)?;
        }
        Ok(true)
    }

    fn pending(&mut self) -> Res<u64> {
        match &self.next {
            // counted in the table: `tail_rows` brings the memory copy up to date, which is work of the index and not the harness's to do
            Some(n) => Ok(self.r.query_row(
                &format!("SELECT count(*) FROM {}_new", n.ix.name),
                [],
                |r| r.get::<_, i64>(0),
            )? as u64),
            None => Ok(0),
        }
    }

    fn settle(&mut self) -> Res<()> {
        while !self.build_step()? {
            std::thread::sleep(Duration::from_millis(20));
        }
        if let Some(c) = &self.cur {
            while c.ix.step(&self.w, true)? {}
        }
        // an error of the maintenance thread fails the run even when nothing was left to do
        self.check()
    }

    fn close(&mut self) -> Res<Value> {
        self.settle()?;
        Ok(json!({}))
    }

    fn stats(&mut self) -> Res<Value> {
        match &self.cur {
            Some(c) => c.ix.stats(&self.r),
            None => Ok(Value::Null),
        }
    }

    fn files_bytes(&self) -> u64 {
        0
    }
}
