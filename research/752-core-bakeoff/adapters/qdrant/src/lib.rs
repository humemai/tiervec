//! Qdrant's index behind the C interface of include/bakeoff.h (humemai/tiervec#752), through the crate `qdrant-edge` (Apache-2.0): the segment, HNSW,
//! quantization and optimizer code of the Qdrant server, in process, as an `EdgeShard` in a directory. The server's network, consensus and background
//! workers are not in it; optimization runs when the caller asks for it (`EdgeShard::optimize`), which is `bk_maintain` here.
//!
//! How the library stores writes (its code, version in `PIN`): new and changed points go into one appendable segment with no graph, scanned by its `tq8` codes (in float32 with `sq8` or `none`);
//! `optimize` builds HNSW segments from it (above 10,000 KB of vectors), merges segments, and rebuilds a segment when more than 0.2 of its points
//! (and at least 1,000) are deleted (`vacuum`). A delete marks the point in every segment (`SegmentHolder`, `delete_points`); searches skip marked
//! points; the space comes back at a vacuum or merge. An update of a point in an immutable segment marks it there and writes the new version into the
//! appendable segment, so it is native and visible at once. Optimize runs beside writes (it puts proxy segments over the ones it rewrites), so
//! `maintain_concurrent` is true. The end of an optimize holds the library's update lock while it syncs the new segment, so writes wait for it.
//!
//! Replaced segments are released (files and memory) only by a flush. The server flushes in the background every 5 s; the public API of the
//! crate has only a synchronous flush, which holds the read lock of every segment while it syncs, so a write can wait for it. `bk_maintain`
//! therefore flushes only when an optimize has replaced something, and at most once in 5 s. Nothing else is synced while the stream runs:
//! without a write-ahead log the writes since the last flush are durable at `bk_save`, as with the other adapters. The interface has no call that
//! says the stream is over, but with `maintain_concurrent` the driver calls `bk_maintain` on a second thread during the stream and on its own
//! thread (the one that opened the index) only in the drain after it, so a `bk_maintain` on that thread flushes what is owed without the 5 s
//! wait. (Saying "there is work" until the 5 s are over instead would make the driver spin on it.)
//!
//! `full_cleanups` in `bk_stats` counts the optimizes that replaced a segment that already had a graph (a vacuum, a merge, or an indexing that
//! takes a built segment in with it), told from the library's list of live segments before and after; `full_cleanup_ms` is their wall time and
//! `full_cleanup_cpu_ms` the CPU of the process during them without the driver thread, an upper bound when searches run beside them.
//!
//! Defaults are the library's: the graph builder `auto` (PiPNN for large segments, HNSW for the rest), indexing effort `medium`, no rescoring
//! of the 8-bit codes.
//!
//! `quantization` `tq1tq8` is the library's look at 1-bit codes followed by a check at 8 bits, with no float32 vector anywhere: the vectors are
//! stored as TurboQuant 8 bit (`datatype: turbo8`), the graph and the unindexed segment are searched by TurboQuant 1-bit codes beside them, and
//! what the search returns is scored again from the 8-bit store (the library's default for 1-bit codes). The library's default oversampling is
//! none: only the `k` results of the 1-bit search are scored again; `oversampling` (a factor, or `beam` for `ef` / `k`) asks for more. The one departure is where the graph links live: on the heap (`memory: pinned`) and not in a mapped file, so that they
//! count as the index's own memory.
//!
//!
//! `quantization` `tq8only` is that 8-bit store with nothing beside it: the graph is built on it and it is searched directly.
//! A search runs on the calling thread (`search_threads` 1, the crate's inline path); more threads search the segments in the crate's pool.
//! `malloc_trim(0)` runs after the build and after the flush that releases replaced segments.
//!
//! The adapter adds no filter of its own: an id that the library returned after its delete would reach the driver.

#[path = "../../rust-shim/cpu.rs"]
mod cpu;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use qdrant_edge::{
    Condition, CreateIndex, Distance, EdgeConfig, EdgeShard, EdgeVectorParams, FieldCondition,
    FieldIndexOperations, Filter, HnswIndexConfig, IndexingAlgorithm, IndexingEffort, JsonPath,
    Match, MatchValue, Memory, NamedQuery, Payload, PayloadFieldSchema, PayloadSchemaType, PointId,
    PointInsertOperations, PointOperations, PointStructPersisted, QuantizationSearchParams,
    QueryEnum, RetrieveRequestBuilder, ScalarQuantizationConfig, ScalarType, ScrollRequestBuilder,
    SearchParams, SearchRequest, UpdateOperation, ValueVariants, VectorInternal,
    VectorStorageDatatype, VectorStructInternal, VectorStructPersisted, WithVector,
};

#[path = "../../rust-shim/shim.rs"]
mod shim;
use shim::{
    Backend, ByBatch, BySource, E_IO, Filtered, FilteredBySource, InDir, Params, R, arg, internal,
};

/// The payload field that holds a row's owner.
const OWNER: &str = "owner";

const VECTOR: &str = qdrant_edge::DEFAULT_VECTOR_NAME;
const BUILD_BATCH: usize = 10_000;
/// The server's `flush_interval_sec`.
const FLUSH_EVERY: Duration = Duration::from_secs(5);

