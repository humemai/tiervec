# Agent-memory benchmark

> The Java implementation was removed on 2026-12-17 (last state: branch `java-final`). Paths, class names and commands on this page that name Java refer to that state. The Rust crate in `rust/` is the implementation.

This page defines the benchmark that would show whether tiervec is a good index, or the best one, for the memory of an agent inside a database engine. **Part of it is built.** `AgentMemory` replays the runbook, filtered searches and restarts included, into the exact, tier, live graph, JVector, and Lucene arms, and counts violations, recall at every checkpoint, lost rows, the worst queries, the work (distance computations, rows built per row written), and memory per row. Its [screen](#the-screen) has run untimed. `AgentMemoryTimed` implements the [timed rules](#rules-for-a-timed-run) for one arm, one shape, and one collection, and has not been used for a study. Not built: real embeddings, many collections as their own study, and the other libraries in the timed program, so there are no timed results ([What exists today](#what-exists-today)). The work is tracked in [#159](https://github.com/humemai/tiervec/issues/159) (the programs); the arms of the other libraries were built in [#160](https://github.com/humemai/tiervec/issues/160), closed on 2026-11-30. Why these questions and these baselines: [RELATED-WORK.md](RELATED-WORK.md).

Every size, rate, and bound on this page is a choice made here. A study fixes its own values in its rules before its first run, under the protocol of [ROADMAP.md](ROADMAP.md#how-to-read-measurements).

## The question

On a stream of creates, reads, updates, and deletes, does an index stay correct and keep its recall, how fast are searches while the writes run, what does a write cost, how much memory does a row take, and how soon does it answer after a restart, compared with the other designs a host could embed?

## What exists today

| Program | What it covers | What it lacks |
|---|---|---|
| `Bench` ([BENCHMARKS.md](BENCHMARKS.md)) | Static recall and latency, filtered cells with random filters, checks of writes, a concurrent phase of adds and deletes with recall scored once at its end, a JVector arm | Replacements under load, recall during the stream, real data in the concurrent phase, updates in the JVector arm |
| [`PacedWrites`](BENCHMARKS.md#paced-writes) | Adds at a fixed rate with paced searches, write amplification | Deletes and replacements |
| [`MergeGenerations`](BENCHMARKS.md#successive-merges) | Recall over successive merges with deletes | Writes during searches, other libraries |
| `AgentMemory` ([#159](https://github.com/humemai/tiervec/issues/159)): [the runbook](#the-runbook) replayed into the exact, tier, live graph, JVector, and Lucene arms ([how](#how-the-program-replays-a-runbook)) | Creates, updates, deletes, reuses, batches, searches, checkpoints, [filtered searches and restarts](#filtered-searches-and-restarts) from a seed; violation counts; recall at every checkpoint; [lost rows and the worst queries](#lost-rows-and-the-worst-queries); distance computations; rows built per row written; memory per row; the [screen](#the-screen), started by hand | The skewed many-collection mix and many collections as their own study, real embeddings, every [timing](#rules-for-a-timed-run) (see `AgentMemoryTimed` below) |
| `AgentMemoryTimed` ([#159](https://github.com/humemai/tiervec/issues/159)): the writes and searches of one runbook collection replayed into one arm at offered rates ([how](#the-timed-program)) | Latency from the scheduled start (writes up to the point a search sees them, searches), achieved rate, sustained or not, process CPU time per 1,000 operations, rows built per row written, heap, `VmRSS`, `VmHWM`, `RssFile`, and `bytesHeld` per live row, restart time after a clean stop and after a kill (open, log, first correct answer) | No exact scoring and no violation counts (the untimed replay does them), one collection, no filtered searches, no real embeddings, no timed run yet, a fresh JVM per rung is the study's job |

## The workload

A **runbook** is a file of operations that is generated once from a seed and replayed unchanged by every arm. The [NeurIPS 2023 streaming track](https://arxiv.org/abs/2409.17424) uses the same idea.

| Operation | Meaning |
|---|---|
| `create` | Add a new id |
| `update` | Replace the vector of a live id |
| `delete` | Delete a live id |
| `reuse` | Delete an id and later add it again with another vector |
| `batch` | 1 to 50 creates, updates, and deletes that must become visible together |
| `search` | Top 10, without a filter |
| `filtered` | Top 10 among an allowed set |
| `checkpoint`, `restart` | Persist, then stop the process cleanly or kill it, and open again |

**Data.** Real text embeddings at 768 and 1536 dimensions, and a set at 1024 if one with a usable license is prepared. Generated data is for smoke runs only.

**Change over time.** The rows are clustered. Each round adds rows of one cluster, deletes rows of another, replaces rows, and expires the oldest ones, so the distribution moves. A run lasts until the live set has been replaced at least three times.

**Two mixes.** Read-heavy: four searches for each written row. Write-heavy: inserts, deletes, and searches near 4 : 4 : 1, as in the streaming track.

**Shapes.**

| Shape | Collections | Live rows each | Why |
|---|---|---|---|
| Personal memories | 100, 1,000, and 10,000 | 20, 200, and 2,000, and one skewed mix | One collection per user, agent, or thread |
| Large agent | 1 | 10,000 and 100,000 | A long-lived agent |
| Team memory | 1 | 1,000,000 | The target of [#60](https://github.com/humemai/tiervec/issues/60) |

**Concurrency.** 1 and 8 writer threads with 1 and 8 searcher threads. Writes and searches arrive at fixed offered rates, and a latency is counted from the scheduled start, so a stall is not hidden by the requests it delays.

**Filters.** Allowed shares 0.5, 0.1, 0.01, and 0.001, in three kinds: random, one that matches the cluster of the query, and one that matches a cluster far from the query.

## The runbook

`Runbook`, in `java/src/bench`, generates a runbook from a seed and writes it to one binary file that holds every vector, so that every arm reads the same bytes; the SHA-256 of the file goes into the results. A runbook has one or more collections of the same size, and each collection is replayed into its own index. Today the data is generated: unit vectors around random cluster centres, of two kinds, set by `--latent`.

| `--latent` | A row | A query |
|---|---|---|
| 0 | The centre of its cluster plus noise in all dimensions | Near a live row |
| 1 to the dimension | The centre of its cluster plus noise in the span of that many random directions, so the rows of a cluster use about that many dimensions | Drawn like a new row of the cluster of a random live row, so it is no near copy of a stored row |

- A collection starts with a load of its rows and a checkpoint. Then it runs in rounds. A round retires a tenth of the rows (at least 4): 30 percent expire (the oldest), 30 percent are rows of one cluster that are deleted, 30 percent are updated, and the rest are deleted and added again later under the same id (`reuse`). New rows replace the deleted ones.
- New and replaced vectors come from the cluster that grows in that round, so the distribution moves. The rounds end when as many row versions have been retired as the chosen turnover asks for.
- Part of the writes arrive in batches of 1 to 50, and no id appears twice in one batch. Searches are placed between the writes at a chosen number per written row, with the queries of the table above.
- A checkpoint carries the queries that recall is scored on. It persists nothing: that is the operation `PERSIST`.

`--clusters` sets the clusters of a collection; by default there is one per 20 rows, at least 4 and at most 16. For every shape the program says how hard the queries of the checkpoints are, from the live rows alone and before any arm runs: the local intrinsic dimension (the maximum likelihood estimate from the 100 nearest rows, or all rows but one in a smaller collection) and the relative contrast (the mean distance to the live rows over the distance to the 10th nearest). Both use the Euclidean distance between unit vectors. The line is `DATA` in `result.txt`.

### Filtered searches and restarts

Three options add operations to a runbook. All are 0 by default; the file then has format 2 and is byte for byte what it was before these operations. With any of them it has format 3, whose header holds the three values. None of them draws a random number, so one seed gives the same rows, writes, searches, and queries with or without them.

| Option | Adds |
|---|---|
| `--filtered F` | `F` filtered searches per search. Each reuses the query of the search before it and takes the 12 filter cells (3 kinds times 4 shares) in turn |
| `--filter-queries N` | At every checkpoint, the first `N` queries are also scored under all 12 cells |
| `--restarts N` | `N` restarts, spread over the rounds: a clean restart, then a kill, and so on in turn. At most one per round |

| Operation | In the file | What the replay does |
|---|---|---|
| `FILTERED` | query, kind of rows, share, salt | Searches with a `SizedIdFilter` over the allowed ids |
| `PERSIST` | nothing | An arm that persists writes its state |
| `RESTART` | nothing | Persists, stops, and opens again |
| `KILL` | nothing | Stops without writing, opens what was persisted last, and applies the writes since then again, as a host would from its log. Its `PERSIST` stands one round before it |

**The allowed set** is a function of the filter, the query, and the live rows, so it is the same for every arm. It has `max(1, round(share * live))` rows; the shares are 0.5, 0.1, 0.01, and 0.001, and `meanAllowed` in the results says how many rows that was. `random` takes the rows with the smallest hash of salt and id. `near` takes whole clusters, the one of the query first and then outward by the cosine of the cluster centres, and `far` the other way round; the cluster that the share cuts gives its rows with the smallest hashes. The cluster of a row or a query is the nearest centre of the generated data. The filter says how many ids it allows, so an arm may scan a small set exactly.

**Scoring of filtered searches.** Recall of a filtered query of a checkpoint is measured against the exact top 10 over the allowed live rows, with `min(10, allowed)` places, per cell. Every filtered search, of the runbook or of a checkpoint, is checked: a deleted id and an old score count as in any search; a live id outside the filter (`notAllowed`) fails every arm; fewer than `min(10, allowed)` ids (`filterShortfall`) fails an arm that promises `k` ids under a filter (exact, tier, live graph, and rebuild, because the library scans when a walk ends short) and is counted for the others.

**Scoring of restarts.** The queries of the last checkpoint are scored right before the stop and right after the open (`recallBefore`, `recallAfter`). Then every id that the collection has ever held is probed, 50 at a time: a live one has to be found with its current vector, and a deleted one must not come back. Counted per restart: the writes that the host applied again (`writesReplayed`), the rows it loaded (`rowsReloaded`), the rows put into a graph, and, in a build that counts them, the distance computations from the open until the arm could answer. This work is not part of the rows built or distances per written row.

**What an arm persists.** The exact arm writes `FlatIndex.serialize` and reads it with `load`. The tier writes `checkpoint` into a directory and opens it with `open`. The other arms persist nothing here (`persists=false`): at a restart or a kill they are closed, opened empty, and loaded from the live rows in the order of their ids. A new arm needs no code for either operation; one that can persist overrides `persists`, `persist`, and `reopen` of `MemoryArm`.

**What this does not test.** The replay is one process. A kill closes the index without a checkpoint, which writes nothing; it does not cut a write in the middle and does not lose the page cache. Torn files are the subject of the library's own crash tests.

```text
java -Xmx2g --add-modules jdk.incubator.vector -cp target/bench/classes ai.humem.tiervec.AgentMemory \
  --mix write --filtered 0.25 --filter-queries 5 --restarts 2 --variants 'exact exact; tier tier' --out target/agent-memory/ops
```

The results are `filtered.tsv` (one row per shape, variant, and cell) and `restart.tsv` (one row per shape, variant, and restart), with the same lines in `result.txt` (`FILTERED`, `RESTART`, and `OPERATIONS`).

### Lost rows and the worst queries

A probe of a write has a filter that allows only the written ids, so it takes the exact path of every arm and cannot see a row that no walk of a graph reaches. A mean recall per checkpoint hides a few queries that fail badly. So at every checkpoint, after its other searches, the replay counts two more things for every arm ([#250](https://github.com/humemai/tiervec/issues/250)). Neither touches the runbook: its file, its SHA-256, and the `SHAPE` line stay what they were.

- **Lost rows.** Each live row of a collection is searched for with its own current vector, without a filter, by the search of the checkpoint, with `k` 10. It is lost when the answer does not hold it, unless the answer holds 10 other live rows whose exact score ties its own (a row tied with the tenth score is not missed). This is a self query through the arm's search for every arm, also JVector and Lucene, because it needs nothing but the search. It is not the reachability count of `graph.tsv` ([the shape of the graphs](#the-shape-of-the-graphs)), which walks the layer-0 graph of tiervec from its entry and exists only for tiervec's graphs: a search starts layer 0 where the upper layers lead, so an unreached row can be found, and a reached one can be missed when the beam stops before it. `--self-queries N` (10,000 by default) sets how many rows of a collection a checkpoint searches for; a larger collection gives the `N` rows with the smallest hash of a salt and the id, the same rows for every arm. So every row of every shape is searched for except on `a100k`. The value is on the line `SELF-QUERIES` of `result.txt`.
- **The worst queries.** Over the queries of a checkpoint (the queries that recall is scored on, of all collections): the share with recall@10 below 0.9, the mean recall of the worst 5% and of the worst 1% (the `ceil(share * n)` lowest, at least one query), and the lowest recall of a query.

These searches count no violation and no distance computation, and they come after every other search of the checkpoint, so every other figure of a run is what it was without them; `AgentMemorySelfCheck` checks that on four arms. The exact arm is the control: it loses no row and has no query below 1. A test replays a runbook into an exact arm whose searches without a filter never return one row: no violation counter sees it, the mean recall stays above 0.9, and the row is lost at each checkpoint where it is live.

| File | Columns |
|---|---|
| `curve.tsv`, per checkpoint | `selfQueried` and `lost` (rows), `lostShare`, `shareBelow90`, `recallWorst5pct`, `recallWorst1pct`, `recallMinQuery` |
| `results.tsv`, per variant, after the columns of earlier runs | `lostShareFinal`, `lostShareMax`, `shareBelow90Max`, `recallWorst5pctLowest`, `recallWorst1pctLowest`, `recallMinQuery`, the highest or lowest over the checkpoints |

`result.txt` has the same figures on the lines `FINDABLE` (per checkpoint) and `FINDABILITY` (per variant), and `summary.md` a table of them. No line of earlier runs changes.

## Rules for a timed run

No timed run of this benchmark exists. The program of the [untimed replay](#how-the-program-replays-a-runbook) times nothing, and [`AgentMemoryTimed`](#the-timed-program) implements the rules below. A timed study writes its claim, arms, shapes, rates, number of runs, and bounds on its issue before its first run ([ROADMAP.md](ROADMAP.md#how-to-read-measurements)), and follows these rules.

| Subject | Rule |
|---|---|
| Correctness first | The same runbook (same SHA-256) passes the untimed replay in every arm of the study. A timed run does no exact scoring and no probes on the threads that it measures |
| Process | One arm and one shape per fresh JVM, with the same JDK, heap limit, and cores. The order of the arms changes between repetitions. An A/A pair of one arm is part of the study |
| Host | One timed job at a time on an idle host. The run records CPU, kernel, JDK, frequency settings, and any throttling, and a throttled run is discarded |
| Warm-up | The load and a fixed first part of the rounds, named in the rules, are not measured |
| Offered rate | Writes and searches start on a fixed schedule that does not wait for earlier ones. All arms of a comparison get the same rates and thread counts |
| Latency | From the scheduled start to the return, so waiting counts. For a write, to the point where a search sees it, refreshes included. p50, p99, the maximum, and the number of operations |
| Sustained write rate | The highest offered rate of a fixed ladder at which the backlog does not grow over the measured window and no write is refused. The window and the ladder are in the rules |
| CPU | Process CPU time over the measured window, collector and background threads included, per 1,000 operations |
| Memory | Heap after a full collection, resident bytes (`VmRSS`, and the peak `VmHWM`), and mapped bytes, each over live rows, and each named with its counter |
| Restart | From the start of a new process to the first answer that passes the checks of a restart, with the time to open and the time to apply the log apart. After a clean stop, and after `SIGKILL` with unpersisted writes. The state of the page cache is stated |
| Filtered searches | Latency per cell, next to its recall and its shortfall |
| Comparison | Latencies of two arms are compared only at matched recall. At least five runs for a claim of 1.3x or more, more for a smaller one |

### The timed program

```text
java -Xmx2g --add-modules jdk.incubator.vector -cp target/bench/classes ai.humem.tiervec.AgentMemoryTimed \
  --variant 'tier tier' --rows 3000 --rates 2000,8000 --warmup 0.2 --restarts clean,kill --out target/agent-memory-timed/out
```

It generates the runbook of `AgentMemory` for one collection (`--rows`, `--seed`, `--dim`, `--mix`, `--turnover`, with the checkpoints, queries, and batch size of the shapes of that program, so `--rows 3000` is its `smoke` runbook; `--max-ops` keeps the first operations only), drops its checkpoints, and replays the writes, batches, and searches on one thread. Operation `i` is scheduled at `start + i / rate`. A late operation does not move the schedule, so the wait behind a slow one counts in the latency of the next. A batch is one operation. A write ends after the arm's maintenance and `refresh()`, so it is visible to the next search. The load (the operations before the first checkpoint) and the first `--warmup` share of the operations after it are not measured. A variant with `reopen` or `vectorStorage=MAPPED` is refused, because the plan has no checkpoint to set it up.

One offered rate (`--rates`, increasing, operations per second) is one rung of the ladder and has a fresh arm in the same JVM. The study runs one rung per JVM, as the table above asks. Each rung prints one `RUNG` line:

| Field | Definition |
|---|---|
| `sustained`, `backlogMs` | The lateness of the last measured operation minus that of the first, at most `--backlog-ms` (1000 by default), and no write refused (an exception or a failure of the maintenance) |
| `writeLatencyUs`, `searchLatencyUs` | p50, p99, maximum (nearest rank) and count, from the scheduled start to the return |
| `achievedOps`, `writeRowsPerSecond` | Measured operations, and rows created, updated, or reused, per second of the window |
| `cpuSecondsPer1000Ops` | Process CPU time over the window (all threads, collector and compiler included) per 1,000 measured operations |
| `rowsBuiltPerRowWritten` | `rowsBuilt()` of the arm over the window, over rows written in it |
| `heapBytesPerRow` | Used heap after three collections with the arm, minus the same before it was opened, over the live rows at the end |
| `bytesHeldPerRow`, `vmRssBytes`, `vmHwmBytes`, `rssFileBytes` | `bytesHeld()` per live row, and the resident, peak resident, and file-backed resident bytes of the whole process (they are not per row: they include the runbook that the program holds) |

The line `SUSTAINED` names the highest sustained rate. The `RESTART` lines time an arm that persists: the open (`reopen()`), the log (the writes after the last persist, applied again; a kill leaves the last `--kill-tail` share of the operations unpersisted, a clean stop none), and `firstAnswerMs`, from the start of the open to the first search that returns the row whose vector it was given. About 200 live rows are probed and a miss fails the run. This is the restart of an arm inside the process; the process start of the rule is measured by the study's driver. The page cache is not dropped, and `RUN` says so. `AgentMemoryTimed --self-test true` checks the arithmetic, and CI runs a smoke of a few thousand operations whose numbers are not figures.

## Ground truth

At every checkpoint of the runbook the program computes the exact top 10 over the rows that are live at that point, with their current vectors, using its own scalar distance and none of the arm's kernels. The ground truth has its own test with known answers that include deletes and replacements. A score that differs from the exact one by more than 0.0001 counts as the score of another vector. The streaming track had to correct its published recall after the competition: the declared winner went from 0.985 to 0.0921 in the corrected table.

## How the program replays a runbook

```text
mkdir -p target/bench/classes
javac -d target/bench/classes --add-modules jdk.incubator.vector $(find java/src/main/java java/src/bench/java -name '*.java')
java -Xmx2g --add-modules jdk.incubator.vector -cp target/bench/classes ai.humem.tiervec.AgentMemory \
  --shapes smoke,p20 --variants 'exact exact; tier tier; graph-a12 graph graph.alpha=1.2' --mix read --out target/agent-memory/out
```

The arms `jvector` and `lucene` need the jars of the profile `bench` of the pom. Fetch them, compile `java/src/bench/jvector` and `java/src/bench/lucene` with the rest, and put them on the class path:

```text
mvn -B -ntp -f java/pom.xml -Pbench dependency:copy-dependencies -DoutputDirectory="$PWD/target/bench/lib" -DincludeScope=runtime
javac -d target/bench/classes --add-modules jdk.incubator.vector -cp 'target/bench/lib/*' \
  $(find java/src/main/java java/src/bench/java java/src/bench/jvector java/src/bench/lucene -name '*.java')
java -Xmx2g --add-modules jdk.incubator.vector -Djvector.vectorization_provider=panama -cp 'target/bench/classes:target/bench/lib/*' \
  ai.humem.tiervec.AgentMemory --variants 'exact exact; jvector jvector; lucene lucene' --out target/agent-memory/out
```

The program writes one runbook per shape into `--out`, reads it back, replays it into each variant, and writes there `result.txt` (one line per fact), `results.tsv` (one row per shape and variant), `curve.tsv` (recall at every checkpoint), `graph.tsv` ([the shape of the graphs](#the-shape-of-the-graphs) at every checkpoint), and `summary.md`. A variant is `name arm key=value ...`. The arm `tier` takes every key of `TieredIndex.Config` (see `Config.toMap`) except `buildThreads`, `tailAgeMs`, and `mergeRatePerSec`, and the key `reopen` (`false` by default: with `true` the arm writes the tier with `checkpoint`, closes it, and opens it again before the searches of each checkpoint, which `vectorStorage=MAPPED` needs, because it acts on the segments that `open` reads); the arm `graph` takes `graph.M`, `graph.efConstruction`, `graph.efSearch`, `graph.alpha`, `graph.sq8`, and `consolidateAt` (default 0.2: `consolidate()` runs when the deleted nodes are more than that share of the live ones); the arm `rebuild` takes the `graph.` keys; the arm `exact` takes none; the arm `jvector` takes `degree` (32, on the base layer), `upperDegree` (16, above it), `efConstruction` (200), `efSearch` (100), `alpha` (1.2), `neighborOverflow` (1.2), and `removeAt` (0.2). Its degrees and beam widths are those of the graphs of the tier, and `alpha` and the overflow are those of JVector's tuning page; the arm `lucene` takes `maxConn` (16), `beamWidth` (200), `efSearch` (100), and `quant` (`none`, or `int8`). For an arm that reports them, `result.txt` also has an `ABOUT` line (the library, its SIMD provider, and the settings) and a `COUNTERS` line (counts of the arm's own work, summed over the collections). The shapes are `smoke` (3,000 rows), `p20`, `p200`, and `p2000` (50, 20, and 5 collections of that many rows), and `a10k` and `a100k`. `--turnover` sets how many row versions are retired per live row (3 by default), and `--checkpoints` how many checkpoints follow the load (10 by default).

The arm `rebuild` is the control of a graph that lives through changes ([#161](https://github.com/humemai/tiervec/issues/161)): at every checkpoint it builds a new graph from the live rows, in the order of their last write, and answers the checkpoint from it. Between the checkpoints its searches are exact, so it says nothing about searches under writes, and its distances per written row hold the rebuilds of the checkpoints.

The arm `ivf` is one `IvfIndex` ([#404](https://github.com/humemai/tiervec/issues/404)), with the keys of `IvfIndex.Params` (`nlist`, `nprobe`, `quant` as `NONE` or `SQ8`, `overlap`, `rerankFactor`, `trainAt`, and the others) except `threads`, which the benchmark fixes at 1 so that the k-means runs on the calling thread and its distances count as write work. After every write the arm compacts the lists that need it and trains them again when `needsRetrain()` says so. Its counters are `trainings` (the first training included) and `trainingsAtCheckpoint<n>`, the trainings so far when checkpoint n is searched.

- **Nothing depends on timing.** The tier runs with one build thread, no seal by age, and no merge throttle, and with a host environment that runs each seal and merge inside the write that made it due. So one runbook gives the same segments on every run.
- **A refresh before every search.** On an arm whose searches do not see a write at once (today [the Lucene arm](#the-lucene-arm)), the replay calls `MemoryArm.refresh()` before every search, also on the second thread that watches a batch. What a refresh computes counts as write work.
- **Every search is checked** against the live rows: a deleted or never-added id, a score of another vector, and fewer than `k` ids when `k` rows are live.
- **Writes are probed.** After a write, a search that allows only the written ids must see all of them. A filter of that size takes the exact path of every arm, so a probe does not show whether a walk finds the row; [the self queries](#lost-rows-and-the-worst-queries) of the checkpoints do. The large shapes probe every 10th or 100th single write, and every batch; the other shapes probe every single write.
- **Batches are watched.** On the tier and the Lucene arm a second thread searches while the batch is applied. On the arms without atomic batches the replay applies one write at a time and searches in between, so their `partOfBatch` count is expected and does not fail the run.
- **Rows built per row written** counts the rows put into a graph (for the tier by seals and merges, for the live graph once per added row) over the rows created, updated, or reused; for the JVector arm once per added row, and the repairs of a removal add no row; for the Lucene arm the vectors of every segment that a flush or a merge wrote with a graph, which includes vectors that were already replaced or deleted when a flush wrote them. **Bytes held per row** is what `bytesHeld()` reports, over the live rows at the end; the JVector arm reports JVector's estimate of its graph, the float32 vectors that it still holds, and 12 bytes for each ordinal it has used; the Lucene arm reports the files of its in-memory directory and what the writer buffers. **Heap bytes per row** is what the heap gives back when the arms are closed and dropped, after full collections; for small collections the noise of the runtime is as large as the figure.

### The JVector arm

`JVectorMemoryArm`, in `java/src/bench/jvector`, drives one in-memory graph through JVector's public builder and searcher. The version is the one that the profile `bench` pins, a release candidate ([BENCHMARKS.md](BENCHMARKS.md#the-jvector-arm) says why).

- An update marks the old node with `markNodeDeleted` and then adds a node with the new vector. Two versions of an id are never visible together, and between the two calls the id is not visible. A delete only marks.
- `removeDeletedNodes` runs when the marked nodes are more than `removeAt` times the live ones. JVector says that the call is not thread-safe against other modifications, so writers wait while it runs. The arm counts the writes that waited (`writerWaits`) and the time they waited. The replay writes on one thread, so no write waits there; `JVectorMemoryArmCheck` checks the counted wait, and writers and searchers on several threads beside removals.
- There are no atomic batches.
- **No promise of `k` ids.** In the CI smoke, some searches of collections of 20 rows returned fewer ids than there were live rows (`tooFewHits`), while the 3,000-row shape had none. For the first such search that `JVectorMemoryArmCheck` meets in a churn of 20 rows, it prints what a walk of the base layer finds: in [one run](https://github.com/humemai/tiervec/actions/runs/46125658829), the entry node was live and had no neighbor there, with no node left marked, so the search reached 1 of the 20 live rows. How the graph gets into that state is not established. The arm therefore does not promise `k` ids: those searches are counted and do not fail the run, and they lower the recall. The same holds in the threaded check: in one CI run (issue #433, which links the job), all 200 unfiltered searches after the writers and removals returned 2 hits where 10 were asked, with 602 live rows, and the same check passed on the rerun (the graph after a threaded run depends on how the threads interleave). I could not reproduce it in 87 local runs on 1 to 4 cores. `JVectorMemoryArmCheck` therefore counts short answers there and prints them with a walk of the base layer (`unfiltered searches=200 short=N fewestHits=M ... liveReached=R live=L`); it fails only for a hit that is not live, a wrong score, a repeated id, more than ten hits, or no hit at all. A local run did print `liveReached=599 live=602`, so a graph that does not reach every live row also happens without a short answer.
- **Not the same on every run.** Two runs of one seed gave slightly different recall and distance counts on collections of 20 rows. By JVector's source, `removeDeletedNodes` picks neighbors at random, without a seed, for a node that has no replacement candidate, which is the likely reason.
- A search whose filter allows at most `efSearch` ids scores those ids exactly with JVector's similarity function. JVector has no exact path of its own.
- The arm does not call `cleanup()`, which marks every change as complete.
- The replay says nothing about the recall or the answers of searches that run while a removal runs.

### The Lucene arm

`LuceneMemoryArm`, in `java/src/bench/lucene`, drives an `IndexWriter` and a near-real-time reader of `lucene-core`, at the version that the profile `bench` pins, through its public API. The index lives in memory (`ByteBuffersDirectory`) and is never committed. The writer has Lucene's default settings and merge policy, except for the codec below, `SerialMergeScheduler`, and no commit on close. The arm gives no durability, and none is measured.

- A write is `updateDocument` or `deleteDocuments` by the term of the id. A batch is one `updateDocuments(Query, documents)` call (an experimental API) that deletes the ids of the batch and adds its rows, so batches are atomic.
- A search sees the writes up to the last refresh (`SearcherManager.maybeRefreshBlocking`). A refresh flushes the buffered rows into a new segment and runs the merges that are due, on the thread that asks for it.
- **Refresh work is write cost, and the replay asks for much of it.** `smoke`, `p20`, `p200`, and `p2000` probe every single write, so there the arm refreshes after every write: one flush for each, and the merges that follow. The larger shapes refresh at every probe and every search of the runbook. A host that lets several writes wait for one refresh would pay less per write. The write cost of this arm is the cost of showing each write to the next search.
- **Small segments have no graph.** With the default threshold of 100, a segment gets an HNSW graph only from about 650 vectors (the threshold is compared with the number of nodes that a search expects to visit, not with the rows). A smaller segment is scanned. So on collections of 20 or 200 rows Lucene builds no graph at all: its writes compute no distance, and its searches are scans.
- `quant=none` is the HNSW format on float32 vectors. `quant=int8` is the HNSW format on 8-bit scalar quantized vectors, with the float32 vectors kept beside the codes. The candidates of a search are scored again with float32 (`RescoreTopNQuery`), so a hit carries the exact score. By Lucene's source, the graph of a flushed segment is built with float32 distances and the graph of a merged segment with 8-bit ones.
- The arm guards `RescoreTopNQuery` against an empty match set (a filter that matches no live row): in `lucene-core` 10.6.0 the query throws there, and `LuceneMemoryArmCheck` prints what it throws.
- Lucene's `k` is also the width of its search, so the arm asks for `efSearch` candidates (or `k`, when that is more) and keeps the first `k`.
- Over several segments, Lucene first gives each segment a share of that `k` and then searches some segments again (`AbstractKnnVectorQuery`). So `efSearch` is not the width in each segment, and a search can score a row twice. In the CI smoke, on collections of 20 rows, the arm computed about twice as many distances per search as the exact arm, float32 and 8-bit alike. That this sharing is the reason is my reading of the source, not tested.
- Lucene has no filter by a predicate, so the arm has a query of its own that reads the id of each document and asks the predicate.
- The codec differs from the default one in two points: its scorers count the distance computations, and a vector may have up to 4,096 dimensions, because Lucene's formats stop at 1,024 and the benchmark definition includes 1,536.
- The arm promises `k` ids and atomic batches, so every violation counter fails a run. `LuceneMemoryArmCheck` checks that a write is seen after a refresh and not before, graphs after a load and after deletes and updates, searches on a second thread beside batches, and 1,536 dimensions.

## The screen

The screen is the quick round for one idea: small shapes, many named variants over the same runbooks, and only measures that do not depend on timing. The ideas, with the bar each one has to pass, are in [SCREEN-IDEAS.md](SCREEN-IDEAS.md). Its results pick what is worth a confirmation run at larger sizes; they change no default by themselves.

Start it by hand on any branch that has it. The result files are the artifact `screen-results` of the run, and the summary table is on the run page. GitHub deletes an artifact after 90 days, so the files of every cited run are kept in [results/screen/](../results/screen/README.md).

```text
gh workflow run screen.yml --ref <branch>
gh workflow run screen.yml --ref <branch> -f shapes=p20,a10k -f variants='tier tier; mine tier tailLimit=500' -f seed=2
```

`--preset screen` runs `p20`, `p200`, `p2000`, and `a10k` (add `a100k` with `--shapes`), 768 dimensions with `--latent` 768 and `--clusters` 8 ([how that data was chosen](SCREEN-IDEAS.md#the-data-of-the-screen)), the write-heavy mix, and the variants of `java/src/bench/agent-memory-screen.variants`. It reports violations, recall at every checkpoint and its mean over the checkpoints after the load (`recallChurnMean`), distance computations per search and per written row, rows built per row written, and memory per row.

- **Distance computations** are counted by a copy of the library in which `scripts/instrument_distances.py` adds one line to every distance kernel; the library that ships is unchanged, and the screen refuses a build that does not count. Compile `target/agent-memory/src` (the copy) instead of `java/src/main/java`, with `java/src/bench/jvector`, `java/src/bench/lucene`, and the jars as above, because the variants file has JVector and Lucene variants. The JVector arm counts in the score functions that it gives JVector, one for each score that JVector asks for, in searches, inserts, and removals. The Lucene arm counts in the scorers of its codec, one for each score that Lucene asks for, in searches, rescores, flushes, merges, and the writes that build a graph. A computation on quantized codes counts as one, and `quantizedPerSearch` says how many of them there were. Per search they are counted over the queries of the checkpoints, the same queries that recall is scored on; per written row over the writes, their maintenance, and the refreshes. The searches of probes are in neither.
- **The same numbers again.** On one machine, two runs of one seed on one commit give the same results apart from the heap column, and the CI smoke checks that. The JVector arm is the exception ([why](#the-jvector-arm)), and the check leaves its rows out. Another CPU can have other vector lanes, which can move a float32 score in its last digits.
- **What a screen cannot say.** The data is generated, the sizes are small, and nothing is timed. Recall is usually higher on small sets, and the size at which a graph beats a scan depends on the dimension and the machine.

### The shape of the graphs

For every arm with graphs (`tier`, over its sealed segments, `graph`, and `rebuild`), `graph.tsv` has one row per checkpoint, summed over the collections, about layer 0 only. A node is a live row of a graph: not deleted, and in a tier not hidden. Its degree counts only the entries of its list that lead to live nodes. `shareBelowM` is the share of nodes with a degree below `M`, which is half of the layer-0 limit. `listedByNone` counts the nodes that the list of no live node holds, and `unreached` the nodes that no walk from the entry reaches. `crossClusterShare` is the share of the edges between live nodes that lead to another cluster of the generated data, where the cluster of a row is its nearest cluster center. `listedPerNode` counts all entries, the deleted ones too. The numbers are read through reflection, and no distance of theirs is counted.

The copy of the library that counts distances also counts what the neighbor selection of `GraphIndex` does. For each variant, `result.txt` has a `PRUNE` line per caller (`insert`: the lists of a new node; `reverse`: the list of a neighbor that is full; `repair`: `consolidate()`) with the calls, their candidates, the candidates that the diversity rule examined before the list was full, the ones that it kept, the ones that the fill added, and the calls that stopped with candidates never examined.

When rows are unreached, the program `ConnectivityTrace` says which change cut them off. It replays the long churn into the live graph, compares the layer-0 graph before and after every `consolidate()`, and writes `trace.tsv` and `result.txt`: `gh workflow run screen.yml --ref <branch> -f program=connectivity` runs it for the seeds 1, 2, and 3 ([what it found](SCREEN-IDEAS.md#why-rows-lose-all-ways-in)).

## Metrics

| Metric | Definition | Unit |
|---|---|---|
| Violations | A write not seen by a later search, a deleted id returned, an old vector's score returned, part of a batch seen, or fewer than `k` exact-path hits when `k` live rows qualify | count, must be 0 |
| Filter shortfall | Approximate filtered searches that return fewer than `k` although `k` rows qualify | share of searches |
| Recall under churn | Recall@10 at each checkpoint, as a curve, with its minimum, and its mean over the checkpoints after the load | share |
| Lost rows | Live rows that a search with their own vector does not find, at each checkpoint ([how](#lost-rows-and-the-worst-queries)) | share of live rows |
| Worst queries | At each checkpoint, the share of queries with recall@10 below 0.9, the mean recall of the worst 5% and 1%, and the lowest | share |
| Search latency under writes | p50 and p99, and searches per second, while the writes run, at matched recall of 0.95 and 0.99 | µs, 1/s |
| Write latency | p50 and p99 until the write is visible to a search, refreshes included | µs |
| Write capacity | The highest write rate that is sustained without back pressure or a growing backlog | rows/s |
| Write cost | Process CPU time per 1,000 operations, rows built or rebuilt per row written, and bytes written to disk per row written | s, ratio, bytes |
| Memory per vector | Heap after garbage collection, resident bytes, and mapped bytes, divided by live rows, and the peak during background work | bytes |
| Many collections | Memory and threads per collection, and the first search of a collection that was closed | bytes, µs |
| Filtered search | Recall and latency per share and filter kind, and filter calls per search | share, µs |
| Restart | Time from process start to the first correct answer, after a clean checkpoint and after a kill with unpersisted writes | s |

Latencies of two arms are compared only at matched recall, found as `Bench` does it ([Latency at matched recall](BENCHMARKS.md#latency-at-matched-recall)).

## Arms

| Arm | What it is | Fairness notes |
|---|---|---|
| Exact | `FlatIndex`, a scan of every live row | The truth for small collections, and the arm to beat there |
| tiervec tier | Default settings, then each candidate as its own arm: merge policy, `INSERT` merge, SQ8, mapped vectors | Settings are named in the result file |
| Live graph | One `GraphIndex` with adds, deletes, and scheduled `consolidate()`, at `alpha` 1.0 and 1.2 | In memory and FreshVamana-like. It is not FreshDiskANN |
| JVector | One graph, concurrent adds, `markNodeDeleted`, `removeDeletedNodes` on a schedule | Writers wait during removal, because it is not thread-safe against them, and the wait counts. No atomic batches. Built: [the JVector arm](#the-jvector-arm) |
| Lucene | `IndexWriter` with deletes and updates by id, near-real-time refresh, float32 and quantized HNSW formats | A refresh before a search that must see a write counts in the write latency. Built: [the Lucene arm](#the-lucene-arm) |

All arms run in the same process shape, on the same JDK, cores, heap limit, data, and runbook, one arm per fresh JVM. Each library is run with its documented settings for this use, and the build parameters are matched where they mean the same thing, as in [#121](https://github.com/humemai/tiervec/issues/121). An arm that lacks a guarantee (for example atomic batches) reports its violations, and the table of results says that it does not give that guarantee.

**Not in the same harness.** hnswlib, DiskANN, FreshDiskANN, and SPFresh are C++ or Rust systems, and the last three are built for data larger than memory. A comparison across processes and languages would measure the bindings too. If one is run, it is reported apart and labelled so. This review found no SPFresh-style index that runs on the JVM, and did not search widely for one. `IvfIndex` with its full retrain is not a substitute and is not claimed as one. Database servers and engine indexes are compared in MMDBBench, not here.

## Verdicts

- A run with a violation in an arm that promises the guarantee fails, and its figures are not read.
- Every metric gets its own verdict per shape, against the best other arm, with the bounds written before the run. Latency follows the rule form of [#121](https://github.com/humemai/tiervec/issues/121): paired ratios with an interval, and an A/A control.
- The word "best" is used only for one metric on one shape, when tiervec is ahead of every in-process arm under that rule. It is used without a qualifier only if tiervec is behind no arm on any metric of any shape, which no single study can show.

## What would disprove the design

| If the benchmark shows | Then |
|---|---|
| The live graph, JVector, or Lucene keeps recall and latency at least as well at less write cost on the personal and large shapes | Segments are the wrong default there |
| The exact arm wins at every personal size | No graph is needed for most collections, and the threshold moves up |
| Recall falls over rounds in `INSERT` mode or the live graph | Graph reuse stays off until the repair of [#161](https://github.com/humemai/tiervec/issues/161) holds |
| p99 grows with the batch rate | Versioned reads ([#163](https://github.com/humemai/tiervec/issues/163)) do not keep searches clear of writes, and the cause has to be found |
| Memory per vector is above the other arms | Compressed codes move ahead of new features ([#164](https://github.com/humemai/tiervec/issues/164)) |

## Order of building

1. The runbook, the ground truth, and the violation counters, with the tier, the exact arm, and the live graph, at the smoke size in CI.
2. Restart and filter operations, then the many-collection shapes.
3. The JVector and Lucene arms.
4. The timed program ([`AgentMemoryTimed`](#the-timed-program)), then the rules of the first timed study, written on its issue before any timed run.
