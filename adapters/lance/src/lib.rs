//! Lance (Apache-2.0, the version in `PIN`) behind the C interface of include/bakeoff.h. The index is IVF-HNSW-SQ (the HNSW graph
//! with 8-bit scalar codes) or, with `quantization` none, IVF-HNSW-FLAT (the graph with float32 vectors), over a Lance dataset in a local directory, with a B-tree index on `id`. Only the library's public calls.
//!
//! How the library stores writes: every write commits a new version of the dataset. `bk_add` appends a fragment of one row, `bk_update` is a
//! `merge_insert` on `id` (one commit: the old row is marked deleted and the new one appended), `bk_remove` is `Dataset::delete("id = N")`, which writes
//! a deletion file for the fragment; no data or index file is rewritten. A search uses the index for the indexed fragments, scans the fragments that no
//! index covers yet exactly, and masks deleted rows, so writes are visible when the call returns and deleted rows are never returned.
//!
//! `bk_maintain` is Lance's own maintenance, in the order LanceDB's `optimize` uses: `compact_files` (rewrites small fragments and fragments with more
//! than 10 percent deleted rows), `optimize_indices` (brings the new rows into the vector and id indexes) and `cleanup_old_versions` (removes the files
//! of old versions, here those older than `keep_versions_s`). It runs once `optimize_every` writes are pending (default 100: LanceDB advises optimizing after 20 changing operations or 100,000 changed
//! rows, and a check at 100,000 vectors did best at 100 among 20, 100 and 1,000). `optimize_indices` appends one delta segment per call, so past
//! `max_deltas` (8) the deltas are merged into one. It runs beside writes and searches, as
//! Lance allows concurrent writers: a maintenance step whose commit loses against the writes (a compaction against a delete in one of its fragments,
//! or retries that time out after 30 s) is counted in the stats and tried again at the next call. The library has no time budget for these steps, so
//! `bk_maintain`'s is not kept: it runs on the second thread. Lance sizes its own compute pool from the CPUs the process sees; set `LANCE_CPU_THREADS` to
//! hold it to the build threads.
//!
//! Not used: the MemWAL write path (`dataset::mem_wal`). It buffers writes in memory tables, and the library has no built-in job that folds them back
//! into the table and its index.
//!
//! The adapter adds no filter of its own: an id that the library returned after its delete would reach the driver.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use arrow_array::cast::AsArray;
use arrow_array::types::{Float32Type, UInt64Type};
use arrow_array::{
    FixedSizeListArray, Float32Array, RecordBatch, RecordBatchIterator, RecordBatchReader,
    UInt64Array,
};
use arrow_schema::{ArrowError, DataType, Field, Schema};
use lance::Dataset;
use lance::dataset::optimize::{CompactionOptions, compact_files};
use lance::dataset::{MergeInsertBuilder, WhenMatched, WhenNotMatched, WriteParams};
use lance::index::DatasetIndexExt;
use lance::index::vector::VectorIndexParams;
use lance_index::IndexType;
use lance_index::optimize::OptimizeOptions;
use lance_index::scalar::ScalarIndexParams;
use lance_index::vector::hnsw::builder::HnswBuildParams;
use lance_index::vector::ivf::IvfBuildParams;
use lance_index::vector::sq::builder::SQBuildParams;
use lance_linalg::distance::MetricType;

#[path = "../../rust-shim/cpu.rs"]
mod cpu;
#[path = "../../rust-shim/shim.rs"]
mod shim;
use shim::{Backend, E_IO, Params, R, arg, internal};

const VECTOR_INDEX: &str = "vector_idx";
const ID_INDEX: &str = "id_idx";
/// The adapter's one file in a saved index: the metric.
const METRIC_FILE: &str = "bk-metric";
/// Rows of one record batch of the bulk load.
const BUILD_BATCH: usize = 10_000;

#[derive(Clone, Copy)]
struct Settings {
    flat: bool,
    m: usize,
    ef_construction: usize,
    partitions: usize,
    nprobes: usize,
    refine: bool,
    optimize_every: u64,
    max_deltas: usize,
    keep_versions_s: u64,
}

