# The database test: vector index libraries inside SQLite (tiervec#752)

The bake-off compares libraries alone. This test puts them into SQLite, because the engine to pick is the one that makes the best vector database, beside tables, graph, and text in one file. It reuses the bake-off's adapters ([`bakeoff.h`](../752-core-bakeoff/include/bakeoff.h)), its streams, exact answers, filtered workload, pacing, and scorer ([`stream-common`](../stream-common)). Nothing here is timed on a laptop.

## Database

The rows are the truth: `items(id, owner, v)` holds fp32 vectors, `docs(id, stamp)` stands for the other data. Every add, update, and delete is one durable transaction. The same settings for every engine:

`journal_mode=WAL`, `synchronous=NORMAL` (`FULL` as a second case at 100K), `page_size=4096` with 8 reserved bytes and the `cksumvfs` page checksum, `cache_size=-32768` on the writer, `mmap_size=0`, `wal_autocheckpoint=1000`, `journal_size_limit=64 MiB`, `foreign_keys=ON`, `busy_timeout=5000` (a writer that times out tries again; the wait counts), one writer, readers for searches.

A `kill -9` loses no committed transaction with either `NORMAL` or `FULL`. Only `FULL` keeps every commit through a power cut.

## Data

Main runs take rows from 5,000,000 of the 10M prefix on. Queries 3000 to 3999 are scored (1,000 at each checkpoint) and 500 to 1499 choose the effort; the stream's own searches read the others. The harness reads the scored queries first and the effort queries last in its query file (`--scored`, `--tune-queries`), and the kit writes that file and the write pool with `dbtest slice`. Development runs stay in the first 1,000,000 rows. `gen` writes `key.json` beside the exact answers (sizes, seed, mix, settle, metric, query ranges, a mark of the pool and query files), and `run` refuses answers whose key differs.

## Three ways to connect an engine (`--mode`)

| mode | what it is |
|---|---|
| `common` | The same code for every library. Index in memory. Triggers name each changed row in `ix_log` in the row's transaction. The index is changed after the commit, so a rolled back transaction never reaches it. A save every `--save-every` changed rows (default a tenth of n) and at a clean close: `bk_save` writes it to a temporary directory; a second thread then syncs it, sums it, and renames it to `save-<last log entry>`, beside the writes and searches, and the log is cut at the first write after that. Of a save only `bk_save` itself and that cut of the log keep the writer (`save_writer_max_s` is the longest of either). At most one save is in flight. Open: newest save whose checksums match, loaded from a private copy (a library may write into what it loads; the copy is part of the open time), then replay: deletes and in-place updates one at a time, the rows to add in batches of up to 10,000 (`bk_add_batch`, which may use the build threads; FAISS, Qdrant, our DiskANN3 provider, and the lists have it, tiervec has no batch add). No usable save, or a library without one (DiskANN3): build from the table, and the result says so. A save is never newer than the table: before one is published, the write-ahead log is synced, so every change it holds is durable, and at open a save beyond the log's last entry is not used. Working copies that a killed process left behind are removed at open. A save of a position that has one already is swapped with it in one step (`renameat2`, `RENAME_EXCHANGE`), so `--dir` is on a filesystem that has it (ext4, XFS, Btrfs, tmpfs). The interface allows nothing beside a save, maintenance included, and the writer never waits for maintenance: a save that falls due inside a maintenance step is put off to a later write (`saves_deferred` counts these); a clean close waits. |
| `own` | The engine's native storage in the file. Only tiervec's SQLite adapter (codes and graph in tables, its own triggers, maintenance on a second thread). Another native store is one more module behind the `Engine` trait. |
| `own-diskann3` | DiskANN3 (MIT, the pinned commit of the bake-off) with a native store, written for this test ([`src/dann`](src/dann)): codes and neighbour lists as rows, triggers, maintenance on a second thread, one memory copy per process. See [DiskANN3's own way](#diskann3s-own-way). |
| `vec1` | The reference: what HumemDB ships today, `vec1` with a flat index (exact); its trained index (`{"index":"ivf"}`) can be run by hand. Not a candidate and not tuned. |

## DiskANN3's own way

| part | how |
|---|---|
| Tables | `dann_code(slot, id, code)` (`id` NULL: the row is gone, the node waits for repair), `dann_link(slot, links)`, `dann_new` (rows not yet in the graph), `dann_log`, `dann_meta` (quantizer, start point) |
| A user's write | the row, and in its transaction the triggers' notes: no graph work. Commit, rollback, and `kill -9` need no save |
| Search | the log is read, the new rows are scanned exactly on their 8-bit codes (no float32 in memory), the graph is walked by DiskANN3; a connection with an open transaction sees its own changes |
| Maintenance | takes `batch` (32) deleted or new rows: in-place delete of DiskANN3, or insert on 2 threads, outside the write transaction; then the write lock, a check that the rows are unchanged, and the changed slots. A writer that finds more than `tail_limit` (500) new rows moves a batch itself |
| Open | the two tables are read into memory: no graph search, no rebuild |
| Growth | chunks of 65,536 slots |
| Parameters | the library test's pick for DiskANN3 (`diskann3-own` in [`engines.tsv`](engines.tsv)); the quantizer trains on 25,000 rows spread over the table, as `diskann3-store` does at `9f35d177` |

Filtered searches: `post`, and `tag` (the owners held in memory) and `set` (the ids that SQL allows) inside the walk, by DiskANN3's inline filtered search with its adaptive list size; the new rows are filtered in their scan.

The owners of `tag` are read once and then kept by this handle's writes, as in `own`. A maintenance step that fails ends the run: the memory copy is not loaded again.

Against tiervec's native adapter it still lacks: an exact scan of a small allowed set in place of the walk; another handle that follows a rebuild (reopen it), and a second process that may open the file during one (its open drops the unfinished index, as in `own`); a build that survives a kill (a database whose first build was killed does not open: it is built again from nothing); several processes maintaining one index (a step that finds another's work is thrown away and the memory loaded again, which is not tested); and tiervec's tuning. The build holds the whole graph in memory and writes it at the end, in short transactions.

