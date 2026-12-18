# Pre-registration: timed churn comparison of tiervec's SQLite adapter (humemai/tiervec#632, #640)

Written before any timed claim of the kit `tiervec-churn-20261218`. The kit changes only through a new kit; this file is part of its `SHA256SUMS`. It replaces the pre-registration of the unrun kit `tiervec-churn-20261217a`, whose Java arms are gone (Java was removed from the library, #651); no claim of that kit ever ran. What changed, in one place:

| | Kit 20261217a (never run) | This kit |
|---|---|---|
| tiervec arm | tiervec Java, in memory | tiervec's SQLite adapter, `SqliteIndex::create_over` on a plain table (Rust), as the main arm |
| Other arms | Lucene HNSW, ArcadeDB `LSM_VECTOR`, sqlite-vec, vec1, libSQL | sqlite-vec, vec1, libSQL |
| Runbook writer | Java, `AgentMemoryTimed --write-runbook` | Rust, `vec1-head-to-head write-runbook` (below) |
| Claims | one cell per arm, run apart | one claim per data set, size, mix and run; every arm inside it, interleaved, with an A/A control |
| Reading | medians over runs against fixed bars | the same bars, plus a paired reading and an A/A band, and rules for a shared host (below) |

## Questions

1. Under a stream of small creates, updates and deletes at a fixed offered rate, with every write visible to the next search, how does tiervec inside SQLite compare with what SQLite users have today (vec1, sqlite-vec, libSQL's vector index) on recall at 10 against exact search, search latency, write rate and latency, whether the rate is sustained, CPU per 1,000 operations, and memory per live row?
2. Which of the bars below does tiervec miss, and by how much (this names the parts that have to improve and feeds #79)?
3. How large is the noise of the measurement itself on the host it ran on (the A/A control), so that no difference smaller than it is read?

## Arms

Each arm is the engine as shipped at its latest release on 2026-12-18, with the settings below and no tuning; each arm's settings are printed in its `result.txt` (`ARM` line) and listed here. One SQLite for every arm that can load it: SQLite 3.55.0 is the latest release (apsw 3.55.0.0 was released on 2026-12-14; rusqlite 0.44 bundles 3.55.0).

| Arm | Engine, version and SQLite | Settings (disclosed) | Driven by |
|---|---|---|---|
| `tv-sqlite` | tiervec `SqliteIndex` (Rust, this repository at the kit commit), `create_over`, rusqlite 0.44 with its bundled SQLite 3.55.0 | plain table `base(id INTEGER PRIMARY KEY, v BLOB)` (the host column holds the only copy of each vector, store-once), cosine, `Config::defaults()` with `graph.sq8` (the setting `create_over` needs): `tailLimit 2000`, `maxSegments 2`, `mergeFan 2`, `M 16`, `efConstruction 200`, search `ef 200` and `compactEfSearch 70` (the library defaults, no sweep); build threads as the Python arms (below); WAL, `synchronous=NORMAL`, 256 MiB page cache, no mmap. Writes are plain SQL on the host table, one autocommit statement per write (a batch is applied statement by statement, as in the Python arms); `maintain` runs after each write operation (it seals the tail at `tailLimit` and merges when due, the call a host makes after a commit, there being no background worker in the adapter), and its time is inside the write latency | `vec1-head-to-head churn` |
| `tv-sqlite-aa` | the same, the A/A control | identical in every setting | the same |
| `vec1` | SQLite vec1 0.8 (`ext/vec1` of SQLite 3.55.0, unpatched) as a loadable extension in apsw 3.55.0.0, SQLite 3.55.0 | the manual's form: `nbucket = round(sqrt(N))`, OPQ with `codesize 48` (768 dimensions), cosine, sample `100 * nbucket` rows, trained after the load; queries `K 100, nprobe 32`, reranked by `vec1_cos_distance` to 10; rows written later are quantized against the trained model and never retrained; WAL, `synchronous=NORMAL`, 256 MiB page cache | `churn_sqlite.py` |
| `sqlite-vec` | sqlite-vec 0.1.9 in apsw 3.55.0.0, SQLite 3.55.0 | `vec0`, `float[768] distance_metric=cosine`, exact scan (this release has no approximate index), same file settings | `churn_sqlite.py` |
| `libsql` | libsql 0.1.11 (Python), `libsql_vector_idx`, on libSQL's own SQLite 3.45.1: libSQL ships its own library and cannot load 3.55.0; 0.1.11 (2025-09-02) is its latest release | `metric=cosine, compress_neighbors=float8` (the form of the libSQL documentation's example; its default, uncompressed neighbors, took 2.4 GB for 20,000 rows at 768 dimensions in calibration, about 120 KB per row), other index settings default (max_neighbors 3*sqrt(D), alpha 1.2, search_l 200, insert_l 70), index created before the load; same file settings; `vector_top_k('t_idx', q, 10)` | `churn_sqlite.py` |

All arms keep their data and index in one SQLite file behind a 256 MiB page cache inside the process, so the resident set above the baseline is comparable between them. nprobe 32 for `vec1` is set here, before any run, from the manual's guidance; a different nprobe, or a different `ef` for tiervec, is a different kit (tiervec's recall at the defaults is a result, and a shortfall is reported, not tuned away).

Left out, and why: Lucene HNSW and ArcadeDB's `LSM_VECTOR` ran inside `AgentMemoryTimed`, `ArcadeMemoryArm` and `java/src/bench`, which are gone with the Java removal (#651; they exist only on the branch `java-final`, with a JVM and Maven build chain this kit does not carry). Their arms are not in this kit, and a comparison with them is a later kit with its own harness. The C-interface arm of #632 (the Rust core as ArcadeDB will call it, #649) is not in this kit either.

## Runbook

One runbook file per data set, size and mix, read by every arm of every claim; its SHA-256 is in `$CHURN_WORK/rb-<data>-<size>-<mix>.rb.sha256` and in each claim's folder, and the claim checks the file against it before any arm starts.

The writer was Java (`AgentMemoryTimed --write-runbook`, class `Runbook`, last at commit a178fa60^) and is ported to Rust in `bench/vec1/src/runbook.rs` (`vec1-head-to-head write-runbook`), the same generator (Java's `SplittableRandom`, the same draws in the same order, fdlibm `log` and `cos` as `StrictMath` has them) and the same format 2 file. No runbook file of the Java era is kept (nothing of kit 20261217a ran), so there is no earlier runbook to reproduce. Instead the port was checked against the Java program itself, built from a178fa60^ and run on 2026-12-18 with the same parameters: three runbooks, one of real vectors (a pool of 40,000 Wikipedia Cohere vectors, 2,000 rows, turnover 0.5, read mix), one of generated vectors (latent 48, 768 dimensions, 2,000 rows, turnover 0.5, write mix) and one of generated vectors without latent (16 dimensions, 500 rows), are byte for byte equal (`cmp`; SHA-256 `b4b8c971...`, `83c76238...`, `5e3349f7...`); the third is pinned in the unit test `java_bytes` of the harness. The runbooks of this study are new files (the first of their kind), versioned by the kit commit that wrote them and by their SHA-256; they are what the Java program would have written for the same pool, seed and parameters.

| Item | Value |
|---|---|
| Data, primary | real embeddings: Wikipedia Cohere 768 (`wiki-cohere-768` of the vec1 kit), the first 3,000,000 rows (for the 1M runbooks) or 600,000 rows (for 100k) of the base file, scaled to length 1, exact duplicates dropped, clustered into 8 clusters by spherical k-means (`prep_pool_bin.py`). The generator draws rows and replacement rows from these clusters and queries from held-out vectors of the same clusters. Tag `wiki` |
| Data, secondary | generated clustered unit vectors (16 clusters, noise in a 48-dimensional subspace, `latent 48`), 100k only, to compare with the real set. Tag `gen`. Generated data alone does not hold for this comparison: its clusters share almost no graph edges (0.0001 to 0.0008 of the edges, against 0.27 to 0.37 on real embeddings, TIER-POLICY S22 against S23) |
| Load | 1,000,000 rows (`wiki-1m`) or 100,000 (`wiki-100k`, `gen-100k`), applied at once in transactions of 5,000 rows, not measured; the index of an arm is built at the end of the load (tiervec: `create_over`, then seals until the tail is empty and `maintain`; vec1: train and rebuild; libSQL: maintained during the load) |
| Churn | rounds after the load, each retiring a tenth of the rows (turnover 0.1 is one round; the write mix at 100,000 rows has about 11,000 operations per round, because its writes are batched and it has 1 search per 8 rows, so that mix is written with turnover 0.5, 5 rounds, about 54,000 operations; the read mix has about 77,000 operations in its first round at 100,000 rows and ten times that at 1,000,000; counts scaled from the writer's own `operationsAfterLoad` at 20,000 rows: 15,323 for the read mix and 2,235 per round for the write mix, and the writer prints the exact figure for each runbook). The window is the first 40,000 operations after the load; the writer refuses to finish a runbook with fewer operations after the load than the window needs (`--min-window-ops`), and the replay refuses a window that the file cannot fill. A round: 30 percent expire (oldest rows deleted), 30 percent one cluster deleted, 30 percent updates, the rest deleted and added again under the same id; replacement rows from the cluster that grows; some writes in batches of 1 to 50 (applied one by one) |
| Mixes | `read`: 4 searches per written row; `write`: 1 search per 8 written rows |
| Rate | 200 offered operations per second (a batch is one operation); operation i of the window is scheduled at start + i / 200 s, a late operation does not move the schedule, latency runs from the scheduled start |
| Window | the first 40,000 operations after the load (200 s), of which the first 20 percent are not measured |
| Write visibility | a write is finished when the next search sees it: every arm commits each write statement before the next operation (tiervec searches the host table's tail exactly, so a row is found at once) |

Searches ask for the top 10. After the window (untimed) 200 queries of the runbook's searches (every 1/200th of all searches in the file up to the end of the window, those of the load included: they are held-out queries of the same clusters, so most of the 200 are load-time queries at 1,000,000 rows) are scored against exact search over the live rows at that moment.

## What is measured, per arm and claim

Recall at 10 against exact search; p50 and p99 (and maximum) latency of searches and of writes; achieved write rows per second and whether the rate was sustained (backlog, the lateness of the last measured operation minus that of the first, at most 1,000 ms, and no failed write); process CPU seconds per 1,000 operations; engine memory: the resident set after the window minus the resident set before the engine opened (the runbook index is in the process before it), and the peak of the resident set from the open on (`VmHWM` after a reset through `/proc/self/clear_refs`); the load seconds. An arm's run that prints no scored rows (no operations, or `scoredQueries=0`) is not a result; a measured recall of 0 is a result and stays in the medians. An engine error in the load, the build or the scoring is written as a failed result (`SUMMARY status=FAILED`, no `RUNG` line) and listed by `summarize.py` under "Engine failures". A run is stopped (window and warm-up) at the first operation more than 30 seconds late (`abortedAtOp` in the result line): that run is not sustained, its latencies are those of the measured operations done by then, and its recall is scored on the rows applied by then. A cutoff run stays visible (its own column in the tables, its numbers in `result.txt`), and its recall and counts are never pooled with those of full-window runs: the recall of an arm is the median over its full-window runs, and `n/a` when it has none.

## Runs and interleaving

A claim is `<data>-<size>-<mix>-r<N>`: it runs every arm once on one runbook, one arm after another, in an order that rotates with N (r1: `tv-sqlite`, `vec1`, `sqlite-vec`, `libsql`, `tv-sqlite-aa`; r2 starts at `vec1`, and so on), so that a neighbour on the host, or a drift of the host, falls on different arms in different claims. `tv-sqlite-aa` is the A/A control: the same arm with the same settings, run again in the same claim. The cells are `wiki-100k`, `wiki-1m` and `gen-100k` (`gen` at 100k only), each on the `read` and the `write` mix, runs r1 to r3 (`gen-100k`: r1 only, unless a spread asks for more). r4 and r5 follow for a data set, size and mix when the search p50 of `tv-sqlite` over its first three valid claims spreads by more than 5 percent ((max - min) / median), or the A/A band of the next section is above 5 percent. The `wiki-100k` claims run first and serve as the calibration of time and memory of the larger ones (libSQL's load seconds decide when `wiki-1m` is queued).

## A shared host, and how each figure is read

Hosts run other jobs beside a claim. The figures fall into two kinds.

| Figure | Depends on the host's other load? | Rule |
|---|---|---|
| Recall at 10, scored queries, live rows, operations, write rows, refused writes | No: set by the engine and the runbook, not by the clock (`maintain` is called after each write, not on a timer) | Counts and recall hold whatever ran beside the claim; they are read from every claim whose arm printed a result |
| Resident set above the baseline and its peak, load seconds' order of magnitude | Not in a way that moves a bar (pages are the engine's own; a neighbour changes the page cache, which is not counted) | Read from every claim; the peak is a maximum over runs |
| Search and write latency, achieved rate, sustained or not, CPU per 1,000 operations | Yes: a neighbour that takes cores, cache or memory bandwidth, or a host that throttles, moves them | Read only from a run that is valid and then only against the A/A band, as below |

A run is valid when the host throttled for at most 1 percent of its time: `throttle_ms` of `HUMEMOPS_RUN_SAMPLES` grew by at most 1 percent of the run's milliseconds between the start and the end of the arm's run (if the counter restarted during the run, its new total counts as the throttling of that attempt, and `heat.tsv` says so). A run that fails this is not a result: it runs again, at most twice; three throttled attempts of an arm mean "not decided because of heat" for that arm in that claim, and the claim goes on to its other arms. Host busy share and CPU pressure are recorded per attempt (`heat.tsv`) as description and never invalidate a run: neighbours are the reason for the interleaving and the A/A control. A run that fails inside an engine (a failed write, not heat) is a result of that engine: it has no scored rows, so `summarize.py` lists it under "Engine failures" with its claim and arm and keeps it out of the medians.

The A/A band: for each claim with both `tv-sqlite` and `tv-sqlite-aa` valid, the ratio `tv-sqlite-aa / tv-sqlite` of the search p50, of the search p99 and of the CPU per 1,000 operations; the band of a data set, size and mix is the largest distance of these ratios from 1, and at least 5 percent. A difference between two arms in a time figure is read only when it is outside the band: `X / tv-sqlite` of the search p99, per claim, is above 1 plus the band in every valid claim (`tv-sqlite` faster), or below 1 minus the band in every one (`tv-sqlite` slower); otherwise the pair is "not separated" (and with no valid A/A pair there is no band and no reading at all), and that is the answer, not a gap to fill with more runs than the rule gives. `summarize.py` prints the ratios, the band and the reading.

## Bars (fixed now)

1. An arm holds recall when the median recall at 10 over its valid full-window runs is at least 0.95; it is sustained when the rate is sustained in most of its valid runs (more than half). A sustained verdict on the time of one run is also a time figure: an arm that is not sustained in every run is reported with the count of runs.
2. Among the arms that hold recall and are sustained, `tv-sqlite` is competitive on search when its median p99 search latency is at most 1.20 times the lowest of those arms and the pair is not read as "tv-sqlite slower" by the A/A rule (without a valid A/A pair there is no band, no reading, and the search bar is not passed), and on memory when its engine memory per row is at most 1.50 times the lowest of them. The bars are evaluated per data set, size and mix by `summarize.py` and printed under each table.
3. A bar that tiervec misses is a finding and is published as measured, with the arm and the numbers; it opens an issue about the part that has to improve. An arm that does not hold recall or is not sustained is reported with its numbers and is not compared on latency.
4. No claim or arm is dropped or rerun because of how it looks. A run that is invalid for heat repeats as above; one that fails inside an engine is a result of that engine.

## Limits (disclosed, not hidden)

- One embedding model and domain (Wikipedia, Cohere 768); the runbook's churn (clusters that grow, expire and are replaced) is generated over real vectors, not recorded from an agent.
- One offered rate; a ladder of rates is a second kit.
- The SQLite arms in Python (`vec1`, `sqlite-vec`, `libsql`) pay a per-operation overhead of tens of microseconds, against operations of milliseconds; the tiervec arm is Rust. Both measure from the scheduled start, so queueing is counted the same.
- libSQL runs on its own SQLite (3.45.1), the others on 3.55.0; the difference is the engine's own and is named in each `ARM` line.
- `sqlite-vec` scans exactly, so its recall is 1 by construction and its latency grows with the rows.
- `tv-sqlite` times `maintain` inside the write latency (a seal of the tail and a merge run in the writer's thread, as a host without a worker would run them); an adapter with a background worker would hide that time from writes. The kit measures the adapter as it ships.
- Not in this kit: Lucene HNSW, ArcadeDB's `LSM_VECTOR`, the C-interface arm (above); filters, restarts, and the shapes of many small memories and of the large shared memory of #60.
