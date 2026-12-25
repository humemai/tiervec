//! DiskANN3 (Microsoft, MIT) with save and load, behind the C interface of include/bakeoff.h (humemai/tiervec#752): our own provider on the crate
//! `diskann` at the commit in `PIN`, with 8-bit scalar codes and the links in memory. The reasons and the limits are in README.md.
//!
//! Insert, in-place delete, and search are the library's algorithms; the store under them is `store.rs`, the accessors are `graph.rs`, the file is
//! `persist.rs`. Parameters and their meaning are those of `adapters/diskann3` with `"repr":"scalar","bits":8,"rerank":"none"`, the only form here.
//! `bk_maintain` advances the reclaim epoch by one step, as `Index::try_reclaim` of `diskann-inmem` does. There is no filtered search.

mod changes;
mod graph;
mod log;
mod persist;
mod store;

#[path = "../../rust-shim/cpu.rs"]
mod cpu;
// the shim also holds what only other adapters use
#[allow(dead_code)]
#[path = "../../rust-shim/shim.rs"]
mod shim;

use changes::Changes;
use diskann::graph::search::Knn;
use diskann_quantization::num::Positive;
use diskann_quantization::scalar::train::ScalarQuantizationParameters;
use diskann_utils::sampling::medoid::ComputeMedoid;
use diskann_utils::views::rowmajor;
use diskann_vector::distance::Metric;
use graph::{Coder, Graph, code_bytes, freeze_start};
use persist::{LoadError, Settings};
use shim::{Backend, E_ARG, E_IO, E_STATE, Params, R, arg, internal};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use store::Store;

const E_UNSUPPORTED: std::ffi::c_int = -4;
const E_FULL: std::ffi::c_int = -7;

#[derive(Clone)]
struct Options {
    settings: Settings,
    scalar_std: f64,
    train_rows: usize,
    capacity: Option<usize>,
    count_changes: bool,
    log: bool,
}

fn options(o: &Params) -> R<Options> {
    let count = |k: &str, default: f64| -> R<usize> {
        let x = shim::num(o, k, default)?;
        if x < 1.0 || x.fract() != 0.0 || x > 1e12 {
            return arg(format!("params: `{k}` must be a positive whole number"));
        }
        Ok(x as usize)
    };
    if shim::text(o, "repr", "scalar")? != "scalar"
        || shim::num(o, "bits", 8.0)? != 8.0
        || shim::text(o, "rerank", "none")? != "none"
    {
        return arg("params: this adapter has repr scalar, bits 8, rerank none only");
    }
    let degree = count("R", 28.0)?;
    let max_degree = count("max_degree", 32.0)?;
    let capacity = ["capacity", "capacity_hint"]
        .iter()
        .find(|k| o.get(**k).is_some_and(|v| !v.is_null()));
    Ok(Options {
        settings: Settings {
            degree,
            max_degree,
            l_build: count("L_build", 40.0)?,
            alpha: shim::num(o, "alpha", 1.2)? as f32,
        },
        scalar_std: shim::num(o, "scalar_std", 3.0)?,
        train_rows: count("train_rows", 25_000.0)?,
        capacity: capacity.map(|k| count(k, 0.0)).transpose()?,
        count_changes: shim::flag(o, "count_changes", false)?,
        log: shim::flag(o, "log", false)?,
    })
}

fn graph_config(s: Settings, cosine: bool) -> R<diskann::graph::Config> {
    use diskann::graph::config::{Builder, MaxDegree};
    if s.max_degree > 4096 {
        return arg("params: max_degree is at most 4096");
    }
    let metric = if cosine {
        Metric::CosineNormalized
    } else {
        Metric::L2
    };
    let mut b = Builder::new(
        s.degree,
        MaxDegree::new(s.max_degree),
        s.l_build,
        metric.into(),
    );
    b.alpha(s.alpha);
    b.build().map_err(|e| (E_ARG, format!("graph config: {e}")))
}