pub struct Lance {
    rt: tokio::runtime::Runtime,
    uri: String,
    dim: usize,
    cosine: bool,
    set: Settings,
    /// The handle that writes and searches go through; `None` until the first row.
    data: Mutex<Option<Dataset>>,
    /// Held shared by a search or stats call while it reads its snapshot, and alone by the removal of old versions' files.
    readers: RwLock<()>,
    pending: AtomicU64,
    maintains: AtomicU64,
    maintain_ms: AtomicU64,
    conflicts: AtomicU64,
    fragments_removed: AtomicU64,
    /// last, so that the dataset is closed before its directory is removed
    dir: shim::WorkDir,
}

fn settings(o: &Params) -> R<Settings> {
    let quant = shim::text(o, "quantization", "sq8")?;
    if quant != "sq8" && quant != "none" {
        return arg("params: `quantization` is sq8 (IVF_HNSW_SQ) or none (IVF_HNSW_FLAT, float32)");
    }
    let s = Settings {
        flat: quant == "none",
        m: shim::num(o, "m", 16.0)? as usize,
        ef_construction: shim::num(o, "ef_construction", 200.0)? as usize,
        partitions: shim::num(o, "partitions", 1.0)? as usize,
        nprobes: shim::num(o, "nprobes", 1.0)? as usize,
        refine: shim::flag(o, "rescore", true)?,
        optimize_every: shim::num(o, "optimize_every", 100.0)? as u64,
        max_deltas: shim::num(o, "max_deltas", 8.0)? as usize,
        keep_versions_s: shim::num(o, "keep_versions_s", 10.0)? as u64,
    };
    if s.m == 0
        || s.ef_construction == 0
        || s.partitions == 0
        || s.nprobes == 0
        || s.optimize_every == 0
    {
        return arg(
            "params: m, ef_construction, partitions, nprobes and optimize_every are positive",
        );
    }
    Ok(s)
}

fn schema(dim: usize) -> Arc<Schema> {
    let item = Arc::new(Field::new("item", DataType::Float32, true));
    Arc::new(Schema::new(vec![
        Field::new("id", DataType::UInt64, false),
        Field::new("vector", DataType::FixedSizeList(item, dim as i32), false),
    ]))
}

fn batch(dim: usize, ids: &[u64], vectors: &[f32]) -> Result<RecordBatch, ArrowError> {
    let item = Arc::new(Field::new("item", DataType::Float32, true));
    let values = Arc::new(Float32Array::from(vectors.to_vec()));
    let list = FixedSizeListArray::try_new(item, dim as i32, values, None)?;
    RecordBatch::try_new(
        schema(dim),
        vec![Arc::new(UInt64Array::from(ids.to_vec())), Arc::new(list)],
    )
}

type Batches = RecordBatchIterator<std::vec::IntoIter<Result<RecordBatch, ArrowError>>>;
fn reader(dim: usize, batches: Vec<RecordBatch>) -> Batches {
    RecordBatchIterator::new(
        batches.into_iter().map(Ok).collect::<Vec<_>>().into_iter(),
        schema(dim),
    )
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

/// The commit of a maintenance step gave up because the writes beside it kept winning: the step is tried again at the next call.
fn lost_to_writers(e: &lance::Error) -> bool {
    matches!(
        e,
        lance::Error::RetryableCommitConflict { .. } | lance::Error::TooMuchWriteContention { .. }
    )
}

fn runtime(threads: usize) -> R<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(threads)
        .enable_all()
        .build()
        .map_err(internal("tokio"))
}

impl Lance {
    fn new(o: &Params, dim: usize, cosine: bool, threads: usize) -> R<Self> {
        let set = settings(o)?;
        let dir = shim::WorkDir::new(o, "bk-lance")?;
        let uri = dir.path().join("data.lance").to_string_lossy().into_owned();
        Ok(Lance {
            rt: runtime(threads)?,
            dir,
            uri,
            dim,
            cosine,
            set,
            data: Mutex::new(None),
            readers: RwLock::new(()),
            pending: AtomicU64::new(0),
            maintains: AtomicU64::new(0),
            maintain_ms: AtomicU64::new(0),
            conflicts: AtomicU64::new(0),
            fragments_removed: AtomicU64::new(0),
        })
    }

    fn data(&self) -> MutexGuard<'_, Option<Dataset>> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Writes the first rows of an empty index: creates the dataset.
    fn create(&self, batches: impl RecordBatchReader + Send + 'static) -> R<Dataset> {
        self.rt
            .block_on(Dataset::write(
                batches,
                self.uri.as_str(),
                Some(WriteParams::default()),
            ))
            .map_err(internal("write"))
    }

