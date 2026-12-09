# How SQLite `vec1` works inside

This page records how the `vec1` extension of SQLite stores, indexes, searches, and commits vectors, read from its source. It is the baseline for a tiervec index that lives inside a SQLite file for HumemDB ([#499](https://github.com/humemai/tiervec/issues/499)), for a drop-in replacement of `vec1` ([#500](https://github.com/humemai/tiervec/issues/500)), and for the head-to-head ([#502](https://github.com/humemai/tiervec/issues/502)). It decides nothing. No code was run and nothing was measured.

**Version read.** `ext/vec1/vec1.c` of the SQLite 3.54.1 source release (`sqlite-src-3540100`), `VEC1_VERSION "0.8"` (line 55), SHA-256 `a38c62274093bec34631831371ad433703d6dde7fa9ecd6088da4ed33d4a61f9`, 13,110 lines. This is the copy that HumemDB vendors and checks at build time (`crates/humemdb/vec1/vec1.c` and its `PIN` file in [humemai/humemdb](https://github.com/humemai/humemdb), commit `7994c82`). All line numbers below are `vec1.c:N` of that file. The user manual is [sqlite.org/vec1doc.html](https://sqlite.org/vec1doc.html), the reference is [sqlite.org/vec1ref.html](https://sqlite.org/vec1ref.html), and the overview is [sqlite.org/vec1](https://sqlite.org/vec1) (page last updated 2026-10-01); all three were read on 2026-12-09.

Tags: **[S]** observed in the source. **[D]** stated by the sqlite.org pages. **[I]** inferred here, not observed.

## Summary

- `vec1` is IVF with product quantization (IVFADC, optionally OPQ) [D, [S] `vec1.c:3107`]. It is a virtual table over five ordinary shadow tables, so every byte it writes goes through SQLite's pager, journal, and locks.
- The index is a set of bucket lists. One list is one blob row of rowids plus codes, up to 1 MiB by default (`vec1.c:1880`). A search reads whole blobs of the probed buckets with an ordinary `SELECT`.
- Before training, or with the model `index:none`, a search is an exact scan of the base table that SQLite sorts (`vec1.c:9078`).
- A write goes to the base table at once and to the index in memory. The in-memory part is written to the shadow tables in `xSync`, and also at savepoint and release (`vec1.c:11888`, `11961`).
- There is no commit hook, no background work, no `data_version` check. Each connection re-reads a small config table (`vec1.c:8542`) and caches the model by its version number.
- Trained centroids and codebooks never change until the caller trains a new model with `vec1_train()` and installs it with `rebuild`. `rebuild` with a NULL argument keeps the current model and only re-encodes every row. Either way the index is deleted and rewritten from the base table in one transaction (`vec1.c:11130`, `11457`).
- With PQ, results carry an approximate distance, and the caller reranks in SQL against the full vector, which the base table keeps (so there are two copies). Without PQ, the index holds the full vectors and the base table holds only a bucket number.
- Threads exist only inside `vec1_train()` and `rebuild`, and only the calling thread touches SQLite (`vec1.c:1700`, `11166`).

## 1. Storage

### Shadow tables

For `CREATE VIRTUAL TABLE t USING vec1(vector, m0, m1)` the shadow schema is `vec1.c:5498` to `5551`. The virtual table itself declares `cmd HIDDEN, arg HIDDEN, distance HIDDEN, <vector> BLOB, <meta columns>` (`vec1.c:6161`). [S]

| Table | Schema [S] | One row holds |
|---|---|---|
| `t_config` | `id INTEGER PRIMARY KEY, val ANY` | key 0 model version (counter), 1 blocksize, 2 `nElem`, 3 blocksize-min, 5 format version (`vec1.c:5486` to `5490`) |
| `t_base` | `id INTEGER PRIMARY KEY, vector BLOB, c0, c1, ...` | one user row: the full float32 vector and the metadata columns. With a no-PQ index `vector` is a bucket number instead of the vector (see below) |
| `t_idx` | `id INTEGER PRIMARY KEY, bucket, first, last, val BLOB`, plus `t_idx_idx(bucket, first, last)` | one list: the `val` blob (format below), the bucket it belongs to, and the smallest and largest rowid in it |
| `t_model` | `id INTEGER PRIMARY KEY, val BLOB` | one row, `id=1`: the model blob from `vec1_train()`: a 24-byte header, then centroids, codebooks, rotation (`vec1.c:5030` to `5180`, header at `vec1.c:305`) |
| `t_meta` | `id INTEGER PRIMARY KEY, val BLOB` | one packed array of one metadata column for one list, id `(list_id << 8) + column` (`vec1.c:5528`, `7160`). At most 256 metadata columns (`vec1.c:5676`) |

### `t_idx.val` list format

Big-endian header of three u32: flags (64-bit rowids, sorted), entry count, tombstone count (`vec1.c:5344`, `5456`). Then `n` rowids (4 bytes each, 8 if any rowid is at least `0xFFFFFFFF` or negative), then the vectors or codes (`vec1.c:10261`, `10381`). Tombstone value is `0xFFFFFFFF` for 4-byte and `0` for 8-byte rowids (`vec1.c:5458`). [S]

| Index kind | Entry layout [S] | Size per entry |
|---|---|---|
| PQ or OPQ, `codesize=M` | entries in blocks of 16 (`VEC1_PQ_BLOCKSIZE`, `vec1.c:5578`); within a block the code bytes are transposed: byte `k` of all 16 codes, then byte `k+1`, so a SIMD lookup scans 16 entries at once (`vec1.c:10261` to `10372`) | `M` bytes (+ 4 or 8 rowid). The list is padded to a whole block (`vec1.c:6403`) |
| BQ (binary) | same blocked layout; the first 4 bytes of each code are the float32 norm, kept in a per-block array (`vec1.c:10261` to `10372`) | `4 + ceil(d/8)` or `4 + ceil(d/16)` bytes |
| none (`codesize=0`, called "flat" in the code) | full float32 vectors, row-major, after the rowid array (`vec1.c:8392` to `8425`) | `4d` bytes |

Defaults: `blocksize` 1 MiB target for a list, `blocksize-min` 16 KiB below which a list is reopened for appends, settable by `INSERT INTO t(cmd,arg) VALUES('blocksize', n)` and `VALUES('blocksize-min', n)`, two separate commands (`vec1.c:1877` to `1881`, `11431` to `11448`). PQ codebooks have 256 centroids each (`vec1.c:1889`), so a code byte is an index into a codebook. `codesize` is 1 to 256, `nbucket` 0 or 2 to 65,536, vector length 2 to 4,096 (`vec1.c:1883` to `1895`). [S]

### Does it keep its own copy of every vector?

Yes with PQ, BQ, or OPQ; no without. [S]

- PQ/BQ/OPQ: `t_base.vector` keeps the full float32 vector (`vec1.c:11841`), and `t_idx` keeps the codes. The vector is needed for reranking, for `SELECT vector`, for delete (to find the bucket, `vec1.c:11647` to `11660`), and for rebuilds. So the stored size per row is about `4d + M + rowid bytes`, plus the b-tree overhead of `t_base`.
- No quantizer (`codesize=0`, with any `nbucket`): the index holds the vectors and `t_base.vector` is overwritten with the 4-byte bucket number (`vec1.c:11841`, `11080` to `11095`). The one copy is in `t_idx`, and `SELECT vector` reads it back through a blob handle (`vec1.c:9418` to `9470`). Switching away from this mode copies every vector back (`vec1.c:11280`).
- No index at all (table never trained, or model `index:none`): only `t_base` exists (`vec1.c:11813` to `11820`).

### Blob I/O

`sqlite3_blob_open` is used in four places, all small [S]:

| Use | Line | Access |
|---|---|---|
| load the model blob (whole, once per model version) | `vec1.c:6673` | read-only, whole blob |
| find a rowid inside a list for delete or `SELECT vector` | `vec1.c:9356` | 12-byte header read, then the rowid array only (`9379`) |
| read one full vector from a no-PQ list | `vec1.c:9441` | one `4d`-byte range |
| write a tombstone and the tombstone count in place | `vec1.c:11713`, `11717` | 4 or 8 bytes at the entry, 4 bytes at offset 8 |

A search does not use blob handles: it steps a prepared `SELECT val, bucket, rowid FROM t_idx WHERE bucket = 0+?` and reads the whole `val` with `sqlite3_column_blob` (`vec1.c:5935`, `8360` to `8376`). Output columns other than rowid and distance cost one `SELECT * FROM t_base WHERE id=?` per returned row, done lazily on first access (`vec1.c:9275`). [S]

## 2. Index algorithm

| Item | What it does [S unless marked] | Line |
|---|---|---|
| Coarse quantizer (IVF) | `nbucket` centroids by k-means, at most 30 iterations (`VEC1_PQ_KMEANS_NITER`), k-means++ style initialisation. `nbucket=0` means one implicit bucket (no IVF, a search scans every list). Needs at least `4*nbucket` training vectors, and at least 512 for PQ/OPQ | `1900`, `2347`, `3000`, `5055` to `5067` |
| Assignment | nearest centroid by L2, `vec1BestMatchSimple`; for `cos` the vector is normalized first. With a PQ residual (default when `nbucket>0`) the code encodes `vector - centroid` | `2023`, `10423` to `10447`, `6892` (`vec1TransformInputVector`) |
| `nprobe` | per query. At least 1.0: absolute bucket count. Below 1.0: fraction of `nbucket`, truncated, min 1. Default 0.05, changeable per connection by `vec1_config('nprobe', x)`. Optional `nprobe_slack` stops early when a bucket's centroid is farther than `(1+slack)` times the nearest | `8658`, `5806`, `12796`, `8488` |
| Quantizers | `none`; `pq` (default when `codesize>0`); `opq` (a learned rotation, up to 32 rounds, 5 by default); `bq` (one bit per dimension or per two dimensions, after a Walsh-Hadamard transform by default). Codes are looked up by a per-query table of `M*256` floats (asymmetric distance) | `3107`, `3336`, `7067`, `8330` to `8350` |
| Rescoring | **None inside `vec1`.** A query returns the heap of approximate distances (PQ/BQ) or exact distances (no quantizer). The manual tells the caller to ask for `K=100` and rerank in SQL with `ORDER BY vec1_l2_distance(:v, vector) LIMIT 10` [D]. `vec1_l2_distance` is the squared L2 (no square root, `vec1.c:1097`, `1253`); `vec1_cos_distance` is `1 - cos` (`1185`) | `8435` |
| `vec1_train(vec, json)` | An aggregate function. `xStep` copies each vector into 32 MiB chunks in memory (`1930`, `3336`); it rejects non-finite values (`3286`) and a changed length. `xFinal` runs OPQ rotation training, coarse k-means, residuals, and PQ codebooks (256-centroid k-means per sub-vector), and returns the model blob. It writes nothing to any table. The caller picks the training sample by its `SELECT` (the manual suggests about `100*nbucket` rows [D]) | `5030` to `5180` |
| Before training | A new table has no model: a search is `SELECT *, vec1_l2_distance(?, vector) AS d FROM t_base [WHERE c0...] ORDER BY d LIMIT K`, run by SQLite. It is exact, a full scan, with metadata filters as an ordinary `WHERE`. After `rebuild` with `{index:"none"}` the distance metric is fixed but the plan is the same | `9078` to `9190`, `9245` |
| `INSERT INTO t(cmd,arg) VALUES('rebuild', X)` | `X` is a model blob, or JSON `{index:"flat"\|"none", distance:...}` (flat = exact scan through the index, no buckets), or NULL to rebuild with the current model. It (1) validates and decodes the model, (2) fixes `nElem` if first, (3) only when `X` is a model blob or JSON, `REPLACE`s `t_model` row 1 and increments the model version in `t_config` (`rebuild(NULL)` keeps the installed model), (4) reloads the config, (5) `DELETE`s all of `t_idx` and `t_meta`, (6) scans `t_base` in rowid order, quantizes each vector, and rebuilds every list, in batches of `VEC1_QUANTIZE_JOB_SZ` vectors, optionally on worker threads, (7) flushes the lists. All in the calling statement's transaction. The source notes `TODO: Should this be disallowed if there are active readers?` | `11419` to `11545`, `11130` to `11275`, TODO at `11456` |
| Inserts after training | The vector is quantized against the frozen model (nearest centroid, then PQ code), appended to the in-memory list builder of that bucket. When the builder is first used it reopens one existing list of the bucket shorter than `blocksize-min` (`LIMIT 1`) and appends to it; when the list passes `blocksize` it is flushed and a new one starts. At `xSync` each touched builder deletes the old row with the same `id` and inserts a new row (the whole list, at most about 16 KiB when it was reopened). `t_meta` rows are rewritten the same way | `10452`, `10261`, `9997`, `5932`, `11856` to `11870` |
| Drift handling | **None.** The centroids and codebooks are fixed by the model. New rows go to the nearest old centroid, so buckets grow unevenly and quantization error grows if the data moves. Nothing measures it or triggers a new training. `rebuild(NULL)` re-encodes with the same model and does not refit it. The manual says: "New models may be trained and indexes rebuilt as the dataset evolves" [D]. Diagnostics exist per row only (the `distance` column of a non-ANN scan returns `{bucket, coarse_error, reconstruction_error, code}`, `vec1.c:9519`) | |
| Distances in codes | PQ/BQ accumulate approximate distances 16 entries at a time, with AVX2 on x86 and NEON on ARM. Without SIMD the scalar path is used | `8210` |

## 3. Transactions

`vec1Module` (`vec1.c:12887`) is `iVersion 4`. [S]

| Method | Implemented | What it does |
|---|---|---|
| `xCreate`, `xConnect`, `xDestroy`, `xDisconnect` | yes | create/drop the five shadow tables with `sqlite3_exec`; `vec1Module` sets `xShadowName` to NULL (`vec1.c:12911`), so SQLite does not treat them as protected shadow tables and defensive mode alone does not block ordinary SQL writes to them; they stay writable unless another control restricts access |
| `xBestIndex`, `xFilter`, `xNext`, `xEof`, `xColumn`, `xRowid` | yes | see section 6 |
| `xUpdate` | yes | insert, update (delete plus insert), delete, and the special `cmd` inserts: `blocksize`, `blocksize-min`, `rebuild` (`vec1.c:11747`) |
| `xBegin` | yes | `vec1LoadConfig`: re-reads `t_config` (`vec1.c:11895`) |
| `xSync` | yes | loads config if needed, then `vec1WriterFinish`: flushes every in-memory list builder into `t_idx` and `t_meta` (`vec1.c:11888`, `10864`) |
| `xCommit` | **no** (null) | nothing extra at commit; durability is whatever SQLite does for the shadow tables |
| `xRollback` | yes | drops the model cache (`vec1UnloadModel`) and frees the writer without flushing (`vec1.c:11956`) |
| `xSavepoint`, `xRelease` | yes | both flush the writer (`vec1.c:11961`, `11968`) |
| `xRollbackTo` | yes | frees the writer without flushing and zeroes `cfg.nElem` so the config reloads (`vec1.c:11975`) |
| `xRename` | yes | renames all shadow tables and `t_idx_idx` by editing `sqlite_schema` with `WRITABLE_SCHEMA` on (`vec1.c:11906`) |
| `xIntegrity` | yes | checks list sizes, bucket numbers, base and index row counts (`vec1.c:12262`) |
| `xFindFunction`, `xShadowName` | no | |

**How a write becomes durable.** `xUpdate` writes the `t_base` row with ordinary SQL at once and stages the index entry in `Vec1Writer` memory (one list builder per bucket, `vec1.c:5635`, `10381`). `xSync` writes the staged lists into `t_idx` and `t_meta`. All of it is ordinary b-tree changes inside the one SQLite transaction, so WAL or rollback-journal durability, `synchronous`, and atomic commit apply unchanged. `vec1` has no files, no log, and no `fsync` of its own. [S]

**Rollback.** `vec1` has nothing to undo: staged lists are dropped, the shadow rows roll back with the transaction, and the model cache is invalidated so the next use re-reads the version. [S]

**Reads inside a write transaction [I].** A search steps `t_idx` through SQL (`vec1.c:8360`) and never looks at the writer; only delete and `SELECT vector` look at it (`vec1FindByRowid`, `vec1.c:9322`). So rows staged since the last flush are probably not found by an ANN query in the same transaction. SQLite calls `xSavepoint` and `xRelease` around a statement that needs a statement journal (a multi-row statement), which flushes; a single-row `INSERT` followed by a `SELECT` in an explicit transaction would not flush. This was not run.

## 4. Concurrency across connections and processes

| Question | Answer [S] |
|---|---|
| In-memory caches | Per connection, per table object (`Vec1Tab`, `vec1.c:5679`): the model (`mod`: centroids, codebooks, rotation, and on AVX2 a transposed copy, `5283`), the config (`cfg`), 21 prepared statements (`5900`), a temp vector. Nothing is shared between connections or processes. The model for a 1,000-bucket, 768-dimension table is about 3 MB of centroids plus codebooks, held once per connection that touches the table |
| How a connection notices another's change | It does not watch anything. `xBegin` and every ANN `xFilter` call `vec1LoadConfig` (`vec1.c:11898`, `9212`): `SELECT id, val FROM t_config`, then compare the stored model version with the cached one and reload the model blob only if they differ (`8556` to `8562`). The model version changes only on `rebuild`. No use of `PRAGMA data_version`, the schema cookie, or file change counters; the shadow rows are read inside the current read snapshot, so a reader always sees one committed state of `t_idx`, `t_meta`, and `t_model` together |
| Writers | SQLite's single-writer lock is the only one. Two connections cannot stage into one `Vec1Writer`; each connection has its own. Another connection sees a committed list when it next acquires a snapshot: a reader that already holds a read transaction (for example a WAL snapshot) keeps its earlier view of the lists until that transaction ends |
| Failure case | A rollback sets the cached model version to 0 (`vec1UnloadModel`), forcing a reload |
| Write conflicts on a list | Not possible between connections (one writer at a time). Inside one connection, a flush deletes and reinserts the same `t_idx.id` |

## 5. Threads

- **When.** A job queue with `nThread-1` worker threads (pthreads or Windows threads) is created inside `vec1_train()`'s `xFinal` and inside `rebuild`, and joined before they return (`vec1.c:1740` to `1775`, `5115`, `11166`, `1708`). Default `nThread` is 1, so there are no threads unless the caller runs `SELECT vec1_config('nthread', n)` (per connection) or sets `nthread` in the training JSON (1 to 128). [S, `12795`, `12957`, `3181`]
- **What they do.** Workers run pure compute jobs: k-means assignment, covariance and rotation work, codebook training, and the quantize step of a rebuild. Writing to `t_idx` is done by the calling thread in each job's finish callback (`vec1QuantizeJobFinish`, `vec1.c:11075`, run from `vec1JobQueueAddJob`, `1789`), so no worker calls any SQLite function that touches the database. The threads therefore take no SQLite locks. [S]
- **Queries.** Single-threaded. The overview page lists "Allow queries to use multiple threads" as a future item [D].
- **Locking.** The `Vec1TabList` comment says it needs no mutex because the database handle's mutex serialises use (`vec1.c:288`). [S]

## 6. Search path

`SELECT rowid, distance FROM t(:vec, '{K:10, nprobe:0.08}')` is a table-valued call on the hidden columns `cmd` (the vector) and `arg` (the JSON or a bare integer K). [S, D]

| Step | Behaviour [S] | Line |
|---|---|---|
| `xBestIndex` | Three plans: full scan (`idxNum` 0 or 1), rowid lookup (2 or 3, cost 10, one row), and ANN (5) when an `=` constraint on `cmd` is usable. ANN consumes `cmd`, `arg`, binary-collation constraints on metadata columns (`=`, `<`, `>`, `<=`, `>=`, `IS`, `IS NULL`, `IS NOT NULL`, `IN`), and a `LIMIT`, if there is no `ORDER BY`. It sets no `estimatedCost` or `estimatedRows` for the ANN plan | `9657` to `9770` |
| `K` | The K of the JSON, or the `LIMIT`, or the smaller of both. Error if neither (`vec1: no K value or visible LIMIT clause`). Maximum `32*1024*1024`. The heap costs 16 bytes per K | `9035` to `9045`, `50` |
| Per query | Config re-read; vector checked for size and finite values; the query is transformed (rotation, normalise); `nprobe` nearest centroids are found by a full scan of all `nbucket` centroids and a partial sort; for each probed bucket one `SELECT ... WHERE bucket = 0+?` runs, the PQ lookup table is built (one per bucket with residuals, once without), each list's blob is scanned, candidates go into a K-heap. Results are sorted and held in memory for the cursor | `9194` to `9268`, `8435` to `8530`, `6843` |
| Streaming | `streaming:1`: the first K are returned; if SQLite asks for more, the next-nearest unprobed buckets are scanned until enough results exist. Used for filters that live outside the index | `6525`, `8505` to `8520` |
| Metadata filters | Applied **inside** the scan, before distance work, per list: for each filter the packed metadata array of that list is read from `t_meta` (one row per list per column), compared entry by entry, and a bitmask of excluded entries is made; the code scan skips them (`vec1DoMetaFilters`). It is a pre-filter within the probed buckets: it does not widen `nprobe`, so a selective filter can return fewer than K rows while unprobed buckets still hold matches. In `index:none` mode the filters become a SQL `WHERE` and are exact. A `WHERE` on any other column, or a join, is applied by SQLite after the K rows return (post-filter), which is why streaming mode exists | `7950`, `8381`, `9078` |
| `distance` column | Hidden. In an ANN query it is the heap value of the row (approximate for PQ/BQ, exact for no quantizer, squared L2 or `1 - cos`). In a full scan it is not a distance: it returns the string `{bucket:..., coarse_error:..., reconstruction_error:..., code: [...]}` for diagnostics | `9583`, `9519` |
| Cost in pages [I, derived] | One `t_config` read, then for each probed bucket one `t_idx_idx` lookup plus the bucket's list blobs, which are read whole through overflow chains of about 4 KiB pages (default page size). With `p` the resolved bucket count (`nprobe` itself when at least 1, else `max(1, trunc(nprobe * nbucket))`), bytes read per query are about `p/nbucket * N * (M + 4)` for PQ with `M` code bytes, and `p/nbucket * N * (4d + 4)` for no quantizer; each filter column adds one `t_meta` row per probed list; each returned row that needs a column other than rowid and distance adds one `t_base` lookup. Example: N=1,000,000, M=32, 1,000 buckets, `nprobe` 0.05 gives 50 buckets and about 1.8 MB of codes, roughly 440 pages. The same N at d=768 with no quantizer reads about 154 MB. Balanced buckets assumed; not measured | |

## 7. Deletes and updates

[S]

- **Delete.** `DELETE FROM t_base WHERE id=? RETURNING vector`, then locate the list. With a PQ model the stored vector is re-quantized to find the bucket (a hit in a near-tie bucket or, if absent, a scan of every bucket by blob handle, `vec1.c:11575` to `11620`); with a no-PQ index the bucket is read from `t_base`. Then the entry is replaced by a tombstone with `sqlite3_blob_write`, in place, in the stored blob (`11705` to `11720`). Queries skip tombstones (`8412`, `8210`).
- **Compaction.** When tombstones in a list would exceed 20% of its entries (`VEC1_TOMBSTONE_THRESHOLD(n) = n*2/10`, `vec1.c:11556`), that one list is read, rewritten without tombstones (including its `t_meta` arrays), and stored again (`11668` to `11700`, `vec1ListBuilderCompress`, `10126`). There is no global compaction, and no merge of small lists: lists that shrink stay small. `blocksize-min` only controls which list an append reopens.
- **Update.** Delete of the old entry plus insert of the new one; a rowid change deletes at the end (`vec1.c:11800` to `11806`). The delete half writes a tombstone in place; if that crosses the 20% threshold, the whole list (up to `blocksize`) is read and rewritten as under Compaction. The insert half reopens a list shorter than `blocksize-min` (about 16 KiB) or starts a new one, and rewrites it at `xSync`. The `t_base` row is rewritten too.
- **Rebuild** is the only operation that removes all tombstones and re-balances lists. It re-fits the model only when the caller passes a model freshly trained with `vec1_train()`; `rebuild(NULL)` re-encodes with the current model (`vec1.c:11457`, `11538` to `11542`).

## 8. Limits and known gaps

| Item | Value [S] |
|---|---|
| Vector length | 2 to 4,096 float32 elements; fixed by the first vector (`vec1.c:1883`, `11387`) |
| Element type | float32 only; int8, int32, and float16 are on the roadmap [D]. Non-finite values (NaN, Inf) are refused (`3286`, `11789`) |
| Distances | L2 (squared) and cosine. Dot product is on the roadmap [D] |
| `nbucket` | 0 or 2 to 65,536. `codesize` 1 to 256. `nthread` 1 to 128. K to 32 Mi. Metadata columns to 256 |
| Metadata | Any SQLite value; "optimized for small values" [D]. Binary collation only is pushed down (`vec1.c:9638`) |
| Known gaps in the source | `TODO: Should this be disallowed if there are active readers?` at `rebuild` (`11456`); a `TODO` in the k-means code (`2943`); the roadmap [D] lists: more testing, a graph index (HNSW or DiskANN "some variant") as an alternative, a faster `count(*)`, partition keys, other byte orders, dot product, multi-threaded queries |
| Byte order | Vectors and models are machine-order floats; a file is not portable between hosts of different endianness [D] |
| Other | A model trained on one dimension cannot be installed on a table of another (`vec1.c:11501`). A rebuild holds the write lock for its whole run. No incremental model update |

## 9. Provenance

- **Maintainer.** The SQLite project (sqlite.org). The file begins with the SQLite blessing, dated 2026-02-04, and lives in the SQLite source tree as `ext/vec1/vec1.c` (`vec1.c:1` to `19`). The overview page is on sqlite.org and links the tree. The named authors were not looked up. [S, D]
- **Version and maturity.** Software version `0.8`, model header version 4 (BQ: 7), shadow-table format version 4 (`vec1.c:55`, `66`, `73`). A reader of an older format refuses it with "unrecognized index version" (`8590`). The overview page lists "more and better testing" and "more and better optimization of almost all paths" as future work, and the index format is not frozen (format versions below 1.0). Treat it as a young component. [S, D]
- **Age.** The file is dated 2026-02-04; the 0.8 release is part of 3.54.1. HumemDB vendors it and pins its checksum. [S]
- **License.** Public domain (the SQLite blessing in the header, `vec1.c:3` to `9`), the same as SQLite. [S]

## What tiervec in SQLite must match, and where there is room to do better

Judgements in this section are **[I]**.

| Topic | What `vec1` does [S] | Tiervec must match | Room to do better |
|---|---|---|---|
| Single SQLite writer | One writer, SQLite's. Index changes are staged per connection and written in `xSync`, savepoint, and release as ordinary shadow-table rows; no locks of its own, no files of its own | Do all durable writes inside the host transaction through the host's tables (or a file the host's transaction protocol covers). Never write behind SQLite's back. Stage in memory per connection, flush in `xSync`/savepoint/release, drop the staging at rollback. Handle `ROLLBACK TO` | A graph segment must not be built in `xSync` (that holds the commit). Write only the tail rows in `xSync`; build segments in a separate worker connection after commit, and publish them in one short transaction. `vec1` has no such background path: its only large operation is `rebuild`, one transaction |
| Multi-process consistency | No cache invalidation protocol. Each query re-reads a tiny config table; the model is reloaded only when its version counter changes; everything else is read through SQLite, so any reader sees one committed snapshot | A reader in any process must see one committed set of segments and tail: segment list and manifest must live in a shadow table read inside the query's own snapshot, not in a sidecar file. A segment publish must be one atomic transaction. Per-connection caches need a version key checked at each query start | Cache keyed by a segment id, not by a global model version: a segment never changes once published, so a cached graph stays valid across publishes and only the manifest is re-read. `vec1` reloads the whole model on a rebuild. Check `PRAGMA data_version` to skip the manifest read when no other connection has committed, but only inside the query's own read transaction, after its snapshot is taken: a check before the snapshot can pass, then another connection publishes a segment and trims the tail, and the old manifest with the new tail misses those rows. The value does not change for this connection's own commits, so a publish or write on this connection must drop its cached manifest itself |
| Training and rebuild burden | The index is useless until the caller trains (a `SELECT` aggregate over a chosen sample) and runs `rebuild` (one transaction, deletes and rewrites the whole index, holds the write lock). Only a new `vec1_train()` model refits centroids and codebooks; `rebuild(NULL)` just re-encodes. No drift detection, no incremental retrain. Below that, search is an exact scan | Work with no training step: an untrained table must already search (exact scan, same as `vec1`'s fallback). Accept the same `INSERT ... VALUES('rebuild', ...)` command if #500 asks for a drop-in | No training for HNSW segments, so no model blob, no sample choice, and no full rebuild: the background merge replaces `rebuild`, and each merge reads only its inputs. Tail inserts keep full recall without any parameter. If PQ-like codes are added, train them per segment from that segment's own rows, so drift is bounded by segment age |
| Fresh-write visibility | Rows are in `t_base` at once, in `t_idx` at `xSync`/savepoint/release. An ANN query in the same transaction before a flush probably does not see them [I]. After commit, a reader sees them once it acquires a new snapshot (a reader holding an earlier WAL snapshot does not). The exact scan before training sees all rows | A committed write must be visible to every reader that acquires a snapshot after the commit; a reader holding an earlier snapshot must not see it. The same-transaction read should see its own writes, which `vec1` probably does not guarantee | The exact tail already gives this: scan the tail (in memory plus staged rows) on every query and merge it with the segment results, so a row is searchable the moment it is written, inside the writing transaction too, with no flush needed. This is the clearest correctness win over `vec1` |
| Second copy of vectors | PQ/BQ/OPQ: full vectors in `t_base` plus codes in `t_idx` (about `4d + M` bytes per row, and the full vector is read for reranking). No quantizer: one copy, in `t_idx`, and the base row holds a bucket number | The host table, or a shadow table that stands for it, is the source of truth for the vector, as in `vec1`; reranking and delete read from it | Keep one full-precision copy only: the host's column or a shadow table, never both, and read it through `sqlite3_blob_open` at the needed offset. Graph segments store ids and edges plus, optionally, short codes and not the vectors. Rerank on the single copy inside the engine, so the caller does not have to write the rerank in SQL. `vec1` pushes the rerank to the user |
| Filter handling | Metadata columns are packed per list and filtered in the scan: a pre-filter within probed buckets, no widening of `nprobe`, so selective filters lose recall silently. Other conditions are post-filtered after K rows, with a `streaming` mode as a workaround. Exact in `index:none` | Support the same metadata operators on the same constraint types (`=`, ranges, `IN`, `IS NULL`) so a table can move over, and keep binary-collation semantics. Do not return fewer than K when K matches exist | Plan by selectivity: a small allowed set goes to an exact scan or to the filtered walk; a large one goes to the graph with the filter applied during the walk, and widen the walk until K pass or the segment is exhausted. This is the "behind on filtered search" gap in [RELATED-WORK.md](RELATED-WORK.md), and `vec1` shares it |

## Sources

- `vec1.c` of SQLite 3.54.1, as vendored in `humemai/humemdb` at `crates/humemdb/vec1/vec1.c` (SHA-256 above). Read in full for the paths above; the SIMD kernels, the k-means and OPQ numerics, and the JSON parser were not read line by line.
- [sqlite.org/vec1](https://sqlite.org/vec1), [sqlite.org/vec1doc.html](https://sqlite.org/vec1doc.html), [sqlite.org/vec1ref.html](https://sqlite.org/vec1ref.html), read on 2026-12-09. The benchmark page (`vec1bench`) and the video were not read.