#[derive(Clone)]
struct Settings {
    m: usize,
    /// `None`: the library derives it from the indexing effort. PiPNN does not read it.
    ef_construct: Option<usize>,
    /// `None`: the library's default, `medium`
    effort: Option<IndexingEffort>,
    /// quantized codes (TurboQuant 8 bit, or int8 scalar with `sq8`)
    sq8: bool,
    tq8: bool,
    /// 1-bit codes in front of a TurboQuant 8-bit vector store (no float32)
    tq1tq8: bool,
    /// a TurboQuant 8-bit vector store and nothing beside it (no float32, no second codes)
    tq8only: bool,
    /// threads of the library's search pool; 1 searches on the calling thread
    search_threads: usize,
    oversampling: Oversampling,
    quantile: f32,
    rescore: bool,
    algorithm: IndexingAlgorithm,
    wal: bool,
    vectors_cold: bool,
    segments: usize,
    /// KB of vectors above which a segment gets a graph, and below which a search scans instead; 0 keeps the library default (10,000 KB).
    /// Small values make the conformance test exercise the HNSW segments.
    indexing_threshold_kb: usize,
    full_scan_threshold_kb: usize,
}

/// How many candidates of the search by codes are scored again, when they are (`rescore`).
#[derive(Clone, Copy)]
enum Oversampling {
    /// the library's default: none, so `k`
    Library,
    /// the whole beam: `ef` / `k`
    Beam,
    Times(f64),
}

#[repr(C)]
struct Timespec {
    s: i64,
    n: i64,
}
unsafe extern "C" {
    fn clock_gettime(clock: i32, t: *mut Timespec) -> i32;
    fn pthread_self() -> usize;
    fn pthread_getcpuclockid(thread: usize, clock: *mut i32) -> i32;
}
const CLOCK_PROCESS_CPUTIME_ID: i32 = 2;

fn cpu_us(clock: i32) -> u64 {
    let mut t = Timespec { s: 0, n: 0 };
    // SAFETY: room for one timespec
    if unsafe { clock_gettime(clock, &mut t) } != 0 {
        return 0;
    }
    t.s as u64 * 1_000_000 + t.n as u64 / 1000
}

/// The thread that opened the index (the driver's) and its CPU clock.
struct Opener {
    id: ThreadId,
    clock: Option<i32>,
}

impl Opener {
    fn here() -> Self {
        let mut clock = 0;
        // SAFETY: the calling thread, and room for one clock id
        let ok = unsafe { pthread_getcpuclockid(pthread_self(), &mut clock) } == 0;
        Opener {
            id: std::thread::current().id(),
            clock: ok.then_some(clock),
        }
    }
}

/// Gives freed heap memory back to the kernel, as the tiervec adapter does after its build and merges.
fn trim_heap() {
    #[cfg(target_env = "gnu")]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: no pointers; glibc allows the call from any thread
        unsafe { malloc_trim(0) };
    }
}

pub struct Qdrant {
    // the shard is closed before its directory is removed: fields drop in this order
    shard: EdgeShard,
    dir: shim::WorkDir,
    cosine: bool,
    set: Settings,
    /// writes so far, and the value of it at the last optimize that found nothing to do
    writes: AtomicU64,
    idle_at: AtomicU64,
    optimizes: AtomicU64,
    optimize_ms: AtomicU64,
    flush_ms: AtomicU64,
    flushes: AtomicU64,
    /// set by an optimize that did work, cleared by the flush that releases what it replaced; with the time of the last flush
    unflushed: AtomicBool,
    flushed_at: Mutex<Instant>,
    opener: Opener,
    /// the segment directories as last listed (a new one is what an optimize that replaced something leaves)
    seen_dirs: Mutex<HashSet<std::ffi::OsString>>,
    build_flush_ms: AtomicU64,
    /// the live segments that have a graph, as of the last optimize that replaced something (the list is not read on the others)
    graphs: Mutex<HashSet<String>>,
    cleanups: AtomicU64,
    cleanup_ms: AtomicU64,
    cleanup_cpu_us: AtomicU64,
    /// the owner of every row of a filtered test: a write sends the whole point, so an update sends the owner again
    owners: Mutex<HashMap<u64, u32>>,
    /// set once the payload index of the owner exists
    indexed: AtomicBool,
}

