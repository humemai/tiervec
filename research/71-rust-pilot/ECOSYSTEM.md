# tiervec in Rust: what exists, and what that leaves

> **Superseded on 2026-12-08.** The recommendations below to stop after the timing run and not to start the write path are replaced by the owner's decision on [#71](https://github.com/humemai/tiervec/issues/71#issuecomment-7510186062): the Rust build aims at full parity with the Java build, and the port does not wait for a host or for the 0.2.0 gates. The research text is kept as written on 2026-11-30, and a note added later carries its date. The design that follows from the decision is in [RUST-WRITE-PATH-DESIGN.md](../../docs/RUST-WRITE-PATH-DESIGN.md).

Research for [#71](https://github.com/humemai/tiervec/issues/71), written on 2026-11-30 against `main` at `7a57832`. It covers what a Rust build would compete with, reuse, or serve. It decides nothing.

Marks: **(read)** means read in the code, documentation, or issues of the project. **(claim)** is a project's statement about itself, not checked here. **(inferred)** is a conclusion drawn here. **(tested)** was run here. No third-party library was run, so nothing below measures another project's speed or safety.

## Answer

- A general Rust vector library named tiervec would add little. Maintained projects that Rust can use already cover each of its parts, and some Rust databases have taken them up. (inferred) The projects differ in depth: USearch, DiskANN3, and LanceDB have no flag, hnsw_rs, hannoy, and arroy rest on one or two main authors, turbovec and the Qdrant Edge crate are under a year old, and `sqlite-vec` has one main author and no commit since 2026-05-18 (changed 2026-11-30).
- No one has asked for a Rust build. The one named Rust host, HumemDB, recommends SQLite's `vec1` first and says not to port the write path now. (read)
- What stays particular to tiervec is a contract, not an algorithm: a write is seen at once, a batch appears as a unit, a reused id is handled, the index is rebuilt from the host's rows, and the host owns threads and memory. No project read here documents all of these together, and no user was found who asks a Rust library for all of them. (inferred)
- Recommended shape: keep the pilot as a second reader that checks the file format, run its timing comparison, and stop there. Reopen the write path when a host commits and a measurement on the agent-memory workload shows that existing libraries are not enough. (inferred)
- One thing to fix whatever is decided: on Linux, the file lock of Rust's standard library does not exclude the lock that the Java library takes. (tested)

## Comparison

How each handles change. Versions are the newest on 2026-11-30. "Not checked" means that no source was read for that cell. The evidence is in the sections below.

| Library | A new write is searchable | Delete or replace | State after a crash | Filter |
|---|---|---|---|---|
| tiervec `main` (Java) | At once, exact tail | Versioned marks, merge | Checkpoint, then host replay | Predicate, exact fallback |
| USearch 2.26.6 | At once | Mark, slot reused | Last save, written in place | Predicate |
| hnsw_rs 0.3.5 | At once | No delete | Last dump, written in place | Predicate or id list |
| hannoy 0.3.0 | After a build | Delete, then build | LMDB transaction | Id bitmap |
| DiskANN3 0.62.0 | At once (claim) | In place | Left to the host's store | Predicate hooks |
| Qdrant Edge 0.9.0, beta | At once (inferred) | Host runs the optimizer | Write-ahead log replay | Payload indexes |
| LanceDB 0.41.0 | At once, new rows scanned | Not checked | Atomic table version | Not checked |
| zvec 0.8.1 | At once, flat buffer | Upsert, delete, optimize | Write-ahead log (claim) | Bitmap first |
| turbovec 1.1.2 | At once (claim) | Constant time (claim) | Incremental sync (claim) | Id allow list (claim) |
| `vec1` 0.8 | At once; in 3.54.1 not always inside its transaction | SQL | SQLite transaction | Metadata columns |
| sqlite-vec 0.1.9 | At once, exact search only | SQL | SQLite transaction | Metadata columns |

## Who would use it

(read) The [host list in #71](https://github.com/humemai/tiervec/issues/71#issuecomment-7263824376) names ArcadeDB, which embeds the Java build, and HumemDB, which is pre-alpha. For C, C++, Python, and Node hosts it says "None known. Nobody has asked for it". HumemDB's [vector note](https://github.com/humemai/humemdb/blob/main/docs/research/vector-path.md) of 2026-11-30 recommends `vec1` first, and "tiervec later only if it gains a Rust write path and wins a measurement". Its one run per arm on 99,000 vectors on a busy laptop could not rank `vec1` and the Java tiervec.

In the last column, a need without a link in its row is inferred.

| Host | Vector search today | What it would ask of a library |
|---|---|---|
| ArcadeDB, Java | Java tiervec planned ([#78](https://github.com/humemai/tiervec/issues/78)) | Nothing from Rust |
| HumemDB, Rust | [`vec1` recommended](https://github.com/humemai/humemdb/blob/main/docs/research/vector-path.md) | Commit with the rows, see its own inserts, filter, no training |
| SurrealDB, Rust | [Its fork of DiskANN3](https://github.com/surrealdb/surrealdb/blob/1b73f91bc12f462ba6eb9cd792d3e8f3336fb619/Cargo.toml#L181) | An index over its own store, also in WebAssembly |
| ScyllaDB vector store, Rust | [USearch and DiskANN3](https://github.com/scylladb/vector-store/pull/504) | A library behind its service (inferred) |
| Turso, Rust | DiskANN [asked for since 2025](https://github.com/tursodatabase/turso/issues/832) | Index modules that work [under its multiversion mode](https://github.com/tursodatabase/turso/issues/7800) |
| LadybugDB, C++ | Its own HNSW | Not a candidate (inferred) |
| DuckDB and ClickHouse, C++ | USearch ([claim](https://github.com/unum-cloud/USearch#readme)) | C++ source or a C interface (inferred) |
| PostgreSQL | pgvector, or pgvectorscale in Rust | Index pages inside PostgreSQL storage (inferred) |
| Mem0, Python | [Qdrant by default](https://github.com/mem0ai/mem0/blob/cae3d8cda89437863e047a311688d7f44cceef60/mem0/vector_stores/configs.py#L9) | A store with payloads, filters, update, and list |
| cognee, Python | [LanceDB by default](https://github.com/topoteretes/cognee/blob/f63e43e4bc7df671ed3ca32a3dc4cdec616fb805/cognee/infrastructure/databases/vector/config.py#L32) | The same kind of store (inferred) |
| LangGraph, Python | [sqlite-vec](https://github.com/langchain-ai/langgraph/blob/3e3dbd42c5329dd404669ccd923c005c814bee3a/libs/checkpoint-sqlite/pyproject.toml#L17) in its SQLite store | Search inside SQLite |
| OpenClaw, TypeScript | [sqlite-vec 0.1.9](https://github.com/openclaw/openclaw/blob/84fef407b164c7a225bd466e9ba21a11f3b542eb/package.json#L2595) | Binaries that load on [musl](https://github.com/openclaw/openclaw/issues/87443) and on [old Intel CPUs](https://github.com/openclaw/openclaw/issues/165791) |

(read) Agent frameworks ask for a store, not an index. Mem0's [base class](https://github.com/mem0ai/mem0/blob/cae3d8cda89437863e047a311688d7f44cceef60/mem0/vector_stores/base.py) has collections, payloads, filters, `update`, `get`, and `list`. tiervec stores no records by design ([non-goals](../../docs/ROADMAP.md#non-goals)). An adapter would need a record store beside it, which is another product. (inferred)

(inferred) A Rust database can put a vector index inside its own transaction: `vec1` inside SQLite, DiskANN3 over a provider for its store, hannoy inside LMDB. tiervec is a derived index beside the host's store that replays after a crash. That is simpler for the index and more work for the host.

Activity of these hosts:

<!-- table:hosts -->
| Project | Licence | Latest release | Commits since 08-30 | Open issues |
|---|---|---|---|---|
| [ArcadeDB](https://github.com/ArcadeData/arcadedb) | Apache-2.0 | 26.11.1 (2026-11-04) | 6696 | 294 |
| [HumemDB](https://github.com/humemai/humemdb) | Apache-2.0 | none listed | 10 | 35 |
| [SurrealDB](https://github.com/surrealdb/surrealdb) | BSL 1.1 | v4.0.1 (2026-11-09) | 876 | 355 |
| [Turso](https://github.com/tursodatabase/turso) | MIT | v0.8.4 (2026-11-20) | 5162 | 1553 |
| [ScyllaDB vector-store](https://github.com/scylladb/vector-store) | ScyllaDB licence | 1.16.1 (2026-11-19) | 355 | 0 |
| [LadybugDB](https://github.com/LadybugDB/ladybug) | MIT | v0.23.1 (2026-11-29) | 775 | 155 |
| [DuckDB](https://github.com/duckdb/duckdb) | MIT | v2.0.1 (2026-11-20) | 12832 | 735 |
| [ClickHouse](https://github.com/ClickHouse/ClickHouse) | Apache-2.0 | v26.9.42.15-stable (2026-11-29) | 48103 | 6388 |
| [pgvector](https://github.com/pgvector/pgvector) | PostgreSQL | none listed | 141 | 12 |
| [pgvectorscale](https://github.com/timescale/pgvectorscale) | PostgreSQL | 0.9.1 (2026-09-04) | 15 | 10 |
| [Meilisearch](https://github.com/meilisearch/meilisearch) | MIT and BUSL 1.1 | v1.58.0 (2026-11-23) | 392 | 259 |
| [Mem0](https://github.com/mem0ai/mem0) | Apache-2.0 | ts-v3.3.1 (2026-09-25) | 69 | 550 |
| [cognee](https://github.com/topoteretes/cognee) | Apache-2.0 | v1.6.11 (2026-11-26) | 3069 | 757 |
| [LangGraph](https://github.com/langchain-ai/langgraph) | MIT | cli==0.4.44 (2026-11-25) | 280 | 379 |
| [OpenClaw](https://github.com/openclaw/openclaw) | MIT | v2026.11.12 (2026-11-29) | 49616 | 5446 |
<!-- /table -->

## What exists

Activity on 2026-11-30. Commits are those on the default branch since 2026-08-30, and open issues exclude pull requests.

<!-- table:libraries -->
| Project | Licence | Latest release | Commits since 08-30 | Open issues |
|---|---|---|---|---|
| [USearch](https://github.com/unum-cloud/USearch) | Apache-2.0 | 2.26.6 (2026-10-25) | 350 | 24 |
| [hnswlib](https://github.com/nmslib/hnswlib) | Apache-2.0 | v0.9.0 (2026-03-28) | 8 | 243 |
| [hnsw_rs](https://github.com/jean-pierreBoth/hnswlib-rs) | MIT or Apache-2.0 | 0.3.5 (2026-10-09) | 8 | 6 |
| [instant-distance (archived)](https://github.com/djc/instant-distance) | Apache-2.0 | 0.6.1 (2023-06-26) | 0 | 2 |
| [arroy](https://github.com/meilisearch/arroy) | MIT | 0.9.0 (2026-10-22) | 2 | 29 |
| [hannoy](https://github.com/nnethercott/hannoy) | MIT | 0.3.0 (2026-10-22) | 8 | 2 |
| [Qdrant (Edge crate)](https://github.com/qdrant/qdrant) | Apache-2.0 | 0.9.0 (2026-10-22) | 746 | 522 |
| [Lance](https://github.com/lance-format/lance) | Apache-2.0 | 14.0.3 (2026-11-15) | 1732 | 811 |
| [LanceDB](https://github.com/lancedb/lancedb) | Apache-2.0 | 0.41.0 (2026-10-29) | 848 | 487 |
| [DiskANN3](https://github.com/microsoft/DiskANN) | MIT | 0.62.0 (2026-11-12) | 127 | 95 |
| [Faiss](https://github.com/facebookresearch/faiss) | MIT | v1.16.0 (2026-11-10) | 225 | 251 |
| [faiss-rs](https://github.com/Enet4/faiss-rs) | Apache-2.0 | 0.13.0 (2025-11-15) | 0 | 16 |
| [sqlite-vec](https://github.com/asg017/sqlite-vec) | Apache-2.0 | 0.1.9 (2026-03-31) | 0 | 168 |
| [sqlite-vector](https://github.com/sqliteai/sqlite-vector) | Apache-2.0 | 1.2.0 (2026-11-01) | 13 | 3 |
| [vectorlite](https://github.com/1yefuwang1/vectorlite) | Apache-2.0 | v0.2.0 (2024-08-19) | 3 | 17 |
| [zvec](https://github.com/alibaba/zvec) | Apache-2.0 | v0.8.1 (2026-11-06) | 121 | 45 |
| [turbovec](https://github.com/RyanCodrai/turbovec) | MIT | 1.1.2 (2026-10-06) | 14 | 24 |
| [Voyager](https://github.com/spotify/voyager) | Apache-2.0 | v2.2.4 (2026-11-16) | 15 | 12 |
| [DuckDB VSS](https://github.com/duckdb/duckdb-vss) | MIT | none listed | 59 | 15 |
| [Intel SVS](https://github.com/intel/ScalableVectorSearch) | Apache-2.0 | none listed | 50 | 38 |
| [cuVS](https://github.com/NVIDIA/cuvs) | Apache-2.0 | 26.10.0 (2026-10-08) | 264 | 615 |
<!-- /table -->

SQLite's `vec1` is developed outside GitHub. Its [overview](https://sqlite.org/vec1.html) names version 0.8 and was updated on 2026-10-01 (read). SQLite puts its code in the [public domain](https://sqlite.org/copyright.html).

### USearch

(read) The 2.x line [removes a key](https://github.com/unum-cloud/USearch/blob/v2.26.6/include/usearch/index_dense.hpp#L1646) by marking its node and queueing the slot for reuse. `save` opens the target with [`fopen(path, "wb")`](https://github.com/unum-cloud/USearch/blob/v2.26.6/include/usearch/index.hpp#L1942), and no `fsync` or file rename was found in those two headers, so a host has to save to another path and rename it itself (inferred). A [request for compaction](https://github.com/unum-cloud/USearch/issues/726) says of removed vectors that "this leads to severe memory bloat", and a measurement in that thread found memory unchanged after removing 90% and compacting.

The next major version changes this. [Issue #846](https://github.com/unum-cloud/USearch/issues/846), open since 2026-11-14, says "The 3.0 release candidate on `main` is insert-only", and that the 2.x removal "leaked memory, stranded neighbors and raced with concurrent inserts". It proposes removal of a batch of keys as an exclusive operation on the whole index. A host that wraps USearch today chooses between a line that is being replaced and one that cannot yet remove a key. (inferred)

The [README](https://github.com/unum-cloud/USearch#readme) on `main` describes 3.0, with GPU and NVMe residency and atomic visibility of insert batches (claim). It binds many languages, but the newest [`cloud.unum:usearch` on Maven Central](https://repo1.maven.org/maven2/cloud/unum/usearch/maven-metadata.xml) is 2.8.12 from 2023-11 while PyPI has 2.26.6 (read; other Java channels not checked).

### Older Rust and C++ libraries

(read) The author of hnsw_rs answered a [question about delete](https://github.com/jean-pierreBoth/hnswlib-rs/issues/11) in 2023 with "Not possible, at least now", and no delete function was found in `hnsw.rs`. Its dump [truncates the target files in place](https://github.com/jean-pierreBoth/hnswlib-rs/blob/3669dc6ecee50f9cb4faa46b4439042fce30aa80/src/hnswio.rs#L197). instant-distance is archived. hnswlib marks deletes and can reuse a slot, and [Voyager](https://github.com/spotify/voyager#readme) wraps it for Python and Java (claim). The base class of Faiss [refuses `remove_ids`](https://github.com/facebookresearch/faiss/blob/b14b3d693161c7b1cbc5f2e398c8234b42b04c8b/faiss/Index.cpp#L68), and no override was found in `IndexHNSW.h`. The newest `faiss` crate is from 2025-11-15, no commit has followed, and a binding keeps the C++ build (inferred).

### arroy and hannoy

(read) Both keep the index in [LMDB](https://github.com/nnethercott/hannoy#motivation), so a write is a database transaction, and one environment can hold many indexes. hannoy is an HNSW with incremental inserts and deletes, a [candidate bitmap](https://github.com/nnethercott/hannoy/blob/933b3575474c1f653fd60240b4a14e04d3129b1e/src/reader.rs#L200) for filters, and a linear scan below a threshold. Opening a reader on an index with changes that were not built [returns `NeedBuild`](https://github.com/nnethercott/hannoy/blob/933b3575474c1f653fd60240b4a14e04d3129b1e/src/reader.rs#L415), so a write is not searchable until the host builds. Its README states about 200 bytes of graph per vector (claim). Meilisearch made hannoy its only vector store in [v1.37](https://github.com/meilisearch/meilisearch/releases/tag/v1.37.0), after a [recall fix](https://github.com/meilisearch/meilisearch/releases/tag/v1.32.0) noted in v1.32. arroy is the older tree index.

### DiskANN3

(read) Microsoft's [main branch is now Rust](https://github.com/microsoft/DiskANN#readme): "a composable library" for vector indexing in "multiple databases". A host implements the `DataProvider` trait over its own store, and the in-memory providers "are volatile and not intended for use in databases". It claims real-time updates with stable recall under long update streams without merges or rebuilds, several quantizers, attribute filter hooks, and x86 and aarch64 kernels (claim). The code has [in-place delete](https://github.com/microsoft/DiskANN/blob/be9fda1800fcd879b1a6f06e54378e5c4a93eb11/diskann/src/graph/index.rs#L1524) and modules for inline and multi-hop filtered search.

The costs of wrapping it: the core crate [depends on tokio](https://github.com/microsoft/DiskANN/blob/be9fda1800fcd879b1a6f06e54378e5c4a93eb11/diskann/Cargo.toml#L27) and its API is asynchronous, and releases 0.61.0 and 0.62.0 are 17 days apart, so a wrapper follows a fast API (inferred).

Uptake (read): SurrealDB depends on its own fork at 0.61.0, which adds 32-bit WebAssembly. ScyllaDB's vector store [merged an integration](https://github.com/scylladb/vector-store/pull/504) and depends on 0.57.0 beside USearch. The SQLite extension vectorlite [merged a transactional DiskANN backend](https://github.com/1yefuwang1/vectorlite/pull/59).

### Qdrant Edge

(read) [Qdrant Edge](https://qdrant.tech/documentation/edge/) is Qdrant's segment code as an in-process library for Rust and Python, in beta. An update goes to a [write-ahead log and is then applied](https://github.com/qdrant/qdrant/blob/23065a0bf6857c3e5da45f6c8939cc746cc0580e/lib/edge/src/edge_shard/update.rs), `flush` persists, and [`load` applies again](https://github.com/qdrant/qdrant/blob/23065a0bf6857c3e5da45f6c8939cc746cc0580e/lib/edge/src/edge_shard/mod.rs#L126) what the segments do not hold. The [optimizer runs only when the host calls it](https://github.com/qdrant/qdrant/blob/23065a0bf6857c3e5da45f6c8939cc746cc0580e/lib/edge/src/edge_shard/optimize.rs#L30), and `optimize_with_budget` shares one resource budget across shards. That is close to the idea of tiervec's `HostEnv` (inferred).

An application with one shard per data source reported that "`wal/` only ever grows, and every closed segment stays forever" ([#11068](https://github.com/qdrant/qdrant/issues/11068), closed). After the fix it reported "First load under 0.9.0: not finished after 39 minutes" ([#11732](https://github.com/qdrant/qdrant/issues/11732), open).

### Lance and LanceDB

(read) "Each commit creates a new immutable table version through atomic storage operations" ([Lance transactions](https://github.com/lance-format/lance/blob/83f649405efe897800b91b82561120a3961241f7/docs/src/format/table/transaction.md)). LanceDB [searches new rows exhaustively](https://docs.lancedb.com/indexing/reindexing) beside the index, and in the embedded library the user runs `optimize()` for compaction, cleanup of old versions, and the index update. It is a versioned table format, a larger thing to embed than an index (inferred; see the wheel sizes below).

### zvec

(read) [zvec](https://github.com/alibaba/zvec#readme) is Alibaba's in-process engine in C++, with SDKs for Python, Node.js, Go, Rust, Java, and Dart. New vectors [wait in a flat buffer until `optimize()`](https://zvec.org/en/docs/db/collections/optimize/) builds them into the index, which is the shape of tiervec's tail and segments. It says that its write-ahead log keeps data through a process crash or power failure, and that one process writes while several may read (claim). A bug [dropped live documents from the index](https://github.com/alibaba/zvec/issues/724) in `optimize()` after upserts or deletes: "The loss is silent" (closed in September). An [open report](https://github.com/alibaba/zvec/issues/868) finds a selective range filter spending its time on a bitmap.

### turbovec

[turbovec](https://github.com/RyanCodrai/turbovec#readme), a Rust and Python library from 2026, is a flat index with 2 or 4 bits per dimension after [TurboQuant](https://arxiv.org/abs/2504.19874). It states no training, removal in microseconds, an id allow list, and a `sync` that is "crash-safe at any byte". It says that it scans every vector and is not a graph index. All of this is its claim, from one person's repository created in March 2026, and the TurboQuant comparison it builds on is disputed (changed 2026-11-30). For one user's memories a compressed scan may be the whole answer (inferred).

### SQLite extensions

(read) HumemDB's [vector note](https://github.com/humemai/humemdb/blob/main/docs/research/vector-path.md) measured the first two. `vec1` commits with the rows, needs a trained model for approximate search, and in the SQLite 3.54.1 release a search in two of its modes does not see rows that the same transaction inserted. Its [roadmap](https://sqlite.org/vec1.html) lists as possible: WebAssembly SIMD, partition keys, dot product, several threads per query, and a graph index. sqlite-vec's newest release and default-branch commit are 0.1.10-alpha.4 of 2026-05-18, and its [question about maintenance](https://github.com/asg017/sqlite-vec/issues/226) from 2025 is still open. SQLite.ai's `sqlite-vector` now ships the [Apache 2.0 text](https://github.com/sqliteai/sqlite-vector/blob/main/LICENSE.md), in a file last changed on 2026-09-10, while HumemDB's earlier note lists it under the Elastic License 2.0.

### Others

DuckDB's [VSS extension](https://github.com/duckdb/duckdb-vss#readme) calls itself a proof of concept over USearch: deletes are marks that "can cause the index to grow stale over time", and a checkpoint rewrites the whole index. Intel SVS says that its [LVQ and LeanVec compression is closed source](https://github.com/intel/ScalableVectorSearch/blob/efa2d48c9f88e2ec1afd024e5f9dd9ec9f33895f/README.md) and supported only on Intel hardware (claim).

## Many small collections and memory per vector

- tiervec measured one tier per collection against one shared filtered tier: faster, and 4.5 times the heap at 10,000 collections of 20 rows. That figure is older than [#239](https://github.com/humemai/tiervec/pull/239), which made a tier smaller.
- Qdrant Edge: each shard builds [its own search thread pool and, by default, 32 MiB log segments](https://github.com/qdrant/qdrant/blob/23065a0bf6857c3e5da45f6c8939cc746cc0580e/lib/edge/src/edge_shard/mod.rs#L60) (read).
- zvec: a collection [opens a RocksDB instance per text and scalar index](https://github.com/alibaba/zvec/issues/580) (read in a user's report).
- arroy and hannoy: many indexes inside one LMDB environment (read). `vec1`: partition keys are future work (read).
- USearch and turbovec: the cost of one more index was not checked.

tiervec keeps the fp32 vector of every row, and SQ8 codes come on top ([design](../../docs/DESIGN.md#exact-tail)). USearch offers half, byte, and bit storage, and DiskANN3, zvec, and turbovec offer stronger codes (claim). hannoy states its graph bytes above. `vec1` keeps the float vector beside its codes ([note](https://github.com/humemai/humemdb/blob/main/docs/research/vector-path.md)). A port inherits tiervec's fp32 floor (inferred). Nothing here compares memory on equal terms.

## What users report

| Their words | Where | State |
|---|---|---|
| "this leads to severe memory bloat" | [USearch #726](https://github.com/unum-cloud/USearch/issues/726) | Closed for #846 |
| "The loss is silent" | [zvec #724](https://github.com/alibaba/zvec/issues/724) | Closed |
| "memory grows ~0.3 GiB per 1,000 vectors and is never released" | [SurrealDB #7602](https://github.com/surrealdb/surrealdb/issues/7602) | Closed |
| "A slow compaction blocks vector search on the same DiskANN index" | [SurrealDB #7683](https://github.com/surrealdb/surrealdb/issues/7683) | Closed |
| "The crash also leaves the WAL unreplayable" | [LadybugDB #896](https://github.com/LadybugDB/ladybug/issues/896) | Closed |
| "First load under 0.9.0: not finished after 39 minutes" | [Qdrant #11732](https://github.com/qdrant/qdrant/issues/11732) | Open |

(inferred) The needs are those of agent memory: change without growth, no silent loss, a search that does not wait for maintenance, and a quick reopen. Most are faults of one release that were closed soon, so they show what to test. They do not show that no library meets the need. Two of them come from hosts that use DiskANN3, and where the fault lies, in the library or in the host, was not established.

## SIMD, GPU, and WebAssembly

| Facility | State on 2026-11-30 |
|---|---|
| `core::simd`, portable SIMD | [Nightly only](https://doc.rust-lang.org/stable/core/simd/index.html); [tracking issue](https://github.com/rust-lang/rust/issues/86656) open |
| x86 AVX-512 intrinsics | Stable [since 1.89](https://doc.rust-lang.org/stable/core/arch/x86_64/fn._mm512_dpbusd_epi32.html) |
| aarch64 dot product intrinsics | Stable [since 1.98](https://doc.rust-lang.org/stable/core/arch/aarch64/fn.vdotq_s32.html) |
| aarch64 int8 matrix multiply | [Nightly only](https://doc.rust-lang.org/stable/core/arch/aarch64/fn.vmmlaq_s32.html) |
| WebAssembly relaxed SIMD | Stable [since 1.82](https://doc.rust-lang.org/stable/core/arch/wasm32/fn.f32x4_relaxed_madd.html) |

(read) The pilot's minimum is Rust 1.89, and no dot product intrinsic was found in its kernels. Using the aarch64 ones would raise the minimum to 1.98 (inferred). SimSIMD is now [NumKong](https://github.com/ashvardanian/NumKong#readme), and the old repository address redirects to it. NumKong is a C library with a Rust binding for x86, Arm, RISC-V, WebAssembly, and more, and picks precision per kernel (claim). fearless_simd, pulp, and wide are Rust options for portable SIMD.

(inferred) Where a Rust build promises the JVM's score bits, a general kernel library cannot replace the pilot's kernels, because the order of the sum is part of the promise ([equal scores](../../rust/README.md#equal-scores)). A library fits outside that promise.

GPU: the `cuvs` crate binds NVIDIA's C++ library (read), and dropping deleted rows in a CAGRA merge is an [open request](https://github.com/NVIDIA/cuvs/issues/1253). GPU work is a [non-goal](../../docs/ROADMAP.md#non-goals), and nothing found here changes that (inferred). WebAssembly: a reader that works from bytes in memory, as the pilot does, is the easier base there, because mapped files cannot be assumed (inferred).

<!-- table:blocks -->
| Project | Licence | Latest release | Commits since 08-30 | Open issues |
|---|---|---|---|---|
| [NumKong](https://github.com/ashvardanian/NumKong) | Apache-2.0 | 7.8.7 (2026-11-01) | 309 | 28 |
| [fearless_simd](https://github.com/linebender/fearless_simd) | Apache-2.0 | 1.3.0 (2026-11-24) | 67 | 27 |
| [pulp](https://github.com/sarah-quinones/pulp) | MIT | 0.22.3 (2026-06-20) | 14 | 5 |
| [wide](https://github.com/Lokathor/wide) | Apache-2.0 | 1.7.1 (2026-09-14) | 42 | 15 |
| [rkyv](https://github.com/rkyv/rkyv) | MIT | 0.8.18 (2026-08-05) | 4 | 70 |
| [memmap2](https://github.com/RazrFalcon/memmap2-rs) | Apache-2.0 | 0.9.12 (2026-10-21) | 17 | 14 |
| [loom](https://github.com/tokio-rs/loom) | MIT | 0.7.3 (2026-11-08) | 3 | 98 |
| [shuttle](https://github.com/awslabs/shuttle) | Apache-2.0 | 0.9.10 (2026-11-05) | 74 | 44 |
| [Miri](https://github.com/rust-lang/miri) | Apache-2.0 | none listed | 2042 | 168 |
| [turmoil](https://github.com/tokio-rs/turmoil) | MIT | 0.7.2 (2026-04-24) | 13 | 5 |
| [PyO3](https://github.com/PyO3/pyo3) | Apache-2.0 | 0.30.1 (2026-10-14) | 172 | 298 |
| [maturin](https://github.com/PyO3/maturin) | Apache-2.0 | 1.16.0 (2026-10-29) | 46 | 36 |
| [napi-rs](https://github.com/napi-rs/napi-rs) | MIT | 3.16.3 (2026-11-23) | 238 | 241 |
| [UniFFI](https://github.com/mozilla/uniffi-rs) | MPL-2.0 | 0.33.0 (2026-11-25) | 81 | 283 |
| [cbindgen](https://github.com/mozilla/cbindgen) | MPL-2.0 | 0.29.4 (2026-06-09) | 0 | 232 |
| [wasm-bindgen](https://github.com/wasm-bindgen/wasm-bindgen) | Apache-2.0 | 0.2.130 (2026-10-30) | 112 | 470 |
<!-- /table -->

## Storage and testing

### The directory lock

[The segment format](../../docs/SEGMENT-FORMAT.md#one-process-per-directory) says that `checkpoint` and `open` take "an exclusive lock on `LOCK`" and that the lock is the operating system's. It does not name the system call, and there are two on Linux.

| Side | Call | Source |
|---|---|---|
| Java, `FileChannel.tryLock` | `fcntl` record lock | [OpenJDK](https://github.com/openjdk/jdk/blob/4824e351680944d84773304377c713c1ff8a0971/src/java.base/unix/native/libnio/ch/UnixFileDispatcherImpl.c#L264) (read) |
| Rust, `std::fs::File::try_lock` | `flock` on Unix | [Rust documentation](https://doc.rust-lang.org/stable/std/fs/struct.File.html#method.try_lock) (read) |

On Linux the two [do not interact](https://man7.org/linux/man-pages/man2/flock.2.html). (tested) On 2026-11-30, on Linux 7.0 with a local ext file system, JDK 25, and rustc 1.100.0: while a Java process held the lock, a Rust process got it too with `try_lock`, and an `fcntl` record lock from a third process (Python `lockf`) was refused. So a Rust build has to lock with `fcntl`. `std::fs::File` does not offer it, so the build needs the system call directly, most simply through a crate such as `libc` or `rustix`, which would be the pilot's first dependency (inferred). A record lock belongs to a process, so a Rust library loaded into a JVM that holds the directory needs its own guard inside that process (inferred). macOS and Windows were not tested.

### Mapped files and formats

Every file-backed constructor of memmap2 is [marked `unsafe`](https://github.com/RazrFalcon/memmap2-rs/blob/9f87fbc7655d75345411dc662fedc1ff0ae088cc/src/lib.rs#L231) because the file may change under the map (read). The Java library deletes old generations at `checkpoint` and `open`, so the lock comes before any map of a live directory (inferred). rkyv defines its own layout, and tiervec already has a checked format that both builds must read, so rkyv adds nothing here (inferred).

### Deterministic tests

| Tool | What it does | Limit |
|---|---|---|
| [loom](https://github.com/tokio-rs/loom#readme) | Explores interleavings of a small concurrent model | "does not implement the full C11 memory model" |
| [shuttle](https://github.com/awslabs/shuttle#readme) | Random schedules that can be replayed | Random, not exhaustive |
| [Miri](https://github.com/rust-lang/miri#readme) | Finds undefined behavior and data races | No access to most platform APIs or foreign code |
| [turmoil-fs](https://github.com/tokio-rs/turmoil#readme) 0.1.0 | Simulated file system with crashes and torn writes (claim) | First version, 2026-10-19 |

For a write path, loom or shuttle would cover the publication of a new view, Miri the unsafe code, and a simulated or fault-injecting file system the checkpoint (inferred). None of these was tried.

## Bindings and shipping

Each language adds a release pipeline.

| Target | Usual tool | What comparable projects do |
|---|---|---|
| C | cbindgen | zvec's Java SDK binds [zvec's C API](https://github.com/zvec-ai/zvec-java#readme) |
| Python | PyO3 and maturin | Wheels per platform. PyO3 0.29 added the `abi3t` stable ABI and [recommends three wheel kinds](https://github.com/PyO3/pyo3/releases/tag/v0.29.0) per platform |
| Node.js | napi-rs | One optional npm package per platform ([LanceDB](https://registry.npmjs.org/@lancedb/lancedb/latest), [zvec](https://registry.npmjs.org/@zvec/zvec/latest)) |
| Java | FFM or JNI | zvec packs native libraries in its JAR. Since JDK 24, [native access warns unless the user enables it](https://inside.java/2024/12/09/quality-heads-up/), and refusal is planned as a later default |
| Mobile | UniFFI | Qdrant Edge has a [UniFFI layer](https://github.com/qdrant/qdrant/tree/23065a0bf6857c3e5da45f6c8939cc746cc0580e/lib/edge/ffi) |
| WebAssembly | wasm-bindgen | SurrealDB's DiskANN3 fork builds for it |

<!-- table:wheels -->
| PyPI package | Wheels | musl | Windows | Intel Mac | Largest x86-64 Linux wheel, MB |
|---|---|---|---|---|---|
| [usearch](https://pypi.org/project/usearch/2.26.6/) 2.26.6 | 63 | 14 | 14 | 14 | 2.4 |
| [qdrant-edge-py](https://pypi.org/project/qdrant-edge-py/0.9.0/) 0.9.0 | 16 | 2 | 2 | 2 | 13.9 |
| [lancedb](https://pypi.org/project/lancedb/0.41.0/) 0.41.0 | 4 | 0 | 1 | 0 | 76.9 |
| [zvec](https://pypi.org/project/zvec/0.8.1/) 0.8.1 | 39 | 10 | 9 | 5 | 17.8 |
| [sqlite-vec](https://pypi.org/project/sqlite-vec/0.1.9/) 0.1.9 | 5 | 0 | 1 | 1 | 0.2 |
| [hannoy](https://pypi.org/project/hannoy/0.1.3/) 0.1.3 | 12 | 0 | 0 | 0 | 1.4 |
<!-- /table -->

hannoy's newest wheels are behind its crate (0.3.0) and have none for Windows or Intel Macs. (read)

On 2026-11-30 the name `tiervec` was not found on crates.io, PyPI, or npm. (read)

## Port, wrap, or not build

Effort is a judgement from the size and the risk of the work, not an estimate of hours.

| Path | What it is | Effort | Main risk |
|---|---|---|---|
| Stop at the pilot | Sealed-segment reader and its timing run | Small | Says nothing about writes |
| Port the flat part | Tail, marks, checkpoint, `HostEnv`, no graph build | Medium | Overlaps `vec1` flat and turbovec |
| Port the whole tier, same files | Adds the mutable graph, seals, merges, open | Large | Two implementations to keep equal, for no user |
| Wrap DiskANN3 | tiervec's guarantees around its graph | Medium | Other results than Java's, fast API, async runtime |
| Wrap USearch | The same around USearch | Medium | 3.0 cannot yet remove a key; crash safety stays to be built |
| Wrap Qdrant Edge or zvec | A thin contract layer on a whole engine | Medium | Little of tiervec remains |
| Do not build | HumemDB uses `vec1`, others use what exists | None | A Rust host gets none of tiervec's guarantees |

<!-- table:lines -->
| Code in this repository | Lines |
|---|---|
| `TieredIndex.java`: tier, writes, seals, merges, open | 2,681 |
| `GraphIndex.java`: mutable concurrent graph | 866 |
| `FlatIndex.java`: tail and flat index | 801 |
| `SegmentWriter.java` and `TailFile.java` | 495 |
| `IvfIndex.java`: not part of the tier | 1,354 |
| All Java library sources | 9,788 |
| All Java tests | 18,254 |
| Rust pilot, `rust/src` | 2,589 |
<!-- /table -->

(inferred) The read path was the easier part. The write path leans on the JVM: a search reads one immutable view, and the garbage collector frees it when the last search lets go ([design](../../docs/DESIGN.md#atomic-swap-of-the-segment-list)). Rust needs reference counts or epochs there, with its own tests for the order of publication. After a port, every change of behavior is made twice.

(inferred) Wrapping conflicts with the contract of #71. The interop test checks that both builds read the same files and return the same ids and score bits. A wrapper around another graph gives that up, so it is a different library with a similar promise, and should be named and tested as one.

## The case against building it

- There is no user. The one candidate recommends another path.
- The closest alternatives are maintained and moving: DiskANN3, Qdrant Edge, zvec, and `vec1`. Several are young (turbovec is from 2026, Qdrant Edge is in beta, zvec and `vec1` are below 1.0), so a choice made today is likely to look different in a year.
- The open questions of the Java library, filtered search, memory per vector, and graphs under deletes, would come along into a port. Answering them once is cheaper.
- The main argument for Rust in #71 is host coverage, and no uncovered host has asked. No speed or memory figure for the pilot exists yet.
- Each binding adds release work on every platform.

What speaks for it: the pilot already showed that a second implementation can read the format and return the same results (1,892 searches with none different, [#71](https://github.com/humemai/tiervec/issues/71#issuecomment-7264779143)), which tests the specification. A Rust host that wants these guarantees without a JVM has no single library read here that states them all.

## What this changes

Recommendations only.

| Open point | Recommendation |
|---|---|
| Pilot scope (#71) | Keep it. Run the written timing plan once, record it in [EVIDENCE.md](../../docs/EVIDENCE.md), and close #71 with the host list |
| Rust write path | Do not start. Reopen when a host commits and names its needs |
| Before any port | Compare on the agent-memory benchmark ([#159](https://github.com/humemai/tiervec/issues/159)): Java tiervec, `vec1`, Qdrant Edge, DiskANN3 over a provider, zvec, and a compressed scan. Port only if tiervec's guarantees or figures win |
| Shape of a first port | The flat part, with crash tests first. It covers a small memory and defers the graph |
| File contract | Keep it for sealed segments. Decide before any write code whether Java must open what Rust writes; only hosts that share directories need that |
| Directory lock | Name the `fcntl` record lock in SEGMENT-FORMAT.md, and use it in Rust before it reads a directory that another process can write |
| Kernels | Keep the pilot's own where equal bits are promised |
| C, Python, Node.js, WebAssembly | Nothing until a user asks, then one binding |
| Package names | Free today. Nothing is ready to publish, so leave them |
| GPU | Stays a non-goal |

**Note added 2026-12-25: the size of a small memory is an assumption.** The figure used for it, a few hundred to a few thousand vectors per user, is an estimate and not a measurement. The sources found for it are benchmark data sets that their authors built or edited ([Mem0's evaluation](https://arxiv.org/abs/2504.19413), [LoCoMo](https://arxiv.org/abs/2402.17753), [LongMemEval](https://arxiv.org/abs/2410.10813)), and no figure from a real deployment was found ([#263](https://github.com/humemai/tiervec/issues/263)). The recommendation above to port the flat part first, since replaced (see the top of this page), rested on it.

Open decisions:

1. Does the pilot end after its timing run? Recommended: yes.
2. Is HumemDB reason enough to port the write path? Recommended: not now, which agrees with HumemDB's note.
3. Is a Rust build wanted without a host, for example as research on a second implementation? Recommended: no. If yes, the flat part only.

## Not found and not checked

- Not found: a request from a user for tiervec in Rust, or a library whose documentation states all the guarantees above together. The search covered the projects named here, their issues, crates.io, PyPI, npm, Maven Central, and general web searches, so a small or new library may be missing.
- Not searched for in depth: an independent comparison of DiskANN3, Qdrant Edge, zvec, and turbovec under steady updates.
- Not checked: deletes and filters in Lance, removal in Faiss's inverted-file indexes, other embedded engines and small Rust crates, behavior at a power cut, minimum Rust versions of the libraries, and file locks on macOS and Windows.

## Method

Pages and code were read on 2026-11-30. The activity, wheel, and line-count tables come from [`ecosystem_fetch.sh`](ecosystem_fetch.sh), which writes the `ecosystem-*.tsv` files beside this page, and [`ecosystem_tables.py`](ecosystem_tables.py), which writes the tables and checks them with `--check`.
