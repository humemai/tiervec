# Pre-registration: timed churn comparison (humemai/tiervec#632)

Written before any timed claim of the kit `tiervec-churn-20261217a`. The kit changes only through a new kit; this file is part of its `SHA256SUMS`.

## Question

On a stream of creates, updates, deletes and searches at a fixed offered rate, how do tiervec and the vector indexes that its hosts ship compare on recall against exact search, search latency, write rate and memory per live row? The result names the parts of tiervec that pay for themselves and the ones that have to improve (it feeds #79).

## Arms

Every arm is the engine as shipped at its latest release on 2026-12-17, with the settings below and no tuning. The same courtesy for every engine: each arm's settings are printed in its `result.txt` (`ARM` or `variant=` line) and listed here.

| Arm | Engine and version | Settings (disclosed) | Driven by |
|---|---|---|---|
| `tier` | tiervec Java, this repository at the kit commit (`TieredIndex`) | `TieredIndex.Config` defaults of the kit commit (no setting given: variant `tier tier`), in memory, one searching thread | `AgentMemoryTimed` |
| `arcadedb` | ArcadeDB 26.12.1, `LSM_VECTOR` index (JVector 4.0.2 inside the release) | `dimensions 768, similarity COSINE`, everything else default, one vertex per row, one transaction per write | `AgentMemoryTimed`, embedded API and SQL `vectorNeighbors` with no beam argument |
| `lucene` | Lucene 10.6.1 HNSW | float32 vectors with an HNSW graph (Lucene99 format), `ByteBuffersDirectory`, maxConn 16, beamWidth 200, search ef 100 (the settings of the arm of #160), a searcher refresh before every search | `AgentMemoryTimed` |
| `sqlite-vec` | sqlite-vec 0.1.9 on SQLite 3.55.0 (apsw 3.55.0.0) | `vec0`, `float[768] distance_metric=cosine`, exact scan (this release has no approximate index), WAL, `synchronous=NORMAL`, 256 MiB page cache | `churn_sqlite.py` |
| `vec1` | SQLite vec1 0.8 (`ext/vec1` of SQLite 3.55.0, unpatched) as a loadable extension on the same SQLite | the manual's form: `nbucket = round(sqrt(N))`, OPQ with `codesize 48` (768 dimensions), sample `100 * nbucket` rows, trained after the load; queries `K 100, nprobe 32`, reranked by `vec1_cos_distance` to 10; rows written later are quantized against the trained model and never retrained; same SQLite settings as `sqlite-vec` | `churn_sqlite.py` |
| `libsql` | libsql 0.1.11 (Python), `libsql_vector_idx` | `metric=cosine, compress_neighbors=float8` (the form of the libSQL documentation's example; its default, uncompressed neighbors, took 2.4 GB for 20,000 rows at 768 dimensions in calibration, about 120 KB per row), other index settings default (max_neighbors 3*sqrt(D), alpha 1.2, search_l 200, insert_l 70), index created before the load; WAL, `synchronous=NORMAL`, 256 MiB page cache as the SQLite arms; `vector_top_k('t_idx', q, 10)` | `churn_sqlite.py` |

The arms differ in where they keep data: `tier`, `lucene` hold their index in the JVM heap; `arcadedb`, `sqlite-vec`, `vec1` and `libsql` keep it in database files behind their own caches. Memory per row below is the process's resident set, so each arm pays for what it really holds. nprobe 32 for `vec1` is set here, before any run, from the manual's guidance; a different nprobe is a different kit.

Not in this kit: the SQLite adapter of tiervec (Rust), which the issue also names. Its arm needs the Rust harness of `bench/vec1` extended with this workload; it is tracked in #640 and the comparison of this kit does not wait for it. Also not here: filters, restarts (the Java program times them, off for this study), and the shapes of many small memories and of the large shared memory of #60.

## Workload

One runbook file per data set, size and mix, generated once by `AgentMemoryTimed --write-runbook` (seed 1) and read by every arm; its SHA-256 is in each result and in `data/runbooks.sha256`.

| Item | Value |
|---|---|
| Data, primary | real embeddings: Wikipedia Cohere 768 (the files of kit `tiervec-vec1-20261216`, `wiki-cohere-768`), the first 3,000,000 rows (for the 1M runbooks) or 600,000 rows (for 100k) of the base file, scaled to length 1, exact duplicates dropped, clustered into 8 clusters by spherical k-means (`prep_pool_bin.py`). The generator draws rows and replacement rows from these clusters and queries from held-out vectors of the same clusters, so the clusters share graph edges as real data does. Tag `wiki` |
| Data, secondary | generated clustered unit vectors (16 clusters, noise in a 48-dimensional subspace, `latent 48`), 100k only, to compare with the real set. Tag `gen`. Generated data alone does not hold for this comparison: its clusters share almost no graph edges (0.0001 to 0.0008 of the edges, against 0.27 to 0.37 on real embeddings, TIER-POLICY S22 against S23) |
| Load | 1,000,000 rows (`wiki-1m`) or 100,000 (`wiki-100k`, `gen-100k`), applied at once, not measured |
| Churn | the first round after the load: 30 percent expire (oldest rows deleted), 30 percent one cluster deleted, 30 percent updates, the rest deleted and added again under the same id; replacement rows from the cluster that grows; some writes in batches of 1 to 50 (applied one by one; an arm without atomic batches is not asked for them) |
| Mixes | `read`: 4 searches per written row; `write`: 1 search per 8 written rows |
| Rate | 200 offered operations per second (a batch is one operation); operation i of the window is scheduled at start + i / 200 s, a late operation does not move the schedule, latency runs from the scheduled start |
| Window | the first 40,000 operations after the load (200 s), of which the first 20 percent are not measured |
| Write visibility | a write is finished when the next search sees it (Lucene's refresh is inside the write; ArcadeDB and the SQLite family commit one transaction per write, in the load groups of 1,000 or 5,000 rows) |

Searches ask for the top 10. After the window (untimed) 200 queries of the window are scored against exact search over the live rows at that moment.

## What is measured, per cell

Recall at 10 against exact search; p50 and p99 (and maximum) latency of searches and of writes; achieved write rows per second and whether the rate was sustained (backlog, the lateness of the last measured operation minus that of the first, at most 1,000 ms, and no failed write); process CPU seconds per 1,000 operations; engine memory: the resident set after the window minus the resident set before the engine opened (the runbook is in the process before it), and the peak of the resident set from the open on (`VmHWM` after a reset through `/proc/self/clear_refs`); for the Python arms also the load seconds. Cells that print no scored rows (rows 0, or recall 0, or no operations) are not results.

## Runs

Cells are `<arm>-<data>-<size>-<mix>-r<N>` (data `wiki` or `gen`, size `100k` or `1m`, as `wiki-1m`; `gen` exists at 100k only); the study is every arm on `wiki-1m` on both mixes, runs r1 to r3. r4 and r5 follow for an arm and mix when the search p50 of its first three runs spreads by more than 5 percent ((max - min) / median). The `wiki-100k` cells run first as a calibration of time and memory and are reported beside the 1m ones; the `gen-100k` cells are reported beside `wiki-100k` as the secondary set, with one run each (r1) unless a spread asks for more. Valid runs only count: a run whose host throttled while it ran (`HUMEMOPS_RUN_SAMPLES`, `throttle_ms` grew) is invalid and repeats, at most twice; three throttled attempts mean "not decided because of heat". The host timing rules of the Worker apply (timed, turbo off, cores of one type).

The Python arms stop the window (warm-up included) at the first operation that is more than 30 seconds late (`abortedAtOp` in the result line): that run is not sustained, its latencies are those of the measured operations done by then (none when it stops in the warm-up), and its recall is scored on the rows applied by then; an arm that cannot keep up would otherwise run for hours. The Java arms have no such cutoff.

## Bars (fixed now)

1. An arm holds recall when the median recall at 10 over its valid runs is at least 0.95; it is sustained when every valid run is sustained at 200 operations per second.
2. Among the arms that hold recall and are sustained, tiervec is competitive on search when its median p99 search latency is at most 1.20 times the lowest of those arms, and on memory when its engine memory per row is at most 1.50 times the lowest of them. These two bars and the recall bar are evaluated per mix by `summarize.py` and printed under each table.
3. A bar that tiervec misses is a finding and is published as measured, with the arm and the numbers; it opens an issue about the part that has to improve. An arm that does not hold recall or is not sustained is reported with its numbers and is not compared on latency.
4. No cell is dropped or rerun because of how it looks. A run that is invalid for a reason outside the engine (heat, a host fault) repeats; one that fails inside an engine is a result of that engine.

## Limits (disclosed, not hidden)

- One embedding model and domain (Wikipedia, Cohere 768); the runbook's churn (clusters that grow, expire and are replaced) is generated over real vectors, not recorded from an agent.
- One offered rate; a ladder of rates is a second kit.
- The SQLite arms are driven from Python (per-operation overhead of about tens of microseconds, against operations of milliseconds); the Java arms from the JVM. Both measure from the scheduled start, so queueing is counted the same.
- ArcadeDB brings its own JVector (4.0.2) and Lucene (10.6.0); the `lucene` arm uses 10.6.1, the newest release.
- `sqlite-vec` scans exactly, so its recall is 1 by construction and its latency grows with the rows.
- tiervec is a library in the JVM here, not a hosted index inside ArcadeDB: the comparison is the index's cost, not an end-to-end database.
