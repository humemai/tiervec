# Design

This page describes what the code in `java/src/main/java/ai/humem/tiervec` does today. It is written from the sources and their Javadoc. Where something is not built yet, it says so.

## The contract: `VecIndex`

Every index implements `VecIndex`, over `float[]` vectors with a `long` id and one of three metrics (`COSINE`, `DOT`, `L2`).

- `add`, `delete` and `search` may be called concurrently from many threads, and a search never throws because of a concurrent write.
- Read-your-writes: after `add(id, v)` returns, a search that starts later in any thread can return `id`. After `delete(id)` returns, a search that starts later never returns `id`.
- Ids are unique: adding an existing id replaces its vector.
- `Hit.score` is a similarity and higher is better for every metric (cosine and dot as they are, L2 as the negative squared distance).
- `search(q, k, allow)` takes an optional `LongPredicate` filter and may return fewer than `k` hits only when fewer than `k` live vectors qualify.

## The parts

| Class | What it is |
|---|---|
| `FlatIndex` | Exact or quantized scan over every live vector. No graph. Has `serialize` and `load`. |
| `GraphIndex` | Mutable, concurrent HNSW-style graph. `seal()` turns it into a `SealedGraph`, `fromSealed` turns it back. |
| `SealedGraph` | Immutable compact graph. The only mutation is a soft delete through a bitset. Has `serialize` and `load` (one segment file, see [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md)). |
| `IvfIndex` | Standalone inverted-file index with k-means lists and a background retrain. Not a segment type of `TieredIndex`. |
| `TieredIndex` | The tier: an exact tail in front of sealed graph segments. A tier, its tail included, can be written with `checkpoint` and read with `open`. |
| `Kernels`, `VKernels`, `NKernels`, `Kern`, `VKern` | Distance kernels. `Kernels` picks vector or scalar code once per JVM or image, for the flat, IVF, and graph kernels. `NKernels` holds the Vector API kernels for a native image: the fp32 dot and squared L2, the int8 dot, the SQ8 dots, and block16; its 128-bit forms of the last four are also what an aarch64 JVM uses for them. |

### Flat index

Vectors live in chunks (the first chunks grow from 8 to 4096 slots, then 4096 per chunk, so 20 vectors own 24 slots and 200 own 248), each with a float array, an id array, a live bitmap, and optional quantized codes. A slot is written once and never reused, so a reader never sees a half-written slot. Appends never copy old data.

The read path takes no lock. A writer fills a slot and then sets its live bit with release semantics, which publishes it. Delete clears the bit. Replace writes a new slot, sets it live, and clears the old bit, so a search can briefly see both copies and the result is de-duplicated by id. Writers take one of 64 stripe monitors by id hash. `compact()` takes an exclusive lock that pauses writers, never searches.

Quantization is chosen per index:

- `NONE`: fp32 scan. The result equals brute force, with ties broken by the smaller id.
- `SQ8`: symmetric int8 with one scale per vector. No training, so churn cannot make it stale.
- `BINARY`: one sign bit per dimension against a per-dimension threshold, frozen after the first calibration set of live vectors. Until then searches are exact.

A quantized search scans the codes, keeps the best `rerankFactor * k` candidates, rescores them in fp32, and returns the best `k`. Returned scores are always exact fp32 scores.

#### Binary codes: recall by set size

