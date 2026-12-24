# DiskANN3 with 8-bit codes in RAM, a change log in SQLite, and a snapshot file (tiervec#723)

A research prototype for one question: can DiskANN3's in-memory graph be the engine under my own transaction and durability layer in SQLite, for an agent memory where rows are added, changed, and deleted all the time? The earlier prototype in [`../diskann3`](../diskann3) kept the graph in SQLite and was too slow. Here the graph is a cache in memory.

Status: the correctness tests pass with cosine and with L2, with the graph update in the background thread ([cosine](results/test-cos-background.txt), [L2](results/test-l2-background.txt)) and at the commit ([cosine](results/test-cos-commit.txt), [L2](results/test-l2-commit.txt)). The kit in [`kit/`](kit) ran the write mix at 100,000 and 1,000,000 vectors ([results](#results)). The read mix has not run.

## Results

The write mix of #723: mostly changes, 200 operations per second, cosine, 768 dimensions, a quota of 4 cores. The limits are a recall@10 of at least 0.95 at every checkpoint, a search p99 of at most 100 ms, and no operation over 1 second. Times count from the moment an operation was due.

|  | 100,000, background | 100,000, commit | 1,000,000, background | 1,000,000, commit |
|---|---|---|---|---|
| Lowest recall@10 | 0.935 | 0.940 | 0.961 | 0.961 |
| Search p50 / p99, ms | 0.8 / 1.5 | 0.8 / 44.3 | 1.5 / 6.0 | 1.7 / 5,344.5 |
| Add p50 / p99, ms | 0.2 / 8.4 | 1.2 / 42.5 | 0.2 / 9.9 | 2.2 / 5,416.7 |
| Slowest operation, ms | 31 | 302 | 33 | 10,812 |
| Load, s | 13 | 12 | 261 | 304 |
| Peak memory, MiB | 488 | 443 | 1,879 | 1,859 |
| Written per changed row, kB | 39 | 39 | 37 | 37 |
| CPU s per 1,000 operations | 1.29 | 1.18 | 1.92 | 2.10 |
| Open after the run, s | 0.3 | 0.4 | 57.3 | 56.6 |
| Meets the limits | no | no | yes | no |

One run of each, with other jobs on the other cores of the machine (EX63), so small differences mean nothing. No deleted row came back, and every new row that was probed was found. The full table is [`results/kit-20261223c.md`](results/kit-20261223c.md).

- **With the graph updated in the background, it meets every limit at 1,000,000 vectors.** At 100,000 it misses the recall limit: the effort of 60 that the load chose for a target of 0.95 leaves no margin once rows change.
- **With the graph updated at the commit, single writes wait for up to 11 seconds** at 1,000,000 vectors. The writer then pays for the cleanup of edges to deleted rows and for the snapshot. That this is the cause is read from the code, not measured.
- **An open after the run takes about 57 seconds** at 1,000,000 vectors, because the last snapshot was 101,555 changed rows old and they are inserted again. More snapshots would make it shorter, at about 1.1 GB written for each.

**Changed after these runs** (the tables above are from the code before): a search answers for its connection's view; a filtered search; the saved file is checked against every row it may hold; in-place deletes run in parallel at open; a clean close saves; neighbour codes are prefetched; a save no longer fails on Windows. On a laptop, at 100,000 rows, replaying 10,000 changes at open went from 6.9 to 7.8 s down to 3.3 to 3.8 s on 4 threads (`replaycheck`). The open after a clean close replays nothing; `DKM_SAVE_ON_CLOSE=0` turns that save off. [`kit-sqlmem/`](kit-sqlmem/) ends the stream of `dkm` with the save off, so that its first open is the crash-like one of the runs above, and then measures the open after a clean close too.

## How it works

| part | what it does |
|---|---|
| `base(id INTEGER PRIMARY KEY, v BLOB)` | the user's table, the only place with the exact vectors |
| `dk_log(seq, id, tag)` | one row per changed id, added by triggers on `base`, so in the user's own transaction |
| graph in RAM | DiskANN3 v0.64.0 (MIT): 32 links after a prune (up to 41 with slack), build beam 200, alpha 1.2, one byte per dimension |
| search | answers for the view of the searching connection ([below](#which-rows-a-search-answers-for)); the graph candidates that can be among the `k` nearest are reranked with the vectors of `base` ([rows read from the host](#rows-read-from-the-host)) |
| graph update | reads committed log rows, then inserts or deletes in the graph with no database lock held; removes edges to deleted rows with DiskANN3's consolidation; when it runs is a parameter (below) |
| `<database>.dkindex` | snapshot of codes, links, and quantizer, written when more than 10% of the rows changed and at a clean close (more than 1% changed); the log before the previous snapshot is then trimmed |
| open | loads the snapshot, if the log still holds its last applied row and the newest row it may hold vectors from, and applies the log after it; otherwise builds from `base` |

Writes are plain SQL, so commit, rollback, and savepoints are SQLite's own.

## Which rows a search answers for

A search answers for the rows that its connection sees, also inside an older read transaction and in a second process.

- Rows that the graph lacks come from the log rows after the last applied one, and are compared exactly.
- Rows that the graph holds newer than the view (read by the applying side after the view was taken) are named in a history in memory, hidden in the graph, and compared as the view has them. The history keeps 1,048,576 changes.
- A view that the graph cannot be related to is answered by comparing every row of `base`: older than the history or than the loaded snapshot, a log that another process trimmed past the graph, or a restored backup. `Stats::full_scans` counts these.
- Several `Index`es, in one process or several, may open one database. The one that holds `<database>.dkindex.lock` saves and trims; the others follow the log, and load again when it was trimmed past them. Opening one needs write access to the database.

## Filtered search

`search_filtered(c, q, k, allowed)` searches the rows of `allowed` (row ids, ascending) and returns `k` rows whenever that many are in the view. Up to 2,000 allowed rows, or 2% of the table, are compared exactly. Above that it uses DiskANN3's two-hop filtered walk, and compares exactly when the walk meets too few allowed rows. `filtercheck` measures recall@10 and time with 50%, 20%, 10%, and 1% allowed, spread at random or close together with queries that point elsewhere. On a shared laptop, cosine:

| | 20,000 rows | 100,000 rows |
|---|---|---|
| recall@10, all eight cases | 1.000 | 0.994 to 1.000 |
| searches that returned fewer than 10 rows | 0 | 0 |
| p50, ms | 0.3 to 3.4 | 1.9 to 6.1 |

DiskANN3's other walk (inline, with a list that grows when few rows are allowed) took 1 to 1.5 ms at 100,000 rows with 10% to 50% allowed, but reached a recall@10 of only 0.95 to 0.98.

## When the graph is updated

| `apply` | what happens | the list that a search scans exactly |
|---|---|---|
| `background` (default) | a thread applies committed rows | rows of open transactions, and committed rows that the thread has not reached |
| `commit` | the caller calls `committed()` after `COMMIT`; it applies the rows before it returns, and there is no thread | rows of open transactions only |
| a number N | as `commit` for up to N pending rows, the thread above that | between the two |

A search reads the list in all three, so a transaction always sees its own writes. A crash between the commit and the graph update is repaired by the replay of `dk_log` at the next open. In `commit` mode the writer pays for the insert, and also for consolidation and a due snapshot. `committed()` never fails the caller: the commit stands, and an error is counted in `stats`.

The number form passed the cosine tests with N = 100 ([`results/test-cos-upto100.txt`](results/test-cos-upto100.txt)). Its speed is not measured, and the kit has no label for it.

## Choices that differ from the first design, and why

- **No ready-made DiskANN3 in-memory index; a provider of my own over the `diskann` core crate.** The graph algorithms are DiskANN3's, the storage is [`src/graph.rs`](src/graph.rs). The two ready-made ones do not fit. In `diskann-providers` 0.64.0, in-place delete exists only for providers that also hold the full vectors (`model/graph/provider/async_/inmem/full_precision.rs` line 613 and `product.rs` line 510), and a loaded delete table starts empty (`provider.rs` line 506). `diskann-inmem` at the commit of the bake-off has no save and load ([`adapter`](../../752-core-bakeoff/adapters/diskann3/src/lib.rs), `bk_save`) and no public access to its codes and links.
- **`dk_log` has a random `tag` and no `op`.** The state of an id is read from `base`, so the operation is not needed. SQLite hands out the `seq` of a rolled-back row again, and a restored backup can reach the same `seq` with other rows. The tag tells them apart, and a snapshot is used only if the log still has its `seq` with its tag.
- **The set of hidden ids is not kept in memory.** Each search reads the pending log rows through the caller's connection. That gives a transaction its own writes, and rollback needs no code.
- **A snapshot is a file, not blobs.** Blobs would pass through the WAL under the write lock.
- **Alpha 1.2 with `saturate_after_prune`.** With alpha 1.2 alone the graph is too sparse, the same finding as in the earlier prototype. [`alpha_check.sh`](alpha_check.sh) compares four settings ([`results/alpha-check.txt`](results/alpha-check.txt)).

## Limits of the prototype

- The base table has the fixed names above.
- The quantizer is trained once, at the build. Vectors that drift away from that sample are not handled.
- In `commit` mode, a caller that forgets `committed()` leaves rows in the list until the next call or the next open.
- With `apply` as a number, a small commit may wait for the thread, so it is not always in the graph when `committed()` returns.
- A blob of the wrong size makes a build fail. Applied later, it is left out and counted; until then it makes searches fail.
- Below 1,000 rows there is no graph, and `dk_log` is not trimmed.
- A snapshot that fails (a full disk) is tried again after every batch.
- A database restored underneath an open `Index` is noticed by the applying side. A search that runs before that, with a view that ends before what the graph holds, is not checked against the restored history.
- Not run on Windows.
- No many small collections.

## tiervec's own adapter on the same stream

The arms `tv-segments` and `tv-onegraph-t5000` ([`src/tv.rs`](src/tv.rs)) run tiervec's `SqliteIndex` over the same `base` table: 8-bit codes, centred, `mergeMode` INSERT, 32 links, `buildThreads` 3, with the default segments or with one graph (`maxSegments` 1, `tailLimit` 5000). Each has two forms: codes only (`graph.sq8Only`), and `-recheck`, where a search rescores from `base`. The `-recheck` arms and `dkm` are one group (8-bit codes, exact recheck from the host table); codes only is another. The kit [`kit-sqlmem/`](kit-sqlmem) runs `dkm` and the four from one commit and one program, three times each, and prints one table; it has not run on a benchmark host. All arms get the same stream, limits, quota, grid of efforts, and rule that picks the effort: the least whose recall@10 on the 100 tuning queries is at least 0.97, else the least within 0.002 of the best (the rule of the fair round in [`../../752-core-bakeoff`](../../752-core-bakeoff)). What cannot be made equal:

| | `dkm` (DiskANN3) | `tv-*` (tiervec) |
|---|---|---|
| exact vectors in a search | the candidates that can be among the `k` nearest are reranked with the fp32 rows of `base` (at most 40 before) | codes only: none for a sealed row. `-recheck`: the candidates that can be among the `k` nearest are rescored from `base`, by the same rule ([#839](https://github.com/humemai/tiervec/pull/839)) |
| maintenance | one thread, applies each committed row | two threads: one seals at `tailLimit` rows, one merges; a merge builds on up to 3 threads |
| index on disk | a snapshot file beside the database | segment images inside the database |
| close and open | the open loads the file and replays the log | the open reads the manifest, the first search reads the segments; both are in `open_ms` |
| graph | alpha 1.2, up to 41 links with slack | alpha 1.0, 32 links in layer 0, upper layers |

## SQLite's vec1 on the same stream

The arms `vec1-flat` and `vec1-ivf` ([`src/vec1.rs`](src/vec1.rs)) run SQLite's own vector extension on the stream of the other arms, to show whether a new engine clearly beats what HumemDB uses today. The source is the file that HumemDB ships ([`vec1/PIN`](vec1/PIN)), compiled against the harness's SQLite 3.55.0 (HumemDB runs it on 3.54.1), with a second AVX2 object as HumemDB builds it. The kit, [`kit-sqlmem/`](kit-sqlmem/), runs `dkm`, tiervec's segments with the recheck, and the two vec1 arms at 1,000,000 vectors, two runs at a time on two disks.

| arm | what it is |
|---|---|
| `vec1-flat` | what HumemDB's users get today: exact search, no training, `rebuild` with `{index:"flat"}` as HumemDB's vector index makes it |
| `vec1-ivf` | an index that a user can train by hand, not HumemDB's default: `sqrt(N)` buckets, 64-byte OPQ codes, trained after the load on 100 rows per bucket (every third row at 100,000), 200 candidates reranked in SQL with `vec1_cos_distance`; the effort is `nprobe` |

- The vectors are stored once, in vec1's own table. HumemDB's Cypher vector index also has them in the node table, a second copy that the arm does not count.
- 200 candidates, not 100: at 100,000 rows, with every bucket probed, 100 candidates stopped at a recall@10 of 0.992 and 400 reached 1.000. At the target of 0.97 the two differed little (a laptop, not timed). 200 was not measured on its own, and nothing was measured at 1,000,000.
- A vec1 query uses one thread. Training and a rebuild use 3. Compare the CPU row of the tables with that in mind.
- vec1 has no background maintenance, and no model is retrained during the stream. A user would have to retrain as the data changes, and a `rebuild` takes SQLite's write lock for its whole run. `vec1retrain` measures a retrain and the recall before and after it, once, after the stream.
- A search inside a write transaction does not see the rows of that transaction unless `SAVEPOINT s; RELEASE s` runs first (not run here; the stream does no such search).
- A run that falls more than 30 s behind its schedule is stopped and reported as "aborted, too far behind".

## Rows read from the host

A search used to read the 40 nearest graph candidates from `base`. It now reads them as tiervec's SQLite adapter does ([#723](https://github.com/humemai/tiervec/issues/723)): in the order of the least distance each can have, until that is above the `k`-th exact distance read so far, over the whole candidate list. The estimate is the distance from the query itself to the decoded code, and the bound is that estimate less what the code errors add on average (`dim delta^2 / 12` in squared L2; `delta`: the one step of DiskANN3's scalar quantizer), less 4 standard deviations of the rest (about `2 sqrt(D) delta / sqrt(12)`), halved for cosine as the distance is. Rows that drifted outside the range the quantizer was trained on can get estimates far too high, so the reading stops only while the rows read so far have kept to their deviations (root mean square of the overestimate, in deviations, at most 1.5 over at least 8 rows); the `test` command checks this with a drifted cluster under L2. `DKM_RERANK=40` alone runs the old behaviour; `DKM_SIGMAS` sets the 4. In the runs below the recall was that of reading the whole list at every effort. Of 32,000 candidates per metric at effort 320, the estimate lay more than 4 deviations above the exact distance for 4 (cosine) and 0 (L2). Under cosine the quantizer's clamping puts many estimates far below the exact distance, which costs reads and loses nothing. The [results](#results) of the kit above are from before this change.

100,000 vectors, 768 dimensions, `k` 10, no writes, at effort 60 (the first that reaches 0.95 on the harness's 100 queries). A shared laptop, so only the pairs compare:

|  | cosine, 40 rows | cosine, bound | L2, 40 rows | L2, bound |
|---|---|---|---|---|
| Rows of `base` read per search | 40.0 | 10.8 | 40.0 | 11.8 |
| recall@10, 1,000 queries | 0.9504 | 0.9504 | 0.9708 | 0.9708 |
| Search p50, µs, three passes | 524, 563, 533 | 449, 670, 459 | 199, 199, 183 | 179, 177, 165 |
| Search p99, µs, three passes | 658, 701, 653 | 566, 955, 584 | 231, 223, 266 | 209, 201, 200 |

Produced by `recheck` (see [`src/recheck.rs`](src/recheck.rs)).

## Run

```bash
cargo build --release --locked
B=target/release/diskann3-memory-proto
$B test --metric cos --apply background --pool <wikipedia_base_prefix1M.bin> --work <empty folder> --n 1500 --kills 12   # or --apply commit
bash kit/make_kit.sh <pushed commit> <new folder> <kit name>   # then OUT=build, smoke, truth-*, <size>-<mix>-<apply>, summary
```

The stream, the pacing, and the scorer are the `run.rs` and `data.rs` of [`../diskann3`](../diskann3), included by path. Only the arm (`src/arms.rs`) is new.

## Filtered search inside SQLite

[`src/filter.rs`](src/filter.rs) and the kit [`kit-sqlfilter/`](kit-sqlfilter/) measure a filtered search without writes: tiervec, DiskANN3, vec1 (flat and IVF, with its metadata filter and with all rows in order), and exact comparison in SQL of the rows that the condition selects. No results yet.
