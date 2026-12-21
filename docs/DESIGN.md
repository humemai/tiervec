# Design

This page describes what the Rust crate in `rust/` does today. It is written from the sources. Where something is not built yet, it says so. The names are those of the crate (`rust/src`); the segment file layout is in [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md). The first releases (`0.1.x`) were a Java library, which was removed on 2026-12-17; figures below that were measured on it say so.

## The contract

Every index takes `&[f32]` vectors with an `i64` id and one of three metrics (`Metric::Cosine`, `Metric::Dot`, `Metric::L2`).

- `add`, `delete` and `search` take `&self` and may be called concurrently from many threads, and a search never fails because of a concurrent write.
- Read-your-writes: after `add(id, v)` returns, a search that starts later in any thread can return `id`. After `delete(id)` returns, a search that starts later never returns `id`.
- Ids are unique: adding an existing id replaces its vector.
- `Hit::score` is a similarity and higher is better for every metric (cosine and dot as they are, L2 as the negative squared distance).
- A search takes an optional filter (`IdFilter`, which every `Fn(i64) -> bool` is) and may return fewer than `k` hits only when fewer than `k` live vectors qualify.

## The parts

| Type | What it is |
|---|---|
| `FlatIndex` | Exact or quantized scan over every live vector. No graph. Has `serialize` and `load`. |
| `Segment` | An immutable compact graph in the form of one segment file (see [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md)). Read with `Segment::open` and searched through `SealedIndex`, `View` or a tier. The graph builder is in `rust/src/build.rs` ([GRAPH-BUILD.md](GRAPH-BUILD.md)). |
| `IvfIndex` | Standalone inverted-file index with k-means lists and a retrain that runs beside writers. Not a segment type of the tier. |
| `TieredIndex` | The tier: an exact tail in front of sealed graph segments. A tier, its tail included, can be written with `checkpoint` and read with `TieredIndex::open`. |
| `SealedIndex` | A read-only view of an index directory. It changes nothing on disk. |
| kernels (`rust/src/kernel.rs`) | The distance kernels, chosen once at run time from the CPU (see [Kernels](#kernels-and-the-portable-form)). |

### Flat index

Vectors live in slots that only grow. A slot is written once and never reused, so a reader never sees a half-written slot. A replace writes a new slot and clears the live flag of the old one, a delete clears the flag, and `compact` repacks the live rows. The vector is kept in stored form (normalized for cosine).

One `RwLock` guards the index: a search reads under the shared lock, and a write waits for the searches that are running. A search can briefly see both copies of a replaced id, and the result is de-duplicated by id. There is no background thread for compaction: call `compact_if_needed`.

Quantization is chosen per index:

- `NONE`: fp32 scan. The result equals brute force, with ties broken by the smaller id.
- `SQ8`: symmetric int8 with one scale per vector. No training, so churn cannot make it stale.
- `BINARY`: one sign bit per dimension against a per-dimension threshold, frozen after the first calibration set of live vectors. Until then searches are exact.

A quantized search scans the codes, keeps the best `rerank * k` candidates, rescores them in fp32, and returns the best `k`. Returned scores are exact fp32 scores, except in a tier created with `graph.sq8Only`, whose sealed rows score on their codes (see below).

#### Binary codes: recall by set size

The 1-bit codes of `BINARY` lose more of the order between neighbours when the vectors have few dimensions, and the loss grows with the number of rows. The study of [#73](https://github.com/humemai/tiervec/issues/73) (`quant-recall.yml`; nothing timed) measured, on the Java build, recall@10 of a flat index with binary codes, calibrated on its first 512 rows, against an exact scan, as the mean of 1,000 queries:

| Data | `rerank` | 10,000 rows | 100,000 rows | 1,000,000 rows |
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

The default `rerank` is 10. `BINARY` suits embeddings of 768 or more dimensions. On 128 dimensions, 100,000 rows need a `rerank` of about 500 for recall 0.98, and at 1,000,000 rows no `rerank` up to 1,000 reached 0.95 (0.9491 at 1,000). The fp32 vectors stay for the rerank, so the codes add 16 to 236 bytes per row. Not measured: rows that drift after the calibration, and the DBpedia sets at 1,000,000 rows.

#### SQ8 codes on the sealed graph: recall and memory

`graph.sq8` walks the graph on int8 codes and rescores its `ef` candidates in fp32. The recall and memory screen of [#72](https://github.com/humemai/tiervec/issues/72) (`quant-recall.yml`, on the Java build; one sealed graph of 100,000 rows, `M` 16, `efConstruction` 200, seeds 1 to 3, 1,000 queries, `k` 10; nothing timed) found the median recall@10 of the `sq8` graph within 0.0007 of the fp32 graph at every beam width from 20 to 400, seed, and data set. With heap vectors the codes add to the fp32 vectors instead of replacing them, so the graph holds more:

| Data | Dimensions | Sealed graph `bytes_held` per row, fp32 / sq8 | Memory per row, fp32 / sq8 | sq8 over fp32 |
|---|---:|---|---|---:|
| sift128 | 128 | 632 / 772 | 734 / 910 | 1.239 |
| dbpedia768 | 768 | 3,208 / 3,988 | 3,357 / 4,200 | 1.251 |
| dbpedia1536 | 1536 | 6,280 / 7,828 | 6,530 / 8,119 | 1.243 |

Turn `graph.sq8` on for the memory saving only together with `vectorStorage` `MAPPED` (or `AUTO`, which chooses it when the rows do not fit the memory budget), where the fp32 vectors leave memory. With in-memory fp32 vectors, `sq8` costs memory. Not measured here: speed and 1,000,000 rows. These figures are from the Java build and are to be measured again on the Rust crate (#321).

`graph.sq8Only` keeps no full-precision vector at all: a sealed row holds its SQ8 codes (`dim + 12` bytes with their three numbers) and nothing else, and no search reranks ([#562](https://github.com/humemai/tiervec/issues/562), after the screen S33 in [SCREEN-IDEAS.md](SCREEN-IDEAS.md)). It is for a host that stores every vector in its own records (ArcadeDB through the C interface, HumemDB, [#499](https://github.com/humemai/tiervec/issues/499)), so a second fp32 copy in the index is waste. It is off by default and changes nothing for an index that does not set it; it needs `graph.sq8` and excludes `graph.fp16`.

- **Set at creation.** The fp32 copy cannot be brought back from the codes, so the mode is part of the index definition: it is in the fingerprint (`;graph.sq8Only=true`, only when set), `Capability::Sq8Only` says that the library offers it, `reconfigure` refuses it, and `open` refuses a directory whose segments disagree with the configuration (`Error::Mismatch`; `open_records` builds the index again in the mode of the configuration). A host that wants the other mode creates a new index.
- **What a hit carries.** The score of a row in a sealed segment is a code score: the distance of the query to the row as the codes decode it, `base + delta * code` per component. It is not the exact fp32 score. Screen S33 measured the largest difference to the exact score at 0.0010 to 0.0012 on `dbpedia768` and `dbpedia1536`, and 0.0014 to 0.0022 on three other model families (the host's own vector is the exact one: a host that needs exact scores fetches the vector by id and rescoring is its own step). A row that is still in the tail scores exact; a hit list can mix the two, and the order between a tail row and a sealed row is by a score of either kind.
- **Host contract.** A search, a seal and a merge never ask the host for a vector: there is no fetch call and no `VectorSource`, and nothing is rescored. Recovery can: a cold hosted open reads the host's records through `RecordSource::all_live` and a replay through `live_above`, and both return vectors, as they do for every index. A merge decodes the stored rows and quantizes them again, which gives the same codes back up to the rounding of the float arithmetic (the minimum and the step of a decoded row are those of the original), so a merge does not drift the codes. A cosine row is not normalized a second time.
- **Memory.** A sealed row holds `dim + 12` bytes of codes plus the links, against `4 * dim + dim + 12` (codes beside the fp32 vector) or `4 * dim` with fp32 alone. A build still holds the fp32 vectors of its rows while it runs (`4 * dim` per row of the segment being built, as before), so the peak of a seal or a merge is that of the in-memory layout and the resting size is smaller. The mode has one layout: `vectorStorage` `MAPPED` and `AUTO` map nothing and relayout nothing, as there is no fp32 vector to map. At 768 dimensions a row holds 780 bytes of vector data, against 3,072 for fp32 alone (a quarter) and 3,852 for codes beside the fp32 vector (arithmetic; the memory of the tier is not measured yet).
- **When it holds.** S33 passed both bars on `dbpedia768` and `dbpedia1536` and did not carry over to every model family: on `gte-small` (384 dimensions) recall@10 plateaus at 0.9199 from `ef` 800 to 3,200 in all three seeds, so it never reaches 0.95, and on `mxbai-large` and `minilm` the code distances at 0.99 were 1.30 to 1.82 times those of the rescored `sq8` walk in 4 of 6 cells (the bar was 1.5). The outlier ratio `max |x_i| / rms(x)` per vector, which `scripts/outlier_ratio.py` computes, did not predict this: the highest-ratio set (`mxbai-large`, median 7.53) passed the recall bar and the lowest (`minilm`, 3.16) missed the walk bar as often. Medians of 3 to 4 are what independent Gaussian components give, and one set above 6 failed while another passed, so the ratio is a hint and not a test. The check on a user's own vectors is the recall of the codes against an exact scan on a sample: `gh workflow run quant-recall.yml -f study=sq8-only` (screen S33 on named sets) or the same comparison on a sample of the real vectors. Use the mode only after that check; the rescored default does not depend on it, because its final scores are exact.

`graph.fp16` keeps the full-precision vectors of a sealed segment as an fp16 copy instead of the fp32 copy ([#568](https://github.com/humemai/tiervec/issues/568), after the screen S34 in [SCREEN-IDEAS.md](SCREEN-IDEAS.md)): the rerank of the `ef` candidates reads the copy, the copy takes half the bytes in the file and on the heap, and it is off by default. The format is in [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#the-fp16-copy). A copy that is never mapped: it is read into heap arrays of fp16 values and a row is widened when a distance reads it, so `vectorStorage` `MAPPED` does not leave it in the file. No default changes: that needs its own measurement at the scale of the gates (#321).

### Segment graphs

A multi-layer HNSW graph, with the alpha robust prune of DiskANN (Vamana) as a parameter (`alpha = 1` is the HNSW neighbor heuristic). The crate has no mutable, concurrent graph: a tier seals its tail into a sealed graph, built by the sequential builder in `rust/src/build.rs` (several threads above 256 rows when `build_threads` is above 1, see [GRAPH-BUILD.md](GRAPH-BUILD.md)) and stored as the arrays of a segment. Searches take no lock, because a segment is immutable. With `alpha` above 1 the neighbor selection runs in two passes, as `occlude_list` of [DiskANN's code](https://github.com/microsoft/DiskANN/blob/cpp_main/src/index.cpp) does: the first keeps what the rule keeps at `alpha` 1, and only the room that is left goes to candidates that pass at the configured `alpha` ([why](SCREEN-IDEAS.md#why-alpha-12-failed), [results](SCREEN-IDEAS.md#s4-results)).

- The walk of a sealed segment asks the cache for the rows of the unvisited neighbors of a candidate before it scores the first of them (a prefetch hint: no byte is read, so the hits do not depend on it; x86-64 only). It does so only for the SQ8 codes of a segment whose codes take at least 2 MiB (`PREFETCH_MIN_CODE_BYTES`, rows times dimensions bytes). Measured at 768 dimensions on one thread of one loaded host ([results/607-small](../results/607-small), issue [#607](https://github.com/humemai/tiervec/issues/607)): the SQ8 walk was slower with it at 2,000 rows and faster from 5,000 rows (1.5x to 1.7x at 1,000,000), so the limit lies between those two cells. fp32 and fp16 walks do not prefetch: the fp32 walk was slower or undecided up to 100,000 rows and faster (1.13x, 1.23x) at 1,000,000 rows only, where the crossover lies is not measured, and fp16 was not measured. RaBitQ walks do not prefetch.
- A build adds a row's own links, then its reverse links, then updates the entry point. A row whose walk reaches no live row takes the entry point instead, as the first row of an empty graph does ([#229](https://github.com/humemai/tiervec/issues/229)).
- A delete in a build marks a row deleted. It still leads walks, and is no hit and no neighbor after `finish`, which repairs the lists that hold it.
- A replace in a tier is a new row plus a mark on the old one.

#### The outside slot

Off by default, set with `GraphParams::outside_draws` or the key `graph.outsideDraws` (0 to 64). With `n` above 0, an `add` draws `n` distinct live rows uniformly at random, and the nearest of them that the new row's layer-0 list does not hold becomes one more entry of that list, beyond the cap of `2 * M`. Pruning, reverse links, and forced links never remove that entry. `finish` keeps it while its target is live and draws again when the target is deleted or the entry is missing. The aim is to keep links between clusters, so that deletes do not cut rows off. A graph that is grown from a sealed one (`MergeMode::Insert`) gives the rows it adds the entry, and the rows it copied get one when a repair draws it. The entry is an ordinary layer-0 neighbor of a sealed graph, so the segment format records nothing and a segment file opens the same with the setting on or off. Cost: 4 bytes per row on the heap while the graph is built, 1 more distance for each of the `n` draws per insert, and one more neighbor to read per row.

It is not the default because the evidence is mixed ([S22](SCREEN-IDEAS.md#s22-results), [S23](SCREEN-IDEAS.md#s23-results), [#315](https://github.com/humemai/tiervec/issues/315)). With 8 draws, on generated clusters that hardly touch (10,000 rows, 15 turnovers) it left no row unreached where the graph without it left 6,836 to 8,523, and filtered recall@10 rose to 0.970 from 0.951, but a filtered search computed 1.186 to 1.222 times the distances of the graph without it (the bar was 1.1). On real embeddings (DBpedia, 768 dimensions, 10,000 to 100,000 rows) the graph without it lost no row either, and it cost 1.002 to 1.004 times the distances and 13 to 14 more bytes per row, with filtered recall@10 at most 0.0001 below a rebuild's. Turn it on for data whose clusters hardly touch and whose rows are deleted. Both screens counted distances and timed nothing; MergeMode.INSERT, the tier, and timings were not measured with it.
- Search is a beam search at layer 0 with a greedy descent above. Filtered-out and deleted nodes are traversed but not collected. With a filter, the walk has a visit budget of `max(50 × ef, rows / 20)` distances on layer 0. A walk that the budget stops, before its own stop rule has ended it, is replaced by an exact scan over the nodes that pass the filter, whatever it has collected: the rows that it holds can miss most of the answer when the allowed rows lie far from the query ([#209](https://github.com/humemai/tiervec/issues/209), [the S15 screen](SCREEN-IDEAS.md#s15-results)). Lucene 10.6.0 also answers with an exact search when a filtered search passes its [visit limit](https://github.com/apache/lucene/blob/releases/lucene/10.6.0/lucene/core/src/java/org/apache/lucene/search/AbstractKnnVectorQuery.java), which there is another one, the number of documents that pass. The scan comes on top of the walk and asks the predicate about every live row of the segment. A segment with rows hidden by a replace or a delete is walked like a filtered search, so the budget and the scan apply to it too.
- The layer-0 lists do not always lead to every row, for example among many copies of one vector, so a walk can run out of rows to expand with fewer than `k` hits. The exact scan then answers, with or without a filter, so a search returns fewer than `k` hits only when fewer than `k` rows qualify ([#220](https://github.com/humemai/tiervec/issues/220)). A sealed graph skips the scan when its walk has seen every row and no delete has taken a row that the walk picked; a live graph does not count what it saw and scans. A scan that loses a row that it picked to a delete runs again ([#230](https://github.com/humemai/tiervec/issues/230)). A search that returns `k` hits from its walk is not checked: nearer rows that the lists do not lead to stay missed ([#161](https://github.com/humemai/tiervec/issues/161)).
- `scan_below` (`SearchParams::scan_below`, default 0.02; 0 is off) lets a filtered search end its walk early in an exact scan when the allowed share is small. A search of a sealed graph, and so of a segment of a tier, walks first; when its walk has asked the filter more than 5 times `ef` and has not ended, it estimates the share from 256 id slots spread over the index (a fixed number of predicate calls, for filters without a count). When at most `fraction` of the sampled live slots pass, the search scans the allowed ids exactly, which costs one predicate call per live id and returns the exact top `k`; otherwise the walk goes on, as with the option off. A walk that ends within those 5 times `ef` calls takes no sample. With the option off, a scan that follows a walk comes on top of the whole visit budget. That happens whenever the allowed share is below about `ef` divided by the budget, and also at larger shares where the walk does not end within the budget; that walk is most of the cost of a filtered search at a share near 0.01 (see issues 12 and 56). The default 0.02 comes from a timed study against 0 on sealed graphs of 10,000 and 100,000 rows and a tier of 8 sealed segments, with an array lookup as the filter: no cell lost recall or time, and every cell at a share of 0.02 or less was faster ([results/12/below](../results/12/below)). That study sampled before the walk; with filters that allow exactly the rows nearest the query, where the walk ends after a few hundred filter calls, that plan was slower than 0 in both ports, and walk first removed the cost: no cell slower or lower in recall ([results/298w](../results/298w), issue 298). A filter that costs more per call moves the balance toward the walk, because the scan asks it about every live id. The exact scans of one search of a hosted tier without a context (every segment that scans, whatever the reason) run in parallel (issue 321): the walks and the plans stay on the calling thread, then the calling thread and tasks of the host's executor claim the scans, the largest segment first, and every scan fills the place in the merge that it would have filled in a sequential search, so the answer, its order and its ties do not depend on the number of threads. An executor with one thread, or without a free one, gives the sequential cost. The gauges `tiervec.searchesWithParallelScan` and `tiervec.scanJobsOnHelpers` count the searches that ran two or more scans together and the scans that a task ran.
- A filter can say how many ids it allows (`IdFilter::allowed_count`). When that count is at most `ef` (never below `k`), the search skips the walk and scans the allowed ids exactly. The count picks the plan only: `allows` decides which ids may be returned, and a count of 0 scans too, so a wrong count never gives a wrong result. A negative count means unknown and changes nothing. The threshold of `ef` has not been set from a study ([S19](SCREEN-IDEAS.md#s19-results) measured the scan against the walk) ([issue 12](https://github.com/humemai/tiervec/issues/12)). `TieredIndex::len` is the number that a host compares its count with.
- With `graph.sq8` the traversal uses int8 codes and the final candidates are rescored in fp32. Construction always uses fp32.

### IVF index

K-means centroids, one append-only list per centroid, and a search probes the nearest `nprobe` lists. Until the live count reaches `trainAt`, every search is an exact scan. Training is lazy. `needs_retrain` measures drift, list skew, and growth, and `retrain` rebuilds the model while writers continue (their changes go to a log that is replayed), then swaps the new model in. A rebuild does not hold the index lock while k-means runs. Deletes are tombstones in the lists, and `compact` rewrites a list from its live slots. There is no background thread: call `compact_if_needed` and `retrain_if_needed`.

IVF has no serialization, and it is not used by `TieredIndex`.

## The tier

`TieredIndex` is the composition. The vectors in the host's records are the source of truth. The tail, the segments, and the marks on their hidden rows are derived data that can be thrown away and rebuilt (`rebuild_from`) from raw vectors, so the code never has to make the derived state durable. `rebuild_from` swaps the rebuilt state in the way a merge does: a search that started before the swap keeps the segments of its view, with their marks.

### Exact tail

`add` puts the vector into the active tail, a flat index (fp32 or SQ8), and nowhere else: the tail holds each vector once. A seal and a checkpoint read the rows back from the slots of that index, which hold the vector as the index uses it (normalized under `COSINE`). The vector is visible to the next search in any thread before `add` returns. `delete` removes it from the tails and hides every segment copy at once. `apply` does both for a whole batch (see Batches).

### Sealed HNSW segments

When the active tail reaches `tailLimit` vectors, or its first vector is older than `tailAgeMs`, and the index holds at least `smallLimit` vectors, one worker thread seals it:

1. Freeze the tail under the write lock. A new empty tail takes over writes.
2. Build a graph from the frozen contents and write it as a segment, outside any lock, while searches and writes continue (searches scan both tails).
3. Publish the segment with one atomic swap of an immutable view that drops the frozen tail.

A vector is always in the frozen tail, in the segment, or in both for an instant, and the dedupe resolves the overlap, so it is never missing. Below `smallLimit` live vectors no graph is built at all and every search is an exact scan.

### Measured effort

The default beam of 80 is enough at 100,000 rows and too low for some data at 1,000,000 (issue #746: recall@10 0.932 at 1,000,000 rows, 768 dimensions, cosine). So a graph segment of at least 50,000 rows that walks on SQ8 codes (not RaBitQ, not fp32) measures the beam it needs when it is built, and keeps it in its footer (offset 60, [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md)). A search that names no effort walks such a segment with `max(compactEfSearch, measured beam)`; a search that names its `ef` is not changed, and a segment without a number (smaller, older file) uses `compactEfSearch` as before.

The measurement: 200 rows of the segment, chosen as a function of the segment's seed and size, are the queries. Each is walked as if it had never been added (it is marked visited before the walk and never returned), on the codes with the rescore of a real search, at the beams 80, 120, 160, 240, 320, 480 and 640 in turn. The exact top 10 of each (a scan over all rows without the query itself) is the answer. The first beam whose mean recall@10 is at least 0.98 is kept, else 640. The aim of a search is 0.95; the target is higher because the estimate is not the recall of real queries (below). For a given graph, nothing in the measurement depends on the clock or on the number of its threads, so measuring the same graph gives the same number. The graph itself can differ between parallel builds of the same rows (`GraphBuilder::add_many`).

Why 200 rows: if the 10 neighbours of every row were independent hits, a recall estimate from `n` rows would have a standard deviation of `sqrt(p (1 - p) / (10 n))`, 0.0031 at `p` 0.98 and `n` 200 (0.0044 at 100), small beside the 0.03 between the target and the aim. The 10 neighbours of one query are not independent (they are found or missed together), so this is a scale and not an upper bound, and the real spread was not measured. A larger sample does not remove the gap between stored rows and real queries, which is a difference in kind and not of noise.

Cost: with 100 rows the measurement took 0.5 to 1.9 s per segment against builds of 33 to 254 s (0.4% to 2.3%); it is in proportion to the number of rows sampled, so 200 rows cost about twice that (not measured again).

A segment that turns compact without a graph build (`relayout_now`) gets codes and is measured on the image it writes when it has no number. The image is read back without its rows and the walks rescore from the rows of the segment it was made of, so the permit counts the codes and links once more (`relayout_bytes`) and not the rows. A segment that comes back to the heap keeps its number.

The estimate is not always pessimistic. Experiment of issue #746, 9 data sets (`results/effort-746/exp.ndjson`; the table is printed by `uv run scripts/effort_table.py`): at beam 80 the estimate is above the recall of separate queries (the number of them is a column of the table) on Wikipedia embeddings with cosine (100,000 rows: 0.990 against 0.9646; 500,000 rows: 0.974 against 0.9492), and below it on the others. With a target of 0.96 the Wikipedia 500,000 row set would have kept 80 and real queries would have got 0.9492, under the aim; that is why the target is 0.98. The table was made with a sample of 100 rows and the target chosen from it afterwards, so it is not a validation of 0.98 on data that was not looked at. It was also recorded before two corrections of the leave-one-out walk (the replacement of a left-out entry point now starts the descent at a level that the replacement has, and a walk that ends with fewer than 10 hits counts as found, as a real search scans there), and before the exact scan normalized the kept rows of a cosine build as a search does. These can change a chosen beam; the experiment was not run again.

<!-- effort-table:begin -->
| data | rows | queries | metric | beam chosen | estimate at it | real recall at it | estimate minus real | real recall at 80 |
|---|---:|---:|---|---:|---:|---:|---:|---:|
| sift | 200,000 | 2,000 | l2 | 80 | 0.980 | 0.9894 | -0.009 | 0.9894 |
| sift | 1,000,000 | 2,000 | l2 | 120 | 0.980 | 0.9856 | -0.006 | 0.9707 |
| sift | 1,000,000 | 2,000 | cosine | 120 | 0.980 | 0.9860 | -0.006 | 0.9717 |
| wikipedia | 100,000 | 500 | cosine | 80 | 0.990 | 0.9646 | +0.025 | 0.9646 |
| wikipedia | 100,000 | 500 | l2 | 80 | 0.980 | 0.9828 | -0.003 | 0.9828 |
| wikipedia | 500,000 | 500 | cosine | 160 | 0.987 | 0.9778 | +0.009 | 0.9492 |
| wikipedia | 500,000 | 500 | l2 | 160 | 0.983 | 1.0000 | -0.017 | 0.9698 |
| caselaw | 200,000 | 300 | cosine | 320 | 0.986 | 0.9897 | -0.004 | 0.9730 |
| caselaw | 200,000 | 300 | l2 | 240 | 0.982 | 0.9893 | -0.007 | 0.9737 |

Lowest real recall at the chosen beam: 0.9646 (aim 0.95). Estimate above real recall: 2 of 9 data sets at beam 80.
<!-- effort-table:end -->

The deciding test of the issue (1,000,000 rows, 768 dimensions, cosine, default settings) has not been run with this change; the issue is not solved until it has.

### Atomic swap of the segment list

The segment list, the active tail, and the frozen tail live in one immutable view, together with a version: every write up to it is in the view, and none later. A seal or a merge builds its result off to the side and publishes a new view with a single atomic swap, and so does every write (see Batches). A search reads one view (`TieredIndex::view`) and answers from it alone, so a search that started before a swap still sees everything it needs. No view is tracked or released: a view lives while a search holds it, and it is freed with what only it names, such as a frozen tail after its seal and the inputs of a merge. A search writes nothing that another search reads.

### Batches

`apply(&Batch)` is the write path of a host transaction: the adds, then the deletes, under one hold of the write lock, published as one view.

Every added row and every delete takes the next number of one counter. The tails and the marks of the segments change in place, and a view says which of these changes it holds: the number of slots that each tail had when the view was made (rows added later lie beyond them), and the version (a row hidden later has a mark above it). In a tail the flat index keeps the version of every replace and delete, so that a slot retired after the version of a search is still scanned (a search at a version). In a segment a row is visible when it has no mark or a mark above the version. So a search that started before a batch answers without it, even when `apply` returned while the search ran, and a search that starts after `apply` returned sees all of it. A single `add` or `delete` is published the same way, and so is a snapshot rebuild together with the writes that it recorded. No search waits for a write or scans again, and no stream of batches can starve one ([#163](https://github.com/humemai/tiervec/issues/163)).

On the query path a search does one atomic read of the view. A segment with no row hidden at the version is walked with the plain filter, and one with hidden rows reads one array element per candidate. A tail scan reads one value per 64 slots, and looks at the versions of slots only in a chunk with a replace or delete after the version of the search. Each write allocates one view object. The marks take 8 bytes per row of a segment that has a hidden row, plus 4 to 8 bytes per hidden row, and 8 bytes per slot of a tail chunk with a replace or delete. On a tier that receives no writes, the p50 of a single-thread search was nowhere more than 3% above that of the code before the versions, and was 7% to 8% lower where segments had hidden rows ([BENCHMARKS.md](BENCHMARKS.md#the-cost-of-reading-a-version)). The cost of a view per write and the time of searches while writes run have not been measured.

### Tombstones: a mark on each hidden row

Versions come from one counter under the write lock. A replace or a delete marks every visible copy of the id in the segments with the version at which it hid it. A segment allocates its marks (one `u64` per row) when the first row is hidden, and keeps the list of its hidden rows. A mark is set once and never removed. A copy in the frozen tail, from which a seal is building a segment, is remembered by the tail and marked when the seal publishes that segment, and a merge copies the marks that were set on its inputs while it ran onto its result. A search passes over the rows that were hidden at its version inside the beam, so a vector that was deleted or replaced before it started never appears and nothing waits for a merge. A segment with no hidden row is searched with the plain filter. Because a mark belongs to a row and not to an id, an id that the host reuses after a delete is a new row, which is visible while the old copies stay hidden. `checkpoint` writes the hidden rows of every segment into the tombstone file, and `open` marks them again from those bits ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md)), so a reopened tier hides the same rows.

### Search

A search reads one view when it starts and answers from that version (see Batches). It scans the tails exactly, searches every segment, drops the rows hidden at its version, applies the filter in both, and merges by score. Duplicate ids are resolved newest source first: active tail, frozen tail, then segments. `Freshness::SealedOnly` skips the tails. It may lag (a vector added or replaced since the last seal is not in it) but never returns an id deleted before it started, a vector replaced before then, or an id that was never added.

A search can take a `SearchContext`, a trait with one method `expired()` (every `Fn() -> bool` is one) for a deadline, a cancel flag, or both. The search asks it when it starts, before each tail and each segment, and at least once every `POLL_INTERVAL` (1,024) candidates (tail scan, rerank, greedy descent, beam, exact scan of a segment). When the answer is true the search returns `Error::SearchCancelled`, and a stopped search holds nothing back. A context that asks for it (`partial_wanted`) gets in the error the best hits of the sources that were read to the end.

### Merge

When the segment count exceeds `maxSegments`, or one segment is `deadFraction` hidden, the worker rebuilds the smallest segments (or the dead one) into one segment from their valid vectors only, throttled to `mergeRatePerSec` inserts per second so the cores that serve queries are not starved, copies the marks that were set meanwhile onto the new segment, and swaps it in. A search that started before the swap goes on with the old segments and their marks. The optional size-ratio trigger (`mergeTriggerRatio`) is described with the knobs.

#### Memory budget and layout

The one setting that a host needs is the memory budget, `HostEnv::memory_budget_bytes`: the memory that this tier should stay within. It counts what the tier holds (`bytes_held`). The process holds other memory as well (the allocator, thread stacks, mapped files that are paged in), so a host that keeps the process under a limit sets the budget below that limit. The Java build, which had a garbage collector, needed a margin of 0.32 to 0.34 GiB at a heap of 4.8 GiB and 0.95 GiB at 48 GiB in the release gates of [#321](https://github.com/humemai/tiervec/issues/321); the margin of the Rust crate is to be measured in the gates of the Rust build. A tier takes the smaller of the budget and what the process limit leaves after the other tiers (`set_process_limit`, `heap_total`); without a limit, the budget is the room. Every other setting is optional.

With `vectorStorage` `AUTO`, the default, the library chooses the storage and the codes ([#325](https://github.com/humemai/tiervec/issues/325)). A segment is held in one of two layouts: fp32 in memory, or compact, that is SQ8 codes in memory and fp32 in the mapped segment file. With `graph.sq8=true` the first one has codes too. A tier takes the compact layout when its rows in fp32 in memory, with one more build and a headroom of 7/4 of its estimate above it (a factor kept from the Java build, where a garbage collector needed it), would take more than half of the memory room, and goes back to the heap only when they take three quarters of that half or less ([#321](https://github.com/humemai/tiervec/issues/321): 7,414,023 rows at 1,536 dimensions fill 97 per cent of 48 GiB in fp32). The figures below are arithmetic over rows, the dimension, and `M`; no study measured which rule is best.

| Rule | Detail |
|---|---|
| Choice | Compact when the rows of the tier at `4 * dim + 12 * M + 100` bytes each (plus `dim + 12` with `graph.sq8`), plus 7/4 of the build estimate of one segment of at most 100,000 of them, do not fit in the budget. One choice for the whole tier. |
| Way back | fp32 in memory again only when the same sum fits in three quarters of the budget, so the layout does not flap. |
| No directory | A tier cannot map before its first `checkpoint` (or an `open`), so it stays in fp32 in memory. |
| Change of layout | No graph rebuild and no reopen. The maintenance changes one segment at a time, the smallest first, before any merge, under a `BuildKind::Merge` permit that asks for the new codes or the new array. A compact segment is written to a new segment file; hidden rows move with it at the swap, and a search that runs keeps the old segment. A segment that was built before the tier had a directory is changed the same way. |
| Builds | A seal and a merge build in the layout that is chosen when they start. A rebuild chooses for each part; when it turns compact on the way, it changes the parts that it finished before it builds the next. |
| `open` | Reads every segment in the layout that the rows of the directory and the budget give, makes the codes that a file lacks, and drops codes that fp32 in memory does not use. |
| A segment file that cannot be written | The segment is kept in memory when it fits there, the failure is counted and kept in `last_error()`, and the change is tried again with a back-off. With `MAPPED` the build fails, as any failed build. |

**A budget that is too small.** When even the smallest layout (compact, or fp32 in memory without a directory) does not fit, a rebuild (the one inside `open` too) and `merge_now` return `Error::BuildRefused`, whose message names the bytes that are needed and the bytes available, and a background merge is deferred with that exception in `last_error()`. Nothing is dropped. Writes, seals (a seal frees memory: the tail holds each vector twice), searches, `checkpoint`, and the reading of a directory are never refused for memory, so a budget that is far too small can still end in an allocation failure.

**Overrides.** `vectorStorage` `HEAP` or `MAPPED` fixes the storage, with codes as `graph.sq8` says; the tier then changes no segment and refuses nothing for memory. `maxSegmentRows` fixes the segment size. `tiervec.segmentsMapped`, `tiervec.segmentsSq8`, and `tiervec.segmentRowLimit` ([Statistics](#statistics)) show what is in effect.

#### Segment size

The file format keeps the fp32 vectors of a segment as one section of at most about 2^31 floats, and the in-memory layout has the same bound (it holds them in several arrays, but the lists of the graph are single arrays):

| Dimensions | 384 | 768 | 1024 | 1536 |
|---|---:|---:|---:|---:|
| Most rows in one segment | 5,592,405 | 2,796,202 | 2,097,151 | 1,398,101 |

Below `2 * graph.M` dimensions (`2 * graph.M + 1` with `graph.outsideDraws` above 0, which adds one layer 0 link per row) the array of the layer 0 edges sets the bound instead.

The limit that the tier builds to needs no setting:

1. The memory budget is the one of [the layout](#memory-budget-and-layout): the smaller of `HostEnv::memory_budget_bytes` and what the process limit (`set_process_limit`) leaves after the other tiers.
2. The free memory is that budget minus what the segments and tail rows of the tier hold. A rebuild also subtracts the vectors that it reads.
3. The limit is the largest segment whose build estimate (`estimate_build_bytes`, from the dimension, `graph.M`, and `graph.sq8`) times 1.75, the headroom kept from the Java build, fits in the free memory, or whose estimate is at most an eighth of the budget when that is larger.
4. It is at least 100,000 rows, and never more than a segment can hold.

`maxSegmentRows` above 0 replaces steps 1 to 4 (a value above what a segment can hold counts as that). So while memory is free the limit is large and a tier merges as it did before, and the segments that are built later get smaller as the data fills the budget. With a budget of 48 GiB, default graph parameters, and fp32 at 768 dimensions, the limit is 2,796,202 rows with nothing held, 1,642,098 with 32.2 GB held, and 957,087 with the budget full.

The rule is arithmetic, for the layout that the build uses: a build that writes segment files (compact, or [mapped](SEGMENT-FORMAT.md#mapped-vectors)) holds one fp32 copy less, so its estimate and its limit follow that. No study has measured which limit is best, and the limit depends on the machine. A budget too small for the build can still fail to allocate.

The rule bounds memory and not the number of segments that a search walks. Once the live rows do not fit in one segment, that number is at most `maxSegments` plus about twice the live rows divided by the limit (below). No rule merges settled segments that are more than half full; when memory is freed, for example by a turn to the compact layout, the limit rises and the count rule merges the segments that are then at most half full. The latency gate of [#321](https://github.com/humemai/tiervec/issues/321) judges the result.

- A seal, a merge, or a rebuild whose rows do not fit in one segment builds several, in arrival order, each full but the last, one after the other under one permit, and publishes them in one swap. A search, a checkpoint, and a crash therefore see all of them or none, as with one segment.
- While the live rows of all segments fit in one segment, the merge rules above and below apply unchanged.
- Once they do not, a background merge takes only inputs whose live rows fit in one segment. The size-ratio trigger is off. The count rule counts and takes only the segments that are at most half full, so any two of them fit together, and the segment count can stay above `maxSegments`: once no merge is due, it is at most `maxSegments` plus about twice the live rows divided by the limit. A segment that is more than half full is rewritten only by the dead rule, the fold, or `merge_now`. The fold takes the smallest marked segments that fit.
- `merge_now` puts the live rows into as few segments as can hold them. It leaves a segment that has no hidden row and the limit or more rows as it is, and builds nothing when that would neither drop a row nor leave fewer segments.
- The limit is not part of the fingerprint and changes no file. A segment above it (built when more memory was free, or read by `open`) stays until it has hidden rows and the dead rule or `merge_now` takes it, which splits it.
- In memory, the estimate that a permit is asked for counts all rows of the call as one graph, so for a split build it is higher than needed. A build that writes segment files asks for one segment under construction plus the in-memory part of the segments finished before it. Its rebuild holds one permit at a time: for one segment and its input first, and before each later segment it closes the permit and asks again with the finished segments on top; a refusal there leaves the tier as it was.

#### Sealing beside a merge

A merge can take far longer than the tail takes to fill. So that `add` does not wait for the end of a merge, the build threads of a background merge look at the tail between their inserts (every 64 rows, during the pauses of `mergeRatePerSec`, and once before they seal the merged graph). When the active tail holds half of the hard tail limit, one of those threads stops inserting, seals the tail by itself, with the three steps of a seal, and then goes on with the merge ([#216](https://github.com/humemai/tiervec/issues/216)). No thread is added, and with a host environment no task. A merge that ends before the tail reaches that size does nothing of this.

- The segment is not an input of the running merge. Until a later merge takes it, the tier can hold more segments than `maxSegments`.
- **Merging the small ones beside it** ([#560](https://github.com/humemai/tiervec/issues/560)). Without a bound, a merge of 337,049 rows lets about 84 segments of 4,000 rows pile up, and a search costs more with every segment it visits (about 1.1 times the idle p99 with 2 to 4 segments, 1.6 to 1.9 times with 15 or more, in the #321 gates). So after each seal beside the merge, the same thread applies the count rule to the marked segments that are not inputs of the running merge and have at most 2 times the hard tail limit in live rows (half of the 4 times the hard tail limit that one such merge builds at most, so two of them always fit): while more than `maxSegments` of them are there, it merges the `mergeFan` smallest (fewer if they would not fit in 4 times the hard tail limit or in `maxSegmentRows`; a segment above half of either is not taken, so a full segment is never an input and every such merge lowers the count) on its one build thread. One turn builds at most 4 times the hard tail limit in rows in all, then goes back to sealing. A host with a memory budget defers it as it defers a merge: it starts only when the bytes held plus the running merge's estimate plus its own fit, throttled by `mergeRatePerSec`, and marks the result. The count of small segments sealed beside a merge is therefore at most `maxSegments` after a step, when the turn has allowance left and the host permits the work; segments that a turn could not take (its allowance is used, or the host refused or deferred the build) wait for a later turn or the fold. The sizes follow the count rule (a binary counter at `maxSegments` 2), so a row is rebuilt about log2(rows sealed beside / seal size) times, and a segment above 2 times the hard tail limit (16,000 rows at the defaults) is no longer taken, so a very long merge still leaves about its rows / 16,000 segments for the fold, about a fourth of the unbounded count. No new setting: `maxSegments`, `mergeFan` and the hard tail limit are the bound. The merge asks the host for a `BuildKind::Merge` permit (a refusal skips it until the next seal), runs under the same turn as the seals (one build at a time), and a failure ends the seals and merges beside this merge and leaves the segments as they are.
- **Worst case for a writer.** The seal and this merge share one turn, so a thread that finds the turn held goes on at once and the tail cannot be sealed while a merge beside runs. A writer waits only when the active tail reaches the hard tail limit meanwhile: after a seal the tail is nearly empty, so it has the whole hard tail limit of room (4 times `tailLimit`, 8,000 rows at the defaults) for as long as one merge beside runs, at most 4 times the hard tail limit in rows (32,000) on one thread, and then waits for that merge to end and for one seal. Before, the room was half of the limit and the wait one seal. A write rate above the hard tail limit per merge beside still waits, and a merge beside a very long merge is the longest such step; the cost against the pile-up is to be measured by the #321 gate rerun, not by this change.
- **The fold.** Such a segment is marked. When no other merge rule picks anything and two or more marked segments are there, the next merge takes all of them, more than `mergeFan` if there are more, so the segments that a long merge left behind become one right after it. With one marked segment nothing happens. The ratio, count, and dead rules come first, and under the size-ratio trigger (with `maxSegments` of 2 or more) the fold leaves the largest segment alone, as the count rule does. The fold is an ordinary background merge: it asks for a `BuildKind::Merge` permit, respects the memory budget and `mergeRatePerSec`, and seals the tail beside itself when it has to. Its result is not marked, so the fold builds a row once more at most. The mark is not saved: after a reopen these segments wait for the other rules, as any segment does.
- One such seal runs at a time, so there is at most one frozen tail. The seal and the merge each publish from the current view under the write lock and replace only their own part.
- A new one starts only while the earlier ones of this merge have sealed fewer rows than the merge rebuilds. A writer that is faster than the merge therefore waits again, and the segments do not pile up without a bound.
- It belongs to the merge's hold of the work lock: the merge waits for it and forbids new ones before it leaves its build, also after a failure or an interrupt. So a checkpoint, a rebuild, `seal_now`, and `merge_now` never overlap it, and `close` returns after both builds have stopped.
- Deletes and replaces are handled by the rules of a seal and of a merge (see Tombstones). Neither publishes a generation (a mapped tier with a directory writes segment files that no manifest names yet), so a crash loses nothing that it did not lose before.
- A seal that fails there does not fail the merge. The frozen tail stays searchable, a later seal takes it, and this merge starts no further one.
- `merge_now` and the rebuilds do not seal beside themselves.

`add` can still wait: during `merge_now` and `rebuild_from`; during the parts of a merge that do not look at the tail (the graph copy of an `Insert` merge, and the seal of the merged graph), if the tail fills meanwhile; when writes come faster than one thread seals them; and when the limit on rows above is reached. The delay of an `add` and the search latency at the write rates measured on one laptop are in [`results/216`](https://github.com/humemai/tiervec/tree/main/results/216): in the two compaction cells, searches during the long merge were slower than without these seals.

A merge builds one graph from the valid vectors of its inputs. With `mergeMode` `INSERT` (off by default), a merge that takes the largest segment and at least one other copies the graph of the largest, deletes its hidden rows from the copy, inserts the valid vectors of the others, and seals it. It rebuilds instead when the hidden share of the largest segment is above `deadFraction`. `MergeMode::Insert` is not the default: in a [study at 100,000 rows](BENCHMARKS.md#the-study-at-100000-rows) with bounds written before the first run ([#16](https://github.com/humemai/tiervec/issues/16)), it missed the search-latency bound in both cells with deletes, where p50 after ten generations was 1.09 and 1.07 times that after rebuilds. With 10% added per generation it merged in 0.07 of the time of a rebuild without deletes and 0.27 with them, and its recall held in all four cells. Over a long churn in the screen, which is a different and untimed test, the layer-0 graph of repeated insert merges came apart ([idea S6](SCREEN-IDEAS.md#s6-results), [#161](https://github.com/humemai/tiervec/issues/161)).

`MergeMode::Insert` does about half the merge work, and its graph gets denser over the merges. Measured in [#283](https://github.com/humemai/tiervec/issues/283) on 1,000,000 generated rows (128 dimensions) and 100,000 DBpedia embeddings (768 dimensions), 20% churn per generation, 10 merges, 10,000 self searches per checkpoint at `ef` 10, one run each, counted and not timed: the 10 merges of `MergeMode::Insert` computed 0.56 and 0.43 times the distances of `REBUILD`; each merge refilled the layer-0 lists of 0.78 and 0.79 of the live rows to about 32 entries, so the mean layer-0 degree after 10 merges was 26.31 and 28.59 against 20.80 and 24.73; and over checkpoints 6 to 10 self searches lost 153.2 and 77.6 rows per checkpoint against 83.2 and 59.0, of which a search at `ef` 100 found 512 of 766 and 387 of 388. The mean recall@10 of the 1,000 queries at `ef` 10 did not drop (0.8365 and 0.7989 against 0.8324 and 0.7885), and those searches computed 1.10 and 1.05 times the distances. Two repairs that keep the refilled lists shorter (screens S29 and S30) lost more rows than today's `MergeMode::Insert`, so `MergeMode::Insert` stays as it is ([results/283](https://github.com/humemai/tiervec/blob/main/results/283/README.md)).

### Bounds and threads

One worker thread runs one task at a time (a seal or a merge; a seal beside a merge is part of the merge's task). There is a cap on segments, which a long merge can exceed until the next one. No allocation proportional to `n` happens on the query path. Back pressure: when the active tail holds `hardTailFactor * max(tailLimit, smallLimit)` vectors, `add` waits for the worker, bounded to 10 s. `await_capacity(timeout)` is the same wait as a pre-check for `apply`: it waits for room in the tail and returns `false` at the deadline. `apply` never waits for the worker and does not look at the limit, so one batch can take the tail above it. `add` and `delete` take one write lock for a short time, and `apply` takes it once for the whole batch. Searches take no lock.

The paragraph above is the standalone tier (`TieredIndex::create`; `spawn_merge_worker` starts a worker thread, and `maintain` runs the due work on the calling thread). A tier made with a `HostEnv` (`create_in`, `open_in`, and the `_with` forms) creates no thread, pool, or timer:

| What | How it runs with a host environment |
|---|---|
| Seals and merges | One task at a time through `env.spawn` (or `try_spawn`), submitted after a write when something is due. A seal by age and a retry need `env.schedule`, or a call of `maintain()` from the host's timer. A seal beside a merge runs on a thread of the merge, inside its task. |
| Parallel part of a build | `buildThreads` ranges, claimed by the calling thread and by helper tasks, so an executor with one thread is enough. |
| Permits | Every seal, merge, and rebuild asks `env.acquire_build(kind, estimated_peak_bytes)` first and drops the `Permit` afterwards. A refused background build waits 50 ms, then twice as long each time, up to 5 s. A seal beside a merge asks for its own `BuildKind::Seal` permit while the tier holds the `Merge` permit; a host that refuses it makes `add` wait for the merge. `seal_now`, `merge_now`, and `rebuild_from` return `Error::BuildRefused`. |
| Memory budget | It sets the [layout](#memory-budget-and-layout) and, without `maxSegmentRows`, the [segment size](#segment-size). A background merge waits while `bytes_held()` plus its estimate is above `env.memory_budget_bytes()`. A seal beside a merge starts only when `bytes_held()` plus the estimates of both builds fit. The seal threshold becomes the smaller of `tailLimit` and about an eighth of the budget in tail rows, at least 64, and the hard tail limit follows. A call of `merge_now` is not deferred by this check. |
| `close` | Waits up to 30 s for a build that runs. A task that has not started does nothing. |
| Health | `Health::Failed` while the executor refuses the tasks. The next task that it accepts on the same tier clears it, with no rebuild. |

The estimate is arithmetic: for each row, twice the vector (with its SQ8 code; one fp32 copy less in a build that writes segment files) plus 12 times `M` bytes of links, and 200 bytes; one block of the graph builder, which allocates its slots 1,024 at a time (about 1.5 MiB at 384 dimensions), so the last block can be almost empty; and for a rebuild 4 bytes per dimension and row more, for the vectors that `rebuild_from` reads and holds next to the graph. Every live peak measured in [results/13](https://github.com/humemai/tiervec/tree/main/results/13) stayed at or below it, at most 0.97 of it (computed from the same runs, which measured the estimate before the block and the rebuild term). The figure of free memory that a build needed beside the live bytes was measured on the Java build (a garbage collector wanted about 1.75 times the estimate); the Rust crate has no collector, and the figure is to be measured again ([#13](https://github.com/humemai/tiervec/issues/13)). The budget cannot shrink what the rows need in the smallest layout, and it does not hold `add` back.

## Kernels and the portable form

`rust/src/kernel.rs` holds the distance kernels: fp32 dot and squared L2, the SQ8 dots, the int8 dot, and Hamming. A float score depends on the order in which the terms are added, so each kernel adds in one fixed order. With `L` lanes, two accumulators of `L` lanes take `2 * L` elements per step, then the first one takes `L` per step; the two are added lane by lane; the upper half of the lanes is added to the lower half until one lane is left; the rest of the elements is added one by one, without a fused multiply-add. `SumOrder` names the order (`Scalar`, `Lanes4`, `Lanes8`, `Lanes16`), and a SIMD form and the portable form of the same order return the same bits. The segment files and the [conformance set](CONFORMANCE.md) were written with these orders, so a score read from a file matches the one that wrote it.

The SIMD form is chosen at run time from the CPU features (`is_x86_feature_detected!` on x86-64, `is_aarch64_feature_detected!` on aarch64): AVX2 with FMA on x86-64 and NEON on aarch64, and the portable form when neither is present. No build is tied to one CPU. AVX-512 and SVE are not used ([#52](https://github.com/humemai/tiervec/issues/52)); the 16-lane order runs on 256-bit registers. The kernels for the int8 dot with AVX-VNNI and Arm `sdot`, and F16C for the fp16 copy, are in [#642](https://github.com/humemai/tiervec/issues/642) and [#650](https://github.com/humemai/tiervec/pull/650); see [QUANTIZATION.md](QUANTIZATION.md).

The graph reads an fp16 copy for construction ([#642](https://github.com/humemai/tiervec/issues/642)): the widening of an fp16 value to fp32 is exact for every half value, and the dot and the sum of squares sum their lanes in the fixed order above.

The tests compare a SIMD form with the portable form (`rust/src/kernel.rs` and the conformance set), and the crate builds and runs with the portable forms only.

## Tier configuration

`Config` is a struct with public fields (snake_case, for example `tail_limit`). `Config::defaults()` gives the defaults below. The knob names in the table are the text keys of `to_map` and `from_map` (camelCase), which are also the keys that a host stores. Which algorithm and which codes each tier uses, the candidates for each, and a proposal for keys per tier are in [TIER-POLICY.md](TIER-POLICY.md), which changes nothing here. `Config::validate` rejects `tailLimit < 1`, `maxSegments < 1`, `mergeFan < 2`, `hardTailFactor < 2`, `buildThreads < 1`, a negative or infinite `mergeTriggerRatio`, and and a `Binary` tail quantizer.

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
| `graph` | `GraphParams::defaults()` | Segment graph parameters: `M` 16, `efConstruction` 200, `efSearch` 200 (the search beam of a segment that keeps fp32 in memory), `alpha` 1.0, `sq8` false, `seed` 42, `outsideDraws` 0 (off, see [The outside slot](#the-outside-slot)). |
| `compactEfSearch` | 80 | The search beam of a segment that walks on SQ8 codes (the compact layout), and the least number of candidates that the tier rescores for them in fp32 (the list is as long as the widest beam of any segment, a measured one included). A compact segment needs a shorter beam than an in-memory fp32 segment: the tier walks every compact segment with the whole beam and rescores the best of all of them once, so the beam of 100 that a heap segment needs cost 5.8 ms where 1.97 ms was before and failed the pace of the writes at 1,000,000 rows and 1,536 dimensions (issue #321). A segment of at least 50,000 rows measures the beam it needs when it is built, and a search that names none uses the larger of this number and that one (see "Measured effort"). It is 80 since issue #736 (see the changelog; it was 70 since issue #627, and 60 before it): at 10,000,000 rows and 768 dimensions the gate's recall after the load sat on the bar at 60 (0.9499 to 0.9521 over three runs). A search that names its `ef` uses it in every segment. |
| `buildThreads` | `max(1, min(4, cpus - 1))` | Threads of one seal or merge build. |
| `maxSegmentRows` | 0 | Optional override of the most rows of a segment that a seal, a merge, or a rebuild builds. 0 means automatic, from the dimension, the graph parameters, and the memory budget. See [Segment size](#segment-size). |
| `splitBeam` | true | When true and more than one segment is searched, segment `s` gets the beam `max(k, ceil(ef * rows(s) / rows of all searched segments))` instead of the full `ef`. A segment that walks on SQ8 codes always gets the full `ef`: its candidates go to one shared rescoring list of `ef` in fp32, so the beam costs code distances only, and a split beam lost recall (1,536 dimensions, 1,000,000 rows in 6 segments: 0.92 with the split, [#321](https://github.com/humemai/tiervec/issues/321)). |
| `mergeTriggerRatio` | 0.10 | Size-ratio merge trigger, off at 0. See below. |
| `vectorStorage` | `AUTO` | Where a segment keeps its fp32 vectors, and whether the library chooses. `AUTO` chooses fp32 in memory or SQ8 codes with mapped fp32 from the [memory budget](#memory-budget-and-layout). `HEAP` keeps fp32 in memory. `MAPPED` leaves it in the mapped segment file, which a tier with a directory writes at each seal, merge, and rebuild: less heap, slower fp32 distances as measured ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#mapped-vectors)). |

With `mergeTriggerRatio` X above 0, the segment with the most live rows is the big one. When the live rows of all the other segments together exceed X times the live rows of the big one, all segments are merged into one. Otherwise, if `maxSegments` is at least 2 and the count exceeds it, the count rule picks among the small segments only, so the big one is rewritten only by the ratio rule. With `maxSegments` 1 the count rule includes the big one and a merge happens at every seal. A merge into the big segment rewrites about (1 + X) / X vectors per inserted vector, on top of the small-segment merges.

Other controls on the tier: `scan_below` (`SearchParams::scan_below`, default 0.02; 0 is off) is the scan-first threshold of filtered searches, applied per segment after a walk first (the tails are always scanned exactly), `sealNow()`, `mergeNow()` and `awaitIdle(timeoutMs)` run or wait for the worker (on a hosted tier `await_idle` only waits: it runs no maintenance on its own thread, also when the executor runs tasks on the calling thread, so the deadline stands; `await_capacity` may run the seal on its own thread on such a host, starts no step after its deadline, and lets a step that started finish), `search(q, k, allow, ef)` sets the beam per call, and `stats()` reports seals, merges, segment sizes, floor entries, write amplification, and a log of finished tasks.

### Configuration as a map

`Config::to_map` writes every setting as text, and `Config::from_map` reads it back to an equal configuration. The keys are the component names of the table above, with the graph parameters one by one: `graph.M`, `graph.efConstruction`, `graph.efSearch`, `graph.alpha`, `graph.sq8`, `graph.seed`, `graph.outsideDraws`, `graph.fp16`, `graph.sq8Only`, and `graph.codes` (`none`, `rabitq1`, `rabitq2` or `rabitq4`, [#74](https://github.com/humemai/tiervec/issues/74)), plus `mergeMode` and `compactEfSearch`. A key that a map does not have takes the default of the library that reads it, so a host stores the whole result of `to_map`. The dimension and the metric belong to the index definition and are not keys.

| Moment | Method | Unknown key | Value that cannot be used |
|---|---|---|---|
| An index is created | `Config::from_map` | refused, the message names it | refused, the message names the key |
| A stored definition is loaded | `Config::from_stored_map` | reported to `warning` and ignored, so a downgrade opens | refused |
| An open index changes | `reconfigure` | refused | refused |

`reconfigure` changes `graph.efSearch`, `compactEfSearch`, and `splitBeam`, the search-time knobs. It refuses every other key whose value would change, and makes all changes of a call or none.

`Config::fingerprint(dim, metric)` returns a canonical text and its SHA-256 over what decides the data of the graphs and their files: the dimension, the metric, the id width, `graph.M`, `graph.efConstruction`, `graph.alpha`, `graph.sq8`, `graph.outsideDraws` only when it is not 0, `graph.fp16` only when it is true, `graph.sq8Only` only when it is true, and `graph.codes` only when it is not `none` (so the text and the SHA-256 of every configuration without the outside slot, the fp16 copy, the codes-only mode and the RaBitQ codes are what they were before those settings existed), and the layer 0 layout. The search-time knobs, the tail settings (the tail is not persisted), the seal and merge policy, `vectorStorage`, and `graph.seed` are not in it. The manifest records the same settings except `alpha`. `open` compares the dimension and the metric, and `M` and `efConstruction` only when the configuration holds another value than the library's default, so a changed default does not refuse an existing directory. It does not compare `sq8`: each segment file records whether it has codes, and a segment is searched as it was built. A host that wants a change of `alpha`, of `sq8`, or back to a default value to discard the persisted state compares fingerprints itself. A merge with `mergeMode` `INSERT` rebuilds when the graph it would copy was built with other graph parameters.

## Statistics

`metrics()` returns a list of names and `u64` values. `bind_metrics(sink)` pushes the same numbers to a `MetricSink`: the sink gets each increment of a counter from then on, and each gauge once, to read when it wants. The library depends on no metrics library.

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

`health()` is `Degraded` after a seal, a merge, or a change of layout has failed three times in a row, until one of that kind works, and `Failed` when the worker has ended while the tier is open.
