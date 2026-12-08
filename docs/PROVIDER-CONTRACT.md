# Host contract

This page states what a database (the host) must provide to embed tiervec, and what tiervec guarantees in return. It is written for an engine developer who reviews the contract before writing an adapter. The word provider appears in the file name: tiervec is the provider of a vector index, and the host is the database that calls it.

The library is experimental and is not wired into any database yet. Most lines below describe where the library is going, not where it is. Every line carries a mark, so a reader can tell a promise from a plan. Nothing here is a measurement: measurements will be published with the harness.

Two companion pages go deeper where a topic is large: [ID-EPOCH-AND-REPLAY.md](ID-EPOCH-AND-REPLAY.md) for ids, epochs, and recovery after a crash, and [DESIGN.md](DESIGN.md) for what the code does today.

## Purpose and non-goals

A host that embeds an index has to know what is atomic, who sees a write and when, which calls may block, which threads the library creates, and what happens after a crash. This page is the one place where those answers live, so a reviewer does not have to read the code.

The contract is written in host terms and names no particular database. The host-side interfaces use only `long`, `float[]`, `Map<String, String>`, `java.util.concurrent.Executor`, and `java.util.function` types, so the library needs no dependency on any database.

Non-goals:

- Transactions. The library has no rollback and no notion of uncommitted rows. They stay on the host side.
- Record storage. The host's records are the source of truth. Everything the library keeps is derived and can be rebuilt from them.
- A query language, a server, or a network. The host parses its own queries and hands the library vectors and allowed-id sets.
- Ordering across several indexes.

## Reading the marks

- `exists today`: built on the main branch at the time of writing, and checked by a test that the status table at the end names. The class and method are named.
- `partly`: a form of the guarantee exists, or it is built and no dedicated test checks it. The line says what is missing.
- `planned`: not built. The issue number is the tracking issue, and the acceptance test in that issue is the bar.

Names of planned interfaces and methods are descriptive, not final. The Java package is `ai.humem.tiervec`.

## Summary

What the host must provide:

1. Ids: an opaque `long` per vector version, minted by the host, unique inside an epoch, and strictly increasing for adds inside an epoch. The epoch changes whenever the host renumbers.
2. Apply order: one batch per committed transaction per index, applied only when the transaction's changes stand, serialized per index.
3. Records: a way to read every live record, to ask whether an id is live, and to learn the highest id the host itself recovered after a crash.
4. Resources: an executor, a build permit, and a memory budget, so the library creates no thread of its own, and a capacity check before each batch.
5. Transactions: the overlay of uncommitted rows, the mapping from ids to the host's records, and the translation of the host's filters into an allowed-id predicate.

What tiervec guarantees:

6. A batch is visible as a unit. After `apply` returns, a search that starts later sees the adds and not the deletes, and applying the same batch again changes nothing visible.
7. A search answers from the state of the index when it started: it returns at most `k` hits, best first, with no duplicate id, no id deleted before then, and nothing of a write that returned after then. The allowed-id predicate is applied inside the search. The query path takes no lock, creates no thread of its own, and never waits for a write. A search without a context may run the exact scans of its segments as tasks of the host's executor beside the calling thread, with the same answer ([#321](https://github.com/humemai/tiervec/issues/321)).
8. A search stops at a deadline or a cancel flag that the host supplies.
9. After a reopen, the persisted state is either reconciled with the host's records or discarded in favor of a rebuild. It never returns a vector for an id that now means a different vector.
10. Errors are unchecked and classified, and a contract version and a capability set tell the host what exists.

## Roles and host interfaces

The library defines three small interfaces for itself. A separate adapter, outside the library core, implements them on top of the host's own classes. No host class appears in the library's API.

| Interface | What the host supplies | Status |
|---|---|---|
| Environment | An executor for every seal, merge, and build task. A build permit: ask with a kind and an estimate of peak bytes, receive a permit or a refusal. A memory budget in bytes, read at each decision. A metric sink with counters and gauges. | `exists today`: `HostEnv`, taken by the `TieredIndex` constructor and the `open` overloads, tested by `HostEnvTest` |
| Record source | The host's epoch. Every live record. Every live record with an id above a given id. A liveness test for one id. The highest id the host recovered after its own crash. | `exists today`: `RecordSource`, used by `TieredIndex.open`, tested by `EpochReplayTest` with a fake host |
| Search context | One method, `expired()`, that says whether the search has to stop (a deadline, a cancel flag, or both), polled by the library during a search. | `exists today`: `SearchContext`, taken by the `TieredIndex.search` overloads, tested by `SearchContextTest` |

The library has all three. A tier made without an environment runs one worker thread and, during a seal or a merge, a few build threads (`Config.buildThreads`).

## Operations

Each row names who does what. "Host" is the adapter on the host side, "library" is tiervec.