fn settings(o: &Params) -> R<Settings> {
    let quant = shim::text(o, "quantization", "tq8")?;
    let tq8 = quant == "tq8";
    let tq1tq8 = quant == "tq1tq8";
    let tq8only = quant == "tq8only";
    let sq8 = match quant.as_str() {
        "sq8" | "tq8" | "tq1tq8" => true,
        "none" | "tq8only" => false,
        _ => return arg("params: `quantization` is tq8, tq8only, sq8, tq1tq8, or none"),
    };
    if !sq8 && shim::flag(o, "rescore", false)? {
        return arg("params: `rescore` needs tq8, sq8, or tq1tq8");
    }
    // the library's defaults: no second look at full vectors after 8-bit codes, a second look at the 8-bit store after 1-bit codes
    let rescore = sq8 && shim::flag(o, "rescore", tq1tq8)?;
    let oversampling = match o.get("oversampling") {
        // float32 rescoring takes the whole beam unless told otherwise
        None | Some(serde_json::Value::Null) if tq1tq8 => Oversampling::Library,
        None | Some(serde_json::Value::Null) => Oversampling::Beam,
        Some(serde_json::Value::String(s)) if s == "beam" => Oversampling::Beam,
        Some(v) => match v.as_f64() {
            Some(f) if f >= 1.0 => Oversampling::Times(f),
            _ => return arg("params: `oversampling` is a number of at least 1, or \"beam\""),
        },
    };
    let algorithm = match shim::text(o, "indexing_algorithm", "auto")?.as_str() {
        "hnsw" => IndexingAlgorithm::Hnsw,
        "auto" => IndexingAlgorithm::Auto,
        _ => return arg("params: `indexing_algorithm` is hnsw or auto"),
    };
    let effort = match shim::text(o, "indexing_effort", "")?.as_str() {
        "" => None,
        "low" => Some(IndexingEffort::Low),
        "medium" => Some(IndexingEffort::Medium),
        "high" => Some(IndexingEffort::High),
        "xhigh" => Some(IndexingEffort::XHigh),
        _ => return arg("params: `indexing_effort` is low, medium, high, or xhigh"),
    };
    let ef_construct = match o.get("ef_construct") {
        None | Some(serde_json::Value::Null) => None,
        Some(_) => Some(shim::num(o, "ef_construct", 0.0)? as usize),
    };
    if !rescore && o.get("oversampling").is_some_and(|v| !v.is_null()) {
        return arg("params: `oversampling` has an effect only with `rescore`");
    }
    let s = Settings {
        m: shim::num(o, "m", 16.0)? as usize,
        ef_construct,
        effort,
        sq8,
        tq8,
        tq1tq8,
        tq8only,
        search_threads: shim::num(o, "search_threads", 1.0)? as usize,
        oversampling,
        quantile: shim::num(o, "quantile", 0.99)? as f32,
        rescore,
        algorithm,
        wal: shim::flag(o, "wal", false)?,
        // codes only: the float32 vectors are read by no search, so they are not loaded into memory either
        // (the 8-bit store of `tq1tq8` is read by every search, so it stays in memory)
        vectors_cold: shim::flag(o, "vectors_cold", sq8 && !rescore && !tq1tq8)?,
        segments: shim::num(o, "segments", 0.0)? as usize,
        indexing_threshold_kb: shim::num(o, "indexing_threshold_kb", 0.0)? as usize,
        full_scan_threshold_kb: shim::num(o, "full_scan_threshold_kb", 0.0)? as usize,
    };
    if quant != "sq8" && o.get("quantile").is_some_and(|v| !v.is_null()) {
        return arg("params: `quantile` is a setting of the int8 codes (`quantization` sq8) only");
    }
    if s.search_threads == 0 {
        return arg("params: `search_threads` is positive");
    }
    if s.m == 0 || s.ef_construct == Some(0) || !(0.5..=1.0).contains(&s.quantile) {
        return arg("params: m and ef_construct are positive, quantile is 0.5 to 1");
    }
    Ok(s)
}

#[allow(deprecated)]
fn config(dim: usize, cosine: bool, s: &Settings, threads: usize) -> EdgeConfig {
    let distance = if cosine {
        Distance::Cosine
    } else {
        Distance::Euclid
    };
    let mut vector = EdgeVectorParams::builder(dim, distance).build();
    if s.tq1tq8 || s.tq8only {
        vector.datatype = Some(VectorStorageDatatype::Turbo8);
    }
    if s.vectors_cold {
        vector.memory = Some(Memory::Cold);
    }
    let mut c = EdgeConfig {
        vectors: HashMap::from([(VECTOR.to_string(), vector)]),
        hnsw_config: Some(HnswIndexConfig {
            m: s.m,
            ef_construct: s.ef_construct,
            max_indexing_threads: threads,
            indexing_algorithm: Some(s.algorithm),
            indexing_effort: s.effort,
            memory: Some(Memory::Pinned),
            ..Default::default()
        }),
        max_search_threads: Some(s.search_threads),
        wal_enabled: Some(s.wal),
        ..Default::default()
    };
    if s.tq1tq8 {
        c.quantization_config = serde_json::from_value(
            serde_json::json!({"turbo": {"bits": "bits1", "memory": "pinned"}}),
        )
        .expect("qdrant-edge reads its own TurboQuant config");
    } else if s.tq8 {
        // TurboQuant with 8 bits (a byte a component in -127 to 127 after a fixed rotation, and one f32 scale a vector). The crate does not
        // export the types, so the config is read through their public Deserialize.
        c.quantization_config = serde_json::from_value(
            serde_json::json!({"turbo": {"bits": "bits8", "memory": "pinned"}}),
        )
        .expect("qdrant-edge reads its own TurboQuant config");
    } else if s.sq8 {
        c.quantization_config = Some(
            ScalarQuantizationConfig {
                r#type: ScalarType::Int8,
                quantile: Some(s.quantile),
                always_ram: None,
                memory: Some(Memory::Pinned),
            }
            .into(),
        );
    }
    if s.segments > 0 || s.indexing_threshold_kb > 0 {
        let mut o = c.optimizers();
        o.default_segment_number = (s.segments > 0).then_some(s.segments);
        o.indexing_threshold = (s.indexing_threshold_kb > 0).then_some(s.indexing_threshold_kb);
        c.optimizers = Some(o);
    }
    if s.full_scan_threshold_kb > 0
        && let Some(h) = c.hnsw_config.as_mut()
    {
        h.full_scan_threshold = s.full_scan_threshold_kb;
    }
    c
}

fn owner_path() -> R<JsonPath> {
    OWNER
        .parse()
        .map_err(|()| (shim::E_INTERNAL, "the path of the owner field".to_string()))
}

