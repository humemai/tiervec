# The common test driver of the core bake-off (tiervec#752)

The bake-off compares vector index **libraries** (cores), not databases, at 1,000,000 vectors under the update stream of #723. This folder is the one program that runs every candidate: one driver, one stream, one scorer. A candidate is a shared library (an adapter) behind a small C interface, loaded with `dlopen`.

| Part | Where |
| --- | --- |
| The C interface, with the exact rules | [`include/bakeoff.h`](include/bakeoff.h) |
| The driver (`gen`, `run`, `conformance`, `caps`) | [`src/`](src), Rust |
| The stream, the exact answers, the pacing, the scorer | [`../stream-common`](../stream-common), shared with the #723 harness (`../723-reuse/diskann3`), not copied |
| Reference adapter, C++ | [`adapters/hnswlib`](adapters/hnswlib) |
| Reference adapter, Rust: tiervec's own core, no SQLite | [`adapters/tiervec`](adapters/tiervec) |
| Adapter, Rust: DiskANN3's in-memory index | [`adapters/diskann3`](adapters/diskann3) |
| End-to-end check at 100,000 vectors | [`run_check.sh`](run_check.sh) |

## What the driver does

`bakeoff run` replays the stream of #723 against one adapter and writes one JSON line in the shape of the #723 result line (same keys where they mean the same: `arm`, `ops_done`, `achieved_ops_s`, `search`, `add`, `update`, `delete`, `checkpoints`, `violations_deleted_returned`, `probe_not_found`, `size_after_load`, `load_s`). What is the same as in #723, because the code is the same:

- the seeded stream (`Workload`: 50 percent adds, 30 updates, 20 deletes of the writes; mixes `read` and `write`), the initial rows (ids 1 to n over the first n rows of the pool file), and the exact answers (`gen`, cosine or L2) at the load and after each tenth of the stream: ten checkpoints, scored on queries 0 to 99;
- the pacing: 200 operations per second by default, each operation is due at `i / rate` seconds, its latency counts from that due time (a late operation counts its wait), untimed work (probes, checkpoints) moves the schedule, and a run that is more than 30 seconds behind is stopped;
- the limits: recall@10 at least 0.95 at every checkpoint, search p99 at most 100 ms, slowest operation at most 1 s, no stop (`meets_limits` in the result line);
- an update is `bk_update` if the adapter has one, else `bk_remove` plus `bk_add`; every 20th write is probed untimed (a new row must be found at once); a search must never return an id that was deleted.

### Fairness rules, built in