/// Unit length for cosine (the shim has refused zero and non-finite vectors).
fn prepared(cosine: bool, v: &[f32]) -> std::borrow::Cow<'_, [f32]> {
    if !cosine {
        return v.into();
    }
    let n = v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    v.iter()
        .map(|x| (f64::from(*x) / n) as f32)
        .collect::<Vec<_>>()
        .into()
}

fn assemble(store: Store, coder: Coder, o: &Options, settings: Settings) -> R<Graph> {
    let config = graph_config(settings, coder.cosine)?;
    let changes = o
        .count_changes
        .then(|| Changes::new(store.code_bytes, store.max_degree));
    Ok(Graph {
        config,
        changes,
        coder,
        store,
        ids: Default::default(),
        writes: Default::default(),
        log: Default::default(),
        log_broken: Default::default(),
    })
}

pub struct Index {
    dim: usize,
    cosine: bool,
    options: Options,
    threads: usize,
    /// empty until the quantizer has been trained (bk_build) or loaded
    graph: OnceLock<(Graph, Settings)>,
    reclaimed: AtomicUsize,
}

impl Index {
    fn graph(&self) -> R<&Graph> {
        match self.graph.get() {
            Some((g, _)) => Ok(g),
            None => Err((
                E_STATE,
                "the quantizer trains on data: bk_build comes first".into(),
            )),
        }
    }

    /// Where the `k`-th of the `m` training rows of a build of `rows` rows is: spread evenly over the build (the plain adapter's sample).
    fn sample_row(k: usize, m: usize, rows: usize) -> usize {
        (k as u128 * rows as u128 / m as u128) as usize
    }

    /// Trains the quantizer on `sample` (the training rows of the build, prepared), picks the start point, and allocates the slots for
    /// `rows` rows.
    fn train(&self, sample: Vec<f32>, rows: usize) -> R<Graph> {
        let dim = self.dim;
        let m = sample.len() / dim;
        let view = rowmajor::Ref::try_from_data(&sample, m, dim)
            .map_err(|e| (E_ARG, format!("sample: {e}")))?;
        let std = Positive::<f64>::new(self.options.scalar_std)
            .map_err(|e| (E_ARG, format!("scalar_std: {e}")))?;
        let quantizer = ScalarQuantizationParameters::new(std).train(view);
        let capacity = self
            .options
            .capacity
            .map_or(rows + rows / 2 + 1024, |c| c.max(rows));
        let store = Store::new(
            capacity + 1,
            code_bytes(dim),
            self.options.settings.max_degree,
        )
        .map_err(|e| (E_ARG, e))?;
        let start = <f32 as ComputeMedoid>::compute_medoid(view);
        let graph = assemble(
            store,
            Coder::new(quantizer, self.cosine),
            &self.options,
            self.options.settings,
        )?;
        freeze_start(&graph, &start).map_err(internal("start point"))?;
        Ok(graph)
    }

    /// Inserts `ids` and their vectors on `threads` threads (the library is built for concurrent inserts).
    fn insert_all(&self, graph: &Graph, ids: &[u64], vectors: &[f32]) -> R<()> {
        let n = ids.len();
        let next = AtomicUsize::new(0);
        let failed = parking_lot::Mutex::new(None);
        std::thread::scope(|s| {
            for _ in 0..self.threads.min(n).max(1) {
                s.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= n || failed.lock().is_some() {
                            return;
                        }
                        let v = &vectors[i * self.dim..(i + 1) * self.dim];
                        if let Err(e) = self.insert(graph, ids[i], v) {
                            failed.lock().get_or_insert(e);
                        }
                    }
                });
            }
        });
        failed.into_inner().map_or(Ok(()), Err)
    }

    /// The built graph becomes the index.
    fn publish(&self, graph: Graph) -> R<()> {
        if let Some(c) = &graph.changes {
            c.reset();
        }
        self.graph
            .set((graph, self.options.settings))
            .map_err(|_| (E_STATE, "bk_build needs an empty index".into()))?;
        trim_heap();
        Ok(())
    }

    fn insert(&self, graph: &Graph, id: u64, v: &[f32]) -> R<()> {
        if graph
            .insert(id, &prepared(self.cosine, v))
            .map_err(internal("insert"))?
        {
            if let Some(c) = &graph.changes {
                let slot = graph.ids.lock().get(&id).copied().unwrap_or(0);
                c.done("add", slot);
            }
            Ok(())
        } else {
            Err((E_FULL, "the capacity is used up".into()))
        }
    }
}