fn point(id: u64, v: &[f32], owner: Option<u32>) -> PointStructPersisted {
    PointStructPersisted {
        id: PointId::NumId(id),
        vector: VectorStructPersisted::Single(v.to_vec()),
        payload: owner.map(|tag| {
            let mut m = serde_json::Map::new();
            m.insert(OWNER.to_string(), tag.into());
            Payload(m)
        }),
    }
}

/// Bytes of the files of the full vectors under a shard directory: those below a `vector_storage*` directory whose name (and whose
/// directories below it) do not say `quantized` (the library writes the codes into the same directory as the originals).
fn original_bytes(dir: &Path, in_storage: bool) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let storage = in_storage || name.starts_with("vector_storage");
            match e.metadata() {
                // not the codes, and not the flags of deleted rows
                Ok(_) if name.contains("quantized") || name == "deleted" => 0,
                Ok(m) if m.is_dir() => original_bytes(&e.path(), storage),
                // in blocks, as the driver counts the size they are a part of
                Ok(m) if in_storage => std::os::unix::fs::MetadataExt::blocks(&m) * 512,
                _ => 0,
            }
        })
        .sum()
}

/// A file with its holes kept: `std::fs::copy` writes them out as zeros, and the size on disk is counted in blocks.
fn copy_sparse(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn lseek(fd: i32, offset: i64, whence: i32) -> i64;
    }
    const SEEK_DATA: i32 = 3;
    const SEEK_HOLE: i32 = 4;
    const ENXIO: i32 = 6;
    let mut src = std::fs::File::open(from)?;
    let mut dst = std::fs::File::create(to)?;
    let len = src.metadata()?.len();
    dst.set_len(len)?;
    let mut at = 0i64;
    while (at as u64) < len {
        // SAFETY: an open file; no pointers
        let data = unsafe { lseek(src.as_raw_fd(), at, SEEK_DATA) };
        if data < 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(ENXIO) {
                break; // a hole to the end
            }
            return Err(e);
        }
        // SAFETY: as above
        let hole = unsafe { lseek(src.as_raw_fd(), data, SEEK_HOLE) };
        if hole < 0 {
            return Err(std::io::Error::last_os_error());
        }
        src.seek(SeekFrom::Start(data as u64))?;
        dst.seek(SeekFrom::Start(data as u64))?;
        std::io::copy(&mut (&src).take((hole - data) as u64), &mut dst)?;
        at = hole;
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &target)?;
        } else {
            copy_sparse(&e.path(), &target)?;
        }
    }
    Ok(())
}

impl Qdrant {
    /// Opens the shard in `data`, which lies in `dir`, and lists its ids.
    fn load_at(
        data: &Path,
        dir: shim::WorkDir,
        dim: usize,
        cosine: bool,
        set: Settings,
        _threads: usize,
    ) -> R<(Self, Vec<u64>)> {
        let mut shard = EdgeShard::load(data, None).map_err(|e| (E_IO, format!("load: {e}")))?;
        {
            let c = shard.config();
            let want = if cosine {
                Distance::Cosine
            } else {
                Distance::Euclid
            };
            match c.vectors.get(VECTOR) {
                Some(v) if v.size == dim && v.distance == want => {}
                _ => return arg("dim or metric differ from the saved index"),
            }
            // the codes and the store are the saved index's: other params would search it as something it is not
            let asked = config(dim, cosine, &set, _threads);
            if c.quantization_config != asked.quantization_config
                || c.vectors.get(VECTOR).map(|v| v.datatype)
                    != asked.vectors.get(VECTOR).map(|v| v.datatype)
            {
                return arg("params: `quantization` differs from the saved index");
            }
        }
        // the saved config sizes the search pool: open again with the asked size, and everything else as saved
        let saved = shard.config().clone();
        if saved.max_search_threads != Some(set.search_threads) {
            drop(shard);
            let asked = EdgeConfig {
                max_search_threads: Some(set.search_threads),
                ..saved
            };
            shard = EdgeShard::load(data, Some(asked)).map_err(|e| (E_IO, format!("load: {e}")))?;
        }
        let ids = Self::scroll_ids(&shard)?;
        let ix = Self::wrap(shard, dir, cosine, set);
        *ix.graphs.lock().unwrap_or_else(|e| e.into_inner()) = ix.graph_segments()?;
        Ok((ix, ids))
    }

    fn scroll_ids(shard: &EdgeShard) -> R<Vec<u64>> {
        let mut ids = Vec::new();
        let mut offset = None;
        loop {
            let mut req = ScrollRequestBuilder::new().limit(10_000);
            if let Some(at) = offset {
                req = req.offset(at);
            }
            let (records, next) = shard.scroll(req.build()).map_err(internal("scroll"))?;
            for r in records {
                if let PointId::NumId(id) = r.id {
                    ids.push(id);
                }
            }
            offset = next;
            if offset.is_none() {
                break;
            }
        }
        Ok(ids)
    }