    fn metric_name(&self) -> &'static str {
        if self.cosine { "cosine" } else { "l2" }
    }

    fn metric(&self) -> MetricType {
        if self.cosine {
            MetricType::Cosine
        } else {
            MetricType::L2
        }
    }

    fn index(&self, ds: &mut Dataset) -> R<()> {
        let s = self.set;
        let hnsw = HnswBuildParams::default()
            .num_edges(s.m)
            .ef_construction(s.ef_construction);
        let ivf = IvfBuildParams::new(s.partitions);
        let params = if s.flat {
            VectorIndexParams::ivf_hnsw(self.metric(), ivf, hnsw)
        } else {
            VectorIndexParams::with_ivf_hnsw_sq_params(
                self.metric(),
                ivf,
                hnsw,
                SQBuildParams::default(),
            )
        };
        self.rt.block_on(async {
            ds.create_index(
                &["vector"],
                IndexType::Vector,
                Some(VECTOR_INDEX.into()),
                &params,
                true,
            )
            .await
            .map_err(internal("vector index"))?;
            ds.create_index(
                &["id"],
                IndexType::BTree,
                Some(ID_INDEX.into()),
                &ScalarIndexParams::default(),
                true,
            )
            .await
            .map_err(internal("id index"))?;
            Ok(())
        })
    }

    fn cleanup(&self, ds: &Dataset, older_than_s: u64, unverified: bool) -> R<()> {
        let older = chrono::Duration::seconds(older_than_s as i64);
        self.rt
            .block_on(ds.cleanup_old_versions(older, Some(unverified), Some(false)))
            .map(|_| ())
            .map_err(internal("cleanup_old_versions"))
    }
}

impl Backend for Lance {
    const NAME: &'static str = "lance";

    fn capabilities() -> serde_json::Value {
        serde_json::json!({
            "name": "lance", "version": env!("LANCE_VERSION"), "commit": env!("LANCE_CHECKSUM"), "license": "Apache-2.0", "language": "rust",
            "metrics": ["l2", "cosine"], "code_widths": [8, 32],
            "code_note": "IVF-HNSW-SQ, 8-bit scalar codes in the index (quantization sq8), or IVF-HNSW-FLAT, float32 (quantization none); rows that no index covers yet are scanned as float32",
            "rerank": "fp32 from the data files, k times (ef / k rounded down) candidates (rescore true, default); codes only (rescore false)",
            "vectors": "disk", "borrows_vectors": false,
            "native_update": true, "native_delete": true,
            "delete_note": "Dataset::delete writes a deletion file that searches mask; the space comes back when bk_maintain compacts a fragment with more than 10 percent deleted rows, updates the indexes and removes old versions",
            "filters": true, "add_before_build": true, "maintain": true, "maintain_concurrent": true, "persist": true,
            "effort_name": "ef of the HNSW search; with rescore also refine_factor = ef / k rounded down (at least 1), so k times that many candidates are rescored",
            "effort_grid": [10, 16, 24, 32, 48, 64, 96, 128, 192, 256, 384, 512, 768], "effort_auto": false, "abi": 1, "cpu_features": cpu::cpu_features()
        })
    }

    fn open(dim: usize, cosine: bool, o: &Params, threads: usize) -> R<Self> {
        Lance::new(o, dim, cosine, threads)
    }

    fn load(
        path: &Path,
        dim: usize,
        cosine: bool,
        o: &Params,
        threads: usize,
    ) -> R<(Self, Vec<u64>)> {
        let this = Lance::new(o, dim, cosine, threads)?;
        let io = |e: String| (E_IO, e);
        copy_tree(path, Path::new(&this.uri))
            .map_err(|e| io(format!("copy {}: {e}", path.display())))?;
        let ds = this
            .rt
            .block_on(Dataset::open(&this.uri))
            .map_err(|e| io(format!("open: {e}")))?;
        let arrow: Schema = ds.schema().into();
        let saved = match arrow.field_with_name("vector").map(|f| f.data_type()) {
            Ok(DataType::FixedSizeList(_, d)) => *d as usize,
            _ => return Err(io("no vector column".into())),
        };
        if saved != dim {
            return arg("dim differs from the saved index");
        }
        let metric = std::fs::read_to_string(Path::new(&this.uri).join(METRIC_FILE))
            .map_err(|e| io(format!("{METRIC_FILE}: {e}")))?;
        if metric != this.metric_name() {
            return arg("metric differs from the saved index");
        }
        let ids = this.rt.block_on(async {
            let mut scan = ds.scan();
            scan.project(&["id"])?;
            scan.try_into_batch().await
        });
        let ids = ids.map_err(internal("scan"))?;
        let ids = match ids.column_by_name("id") {
            Some(c) => c.as_primitive::<UInt64Type>().values().to_vec(),
            None => return Err(io("no id column".into())),
        };
        *this.data() = Some(ds);
        Ok((this, ids))
    }