impl Backend for Index {
    const NAME: &'static str = "diskann3-store";

    fn capabilities() -> serde_json::Value {
        serde_json::json!({
            "cpu_features": cpu::cpu_features(),
            "name": "diskann3-store", "version": "0.64.0+main", "commit": env!("DISKANN_COMMIT"), "license": "MIT", "language": "rust",
            "metrics": ["l2", "cosine"], "code_widths": [8],
            "code_note": "8-bit scalar codes of diskann-quantization with their compensation, trained once on the rows of bk_build",
            "rerank": "codes", "vectors": "ram", "borrows_vectors": false, "native_update": false, "native_delete": true,
            "delete_note": "the library's in-place two-hop repair with 3 replacements; the slot is reused after an epoch advance (bk_maintain); edges into a deleted slot that the repair did not reach stay; capacity is fixed at open",
            "search_beside_write": true, "filters": false, "add_before_build": false, "maintain": true, "maintain_concurrent": true,
            "persist": true,
            "effort_name": "search_L (Knn::new(L, beam=1); at least k)",
            "effort_grid": [10, 16, 24, 32, 48, 64, 96, 128, 192, 256, 384, 512, 768], "effort_auto": false, "abi": 1
        })
    }

    fn open(dim: usize, cosine: bool, params: &Params, threads: usize) -> R<Self> {
        let options = options(params)?;
        graph_config(options.settings, cosine)?;
        Ok(Index {
            dim,
            cosine,
            options,
            threads,
            graph: OnceLock::new(),
            reclaimed: AtomicUsize::new(0),
        })
    }

    fn load(
        path: &Path,
        dim: usize,
        cosine: bool,
        params: &Params,
        threads: usize,
    ) -> R<(Self, Vec<u64>)> {
        let ix = Self::open(dim, cosine, params, threads)?;
        let io = |e: std::io::Error| (E_IO, format!("{}: log: {e}", path.display()));
        if !ix.options.log && path.is_file() && log::has_records(path).map_err(io)? {
            return Err((
                E_STATE,
                format!(
                    "{} has a redo log with later writes: load it with \"log\": true, or remove {} to give them up",
                    path.display(),
                    log::path_of(path).display()
                ),
            ));
        }
        let mut capacity = ix.options.capacity.unwrap_or(0);
        if ix.options.log {
            capacity = capacity.max(log::slots_of(path).saturating_sub(1));
        }
        let loaded = persist::load(path, dim, cosine, capacity).map_err(|e| match e {
            LoadError::Io(e) => (E_IO, format!("{}: {e}", path.display())),
            LoadError::Other(m) => (E_ARG, m),
        })?;
        let mut graph = assemble(loaded.store, loaded.coder, &ix.options, loaded.settings)?;
        let mut map = loaded.ids;
        if ix.options.log {
            let log = log::replay(path, &graph.store, &mut map)
                .map_err(|e| (E_IO, format!("{}: log: {e}", path.display())))?;
            graph.log = parking_lot::Mutex::new(Some(log));
        }
        let ids: Vec<u64> = map.keys().copied().collect();
        graph.ids = parking_lot::Mutex::new(map);
        let _ = ix.graph.set((graph, loaded.settings));
        Ok((ix, ids))
    }