1. **One memory-mapped vector file.** The pool file is mapped once. The initial rows are one contiguous run of it, handed to `bk_build` without a copy, and every add and update reads its vector from the same mapping. An adapter that says `borrows_vectors` may keep the pointers (a library that reads vectors from the file). The driver's own share is reported: `mem.driver_before_open` (resident memory before the adapter exists) and `mem.pool_mapping_rss_kib` (what of the shared file is resident at the end). **Nothing is subtracted** from the totals.
2. **Memory of the process, split.** The sampler reads `/proc/self/status` every 20 ms and keeps the peak of anonymous (`RssAnon`), file-backed (`RssFile`) and total resident memory, separately for the load, for the save and effort sweep, and for the stream; the kernel's `VmHWM` is reset before the adapter opens, and then covers the whole process (the driver's own share included) from that moment. The adapter's own account (`bk_stats`) is stored beside it and never used for scoring.
3. **Same threads, same CPUs.** `--threads` is the number of build threads given to every `bk_open`; `--cpus` pins the whole process to one CPU set before any adapter thread exists (threads inherit it); both are recorded in the result line (`threads`, `cpus_allowed`). An adapter may not change its threads' affinity.
4. **The search effort is chosen by the driver**, after the build, the same way for every adapter: the least value of the adapter's `effort_grid` whose recall@10 reaches the target (0.95) on **tuning queries** (the last 100 of the query file, never scored; the scored ones are queries 0 to 99). The sweep and its recalls are in the result line (`sweep`). Options: `--effort <number>` runs a fixed value, `--effort auto` the library's own default (adapters with `effort_auto`).
5. **The same maintenance contract.** An adapter that needs consolidation says so (`maintain`), and says whether it may run beside searches and writes (`maintain_concurrent`). Then the driver runs `bk_maintain` on a second thread (as the `tvt` arm of #723 does); otherwise it calls it after each write, on the driver thread, and the time counts in that write's latency.
6. **Size on disk** is the bytes under the path of `bk_save`, after the load and at the end.

## Build and run

```
# the driver (own workspace; use the cargo slot script of the laptop, or plain cargo)
cd research/752-core-bakeoff && cargo build --release            # target/release/bakeoff

# hnswlib: fetch at the pinned commit (not vendored), build
bash adapters/hnswlib/fetch.sh && make -C adapters/hnswlib        # adapters/hnswlib/build/libbk_hnswlib.so

# tiervec's core: a cdylib over ../../rust
cargo build --release --manifest-path adapters/tiervec/Cargo.toml # adapters/tiervec/target/release/libbk_tiervec.so

# DiskANN3: cargo fetches the pinned commit (adapters/diskann3/PIN); no other tool is needed
cargo build --release --manifest-path adapters/diskann3/Cargo.toml # adapters/diskann3/target/release/libbk_diskann3.so

./target/release/bakeoff caps         --adapter <lib.so>
./target/release/bakeoff conformance  --adapter <lib.so> --work <scratch dir>
./target/release/bakeoff gen          --pool <pool.bin> --queries <q.bin> --n 1000000 --ops 600000 --mix write --metric cos --out truth.bin
./target/release/bakeoff run          --adapter <lib.so> --pool <pool.bin> --queries <q.bin> --truth truth.bin --n 1000000 --ops 600000 \
                     --mix write --metric cos --threads 3 --cpus 0-3 --work <scratch dir> --out results.jsonl
```

`run` options: `--rate 200`, `--seed 1`, `--target 0.95`, `--params '{"M":16}'` (the adapter's own settings, see its capabilities and source), `--effort tune|auto|<n>`, `--label <name>` (the `arm` of the result line, for several settings of one library), `--rep`, `--tune-queries 100`, `--max-lag-s 30`, `--no-save`. The pool file is a big-ann style file (u32 n, u32 d, then n times d float32): the 768-d Wikipedia Cohere prefix of tiervec#338. It must hold the rows to load plus the fresh rows of the stream (about 1.43 million rows for 1,000,000 and 600,000 operations).

`run_check.sh` runs `gen` and then `run` for each adapter and mix at 100,000 vectors and 20,000 operations. Its numbers show that the program works.

## The conformance test

`bakeoff conformance --adapter <lib.so> --work <dir>` runs seven tests, for cosine and for L2 where the adapter supports them, on small synthetic data (32-d vectors of unequal length, 2,000 rows, no data file needed). **An adapter must pass all of them before it is measured.** Each test prints `RUN` first, so a crash shows where.

| Test | What it checks |
| --- | --- |
| results against exact search | recall@10 at least 0.95 at the highest effort of the grid; ascending distances; no id twice; a stored vector finds itself first; fewer than k rows only if fewer exist |
| removed ids are never returned | after removing a quarter of the rows, at the lowest and the highest effort, before and after maintenance, also when the removed row's own vector is the query; remove of a removed id is `BK_E_NOT_FOUND`; a removed id can be added again |
| a new row is found right after its add | 40 adds, each found as the nearest row at once |
| an updated row is found by its new vector and not by its old one | `bk_update` (or `BK_E_UNSUPPORTED` and then remove plus add); unknown id is `BK_E_NOT_FOUND` |
| save and load | the loaded index answers like the saved one; removed ids stay removed; live ids stay live (`BK_E_EXISTS`); it takes writes; a second save to the same path and a load of a missing path are errors |
| errors instead of crashes on wrong input | NaN, infinity, zero vector under cosine, `k = 0`, NaN effort, NULL pointers and NULL handles, dim 0, unknown metric, broken JSON, duplicate id, build on a non-empty index, a too small stats buffer; the handle works afterwards |
| two instances at once | two handles on two threads with different rows, neither sees the other's ids, closing one leaves the other working |

The test is only as good as its power to fail: mutants of the hnswlib adapter (a `bk_remove` that does not remove, a `bk_update` that does not update) fail it, as they must.

## How to add an adapter

1. Read [`include/bakeoff.h`](include/bakeoff.h): ownership, error codes, what a search may return for removed ids, which thread calls what. Export every function in it with C linkage. No exception, panic or signal may cross the boundary.
2. Write `bk_capabilities()`: a static JSON text with every key the header lists. The driver refuses an adapter whose capabilities are incomplete. Say what the library really does: `native_delete`, `native_update`, `vectors` (ram, disk, mapped), `code_widths` (bits per component that the search walks on), `maintain` and `maintain_concurrent`, `persist`.
3. Pick the **effort**: the one number that trades speed for recall (`ef`, `nprobe`, `search_L`, `num_candidates`). Give an ascending `effort_grid` that reaches recall 0.95 on 768-d Cohere vectors at 1,000,000 rows; the driver takes the least value that does. A library with two knobs maps one number onto both and says how in `effort_name`.
4. Map the metric. The vectors of the stream are not unit length, so an adapter for cosine normalizes itself when the library has no cosine. Distances are "smaller is closer", ascending.
5. Deletes. If the library deletes natively, call it. If it does not, keep a deleted set in the adapter and filter it from every result (the rule is: never return a removed id). An adapter of a library that does delete natively adds no filter of its own: a removed id that the library returns has to reach the driver, which counts it; say `native_delete: false` and describe it in `delete_note`. If the library needs a rebuild or a compaction to reclaim space, do that in `bk_maintain`, so its cost is visible and counted.
6. Pin the library by commit, record its license, do not copy its source into this repository: a `fetch.sh` that clones at the commit in a `PIN` file, as `adapters/hnswlib` does, and a build step that checks the commit.
7. `bakeoff conformance` until it passes (every line `PASS`). Then `run_check.sh` with the new adapter at 100,000 vectors, and read `meets_limits`, `violations_deleted_returned` (must be 0) and `probe_not_found` in the result line.
8. Add a row to the table below and a short description of the adapter's choices (as the header of `adapters/hnswlib/adapter.cpp` does).

### What a JVM adapter does (Lucene, JVector): described, not built

Both are Java libraries and sit behind the same C interface by starting a JVM inside the process:

- The adapter is a small C (or Rust) shared library that exports the `bk_*` functions. On the first `bk_open` it `dlopen`s `libjvm.so` (`$JAVA_HOME/lib/server`), and starts **one JVM per process** with `JNI_CreateJavaVM` (a JVM cannot be created again after it was destroyed, so the JVM is a process-wide singleton guarded by a mutex; two handles are two index objects in the one JVM). The options come from the environment or `params` and are fixed for a run: `-Xms` equal to `-Xmx`, one named garbage collector, `-XX:ActiveProcessorCount` equal to `--threads`; they are written into `bk_stats` so that a result line says which JVM it ran on.
- A Java shim class (`BkAdapter`, built with the pinned library jars on the class path) has one static method per `bk_*` call and a table that maps a `long` handle to the Lucene `IndexWriter` and searcher, or to the JVector `GraphIndexBuilder` and `OnHeapGraphIndex`. The C functions attach the calling thread once (`AttachCurrentThread`, cached per thread) and call the shim with `CallStaticIntMethod`; every Java exception is caught at the boundary (`ExceptionCheck`, `ExceptionDescribe`, clear) and becomes `BK_E_INTERNAL` with the message in `bk_last_error`.
- Vectors are passed without a copy: the pointers into the mapped pool file are wrapped with `NewDirectByteBuffer` (Lucene reads vectors through `MemorySegment` or `ByteBuffer` views of the same file). Queries and results go through reusable direct buffers.
- Lucene needs a refresh before a search sees new rows; the adapter takes a near-real-time reader after each write (or on the first search after a write), and that cost is part of the measurement. A delete is a delete by id term plus the live-docs bit; the space comes back at a segment merge, which is `bk_maintain` (the shim runs the merge scheduler's work on the maintenance thread). JVector marks nodes deleted and `cleanup()` removes them, also in `bk_maintain`.
- The JIT needs warm-up: the driver's effort sweep and checkpoint 0 run many searches before the stream starts. `bk_stats` reports heap used and GC time, so the memory table can separate the Java heap (anonymous) from mapped index files (file-backed).
- Java 22 or newer could replace JNI by the foreign function interface in the same shim; JNI works on every JDK and is the first choice.

## The candidates of #752

Tier 1 is run; tier 2 is read in code and papers only (no full runs). "Fit" is a first reading of each library's public interface, to be confirmed by the feasibility step (a candidate that cannot run under the stream moves to tier 2). The two reference adapters are built and pass the conformance test.

| Candidate | Language and build | License | Adapter note |
| --- | --- | --- | --- |
| hnswlib | C++, header only; `adapters/hnswlib` (done) | Apache-2.0 | `markDelete` plus `addPoint(replace_deleted)`; `addPoint` on a live label is its update; no codes, float32 |
| tiervec core | Rust cdylib over `../../rust`, no SQLite (done) | Apache-2.0 | segments plus tail; delete is a tombstone, maintenance is `maintain_step`; codes by `params` (SQ8, RaBitQ 1, 2, 4 bits, fp16) |
| FAISS | C++ with CMake, BLAS and OpenMP; the adapter links the C++ API (the C API is too small for these indexes) | MIT | IVF-PQ has `remove_ids` and `add`; HNSW has no delete (adapter filter plus rebuild in `bk_maintain`); RaBitQ index for binary codes with rerank; training needs `add_before_build: false` |
| usearch | C++ core with a C99 header (`usearch.h`), SimSIMD for distances | Apache-2.0 | `usearch_add`, `usearch_remove`, scalar kinds f32, f16, i8 and b1; `usearch_save`; also the index inside DuckDB |
| DiskANN3 | Rust, the crate `diskann-inmem` of Microsoft's DiskANN at the commit in `adapters/diskann3/PIN` (`main` changed its interface after 0.64.0 under the same version number); `adapters/diskann3` (done), cdylib, cargo fetches the sources | MIT | the library's own in-memory provider `Index<_, u64>`, so no id map and no provider of ours; in-place delete (two-hop repair, 3 replacements) is native, the slot is reusable after `try_reclaim` (that is `bk_maintain`, concurrent); the library has no public sweep for the dangling edges, no update (the driver removes and adds) and no save; `params`: `repr` full, scalar (1, 2, 4, 8 bits), spherical (1, 2, 4), product, `rerank` f16 or none, `R`, `L_build`, `alpha`; effort is the search list size L |
| Lucene | Java, JVM in the process (see above), Maven jar | Apache-2.0 | HNSW with int4, int7 and binary quantization (`Lucene99HnswScalarQuantizedVectorsFormat` and the binary format); deletes are live-docs bits, space returns at merges; near-real-time refresh per write |
| JVector | Java, JVM in the process (see above), Maven jar | Apache-2.0 | DiskANN-style graph with PQ and NVQ codes; `GraphIndexBuilder` for the mutable graph, `markNodeDeleted` plus `cleanup`; on-disk graph for the save |
| ScaNN | C++ with Bazel; the Python wheel is the usual way in, there is no C API: the adapter links the C++ `ScannInterface` | Apache-2.0 | anisotropic quantization; to be checked: whether a build can take adds and deletes at all (otherwise tombstones plus rebuild in `bk_maintain`, or tier 2) |
| Intel SVS | C++ templates with CMake, needs AVX2 or AVX-512 | Apache-2.0 | `DynamicVamana` takes adds and deletes with a `consolidate` step (`bk_maintain`); LVQ and LeanVec codes; check which of the compression pieces are in the open-source tree |
| NGT | C++ with CMake; it has a C API (`Capi.h`) | Apache-2.0 | ONNG supports insert and remove; the quantized graph (QG) is built once and does not take updates: it may fit only as a static point |
| Qdrant's index | Rust, the `segment` crate inside the qdrant workspace (large dependency tree, no stable API); a Rust cdylib adapter | Apache-2.0 | HNSW with scalar, PQ and binary codes, filtered search, deleted flags; the server itself is a database and is not a core candidate |
| Lance | Rust (`lance`), async over a dataset; a Rust cdylib adapter with its own runtime | Apache-2.0 | IVF-PQ and IVF-HNSW-SQ on disk; writes are appended fragments plus deletion files, a new index version is needed for new rows to be indexed: expect `bk_maintain` to do index optimization, and visibility rules to be the hardest part |

Tier 2 (read only): pgvectorscale (StreamingDiskANN), Weaviate (rotational quantization), vsag, SPFresh and FreshDiskANN, extended RaBitQ.

## Where a real library will not fit

These are the places where the interface asks something that a library may not give. Each is handled by an adapter rule, and the result line says so (capabilities and `bk_stats`).

- **No delete** (FAISS HNSW, ScaNN, NGT-QG, perhaps SVS static): the adapter filters, and rebuilds in `bk_maintain`. The cost of the rebuild is real and is counted, but the library does not "fit": `native_delete` is false.
- **Not visible at once** (Lucene needs a refresh, Lance needs a new version, DiskANN3-style systems fold updates in later): the adapter must make a write visible before it returns, and its latency shows the price.
- **Training before use** (IVF, PQ, ScaNN): `add_before_build: false`; the build gets all rows and trains inside it. A stream that starts with an empty index would not work for these.
- **More than one search knob** (nprobe and rerank factor; leaves and reorder; num candidates and overquery; search window and buffer): one number is mapped onto them by the adapter. The grid is the adapter's decision, and a poor mapping underrates the library.
- **Ids**: `uint64` in the interface, `u32` in DiskANN3 and `i64` in tiervec; the adapter keeps a map or refuses ids it cannot hold (`BK_E_ARG`).
- **A locked path** (tiervec and Lucene lock the saved directory until the handle closes): a load is called only after the saving handle was closed.
- **Distances from codes**: a library that returns code-based distances without rerank gives ordering only; the driver never uses distances to score.
- **JVM libraries**: one JVM per process, JIT warm-up, heap that the process memory split cannot attribute exactly (Java heap is anonymous, mapped index files are file-backed).
- **`bk_maintain` on a second thread**: a library that is not safe for a concurrent merge says `maintain_concurrent: false` and then pays inline in the write latency, which is a fair but different measurement from a library with a real background merge.
- **Single process, one adapter at a time**: two native libraries with clashing global state (two different OpenMP runtimes, two JVMs) cannot be loaded in one process; the driver loads exactly one adapter per run.
