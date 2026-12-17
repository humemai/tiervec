# ArcadeDB integration notes

> The Java implementation was removed on 2026-12-17 (last state: branch `java-final`). Paths, class names and commands on this page that name Java refer to that state. The Rust crate in `rust/` is the implementation.

Under design: [#499](https://github.com/humemai/tiervec/issues/499) puts segments and the manifest in the host's transaction.

This page is the first step of [#78]: a reading of ArcadeDB's index interface and its vector indexes, compared with the [host contract](PROVIDER-CONTRACT.md) and the [id epoch and replay protocol](ID-EPOCH-AND-REPLAY.md). It comes from reading source only. Nothing was built or run, no ArcadeDB code was changed, and nothing was sent to the ArcadeDB project.

The source read is ArcadeDB `26.12.1-SNAPSHOT` at commit `7412dc0e05`. A reference such as `index/IndexInternal.java:59` is a path under `engine/src/main/java/com/arcadedb/` and a line at that commit. Paths in other modules are written in full.

## Findings in short

- The library's model (ids, one batch per committed transaction, replay from records) fits ArcadeDB, but not through the public index interface alone. A new index type has to patch the engine.
- Commits that arrive from another node, and commits replayed by crash recovery, do not go through `put` or `remove`. The engine applies their pages and then notifies a few index classes by name. An adapter that listens only to the commit of the local transaction misses vectors.
- The sparse vector index already solves the same problem with a log in the transaction's own pages and a hook that publishes under the commit's file locks. The adapter should copy that shape.
- A record id can be given to a new record as soon as the deleting transaction has committed. The library is safe because its ids are not record ids. The adapter's mapping from id back to record is where the hazard moves.
- ArcadeDB's default does not flush the log at commit, and a restore can rewind records. Either can leave persisted index state ahead of the records, which the contract forbids. The first prototype should be memory only.

## What a new index type has to implement

| Piece | What ArcadeDB has | Reference |
|---|---|---|
| Type name | A closed enum, `INDEX_TYPE`, with per-type switches such as `isMaintainedInTransaction()`. A new type is a new constant. | `schema/Schema.java:561` |
| Factory | `IndexFactoryHandler.create(builder)`, registered by type name in the schema. | `index/IndexFactoryHandler.java:26`, `schema/LocalSchema.java:625` |
| Files | Each index is bound to a paginated component with a file id, and component factories are registered by file extension. | `schema/LocalSchema.java:600`, `index/IndexInternal.java:276` |
| Reads and writes | `Index.get`, `put`, `remove`, plus `putReplay` and `removeReplay`, which the commit calls. | `index/IndexInternal.java:395` |
| Build | `build(batchSize, sharesCallerTransaction, callback)` scans records. A build inside the caller's transaction must not commit. | `index/IndexInternal.java:59`, `index/IndexInternal.java:92` |
| Lifecycle | `flush`, `releaseBackgroundResources`, `close`, `drop`, `onSuperseded`, `isWarm`, `warmUp`, suspend and resume of maintenance, `checkIntegrity`, `getStats`. | `index/IndexInternal.java:203`, `index/IndexInternal.java:247` |
| DDL and queries | SQL and Cypher DDL, rebuild, and the vector search functions name the vector class directly. | see below |

In main sources, 27 lines in 14 files test or cast to `LSMVectorIndex`, and 19 of those lines, in 11 files, are outside the vector package. The search functions collect only that class (`function/sql/vector/SQLFunctionVectorNeighbors.java:215`), so a new type is invisible to `vector.neighbors` until a search interface is extracted. This count does not include places that switch on the type enum.

An index exists once per bucket, and the search function asks each sub-index and merges the answers (`function/sql/vector/SQLFunctionVectorNeighbors.java:334`). The adapter therefore owns one tier per bucket. The default is one bucket per type (`GlobalConfiguration.java:283`); a type with many buckets pays the per-tier costs of [#165] and [#227] each time.

The columnar index is the closest precedent for node-local derived state: a class that satisfies `IndexInternal` with an empty index file as its schema face, keeps its data in its own directory, is owned by a database-level manager, and is left out of replication snapshots (`index/columnar/ColumnarIndex.java:51`, `index/columnar/ColumnarIndexManager.java:127`, `ha-raft/src/main/java/com/arcadedb/server/ha/raft/SnapshotInstaller.java:781`).

## How an index hears about writes

### In a local transaction

1. `DocumentIndexer` calls `put` and `remove` as records change, and on an update only when an indexed value changed (`database/DocumentIndexer.java:778`).
2. While the transaction is open, the vector index only queues the operation on the transaction (`index/vector/LSMVectorIndex.java:12834`).
3. At commit, `TransactionIndexContext.commit` replays the queue in the first phase, under file locks and before the page versions are checked (`database/TransactionIndexContext.java:506`, `database/TransactionContext.java:4934`). The commit can still fail after this.
4. An index with state outside the transaction's pages registers an `IndexReplayConclusion`: `undoIndexReplay()` on rollback, `publishIndexReplay()` when the changes stand (`index/IndexReplayConclusion.java:57`). The publish runs while the file locks are still held (`database/TransactionContext.java:5871`).

This last hook is the place for `TieredIndex.apply`: after the changes stand, serialized by the locks, one batch per transaction. `awaitCapacity` belongs before the commit, where the sparse index pays its own back pressure (`index/sparsevector/PaginatedSparseVectorEngine.java:2259`).

A plain after-commit callback is not enough. It runs after the locks are released, so two conflicting commits can run their callbacks in either order; ArcadeDB added `OrderedAfterCommitCallback` for that reason (`database/TransactionContext.java:1740`, `database/OrderedAfterCommitCallback.java:41`).

Two details of the replay matter for a new vector type:

- The dense vector index has its own branch for the ordered lane (all removals first, then the last write per record wins), selected by `instanceof LSMVectorIndex` (`database/TransactionIndexContext.java:538`). A new type does not get that branch.
- The append-only lane replays in insertion order (`database/TransactionIndexContext.java:513`), which is what ids minted at replay need: delete the old id, add the new one. The comment on the switch says that an index on this lane has no in-transaction read path (`index/IndexInternal.java:427`), but the sparse index reads the lane back to build its overlay of uncommitted rows (`index/sparsevector/LSMSparseVectorIndex.java:709`). The prototype should use this lane and build its overlay the same way.

### From another node, or from crash recovery

`TransactionManager.applyChanges` writes the pages of a logged transaction without replaying any index operation: no `put`, `remove`, or conclusion hook runs (`engine/TransactionManager.java:1880`). The replication layer calls it for entries that arrive from the cluster (`ha-raft/src/main/java/com/arcadedb/server/ha/raft/ArcadeStateMachine.java:3252`); the comment of the vector index says that this includes a follower's commit as the leader applies it (`index/vector/LSMVectorIndex.java:15339`). Recovery calls it too. Index state follows through a hard-coded dispatch on the page's component class: the sparse posting log (`engine/TransactionManager.java:2506`, then `engine/TransactionManager.java:2591`) and the dense vector pages (`engine/TransactionManager.java:2518`, then `engine/TransactionManager.java:2595`).

The sparse posting log is an append-only component written inside the transaction that writes the records, so one log record covers both, a rollback removes both, and every node decodes the same entries in the same order (`index/sparsevector/SparsePostingLog.java:73`, `index/sparsevector/PaginatedSparseVectorEngine.java:2216`). It decodes past a cursor after a local commit, after a replicated apply, and at first use after an open. It does not read the log while the schema loads, because the schema loads before recovery has replayed the pages (`index/sparsevector/PaginatedSparseVectorEngine.java:2297`). The contract asks for the same: open after the host's recovery.

A commit without the write-ahead log appends nothing to that log on purpose (`index/sparsevector/PaginatedSparseVectorEngine.java:2216`), so an adapter needs its own rule for bulk loads with the log off: discard persisted state after an unclean stop.

## Rebuild, truncate, reload, and close

- `REBUILD INDEX` uses an in-place strategy for some index kinds and otherwise drops the index and creates it again (`query/sql/parser/RebuildIndexStatement.java:585`). `TRUNCATE` outside a transaction drops the indexes, deletes in batches, and rebuilds them (`query/sql/parser/TruncateTypeStatement.java:53`). Both map to `drop` plus a new directory.
- A scan build goes through `put` in chunked transactions, so the prototype needs no separate path. `rebuildFrom` with a snapshot position is a later optimization.
- A schema reload publishes a new index instance for the same files (`index/IndexInternal.java:203`). Two instances must never open two tiers on one directory, so a database-level registry has to own the tiers, keyed by an identifier stored in the index metadata. An index name is not stable: the vector index takes the name of a new file after compaction.
- At close, the database calls `flush` on every index before the pages reach the disk, then `releaseBackgroundResources` (`database/LocalDatabase.java:4739`). A checkpoint written from `flush` is ahead of the data files at that moment.
- The dense vector index renumbers its own vector ids when it compacts (`index/vector/LSMVectorIndex.java:1177`). The adapter must mint its own ids and never take those. With its own ids, log compaction drops dead entries without renumbering, and the epoch does not change.

## Deletes and record id reuse

A freed slot is kept from reuse only by the transaction that deleted the record, and by a running statement that holds it (`engine/LocalBucket.java:709`). Any later transaction can give the record id to a new record. This breaks the "record handle as the key" model of the [protocol](ID-EPOCH-AND-REPLAY.md#id-models). With a minted id per vector version it does not touch the library. It does touch the adapter:

- The delete of the old id has to commit with the record delete, in the same pages.
- The library removes the id only at publish, and a search that started earlier can still return it, by which time the record id may name another record. The adapter has to load the record and then check that the id is still live for that record id, dropping the hit otherwise. Checking before the load is not enough.
- `remove` receives a record id, not a vector id, so the adapter keeps a map from record id to live id, as the dense index does (`index/vector/LSMVectorIndex.java:13286`).

## What maps cleanly

| ArcadeDB | tiervec | Note |
|---|---|---|
| `publishIndexReplay` and `undoIndexReplay` | `apply`, only when changes stand | Staging is the replay buffer. |
| `put` and `remove` replayed at commit | `Batch` of adds and deletes | An update is a new id plus a delete, as the contract says. |
| Pages written in the transaction | `RecordSource` and the high-water id | Needs the adapter's id log. |
| Command deadline and termination (`WorkGuard`) | `SearchContext.expired()` | |
| Allow-list of record ids, `PredicateRidSet` | `LongPredicate`, `SizedIdFilter` | Map id to record id, then test. `listCandidates` gives a size (`index/vector/PredicateRidSet.java:54`). |
| `getStats()` as a map | `metrics()` as a map | |
| `close`, `releaseBackgroundResources` | `close()` | |
| `drop`, `TRUNCATE`, rebuild | Delete the directory, new tier | `drop()` itself is planned in the library. |
| Index thread pools | `HostEnv.executor()` | The build permit and the memory budget need an adapter policy. |
| Java 21 | Java 21 | |

## What is missing

### On the tiervec side

| Gap | Why ArcadeDB needs it | State |
|---|---|---|
| Public scorer for one pair of vectors | A transaction sees its own rows (`index/vector/LSMVectorIndex.java:12192`), which the adapter scores itself. | `planned`, no issue |
| Suspend and resume of maintenance | `suspendBackgroundMaintenance` around bulk loads. | `planned`, no issue |
| `flush`, `drop`, `clear`, `verify` | The matching `IndexInternal` methods. | `planned` |
| Build of a cold index off the calling thread, streaming rebuild | First search after open must not build on the query thread. | [#13] |
| Check that ids increase | The replay depends on it. | [#7] |
| A measured threshold between scan and walk | By default ArcadeDB scores an allow-list directly when it covers at most the fraction 0.2 of the vectors (`GlobalConfiguration.java:1643`); the tier scans at most `ef` ids. | [#12] |
| Grouped search | `vector.neighbors` has `groupBy` (`index/vector/LSMVectorIndex.java:10811`). | Not offered. Refuse at creation. |
| Product and binary quantization, int8 input | Dense index options. The library takes `float[]`. | Refuse at creation, or decode in the adapter. |
| A sentence on rewinds | See risk 2: an epoch change on "a restore that renumbers" does not cover a restore that only goes back in time. | Contract text |

### On the ArcadeDB side (what a fork has to add)

- A type constant, factory, component, DDL path, and a search interface in place of the direct references to `LSMVectorIndex`.
- A branch in `applyChanges` for the adapter's log component, or a general listener that replaces the class dispatch.
- A database-level owner for node-local tiers, with the order of open (after recovery), close, drop, and snapshot install.
- A way to know which commits are durable, to bound `checkpoint`.
- Exclusion of the tier directory from replication snapshots, as for the columnar directory (`ha-raft/src/main/java/com/arcadedb/server/ha/raft/SnapshotHttpHandler.java:1205`).

Scores need a conversion. The dense index returns a distance, lower is better, computed from the JVector score (`index/vector/LSMVectorIndex.java:8658`). If JVector's scores are `(1 + cos) / 2`, `1 / (1 + d^2)`, and `(1 + dot) / 2`, then for a tiervec score `s` the distance is `1 - s` for cosine, `-s` for L2 (squared), and `-(1 + s) / 2` for dot. JVector was not read for this page, so a parity test decides.

## Riskiest points

1. **A path that skips the adapter.** Follower applies, commits a node receives only as pages, and recovery replay no index operation. A missed path loses vectors with no error.
2. **Persisted state ahead of the records.** The default of `arcadedb.txWalFlush` is 0, no flush at commit (`GlobalConfiguration.java:229`). With group commit the publish hook also runs before the deferred flush has finished (`database/TransactionContext.java:1955`). Bulk loads can switch the log off, and recovery can stop at a gap. A restore, a point-in-time recovery, or a snapshot install can put older records beside a newer tier directory. Ids above the recovered maximum are dropped, but a delete that the tier persisted and the host no longer has stays deleted: the record is live and never found. The adapter must delete the directory on every rewind, and an epoch stored inside the database cannot detect one, because it is rewound too.
3. **Record id reuse at read time.** A wrong record with a plausible distance, only under concurrent deletes and inserts.
4. **Two tiers on one directory** after a schema reload, or a tier opened before recovery.
5. **Work under file locks.** `apply` runs while the commit holds its locks. A very large transaction, or a tail past its soft limit, lengthens them. `apply` must never wait, and its time has to be measured against transaction size.
6. **Filter cost.** A predicate that loads records is called for candidates of the walk and, on fallback, for every live id.
7. **Fork upkeep.** The engine changes sit in the commit path and in files that change often.

## A shape for the prototype

This is a proposal, not a decision.

- One index type in a fork, one append-only log component per bucket index, written during the commit replay in the transaction's pages. An entry holds the operation, the id, the record id, and for an add the vector, so that applying never reads a record. The cost is a second copy of each vector, to be measured.
- Ids come from a counter in the log's header, taken under the file lock, so id order is commit order. On a cluster, a page version conflict serializes two writers.
- One catch-up function reads committed entries past a cursor and calls `apply`. It runs from the publish hook, after a replicated apply, and at first use after an open. The same entries serve `RecordSource`.
- The registry keeps, per tier, the map from id to record id and from record id to live id.
- Memory only at first: build from the log at open, no `checkpoint`. The contract calls this safe, and it removes risk 2 until the rest is trusted.

## Next steps and the tests that decide trust

| Step | Work | Test that decides | Pass |
|---|---|---|---|
| 0 | Library only (done, `RewindingHostTest`): a test host that rewinds its records between checkpoint and open; file issues for the scorer and for suspend and resume. | Rewind with and without discarding the directory. | Discarding gives exactly the host's live set. Keeping it shows the loss, which documents the rule. |
| 1 | Fork: type, log, registry, publish hook, memory only, one node. | Random inserts, updates, deletes, and rollbacks, several writes per record per transaction, conflicts that fail after the replay. | After every step an exact search over all ids equals a scan of the bucket. |
| 1 | Same. | Atomic batches: transactions that move many vectors while searchers run. | A search sees all of a transaction or none of it. |
| 1 | Same. | Record id reuse: delete and insert in a loop under concurrent search. | The run reports reused record ids above zero, and every hit's distance equals the distance recomputed from the record returned. |
| 1 | Same. | Kill the JVM before and after the log write (ArcadeDB's commit fail points), during recovery, and during a rebuild, then reopen. | The live set equals the bucket scan. |
| 2 | Replica path. | Three nodes, writes sent to the leader and to followers, a restarted follower, a snapshot install, and a failover. | Every node's index equals its own bucket. |
| 3 | Persistence, with a checkpoint only behind durable pages. | Kill during a checkpoint, power-cut directories, log off bulk load, restore into the same path. | The live set equals the bucket scan, or the index goes cold and rebuilds. |
| 4 | Query path: `vector.neighbors` and Cypher, filters, overlay of uncommitted rows. | `WHERE` filters at 100%, 50%, 20%, 5%, 1%, and 0.1% selectivity, one record, and none; search inside the writing transaction before and after commit; score parity with the dense index. | Equal to brute force where the plan is a scan, a stated recall floor where it walks, predicate calls and time recorded, equal answers inside and after the transaction. |
| 5 | MMDBBench against the existing dense index, under the same rules as the other studies. | Only after steps 1 to 4 pass. | Published with the harness. |

## Not checked

Read in part or not at all: the commit protocol of the replication layer, how backup and restore treat an unknown directory in a database, `GraphBatch` and the importers, the dense index's graph build and persistence, async transactions, JVector's score definitions, and the Cypher search clause. Statements about the dense index come from the cited lines and their comments, not from running them.

[#7]: https://github.com/humemai/tiervec/issues/7
[#12]: https://github.com/humemai/tiervec/issues/12
[#13]: https://github.com/humemai/tiervec/issues/13
[#78]: https://github.com/humemai/tiervec/issues/78
[#165]: https://github.com/humemai/tiervec/issues/165
[#227]: https://github.com/humemai/tiervec/issues/227