    fn build(&self, ids: &[u64], vectors: &[f32]) -> R<()> {
        if self.graph.get().is_some() {
            return Err((E_STATE, "bk_build needs an empty index".into()));
        }
        let n = ids.len();
        let m = n.min(self.options.train_rows);
        let mut sample = Vec::with_capacity(m * self.dim);
        for k in 0..m {
            let i = Self::sample_row(k, m, n);
            sample.extend_from_slice(&prepared(self.cosine, &vectors[i * self.dim..][..self.dim]));
        }
        let graph = self.train(sample, n)?;
        self.insert_all(&graph, ids, vectors)?;
        self.publish(graph)
    }

    fn add(&self, id: u64, v: &[f32]) -> R<()> {
        self.insert(self.graph()?, id, v)
    }

    fn update(&self, _id: u64, _v: &[f32]) -> R<()> {
        Err((
            E_UNSUPPORTED,
            "no library update: the driver calls remove and add".into(),
        ))
    }

    fn remove(&self, id: u64) -> R<()> {
        let graph = self.graph()?;
        let slot = graph.ids.lock().get(&id).copied();
        if !graph.delete(id).map_err(internal("delete"))? {
            return Err(internal("delete")("the id has no slot"));
        }
        if let (Some(c), Some(slot)) = (&graph.changes, slot) {
            c.done("delete", slot);
        }
        Ok(())
    }

    fn search(&self, q: &[f32], k: usize, effort: usize) -> R<Vec<(u64, f32)>> {
        let graph = self.graph()?;
        // no answer is longer than the index, so larger numbers only allocate
        let (k, effort) = (k.min(graph.store.slots), effort.min(graph.store.slots));
        let knn = Knn::new(effort.max(k), Some(1)).map_err(|e| (E_ARG, format!("search: {e}")))?;
        let mut ids = vec![0u64; k];
        let mut d = vec![0.0f32; k];
        let n = graph
            .search(&prepared(self.cosine, q), knn, &mut ids, &mut d)
            .map_err(internal("search"))?;
        Ok(ids.into_iter().zip(d).take(n).collect())
    }

    fn maintain(&self, _budget_us: u64) -> R<bool> {
        let (n, work) = self.graph.get().map_or((0, false), |(g, _)| g.reclaim());
        self.reclaimed.fetch_add(n, Ordering::Relaxed);
        Ok(work)
    }

    fn stats(&self) -> serde_json::Value {
        let mut v = serde_json::json!({
            "code_bits": 8, "degree": self.graph.get().map_or(self.options.settings.degree, |(_, s)| s.degree), "threads": self.threads,
            "reclaimed": self.reclaimed.load(Ordering::Relaxed), "saved_full_vector_bytes": 0,
        });
        if let Some((g, _)) = self.graph.get() {
            v["bytes_held"] = g.store.bytes_used().into();
            v["capacity"] = (g.store.slots - 1).into();
            if let Some(l) = g.log.lock().as_ref() {
                v["log_bytes"] = l.bytes.into();
                v["log_records"] = l.records.into();
            }
            if let Some(c) = &g.changes {
                v["changes"] = c.json();
            }
        }
        v
    }

    fn save(&self, path: &Path) -> R<()> {
        let Some((graph, settings)) = self.graph.get() else {
            return Err((E_STATE, "nothing to save: no bk_build yet".into()));
        };
        let _w = graph.writes.write();
        let io = |e: std::io::Error| (E_IO, format!("{}: {e}", path.display()));
        // whether the log in use is the one beside this path, however the path is spelled
        let own_log = || {
            let now = graph
                .log
                .lock()
                .as_ref()
                .map(|l| std::fs::canonicalize(&l.path));
            matches!((now, std::fs::canonicalize(log::path_of(path))), (Some(Ok(a)), Ok(b)) if a == b)
        };
        if let Err(e) = persist::save(graph, *settings, path) {
            // no file at the path of the log in use: later writes would go to a log that nothing can follow
            if !path.exists() && own_log() {
                graph.log_broken.store(true, Ordering::SeqCst);
            }
            return Err(io(e));
        }
        if self.options.log {
            // from here on every write is in the log of this file
            // a new path has a new log, and the old one stays in use if this one cannot be made. The same path again (its file removed by the
            // caller) has the old log's file, which this handle must release before it can lock it anew
            if own_log() {
                *graph.log.lock() = None;
                graph.log_broken.store(true, Ordering::SeqCst);
            }
            match log::Log::create(path, graph.store.slots) {
                Ok(new) => {
                    *graph.log.lock() = Some(new);
                    graph.log_broken.store(false, Ordering::SeqCst);
                }
                Err(e) => {
                    let _ = std::fs::remove_file(path);
                    return Err(io(e));
                }
            }
        }
        Ok(())
    }
}