| Operation | Host does | Library guarantees | Status |
|---|---|---|---|
| `add(id, vector)` and `delete(id)`, single calls | Calls them with the rules of the identity section. | Each call is atomic and visible to the next search in any thread. `add` of a held id replaces its vector. `delete` returns `true` when the id existed. | `exists today`: `TieredIndex.add`, `TieredIndex.delete`, `VecIndex` |
| `apply(batch)` | Calls it with an ordered list of adds and deletes, once per committed transaction per index, serialized per index, with add ids strictly increasing inside the epoch. | The whole batch becomes visible together: adds are applied before deletes, under one hold of the write lock, and a search sees all of the batch or none of it. Re-applying a batch changes nothing visible. A search that was running when the batch was applied answers without it, and a batch never delays a search. | `exists today`: `TieredIndex.apply`. Tests: `ApplyBatchTest` (visibility, a search held across a batch, re-apply), `SnapshotSearchTest` (held searches, batches back to back, searches beside a writer), `ApplyStressTest` (slow: updater and searcher threads) |
| `awaitCapacity(deadline)` | Calls it before `apply`, outside any lock of its own. | Waits for room in the tail or returns `false`. `apply` itself never sleeps on the library's maintenance. The behavior at the hard tail limit is defined and tested: `apply` does not look at the limit, and one batch may take the tail above it. | `exists today`: `TieredIndex.awaitCapacity`, with the deadline on the `System.nanoTime()` clock. Test: `ApplyBatchTest.behaviorAtTheHardTailLimit`. The single call `TieredIndex.add` keeps its own wait of up to 10 s at the hard limit |
| `search(query, k, allowed, context)` | Passes the query, `k`, an allowed-id predicate (optionally with a size hint), and a search context. | At most `k` hits, best first, no duplicate id, no deleted id, fewer than `k` only when fewer qualify. A search stops when the context says so. | `exists today`: `TieredIndex.search`, three overloads without a context and three with one (`SearchContextTest`). Size hint: `SizedIdFilter` (`SizedIdFilterTest`) |
| `open(config, fingerprint, environment, record source, directory)` | Passes the index definition (dimension, metric), the configuration, its fingerprint, the interfaces above, and a directory that only this node uses (or none, for memory only). | Returns ready or cold. A mismatch of fingerprint, dimension, metric, or epoch discards persisted state and returns cold, never a wrong answer. | `partly`: `TieredIndex.open(dir, dim, metric, config, RecordSource)` checks the epoch, drops ids above the recovered maximum, hides ids that are not live, and replays the live records above the high-water id (`EpochReplayTest`). An overload takes a `HostEnv` too. It takes no fingerprint: the host compares `Config.fingerprint` with the one it stored before it calls `open`, and `open` itself compares the dimension, the metric, `M`, `efConstruction`, and SQ8. It needs a directory, and a cold index is built on the calling thread ([#13]) |
| `awaitReady(deadline)` | Calls it before the first search of a cold index, and from its own warm-up hook. | Builds from the record source on the host executor under a host permit, never on the caller's query thread unless the caller asks for that. | `planned` ([#290]) |
| `rebuildFrom(records, epoch, snapshot position)` | Calls it for a first build, a rebuild, the fallback after corruption, and after a renumbering. | Replaces all derived state without blocking `apply` or `search`. Adds and deletes that arrive during the build are kept and applied after the swap. Streams the records instead of copying them first. | `exists today` for the epoch, the snapshot position, and the catch-up: `TieredIndex.rebuildFrom(Supplier<Snapshot>, long)` and `rebuildFrom(records, epoch, snapshotPosition)`, tested by `EpochReplayTest.writesThatArriveDuringTheBuildAreKeptAndAppliedAfterTheSwap` and `EpochReplayStressTest.aRebuildNeverLosesAWriteThatArrivesDuringIt`. `partly` for the rest: the build copies all records into a map first instead of streaming them and runs on the calling thread ([#13]), and the swap holds the write lock while the recorded writes are applied. The form `rebuildFrom(Iterable)` still holds the write lock for the whole build |
| `flush()` | Calls it where the host flushes its own indexes. | Writes the manifest and any dirty state, returns when durable, idempotent. | `planned` ([#290]) |
| `close()` | Calls it when the host closes the index. | Stops accepting work, waits for or cancels the tasks it submitted, releases files, idempotent, never creates a thread. | `exists today`: `TieredIndex.close()` stops the worker thread, or with a `HostEnv` waits (up to 30 s) for a build that runs while a task that has not started does nothing, and a second call is harmless. Later calls that read or change vectors or files throw `ClosedException`, and a search that was running finishes or throws it (`HostContractTest`, `HostEnvTest`) |
| `drop()` and `clear()` | Calls `drop` when the index is deleted and `clear` when its data is truncated. | Removes every file it wrote and all in-memory state, idempotent. | `planned` ([#290]) |
| `verify()` | Calls it from the host's own integrity check. | Returns a list of problems and never throws for a damaged file. | `planned` ([#290]) |
| `onRenumber(newEpoch)` | Calls it at the point where it reissues ids. | Drops derived state and rebuilds in the new id space. | `partly`: `rebuildFrom(source, newEpoch)` does it. `onRenumber` as a named call is not built, and the host stops applying writes of the old numbering when it renumbers |
| `metrics` | Reads it into its own statistics. | A map of counters and gauges, plus an optional push sink. | `exists today`: `TieredIndex.metrics` and `TieredIndex.bindMetrics`, and `TieredIndex.stats()` as a record (`HostContractTest`) |
| `contractVersion()`, `capabilities()`, `health()` | Checks them at creation and when index metadata changes. | A major and a minor number, a capability set, and a health state. | `exists today`: `TieredIndex.contractVersion`, `capabilities`, `health` (`HostContractTest`) |
| Suspend and resume of background maintenance | Calls it around a bulk load. | No seal or merge starts while suspended. `apply` still works. | `planned`, no issue filed yet |

## Identity and the epoch

The library keys every vector by an opaque `long` id that the host supplies. The id is not a record id of the host: a record id can be reused after a delete, can be wider than 64 bits, and can change when the host moves a record. An id inside an epoch cannot be reused.

- The host mints ids. They are unique inside an epoch, and the ids of adds strictly increase inside an epoch. Gaps are allowed. `exists today`: ids are plain `long` values in `VecIndex.add`, `Hit`, and `TieredIndex.IdVector`. A check of the ordering rule is `planned` ([#7]): the library relies on it for the high-water id and does not verify it.
- An update is a new id plus a delete of the old id, sent in one batch. The library needs nothing special for it: two ids, and the delete hides the old copy. `exists today` as one batch (`TieredIndex.apply`) and as two calls.
- The epoch names one numbering of ids. The host passes it to `open` and `rebuildFrom`. The manifest stores it. A different epoch means persisted state is discarded and the index starts cold. `exists today`: `EpochReplayTest.anEpochMismatchGivesAColdIndex` and `EpochReplayTest.theManifestStoresTheEpochAndTheHighWaterId`.
- A host that reuses ids anyway (a record id used directly as the key) is served in memory: an id added after a delete is visible, and the old copies stay hidden. `partly`: `TieredIndex.add`, `TieredIndex.delete`, and the marks on hidden rows described in [DESIGN.md](DESIGN.md#tombstones-a-mark-on-each-hidden-row) are built, and the tests cover delete followed by add of the same id across seal and merge (`RidReuseTest` and the longer `RidReuse*` tests, [#5], [STATUS.md](STATUS.md#record-id-reuse-and-tombstones)). Persisting such a tier is not covered by this contract.

The id models, their consequences, and the open questions are in [ID-EPOCH-AND-REPLAY.md](ID-EPOCH-AND-REPLAY.md).

## Mutation, replay, and ordering

- Idempotence. `add` of a held id replaces it with the same vector, and `delete` of an absent id returns `false` and changes nothing. A host may therefore replay a batch after a crash, and replaying one that was already applied changes nothing visible. `exists today` for single calls: `TieredIndex.add`, `TieredIndex.delete`. `exists today` for whole batches: `TieredIndex.apply`, tested by `ApplyBatchTest.applyingTheSameBatchAgainChangesNothingVisible`.
- Order. Inside a batch, adds are applied before deletes. Across batches, the host serializes calls per index. The library needs no remove-before-add rule, because ids are unique. `exists today`: `TieredIndex.apply`, tested by `ApplyBatchTest.theWholeBatchIsVisibleAfterApplyReturns` (an id that one batch adds and deletes ends deleted).
- Apply at commit, or apply after validation. The recommended host behavior is to stage a transaction's changes and call `apply` only when the changes stand. The library then never sees an id of a rolled-back transaction and needs no retract operation. The reason is that a sealed segment is immutable and can be made durable on its own schedule: a row applied too early and then rolled back can be sealed before the rollback runs. The delete hides it from results, but the segment still holds a row for an id the host has forgotten, and the host may hand that id to another record after a restart. The library has no transaction notion, so nothing in it contradicts deferred apply. `exists today` on the library side, as a property of the code with nothing to test. Staging is the adapter's job.
- A host that cannot defer can undo an add with `delete` and undo a delete by adding the vector again. The marks on hidden rows make that correct in memory. The library has no retract operation. The capability set says which style a library version supports: `Capability.DEFERRED_APPLY`, and there is no capability for a retract. `exists today`: `TieredIndex.capabilities`.
- Replay after a reopen: the host replays every live record above the manifest's high-water id, and the library checks liveness of every id it holds. Specified in [ID-EPOCH-AND-REPLAY.md](ID-EPOCH-AND-REPLAY.md). `exists today`: `TieredIndex.open(dir, dim, metric, config, RecordSource)`, tested by `EpochReplayTest.theHostReplaysEverythingAboveTheHighWaterId` and `EpochReplayTest.theLivenessCheckHidesIdsTheHostDeleted`.

## Search

- Arguments: a query vector, `k`, an allowed-id predicate (or none), and a context. An optional effort knob sets the beam width of the segment search. A non-positive `k` returns an empty result. `exists today`: `TieredIndex.search(float[], int, LongPredicate)`, `search(..., Freshness)`, `search(..., int ef)`, each also with a `SearchContext` as the last argument.
- Result: at most `k` hits, best first, each `Hit(id, score)`, no duplicate ids. Fewer than `k` only when fewer live vectors qualify. `exists today`: `VecIndex.search`, `Hit`.
- Score: higher is better for every metric. Cosine and dot are returned as they are, L2 as the negative squared distance. A host whose engine uses a distance where lower is better converts, and checks the conversion with a parity test on the same data. `exists today`: `Hit`. A public scorer for a single pair of vectors, which a host needs to score its own uncommitted rows with the same arithmetic, is `planned`, no issue filed yet.
- Exactness flag: `SearchResult.exact` tells the host that no segment was searched and the tail scan was exact. `exists today`: `TieredIndex.search(..., Freshness)`.
- Allowed-id predicate. The host supplies a `LongPredicate`. It must be cheap, side-effect free, safe to call more than once for the same id and from several threads at the same time (the exact scans of the segments of one search run together on the host's executor, see `HostEnv`), and it must not call back into the index. The library applies it inside the segment search and the tail scan, so the top `k` of the qualifying set is correct, and a graph walk that passes its visit budget is replaced by an exact scan, whatever it has collected, so a filtered search can cost one predicate call per live id on top of those of the walk. `exists today`: the predicate parameter of `TieredIndex.search`. Correctness of filtered search is checked by unit tests. How it behaves across the range of selectivities is measured on single graphs of up to 100,000 vectors ([S19](SCREEN-IDEAS.md#s19-results)). A predicate that implements `SizedIdFilter` also says how many ids it allows: when that count is at most `ef`, the tier scans the allowed ids exactly and does not walk, and `TieredIndex.liveCount` is the number to compare the count with. A wrong count never lets a rejected id through. `exists today`: `SizedIdFilterTest`. The threshold is not set from a study ([#12]).
- Context. The library calls `expired()` on the searching thread: when the search starts, before each tail and each segment, and at least once every 1024 candidates inside a tail scan or a segment search (a candidate is a vector that the scan or the graph walk looks at, whether or not the predicate accepts it). When the answer is true the search throws `SearchCancelledException` and returns nothing. A context that returns true from `partialWanted()` gets a partial result on that exception (`partialHits()`): at most `k` hits, best first, with exact scores, of the tails and segments that were read to the end, so the source in progress is left out. Like a complete result it answers from the state at the start of the search. The time to stop is therefore up to one interval of candidates with their predicate calls, and a call of the predicate or of `expired()` is never interrupted. The method must be cheap, must not block, and must not call into the index. The standalone indexes take no context. `exists today`: `SearchContext`, `TieredIndex.search`. Tests: `SearchContextTest` (the bound in the tail scan, the graph walk and the exact scan of a segment, the poll before each part, equal answers while the context never expires, a flag set by another thread) and `PartialResultTest`.
- One version. A search reads one version of the index when it starts and answers from it, however long it runs. The version holds every write, and every batch as a whole, that had returned by then, and none that returned later. So a hit can name an id whose delete returned while the search ran, and the host has to treat it as it treats any row that was deleted after it was found. A host cannot choose an older version: a transaction that started earlier masks what it must not see through the allowed-id predicate, as before. `exists today`: `TieredIndex.search`. Tests: `SnapshotSearchTest` and `ApplyBatchTest`.
- Threads and locks. A search runs on the calling thread, takes no lock, and never waits: not for a batch, not for a seal, a merge, or a rebuild, and no stream of writes can starve it. It keeps in memory what its version needs, such as segments that a merge has replaced meanwhile, until it returns. `exists today`: `SnapshotSearchTest.batchesBackToBackCannotStarveASearch` for batches; that no lock is taken has no dedicated test.
- Freshness. By default a search sees the tails, so a write is visible at once. `Freshness.SEALED_ONLY` skips the tails and may lag. It never returns an id deleted before it started, a vector replaced before then, or an id that was never added. `exists today`: `TieredIndex.Freshness`.

## Visibility and publish

- The writing transaction sees its own uncommitted rows through the host's overlay. Any other session sees nothing before commit. After commit, the batch is visible from the moment `apply` returns. A host that calls `apply` before it tells its client the commit is done gives that client read-your-writes. The overlay is the adapter's job, see the last section.
- The segment list, the active tail, the frozen tail, and the version live in one immutable view. Every write, batch, seal, merge, and rebuild publishes a new view with one volatile write, and a search reads the view once. `exists today`: the view inside `TieredIndex`.
- An in-flight search finishes on the view it read, and retired segments stay valid until the last reader leaves. In memory, garbage collection does that. It does the same for a segment with mapped vectors (`Config.vectorStorage`): the library never unmaps, and the JVM unmaps after the last reference is gone ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#mapped-vectors)). `exists today` for the heap: `SnapshotSearchTest.aSearchHeldInAnySourceAnswersFromItsStart`. `partly` for mapped vectors: no test holds a search across a swap of mapped segments.
- Seal and merge never block a search, and block `add`, `delete`, and `apply` only for a short critical section. `exists today` for seal, merge, and `rebuildFrom(Supplier<Snapshot>, long)`, whose swap holds the write lock for the catch-up (`EpochReplayTest.writesThatArriveDuringTheBuildAreKeptAndAppliedAfterTheSwap` lets a write from another thread through during the build). `partly` for the one-argument `rebuildFrom(Iterable)`, which holds the write lock for the whole build.
- Close with searches in flight: later calls throw `ClosedException`, and an in-flight search finishes or throws it, never returning a wrong id. `exists today`: `TieredIndex.close`, tested by `HostContractTest.callsAfterCloseThrowClosedException` and `HostContractTest.aSearchThatRunsWhileTheIndexClosesFinishesWithACorrectAnswer`.

## Lifecycle

- Open: the host opens after its own recovery has finished, so the records and ids it exposes are final. The result is ready or cold.
- Readiness: a cold index is built from the record source, on the host executor, under a host permit.
- Rebuild from records: always available, and always correct, because the vectors in the host's records are the truth. It is the answer to every integrity failure.
- Flush, close, drop, clear, and verify: as in the operations table.
- Files: a host may keep the library's files outside its own storage. The library never registers a file with the host's storage manager, writes only inside the directory it is given, and treats a restored or replicated copy that has no files as a cold index. `planned` ([#9]).
- Persistence: the format, as the first cut writes it, is in [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md). A tier is written by `TieredIndex.checkpoint` and read by `TieredIndex.open`, with the rows that deletes and replaces have hidden and the rows of its tail (`Capability.PERSISTED_TAIL`, `TierTailTest`). The tests for damaged files and crashes at scale are [#17].

## Recovery

- After a restart the host replays what the persisted state lacks, and the library reconciles what the host deleted or never made durable. The steps, the high-water id, the liveness check, and the durable-prefix rule are in [ID-EPOCH-AND-REPLAY.md](ID-EPOCH-AND-REPLAY.md). `exists today` for a process kill: `EpochReplayTest.aCrashAtEveryStepOfAPublishLeavesAnIndexThatMatchesTheHost` and `EpochReplayStressTest.crashAndReopenLoop`.
- Requirement on the host, write-ahead: the index is never ahead of the host's durable log. A `checkpoint` may cover only transactions that the host has already made durable. If the library persisted a delete (a compacted segment) that the host then forgot in a crash, the record is live again in the host with an id at or below the recovered maximum and no segment holds it, and no rule of the library repairs that. The library cannot check the requirement, so a host that calls `checkpoint` before its own flush has a host error; the host that flushes first never sees the case. A library-side refusal to persist an unconfirmed delete is not built. `exists today` as a requirement; the test host of `EpochReplayStressTest` follows it.
- Any integrity failure at open throws, and the host calls `rebuildFrom`. A second failure is a host error. `exists today`: `TieredIndex.open(dir, config)` throws the unchecked `CorruptStateException` for damage, with the `SegmentFormat.CorruptException` as its cause (a newer format, another index definition, and a missing manifest stay checked: `UnsupportedException`, `MismatchException`, `NoSuchFileException`), and the overloads with a rebuild source do the fallback (`TierCorruptionTest`).
- The claim: a process kill leaves the last published generation or the one before it. No claim is made about power loss until a test says otherwise. `exists today` for a process kill: `ManifestCrashTest`, `TierReopenTest`, and `TierHaltTest`, which halts a child JVM at each step of a publish ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#what-a-crash-leaves-behind)). Crashes at scale: [#17].

## Resources

- No thread of the library's own. Every seal, merge, and build task, including the parallel part of a build, goes to the host executor. `exists today` with a `HostEnv`: `HostEnvTest.aHostedTierCreatesNoThreadAndAsksForAPermitBeforeEveryBuild` compares the live threads before and after a workload that seals and merges. A tier without one starts its own threads. A rebuild still runs on the calling thread.
- Build permit. Before each seal, merge, and rebuild the library asks for a permit with an estimate of peak bytes, computed from the sizes involved. A seal that runs beside a long merge asks for its own while the merge holds one. On refusal it defers and retries with back-off, and never builds without a permit; a call that builds on its own thread throws `BuildRefusedException`. The retry needs the timer of the host (`HostEnv.schedule`) or its call of `maintain()` when no write comes. `exists today`: `HostEnvTest`. The estimate is arithmetic: the graph being built and its sealed copy, one block of 1,024 graph slots, and for a rebuild the vectors that it reads. `exists today` for the estimate: `BuildEstimateTest` checks it for known inputs and holds every live peak measured in `results/13` at or below it (the highest is 0.97 of it). The collector needs free heap above the live bytes: under G1 a host leaves about 1.75 times the estimate free ([#13]).
- Memory budget. The library defers merges and shrinks its tail limit to stay below the budget. `partly`: `HostEnvTest.aSmallMemoryBudgetShrinksTheTailDefersMergesAndKeepsTheBytesBelowIt` holds the resident bytes below the budget for data that fits in it. The budget cannot shrink what the vectors need, and it does not hold writes back.
- Throttle. The insert rate of a merge build is capped (`Config.mergeRatePerSec`). It is a politeness limit for the threads that serve queries, not a substitute for a permit. `partly`: built, and no dedicated test checks the cap.
- Back pressure is a pre-check (`awaitCapacity`), and the tail is bounded. `partly`: `TieredIndex.awaitCapacity` is built and tested. The bound is soft: `apply` does not look at it, so one batch can take the tail above the hard limit, and `TieredIndex.add` adds after its own wait of up to 10 s.
- No search-time thread creation, and no allocation proportional to the collection size on the query path. `partly`: built in `TieredIndex.search`, and no dedicated test checks it.
- The graph kernels need the `jdk.incubator.vector` module at run time. The graph kernels have a scalar twin that is used when the module is absent, `exists today`: `KernDiffTest` compares the vector and the scalar kernel, and `NoIncubatorTest` builds and searches a tier in a JVM without the module. A native-image build of the library and a smoke program is checked by the workflow `native-image.yml` (the job `native image smoke`, and the vector variant `native image smoke (vector, ...)` on x86-64 and arm64 Linux), `exists today`, not a required check. In a native image the graph kernels (dot, squared L2, and the SQ8 dot) use the Vector API through `NKernels` with a build-time species, and a score can differ from the JVM by rounding.

## Configuration

- The library reads its configuration from a `Map<String, String>` and gives a fingerprint. The fingerprint is a canonical string and a hash over the data-affecting settings only: dimension, metric, id width, graph parameters (`M`, `efConstruction`, `alpha`), segment quantization, and layer layout. Search-time knobs (the beam width, the split-beam switch), the settings of the tail (a persisted tail holds the vectors as the host passed them), the maintenance policy, and the random seed are not part of it. `exists today`: `Config.toMap`, `Config.fromMap`, `Config.fingerprint` (`HostContractTest`).
- The host stores the fingerprint in its index metadata and compares it before it opens the persisted state. On a mismatch it builds from its records. `open` itself discards state of another dimension or metric, and of another `M` or `efConstruction` when the configuration holds a value of its own and not the library's default. It opens state with or without SQ8 codes, which each segment file records. The files do not record `alpha`. `exists today` on the library side.
- Unknown keys are rejected at creation with the key named, and ignored with a warning at load, so a downgrade still opens. `exists today`: `Config.fromMap`, `Config.fromStoredMap` (`HostContractTest`).
- Search-time knobs may change at run time. Data-affecting keys may not. `exists today`: `TieredIndex.reconfigure` (`HostContractTest.onlyTheSearchTimeKnobsChangeInAnOpenIndex`).
- The keys are listed in [DESIGN.md](DESIGN.md#configuration-as-a-map).

## Metrics

- A pull form: a `Map<String, Long>` of counters and gauges. A push form: a sink with `counter(name)` and `gauge(name, supplier)`. Names are prefixed `tiervec.`. No metrics library is a dependency. `exists today`: `TieredIndex.metrics`, `TieredIndex.bindMetrics`, `MetricSink` (`HostContractTest`).
- The quantities are the ones `TieredIndex.Stats` holds: seals, merges, failures, back-pressure waits, tail size, segment count, bytes held, hidden rows (`floorEntries`), and write amplification (a gauge in thousandths). The names are in [DESIGN.md](DESIGN.md#statistics).

## Errors

- Errors for the state of an index are unchecked. The base is `TiervecException`. Classes: `CorruptStateException` (the host falls back to `rebuildFrom`), `SearchCancelledException`, `ClosedException`, and `BuildRefusedException`. Programming errors stay `IllegalArgumentException` and `IllegalStateException`, and a failure of the file system stays an `IOException`. `exists today`; `BuildRefusedException` comes from a tier with a `HostEnv` only.
- A background failure never throws into `apply` or `search`. It is counted, kept as the last error, and retried. A health state reports ok, degraded (a seal or a merge that failed three times in a row), or failed (the worker is dead). `exists today`: `TieredIndex.health`, `TieredIndex.lastError`, `Stats.failures` (`HostContractTest`).

## Versioning and capabilities

- The contract has a major and a minor number, 1.0 today. The host refuses a library with a larger major. A larger minor is accepted, and capabilities it does not know are ignored. New operations are added as default methods. `exists today`: `TieredIndex.contractVersion`, `ContractVersion.accepts` (`HostContractTest`).
- The segment file and the manifest have their own version numbers, under the same rule. `planned` ([#6], [#9]).
- Capabilities are a set (`EnumSet`, a bit set): atomic batch, deferred apply, search context, persistence, snapshot rebuild, host environment, selective filter plan, and mapped vectors, with more as they appear. The host checks them at creation. `exists today`: `TieredIndex.capabilities`, `Capability`.
- What the tier does not offer, so a host can refuse such an index definition at creation and not at query time: grouped (per-group top `k`) search, approximate scores from compressed codes without an exact rescoring pass (returned scores are exact fp32 scores), a retract of an applied write other than the opposite write, transactions or uncommitted rows, and more than one process on one index directory. `exists today` as a fact about the code.

## What a host adapter typically does

The adapter is the host's code. It sits between the host's classes and the library, and it is where the host's own concepts end.

- Key mapping. The adapter keeps a table from library id to the host's record handle, and mints a new id for every new vector version. A hit costs one lookup in that table. An update sends an add of the new id and a delete of the old id in one batch.
- Overlay of uncommitted rows. The library has no transaction notion. For a search inside an open transaction, the adapter scores that transaction's pending rows exactly, with the same metric, merges them with the library's hits by score, and masks the ids the transaction has superseded by excluding them in the allowed-id predicate.
- Allowed-id bridging. The host's filter produces a set of record handles. The adapter wraps it as a `LongPredicate` over library ids: map the id to its record handle, then test membership. It passes a size hint when it knows one.
- Staging. The adapter holds a transaction's adds and deletes until the changes stand, then calls `apply` once.
- Recovery glue. The adapter implements the record source on top of the host's own record scan and id table, and persists the epoch beside its own data.
- Conversion. If the host reports distances where lower is better, the adapter converts scores, and a parity test on the same data checks the conversion.

## Status of every guarantee

Rows marked `exists today` or `partly` name the class and method, and the test that checks them where one exists. Tests are in `src/test/java/ai/humem/tiervec`. `TierTests` is the tier program, run one test at a time by `TierSuiteTest` in the fast job, and `TierConcurrentLongTest` runs the long threaded test in the slow job.

| Guarantee | Status | Class and method | Checked by | Issue |
|---|---|---|---|---|
| Opaque `long` ids, replace by adding a held id | `exists today` | `VecIndex.add`, `TieredIndex.add`, `Hit` | `TierTests.testTailOnly`, `TierTests.testDeleteReplace` (a replaced id is found by its new vector) | |
| `delete` returns `true` when the id existed and `false` otherwise, and a deleted id is never returned | `exists today` | `TieredIndex.delete` | `TierTests.testTailOnly`, `TierTests.testDeleteReplace`, `TierConcurrentLongTest` | |
| Read-your-writes for single calls | `exists today` | `TieredIndex.add`, `TieredIndex.search` | `TierTests.testSealStress` (the writer and another thread find a vector right after `add` returned), `TierConcurrentLongTest` | |
| Reused id visible, old copies hidden, in memory | `partly` | the marks on hidden rows in `TieredIndex` | `TierTests.testDeleteReplace` covers replace; `RidReuseTest` and the longer `RidReuse*` tests cover delete followed by add of the same id across seal and merge | Persisting such a tier is not covered by this contract |
| Search arguments, result order | `exists today` | `TieredIndex.search`, `VecIndex.search` | `TierTests.testTailOnly` (equals brute force), `TierTests.testDeleteReplace` (sorted, no deleted id) | |
| Score convention | `exists today` | `Hit` | `TierTests.testMetrics` (returned scores equal the exact score for each metric) | |
| Allowed-id predicate inside the search | `exists today` | `TieredIndex.search` | `TierTests.testTailOnly` (equals brute force), `TierTests.testSegmentsRecall` (filtered recall bound) | Selectivity study: [#12] |
| Atomic publish of the segment list | `exists today` | the view inside `TieredIndex` | `TierTests.testSwapInstantHooks` (no vector missing just before or just after a swap) | |
| No lock and no thread on the query path | `partly` | `TieredIndex.search` | no dedicated test: the code takes no lock, and `TierConcurrentLongTest` runs searches during seals and merges | |
| Rebuild from records | `partly` | `TieredIndex.rebuildFrom(Iterable)` | `TierTests.testRebuild` | Holds the write lock for the whole build |
| Rebuild with an epoch and a snapshot position, writes kept during the build | `exists today` | `TieredIndex.rebuildFrom(Supplier<Snapshot>, long)` | `EpochReplayTest.writesThatArriveDuringTheBuildAreKeptAndAppliedAfterTheSwap`, `EpochReplayTest.anAbortedRebuildChangesNothing`, `EpochReplayStressTest.aRebuildNeverLosesAWriteThatArrivesDuringIt`, `EpochReplayLongTest` (slow) | Streaming instead of a map, host executor: [#13] |
| Close stops the worker or waits for its tasks, second call harmless, `ClosedException` afterwards | `exists today` | `TieredIndex.close` | `TierTests.testClose`, `HostContractTest`, `HostEnvTest` | |
| Statistics as a record, a map, and a push sink | `exists today` | `TieredIndex.stats`, `metrics`, `bindMetrics`, `MetricSink` | `HostContractTest`, `TierTests.testMerge`, `TierTests.testSealStress` | |
| Background failure kept and counted, health state | `exists today` | `TieredIndex.lastError`, `Stats.failures`, `TieredIndex.health` | `HostContractTest` | |
| Merge throttle | `partly` | `Config.mergeRatePerSec` | no dedicated test | |
| Atomic batch, `awaitCapacity`, re-apply | `exists today` | `TieredIndex.apply`, `TieredIndex.awaitCapacity` | `ApplyBatchTest` (visibility, a search held across a batch, re-apply, the hard tail limit), `SnapshotSearchTest`, `ApplyStressTest` (slow) | A search reads the version at its start; the host cannot choose an older one |
| Search context, deadline, cancellation | `exists today` | `SearchContext`, `SearchCancelledException`, `TieredIndex.search` | `SearchContextTest`, `PartialResultTest` | A partial result only on request, from the sources read to the end. The standalone indexes take no context |
| Size hint and live count for the allowed-id predicate | `exists today` | `SizedIdFilter`, `TieredIndex.liveCount`, `Capability.SELECTIVE_PLAN` | `SizedIdFilterTest` | The scan starts at a count of at most `ef`, a threshold that no study has set: [#12] |
| Host executor, build permit, memory budget, no own threads | `partly` | `HostEnv`, `TieredIndex.maintain` | `HostEnvTest`, `BuildEstimateTest` | The memory budget picks the layout and the segment size; it cannot shrink what the rows need in the smallest layout and does not hold writes back (under `vectorStorage` `AUTO` a rebuild or merge that cannot fit is refused). Under G1 a host leaves about 1.75 times the build estimate free: [#13] |
| Epoch, high-water id, replay, liveness check, durable prefix | `exists today` | `TieredIndex.open(dir, dim, metric, config, RecordSource)`, `TieredIndex.checkpoint`, `RecordSource` | `EpochReplayTest`, `EpochReplayStressTest`, `EpochReplayLongTest` (slow) | A check of the id order: [#7]. A delete that the host forgot after a checkpoint: the host flushes its deletes first |
| Segment file and manifest specification | `partly` | [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md) (the format as the first cut writes it) | `SegmentFormatTest.sectionBytesMatchTheInMemoryCounter` (size formulas against the in-memory counter) | Review of the format: [#6] |
| Persistence, open, flush, drop, clear, verify | `partly` | `TieredIndex.checkpoint`, `TieredIndex.open`, `SealedGraph.serialize`, `SealedGraph.load` | `TierReopenTest`, `TierTombstoneTest`, `ManifestCrashTest`, `SegmentFormatTest`, `MappedVectorsTest` | Writes between two checkpoints are not logged (the host replays them through `RecordSource`). Only the vector section can be memory-mapped, off by default (`Config.vectorStorage`). `flush`, `drop`, `clear`, `verify`: [#9] follow-ups |
| Corruption and crash tests | `partly` | `TieredIndex.checkpoint`, `TieredIndex.open` | `SegmentCorruptionTest`, `TierCorruptionTest`, `SegmentForgedFileTest`, `ManifestCrashTest`, `TierHaltTest`, `TierPowerCutTest`, `SimulatedFsCrashTest`, `TierStressKillTest`, `TierHaltLongTest`, `TierKillLongTest` and `TierStressKillLongTest` (slow) | Crashes and corruption at scale are not tested. Power loss is not claimed |
| Configuration map, fingerprint, run-time changes of search knobs | `exists today` | `Config.toMap`, `Config.fromMap`, `Config.fromStoredMap`, `Config.fingerprint`, `TieredIndex.reconfigure` | `HostContractTest` | |
| Contract version and capabilities | `exists today` | `TieredIndex.contractVersion`, `ContractVersion`, `TieredIndex.capabilities`, `Capability` | `HostContractTest` | |
| Unchecked errors for the state of an index | `exists today` | `TiervecException`, `CorruptStateException`, `ClosedException`, `SearchCancelledException`, `BuildRefusedException` | `HostContractTest`, `HostEnvTest`, `SearchContextTest`, `TierCorruptionTest` | |
| Scalar twin of the graph kernel | `exists today` | `Kern`, `VKern` | `KernDiffTest`, `NoIncubatorTest` | |
| Native-image build and smoke test | `exists today` | `src/smoke` (`NativeSmoke`) | the workflow `native-image.yml`, jobs `native image smoke` and `native image smoke (vector, ...)` | Segment files and concurrent writers are not in it; not a required check |
| Public scorer for one pair of vectors | `planned` | | | no issue filed yet |
| Suspend and resume of background maintenance | `planned` | | | no issue filed yet |

[#5]: https://github.com/humemai/tiervec/issues/5
[#6]: https://github.com/humemai/tiervec/issues/6
[#7]: https://github.com/humemai/tiervec/issues/7
[#9]: https://github.com/humemai/tiervec/issues/9
[#10]: https://github.com/humemai/tiervec/issues/10
[#11]: https://github.com/humemai/tiervec/issues/11
[#12]: https://github.com/humemai/tiervec/issues/12
[#13]: https://github.com/humemai/tiervec/issues/13
[#14]: https://github.com/humemai/tiervec/issues/14
[#15]: https://github.com/humemai/tiervec/issues/15
[#17]: https://github.com/humemai/tiervec/issues/17
[#290]: https://github.com/humemai/tiervec/issues/290