    fn wrap(shard: EdgeShard, dir: shim::WorkDir, cosine: bool, set: Settings) -> Self {
        let ix = Qdrant {
            seen_dirs: Mutex::new(HashSet::new()),
            build_flush_ms: AtomicU64::new(0),
            shard,
            dir,
            cosine,
            set,
            writes: AtomicU64::new(1),
            idle_at: AtomicU64::new(0),
            optimizes: AtomicU64::new(0),
            optimize_ms: AtomicU64::new(0),
            flush_ms: AtomicU64::new(0),
            flushes: AtomicU64::new(0),
            unflushed: AtomicBool::new(false),
            flushed_at: Mutex::new(Instant::now()),
            opener: Opener::here(),
            graphs: Mutex::new(HashSet::new()),
            cleanups: AtomicU64::new(0),
            cleanup_ms: AtomicU64::new(0),
            cleanup_cpu_us: AtomicU64::new(0),
            owners: Mutex::new(HashMap::new()),
            indexed: AtomicBool::new(false),
        };
        *ix.seen_dirs.lock().unwrap_or_else(|e| e.into_inner()) = ix.segment_dirs();
        ix
    }

    fn upsert(&self, points: Vec<PointStructPersisted>) -> R<()> {
        let op = UpdateOperation::PointOperation(PointOperations::UpsertPoints(
            PointInsertOperations::PointsList(points),
        ));
        self.shard.update(op).map_err(internal("upsert"))?;
        self.writes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn owners(&self) -> std::sync::MutexGuard<'_, HashMap<u64, u32>> {
        self.owners.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The integer payload index of the owner field, made before the first tagged row so that the HNSW builds use it (Qdrant's documented
    /// way to filter: a payload index, from which its planner picks a plain or a graph search, with extra graph links per value).
    fn index_owner(&self) -> R<()> {
        if self.indexed.load(Ordering::SeqCst) {
            return Ok(());
        }
        let op =
            UpdateOperation::FieldIndexOperation(FieldIndexOperations::CreateIndex(CreateIndex {
                field_name: owner_path()?,
                field_schema: Some(PayloadFieldSchema::FieldType(PayloadSchemaType::Integer)),
            }));
        self.shard.update(op).map_err(internal("create index"))?;
        self.indexed.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn load_rows(&self, ids: &[u64], vectors: &[f32], tags: Option<&[u32]>) -> R<()> {
        let dim = vectors.len() / ids.len();
        // the library's documented bulk load: upload everything, then index once
        for (i, (chunk, vs)) in ids
            .chunks(BUILD_BATCH)
            .zip(vectors.chunks(BUILD_BATCH * dim))
            .enumerate()
        {
            self.upsert(
                chunk
                    .iter()
                    .zip(vs.chunks_exact(dim))
                    .enumerate()
                    .map(|(j, (id, v))| point(*id, v, tags.map(|t| t[i * BUILD_BATCH + j])))
                    .collect(),
            )?;
        }
        self.finish_load()
    }

    fn finish_load(&self) -> R<()> {
        self.optimize()?;
        let t = Instant::now();
        self.flush()?;
        self.build_flush_ms
            .store(t.elapsed().as_millis() as u64, Ordering::Relaxed);
        trim_heap();
        Ok(())
    }

    fn query(
        &self,
        q: &[f32],
        k: usize,
        effort: usize,
        filter: Option<Filter>,
    ) -> R<Vec<(u64, f32)>> {
        let quantization = self.set.sq8.then(|| QuantizationSearchParams {
            ignore: false,
            rescore: Some(self.set.rescore),
            oversampling: match self.set.oversampling {
                _ if !self.set.rescore => None,
                Oversampling::Library => None,
                Oversampling::Beam => Some((effort as f64 / k as f64).max(1.0)),
                Oversampling::Times(f) => Some(f),
            },
        });
        let mut req = SearchRequest::new(
            QueryEnum::Nearest(NamedQuery {
                query: VectorInternal::Dense(q.to_vec()),
                using: None,
            }),
            k,
        );
        req.filter = filter;
        req.params = Some(SearchParams {
            hnsw_ef: Some(effort),
            quantization,
            ..Default::default()
        });
        let hits = self.shard.search(req).map_err(internal("search"))?;
        hits.into_iter()
            .map(|h| {
                let PointId::NumId(id) = h.id else {
                    return Err((shim::E_INTERNAL, "a uuid id".to_string()));
                };
                // cosine: the score is the similarity; Euclid: the distance (not squared)
                let d = if self.cosine {
                    1.0 - h.score
                } else {
                    h.score * h.score
                };
                Ok((id, d))
            })
            .collect()
    }

    /// The library's optimizers until none has a plan (it has no time budget, so `bk_maintain`'s is not kept: it runs on the second thread).
    fn optimize(&self) -> R<bool> {
        let seen = self.writes.load(Ordering::SeqCst);
        if self.idle_at.load(Ordering::SeqCst) == seen {
            return Ok(false);
        }
        let t = Instant::now();
        let other = if std::thread::current().id() == self.opener.id {
            None
        } else {
            self.opener.clock
        };
        let (p0, o0) = (cpu_us(CLOCK_PROCESS_CPUTIME_ID), other.map_or(0, cpu_us));
        let did = self.shard.optimize().map_err(internal("optimize"))?;
        // the library answers false also when a rebuild left no points, though it replaced a segment (and wrote a new directory)
        let replaced = {
            let now = self.segment_dirs();
            let mut seen = self.seen_dirs.lock().unwrap_or_else(|e| e.into_inner());
            let new = !now.is_subset(&seen);
            *seen = now;
            new
        };
        if !did && !replaced {
            self.idle_at.store(seen, Ordering::SeqCst);
            return Ok(false);
        }
        self.optimizes.fetch_add(1, Ordering::Relaxed);
        let ms = t.elapsed().as_millis() as u64;
        self.optimize_ms.fetch_add(ms, Ordering::Relaxed);
        let cpu = (cpu_us(CLOCK_PROCESS_CPUTIME_ID) - p0)
            .saturating_sub(other.map_or(0, cpu_us).saturating_sub(o0));
        let graphs = self.graph_segments()?;
        let mut before = self.graphs.lock().unwrap_or_else(|e| e.into_inner());
        if !before.is_subset(&graphs) {
            self.cleanups.fetch_add(1, Ordering::Relaxed);
            self.cleanup_ms.fetch_add(ms, Ordering::Relaxed);
            self.cleanup_cpu_us.fetch_add(cpu, Ordering::Relaxed);
        }
        *before = graphs;
        self.unflushed.store(true, Ordering::SeqCst);
        Ok(true)
    }

    /// The directory names of the segments: the live ones and those a flush has not yet removed.
    fn segment_dirs(&self) -> HashSet<std::ffi::OsString> {
        std::fs::read_dir(self.shard.path().join("segments"))
            .map(|d| {
                d.flatten()
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.file_name())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The library's live segments by id, each with whether it has a graph (a file of graph links).
    fn live_segments(&self) -> R<HashMap<String, bool>> {
        let manifest = self
            .shard
            .snapshot_manifest()
            .map_err(internal("snapshot manifest"))?;
        let v = serde_json::to_value(manifest)
            .map_err(|e| (shim::E_INTERNAL, format!("snapshot manifest: {e}")))?;
        let Some(segments) = v["segments"].as_object() else {
            return Err((shim::E_INTERNAL, "a manifest without segments".to_string()));
        };
        Ok(segments
            .iter()
            .map(|(id, s)| {
                let graph = s["file_versions"]
                    .as_object()
                    .is_some_and(|f| f.keys().any(|name| name.contains("links")));
                (id.clone(), graph)
            })
            .collect())
    }

    fn graph_segments(&self) -> R<HashSet<String>> {
        Ok(self
            .live_segments()?
            .into_iter()
            .filter_map(|(id, graph)| graph.then_some(id))
            .collect())
    }

    fn flush(&self) -> R<()> {
        let t = Instant::now();
        self.unflushed.store(false, Ordering::SeqCst);
        self.shard.flush().map_err(internal("flush"))?;
        *self.flushed_at.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        self.flushes.fetch_add(1, Ordering::Relaxed);
        self.flush_ms
            .fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);
        Ok(())
    }

    /// The flush that releases replaced segments, when one is due (see the header): 5 s after the last, or at once in the drain. True when
    /// it flushed.
    fn flush_if_due(&self) -> R<bool> {
        let due = self.unflushed.load(Ordering::SeqCst)
            && (std::thread::current().id() == self.opener.id
                || self
                    .flushed_at
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .elapsed()
                    >= FLUSH_EVERY);
        if due {
            self.flush()?;
            // the flush has just freed the replaced segments (and the optimize its working memory)
            trim_heap();
        }
        Ok(due)
    }
}

impl Backend for Qdrant {
    const NAME: &'static str = "qdrant";

    fn capabilities() -> serde_json::Value {
        serde_json::json!({
            "cpu_features": cpu::cpu_features(),
            "name": "qdrant-edge", "version": env!("QDRANT_EDGE_VERSION"), "commit": env!("QDRANT_EDGE_CHECKSUM"), "license": "Apache-2.0", "language": "rust",
            "metrics": ["l2", "cosine"], "code_widths": [32, 8, 1],
            "code_note": "params quantization=tq8 (default; TurboQuant 8 bit, codes pinned in RAM), sq8 (int8 scalar quantization, quantile 0.99, pinned), tq1tq8 (TurboQuant 1 bit pinned, then a check against a TurboQuant 8-bit vector store, no float32), tq8only (that 8-bit store alone, searched and indexed directly), or none; params search_threads (default 1: on the calling thread); rows that are not yet in an HNSW segment are searched by their codes under tq8, tq8only (the 8-bit store), and tq1tq8, and as float32 under sq8 and none",
            "rerank": "tq8only and none: none; tq8 and sq8: codes only (rescore false, default), or fp32 mapped, the whole beam (rescore true); tq1tq8: the 8-bit store (default), oversampling none (default), a factor, or beam",
            "vectors": "mapped", "borrows_vectors": false,
            "native_update": true, "native_delete": true,
            "delete_note": "DeletePoints marks the point in every segment and searches skip it; the space comes back when bk_maintain (EdgeShard::optimize, and a flush at most every 5 s) vacuums a segment with more than 0.2 deleted and at least 1,000 points, or merges segments",
            // the library's code, qdrant-edge 0.10.0: `EdgeShard::update` applies a write under `segments.read()`, the shared side that a
            // search takes (src/edge/edge_shard/update.rs), and the lock that stops writes during maintenance is kept outside the segment
            // holder "to allow read access to segments" (src/shard/segment_holder/locked.rs)
            "search_beside_write": true,
            "filters": true, "add_before_build": true, "maintain": true, "maintain_concurrent": true, "persist": true, "poll_is_maintenance": true,
            "effort_name": "hnsw_ef of every segment; with rescore of tq8 or sq8 the whole beam is rescored (oversampling = ef / k)",
            "effort_grid": [10, 16, 24, 32, 48, 64, 96, 128, 192, 256, 384, 512, 768], "effort_auto": false, "abi": 1
        })
    }

    fn open(dim: usize, cosine: bool, o: &Params, threads: usize) -> R<Self> {
        let set = settings(o)?;
        let dir = shim::WorkDir::new(o, "bk-qdrant")?;
        let shard = EdgeShard::new(dir.path(), config(dim, cosine, &set, threads))
            .map_err(internal("EdgeShard::new"))?;
        Ok(Self::wrap(shard, dir, cosine, set))
    }

    fn load(
        path: &Path,
        dim: usize,
        cosine: bool,
        o: &Params,
        _threads: usize,
    ) -> R<(Self, Vec<u64>)> {
        let set = settings(o)?;
        let dir = shim::WorkDir::new(o, "bk-qdrant")?;
        let data = dir.path().join("shard");
        copy_tree(path, &data).map_err(|e| (E_IO, format!("copy {}: {e}", path.display())))?;
        Self::load_at(&data, dir, dim, cosine, set, _threads)
    }

    fn build(&self, ids: &[u64], vectors: &[f32]) -> R<()> {
        self.load_rows(ids, vectors, None)
    }

    fn add(&self, id: u64, v: &[f32]) -> R<()> {
        // untagged in a filtered test: tag 0, which a row without the field has
        self.owners().remove(&id);
        self.upsert(vec![point(id, v, None)])
    }

    fn update(&self, id: u64, v: &[f32]) -> R<()> {
        let owner = self.owners().get(&id).copied();
        self.upsert(vec![point(id, v, owner)])
    }

    fn remove(&self, id: u64) -> R<()> {
        let op = UpdateOperation::PointOperation(PointOperations::DeletePoints {
            ids: vec![PointId::NumId(id)],
        });
        self.shard.update(op).map_err(internal("delete"))?;
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.owners().remove(&id);
        Ok(())
    }

    fn search(&self, q: &[f32], k: usize, effort: usize) -> R<Vec<(u64, f32)>> {
        self.query(q, k, effort, None)
    }

    fn maintain(&self, _budget_us: u64) -> R<bool> {
        // the library has no time budget: one call runs its optimizers until they have no plan
        let optimized = self.optimize()?;
        let flushed = self.flush_if_due()?;
        Ok(optimized || flushed)
    }

    fn stats(&self) -> serde_json::Value {
        let info = self.shard.info().ok();
        serde_json::json!({
            "segments": info.as_ref().map(|i| i.segments_count),
            "points": info.as_ref().map(|i| i.points_count),
            "indexed_vectors": info.as_ref().map(|i| i.indexed_vectors_count),
            "code_bits": if self.set.sq8 || self.set.tq8only { 8 } else { 32 }, "search_threads": self.set.search_threads, "rescore": self.set.rescore, "m": self.set.m, "m0": self.set.m * 2,
            "ef_construct": self.set.ef_construct.unwrap_or_else(|| self.set.effort.unwrap_or_default().default_ef_construct()),
            "indexing_algorithm": self.set.algorithm, "indexing_effort": self.set.effort.unwrap_or_default(), "graph_memory": "pinned",
            "look_bits": if self.set.tq1tq8 { Some(1) } else { None },
            "oversampling": match self.set.oversampling { _ if !self.set.rescore => serde_json::json!("none"), Oversampling::Library => serde_json::json!("none"), Oversampling::Beam => serde_json::json!("beam"), Oversampling::Times(f) => serde_json::json!(f) },
            "quantization": if self.set.tq8only { "tq8only" } else if self.set.tq1tq8 { "tq1tq8" } else if self.set.tq8 { "tq8" } else if self.set.sq8 { "sq8" } else { "none" }, "wal": self.set.wal, "vectors_cold": self.set.vectors_cold,
            "optimizes": self.optimizes.load(Ordering::Relaxed), "optimize_ms": self.optimize_ms.load(Ordering::Relaxed),
            "full_cleanups": self.cleanups.load(Ordering::Relaxed), "full_cleanup_ms": self.cleanup_ms.load(Ordering::Relaxed),
            "full_cleanup_cpu_ms": self.cleanup_cpu_us.load(Ordering::Relaxed) / 1000,
            // nothing is owed after the drain, and then the directory holds the live segments only
            "flush_owed": self.unflushed.load(Ordering::SeqCst),
            "segment_dirs": self.segment_dirs().len(),
            "build_flush_ms": self.build_flush_ms.load(Ordering::Relaxed),
            "flushes": self.flushes.load(Ordering::Relaxed), "flush_ms": self.flush_ms.load(Ordering::Relaxed), "dir_bytes": shim::dir_bytes(self.dir.path()),
            // the originals on disk, which `save` copies: every file of a vector_storage directory that is not of the quantized codes
            // under tq1tq8 and tq8only the files of the vector storage are the 8-bit store: no full vector is written
            "saved_full_vector_bytes": if self.set.tq1tq8 || self.set.tq8only { 0 } else { original_bytes(self.dir.path(), false) },
        })
    }

    fn save(&self, path: &Path) -> R<()> {
        self.flush()?;
        copy_tree(self.shard.path(), path).map_err(|e| (E_IO, format!("copy: {e}")))
    }
}

export!(Qdrant);
export_filtered!();
export_by_source!();

impl Qdrant {
    /// The upserts of `load_rows` from blocks: BUILD_BATCH rows each (fewer when the caller's block is smaller).
    fn load_source(&self, ids: &[u64], tags: Option<&[u32]>, rows: &mut shim::Source) -> R<()> {
        let step = BUILD_BATCH.min(rows.block);
        // every row is checked before the first one is written: a refused build leaves the shard empty
        for (i, chunk) in ids.chunks(step).enumerate() {
            rows.rows(i * step, chunk.len())?;
        }
        for (i, chunk) in ids.chunks(step).enumerate() {
            let dim = rows.dim;
            let vs = rows.rows(i * step, chunk.len())?;
            self.upsert(
                chunk
                    .iter()
                    .zip(vs.chunks_exact(dim))
                    .enumerate()
                    .map(|(j, (id, v))| point(*id, v, tags.map(|t| t[i * step + j])))
                    .collect(),
            )?;
        }
        self.finish_load()
    }
}

impl BySource for Qdrant {
    fn build_from(&self, ids: &[u64], rows: &mut shim::Source) -> R<()> {
        self.load_source(ids, None, rows)
    }
}

export_by_batch!();
export_in_dir!();

impl InDir for Qdrant {
    fn open_dir(
        dir: &Path,
        dim: usize,
        cosine: bool,
        o: &Params,
        threads: usize,
    ) -> R<(Self, Vec<u64>)> {
        let set = settings(o)?;
        let data = dir.join("shard");
        let own = shim::WorkDir::kept(dir);
        // what an optimize that a kill interrupted was writing: the library's loader leaves it, and it would stay on disk for ever
        let temp = data.join("temp_segments");
        if temp.is_dir() {
            std::fs::remove_dir_all(&temp)
                .map_err(|e| (E_IO, format!("{}: {e}", temp.display())))?;
        }
        if data.is_dir() {
            return Self::load_at(&data, own, dim, cosine, set, threads);
        }
        std::fs::create_dir_all(&data).map_err(|e| (E_IO, format!("{}: {e}", data.display())))?;
        let shard = EdgeShard::new(&data, config(dim, cosine, &set, threads))
            .map_err(internal("EdgeShard::new"))?;
        Ok((Self::wrap(shard, own, cosine, set), Vec::new()))
    }

    fn flush_now(&self) -> R<()> {
        self.flush()
    }

    fn ids(&self) -> R<Vec<u64>> {
        Self::scroll_ids(&self.shard)
    }

    fn vector(&self, id: u64) -> R<Vec<f32>> {
        let found = self
            .shard
            .retrieve(
                RetrieveRequestBuilder::new(vec![PointId::NumId(id)])
                    .with_vector(WithVector::Bool(true))
                    .build(),
            )
            .map_err(internal("retrieve"))?;
        let record = found
            .into_iter()
            .next()
            .ok_or_else(|| (shim::E_NOT_FOUND, format!("no point {id}")))?;
        let other = |v: String| (shim::E_INTERNAL, format!("an unexpected vector: {v}"));
        match record.vector {
            Some(VectorStructInternal::Single(v)) => Ok(v),
            Some(VectorStructInternal::Named(mut all)) => match all.remove(VECTOR) {
                Some(VectorInternal::Dense(v)) => Ok(v),
                v => Err(other(format!("{v:?}"))),
            },
            v => Err(other(format!("{v:?}"))),
        }
    }
}

impl ByBatch for Qdrant {
    fn add_batch(&self, ids: &[u64], vectors: &[f32], tags: Option<&[u32]>) -> R<()> {
        let dim = vectors.len() / ids.len();
        if tags.is_some() {
            self.index_owner()?;
        }
        {
            let mut owners = self.owners();
            for (i, id) in ids.iter().enumerate() {
                match tags {
                    Some(t) => owners.insert(*id, t[i]),
                    None => owners.remove(id),
                };
            }
        }
        self.upsert(
            ids.iter()
                .zip(vectors.chunks_exact(dim))
                .enumerate()
                .map(|(i, (id, v))| point(*id, v, tags.map(|t| t[i])))
                .collect(),
        )
    }
}

export_filtered_by_source!();

impl FilteredBySource for Qdrant {
    fn build_tagged_from(&self, ids: &[u64], tags: &[u32], rows: &mut shim::Source) -> R<()> {
        self.index_owner()?;
        self.owners()
            .extend(ids.iter().copied().zip(tags.iter().copied()));
        self.load_source(ids, Some(tags), rows)
    }
}

impl Filtered for Qdrant {
    fn build_tagged(&self, ids: &[u64], vectors: &[f32], tags: &[u32]) -> R<()> {
        self.index_owner()?;
        self.owners()
            .extend(ids.iter().copied().zip(tags.iter().copied()));
        self.load_rows(ids, vectors, Some(tags))
    }

    fn add_tagged(&self, id: u64, v: &[f32], tag: u32) -> R<()> {
        self.index_owner()?;
        self.upsert(vec![point(id, v, Some(tag))])?;
        self.owners().insert(id, tag);
        Ok(())
    }

    /// Qdrant's own payload filter in the search request.
    fn search_filtered(&self, q: &[f32], k: usize, effort: usize, tag: u32) -> R<Vec<(u64, f32)>> {
        let owner = Condition::Field(FieldCondition::new_match(
            owner_path()?,
            Match::Value(MatchValue {
                value: ValueVariants::Integer(i64::from(tag)),
            }),
        ));
        // tag 0 is also every row without the field
        let filter = if tag == 0 {
            let mut f = Filter::new_should(owner);
            if let Some(should) = f.should.as_mut() {
                should.push(Condition::IsEmpty(owner_path()?.into()));
            }
            f
        } else {
            Filter::new_must(owner)
        };
        self.query(q, k, effort, Some(filter))
    }
}
