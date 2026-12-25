//! What a connection of an index to the database must do. Three ways exist: `common` (any library behind the bake-off's C interface),
//! `own` (an engine's native storage in the database: tiervec's SQLite adapter), and `vec1`, the reference (what HumemDB ships today); `none`
//! is the baseline. Another native store is another module that implements [`Engine`] and another arm in [`open`].
use crate::Args;
use crate::db::{Change, Durability};
use bakeoff_stream::Res;
use serde_json::Value;
use std::path::PathBuf;

/// How a filtered search is answered.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Filter {
    /// search wider, then keep what the SQL condition allows: any condition, every engine
    Post,
    /// the engine's own filter inside the walk, over a value it holds in memory: only a condition that was mirrored into the index at write time
    Tag,
    /// SQL evaluates the condition to the set of allowed ids, the engine walks with that set: any condition, needs an id-set filter
    Set,
}
impl Filter {
    pub fn name(self) -> &'static str {
        match self {
            Filter::Post => "post",
            Filter::Tag => "tag",
            Filter::Set => "set",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub dir: PathBuf,
    pub sync: Durability,
    pub dim: usize,
    /// "cos" or "l2"
    pub metric: String,
    pub threads: u32,
    pub params: String,
    pub adapter: Option<String>,
    /// common way: save the index after this many changed rows
    pub save_every: u64,
    /// common way: the room an engine that sets its size in advance is told, percent above the rows it is built from
    pub headroom: usize,
}
impl Config {
    pub fn from_args(a: &Args, dim: usize, n: usize) -> Res<Config> {
        Ok(Config {
            dir: a.req("dir")?.into(),
            sync: Durability::parse(&a.get("sync").unwrap_or_else(|| "normal".into()))?,
            dim,
            metric: a.get("metric").unwrap_or_else(|| "cos".into()),
            threads: a.num("threads", 2)?,
            params: a.get("params").unwrap_or_else(|| "{}".into()),
            adapter: a.get("adapter"),
            save_every: a.num("save-every", ((n / 10) as u64).max(1000))?,
            // the write mix grows the table while a rebuild goes on; the aging stream deletes as many rows as it adds
            headroom: a.num(
                "headroom",
                if a.get("mix").as_deref() == Some("aging") {
                    15
                } else {
                    40
                },
            )?,
        })
    }
}

/// The first failure of a maintenance thread of this process. A thread that is stopped at a close or an index swap may have failed with nobody
/// left to ask it: the run asks here before it writes its result line.
static FAILED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn maint_failed(what: &str) {
    eprintln!("maintenance failed: {what}");
    FAILED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get_or_insert_with(|| what.to_string());
}

pub fn check_maint() -> Res<()> {
    match &*FAILED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
    {
        Some(e) => Err(format!("maintenance failed: {e}").into()),
        None => Ok(()),
    }
}

/// How an index came to be open.
#[derive(Clone, Debug, Default)]
pub struct Opened {
    /// "save+replay", "rebuild", "rebuild (the library has no save)", "rebuild (no usable save: ...)", "native"
    pub source: String,
    pub replayed: u64,
}

pub trait Engine {
    /// One durable transaction of `changes`; when it returns, a search finds what was committed.
    fn write(&mut self, changes: &[Change]) -> Res<()>;
    /// The ids of the `k` nearest rows, nearest first.
    fn search(&mut self, q: &[f32], k: usize, effort: f64) -> Res<Vec<u64>>;
    /// The `k` nearest among the rows of `owner`, who has about `share` of the rows.
    fn search_filtered(
        &mut self,
        q: &[f32],
        k: usize,
        effort: f64,
        owner: u32,
        share: f64,
        how: Filter,
    ) -> Res<Vec<u64>>;
    /// The ways of filtering that work on this handle now.
    fn filters(&self) -> Vec<Filter>;
    /// The efforts to try. One list for every library (the library test's); only vec1, whose effort is a number of probes, and `none` have their own.
    fn effort_grid(&self) -> Vec<f64> {
        bakeoff_stream::score::EFFORT_GRID.to_vec()
    }
    /// Starts to build a new index from the rows of the table, beside the writes (and beside searches of the current index, if there is one).
    fn start_build(&mut self) -> Res<()>;
    /// True once the new index is the current one and holds every committed row. Does a bounded step of catch-up work.
    fn build_step(&mut self) -> Res<bool>;
    /// Changed rows that wait to reach the index being built.
    fn pending(&mut self) -> Res<u64>;
    /// Runs the maintenance that is owed, until there is none (untimed).
    fn settle(&mut self) -> Res<()>;
    /// Writes what a clean close writes (the common way: a save). The engine stays usable.
    fn close(&mut self) -> Res<Value>;
    /// Applies `changes` in a transaction, lets the engine see them inside it, and rolls it back.
    fn write_rolled_back(&mut self, changes: &[Change]) -> Res<()>;
    fn stats(&mut self) -> Res<Value>;
    /// What an update of a row's vector is in the index, as this harness applies it: "yes" (in place) or "delete and add".
    fn update_in_place(&self) -> &'static str;
    /// A search while another write is in progress: "works", "waits", or "fails". `changes` are never committed.
    fn search_beside_writer(&mut self, changes: &[Change], q: &[f32]) -> Res<&'static str>;
    /// Bytes of the index files beside the database.
    fn files_bytes(&self) -> u64;
    /// What an index that can list its ids holds against the table, after an open; `null` for one that cannot.
    fn check_index(&mut self) -> Res<Value> {
        Ok(Value::Null)
    }
}

/// `--mode common|own|own-diskann3|qdrant-own`. `fresh`: no index exists yet (the caller builds it with `start_build`); else open what the database holds.
pub fn open(mode: &str, cfg: &Config, fresh: bool) -> Res<(Box<dyn Engine>, Opened)> {
    match mode {
        "common" => {
            let (e, o) = crate::common::Common::open(cfg, fresh)?;
            Ok((Box::new(e), o))
        }
        "own" => {
            let (e, o) = crate::own::Tiervec::open(cfg, fresh)?;
            Ok((Box::new(e), o))
        }
        "qdrant-own" => {
            let (e, o) = crate::qdrant_own::QdrantOwn::open(cfg, fresh)?;
            Ok((Box::new(e), o))
        }
        "own-diskann3" => {
            let (e, o) = crate::dann::DiskAnn::open(cfg, fresh)?;
            Ok((Box::new(e), o))
        }
        "vec1" => {
            let (e, o) = crate::vec1::Vec1::open(cfg, fresh)?;
            Ok((Box::new(e), o))
        }
        "none" => {
            let (e, o) = crate::none::NoIndex::open(cfg)?;
            Ok((Box::new(e), o))
        }
        _ => Err("--mode is common, own, own-diskann3, qdrant-own, vec1, or none".into()),
    }
}