## What one `run` measures

| step | figures |
|---|---|
| First build of the index while the write mix goes on | time, longest and p99 write wait, memory, changes that wait |
| Build with nothing else going on | time, memory |
| Effort | the library driver's own rule and code (`search_effort`): one list for every library (10 to 2000), up to the first effort with recall 0.97 on tuning queries, then bisected to a step of 2%; when none reaches it, the least within 0.002 of the best. The filtered arms choose theirs by the same rule; the rebuild under load keeps the effort of the stream. `vec1`, whose effort is a number of probes, walks its own list |
| Paced stream (`write` or `aging`) with ten checkpoints, then the work still owed, a save, and a WAL checkpoint | search, add, update, and delete p50, p99, and slowest from the time the operation was due, lowest recall, deleted rows returned, memory, CPU, bytes written |
| At rest after the stream | resident memory after the allocator gives back what it can |
| Filtered search by the database alone (`exact`), beside the engines' own ways | SQL picks the owner's rows through the index on `items(owner)`, their fp32 vectors are compared with the query, all of them: no effort, recall 1, the same code for every engine and `none`. Not measured above 150,000 allowed rows (`skipped`). Outside the timed stream |
| Filtered search at the first and last checkpoint | top 10 among the rows of one owner (about 1%, 10%, and 50% of rows), recall against the exact answer over the allowed live rows, p50 and p99 |
| Size | every file in the database's directory |
| Rebuild while searches and writes go on | time, memory, search p50 and write waits, recall after |
| Rollback, mixed transaction, visibility | a rolled back change leaves no trace; after each commit a new row is found at once and a deleted one is not |
| Open in a new process, after a clean close and after `kill -9` | time to the first correct search, source, memory, committed rows missing, deleted rows returned, recall |

## How things are counted

Light sleep: a timed run holds `/dev/cpu_dma_latency` at 10 us, because a core in deep sleep takes 65 to 130 us to wake and how deep it sleeps follows from the other jobs of the host; a run during which the limit was above 10 is not counted. The summary's `add start delay us` (p50 of an add from the time it was due, less the p50 of its work) shows what of a time is spent before the work: waking up, and any backlog of earlier operations.


The same for every engine, one process per engine in its own control group.

