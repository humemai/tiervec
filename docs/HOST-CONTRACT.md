# Host contract

This page states what a database (the host) must provide to embed tiervec, and what tiervec guarantees in return. It is written for an engine developer who reviews the contract before writing an adapter. The code is the Rust crate in `rust/`. The Java implementation that first defined this contract was removed on 2026-12-17 (its last state is the branch `java-final`).

Terms used here and in the rest of the docs:

| Term | Meaning |
|---|---|
| core | the tiervec library itself (the Rust crate in `rust/`): index logic and kernels |
| host | the database tiervec runs inside, such as SQLite, HumemDB or ArcadeDB |
| host contract | this page: what the host provides and what the core guarantees |
| adapter | the code, one per host, that implements this contract; it ships in the host's own form (a SQLite extension, a PostgreSQL index access method, a DuckDB extension, an ArcadeDB index type) |
| binding | a language wrapper of the core for direct use without a database (Python, Node, the C interface) |

The library is experimental. It is wired into SQLite through the adapter in `rust/src/sqlite.rs` ([#576](https://github.com/humemai/tiervec/issues/576)), and not yet into HumemDB or ArcadeDB. Most lines below describe where the library is going, not where it is. Every line carries a mark, so a reader can tell a promise from a plan. Nothing here is a measurement.

Two companion pages go deeper where a topic is large: [ID-EPOCH-AND-REPLAY.md](ID-EPOCH-AND-REPLAY.md) for ids, epochs, and recovery after a crash, and [DESIGN.md](DESIGN.md) for what the code does today.

## Purpose and non-goals

A host that embeds an index has to know what is atomic, who sees a write and when, which calls may block, which threads the library creates, and what happens after a crash. This page is the one place where those answers live, so a reviewer does not have to read the code.

The contract is written in host terms and names no particular database. The host-side interfaces use only `i64`, `&[f32]`, string pairs, boxed tasks, and plain closures, so the library needs no dependency on any database. The same core is reached from other languages through the C interface in `rust/c` ([#649](https://github.com/humemai/tiervec/issues/649)).

Non-goals:

- Transactions. The library has no rollback and no notion of uncommitted rows. They stay on the host side. The SQLite adapter puts segments and the manifest in the host's transaction ([#576](https://github.com/humemai/tiervec/issues/576)).
- Record storage. The host's records are the source of truth. Everything the library keeps is derived and can be rebuilt from them.
- A query language, a server, or a network. The host parses its own queries and hands the library vectors and allowed-id sets.
- Ordering across several indexes.

## Reading the marks

- `exists today`: built on the main branch at the time of writing, and checked by a test that the status table at the end names. The item is named.
- `partly`: a form of the guarantee exists, or it is built and no dedicated test checks it. The line says what is missing.
- `missing`: the Java implementation had it and the Rust crate does not yet ([RUST-PARITY.md](RUST-PARITY.md) is the record of the parity work).
- `planned`: not built. The issue number is the tracking issue, and the acceptance test in that issue is the bar.

Names of planned interfaces and methods are descriptive, not final.

## Summary

What the host must provide:

1. Ids: an opaque `i64` per vector version, minted by the host, unique inside an epoch, and strictly increasing for adds inside an epoch. The epoch changes whenever the host renumbers.
2. Apply order: one batch per committed transaction per index, applied only when the transaction's changes stand, serialized per index.
3. Records: a way to read every live record, to ask whether an id is live, and to learn the highest id the host itself recovered after a crash.
4. Resources: an executor, a build permit, and a memory budget, so the library creates no thread of its own, and a capacity check before each batch.
5. Transactions: the overlay of uncommitted rows, the mapping from ids to the host's records, and the translation of the host's filters into an allowed-id predicate.

What tiervec guarantees:

6. A batch is visible as a unit. After `apply` returns, a search that starts later sees the adds and not the deletes, and applying the same batch again changes nothing visible.
7. A search answers from the state of the index when it started: it returns at most `k` hits, best first, with no duplicate id, no id deleted before then, and nothing of a write that returned after then. The allowed-id predicate is applied inside the search. The query path takes no lock and never waits for a write.
8. A search stops at a deadline or a cancel flag that the host supplies.
9. After a reopen, the persisted state is either reconciled with the host's records or discarded in favor of a rebuild. It never returns a vector for an id that now means a different vector.
10. Errors are values of one enum, and a contract version and a capability set tell the host what exists.

## Roles and host interfaces

The library defines three small interfaces for itself. A separate adapter, outside the library core, implements them on top of the host's own types. No host type appears in the library's API.

| Interface | What the host supplies | Status |
|---|---|---|
| Environment | `HostEnv` (`rust/src/host.rs`): a task runner for every seal, merge, and build task (`spawn`, `try_spawn`). A build permit: `acquire_build` with a `BuildKind` and an estimate of peak bytes, receives a `Permit` or a refusal. A memory budget in bytes, read at each decision (`memory_budget_bytes`). A timer (`schedule`). A metric sink with counters and gauges (`MetricSink`). | `exists today`: `HostEnv`, taken by `TieredIndex::create_in` and the `open_in` functions, tested by `tests/host.rs` |
| Record source | `RecordSource`: the host's epoch, every live record (`all_live`), every live record with an id above a given id (`live_above`), a liveness test for one id (`is_live`), and the highest id the host recovered after its own crash (`recovered_max`). | `exists today`: `RecordSource`, used by `TieredIndex::open_records`, tested by `tests/record_source.rs` with a fake host |
| Search context | `SearchContext`: one method, `expired()`, that says whether the search has to stop (a deadline, a cancel flag, or both), polled by the library during a search. `partial_wanted()` asks for a partial result. | `exists today`: `SearchContext`, taken by `TieredIndex::search_result`, tested by `tests/search_context.rs` |

The library has all three. A tier made without an environment (`TieredIndex::create`) uses `host::standalone()`: it starts its own threads for seals and merges, and it never refuses a permit.

## Operations

Each row names who does what. "Host" is the adapter on the host side, "library" is tiervec.

| Operation | Host does | Library guarantees | Status |
|---|---|---|---|
| `add(id, vector)` and `delete(id)`, single calls | Calls them with the rules of the identity section. | Each call is atomic and visible to the next search in any thread. `add` of a held id replaces its vector. `delete` returns `true` when the id existed. | `exists today`: `TieredIndex::add`, `TieredIndex::delete` |
| `apply(batch)` | Calls it with a `Batch` (an ordered list of adds and deletes), once per committed transaction per index, serialized per index, with add ids strictly increasing inside the epoch. | The whole batch becomes visible together: adds are applied before deletes, under one hold of the write lock, and a search sees all of the batch or none of it. Re-applying a batch changes nothing visible. A search that was running when the batch was applied answers without it, and a batch never delays a search. | `exists today`: `TieredIndex::apply`, with `tests/model.rs` (random operations against a model) and `tests/loom.rs` and `tests/shuttle.rs` (interleavings of writers and readers) |
| `await_capacity(timeout)` | Calls it before `apply`, outside any lock of its own. | Waits for room in the tail or returns `false`. `apply` itself never sleeps on the library's maintenance. The bound is soft: `apply` does not look at it, and one batch can take the tail above the hard limit. | `exists today`: `TieredIndex::await_capacity`, with the timeout as a `Duration` |
| `search(query, params, scratch)` | Passes the query, `SearchParams` (`k`, `ef`, an allowed-id filter, optionally a context), and a `Scratch` that the thread reuses. | At most `k` hits, best first, no duplicate id, no deleted id, fewer than `k` only when fewer qualify. A search stops when the context says so. | `exists today`: `TieredIndex::search` and `search_result`, which also tells whether the answer was exact. Size hint: `IdFilter::allowed_count` |
| `open_records(dir, dim, metric, config, record source)` | Passes the index definition (dimension, metric), the configuration, the interfaces above, and a directory that only this node uses. | Returns a tier that is ready. A mismatch of dimension, metric, or epoch discards persisted state and builds from the records, never a wrong answer. | `partly`: it checks the epoch, drops ids above the recovered maximum, hides ids that are not live, and replays the live records above the high-water id (`tests/record_source.rs`). It takes no fingerprint: the host compares `Config::fingerprint` with the one it stored before it calls it, and `open` itself compares the dimension, the metric, `M` and `efConstruction` when the configuration holds a value of its own and not the default, and `graph.sq8Only`. It needs a directory. It builds on the calling thread |
| `open_async` and `await_ready(deadline)` | Calls it before the first search of a cold index. | Builds from the record source on the host executor under a host permit, never on the caller's query thread unless the caller asks for that. | `missing`: the Java implementation had `openAsync`. In Rust the host runs `open_records` on a thread of its own |
| `rebuild_from(records)`, `rebuild_from_snapshot`, `rebuild_from_at` | Calls it for a first build, a rebuild, the fallback after corruption, and after a renumbering, with an epoch and a snapshot position. | Replaces all derived state without blocking `apply` or `search`. Adds and deletes that arrive during the build are kept and applied after the swap. | `exists today`: `TieredIndex::rebuild_from_snapshot` and `rebuild_from_at`, tested by `tests/record_source.rs` (writes that arrive during the build are kept and applied after the swap). The swap holds the write lock for the catch-up |
| `checkpoint(dir)` | Calls it where the host flushes its own indexes. | Writes the manifest and any dirty state, returns when durable, writes a generation only when something changed. | `exists today`: `TieredIndex::checkpoint`, tested by `tests/crash.rs`. A separate `flush` that reuses the last directory is `missing` |
| `close()` | Calls it when the host closes the index. | Stops accepting work, waits for or cancels the tasks it submitted, releases files and the directory lock, idempotent. | `exists today`: `TieredIndex::close`. Later calls return `Error::Closed`, and a search that was running finishes or returns it |
| `drop()` and `clear()` | Calls `drop` when the index is deleted and `clear` when its data is truncated. | Removes every file it wrote and all in-memory state, idempotent. | `missing` for a directory tier. The SQLite adapter has `drop_index` for its tables |
| `verify()` | Calls it from the host's own integrity check. | Returns a list of problems and never fails for a damaged file. | `partly`: `TieredIndex::verify()` returns one line for each damaged mapped vector section (the check that `open` no longer makes, [#716](https://github.com/humemai/tiervec/issues/716)) and never fails; `Segment::load` and `TieredIndex::open` check every other section CRC and return `Error::Corrupt`. A directory-wide check of every generation (the Java `verify(Path)`) is `missing` |
| `on_renumber(new_epoch)` | Calls it at the point where it reissues ids. | Drops derived state and rebuilds in the new id space. | `partly`: `rebuild_from_at` with the new epoch does it. A named call is not built, and the host stops applying writes of the old numbering when it renumbers |
| `metrics` | Reads it into its own statistics. | A list of counters and gauges, plus an optional push sink. | `exists today`: `TieredIndex::metrics`, `bind_metrics`, and `stats()` (`tests/metrics.rs`) |
| `contract_version()`, `capabilities()`, `health()` | Checks them at creation and when index metadata changes. | A major and a minor number, a capability set, and a health state. | `exists today`: `host::CONTRACT_VERSION`, `host::capabilities()`, `TieredIndex::health` |
| Suspend and resume of background maintenance | Calls it around a bulk load. | No seal or merge starts while suspended. `apply` still works. | `planned`, no issue filed yet |

## Identity and the epoch

The library keys every vector by an opaque `i64` id that the host supplies. The id is not a record id of the host: a record id can be reused after a delete, can be wider than 64 bits, and can change when the host moves a record. An id inside an epoch cannot be reused.

- The host mints ids. They are unique inside an epoch, and the ids of adds strictly increase inside an epoch. Gaps are allowed. `exists today`: ids are plain `i64` values in `TieredIndex::add`, `Hit`, and `IdVector`. A check of the ordering rule is `planned`, with no open issue: the library relies on it for the high-water id and does not verify it.
- An update is a new id plus a delete of the old id, sent in one batch. The library needs nothing special for it: two ids, and the delete hides the old copy. `exists today` as one batch (`TieredIndex::apply`) and as two calls.
- The epoch names one numbering of ids. The host passes it to `open_records` and `rebuild_from_at`. The manifest stores it. A different epoch means persisted state is discarded and the index starts cold. `exists today`: `tests/record_source.rs`.
- A host that reuses ids anyway (a record id used directly as the key) is served in memory: an id added after a delete is visible, and the old copies stay hidden. `partly`: `TieredIndex::add`, `TieredIndex::delete`, and the marks on hidden rows described in [DESIGN.md](DESIGN.md#tombstones-a-mark-on-each-hidden-row) are built, and the model test (`tests/model.rs`) runs random adds and deletes against a model ([#5](https://github.com/humemai/tiervec/issues/5), [STATUS.md](STATUS.md#record-id-reuse-and-tombstones)). Persisting such a tier is not covered by this contract.

The id models, their consequences, and the open questions are in [ID-EPOCH-AND-REPLAY.md](ID-EPOCH-AND-REPLAY.md).

## Mutation, replay, and ordering

- Idempotence. `add` of a held id replaces it with the same vector, and `delete` of an absent id returns `false` and changes nothing. A host may therefore replay a batch after a crash, and replaying one that was already applied changes nothing visible. `exists today`: `TieredIndex::add`, `delete`, `apply`.
- Order. Inside a batch, adds are applied before deletes. Across batches, the host serializes calls per index. The library needs no remove-before-add rule, because ids are unique. `exists today`: `TieredIndex::apply` (an id that one batch adds and deletes ends deleted).
- Apply at commit, or apply after validation. The recommended host behavior is to stage a transaction's changes and call `apply` only when the changes stand. The library then never sees an id of a rolled-back transaction and needs no retract operation. The reason is that a sealed segment is immutable and can be made durable on its own schedule: a row applied too early and then rolled back can be sealed before the rollback runs. The delete hides it from results, but the segment still holds a row for an id the host has forgotten, and the host may hand that id to another record after a restart. The library has no transaction notion, so nothing in it contradicts deferred apply. `exists today` on the library side, as a property of the code with nothing to test. Staging is the adapter's job.
- A host that cannot defer can undo an add with `delete` and undo a delete by adding the vector again. The marks on hidden rows make that correct in memory. The library has no retract operation. The capability set says which style a library version supports: `Capability::DeferredApply`, and there is no capability for a retract. `exists today`: `host::capabilities()`.
- Replay after a reopen: the host replays every live record above the manifest's high-water id, and the library checks liveness of every id it holds. Specified in [ID-EPOCH-AND-REPLAY.md](ID-EPOCH-AND-REPLAY.md). `exists today`: `TieredIndex::open_records`, tested by `tests/record_source.rs`.

## Search

- Arguments: a query vector, `SearchParams` with `k`, the beam width `ef`, an allowed-id filter (or none), and optionally a context. A non-positive `k` returns an empty result. `exists today`: `TieredIndex::search`, `search_result`, and `default_params`.
- Result: at most `k` hits, best first, each `Hit { id, score }`, no duplicate ids. Fewer than `k` only when fewer live vectors qualify. `exists today`: `Hit`.
- Score: higher is better for every metric. Cosine and dot are returned as they are, L2 as the negative squared distance. A host whose engine uses a distance where lower is better converts, and checks the conversion with a parity test on the same data. `exists today`: `Hit`. A public scorer for a single pair of vectors, which a host needs to score its own uncommitted rows with the same arithmetic, is `planned`, no issue filed yet.
- Exactness flag: `SearchResult::exact` tells the host that the answer equals brute force: no segment was searched, or every segment was scanned because of the count of a sized filter, and no scan ran on codes. `exists today`: `TieredIndex::search_result`.
- Allowed-id filter. The host supplies an `IdFilter` (`allows(id)`). It must be cheap, side-effect free, safe to call more than once for the same id and from several threads at the same time (the exact scans of the segments of one search can run together on the host's executor), and it must not call back into the index. The library applies it inside the segment search and the tail scan, so the top `k` of the qualifying set is correct, and a graph walk that passes its visit budget is replaced by an exact scan, whatever it has collected, so a filtered search can cost one filter call per live id on top of those of the walk. `exists today`: the filter of `SearchParams`. How it behaves across the range of selectivities is measured on single graphs of up to 100,000 vectors ([S19](SCREEN-IDEAS.md#s19-results)). A filter that implements `allowed_count` also says how many ids it allows: when that count is at most `ef`, the tier scans the allowed ids exactly and does not walk. A wrong count never lets a rejected id through. The threshold is not set from a study ([#12](https://github.com/humemai/tiervec/issues/12)).
- Context. The library calls `expired()` on the searching thread: when the search starts, before each tail and each segment, and at least once every `POLL_INTERVAL` (1,024, `rust/src/context.rs`) candidates inside a tail scan or a segment search (a candidate is a vector that the scan or the graph walk looks at, whether or not the filter accepts it). When the answer is true the search returns `Error::SearchCancelled` and no hits. A context that returns true from `partial_wanted()` gets a partial result in the error (`partial`): at most `k` hits, best first, with exact scores, of the tails and segments that were read to the end, so the source in progress is left out. Like a complete result it answers from the state at the start of the search. The time to stop is therefore up to one interval of candidates with their filter calls, and a call of the filter or of `expired()` is never interrupted. The method must be cheap, must not block, and must not call into the index. `exists today`: `SearchContext`, `TieredIndex::search_result`, tested by `tests/search_context.rs`.
- One version. A search reads one version of the index when it starts and answers from it, however long it runs. The version holds every write, and every batch as a whole, that had returned by then, and none that returned later. So a hit can name an id whose delete returned while the search ran, and the host has to treat it as it treats any row that was deleted after it was found. A host cannot choose an older version: a transaction that started earlier masks what it must not see through the allowed-id filter, as before. `exists today`: `TieredIndex::view` returns the version, and `search` reads one.
- Threads and locks. A search runs on the calling thread, takes no lock, and never waits: not for a batch, not for a seal, a merge, or a rebuild, and no stream of writes can starve it. It keeps in memory what its version needs, such as segments that a merge has replaced meanwhile, until it returns. `exists today` as a property of the code (the version is read with `arc-swap`), checked by the interleaving tests `tests/loom.rs` and `tests/shuttle.rs`.
- Freshness. By default a search sees the tails, so a write is visible at once (`Freshness::Fresh`). `Freshness::SealedOnly` skips the tails and may lag. It never returns an id deleted before it started, a vector replaced before then, or an id that was never added. `exists today`: `Freshness`.

## Visibility and publish

- The writing transaction sees its own uncommitted rows through the host's overlay. Any other session sees nothing before commit. After commit, the batch is visible from the moment `apply` returns. A host that calls `apply` before it tells its client the commit is done gives that client read-your-writes. The overlay is the adapter's job, see the last section.
- The segment list, the active tail, the frozen tail, and the version live in one immutable view. Every write, batch, seal, merge, and rebuild publishes a new view with one atomic swap, and a search reads the view once. `exists today`: `View` in `rust/src/view.rs`.
- An in-flight search finishes on the view it read, and retired segments stay valid until the last reader leaves. In memory, the reference count of the view does that. It does the same for a segment with mapped vectors (`Config::vector_storage`): the file is removed only after the last view that reads the segment is gone ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#mapped-vectors)). `exists today` for memory. `partly` for mapped vectors: `tests/mapped.rs` runs searches and writes while a mapped tier seals and merges.
- Seal and merge never block a search, and block `add`, `delete`, and `apply` only for a short critical section. `exists today` for seal, merge, and `rebuild_from_snapshot`, whose swap holds the write lock for the catch-up (`tests/record_source.rs` lets a write through during the build).
- Close with searches in flight: later calls return `Error::Closed`, and an in-flight search finishes or returns it, never returning a wrong id. `exists today`: `TieredIndex::close`.

## Lifecycle

- Open: the host opens after its own recovery has finished, so the records and ids it exposes are final. The result is a tier that is ready.
- Readiness: a cold index is built from the record source by `open_records`, on the calling thread. A build on the host executor under a host permit is `missing` (see the operations table).
- Rebuild from records: always available, and always correct, because the vectors in the host's records are the truth. It is the answer to every integrity failure.
- Checkpoint and close: as in the operations table. Drop and clear are `missing` for a directory tier; verify is `partly` (mapped vectors only).
- Files: a host may keep the library's files outside its own storage. The library never registers a file with the host's storage manager, writes only inside the directory it is given, and treats a restored or replicated copy that has no files as a cold index. `planned`, with no open issue.
- Persistence: the format is in [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md). A tier is written by `TieredIndex::checkpoint` and read by `TieredIndex::open`, with the rows that deletes and replaces have hidden and the rows of its tail (`Capability::PersistedTail`).

## Recovery

- After a restart the host replays what the persisted state lacks, and the library reconciles what the host deleted or never made durable. The steps, the high-water id, the liveness check, and the durable-prefix rule are in [ID-EPOCH-AND-REPLAY.md](ID-EPOCH-AND-REPLAY.md). `exists today` for a process kill: `tests/crash.rs` and `tests/record_source.rs`.
- Requirement on the host, write-ahead: the index is never ahead of the host's durable log. A `checkpoint` may cover only transactions that the host has already made durable. If the library persisted a delete (a compacted segment) that the host then forgot in a crash, the record is live again in the host with an id at or below the recovered maximum and no segment holds it, and no rule of the library repairs that. The library cannot check the requirement, so a host that calls `checkpoint` before its own flush has a host error; the host that flushes first never sees the case. A library-side refusal to persist an unconfirmed delete is not built. `exists today` as a requirement.
- Any integrity failure at open returns an error, and the host calls `rebuild_from`. A second failure is a host error. `exists today`: `TieredIndex::open(dir, config)` returns `Error::Corrupt` for damage, `Error::Unsupported` for a newer format, `Error::Mismatch` for another index definition, and `Error::NoManifest` for a missing manifest. `open_records` does the fallback itself and reports the cause through `open_fallback_cause`.
- The claim: a process kill leaves the last published generation or the one before it. No claim is made about power loss until a test says otherwise. `exists today` for a process kill: `tests/crash.rs` cuts the publish after each step ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#what-a-crash-leaves-behind)). Crashes at scale: [#17](https://github.com/humemai/tiervec/issues/17).

## Resources

- No thread of the library's own. Every seal, merge, and build task, including the parallel part of a build, goes to the host's `HostEnv::spawn`. `exists today` with a `HostEnv` (`tests/host.rs`). A tier on `standalone()` starts its own threads, and the optional `spawn_merge_worker` runs a merge thread of its own.
- Build permit. Before each seal, merge, and rebuild the library asks for a permit with an estimate of peak bytes, computed from the sizes involved. A seal that runs beside a long merge asks for its own while the merge holds one. On refusal it defers and retries, and never builds without a permit; a call that builds on its own thread (`seal_now`, `merge_now`) returns `Error::BuildRefused`. The permit call is made while the tier holds its write lock, so the host must answer at once and refuse instead of waiting (`HostEnv::acquire_build`). The retry needs the timer of the host (`HostEnv::schedule`) or its call of `maintain()` when no write comes. `exists today`: `tests/host.rs`. The estimate is arithmetic over the number of rows, the dimension and the graph parameters (`estimate_build_bytes`).
- Memory budget. The library defers merges and shrinks its tail limit to stay below the budget. `partly`: `tests/host.rs` and `tests/budget.rs` check the tail limit and the segment limit against a budget. The budget cannot shrink what the vectors need, and it does not hold writes back.
- Throttle. The insert rate of a merge build is capped (`merge_rate_per_sec`). It is a politeness limit for the threads that serve queries, not a substitute for a permit. `partly`: built, and no dedicated test checks the cap.
- Back pressure is a pre-check (`await_capacity`), and the tail is bounded. `partly`: built. The bound is soft: `apply` does not look at it, so one batch can take the tail above the hard limit, and `add` waits for room before it adds.
- No search-time thread creation, and no allocation proportional to the collection size on the query path. `partly`: built in `TieredIndex::search`, and no dedicated test checks it.
- CPU features. The kernels are chosen at run time from the features of the CPU, and a scalar kernel exists for every one of them, so one build runs on old and new CPUs ([rust/README.md](../rust/README.md)). The order of summation is a `SumOrder` ([CONFORMANCE.md](CONFORMANCE.md#the-order-of-summation)). `exists today`: `rust/src/kernel.rs`.

## Configuration

- The library reads its configuration from a list of string pairs (`Config::from_map`) and gives a fingerprint (`Config::fingerprint`). The fingerprint is a canonical string and a hash over the data-affecting settings only: dimension, metric, id width, graph parameters (`M`, `efConstruction`, `alpha`, `outsideDraws` only when it is not 0, `fp16` only when it is true, and `sq8Only` only when it is true), segment quantization, and layer layout. Search-time knobs (the beam width, the split-beam switch), the settings of the tail (a persisted tail holds the vectors as the host passed them), the maintenance policy, and the random seed are not part of it. `exists today`: `Config::to_map`, `Config::from_map`, `Config::fingerprint` (`tests/config_probe.rs`).
- The host stores the fingerprint in its index metadata and compares it before it opens the persisted state. It takes both fingerprints from the configuration that it passes, not from the configuration of the open index, where the library has replaced `AUTO` (`graph.sq8Centered`) with the value it chose. On a mismatch it builds from its records. `open` takes the dimension and the metric from the manifest, so a host that uses it compares them itself; `open_records` checks them. Both refuse state of another `graph.sq8Only`, and of another `M` or `efConstruction` when the configuration holds a value of its own and not the library's default; where `open` returns an error, `open_records` builds from the records instead. It opens state with or without SQ8 codes, which each segment file records. The files do not record `alpha`. `exists today` on the library side.
- Unknown keys are rejected at creation with the key named, and ignored with a warning at load, so a downgrade still opens. `exists today`: `Config::from_map`, `Config::from_stored_map` (`tests/config_probe.rs`).
- Search-time knobs may change at run time. Data-affecting keys may not. `exists today`: `TieredIndex::reconfigure`.
- The keys are listed in [DESIGN.md](DESIGN.md#configuration-as-a-map).

## Metrics

- A pull form: a list of counters and gauges (`TieredIndex::metrics`). A push form: a sink with `counter(name)` and `gauge(name, value)` (`MetricSink`, `bind_metrics`). Names are prefixed `tiervec.`. No metrics library is a dependency. `exists today` (`tests/metrics.rs`).
- The quantities are the ones `Stats` holds: seals, merges, failures, back-pressure waits, tail size, segment count, bytes held, hidden rows (`floor_entries`), and write amplification. The names are in [DESIGN.md](DESIGN.md#statistics).

## Errors

- Errors for the state of an index are values of one enum, `Error` (`rust/src/error.rs`): `Io`, `Corrupt` (the host falls back to `rebuild_from`), `Unsupported`, `NoManifest`, `Argument`, `Locked`, `Closed`, `Mismatch`, `BuildRefused`, and `SearchCancelled`. `exists today`; `BuildRefused` comes from a tier with a `HostEnv` that refuses a permit.
- A background failure never fails `apply` or `search`. It is counted, kept as the last error, and retried. A health state reports ok, degraded (a seal or a merge that failed repeatedly), or failed (the worker is dead, or the host refused a task). `exists today`: `TieredIndex::health`, `last_error`, `Stats::failures` (`tests/maintain.rs`, `tests/worker.rs`).

## Versioning and capabilities

- The contract has a major and a minor number, `CONTRACT_VERSION` in `rust/src/host.rs` (1.0 today). The host refuses a library with a larger major. A larger minor is accepted, and capabilities it does not know are ignored. `exists today`: `ContractVersion::accepts`.
- The segment file and the manifest have their own version numbers, under the same rule ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md)). `exists today`.
- Capabilities are a set (`Capability`): atomic batch, deferred apply, search context, persistence, snapshot rebuild, host environment, selective filter plan, mapped vectors, persisted tail, and SQ8 only, with more as they appear. The host checks them at creation. `exists today`: `host::capabilities()`.
- What the tier does not offer, so a host can refuse such an index definition at creation and not at query time: grouped (per-group top `k`) search, approximate scores from compressed codes without an exact rescoring pass (returned scores are exact fp32 scores, except in an index created with `graph.sq8Only`, which a host asks for at creation and finds in `Capability::Sq8Only`: its sealed rows score on their SQ8 codes, a search, a seal and a merge never ask the host for a vector (recovery reads the records through `all_live()` and `live_above()` as for every index), and the mode cannot be changed later; [DESIGN.md](DESIGN.md#segment-graphs)), a retract of an applied write other than the opposite write, transactions or uncommitted rows, and more than one process on one index directory. `exists today` as a fact about the code.

## What a host adapter typically does

The adapter is the host's code. It sits between the host's types and the library, and it is where the host's own concepts end.

- Key mapping. The adapter keeps a table from library id to the host's record handle, and mints a new id for every new vector version. A hit costs one lookup in that table. An update sends an add of the new id and a delete of the old id in one batch.
- Overlay of uncommitted rows. The library has no transaction notion. For a search inside an open transaction, the adapter scores that transaction's pending rows exactly, with the same metric, merges them with the library's hits by score, and masks the ids the transaction has superseded by excluding them in the allowed-id filter.
- Allowed-id bridging. The host's filter produces a set of record handles. The adapter wraps it as an `IdFilter` over library ids: map the id to its record handle, then test membership. It passes a count through `allowed_count` when it knows one.
- Staging. The adapter holds a transaction's adds and deletes until the changes stand, then calls `apply` once.
- The SQLite adapter (`rust/src/sqlite.rs`) is the first adapter and stores the index inside the host database. For ArcadeDB, the host does the I/O and the Rust core does the math through the C interface ([#649](https://github.com/humemai/tiervec/issues/649)).

## Status of every guarantee

Rows marked `exists today` or `partly` name the item and the Rust test file that checks it where one exists (the test files are named by their topic and were not read line by line for this page). The tests are in `rust/tests/` and in the `#[cfg(test)]` modules of `rust/src/`. The test names of the Java implementation are in the branch `java-final`.

| Guarantee | Mark | Item | Test | Notes |
|---|---|---|---|---|
| Single `add` and `delete`, atomic, replace by id | `exists today` | `TieredIndex::add`, `delete` | `tests/model.rs` | |
| Read-your-writes for single calls | `exists today` | `TieredIndex::add`, `search` | `tests/model.rs`, `tests/shuttle.rs` | |
| Atomic batch, `await_capacity`, re-apply | `exists today` | `TieredIndex::apply`, `await_capacity` | `tests/model.rs`, `tests/loom.rs` | A search reads the version at its start |
| Reused id visible, old copies hidden, in memory | `partly` | the marks on hidden rows in `TieredIndex` | `tests/model.rs` | Persisting such a tier is not covered |
| Search context, deadline, cancellation, partial result | `exists today` | `SearchContext`, `Error::SearchCancelled`, `TieredIndex::search_result` | `tests/search_context.rs` | A partial result only on request, from the sources read to the end |
| Size hint for the allowed-id filter | `exists today` | `IdFilter::allowed_count` | `tests/conformance.rs` (the `set:` filter) | The scan starts at a count of at most `ef`, a threshold that no study has set: [#12](https://github.com/humemai/tiervec/issues/12) |
| No lock and no thread on the query path | `partly` | `TieredIndex::search` | `tests/loom.rs`, `tests/shuttle.rs` | No dedicated test of "no thread" |
| Rebuild with an epoch and a snapshot position, writes kept during the build | `exists today` | `rebuild_from_snapshot`, `rebuild_from_at` | `tests/record_source.rs` | |
| Epoch, high-water id, replay, liveness check, durable prefix | `exists today` | `TieredIndex::open_records`, `checkpoint`, `RecordSource` | `tests/record_source.rs` | A check of the id order: `planned`, with no open issue |
| Close, second call harmless, `Error::Closed` afterwards | `exists today` | `TieredIndex::close` | `tests/host.rs`, `tests/worker.rs` | |
| Statistics, metrics, push sink | `exists today` | `TieredIndex::stats`, `metrics`, `bind_metrics`, `MetricSink` | `tests/metrics.rs` | |
| Background failure kept and counted, health state | `exists today` | `TieredIndex::last_error`, `health`, `Stats::failures` | `tests/maintain.rs`, `tests/worker.rs` | |
| Host executor, build permit, memory budget, no own threads | `partly` | `HostEnv`, `TieredIndex::maintain` | `tests/host.rs`, `tests/budget.rs` | The memory budget picks the layout and the segment size; it cannot shrink what the rows need in the smallest layout and does not hold writes back |
| Segment file and manifest specification | `exists today` | [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md) | `tests/conformance.rs` | Review of the format: [#6](https://github.com/humemai/tiervec/issues/6) |
| Persistence, open, checkpoint | `partly` | `TieredIndex::checkpoint`, `TieredIndex::open`, `Segment::write`, `Segment::load` | `tests/crash.rs`, `tests/model.rs`, `tests/conformance.rs` | `flush`, `drop`, `clear` and `open_async` are `missing`; `verify` is `partly` |
| Corruption and crash tests | `partly` | `TieredIndex::checkpoint`, `TieredIndex::open` | `tests/crash.rs`, `tests/mapped.rs` | Process kills only, no power loss. Crashes at scale: [#17](https://github.com/humemai/tiervec/issues/17) |
| Configuration map, fingerprint, run-time changes of search knobs | `exists today` | `Config::to_map`, `from_map`, `from_stored_map`, `fingerprint`, `TieredIndex::reconfigure` | `tests/config_probe.rs` | |
| Contract version and capabilities | `exists today` | `CONTRACT_VERSION`, `ContractVersion`, `capabilities()`, `Capability` | unit test in `rust/src/host.rs` | |
| Errors for the state of an index | `exists today` | `Error` | `tests/host.rs`, `tests/search_context.rs`, `tests/crash.rs` | |
| Kernels chosen at run time, scalar kernel for each | `exists today` | `rust/src/kernel.rs` | `tests/conformance.rs` (score bits per `SumOrder`) | |
| SQLite adapter | `partly` | `rust/src/sqlite.rs` | `tests/sqlite.rs`, `tests/sqlite_host.rs`, `tests/sqlite_merge.rs` | HumemDB and ArcadeDB are not wired yet: [#849](https://github.com/humemai/tiervec/issues/849), [#649](https://github.com/humemai/tiervec/issues/649) |