/// Hands the build's freed memory back, as the plain adapter does, so that both are measured the same way.
fn trim_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: takes no pointer
        unsafe { malloc_trim(0) };
    }
}

export!(Index);
export_by_source!();

export_by_batch!();

impl shim::ByBatch for Index {
    fn add_batch(&self, ids: &[u64], vectors: &[f32], _tags: Option<&[u32]>) -> R<()> {
        self.insert_all(self.graph()?, ids, vectors)
    }
}

impl shim::BySource for Index {
    /// `build` with the rows a block at a time: the same training rows, then the inserts block by block.
    fn build_from(&self, ids: &[u64], rows: &mut shim::Source) -> R<()> {
        if self.graph.get().is_some() {
            return Err((E_STATE, "bk_build needs an empty index".into()));
        }
        let n = ids.len();
        let m = n.min(self.options.train_rows);
        let mut sample = Vec::with_capacity(m * self.dim);
        for k in 0..m {
            let row = rows.rows(Self::sample_row(k, m, n), 1)?;
            sample.extend_from_slice(&prepared(self.cosine, row));
        }
        let graph = self.train(sample, n)?;
        for (i, chunk) in ids.chunks(rows.block).enumerate() {
            let vectors = rows.rows(i * rows.block, chunk.len())?;
            self.insert_all(&graph, chunk, vectors)?;
        }
        self.publish(graph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIM: usize = 32;

    fn row(i: u64) -> Vec<f32> {
        // a fixed pseudo-random vector per number (splitmix64)
        let mut x = i.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        (0..DIM)
            .map(|_| {
                x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut z = x;
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                ((z ^ (z >> 31)) >> 40) as f32 / 16_777_216.0 - 0.5
            })
            .collect()
    }

    /// An index that has had adds and deletes, so that it has free and waiting slots.
    fn churned(cosine: bool) -> Index {
        let ix = Index::open(DIM, cosine, &Params::new(), 2).unwrap();
        let ids: Vec<u64> = (0..1000).collect();
        let vectors: Vec<f32> = ids.iter().flat_map(|&i| row(i)).collect();
        ix.build(&ids, &vectors).unwrap();
        for i in 0..300 {
            ix.remove(i).unwrap();
            if i % 3 == 0 {
                ix.maintain(0).unwrap();
            }
            if i % 2 == 0 {
                ix.add(10_000 + i, &row(10_000 + i)).unwrap();
            }
        }
        ix
    }

    fn answers(ix: &Index) -> Vec<Vec<(u64, f32)>> {
        (0..50)
            .map(|q| ix.search(&row(20_000 + q), 10, 40).unwrap())
            .collect()
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("diskann3-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_loaded_index_answers_like_the_saved_one_and_goes_on_like_it() {
        for cosine in [false, true] {
            let dir = scratch(if cosine { "cos" } else { "l2" });
            let path = dir.join("index");
            let ix = churned(cosine);
            ix.save(&path).unwrap();
            let (back, ids) = Index::load(&path, DIM, cosine, &Params::new(), 1).unwrap();
            assert_eq!(ids.len(), 1000 - 300 + 150);
            assert_eq!(answers(&ix), answers(&back));
            // the same writes on both give the same graph, so the free list and the slots came back too
            for x in [&ix, &back] {
                for i in 0..300 {
                    x.add(30_000 + i, &row(30_000 + i)).unwrap();
                    x.remove(300 + i).unwrap();
                    x.maintain(0).unwrap();
                }
            }
            assert_eq!(answers(&ix), answers(&back));
            let other = Index::load(&path, DIM + 1, cosine, &Params::new(), 1);
            assert_eq!(other.err().map(|e| e.0), Some(E_ARG));
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn a_full_index_takes_a_row_in_place_of_a_removed_one() {
        let params: Params = serde_json::from_str(r#"{"capacity":1000}"#).unwrap();
        let ix = Index::open(DIM, true, &params, 1).unwrap();
        let ids: Vec<u64> = (0..1000).collect();
        let vectors: Vec<f32> = ids.iter().flat_map(|&i| row(i)).collect();
        ix.build(&ids, &vectors).unwrap();
        for i in 0..100 {
            ix.remove(i).unwrap();
            ix.add(10_000 + i, &row(10_000 + i)).unwrap();
        }
    }

    #[test]
    fn a_log_from_a_larger_capacity_replays_and_zeros_end_it() {
        let dir = scratch("larger");
        let path = dir.join("index");
        let with = |capacity: usize| -> Params {
            serde_json::from_str(&format!(r#"{{"log":true,"capacity":{capacity}}}"#)).unwrap()
        };
        let small: Params = serde_json::from_str(r#"{"log":true}"#).unwrap();
        // the save itself writes the log, with the slots of the smaller store
        let mut saver = churned(true);
        saver.options.log = true;
        saver.save(&path).unwrap();
        drop(saver);
        let (ix, ids) = Index::load(&path, DIM, true, &with(20_000), 1).unwrap();
        let second = Index::load(&path, DIM, true, &small, 1);
        assert_eq!(second.err().map(|e| e.0), Some(E_IO), "a second handle");
        // more rows than the saved capacity (1000 built, none hinted) holds
        for i in 0..3000 {
            ix.add(50_000 + i, &row(50_000 + i)).unwrap();
        }
        drop(ix);
        let log = log::path_of(&path);
        let mut bytes = std::fs::read(&log).unwrap();
        bytes.extend_from_slice(&[0; 64]);
        std::fs::write(&log, bytes).unwrap();
        let (_, after) = Index::load(&path, DIM, true, &small, 1).unwrap();
        assert_eq!(after.len(), ids.len() + 3000);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_load_without_the_log_refuses_to_drop_its_writes() {
        let dir = scratch("nolog");
        let path = dir.join("index");
        let logged: Params = serde_json::from_str(r#"{"log":true}"#).unwrap();
        let mut ix = churned(true);
        ix.options.log = true;
        ix.save(&path).unwrap();
        // a log with no write in it loses nothing
        drop(ix);
        assert!(Index::load(&path, DIM, true, &Params::new(), 1).is_ok());
        let (ix, _) = Index::load(&path, DIM, true, &logged, 1).unwrap();
        ix.remove(500).unwrap();
        assert!(ix.maintain(0).unwrap(), "a removed slot waits");
        drop(ix);
        let without = Index::load(&path, DIM, true, &Params::new(), 1);
        assert_eq!(without.err().map(|e| e.0), Some(E_STATE));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_logged_index_saves_again_to_the_same_path() {
        let dir = scratch("again");
        let path = dir.join("index");
        let mut ix = churned(true);
        ix.options.log = true;
        ix.save(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        ix.save(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        // the same file, spelled another way
        ix.save(&dir.join(".").join("index")).unwrap();
        ix.remove(500).unwrap();
        assert!(path.is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_neighbor_is_never_stored_twice_so_every_save_loads() {
        let dir = scratch("twice");
        let path = dir.join("index");
        let ix = churned(true);
        let store = &ix.graph.get().unwrap().0.store;
        store.write_links(1, &[2, 3, 2, 3, 4], true);
        store.write_links(1, &[4, 5, 5], false);
        let mut list = Vec::new();
        store.links(1, &mut list);
        assert_eq!(list, [2, 3, 4, 5]);
        ix.save(&path).unwrap();
        assert!(Index::load(&path, DIM, true, &Params::new(), 1).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_file_is_an_error() {
        let dir = scratch("damaged");
        let path = dir.join("index");
        churned(true).save(&path).unwrap();
        let good = std::fs::read(&path).unwrap();
        let load = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            Index::load(&path, DIM, true, &Params::new(), 1).err()
        };
        assert!(load(&good).is_none());
        for cut in [0, 3, 4, 100, good.len() / 2, good.len() - 1] {
            assert_eq!(load(&good[..cut]).map(|e| e.0), Some(E_IO), "cut at {cut}");
        }
        for at in (0..good.len()).step_by(good.len() / 97) {
            let mut b = good.clone();
            b[at] ^= 0x10;
            assert_eq!(load(&b).map(|e| e.0), Some(E_IO), "flip at {at}");
        }
        // a wrong number under a right checksum: the checks behind it refuse it too, or the file is still one of a good index
        for at in (0..good.len() - 4).step_by(good.len() / 401) {
            let mut b = good[..good.len() - 4].to_vec();
            b[at] ^= 0x80;
            let crc = crc32fast::hash(&b);
            b.extend_from_slice(&crc.to_le_bytes());
            if load(&b).is_none() {
                let (ix, _) = Index::load(&path, DIM, true, &Params::new(), 1).unwrap();
                answers(&ix);
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_log_brings_the_writes_after_a_save_back() {
        let dir = scratch("log");
        let path = dir.join("index");
        let mut params = Params::new();
        params.insert("log".into(), true.into());
        let ix = churned(true);
        ix.save(&path).unwrap();
        let (live, _) = Index::load(&path, DIM, true, &params, 1).unwrap();
        for i in 0..300 {
            live.add(30_000 + i, &row(30_000 + i)).unwrap();
            live.remove(300 + i).unwrap();
            live.maintain(0).unwrap();
        }
        let want = answers(&live);
        // one handle at a time holds a log
        drop(live);
        let (back, ids) = Index::load(&path, DIM, true, &params, 1).unwrap();
        assert_eq!(ids.len(), 1000 - 300 + 150);
        assert_eq!(want, answers(&back));
        drop(back);
        // a torn last record is left out, the records before it stand, and the log goes on
        let log = log::path_of(&path);
        let bytes = std::fs::read(&log).unwrap();
        std::fs::write(&log, &bytes[..bytes.len() - 3]).unwrap();
        let (torn, ids) = Index::load(&path, DIM, true, &params, 1).unwrap();
        assert_eq!(ids.len(), 1000 - 300 + 150 + 1);
        torn.add(50_000, &row(50_000)).unwrap();
        let want = answers(&torn);
        drop(torn);
        let (again, ids) = Index::load(&path, DIM, true, &params, 1).unwrap();
        assert!(ids.contains(&50_000));
        assert_eq!(want, answers(&again));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn searches_beside_one_writer_never_see_a_removed_id() {
        use std::sync::atomic::AtomicU64;
        let ix = churned(false);
        // ids below `gone` have been removed, and their remove has returned
        let gone = AtomicU64::new(300);
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| {
                    while !stop.load(Ordering::Relaxed) {
                        let below = gone.load(Ordering::SeqCst);
                        for (id, d) in ix.search(&row(below), 10, 40).unwrap() {
                            assert!(id >= below && d.is_finite(), "removed id {id} came back");
                        }
                    }
                });
            }
            for i in 300..1000 {
                ix.remove(i).unwrap();
                gone.store(i + 1, Ordering::SeqCst);
                ix.maintain(0).unwrap();
                ix.add(40_000 + i, &row(40_000 + i)).unwrap();
            }
            stop.store(true, Ordering::Relaxed);
        });
    }
}