| what | how |
|---|---|
| Three rows of memory | the whole process, SQLite's own part (page cache included), and the engine and the rest (the difference), at rest and at the peak of the writes |
| Memory | resident anonymous + mapped files + shared memory of the whole process. The peak of each phase is the kernel's (`VmHWM`), so a short one is not missed; the three parts and SQLite's own (`sqlite3_memory_used`, page cache included) are sampled every 5 ms. `memory.peak` of the group, which also counts the file cache, is beside it. `held_vector_bytes` is the float vectors the caller must keep for the engine |
| Benchmark's own share | resident memory before the engine opens, taken out in the table; the rest of it (stream maps, answers) shows in the baseline |
| Baseline (`--mode none`) | the same table and vectors with no vector index: the table shows each total and, in brackets, what the index adds |
| CPU | user and system time of the group for the phase, every thread, with the owed work waited for; the checks' own time (main thread) and the memory sampler's are taken out |
| Disk | database, WAL, and every index file after a checkpoint, and the folder's largest size during a phase (sampled every 200 ms), both in allocated blocks; all bytes written in the phase (`/proc/self/io`). The pool is read with `pread`; it is mapped only to ask the kernel what of it is in memory, and that mapping is never touched |
| Reads from the pool | every stream asks the kernel for the rows of its next 60 s and reads a row before the operation's clock and wait; the line counts the reads that came from disk and the operations they made late (`reads`), and a kit does not count a run with any |
| Disk reads in the stream | major faults of the process by operation type (`majflt`) and the bytes it had read from disk (`read_bytes`, the checks and the burst aside; `pool_read_bytes` of it are the benchmark's own rows). Every phase has `read_bytes` too. The summary marks a run that read far more than the other runs of its engine |
| Time | a write until its `COMMIT` has returned and the index has the change; a search until the caller has the ids of live rows |
| Versions | every line carries a hash of the harness's sources and of the adapter; `summary.py` refuses mixed versions or groups |
| Cross-check | `crosscheck.py` reads `/proc` and the group from a separate process and compares peaks, CPU, and bytes with the line |

Two runs side by side (`--pair`, the kits' `PAIR`): the streams start together, and neither rebuilds before both streams have ended, then one at a time. The line says whether the partner ran beside the whole stream (`pair`), and a kit does not count a run without it.

Heat: in a kit, a timed run whose processor package was throttled by heat for more than 1% of its measured time is not counted and runs again, the same for every engine; the summary shows the throttled seconds of every counted run.

Limits as in the clean kit: recall at least 0.95, search p99 at most 100 ms, no operation of 1 s or more. Sizes later: 100K, 1M, 10M, on 2 cores with the library test's memory limit. Memory is that of the whole process, because the other data needs room too.

**With reused vectors** (the 10M size), the stream ends on a harder set of vectors: an index built fresh on the same end rows loses as much recall as the aged one (at 1,000,000 rows, one run each: DiskANN3 aged 0.9494, rebuilt 0.9483; tiervec aged 0.9516, rebuilt 0.9456). The summary therefore gives a second verdict, with one recall limit for all engines:

    data share of an engine = max(0, its load recall - its recall after the rebuild), the median over its runs
    limit = 0.95 - the smallest data share over the compared engines that have one (0.95 if none has)

The smallest share, so that no engine gets a softer limit than another because its own rebuild is weak. The baseline without an index and `vec1`, which compares every vector, are not among the engines compared. An engine without a rebuild in any run (one that stopped early) is judged by the same limit. The lowered limit holds only at the checkpoints after the first reused vector came back (`reused` in the result line); at the load and at every checkpoint before that the limit is 0.95. The latency, slowest-operation, and not-stopped limits do not change. The table shows both verdicts, the load recall, the recall after the rebuild, and aged minus rebuilt, which is the loss that aging itself causes. This rule was added after the 1,000,000-row reuse check and before any 10,000,000-row run.

## Filtered search

| filter | how | engines |
|---|---|---|
| `post` | search wider (twice the rows that hold 10 allowed ones on average), then SQL keeps the allowed ids. Any condition. Filters after the search. | all |
| `tag` | the engine's own filter inside its search, over the owner it was given at write time. Only a condition known when the row is written. | libraries with `bk_search_filtered` (tiervec, FAISS, DiskANN3: inside the graph walk), tiervec's own way (inside the walk), `vec1` (its meta column) |
| `set` | SQL lists the allowed ids, the walk takes that list. Any condition. | tiervec's own way only: the C interface has no call for an id list |
| `exact` | SQL picks the owner's rows through the index on `items(owner)` and compares all their fp32 vectors with the query: no library, no effort, recall 1. | the database, the same for every engine and `none` |

## Where the comparison could be unfair

- The engines are tiervec (both ways, with one graph that grows; a kit can add a second commit with sealed segments, `SEGTWO_SHA`), FAISS, Qdrant's segment, DiskANN3 with no save (built again at every open, and the line says so), our DiskANN3 provider with save and load (redo log off), and `vec1`. `faiss-list` and `diskann3-list` are the FAISS adapter and our DiskANN3 provider behind an exact float32 list of the newest 500 rows ([newest-list](../752-core-bakeoff/adapters/newest-list/README.md)), as tiervec's tail: a write goes to the list and maintenance moves it into the library. RaBitQ-Library and VSAG are not in the kit. Each engine's params and threads are one line of [`engines.tsv`](engines.tsv); the lines there are first choices, not the library test's pick.

- The `own` way exists for tiervec only, and was developed in this repository. It was built for this database, the common way is a small generic layer.
- `engines.tsv` holds the library test's picks, written and checked by `picks.py` from copies of that test's files (`picks/`). tiervec runs with the same params in its own way and in the common way.
- The table's "search beside a writer": the common way shows the library's own claim (`search_beside_write`; without it a search waits for the writer's lock; this harness runs one call at a time); tiervec's own way and `vec1` are tried, with a search on a second connection while a write transaction is open. "update in place" is what the harness does on an update of a vector: the library's own update, or a delete and an add.
- tiervec had more tuning than the libraries (see the clean kit). Each engine runs one setting here.
- Common way: an engine that sets its size in advance is told the rows it is built from plus 40% for the write mix (the table grows while a rebuild goes on) and plus 15% for the aging stream (`--headroom`); the library driver tells it 1.05 times the peak.
- Common way: a save blocks writes and searches (the interface allows nothing beside `bk_save`), so a library with a slow or large save pays in the slowest operation. One save interval for all.
- Common way: a build first writes all vectors from the table to a file and gives them to the library in blocks of 10,000 rows (`bk_build_from`, or `bk_build_tagged_from`), so its bytes written include the file and its peak one block. An adapter without these gets the whole file through a mapping, and the line says which way it was (`build_path`). The own way reads the table in parts.
- `qdrant-own` is Qdrant's own form, compared only with other own forms: the segment's folder stays beside the database, a `bk_flush` every `--save-every` changed rows (beside the writes) and at a clean close makes it durable, the position in `ix_log` is written next to it, and an open loads the folder and replays the log after the position. After a clean close the folder is trusted on any boot; otherwise only on the same boot (with `synchronous=NORMAL` a power cut could leave rows in it that the table lost, with no log entry to repair them), else it is built again; the result says which (`source`). Kill tests cover `kill -9` at random moments, inside `bk_flush`, between it and the position, and inside an optimize, with rolled back transactions among the writes, and compare ids and vectors with the table (`index_check`). Not covered: a real power cut, and the filtered search after an open (the owners are not reloaded). The kit [`qdrant-own-752`](kits/qdrant-own-752/README.txt) measures the writer's stall and the bytes written.
- Our DiskANN3 provider's redo log (off in this test): a log with a different format mark is restarted silently, so it must return `InvalidData` before the store is used outside this test.
- Common way: the index is private to the writer's process, so a second connection sees the rows but cannot search them through it. The own way and `vec1` are checked from a second handle too.
- Common way: the interface does not save owner tags, so after a load only `post` works.
- Common way: a search does not see the changes of the transaction that is still open, and another process cannot see the index at all. The own way has neither limit.
- The own way is run with 8-bit codes only, as in the library test. It could rank candidates again from the table; no library in the common way does that.
- RaBitQ's index keeps pointers to its caller's vectors and does not save them: after a reopen it serves and takes writes, but it cannot clean up deleted rows until it is built again from the table.
- Filtered answers are scored on 100 queries, not 1,000.
- The `post` filter is told the share of allowed rows. A real database would have to estimate it.
- `vec1` keeps its own second copy of every vector, and its build holds the write lock.

## Not measured

Power cuts (only process kills; a save newer than the table is tested by renaming one). A cold page cache (the open times are with the file cache warm). Several writing processes, and searches from several threads at once. The clock of the writes starts before the build is asked for, so what an engine does for that on the serving thread counts as a wait, and the harness asks whether a build is done with a check that reads no rows of the table. The first build and the rebuild use one write mix at the stream's rate (200 operations a second for the write mix, 300 for aging), not the full stream; at most a twentieth of the table (1,000 rows at least) of the rows it adds are live at once: from there on a new add is a delete instead, the same for every engine, and the result line says `added_rows_held`. The filtered test uses one condition (an owner column) and no filtered search after a rebuild. No filtered search in the `aging` stream. Kill moments are random, not placed at each step of a save.

## Run

```
bash run_check.sh                          # adapter, fmt, clippy, tests with kill -9
bash kit.sh build                          # harness and the adapters
POOL=P QUERIES=Q bash kit.sh parity OUT    # recall against the library driver at 20,000 rows, same effort (MIX=aging: the aging stream)
POOL=P QUERIES=Q bash kit.sh run OUT       # baseline and every engine of engines.sh, 100,000 rows; table in OUT/table.md (settings: engines.tsv)
dbtest run --mode vec1 ...                 # the vec1 reference
```

`P` and `Q` are big-ann style files (`u32 n, u32 d`, then `f32`); `Q` holds 5,000 queries. For the aging stream, make its pool first (`dbtest aging-pool --pool P --out A --n N --ops O --seed S`), then give `--pool A --mix aging` to `gen` and `run`. `vendor/` holds `vec1` and `cksumvfs` as HumemDB ships them ([`vendor/PIN`](vendor/PIN)).

The queries must come from the same embedding set as the pool: with a pool of another set every engine falls short of the recall it has in the library test, and nothing else looks wrong.

The kits for a benchmark host are [`kits/db-test-752-100k`](kits/db-test-752-100k) and [`kits/db-test-752-1m`](kits/db-test-752-1m).