The 1-bit codes of `BINARY` lose more of the order between neighbours when the vectors have few dimensions, and the loss grows with the number of rows. The study of [#73](https://github.com/humemai/tiervec/issues/73) (`quant-recall.yml`, `gh workflow run quant-recall.yml -f study=binary`; nothing timed) measured recall@10 of a `FlatIndex` with `Quant.BINARY`, calibrated on its first 512 rows, against an exact scan, as the mean of 1,000 queries:

| Data | `rerankFactor` | 10,000 rows | 100,000 rows | 1,000,000 rows |
|---|---:|---:|---:|---:|
| sift128, 128 dimensions | 10 | 0.6879 | 0.5267 | 0.3545 |
| sift128, 128 dimensions | 50 | 0.9373 | 0.7839 | 0.5989 |
| sift128, 128 dimensions | 500 | 1.0000 | 0.9859 | 0.8997 |
| DBpedia, 768 dimensions | 10 | 0.9759 | 0.9740 | not run |
| DBpedia, 768 dimensions | 50 | 0.9993 | 0.9988 | not run |
| DBpedia, 768 dimensions | 500 | 1.0000 | 1.0000 | not run |
| DBpedia, 1,536 dimensions | 10 | 0.9947 | 0.9960 | not run |
| DBpedia, 1,536 dimensions | 50 | 1.0000 | 0.9997 | not run |
| DBpedia, 1,536 dimensions | 500 | 1.0000 | 1.0000 | not run |

The default `rerankFactor` is 10. `BINARY` suits embeddings of 768 or more dimensions. On 128 dimensions, 100,000 rows need a `rerankFactor` of about 500 for recall 0.98, and at 1,000,000 rows no `rerankFactor` up to 1,000 reached 0.95 (0.9491 at 1,000). The fp32 vectors stay for the rerank, so the codes add 16 to 236 bytes per row. Not measured: rows that drift after the calibration, and the DBpedia sets at 1,000,000 rows.

#### SQ8 codes on the sealed graph: recall and memory

`graph.sq8` walks the graph on int8 codes and rescores its `ef` candidates in fp32. The recall and memory screen of [#72](https://github.com/humemai/tiervec/issues/72) (`quant-recall.yml`, `gh workflow run quant-recall.yml -f study=sq8 -f seeds=1,2,3`; one sealed graph of 100,000 rows, `M` 16, `efConstruction` 200, seeds 1 to 3, 1,000 queries, `k` 10; nothing timed) found the median recall@10 of the `sq8` graph within 0.0007 of the fp32 graph at every beam width from 20 to 400, seed, and data set. With heap vectors the codes add to the fp32 vectors instead of replacing them, so the graph holds more:

| Data | Dimensions | Sealed graph `bytesHeld` per row, fp32 / sq8 | Heap per row, fp32 / sq8 | sq8 over fp32 (heap) |
|---|---:|---|---|---:|
| sift128 | 128 | 632 / 772 | 734 / 910 | 1.239 |
| dbpedia768 | 768 | 3,208 / 3,988 | 3,357 / 4,200 | 1.251 |
| dbpedia1536 | 1536 | 6,280 / 7,828 | 6,530 / 8,119 | 1.243 |

Turn `graph.sq8` on for the memory saving only together with `vectorStorage` `MAPPED` (or `AUTO`, which chooses it when the rows do not fit the memory budget), where the fp32 vectors leave the heap. With heap vectors, `sq8` costs memory. Not measured here: speed, 1,000,000 rows, the native image, and the Vector API against the scalar path.

### Graph index

A multi-layer HNSW graph, with the alpha robust prune of DiskANN (Vamana) as a parameter (`alpha = 1` is the HNSW neighbor heuristic). Nodes live in fixed-size chunks and never move. Neighbor lists are copy-on-write arrays published with release and acquire `VarHandle` stores, so readers take no lock and always see a complete list. Writers take a striped monitor of the owning node, one at a time. With `alpha` above 1 the neighbor selection runs in two passes, as `occlude_list` of [DiskANN's code](https://github.com/microsoft/DiskANN/blob/cpp_main/src/index.cpp) does: the first keeps what the rule keeps at `alpha` 1, and only the room that is left goes to candidates that pass at the configured `alpha` ([why](SCREEN-IDEAS.md#why-alpha-12-failed), [results](SCREEN-IDEAS.md#s4-results)).

- `add` publishes the node's own links, then marks it live, then adds the reverse links, then updates the entry point. An `add` whose walk reaches no live node, because every node that it can reach is deleted, takes the entry point under its lock instead, as the first `add` into an empty graph does ([#229](https://github.com/humemai/tiervec/issues/229)). A node is returnable only when live, and reachable only through published links.
- `delete` marks a node deleted at once. Deleted nodes are still traversed. `consolidate()` repairs the neighbor lists that hold a tombstone, waits (never blocking a reader) until searches that started earlier are done, and then recycles the slots.
- A replace is a new node plus a tombstone of the old one.

#### The outside slot

Off by default, set with `GraphIndex.Params.withOutsideDraws(n)` or the key `graph.outsideDraws` (0 to 64). With `n` above 0, an `add` draws `n` distinct live rows uniformly at random, and the nearest of them that the new row's layer-0 list does not hold becomes one more entry of that list, beyond the cap of `2 * M`. Pruning, reverse links, and forced links never remove that entry. `consolidate()` keeps it while its target is live and draws again when the target is deleted or the entry is missing. The aim is to keep links between clusters, so that deletes do not cut rows off. A graph that is grown from a sealed one (`MergeMode.INSERT`) gives the rows it adds the entry, and the rows it copied get one when a repair draws it. The entry is an ordinary layer-0 neighbor of a sealed graph, so the segment format records nothing and a segment file opens the same with the setting on or off. Cost: 4 bytes per row on the heap while the graph is built, 1 more distance for each of the `n` draws per insert, and one more neighbor to read per row.

It is not the default because the evidence is mixed ([S22](SCREEN-IDEAS.md#s22-results), [S23](SCREEN-IDEAS.md#s23-results), [#315](https://github.com/humemai/tiervec/issues/315)). With 8 draws, on generated clusters that hardly touch (10,000 rows, 15 turnovers) it left no row unreached where the graph without it left 6,836 to 8,523, and filtered recall@10 rose to 0.970 from 0.951, but a filtered search computed 1.186 to 1.222 times the distances of the graph without it (the bar was 1.1). On real embeddings (DBpedia, 768 dimensions, 10,000 to 100,000 rows) the graph without it lost no row either, and it cost 1.002 to 1.004 times the distances and 13 to 14 more bytes per row, with filtered recall@10 at most 0.0001 below a rebuild's. Turn it on for data whose clusters hardly touch and whose rows are deleted. Both screens counted distances and timed nothing; MergeMode.INSERT, the tier, and timings were not measured with it.
- Search is a beam search at layer 0 with a greedy descent above. Filtered-out and deleted nodes are traversed but not collected. With a filter, the walk has a visit budget of `max(50 × ef, rows / 20)` distances on layer 0. A walk that the budget stops, before its own stop rule has ended it, is replaced by an exact scan over the nodes that pass the filter, whatever it has collected: the rows that it holds can miss most of the answer when the allowed rows lie far from the query ([#209](https://github.com/humemai/tiervec/issues/209), [the S15 screen](SCREEN-IDEAS.md#s15-results)). Lucene 10.6.0 also answers with an exact search when a filtered search passes its [visit limit](https://github.com/apache/lucene/blob/releases/lucene/10.6.0/lucene/core/src/java/org/apache/lucene/search/AbstractKnnVectorQuery.java), which there is another one, the number of documents that pass. The scan comes on top of the walk and asks the predicate about every live row of the segment. A segment with rows hidden by a replace or a delete is walked like a filtered search, so the budget and the scan apply to it too.
- The layer-0 lists do not always lead to every row, for example among many copies of one vector, so a walk can run out of rows to expand with fewer than `k` hits. The exact scan then answers, with or without a filter, so a search returns fewer than `k` hits only when fewer than `k` rows qualify ([#220](https://github.com/humemai/tiervec/issues/220)). A sealed graph skips the scan when its walk has seen every row and no delete has taken a row that the walk picked; a live graph does not count what it saw and scans. A scan that loses a row that it picked to a delete runs again ([#230](https://github.com/humemai/tiervec/issues/230)). A search that returns `k` hits from its walk is not checked: nearer rows that the lists do not lead to stay missed ([#161](https://github.com/humemai/tiervec/issues/161)).
- `filterScanBelow(fraction)` (default 0.02; 0 is off) lets a filtered search end its walk early in an exact scan when the allowed share is small. A search of a sealed graph, and so of a segment of a tier, walks first; when its walk has asked the filter more than 5 times `ef` and has not ended, it estimates the share from 256 id slots spread over the index (a fixed number of predicate calls, for filters without a count). When at most `fraction` of the sampled live slots pass, the search scans the allowed ids exactly, which costs one predicate call per live id and returns the exact top `k`; otherwise the walk goes on, as with the option off. A walk that ends within those 5 times `ef` calls takes no sample. `GraphIndex` takes the sample before its walk instead. With the option off, a scan that follows a walk comes on top of the whole visit budget. That happens whenever the allowed share is below about `ef` divided by the budget, and also at larger shares where the walk does not end within the budget; that walk is most of the cost of a filtered search at a share near 0.01 (see issues 12 and 56). The default 0.02 comes from a timed study against 0 on sealed graphs of 10,000 and 100,000 rows and a tier of 8 sealed segments, with an array lookup as the filter: no cell lost recall or time, and every cell at a share of 0.02 or less was faster ([results/12/below](../results/12/below)). That study sampled before the walk; with filters that allow exactly the rows nearest the query, where the walk ends after a few hundred filter calls, that plan was slower than 0 in both ports, and walk first removed the cost: no cell slower or lower in recall ([results/298w](../results/298w), issue 298). A filter that costs more per call moves the balance toward the walk, because the scan asks it about every live id. The exact scans of one search of a hosted tier without a context (every segment that scans, whatever the reason) run in parallel (issue 321): the walks and the plans stay on the calling thread, then the calling thread and tasks of the host's executor claim the scans, the largest segment first, and every scan fills the place in the merge that it would have filled in a sequential search, so the answer, its order and its ties do not depend on the number of threads. An executor with one thread, or without a free one, gives the sequential cost. The gauges `tiervec.searchesWithParallelScan` and `tiervec.scanJobsOnHelpers` count the searches that ran two or more scans together and the scans that a task ran.
- A filter can say how many ids it allows (`SizedIdFilter`). When that count is at most `ef` (never below `k`), the search skips the walk and scans the allowed ids exactly. The count picks the plan only: `test` decides which ids may be returned, and a count of 0 scans too, so a wrong count never gives a wrong result. A negative count means unknown and changes nothing. The threshold of `ef` has not been set from a study ([S19](SCREEN-IDEAS.md#s19-results) measured the scan against the walk) ([issue 12](https://github.com/humemai/tiervec/issues/12)). `liveCount()` is the number that a host compares its count with.
- With `Params.sq8` the traversal uses int8 codes and the final candidates are rescored in fp32. Construction always uses fp32.

### IVF index

K-means centroids, one append-only list per centroid, and a search probes the nearest `nprobe` lists. Until the live count reaches `trainAt`, every search is an exact scan. Training is lazy. `needsRetrain()` measures drift, list skew, and growth, and `retrain()` rebuilds the model off to the side while writers continue (their changes go to a log that is replayed), then swaps the new model in with one volatile write. Searches never wait for a retrain. Deletes are tombstones in the lists, and `compact()` rewrites a list from its live slots.

IVF has no serialization yet, and it is not used by `TieredIndex`.

## The tier

`TieredIndex` is the composition. The vectors in the host's records are the source of truth. The tail, the segments, and the marks on their hidden rows are derived data that can be thrown away and rebuilt (`rebuildFrom`) from raw vectors, so the code never has to make the derived state durable. `rebuildFrom` swaps the rebuilt state in the way a merge does: a search that started before the swap keeps the segments of its view, with their marks.

### Exact tail

`add` puts the vector into the active tail, a `FlatIndex` (fp32 or SQ8), and nowhere else: the tail holds each vector once. A seal and a checkpoint read the rows back from the slots of that index, which hold the vector as the index uses it (normalized under `COSINE`). The vector is visible to the next search in any thread before `add` returns. `delete` removes it from the tails and hides every segment copy at once. `apply` does both for a whole batch (see Batches).

### Sealed HNSW segments

When the active tail reaches `tailLimit` vectors, or its first vector is older than `tailAgeMs`, and the index holds at least `smallLimit` vectors, one worker thread seals it:

1. Freeze the tail under the write lock. A new empty tail takes over writes.
2. Build a `GraphIndex` from the frozen contents and seal it, outside any lock, while searches and writes continue (searches scan both tails).
3. Publish the segment with one volatile write of an immutable view that drops the frozen tail.

A vector is always in the frozen tail, in the segment, or in both for an instant, and the dedupe resolves the overlap, so it is never missing. Below `smallLimit` live vectors no graph is built at all and every search is an exact scan.

### Atomic swap of the segment list

The segment list, the active tail, and the frozen tail live in one immutable view, together with a version: every write up to it is in the view, and none later. A seal or a merge builds its result off to the side and publishes a new view with a single volatile write, and so does every write (see Batches). A search reads one view and answers from it alone, so a search that started before a swap still sees everything it needs. No view is tracked or released: a view lives while a search holds it, and the garbage collector frees it and what only it names, such as a frozen tail after its seal and the inputs of a merge. A search writes nothing that another search reads.

### Batches

`apply(batch)` is the write path of a host transaction: the adds, then the deletes, under one hold of the write lock, published as one view.

Every added row and every delete takes the next number of one counter. The tails and the marks of the segments change in place, and a view says which of these changes it holds: the number of slots that each tail had when the view was made (rows added later lie beyond them), and the version (a row hidden later has a mark above it). In a tail the flat index keeps the version of every replace and delete, so that a slot retired after the version of a search is still scanned (`FlatIndex.searchAt`). In a segment a row is visible when it has no mark or a mark above the version. So a search that started before a batch answers without it, even when `apply` returned while the search ran, and a search that starts after `apply` returned sees all of it. A single `add` or `delete` is published the same way, and so is a snapshot rebuild together with the writes that it recorded. No search waits for a write or scans again, and no stream of batches can starve one ([#163](https://github.com/humemai/tiervec/issues/163)).

On the query path a search does one volatile read of the view. A segment with no row hidden at the version is walked with the plain filter, and one with hidden rows reads one array element per candidate. A tail scan reads one value per 64 slots, and looks at the versions of slots only in a chunk with a replace or delete after the version of the search. Each write allocates one view object. The marks take 8 bytes per row of a segment that has a hidden row, plus 4 to 8 bytes per hidden row, and 8 bytes per slot of a tail chunk with a replace or delete. On a tier that receives no writes, the p50 of a single-thread search was nowhere more than 3% above that of the code before the versions, and was 7% to 8% lower where segments had hidden rows ([BENCHMARKS.md](BENCHMARKS.md#the-cost-of-reading-a-version)). The cost of a view per write and the time of searches while writes run have not been measured.

### Tombstones: a mark on each hidden row

Versions come from one counter under the write lock. A replace or a delete marks every visible copy of the id in the segments with the version at which it hid it. A segment allocates its marks (one `long` per row) when the first row is hidden, and keeps the list of its hidden rows. A mark is set once and never removed. A copy in the frozen tail, from which a seal is building a segment, is remembered by the tail and marked when the seal publishes that segment, and a merge copies the marks that were set on its inputs while it ran onto its result. A search passes over the rows that were hidden at its version inside the beam, so a vector that was deleted or replaced before it started never appears and nothing waits for a merge. A segment with no hidden row is searched with the plain filter. Because a mark belongs to a row and not to an id, an id that the host reuses after a delete is a new row, which is visible while the old copies stay hidden. `checkpoint` writes the hidden rows of every segment into the tombstone file, and `open` marks them again from those bits ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md)), so a reopened tier hides the same rows.

### Search

A search reads one view when it starts and answers from that version (see Batches). It scans the tails exactly, searches every segment, drops the rows hidden at its version, applies the filter in both, and merges by score. Duplicate ids are resolved newest source first: active tail, frozen tail, then segments. `Freshness.SEALED_ONLY` skips the tails. It may lag (a vector added or replaced since the last seal is not in it) but never returns an id deleted before it started, a vector replaced before then, or an id that was never added.

A search can take a `SearchContext`, one method `expired()` for a deadline, a cancel flag, or both. The search asks it when it starts, before each tail and each segment, before more than 1024 candidates have been looked at since the last poll (tail scan, rerank, greedy descent, beam, exact scan of a segment). When the answer is true the search throws `SearchCancelledException`, and a stopped search holds nothing back. A search without a context pays a test for null in those loops.

### Merge

When the segment count exceeds `maxSegments`, or one segment is `deadFraction` hidden, the worker rebuilds the smallest segments (or the dead one) into one segment from their valid vectors only, throttled to `mergeRatePerSec` inserts per second so the cores that serve queries are not starved, copies the marks that were set meanwhile onto the new segment, and swaps it in. A search that started before the swap goes on with the old segments and their marks. The optional size-ratio trigger (`mergeTriggerRatio`) is described with the knobs.

#### Memory budget and layout

The one setting that a host needs is the memory budget, `HostEnv.memoryBudgetBytes()`: the heap that this tier should stay within. It counts heap only. The JVM holds native memory outside its heap as well (collector tables, metaspace, code cache, thread stacks, direct buffers), and a JVM that allocates fast fills its heap up to its maximum before it collects, so the resident anonymous memory of the process is the maximum heap plus the native part, whatever this tier holds. A host that keeps the process under a limit on anonymous memory sets the maximum heap below that limit: in the release gates of [#321](https://github.com/humemai/tiervec/issues/321) a maximum heap of 4.8 GiB gave a peak of 5.12 to 5.14 GiB in four runs (0.32 to 0.34 GiB over) and a maximum heap of 48 GiB gave 48.95 GiB (0.95 GiB over, 10,000,000 rows at 768 dimensions), so the gates set the maximum heap to 95 percent of the budget. A tier takes the smaller of it and what the maximum heap of the JVM leaves after the other tiers of the process, so without a budget of the host that second figure is the budget. Every other setting is optional.

With `vectorStorage` `AUTO`, the default, the library chooses the storage and the codes ([#325](https://github.com/humemai/tiervec/issues/325)). A segment is held in one of two layouts: fp32 on the heap, or compact, that is SQ8 codes on the heap and fp32 in the mapped segment file. With `graph.sq8=true` the first one has codes too. A tier takes the compact layout when its rows in fp32 on the heap, with one more build and the free heap that G1 wants above it, would take more than half of the memory room, and goes back to the heap only when they take three quarters of that half or less ([#321](https://github.com/humemai/tiervec/issues/321): 7,414,023 rows at 1,536 dimensions fill 97 per cent of 48 GiB in fp32). The figures below are arithmetic over rows, the dimension, and `M`; no study measured which rule is best.

**Vectors on the heap are several small arrays.** A segment in the fp32 heap layout holds its vectors in arrays of at most 256 KiB each (a power of two of whole rows: 64 rows at 768 dimensions, 32 at 1,536), and a row never crosses two arrays. One array of all rows would be a humongous object for G1, which places it in whole regions of its own and leaves the rest of the last region unused: a segment of 2,000 rows at 768 dimensions (6,144,000 bytes) took one 8 MiB region, and at 1,536 dimensions (12,288,000 bytes) two, so the collection held 1.4 times its raw vectors on a JVM that picks 8 MiB regions ([#367](https://github.com/humemai/tiervec/issues/367)). The JVM picks regions of 1 to 32 MiB from its heap size, so the arrays stay below half of the smallest one (512 KiB), and the heap of a collection follows `bytesHeld()` under every region size and under the serial collector. A distance costs one shift, one mask, and one more array load. The file holds the vectors as one section, as before.

| Rule | Detail |
|---|---|
| Choice | Compact when the rows of the tier at `4 * dim + 12 * M + 100` bytes each (plus `dim + 12` with `graph.sq8`), plus 7/4 of the build estimate of one segment of at most 100,000 of them, do not fit in the budget. One choice for the whole tier. |
| Way back | fp32 on the heap again only when the same sum fits in three quarters of the budget, so the layout does not flap. |
| No directory | A tier cannot map before its first `checkpoint` (or an `open`), so it stays in fp32 on the heap. |
| Change of layout | No graph rebuild and no reopen. The maintenance changes one segment at a time, the smallest first, before any merge, under a `MERGE` permit that asks for the new codes or the new array. A compact segment is written to a new segment file; hidden rows move with it at the swap, and a search that runs keeps the old segment. A segment that was built before the tier had a directory is changed the same way. |
| Builds | A seal and a merge build in the layout that is chosen when they start. A rebuild chooses for each part; when it turns compact on the way, it changes the parts that it finished before it builds the next. |
| `open` | Reads every segment in the layout that the rows of the directory and the budget give, makes the codes that a file lacks, and drops codes that fp32 on the heap does not use. |
| A segment file that cannot be written | The segment is kept on the heap when it fits there, the failure is counted and kept in `lastError()`, and the change is tried again with a back-off. With `MAPPED` the build fails, as any failed build. |

**A budget that is too small.** When even the smallest layout (compact, or fp32 on the heap without a directory) does not fit, a rebuild (the one inside `open` too) and `mergeNow` throw `BuildRefusedException`, whose message names the bytes that are needed and the bytes available, and a background merge is deferred with that exception in `lastError()`. Nothing is dropped. Writes, seals (a seal frees memory: the tail holds each vector twice), searches, `checkpoint`, and the reading of a directory are never refused for memory, so a budget that is far too small can still end in an out-of-memory error.

**Overrides.** `vectorStorage` `HEAP` or `MAPPED` fixes the storage, with codes as `graph.sq8` says; the tier then changes no segment and refuses nothing for memory. `maxSegmentRows` fixes the segment size. `tiervec.segmentsMapped`, `tiervec.segmentsSq8`, and `tiervec.segmentRowLimit` ([Statistics](#statistics)) show what is in effect.

#### Segment size

The file format keeps the fp32 vectors of a segment as one section of at most about 2^31 floats, and the heap layout has the same bound (it holds them in several arrays, but the lists of the graph are single arrays):

| Dimensions | 384 | 768 | 1024 | 1536 |
|---|---:|---:|---:|---:|
| Most rows in one segment | 5,592,405 | 2,796,202 | 2,097,151 | 1,398,101 |

Below `2 * graph.M` dimensions (`2 * graph.M + 1` with `graph.outsideDraws` above 0, which adds one layer 0 link per row) the array of the layer 0 edges sets the bound instead.

The limit that the tier builds to needs no setting:

1. The memory budget is the one of [the layout](#memory-budget-and-layout): the smaller of `HostEnv.memoryBudgetBytes()` and what the maximum heap of the JVM leaves after the other tiers.
2. The free memory is that budget minus what the segments and tail rows of the tier hold. A rebuild also subtracts the vectors that it reads.
3. The limit is the largest segment whose build estimate (`estimatedBuildBytes`, from the dimension, `graph.M`, and `graph.sq8`) times 1.75, the free heap that `HostEnv` asks for under G1, fits in the free memory, or whose estimate is at most an eighth of the budget when that is larger.
4. It is at least 100,000 rows, and never more than a segment can hold.

`maxSegmentRows` above 0 replaces steps 1 to 4 (a value above what a segment can hold counts as that). So while memory is free the limit is large and a tier merges as it did before, and the segments that are built later get smaller as the data fills the budget. With a budget of 48 GiB, default graph parameters, and fp32 at 768 dimensions, the limit is 2,796,202 rows with nothing held, 1,642,098 with 32.2 GB held, and 957,087 with the budget full.

The rule is arithmetic, for the layout that the build uses: a build that writes segment files (compact, or [mapped](SEGMENT-FORMAT.md#mapped-vectors)) holds one fp32 copy less, so its estimate and its limit follow that. No study has measured which limit is best, and the limit depends on the machine. A heap too small for the build can still run out of memory.

The rule bounds memory and not the number of segments that a search walks. Once the live rows do not fit in one segment, that number is at most `maxSegments` plus about twice the live rows divided by the limit (below). No rule merges settled segments that are more than half full; when memory is freed, for example by a turn to the compact layout, the limit rises and the count rule merges the segments that are then at most half full. The latency gate of [#321](https://github.com/humemai/tiervec/issues/321) judges the result.

- A seal, a merge, or a rebuild whose rows do not fit in one segment builds several, in arrival order, each full but the last, one after the other under one permit, and publishes them in one swap. A search, a checkpoint, and a crash therefore see all of them or none, as with one segment.
- While the live rows of all segments fit in one segment, the merge rules above and below apply unchanged.
- Once they do not, a background merge takes only inputs whose live rows fit in one segment. The size-ratio trigger is off. The count rule counts and takes only the segments that are at most half full, so any two of them fit together, and the segment count can stay above `maxSegments`: once no merge is due, it is at most `maxSegments` plus about twice the live rows divided by the limit. A segment that is more than half full is rewritten only by the dead rule, the fold, or `mergeNow`. The fold takes the smallest marked segments that fit.
- `mergeNow` puts the live rows into as few segments as can hold them. It leaves a segment that has no hidden row and the limit or more rows as it is, and builds nothing when that would neither drop a row nor leave fewer segments.
- The limit is not part of the fingerprint and changes no file. A segment above it (built when more memory was free, or read by `open`) stays until it has hidden rows and the dead rule or `mergeNow` takes it, which splits it.
- On the heap, the estimate that a permit is asked for counts all rows of the call as one graph, so for a split build it is higher than needed. A build that writes segment files asks for one segment under construction plus the heap part of the segments finished before it. Its rebuild holds one permit at a time: for one segment and its input first, and before each later segment it closes the permit and asks again with the finished segments on top; a refusal there leaves the tier as it was.

#### Sealing beside a merge

A merge can take far longer than the tail takes to fill. So that `add` does not wait for the end of a merge, the build threads of a background merge look at the tail between their inserts (every 64 rows, during the pauses of `mergeRatePerSec`, and once before they seal the merged graph). When the active tail holds half of the hard tail limit, one of those threads stops inserting, seals the tail by itself, with the three steps of a seal, and then goes on with the merge ([#216](https://github.com/humemai/tiervec/issues/216)). No thread is added, and with a host environment no task. A merge that ends before the tail reaches that size does nothing of this.

- The segment is not an input of the running merge. Until a later merge takes it, the tier can hold more segments than `maxSegments`.
- **The fold.** Such a segment is marked. When no other merge rule picks anything and two or more marked segments are there, the next merge takes all of them, more than `mergeFan` if there are more, so the segments that a long merge left behind become one right after it. With one marked segment nothing happens. The ratio, count, and dead rules come first, and under the size-ratio trigger (with `maxSegments` of 2 or more) the fold leaves the largest segment alone, as the count rule does. The fold is an ordinary background merge: it asks for a `MERGE` permit, respects the memory budget and `mergeRatePerSec`, and seals the tail beside itself when it has to. Its result is not marked, so the fold builds a row once more at most. The mark is not saved: after a reopen these segments wait for the other rules, as any segment does.
- One such seal runs at a time, so there is at most one frozen tail. The seal and the merge each publish from the current view under the write lock and replace only their own part.
- A new one starts only while the earlier ones of this merge have sealed fewer rows than the merge rebuilds. A writer that is faster than the merge therefore waits again, and the segments do not pile up without a bound.
- It belongs to the merge's hold of the work lock: the merge waits for it and forbids new ones before it leaves its build, also after a failure or an interrupt. So a checkpoint, a rebuild, `sealNow`, and `mergeNow` never overlap it, and `close` returns after both builds have stopped.
- Deletes and replaces are handled by the rules of a seal and of a merge (see Tombstones). Neither publishes a generation (a mapped tier with a directory writes segment files that no manifest names yet), so a crash loses nothing that it did not lose before.
- A seal that fails there does not fail the merge. The frozen tail stays searchable, a later seal takes it, and this merge starts no further one.
- `mergeNow` and the rebuilds do not seal beside themselves.

`add` can still wait: during `mergeNow` and `rebuildFrom`; during the parts of a merge that do not look at the tail (the graph copy of `INSERT`, and the seal of the merged graph), if the tail fills meanwhile; when writes come faster than one thread seals them; and when the limit on rows above is reached. The delay of an `add` and the search latency at the write rates measured on one laptop are in [`results/216`](https://github.com/humemai/tiervec/tree/main/results/216): in the two compaction cells, searches during the long merge were slower than without these seals.

A merge builds one graph from the valid vectors of its inputs. With `mergeMode` `INSERT` (off by default), a merge that takes the largest segment and at least one other copies the graph of the largest, deletes its hidden rows from the copy, inserts the valid vectors of the others, and seals it. It rebuilds instead when the hidden share of the largest segment is above `deadFraction`. `INSERT` is not the default: in a [study at 100,000 rows](BENCHMARKS.md#the-study-at-100000-rows) with bounds written before the first run ([#16](https://github.com/humemai/tiervec/issues/16)), it missed the search-latency bound in both cells with deletes, where p50 after ten generations was 1.09 and 1.07 times that after rebuilds. With 10% added per generation it merged in 0.07 of the time of a rebuild without deletes and 0.27 with them, and its recall held in all four cells. Over a long churn in the screen, which is a different and untimed test, the layer-0 graph of repeated insert merges came apart ([idea S6](SCREEN-IDEAS.md#s6-results), [#161](https://github.com/humemai/tiervec/issues/161)).

`INSERT` does about half the merge work, and its graph gets denser over the merges. Measured in [#283](https://github.com/humemai/tiervec/issues/283) on 1,000,000 generated rows (128 dimensions) and 100,000 DBpedia embeddings (768 dimensions), 20% churn per generation, 10 merges, 10,000 self searches per checkpoint at `ef` 10, one run each, counted and not timed: the 10 merges of `INSERT` computed 0.56 and 0.43 times the distances of `REBUILD`; each merge refilled the layer-0 lists of 0.78 and 0.79 of the live rows to about 32 entries, so the mean layer-0 degree after 10 merges was 26.31 and 28.59 against 20.80 and 24.73; and over checkpoints 6 to 10 self searches lost 153.2 and 77.6 rows per checkpoint against 83.2 and 59.0, of which a search at `ef` 100 found 512 of 766 and 387 of 388. The mean recall@10 of the 1,000 queries at `ef` 10 did not drop (0.8365 and 0.7989 against 0.8324 and 0.7885), and those searches computed 1.10 and 1.05 times the distances. Two repairs that keep the refilled lists shorter (screens S29 and S30) lost more rows than today's `INSERT`, so `INSERT` stays as it is ([results/283](https://github.com/humemai/tiervec/blob/main/results/283/README.md)).

### Bounds and threads

One worker thread runs one task at a time (a seal or a merge; a seal beside a merge is part of the merge's task). There is a cap on segments, which a long merge can exceed until the next one. No allocation proportional to `n` happens on the query path. Back pressure: when the active tail holds `hardTailFactor * max(tailLimit, smallLimit)` vectors, `add` waits for the worker, bounded to 10 s. `awaitCapacity(deadline)` is the same wait as a pre-check for `apply`: it waits for room in the tail and returns `false` at the deadline. `apply` never waits for the worker and does not look at the limit, so one batch can take the tail above it. `add` and `delete` take one write lock for a short time, and `apply` takes it once for the whole batch. Searches take no lock.

The paragraph above is the standalone tier. A tier made with a `HostEnv` (`new TieredIndex(dim, metric, config, env)`, and the `open` overloads that take one) creates no thread, pool, or timer:

| What | How it runs with a host environment |
|---|---|
| Seals and merges | One task at a time on `env.executor()`, submitted after a write when something is due. A seal by age and a retry need `env.schedule`, or a call of `maintain()` from the host's timer. A seal beside a merge runs on a thread of the merge, inside its task. |
| Parallel part of a build | `buildThreads` ranges, claimed by the calling thread and by helper tasks, so an executor with one thread is enough. |
| Permits | Every seal, merge, and rebuild asks `env.acquireBuild(kind, estimatedPeakBytes)` first and closes the permit afterwards. A refused background build waits 50 ms, then twice as long each time, up to 5 s. A seal beside a merge asks for its own `SEAL` permit while the tier holds the `MERGE` permit; a host that refuses it makes `add` wait for the merge. `sealNow`, `mergeNow`, and `rebuildFrom` throw `BuildRefusedException`. |
| Memory budget | It sets the [layout](#memory-budget-and-layout) and, without `maxSegmentRows`, the [segment size](#segment-size). A background merge waits while `bytesHeld()` plus its estimate is above `env.memoryBudgetBytes()`. A seal beside a merge starts only when `bytesHeld()` plus the estimates of both builds fit. The seal threshold becomes the smaller of `tailLimit` and about an eighth of the budget in tail rows, at least 64, and the hard tail limit follows. A call of `mergeNow` is not deferred by this check. |
| `close` | Waits up to 30 s for a build that runs. A task that has not started does nothing. |
| Health | FAILED while the executor refuses the tasks. The next task that it accepts on the same tier clears it, with no rebuild. |

The estimate is arithmetic: for each row, twice the vector (with its SQ8 code; one fp32 copy less in a build that writes segment files) plus 12 times `M` bytes of links, and 200 bytes; one block of the graph builder, which allocates its slots 1,024 at a time (about 1.5 MiB at 384 dimensions), so the last block can be almost empty; and for a rebuild 4 bytes per dimension and row more, for the vectors that `rebuildFrom` reads and holds next to the graph. Every live peak measured in [results/13](https://github.com/humemai/tiervec/tree/main/results/13) stayed at or below it, at most 0.97 of it (computed from the same runs, which measured the estimate before the block and the rebuild term; `BuildEstimateTest` checks it). The collector needs free heap above the live bytes: under G1 a build needed up to 1.75 times the old estimate free, so a host leaves about 1.75 times the estimate free ([#13](https://github.com/humemai/tiervec/issues/13)). The budget cannot shrink what the rows need in the smallest layout, and it does not hold `add` back.

## Kernels and the scalar twin

`Kernels` holds the flat-tier distance kernels: float dot and L2, int8 dot, and Hamming. Each has a Vector API version in `VKernels` and a scalar twin. The choice is made once, when `Kernels` is initialized: scalar when `-Dai.humem.tiervec.scalar=true`, scalar when `VKernels` cannot load (for example without the `jdk.incubator.vector` module), vector otherwise. `Kernels.VECTOR` says which one is in use. `IvfIndex` uses the same kernels.

On a JVM whose preferred float species has fewer than 8 lanes (128 bits: NEON on aarch64), `VKernels` has no fast form of the int8 dot, the SQ8 dots, and block16: its int8 dot is built on 256-bit species, which the JVM cannot map to NEON (138 times slower than the scalar twin in CI, [#52](https://github.com/humemai/tiervec/issues/52)), and the other three need 8 float lanes. There `Kernels` uses the 128-bit forms of `NKernels` on aarch64 (`Kernels.JVM_NARROW`) and the scalar twins on any other host (`Kernels.JVM_QUANT_SCALAR`), and `Kernels.quantReason` says which and why. If `NKernels` cannot initialize on an aarch64 JVM, the scalar twins are used, never an exception. The fp32 dot and squared L2 stay in `VKernels` on every JVM, hamming stays scalar, and a JVM with 8 or more float lanes is unchanged. `Kern.dotQ8` follows the same rule, so one run uses one SQ8 dot in the flat and in the graph tier. AVX-512 and SVE are not used.

Inside a GraalVM native image (`Kernels.IN_IMAGE`) the choice is different. `VKernels` is more than 10 times slower than scalar code there (a masked tail and a slice-based sum send the whole method through a slow path), so an image uses `NKernels` for every kernel that has a Vector API form (the fp32 dot and squared L2, the int8 dot, the SQ8 dots, and block16) when the module is present in the image, and the scalar twins otherwise. `NKernels` is the textbook form that an image compiles to SIMD code: a `static final` species, two accumulators, `fma`, `reduceLanes(ADD)`, a scalar tail, no masks. The species is chosen from `os.arch` in a static initializer, 128 bits on aarch64 and 256 bits everywhere else (a CPU with AVX-512 runs the 256-bit species), and the image builder must run that initializer, which `META-INF/native-image/ai.humem/tiervec/native-image.properties` asks for with `--initialize-at-build-time=ai.humem.tiervec.NKernels`. The initializer catches a missing module and leaves the species null, so an image built without the module still builds and `Kernels` selects the scalar twins, with the cause in `Kernels.scalarReason`. The int8, SQ8, and block16 kernels have two forms each in `NKernels`, one per species, chosen by `NKernels.WIDE`: the wide form for the 256-bit float species, and the narrow form for the 128-bit one, where the Vector API has no 32-bit byte species, so the byte vector is loaded at 64 or 128 bits and split into parts. Each form is the one that was fastest in an image on both Oracle GraalVM 25 and GraalVM CE 25.0.2, on x86-64 and arm64 Linux ([#48](https://github.com/humemai/tiervec/issues/48)). Hamming has no Vector API form and stays scalar. `Kernels.JVM_VECTOR` and `Kernels.NATIVE_VECTOR` say which holder is in use. The fixed-order sum of the JVM kernels is not used in an image: a sum in a fixed order is fast only on Oracle GraalVM, so `NKernels` takes `reduceLanes`, and its result can differ from the JVM by rounding. To build the image, give the builder `--add-modules jdk.incubator.vector -H:+VectorAPISupport` (GraalVM 25; the properties file does not set them, so a scalar image stays possible).

`Kern` holds the graph kernels: float dot, squared L2, and the dot of a float query with SQ8 codes (in an image, `NKernels.dotF8`). Its Vector API versions are in `VKern`, and its scalar twins are the scalar twins of `Kernels`. On a JVM `VKern` sums the lanes in the fixed order of `VKernels.hsum`, as the flat kernels do. It computes that order in `VKern.laneSum`, with constant shuffles and single lane reads in place of `slice`, which gives the same bits ([#169](https://github.com/humemai/tiervec/issues/169)). So a graph kernel returns the same bits for the same input in the interpreter, in C1, and in C2, and a segment that is read back is served with the score bits of the graph it was written from ([#104](https://github.com/humemai/tiervec/issues/104)). `reduceLanes(ADD)` was used there before and left the order to the JIT tier. `NKernels` still uses `reduceLanes(ADD)`, so on an aarch64 JVM the SQ8 distance that steers the graph walk (`NKernels.dotF8N`, `dotF8x4N`) can differ in the last bit between two JIT tiers. The score of a returned hit is not affected: with SQ8 it is recomputed in fp32 by `VKern`. Only a tie of two walk distances within one ulp can change which candidates a search visits. `Kern` follows `Kernels.VECTOR`, and `Kernels` initializes both holder classes inside its `try`, so one run never mixes the two modes and a failure to load either holder selects the scalar twins for every index. `GraphIndex`, `SealedGraph`, and `TieredIndex` need no incubator class in that case.

A scalar result and a vector result of the same float kernel can differ by rounding. `KernDiffTest` states the tolerance (1e-5 times the sum of the absolute terms) and compares exactly representable data bit for bit; for `NKernels` it uses 1e-4 times the sum of the absolute terms plus a floor of 1e-6, on lengths around the lane width and at 100, 128, and 770, for every form of every `NKernels` kernel, so the 128-bit forms of aarch64 are tested on an x86 host too. `NoIncubatorTest` starts a JVM without the module and builds and searches a tier in it. The graph, segment, and tier tests also run with the scalar twins, in the surefire execution `scalar-twin`.

## Tier configuration

`TieredIndex.Config` is a record. `Config.defaults()` gives the defaults below, and `with...` methods return a changed copy. Which algorithm and which codes each tier uses, the candidates for each, and a proposal for keys per tier are in [TIER-POLICY.md](TIER-POLICY.md), which changes nothing here. The constructor rejects `tailLimit < 1`, `smallLimit < 0`, `maxSegments < 1`, `mergeFan < 2`, `hardTailFactor < 2`, `buildThreads < 1`, a negative or infinite `mergeTriggerRatio`, and a `BINARY` tail quantizer.

| Knob | Default | What it does |
|---|---|---|
| `tailLimit` | 2000 | Seal when the active tail has this many vectors. |
| `tailAgeMs` | 60000 | Also seal when the oldest tail vector is older than this. 0 means never by age. |
| `smallLimit` | 1000 | Below this many live vectors no graph is ever built and every search is an exact scan. |
| `maxSegments` | 2 | Merge when the segment count exceeds this. |
| `mergeFan` | 2 | How many of the smallest segments one merge takes. |
| `deadFraction` | 0.3 | Compact (merge) a segment when this share of it is hidden. |
| `mergeRatePerSec` | 50000 | Insert rate cap of the merge builder. 0 means unlimited. |
| `hardTailFactor` | 4 | Back pressure: writers wait when the active tail holds this factor times `max(tailLimit, smallLimit)` vectors. |
| `tailQuant` | `NONE` | Tail kernel: `NONE` scans fp32, `SQ8` scans int8 codes and reranks the best 5 times `k` candidates in fp32. |
| `graph` | `GraphIndex.Params.defaults()` | Segment graph parameters: `M` 16, `efConstruction` 200, `efSearch` 200 (the search beam of a segment that keeps fp32 on the heap), `alpha` 1.0, `sq8` false, `seed` 42, `outsideDraws` 0 (off, see [The outside slot](#the-outside-slot)). |
| `compactEfSearch` | 60 | The search beam of a segment that walks on SQ8 codes (the compact layout), and the number of candidates that the tier rescores for them in fp32. A compact segment needs a shorter beam than a heap segment: the tier walks every compact segment with the whole beam and rescores the best of all of them once, so the beam of 100 that a heap segment needs cost 5.8 ms where 1.97 ms was before and failed the pace of the writes at 1,000,000 rows and 1,536 dimensions (issue #321). A search that names its `ef` uses it in every segment. |
| `buildThreads` | `max(1, min(4, cpus - 1))` | Threads of one seal or merge build. |
| `maxSegmentRows` | 0 | Optional override of the most rows of a segment that a seal, a merge, or a rebuild builds. 0 means automatic, from the dimension, the graph parameters, and the memory budget. See [Segment size](#segment-size). |
| `splitBeam` | true | When true and more than one segment is searched, segment `s` gets the beam `max(k, ceil(ef * rows(s) / rows of all searched segments))` instead of the full `ef`. A segment that walks on SQ8 codes always gets the full `ef`: its candidates go to one shared rescoring list of `ef` in fp32, so the beam costs code distances only, and a split beam lost recall (1,536 dimensions, 1,000,000 rows in 6 segments: 0.92 with the split, [#321](https://github.com/humemai/tiervec/issues/321)). |
| `mergeTriggerRatio` | 0.10 | Size-ratio merge trigger, off at 0. See below. |
| `vectorStorage` | `AUTO` | Where a segment keeps its fp32 vectors, and whether the library chooses. `AUTO` chooses fp32 on the heap or SQ8 codes with mapped fp32 from the [memory budget](#memory-budget-and-layout). `HEAP` keeps fp32 on the heap. `MAPPED` leaves it in the mapped segment file, which a tier with a directory writes at each seal, merge, and rebuild: less heap, slower fp32 distances as measured ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#mapped-vectors)). A constructor of `Config` without this component means `HEAP`. |

With `mergeTriggerRatio` X above 0, the segment with the most live rows is the big one. When the live rows of all the other segments together exceed X times the live rows of the big one, all segments are merged into one. Otherwise, if `maxSegments` is at least 2 and the count exceeds it, the count rule picks among the small segments only, so the big one is rewritten only by the ratio rule. With `maxSegments` 1 the count rule includes the big one and a merge happens at every seal. A merge into the big segment rewrites about (1 + X) / X vectors per inserted vector, on top of the small-segment merges.

Other controls on the tier: `filterScanBelow(fraction)` (default 0.02; 0 is off) is the scan-first threshold of filtered searches, applied per segment after a walk first (the tails are always scanned exactly), `sealNow()`, `mergeNow()` and `awaitIdle(timeoutMs)` run or wait for the worker (on a hosted tier `awaitIdle` only waits: it runs no maintenance on its own thread, also when the executor runs tasks on the calling thread, so the deadline stands; `awaitCapacity` may run the seal on its own thread on such a host, starts no step after its deadline, and lets a step that started finish), `search(q, k, allow, ef)` sets the beam per call, and `stats()` reports seals, merges, segment sizes, floor entries, write amplification, and a log of finished tasks.

### Configuration as a map

`Config.toMap()` writes every setting as text, and `Config.fromMap` reads it back to an equal configuration. The keys are the component names of the table above, with the graph parameters one by one: `graph.M`, `graph.efConstruction`, `graph.efSearch`, `graph.alpha`, `graph.sq8`, `graph.seed`, and `graph.outsideDraws`, plus `mergeMode` and `compactEfSearch`. A key that a map does not have takes the default of the library that reads it, so a host stores the whole result of `toMap()`. The dimension and the metric belong to the index definition and are not keys.

| Moment | Method | Unknown key | Value that cannot be used |
|---|---|---|---|
| An index is created | `Config.fromMap(map)` | refused, the message names it | refused, the message names the key |
| A stored definition is loaded | `Config.fromStoredMap(map, warning)` | reported to `warning` and ignored, so a downgrade opens | refused |
| An open index changes | `reconfigure(changes)` | refused | refused |

`reconfigure` changes `graph.efSearch`, `compactEfSearch`, and `splitBeam`, the search-time knobs. It refuses every other key whose value would change, and makes all changes of a call or none.

`Config.fingerprint(dim, metric)` returns a canonical text and its SHA-256 over what decides the data of the graphs and their files: the dimension, the metric, the id width, `graph.M`, `graph.efConstruction`, `graph.alpha`, `graph.sq8`, `graph.outsideDraws` only when it is not 0 (so the text and the SHA-256 of every configuration without the outside slot are what they were before the setting existed), and the layer 0 layout. The search-time knobs, the tail settings (the tail is not persisted), the seal and merge policy, `vectorStorage`, and `graph.seed` are not in it. The manifest records the same settings except `alpha`. `open` compares the dimension and the metric, and `M` and `efConstruction` only when the configuration holds another value than the library's default, so a changed default does not refuse an existing directory. It does not compare `sq8`: each segment file records whether it has codes, and a segment is searched as it was built. A host that wants a change of `alpha`, of `sq8`, or back to a default value to discard the persisted state compares fingerprints itself. A merge with `mergeMode` `INSERT` rebuilds when the graph it would copy was built with other graph parameters.

## Statistics

`metrics()` returns a `Map<String, Long>`. `bindMetrics(sink)` pushes the same numbers to a `MetricSink`: the sink gets each increment of a counter from then on, and each gauge once, to read when it wants. The library depends on no metrics library, and a sink that throws is ignored.

| Name | Kind | What it counts or reads |
|---|---|---|
| `tiervec.seals`, `tiervec.merges` | counter | finished seals and merges |
| `tiervec.failures` | counter | background tasks that failed |
| `tiervec.backpressureWaits` | counter | waits of writers for room in the tail |
| `tiervec.sealedVectors`, `tiervec.mergedVectors` | counter | rows that seals and merges put into graphs |
| `tiervec.bigMerges`, `tiervec.bigMergedVectors` | counter | the part of the merges that rewrote the largest segment |
| `tiervec.deferredBuilds` | counter | background builds that waited for a permit or for the memory budget (a refused call that builds on its own thread counts too) |
| `tiervec.adds` | gauge | calls of `add`, batches included |
| `tiervec.live`, `tiervec.tailSize`, `tiervec.segments`, `tiervec.bytesHeld`, `tiervec.floorEntries` | gauge | live vectors, vectors in the tails, segments, resident bytes, hidden rows in the segments (the name is from the floor map that the marks replaced) |
| `tiervec.sealMillis`, `tiervec.mergeMillis`, `tiervec.maxSealMillis`, `tiervec.maxMergeMillis` | gauge | time in seals and merges, and the longest one |
| `tiervec.mergeWriteAmpThousandths`, `tiervec.totalWriteAmpThousandths` | gauge | rows built per add, in thousandths: by merges, and by seals and merges |
| `tiervec.health` | gauge | 0 OK, 1 DEGRADED, 2 FAILED |
| `tiervec.segmentsMapped`, `tiervec.segmentsSq8` | gauge | segments whose fp32 vectors are mapped, and segments with SQ8 codes |
| `tiervec.segmentRowLimit`, `tiervec.tailLimit` | gauge | the most rows of a segment that a build which starts now may have, and the seal threshold in effect |

`health()` is DEGRADED after a seal, a merge, or a change of layout has failed three times in a row, until one of that kind works, and FAILED when the worker has ended while the tier is open.