    fn build(&self, ids: &[u64], vectors: &[f32]) -> R<()> {
        let dim = self.dim;
        let (n, id_at, vector_at) = (ids.len(), ids.as_ptr() as usize, vectors.as_ptr() as usize);
        // one batch is made when the writer asks for it, so the load holds no second copy of all the vectors
        let batches = (0..n).step_by(BUILD_BATCH).map(move |from| {
            let len = BUILD_BATCH.min(n - from);
            // SAFETY: `create` returns only after the write has finished, so the caller's slices outlive every batch; each batch copies its part
            let (i, v) = unsafe {
                (
                    std::slice::from_raw_parts((id_at as *const u64).add(from), len),
                    std::slice::from_raw_parts(
                        (vector_at as *const f32).add(from * dim),
                        len * dim,
                    ),
                )
            };
            batch(dim, i, v)
        });
        let mut ds = self.create(RecordBatchIterator::new(batches, schema(dim)))?;
        self.index(&mut ds)?;
        *self.data() = Some(ds);
        Ok(())
    }

    fn add(&self, id: u64, v: &[f32]) -> R<()> {
        let b = batch(self.dim, &[id], v).map_err(internal("batch"))?;
        let mut data = self.data();
        match data.as_mut() {
            Some(ds) => self
                .rt
                .block_on(ds.append(reader(self.dim, vec![b]), None))
                .map_err(internal("append"))?,
            None => *data = Some(self.create(reader(self.dim, vec![b]))?),
        }
        self.pending.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn update(&self, id: u64, v: &[f32]) -> R<()> {
        let b = batch(self.dim, &[id], v).map_err(internal("batch"))?;
        let mut data = self.data();
        let ds = data
            .as_mut()
            .ok_or((shim::E_STATE, "no rows".to_string()))?;
        let new = self.rt.block_on(async {
            let job = MergeInsertBuilder::try_new(Arc::new(ds.clone()), vec!["id".into()])?
                .when_matched(WhenMatched::UpdateAll)
                .when_not_matched(WhenNotMatched::InsertAll)
                .try_build()?;
            job.execute_reader(reader(self.dim, vec![b])).await
        });
        let (new, _) = new.map_err(internal("merge_insert"))?;
        *ds = new.as_ref().clone();
        self.pending.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn remove(&self, id: u64) -> R<()> {
        let mut data = self.data();
        let ds = data
            .as_mut()
            .ok_or((shim::E_STATE, "no rows".to_string()))?;
        let done = self
            .rt
            .block_on(ds.delete(&format!("id = {id}")))
            .map_err(internal("delete"))?;
        if done.num_deleted_rows != 1 {
            return Err((
                shim::E_INTERNAL,
                format!("delete of id {id} removed {} rows", done.num_deleted_rows),
            ));
        }
        self.pending.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn search(&self, q: &[f32], k: usize, effort: usize) -> R<Vec<(u64, f32)>> {
        let _reading = self.readers.read().unwrap_or_else(|e| e.into_inner());
        let Some(ds) = self.data().clone() else {
            return Ok(Vec::new());
        };
        let query = Float32Array::from(q.to_vec());
        let out = self.rt.block_on(async {
            let mut scan = ds.scan();
            scan.nearest("vector", &query, k)?;
            scan.ef(effort.max(k));
            scan.nprobes(self.set.nprobes);
            scan.distance_metric(self.metric());
            if self.set.refine {
                scan.refine((effort / k).max(1) as u32);
            }
            scan.project(&["id", "_distance"])?;
            scan.try_into_batch().await
        });
        let out = out.map_err(internal("search"))?;
        let (Some(ids), Some(dist)) = (out.column_by_name("id"), out.column_by_name("_distance"))
        else {
            return Err((
                shim::E_INTERNAL,
                "search result without id or _distance".into(),
            ));
        };
        let ids = ids.as_primitive::<UInt64Type>();
        let dist = dist.as_primitive::<Float32Type>();
        Ok(ids
            .values()
            .iter()
            .copied()
            .zip(dist.values().iter().copied())
            .collect())
    }

    fn maintain(&self, _budget_us: u64) -> R<bool> {
        let pending = self.pending.load(Ordering::SeqCst);
        if pending < self.set.optimize_every {
            return Ok(false);
        }
        // a snapshot: writes and searches go on through the handle in `data`
        let Some(mut ds) = self.data().clone() else {
            return Ok(false);
        };
        let t = std::time::Instant::now();
        let mut lost = false;
        let result: lance::Result<()> = self.rt.block_on(async {
            ds.checkout_latest().await?;
            match compact_files(&mut ds, CompactionOptions::default(), None).await {
                Ok(m) => {
                    self.fragments_removed
                        .fetch_add(m.fragments_removed as u64, Ordering::Relaxed);
                }
                Err(e) if lost_to_writers(&e) => {
                    lost = true;
                    self.conflicts.fetch_add(1, Ordering::Relaxed);
                    ds.checkout_latest().await?;
                }
                Err(e) => return Err(e),
            }
            // the library's default appends one delta segment per call and every search visits each of them, so past `max_deltas` the deltas are
            // merged into one; the segment of the bulk load stays as it is
            let segments = ds.load_indices_by_name(VECTOR_INDEX).await?.len();
            let options = if segments > self.set.max_deltas + 1 {
                OptimizeOptions::merge(segments - 1)
            } else {
                OptimizeOptions::default()
            };
            match ds.optimize_indices(&options).await {
                Ok(()) => {}
                Err(e) if lost_to_writers(&e) => {
                    lost = true;
                    self.conflicts.fetch_add(1, Ordering::Relaxed);
                }
                Err(e) => return Err(e),
            }
            ds.checkout_latest().await
        });
        result.map_err(internal("maintenance"))?;
        if let Some(writer) = self.data().as_mut() {
            self.rt
                .block_on(writer.checkout_latest())
                .map_err(internal("checkout_latest"))?;
        }
        {
            let _alone = self.readers.write().unwrap_or_else(|e| e.into_inner());
            self.cleanup(&ds, self.set.keep_versions_s, false)?;
        }
        // a step that lost against the writes leaves the count, so the next call tries again
        if !lost {
            self.pending.fetch_sub(pending, Ordering::SeqCst);
        }
        self.maintains.fetch_add(1, Ordering::Relaxed);
        self.maintain_ms
            .fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);
        Ok(true)
    }

    fn stats(&self) -> serde_json::Value {
        let _reading = self.readers.read().unwrap_or_else(|e| e.into_inner());
        let ds = self.data().clone();
        let (mut fragments, mut vector_index) = (0, serde_json::Value::Null);
        if let Some(ds) = ds {
            fragments = ds.get_fragments().len();
            if let Ok(s) = self.rt.block_on(ds.index_statistics(VECTOR_INDEX))
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&s)
            {
                vector_index = serde_json::json!({"segments": v["num_indices"], "indexed_rows": v["num_indexed_rows"], "unindexed_rows": v["num_unindexed_rows"]});
            }
        }
        serde_json::json!({
            "fragments": fragments, "vector_index": vector_index, "code_bits": if self.set.flat { 32 } else { 8 }, "rescore": self.set.refine,
            "m": self.set.m, "m0": self.set.m * 2, "ef_construction": self.set.ef_construction, "partitions": self.set.partitions,
            "optimize_every": self.set.optimize_every, "max_deltas": self.set.max_deltas, "maintenance_runs": self.maintains.load(Ordering::Relaxed),
            "maintenance_ms": self.maintain_ms.load(Ordering::Relaxed), "commit_conflicts": self.conflicts.load(Ordering::Relaxed),
            "fragments_compacted": self.fragments_removed.load(Ordering::Relaxed), "dir_bytes": shim::dir_bytes(self.dir.path()),
        })
    }

    fn save(&self, path: &Path) -> R<()> {
        let mut data = self.data();
        let ds = data
            .as_mut()
            .ok_or((shim::E_STATE, "no rows".to_string()))?;
        self.rt
            .block_on(ds.checkout_latest())
            .map_err(internal("checkout_latest"))?;
        // save runs alone (header), so every file of an old version can go
        self.cleanup(ds, 0, true)?;
        copy_tree(Path::new(&self.uri), path)
            .and_then(|()| std::fs::write(path.join(METRIC_FILE), self.metric_name()))
            .map_err(|e| (E_IO, format!("copy: {e}")))
    }
}

export!(Lance);
