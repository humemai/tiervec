# Benchmarks

This page records the benchmark harness of the Java implementation, says what exists for the Rust crate, and holds [one timed comparison of the Rust core with FAISS](#timed-comparison-with-faiss-hnsw-rust-2026-12-22). The Java implementation was removed on 2026-12-17; its last state, with the harness (`Bench`, `PacedWrites`, `MergeGenerations`, `ScaleGate`, `SmallMemoryGate`, the JVector and Lucene arms) and the workflows that ran it, is the branch `java-final`. Every result file under `results/` that names the JDK, a Java class or a `.java` file was written by that harness. The result files stay in the repository as the record, and so does the description of the harness below. The commands that started the Java harness are gone from this page, because the code they ran is no longer on `main`.

## What exists for Rust

| What | Where | Notes |
|---|---|---|
| Crate tests, including crash, model, loom, shuttle and miri tests | `rust/tests/`, run by `.github/workflows/rust.yml` | Correctness, not timing |
| Conformance set: golden index directories and the answers Java gave | `conformance/`, [CONFORMANCE.md](CONFORMANCE.md) | Rust passes every case that is not listed in `conformance/rust-expected-fail.tsv` |
| Filter study driver | `rust/examples/scan_below.rs` | Times `scan_below` on the graphs of an earlier Java study ([results/280](../results/280/README.md)) |
| Resting-memory driver of the SQLite adapter | `rust/examples/mem164.rs` | Prints `STAGE` lines; no clock ([#164](https://github.com/humemai/tiervec/issues/164)) |
| Quantization recall studies | `.github/workflows/quant-recall.yml`, `.github/scripts/quant-recall-summary.py` | By hand. The study `build` runs the Rust build; the other studies still start the Java program and wait for their port to Rust |
| Shared vector manifest and downloader | `bench/vectors/vectors.py` | The data of the release gates ([#338](https://github.com/humemai/tiervec/issues/338)) |
| Comparison with SQLite vec1 | `bench/vec1/` | A Rust harness ([README](../bench/vec1/README.md)) |
| Churn study kit | `research/632-churn/` | [#632](https://github.com/humemai/tiervec/issues/632) |
| Release gate kit | `research/321-release-gates/` | The gates are to be run on the Rust build ([#321](https://github.com/humemai/tiervec/issues/321)) |

There is no Rust port yet of the static recall and latency harness, the write-stream programs, the release gate programs or the small-memory gates. Each one is to be ported before a claim that rests on it is made for the Rust build: the gates under [#321](https://github.com/humemai/tiervec/issues/321), the churn comparison under [#632](https://github.com/humemai/tiervec/issues/632). Until then the recall, latency, and memory figures of the Java harness, from its section on, describe the Java implementation and say nothing about Rust.

## Timed comparison with FAISS HNSW (Rust, 2026-12-22)

Search and build before and after the four-row kernels of [PR #760](https://github.com/humemai/tiervec/pull/760), beside FAISS HNSW ([#722](https://github.com/humemai/tiervec/issues/722)). The source of every figure is [this comment](https://github.com/humemai/tiervec/issues/722#issuecomment-7949093316). The kit (`tiervec-722-score-in-fours-20261222`) and its result files are not in this repository. Before is commit `3da70583`, and after is `ccf6be56`, the head of #760.

Cohere Wikipedia, 768 dimensions, inner product, M 16, efConstruction 200, 4 build threads, one search thread, on an Intel Core Ultra 7 265. The ratio is to tiervec before #760 in the same round (below 1 is faster), median with the lowest and highest round in brackets.

**100,000 rows, 5 rounds**

| | search, ef 40, us | recall@10 | search, ef 120, us | recall@10 | build, s |
|---|---:|---:|---:|---:|---:|
| tiervec before #760 | 231.9 | 0.8638 | 562.5 | 0.9628 | 20.2 |
| tiervec with #760 | 155.1 (0.67, 0.62 to 0.72) | 0.8650 | 381.7 (0.68, 0.64 to 0.72) | 0.9625 | 17.2 (0.85, 0.81 to 0.89) |
| FAISS HNSW 1.16.1 | 152.6 (0.64, 0.62 to 0.73) | 0.8646 | 371.2 (0.66, 0.63 to 0.69) | 0.9617 | 18.7 (0.93, 0.91 to 0.96) |

**1,000,000 rows, 3 rounds**

| | search, ef 40, us | recall@10 | search, ef 120, us | recall@10 | build, s |
|---|---:|---:|---:|---:|---:|
| tiervec before #760 | 303.4 | 0.8524 | 778.0 | 0.9465 | 327.8 |
| tiervec with #760 | 183.9 (0.63, 0.60 to 0.64) | 0.8522 | 447.9 (0.64, 0.57 to 0.66) | 0.9459 | 259.7 (0.79, 0.79 to 1.04) |
| FAISS HNSW 1.16.1 | 193.4 (0.62, 0.58 to 0.64) | 0.8485 | 479.1 (0.62, 0.60 to 0.62) | 0.9447 | 273.2 (0.83, 0.82 to 0.85) |

The limits of this result:

- It is one machine and one data set, at two search efforts (40 and 120) and at 100,000 and 1,000,000 rows.
- Recall 0.99 and the 1,536-dimension data set are not measured, so [#722](https://github.com/humemai/tiervec/issues/722) stays open.
- The effort was fixed, so the recalls of tiervec and FAISS differ slightly.
- The host ran other jobs on its other cores.
- Before and after give the same hits bit for bit when built with one thread. With 4 threads, every build makes a slightly different graph.
- It compares the standalone core, not the SQLite adapter, and says nothing about other libraries.

## The Java harness (state at `java-final`)

The harness was `java/src/bench/java/ai/humem/tiervec/Bench.java`. It built a `TieredIndex` from seeded data, compared every answer with an exact scan that it computed itself, and wrote one result file that names the machine, the JDK and the commit. It measured one question set: recall and latency of the tier at a size, unfiltered and filtered, and what happens when writers and searchers run at once. [Issue #12](https://github.com/humemai/tiervec/issues/12) (the range of allowed shares where an exact scan beats the graph walk) is the first user.

The vectors are generated by default. Two options replace parts of that: [`--data`](#real-data) reads a real embedding set that a script prepared, and [`--engine jvector`](#the-jvector-arm) builds and searches the same data with JVector at the same `M` and `efConstruction`, so that the two result files can be read line by line ([issue #108](https://github.com/humemai/tiervec/issues/108)). Without these two options a run is the run it was before they existed.

Numbers from the harness are directional unless a study states its claim, its arms, its number of runs and its bound before it runs (see "How to read measurements" in [ROADMAP.md](ROADMAP.md#how-to-read-measurements)). One run is one sample. A result file says what the run did on one machine, not what the library does on every machine.

## Run it (the Java harness, removed)

Maven does not compile the harness, as with `java/src/smoke`. Compile it with the library sources, and run it with the Vector API module (the module is optional for the library, but a result without it is a different measurement, and the file records which one ran):

```text
(the command ran the Java harness at java-final; it is not on main)
```

With no options this is the 1,000,000-vector run: dimension 768, cosine, `k` = 10, `ef` = 100, 200 queries with 5 timed passes, allowed shares 0.5, 0.1, 0.01 and 0.001 each with `filterScanBelow` off and on, then 10 minutes of concurrent writers and searchers. Every option is a `--key value` pair, and the list with the defaults is the method `Bench.defaults()`. The ones that matter most:

| Option | Default | Meaning |
|---|---|---|
| `--n`, `--dim`, `--k`, `--ef` | 1000000, 768, 10, 100 | Vectors, dimension, answers per query, beam width of a segment search |
| `--seed` | 42 | Seed of the data, the queries and the filter. The same seed gives the same vectors on every JVM (the `DATA` line has a checksum) |
| `--ef-sweep` | `20,50,200,400` | Extra unfiltered cells at these beam widths, a recall curve like the one of `GraphTest bench`. The recall floors do not apply to them |
| `--queries`, `--reps` | 200, 5 | Distinct queries, and timed passes over them per cell (after one warm-up pass that also measures recall) |
| `--shares` | `0.5,0.1,0.01,0.001` | Allowed shares of the filtered cells |
| `--scan-below` | `0,1` | `filterScanBelow` values of the filtered cells. 0 is off (the walk, with its fallback to a scan). 1 scans first at every share |
| `--walk-first` | 0 | 0: a threshold above 0 takes the sample before the walk, the plan of every result on this page. 1: the segments walk first and sample only when the walk has not ended within 5 times `ef` filter calls, the library's default since [#298](https://github.com/humemai/tiervec/issues/298) |
| `--tail-limit`, `--small-limit`, `--max-segments`, `--merge-fan`, `--build-threads` | the library defaults | The tier configuration. `--build-threads 0` keeps the default of `TieredIndex.Config` |
| `--load` | `add` | `add` calls `TieredIndex.add` n times and waits until no seal or merge is due. `rebuild` makes one `rebuildFrom` |
| `--settle` | `none` | `merge` calls `mergeNow()` after the build, so the searches run on one segment |
| `--conc-seconds` | 600 | Length of the concurrent phase. 0 skips it |
| `--writers`, `--searchers` | 2, 2 | Threads of the concurrent phase. There is one more thread that deletes |
| `--write-rate`, `--delete-rate` | 500, 100 | Adds and deletes per second over all threads. 0 for adds is unthrottled |
| `--min-recall`, `--min-scan-recall` | 0, 0 | Recall floors. With 0 the harness reports and does not fail on recall. The CI smoke sets both |
| `--host-label` | the host name | The name of the machine in the file. The file is meant to be committed to a public repository, so give a label that says what the machine is and not who owns it |
| `--out` | none | The result file. The same lines go to standard output |
| `--data` | none | A directory that `scripts/prep_real_dataset.py` wrote (or the path of a file in it): the vectors, the queries and the exact answers come from the files. See [Real data](#real-data) |
| `--engine` | `tiervec` | `tiervec`, or `jvector`, the comparison arm. See [The JVector arm](#the-jvector-arm) |
| `--jvector-alpha`, `--jvector-overflow` | 1.2, 1.2 | JVector only: the pruning `alpha` and the neighbor overflow while building. They are the values of the JVector tutorial, and they have no tier counterpart in the same form (the tier uses `alpha` 1.0) |
| `--quant` | `none` | `none` is float32. With the tier, `sq8` builds the segment graphs with SQ8 codes (the walk uses the codes, and the `ef` candidates are scored again in float32). With JVector, `int8` builds and walks the graph on int8 vectors, see [The JVector arm](#the-jvector-arm) |
| `--targets`, `--ef-grid` | none, 33 widths from 10 to 1000 | Recall targets such as `0.95,0.99`, and the beam widths to try. See [Latency at matched recall](#latency-at-matched-recall) |
| `--disk` | none | An empty or new directory. The index is written there after the searches (the tier: `sealNow` and `checkpoint`; JVector: one graph file) and the `DISK` line gives the file sizes |
| `--props` | 0 | The tier only, with `--conc-seconds 0`: this many new ids and this many reused ids in the [checks of the writes](#checks-of-the-writes) |

## Latency at matched recall

This compares two indexes at the same recall and not at the same beam width. With `--targets`, after the `SEARCH` cells and for each search mode, the harness tries the beam widths of `--ef-grid` from the smallest until the highest target is reached (`MATCH-SWEEP`, one pass over the queries each). For each target it times the first width that reaches it and the width before it (`MATCH-TIMED`: one warm-up pass, then `--reps` timed passes), and interpolates p50, p99 and the mean linearly in recall between the two (`MATCHED`). `status=floor` says that the smallest width of the grid reached the target already, so the latency is the one of that width. `status=unreached` says that no width of the grid reached it. The queries per second of a `MATCHED` line are those of one search thread.

## Checks of the writes

`--props N` checks what the tier promises to a host and a static comparison does not show. It adds N new vectors and searches for each one at once; then it deletes N ids of the build, searches, adds each id again with another vector and searches for both the new and the old vector; then it seals the tail, waits until the tier is idle and repeats the searches. The run fails when a written vector is not in the answer of the next search, when a deleted id is returned, when an id answers with the score of its old vector, or when the live count is wrong. The `PROPS` line has these counts, and also how often the written vector was the first hit, which after sealing depends on the graph walk and is not a check.

The exit code is 0 when every check passed, 1 when a check failed (see "Checks" below), and 2 for a wrong option or a wrong combination of options.

Memory, as an estimate that no run has confirmed yet: the harness holds the vectors (n times dimension times 4 bytes, 3.1 GB at the default), the tier holds its own copy of every vector, and a merge builds a new segment while it still holds the old ones. Allow about 10 GB of heap at 1,000,000 vectors of dimension 768 and give the JVM `-Xmx14g`. The `MEMORY` lines of a result file give what the run used.

## The data

- **Vectors.** A Gaussian mixture on the unit sphere: `--clusters` (100) unit centroids drawn from the seed, and the vector of an id is `normalize(centroid + sigma * noise)` with `--sigma` 0.4 (the generator `GraphT.Gen` of the tests, which `GraphTest bench` also uses). The cluster of an id and the noise are a function of the seed and the id only, and the Gaussian uses `StrictMath`, so the data does not depend on the machine.
- **Queries.** `--queries` vectors of the same distribution, with ids that are not in the index (from 2^50 up). They are not inserted.
- **Filter.** An id is allowed when a hash of the id and the seed, as a number in [0, 1), is below the share. The allowed sets of the shares are nested (the set of 0.01 is inside the set of 0.1), and the filter does not depend on the vector. A filter that is correlated with the vectors, such as one tenant per cluster, behaves differently and is not measured here.
- **Metric.** Cosine. The vectors have unit length, so the exact scan uses the dot product.

## The exact scan and recall

The harness computes the exact top `k` of every query with its own scalar dot product, in one pass over the vectors on all available cores. It does not use a kernel of the library, so a wrong kernel cannot hide behind itself. It does that for the unfiltered query and for every share. Recall@k of a query is the share of the exact ids that the answer contains (the truth is the allowed set when the query has a filter). The `SEARCH` line has the mean over the queries and the minimum. A tie at the boundary of the top `k` can swap one id, so recall of exactly 1 is not expected from an exact path: the score of an answer is compared with the exact score instead (`maxScoreError`).

The first pass over the queries in a cell is the warm-up and measures recall. The next `--reps` passes are timed, one search at a time on one thread, and give p50, p99, p99.9, mean, maximum and operations per second. A cell with `scanFirst=true` runs the exact scan of the allowed ids in every segment (the plan of [DESIGN.md](DESIGN.md#segment-graphs)).

## Real data

`--data DIR` replaces the generated vectors, queries and exact answers with the files of a real embedding set. The set it was written for is the DBpedia entities set with OpenAI embeddings (`text-embedding-3-large`, 1536 dimensions, 1,000,000 rows, 26 parquet shards), the question of [issue #106](https://github.com/humemai/tiervec/issues/106): does the recall of the tier at 1,000,000 vectors depend on the build parameters as strongly on real embeddings as on the clustered Gaussian data?

### Prepare the files

The script `scripts/prep_real_dataset.py` converts the shards once. It declares its two dependencies (numpy and pyarrow) in a header, so `uv run` installs them, and it is not part of the Maven build:

```
uv run --python 3.12 scripts/prep_real_dataset.py SHARDS_DIR DATA_DIR --queries 1000
```

It reads the shards once, holds 1000 rows out as the query set (drawn at random with `--seed`, 42 by default), and writes the rest as the index. Then it scans the index in blocks of vectors to find the exact top 10 of every query by the cosine, and rescores the best candidates of each query in float64. It never holds the whole set, and one run needs well under 8 GB of memory (a batch of rows while reading, and a block of vectors with a `queries x block` score matrix while scanning). The 1,000,000-row set gives an index of 999,000 vectors and 1000 queries. `--limit N` uses only the first N rows, for a smaller index with its own exact answers (100,000 vectors for a comparison with the 100,000 row of issue #106). `--column` names the column of embeddings (the default is the one of the DBpedia set), and `--truth-k` the number of exact answers per query (10).

`DATA_DIR` holds four files. The loader (`RealData.java`) checks their sizes against the header, and every vector for a non-finite value and for a length other than 1, so a partial or an unnormalised file stops the run before a measurement is made.

| File | What it holds |
|---|---|
| `vectors.f32` | `count` vectors of `dim` float32 values, little endian, row after row. The id of a vector is its row |
| `queries.f32` | The held-out queries, the same layout. None of them is a row of `vectors.f32` |
| `truth.i32` | For each query, the `truth-k` rows of `vectors.f32` nearest by the cosine, best first, int32 little endian |
| `meta.properties` | `key=value` lines: `format` (1), `dim`, `count`, `queries`, `truth-k`, `normalized` (`true`), and where the data came from. It is written last, and a directory without it is refused |

The data is normalised: the script scales every vector to length 1 (in float64, then stores float32), so the dot product is the cosine and the tier (`Metric.COSINE`) and JVector (the dot product) score the same thing. The header keeps the range of the lengths before scaling in `source-norm-min` and `source-norm-max`, so the file says whether the scaling changed anything. A tie at the boundary of the top 10 can swap an id (duplicate rows do this), so a recall of exactly 1 is not expected, as for generated data.

A Euclidean set in the HDF5 layout of ann-benchmarks (such as `sift-128-euclidean.hdf5`) is converted by `scripts/prep_ann_hdf5.py HDF5 DATA_DIR`. It keeps the vectors as they are, writes `metric=l2`, takes the first test vectors as queries with their neighbors from the file, and checks some of them against its own exact scan. Only [`PacedWrites`](#paced-writes) reads such a set. The other programs score by the cosine and refuse it.

### What the harness does with the files

- `n` and `dim` come from the header. `--n` or `--dim` with another value is refused (exit code 2), because the exact answers are for the whole index. `--queries` is at most the number of queries in the file, and `--k` at most `truth-k`.
- The cells of the unfiltered search use the exact answers of the file. The filtered cells (`--shares`, on the tier) need the exact answers of each allowed set, and the harness scans for them itself, as for generated data. When it does, it also compares the answers of the file with its own scan of the same queries (the `TRUTH-CHECK` line) and fails the run if they share fewer than 98 percent of their ids. A run with `--shares ""` skips the scan, and then the file is the only truth.
- The concurrent phase is not available (`--conc-seconds` above 0 is refused, and the default is taken as 0): its writers add vectors from the generator, which would mix generated vectors into a real set.
- The SEED line says `data=file`, and the DATASET line has the path and every key of `meta.properties`. The DATA line has `loadSeconds` where a generated run has `generateSeconds`.

Memory, as an estimate that no run has confirmed yet: the harness holds the vectors as float arrays (6.1 GB for 999,000 vectors of dimension 1536), the tier holds its own copy, and a merge builds a new segment while it still holds the old ones. Allow `-Xmx24g` for the tier at 1,000,000 vectors of dimension 1536. The `MEMORY` lines say what the run used.

## The JVector arm

`--engine jvector` builds one JVector graph over the same vectors, with the `--m` and `--efc` of the run, and answers the same queries at the same beam widths (`--ef` and `--ef-sweep`; JVector's `rerankK` is the beam width). With `--shares` given, it also runs one filtered cell per share, with the allowed ids passed to the JVector search as its `Bits`. It prints the BUILD, MEMORY and SEARCH lines with the keys of the tier's lines, and a `JVECTOR` line with the jar, the SIMD provider it selected, and the parameters it ran with. It works with generated data and with `--data`, and with `--targets` and `--disk`.

With `--quant int8` every value of the vectors and of a query is multiplied by one factor, `127 / max|x|` over the indexed vectors, rounded and clamped to [-127, 127], and the graph is built and walked with byte by byte dot products. The arm has two search modes, and a `SEARCH` or `MATCHED` line says which in `mode=`: `int8` ranks the hits by the byte scores, and `int8-rerank` walks on the byte scores and scores the `ef` candidates again in float32, as the SQ8 graph of the tier does. The score of an `int8` hit is the byte dot product divided by the square of the factor, so `maxScoreError` there is the error of the conversion. The graph file of `--disk` holds the int8 vectors inline and not the float32 vectors.

JVector is a dependency of the harness only. It is `io.github.jbellis:jvector` in the profile `bench` of `java/pom.xml`, version 4.1.0-rc.2 (one multi-release jar for JDK 21 and later, Apache 2.0, see [THIRD_PARTY.md](../THIRD_PARTY.md)), with the scope `runtime`. A release candidate is an exception to the rule of the newest release (4.0.2): the int8 vectors need the byte-vector support of 4.1.0, and the pin moves to 4.1.0 when it is released. It is not in the library jar and not in the dependency set of a normal build, and the CI job checks that. The arm itself is `java/src/bench/jvector/java/ai/humem/tiervec/JVectorArm.java`, apart from `java/src/bench/java` so that the compile command above keeps working without JVector. The harness reaches it by reflection, and `--engine tiervec` does not need the jars.

```text
(the command ran the Java harness at java-final; it is not on main)
```

The first command downloads JVector and its dependencies. The second needs the classes of the harness, so run the compile step of "Run it" before it. On Java 22 and later JVector selects its native SIMD code when the library loads, and the Vector API otherwise. For the comparison with the tier, which uses the Vector API, add `-Djvector.vectorization_provider=panama`. The `JVM` line records the arguments, and the `JVECTOR` line the provider that ran. With `--engine jvector`, `--conc-seconds` above 0, `--load`, `--scan-below` and `--props` are refused.

What the two arms share, and what they do not:

| | Same in both | Different |
|---|---|---|
| Data | The vectors, the dimension, the queries, `k`, the exact answers, recall by the overlap with them | With `--quant`, the quantization: the tier's SQ8 has a minimum and a step per vector, the int8 arm has one factor for the whole set |
| Graph | `efConstruction`, the beam width of the search | `M` of JVector is the maximum degree of a node, and the tier allows `2 M` links on its base layer, so equal base degrees need a JVector `--m` of twice the tier's. JVector prunes with `alpha` 1.2 and neighbor overflow 1.2 (the tier: `alpha` 1.0) and adds HNSW-style upper layers, so it is one graph. The tier is segments and an exact tail, and a search visits every segment |
| Build | The vectors | JVector builds in one parallel pass. The tier adds one by one (`--load add`, with seals and merges) or builds one segment (`--load rebuild`). Compare build seconds only between `--load rebuild` and JVector, with the same `--build-threads` (JVector's own default is the number of physical cores of the machine, whatever cores the process may use) |
| Search | One search thread, the same warm-up pass and timed passes, the query given as a `float[]` and converted inside the timed call | The tier runs the Vector API kernels. JVector runs the provider named in the `JVECTOR` line |
| Score | Unit vectors, so the dot product is the cosine | JVector's score is (1 + dot) / 2, and the arm converts it back, so `maxScoreError` checks the arithmetic and the ids only |
| Memory | `MEMORY` lines after the build (heap and resident memory) | The tier copies every vector. With the Vector API provider JVector wraps the arrays of the harness (no second copy of the vectors), and the native provider copies them off the heap. The `graphRamBytesMB` of the `JVECTOR` line is JVector's estimate of the graph alone |

## The result file

One run writes one file, `results/<date>-<host-label>.txt`, in lines of `key=value` pairs that start with a tag. It is plain text so that `grep` reads it. Nothing is written twice: a line is final when it is printed, and a file that does not end with `BENCH-END` is a run that did not finish.

| Tag | What it holds |
|---|---|
| `BENCH-RESULT`, `RUN` | The format number, the start time and the host label |
| `COMMIT` | `git rev-parse HEAD` of the repository at run time, and the number of modified tracked files (0 for a clean tree) |
| `SEED` | The seed and the data model |
| `CPU`, `CPUFLAGS`, `CPUFREQ`, `RAM` | The model of the first allowed core and its flags (a hybrid CPU has cores with different flags, so a run pinned to some cores names those), the cores the process may use, the frequency governor, the memory |
| `OS`, `JDK`, `JVM`, `VECTORAPI` | The operating system, the JDK version and vendor, the JVM arguments, the garbage collectors, and whether the Vector API module and the vector kernels were in use |
| `PARAMS`, `CONFIG` | Every option, and the tier configuration |
| `DATA`, `TRUTH` | Time to generate the data (or to load the files, with `--data`) and to compute the exact answers, a checksum of the first vectors, and the smallest exact answer of each group |
| `DATASET`, `TRUTH-CHECK` | With `--data` only: the path and every key of `meta.properties`, and the overlap of the exact answers of the file with the harness's own scan (when it scanned) |
| `JVECTOR` | With `--engine jvector` only: the jar, the SIMD provider JVector selected, its parameters, the seconds to convert the vectors and to build the graph, and its estimate of the graph's memory |
| `BUILD`, `BUILD-STATS`, `BUILD-T` | Seconds to add and until the tier was settled, inserts per second, the tier statistics (seals, merges, segment sizes, write amplification, back pressure), and a progress line each minute |
| `MEMORY` | Heap in use and resident memory after a garbage collection, and the peak resident memory (also before the build, in a run that uses one of the options of issues #108 and #118) |
| `MEMORY-INDEX` | In the same runs: the bytes the index needs to search. The tier: `bytesHeld`. JVector: its estimate of the graph and the size of the vectors of the arm |
| `LAYOUT` | In the same runs, the tier only: one record per segment after the build, `SegmentLayout[rows, hidden, mapped, sq8]`. `mapped=true` says that the fp32 vectors are read from the segment file and not from the heap; `sq8=true` that the segment has codes. Under `VectorStorage.AUTO` (the default) the library chooses, so a study that compares arms reads this line to say which layout each arm ran |
| `FILTERED-THREADS` | Gate only: the threads that the exact scans of a filtered series used (issue 321): `searchThreads=1` (one caller), `hostThreads`, `scanThreadsMax` (the caller and the host's threads), `segments`, and the searches that ran two or more scans together and the scans that a host task ran, during the series |
| `SEARCH` | One cell: kind, share, `filterScanBelow`, recall, latency percentiles, operations per second, malformed answers, garbage collections during the cell (`mode=` for the int8 arm) |
| `MATCH-SWEEP`, `MATCH-TIMED`, `MATCHED` | With `--targets`: recall per beam width, the timed widths, and the latency at each target, per search mode |
| `DISK`, `PROPS` | With `--disk`: the files and their bytes. With `--props`: the counts of the checks of the writes |
| `CONC`, `CONC-T`, `CONC-WINDOW` | The concurrent phase: adds, deletes and searches per second, search latency overall and per window, every error, a progress line per window |
| `CONC-SETTLE`, `CONC-CHECK`, `CONC-RECALL` | The end state: the live count against the expected count, `lastError`, and recall against an exact scan of the live set |
| `BENCH-SUMMARY`, `BENCH-FAILURE`, `BENCH-END` | `OK` or `FAIL`, the list of failed checks, and the end marker |

## Checks

The run fails (exit code 1) when:

- an exception reaches the harness or a thread of the concurrent phase;
- the live count after the build or after the concurrent phase is not the number of vectors that were added and not deleted (a lost or a phantom vector), or `lastError()` is set;
- an answer has more than `k` hits, scores out of order, an id twice, an id outside the data, or an id that the filter does not allow;
- a search that began after a delete had returned still finds that id (the deleter deletes the ids 0, 1, 2, ... in order, so the searchers know which deletes were done);
- a recall floor was set (`--min-recall`, `--min-scan-recall`) and a cell is below it;
- with `--data`, the exact answers of the file and the harness's own scan share fewer than 98 percent of their ids;
- with `--props`, one of the [checks of the writes](#checks-of-the-writes) fails;
- with `--disk`, nothing was written.

## Rules for a run that is meant to be read

1. Pin the process to cores of one kind and run nothing else beside it. Write down the cores: the file records `cpusAllowedList`. A laptop on battery, with a turbo that varies, or with its low-power cores, is a directional measurement.
2. Use JDK 21 or 25, name the build in the file (`JDK`), and keep the Vector API module on, unless the run is the scalar one on purpose (`-Dai.humem.tiervec.scalar=true`).
3. A claim needs the runs that [ROADMAP.md](ROADMAP.md#how-to-read-measurements) asks for, each in a fresh JVM, and a bound that was written down before the first run. One run is a description.
4. Commit the file with its commit SHA inside, in `results/`, and say in the table row of the README what it covers.
5. Do not compare files from different machines or different JDK builds as if only the library changed.
6. Compare the tier and JVector only from two runs on the same machine and the same JDK build, one after the other, on the same cores and with the same `--build-threads`, and say which JVector SIMD provider ran. The table in [The JVector arm](#the-jvector-arm) says what the two arms do not have in common.

## Successive merges

`MergeGenerations`, in `java/src/bench`, runs many merges of one tier in a row, to compare the two merge modes of `Config.withMergeMode` ([issue #16](https://github.com/humemai/tiervec/issues/16)). It needs a [real data set](#real-data). It draws rows in an order that depends on the seed only and builds the first `--base` of them with one `rebuildFrom`. Each of `--generations` generations then deletes `--delete-pct` percent of the rows that are live at its start (at most 25, so that no insert merge falls back to a rebuild because of hidden rows), adds `--add-pct` percent of the base count from unused rows, seals the tail and calls `mergeNow()`. The worker never seals or merges by itself, and the writes are the same in both modes.

```text
(the command ran the Java harness at java-final; it is not on main)
```

A `GEN` line per generation has the seconds of the seal and of the merge, the uptime of the JVM around the merge and around the collection forced before and after it (to match the lines of the GC log), the rows the merge built, and recall at `--ef` against exact search over the live rows. The exact answers are kept up to date with the harness's own scalar dot product, and the `TRUTH-CHECK` line compares them with a full scan at the end. The `SEARCH-FINAL` line has p50, p99 and the mean of one search thread after the last generation. The vectors are held outside the heap, so the heap holds the tier, the queries and the exact answers. The run fails when a merge did not take the path of its mode (an insert merge builds the added rows only, a rebuild builds every live row), when a count is wrong, when an answer is malformed or holds a deleted id, or when recall is below `--min-recall`. The options and their defaults are the method `MergeGenerations.defaults()`.

### The study at 100,000 rows

`REBUILD` stays the default. The question was whether `MergeMode.INSERT` can replace it, and the answer had to be yes on every judged figure in every cell. The [rules, pins, and checksums](https://github.com/humemai/tiervec/issues/16#issuecomment-7211257104) were written before the first run, and the numbers below are those of the [result comment](https://github.com/humemai/tiervec/issues/16#issuecomment-7237049465). The run files are in [`results/16/`](../results/16), with the script that computes every figure from them.

| What | Pin |
|---|---|
| tiervec | commit `96f56d9c08a6c6e3c92446ca2e28e4f35123f1ce` |
| JDK and heap | Temurin 25.0.5, Vector API module on, `-Xms6g -Xmx6g -Xmn512m -XX:+UseG1GC -XX:+AlwaysPreTouch` |
| Host | i9-12900HK, turbo off, governor `powersave`, cores 0 and 2, 2 build threads |
| Data | the [real data set](#real-data) of DBpedia embeddings, 768 dimensions, cosine |
| Graph | `M` 16, `efConstruction` 200, float32 |
| Cells | 100,000 rows built with one `rebuildFrom`, then 10 generations that each add 1% or 10% of that count and delete 0% or 10% of the live rows |
| Runs | 45 timed runs in 5 rounds, each in a fresh JVM, none unclean. A/A (rebuild again over rebuild): p50 1.0024, merge time 1.0063, peak heap 1.0000, all inside their bands |

Each figure is `INSERT` against `REBUILD`, as the median ratio over rounds with its 95% interval. Search p50 is taken after generation 10, at `ef` 100 with one search thread. Recall is `INSERT` minus `REBUILD` at `ef` 100. Bounds: p50 at most 1.05, merge time (judged with 10% added) at most 0.50, peak heap at most 1.00, recall at least -0.01. GRAY means that the interval holds the bound, and counts as not shown.

| Writes per generation | Search p50 | Merge time | Peak heap | Recall, worst generation |
| --- | --- | --- | --- | --- |
| 1% added | 1.02 (0.9903, 1.1570) GRAY | not judged | 0.94 (0.9391, 0.9421) PASS | -0.0018 PASS |
| 1% added, 10% deleted | 1.09 (1.0885, 1.1041) FAIL | not judged | 0.73 (0.7319, 0.7479) PASS | -0.0009 PASS |
| 10% added | 1.00 (0.9914, 1.1562) GRAY | 0.07 (0.0724, 0.0957) PASS | 0.99 (0.9841, 1.0814) GRAY | -0.0019 PASS |
| 10% added, 10% deleted | 1.07 (1.0585, 1.0750) FAIL | 0.27 (0.2029, 0.3403) PASS | 1.02 (0.7532, 1.3589) GRAY | -0.0010 PASS |

`INSERT` missed the latency bound in both cells with deletes, while its merges took much less time with 10% added and its recall held in all four cells. By the rules, a fail at 100,000 rows ends the question, so the stage at 999,000 rows was not run. Some runs had a p50 more than 5% above the median of their arm, which widens the intervals behind the p50 GRAY words; the two FAIL intervals are narrow.

The result covers one real data set, 100,000 base rows, one search thread, merges that the harness called and the merge policy did not pick, no writes or searches during a merge, and the heap only: the rows stay outside the heap, and process memory was not judged.

## Paced writes

`PacedWrites`, in `java/src/bench`, writes into one tier at a fixed rate while searches run at a fixed rate, to compare merge policies ([issue #4](https://github.com/humemai/tiervec/issues/4)). It reads a [real data set](#real-data), cosine or l2, builds the first `--base` rows with one `rebuildFrom`, searches the idle index for `--idle-seconds`, adds the next `--inserts` rows at `--rate` per second, waits until no seal or merge is due, searches the idle index again, and then measures the layout that the policy left against exact answers that it computes itself. The policy is set with `--max-segments`, `--merge-fan`, `--merge-trigger-ratio`, and `--tail-limit`. The tail is not sealed by age. `--split-beam both` alternates the full and the split beam during the paced searches and measures both at the end. `--sealed true` builds all `base + inserts` rows into one graph with no stream, the reference a policy is compared with.

```text
(the command ran the Java harness at java-final; it is not on main)
```

| Line | What it holds |
|---|---|
| `STREAM` | The stream: its seconds and achieved rate, the longest delay of an add, back-pressure waits, seals, merges and merges into the largest segment, and the busy share (the part of the stream during which a seal or a merge ran) |
| `BIG`, `WINDOW` | The end of every merge into the largest segment while the writer ran, and the write amplification between the first and the last of them: rows built by merges divided by adds. It is `NA` with fewer than 5 such merges |
| `LAT` | Latency of the paced searches by phase (idle before, stream searches during which no task, a seal, or a merge ran, idle after) and by split beam setting |
| `FINAL`, `SEARCH`, `MATCHED` | The layout at the end, recall and latency at `--ef`, and latency at matched recall (`--targets`, as in [Latency at matched recall](#latency-at-matched-recall)). A returned row counts when its exact score is at least the k-th exact score, so a tie counts |

The run fails when a count is wrong, the worker failed, an answer is malformed, the tier did not become idle, or recall at `--ef` is below `--min-recall`. The options and their defaults are the method `PacedWrites.defaults()`.

### The merge policy study at 100,000 rows

The study asked whether the default merge policy should become one large segment plus a small recent one: `maxSegments` 2, `mergeFan` 2, `mergeTriggerRatio` 0.10, `splitBeam` true. Its [rules](https://github.com/humemai/tiervec/issues/4#issuecomment-7213369181) were posted before any timed run, and the [result](https://github.com/humemai/tiervec/issues/4#issuecomment-7257781005) was run on 2026-11-28 and 29. The result files and the script that computes the figures are in [results/4/](../results/4/README.md).

- **Run.** Commit `6088804`. 100,000 base rows, then 80,000 adds at 400 per second (sift128, L2) or 100 per second (dbpedia768, cosine), with 100 searches per second beside them. `tailLimit` 2000, `smallLimit` 1000, `M` 16, `efConstruction` 200, float32, `k` 10. Five rounds, a fresh JVM per run.
- **Machine.** i9-12900HK, turbo off, cores 0 to 11, 4 build threads, Temurin 25.0.5 with an 8 GB heap, G1, and the Vector API module.
- **Rule.** The default changes only if the candidate matches its latency at equal recall (gate 1), rebuilds at most 13 rows per row added (gate 2), and keeps up with no back-pressure wait (gate 3) on both data sets, and if the revert line against one sealed graph of all rows does not fire.

| Check (rule), candidate in all 5 runs | sift128 | dbpedia768 |
| --- | --- | --- |
| Gate 1: p50 over the current default at recall 0.95 (upper end of the interval at most 1.05) | 0.47 [0.45, 0.50] PASS | 0.35 [0.34, 0.37] PASS |
| Gate 1: the same at recall 0.99 | 0.42 [0.41, 0.45] PASS | 0.39 [0.37, 0.43] PASS |
| Gate 2: rows rebuilt per row added (at most 13) | 11.76 to 11.89 PASS | 11.76 to 11.85 PASS |
| Gate 3: share of the stream with a seal or merge running (at most 0.8) | 0.45 to 0.46 | 0.47 to 0.48 |
| Gate 3: back-pressure waits (none) | 2,883 to 5,405 FAIL | 8,723 to 19,070 FAIL |
| Longest delay of one add (reported, no rule) | 721 to 1,352 ms | 2,205 to 4,787 ms |
| Revert line against one sealed graph | 5 of 5 runs fail: FIRES | 5 of 5 runs fail: FIRES |

Gates 1 and 2 pass, gate 3 fails, and the revert line fires on both data sets, so the default stays and the candidate stays opt-in.

Not covered: other data sets, more than 180,000 rows, deletes and replacements, more than one writer or searcher, other hosts, and the sweep of `smallLimit` and `tailLimit`.

## The cost of polling

`PollCost`, in `java/src/bench`, compares a search that has a `SearchContext` with the same search without one ([issue #11](https://github.com/humemai/tiervec/issues/11)). The context never expires and does what a host does at each poll: it reads a cancel flag and `System.nanoTime()` against a deadline. One JVM builds a tier of 20,000 vectors of dimension 128 and times 200 queries in three cells: `tail` (the exact scan of a tail), `walk` (the graph walk of one segment) and `scan` (the exact scan of a segment under a filter that passes one id in ten). Each of 40 rounds times both arms, and the arm that goes first alternates. A cell reports the median over the rounds of the time with the context divided by the time without it. The run fails when the two arms answer differently.

The workflow `poll-cost.yml` runs it in 10 fresh JVMs on JDK 21 and on JDK 25 and prints the median, the smallest and the largest ratio of the JVMs. It starts by hand, and on a push to `main` that changes the harness or the workflow (a pull request does not start it, [issue #285](https://github.com/humemai/tiervec/issues/285); the benchmark smoke compiles the harness there). It has no speed bar: a study writes its bound down before the run, as [ROADMAP.md](ROADMAP.md#how-to-read-measurements) asks. The cells compare the two paths of the same build. They do not compare it with a build that has no polling code.

## The cost of a row copy

`MappedRows`, in `java/src/bench`, measures what the mapped reader of the vector section costs in time and saves in heap ([Mapped vectors](SEGMENT-FORMAT.md#mapped-vectors), [issue #27](https://github.com/humemai/tiervec/issues/27)). On JDK 21 without preview features a distance copies the row from the mapped buffer into a `float[]` first. The harness uses the reader of the library. It writes two segments of random vectors with SQ8 codes (200,000 of dimension 128, and 50,000 of dimension 768), and one JVM then times these cases:

| Case | What is timed |
|---|---|
| `distance-random`, `distance-in-order` | one dot product per row, in random order and in row order: on the heap array, on the heap array with a row copy first, and on the mapped file with a row copy first |
| `walk-fp32`, `walk-sq8` | a graph search of the same graph with its vectors on the heap and mapped; the SQ8 walk reads fp32 vectors only to rescore its candidates |
| `exact-scan` | the exact scan of every row, on the heap and mapped |

Each of 15 rounds times every arm, and the arm that goes first changes from round to round. A ratio is the time of an arm divided by the time on the heap in the same round, and a JVM reports the median over the rounds. The run fails when the mapped section differs from the loaded vectors or when the two graphs answer differently.

The workflow `mapped-rows.yml` runs 5 fresh JVMs per segment on JDK 21 and on JDK 25 and prints the median, the smallest, and the largest ratio of the JVMs. It starts by hand, and on a push to `main` that changes the harness or the workflow (a change to the reader alone does not start it, because the job slots of the organization are shared; a pull request does not start it, [issue #285](https://github.com/humemai/tiervec/issues/285), and the benchmark smoke compiles the harness there). It has no speed bar. What a run does not measure: the first read of a file from disk (the file is in the page cache), memory pressure, and more than one thread. The search cases run with both implementations of `SealedVectors` loaded in one JVM, as in a tier that holds sealed and loaded segments.

The heap of an opened segment is measured in a JVM of its own for each reader: `heap FILE HEAP` and `heap FILE MAPPED` count the used heap after full collections, before and after the file is opened, and keep the graph reachable until the second count. To repeat both measurements on one segment:

```text
(the command ran the Java harness at java-final; it is not on main)
```

### A run with the reader of the library

[CI run 46011877820](https://github.com/humemai/tiervec/actions/runs/46011877820), the pull request that added the reader ([#156](https://github.com/humemai/tiervec/pull/156), head `ff1f894047`), on two shared GitHub runners. The two JDK jobs ran on different CPUs, so the JDKs cannot be compared. The two tables of each job are the output of `MappedRows summary`. The result files of the run are in [results/screen/46011877820/](../results/screen/46011877820/), since GitHub deletes the artifacts of a run after 90 days.

In these tables a distance on a mapped row was slower in every row, and an fp32 walk was slower on mapped vectors in three of the four rows and faster in one (50,000 of dimension 768 on JDK 21). An earlier run with a mapped reader inside the harness gave 1.13 to 1.37 for the fp32 walk ([issue #27](https://github.com/humemai/tiervec/issues/27)). From the two runs I would not promise a factor on other hardware.

Java 21.0.13.1+2-LTS, 8 float lanes. Ratios are the time divided by the time on the heap: median of the JVMs (smallest to largest).

| Rows x dim | Case | JVMs | On the heap | Heap, row copied first | Mapped file, row copied first |
| --- | --- | --- | --- | --- | --- |
| 200000 x 128 | `distance-random` | 5 | 147.340 ns per distance | 1.34 (1.33 to 1.34) | 1.37 (1.34 to 1.43) |
| 200000 x 128 | `distance-in-order` | 5 | 30.650 ns per distance | 1.28 (1.25 to 1.53) | 1.41 (1.29 to 1.79) |
| 200000 x 128 | `walk-fp32` | 5 | 0.562 ms per query | not measured | 1.08 (1.05 to 1.09) |
| 200000 x 128 | `walk-sq8` | 5 | 0.501 ms per query | not measured | 1.01 (0.99 to 1.01) |
| 200000 x 128 | `exact-scan` | 5 | 7.894 ms per query | not measured | 1.10 (1.06 to 1.14) |
| 50000 x 768 | `distance-random` | 5 | 342.450 ns per distance | 1.11 (1.10 to 1.12) | 1.18 (1.11 to 1.19) |
| 50000 x 768 | `distance-in-order` | 5 | 164.910 ns per distance | 1.67 (1.53 to 1.72) | 1.96 (1.91 to 1.99) |
| 50000 x 768 | `walk-fp32` | 5 | 1.217 ms per query | not measured | 0.92 (0.84 to 0.93) |
| 50000 x 768 | `walk-sq8` | 5 | 0.928 ms per query | not measured | 0.99 (0.98 to 1.01) |
| 50000 x 768 | `exact-scan` | 5 | 9.291 ms per query | not measured | 1.46 (1.41 to 1.57) |

Heap that stays used after the file is opened, one JVM for each reader, in MiB (1,048,576 bytes).

| Rows x dim | Vector section | Used heap, `HEAP` | Used heap, `MAPPED` | `bytesHeld`, `HEAP` | `bytesHeld`, `MAPPED` | Mapped, `MAPPED` |
| --- | --- | --- | --- | --- | --- | --- |
| 200000 x 128 | 97.7 | 153.8 | 55.8 | 149.7 | 52.1 | 97.7 |
| 50000 x 768 | 146.5 | 194.2 | 46.3 | 190.0 | 43.5 | 146.5 |

Runner: AMD EPYC 7763 64-Core Processor, 4 processors.

Java 25.0.5+8-LTS, 16 float lanes. Ratios are the time divided by the time on the heap: median of the JVMs (smallest to largest).

| Rows x dim | Case | JVMs | On the heap | Heap, row copied first | Mapped file, row copied first |
| --- | --- | --- | --- | --- | --- |
| 200000 x 128 | `distance-random` | 5 | 103.660 ns per distance | 1.14 (1.11 to 1.14) | 1.14 (1.12 to 1.26) |
| 200000 x 128 | `distance-in-order` | 5 | 19.990 ns per distance | 1.57 (1.54 to 2.01) | 1.60 (1.57 to 2.08) |
| 200000 x 128 | `walk-fp32` | 5 | 0.456 ms per query | not measured | 1.40 (1.36 to 1.41) |
| 200000 x 128 | `walk-sq8` | 5 | 0.390 ms per query | not measured | 1.03 (1.02 to 1.08) |
| 200000 x 128 | `exact-scan` | 5 | 5.118 ms per query | not measured | 1.54 (1.45 to 1.59) |
| 50000 x 768 | `distance-random` | 5 | 295.790 ns per distance | 1.27 (1.26 to 1.27) | 1.21 (1.21 to 1.22) |
| 50000 x 768 | `distance-in-order` | 5 | 95.430 ns per distance | 1.34 (1.25 to 1.56) | 1.43 (1.38 to 1.66) |
| 50000 x 768 | `walk-fp32` | 5 | 1.063 ms per query | not measured | 1.20 (1.15 to 1.21) |
| 50000 x 768 | `walk-sq8` | 5 | 0.606 ms per query | not measured | 1.01 (1.00 to 1.02) |
| 50000 x 768 | `exact-scan` | 5 | 4.712 ms per query | not measured | 1.37 (1.31 to 1.57) |

Heap that stays used after the file is opened, one JVM for each reader, in MiB (1,048,576 bytes).

| Rows x dim | Vector section | Used heap, `HEAP` | Used heap, `MAPPED` | `bytesHeld`, `HEAP` | `bytesHeld`, `MAPPED` | Mapped, `MAPPED` |
| --- | --- | --- | --- | --- | --- | --- |
| 200000 x 128 | 97.7 | 153.7 | 55.8 | 149.7 | 52.1 | 97.7 |
| 50000 x 768 | 146.5 | 194.2 | 46.3 | 190.0 | 43.5 | 146.5 |

Runner: AMD EPYC 9V74 80-Core Processor, 4 processors.

## The cost of reading a version

Since [issue #163](https://github.com/humemai/tiervec/issues/163) a search reads one version of the tier ([DESIGN.md](DESIGN.md#batches)). The study below measured what that costs on a tier that receives no writes. Its [pass rules](https://github.com/humemai/tiervec/issues/163#issuecomment-7226814831) were posted before any timed run, and the [result](https://github.com/humemai/tiervec/issues/163#issuecomment-7245438662) was run on 2026-11-28 and 29. The harness, the result files, and the script that computes the figures are in [results/163/](../results/163/README.md).

- **Arms.** `38bd427`, before the three changes of the issue (before), against `1254364`, with all three (after), and `38bd427` a second time in its own JVMs as the A/A control.
- **Figure.** The p50 of single-thread `search` (`k` = 10, default `efSearch`, no filter), 10,000 timed searches per run after 10 warm-up passes. A run is a fresh JVM. 24 rounds with 2 JVMs per arm, state, and JDK; a figure is the geometric mean of after / before over the rounds, with a 95% bootstrap interval over rounds.
- **States.** 10,000 rows in 5 segments, with no hidden row or with 1,000 deleted ones, and with an empty tail or 1,999 new rows in it. Clustered synthetic vectors of dimension 128, cosine.
- **Machine.** One x86-64 machine with AVX2 (8 float lanes), turbo off, every JVM on the same two cores, JDK 21.0.12 and 25.0.5 with a 1 GB heap and the Vector API module.
- **Rule.** A figure is `WITHIN` when the upper end of its interval is at most 1.03.

| JDK | State | Before (p50) | After (p50) | After / before [95% interval] | Verdict |
| --- | --- | ---: | ---: | --- | --- |
| 21 | no hidden rows, empty tail | 560.25 µs | 559.71 µs | 0.9991 [0.9959, 1.0023] | WITHIN |
| 21 | no hidden rows, 1,999 rows in the tail | 615.11 µs | 614.77 µs | 1.0001 [0.9967, 1.0039] | WITHIN |
| 21 | 1,000 hidden rows, empty tail | 656.60 µs | 607.99 µs | 0.9255 [0.9229, 0.9281] | WITHIN |
| 21 | 1,000 hidden rows, 1,999 rows in the tail | 715.01 µs | 661.73 µs | 0.9259 [0.9231, 0.9287] | WITHIN |
| 25 | no hidden rows, empty tail | 551.46 µs | 554.61 µs | 1.0057 [1.0027, 1.0087] | WITHIN |
| 25 | no hidden rows, 1,999 rows in the tail | 608.52 µs | 610.69 µs | 1.0047 [1.0017, 1.0078] | WITHIN |
| 25 | 1,000 hidden rows, empty tail | 648.23 µs | 597.86 µs | 0.9228 [0.9190, 0.9263] | WITHIN |
| 25 | 1,000 hidden rows, 1,999 rows in the tail | 704.28 µs | 653.51 µs | 0.9278 [0.9251, 0.9305] | WITHIN |

All 8 figures are within the margin. With hidden rows the code with versions was faster, by 7% to 8%. Without them it was about 0.5% slower on JDK 25 and showed no difference on JDK 21. Of 1152 runs none failed and none was unclean under the throttle rule, and the A/A control stayed between 0.9972 and 1.0033. The comparison covers the three changes together and says nothing about which of them moved a figure.

Not covered: search while writes run, many search threads, filters, `SearchContext`, SQ8, mapped vector storage, a tail with replaced or deleted slots, a frozen tail, other dimensions, sizes, and shares of hidden rows, checkpoint and open, aarch64, 16 float lanes, and native images.

## The cost of the fixed lane order

Since [#105](https://github.com/humemai/tiervec/pull/105) the graph kernels of a JVM add the lanes in a fixed order ([issue #169](https://github.com/humemai/tiervec/issues/169)). The study below measured what that costs. Its [pass rules](https://github.com/humemai/tiervec/issues/169#issuecomment-7224291468) were posted before any timed run, and the [result](https://github.com/humemai/tiervec/issues/169#issuecomment-7257418051) was run on 2026-11-29. The harness, the result files, and the script that computes the figures are in [results/169/](../results/169/README.md).

- **Arms.** `cbc3be7`, the parent of the merge of #105 (before), against `9128fa7`, that merge (after), and `cbc3be7` a second time in its own JVMs as the A/A control.
- **Figures.** Nanoseconds per call of three graph kernels at 128 and 768 dimensions, and the p50 of single-thread search on 20,000 vectors of dimension 128 at the default `efSearch`, on two JDKs. A run is a fresh JVM. A figure is the geometric mean of after / before over 24 rounds, with a 95% bootstrap interval over rounds.
- **Machine.** One x86-64 machine with AVX2 (8 float lanes), turbo off, every JVM on the same two cores, JDK 21.0.12 and 25.0.5 with a 1 GB heap and the Vector API module.
- **Rule.** `COST` when the lower end of the interval is above 1.03, `WITHIN` when the upper end is at most 1.03, and `AT THE MARGIN` when a narrow interval contains 1.03.

| Figure, dimension | JDK | Before | After | After / before [95% interval] | Verdict |
| --- | --- | ---: | ---: | ---: | --- |
| search p50, 20,000 rows, 128 | 21 | 111.20 µs | 121.27 µs | 1.0967 [1.0880, 1.1052] | COST |
| search p50, 20,000 rows, 128 | 25 | 112.71 µs | 120.83 µs | 1.0714 [1.0641, 1.0785] | COST |
| `dot`, 128 | 21 | 16.63 ns | 21.33 ns | 1.2833 [1.2773, 1.2894] | COST |
| `dot`, 128 | 25 | 15.59 ns | 19.97 ns | 1.2788 [1.2736, 1.2836] | COST |
| `l2`, 128 | 21 | 18.76 ns | 23.53 ns | 1.2571 [1.2523, 1.2625] | COST |
| `l2`, 128 | 25 | 17.27 ns | 21.85 ns | 1.2663 [1.2597, 1.2731] | COST |
| `dotQ8`, 128 | 21 | 22.62 ns | 26.84 ns | 1.1884 [1.1839, 1.1934] | COST |
| `dotQ8`, 128 | 25 | 21.48 ns | 27.01 ns | 1.2568 [1.2393, 1.2750] | COST |
| `dot`, 768 | 21 | 87.19 ns | 89.66 ns | 1.0273 [1.0151, 1.0389] | AT THE MARGIN |
| `dot`, 768 | 25 | 82.40 ns | 89.35 ns | 1.0888 [1.0795, 1.0989] | COST |
| `l2`, 768 | 21 | 97.19 ns | 102.03 ns | 1.0457 [1.0400, 1.0514] | COST |
| `l2`, 768 | 25 | 96.31 ns | 101.39 ns | 1.0570 [1.0502, 1.0641] | COST |
| `dotQ8`, 768 | 21 | 138.74 ns | 144.30 ns | 1.0425 [1.0397, 1.0456] | COST |
| `dotQ8`, 768 | 25 | 137.18 ns | 139.55 ns | 1.0199 [1.0151, 1.0248] | WITHIN |

Of the 14 figures 12 are `COST`, 1 is at the margin, and 1 is within it. Of 1152 runs 0 failed and 0 were unclean under the throttle rule.

Not covered: aarch64, 16 float lanes, native images, other JDKs, search at 768 dimensions, SQ8 search, and concurrent search.

### The cheaper form of the same order

The table above times the form of #105, which takes every step with `slice`. [#214](https://github.com/humemai/tiervec/pull/214) computes the same order, with the same result bits, with one constant shuffle and four lane reads. It was timed twice. Against the code before #105, under [its rules](https://github.com/humemai/tiervec/issues/169#issuecomment-7257738225), it [did not pass](https://github.com/humemai/tiervec/issues/169#issuecomment-7298648680). Against `main` with the form of #105, under [rules committed before the run](../results/169/README.md#third-study-pr-214-against-todays-main-rules-before-any-timed-run), the outcome is B FASTER: of the 14 figures 11 are faster, none is slower, and 3 are not read (`dot` at 128 on JDK 21, `l2` at 128 on JDK 21, and `dotQ8` at 128 on JDK 25). The 11 read ratios of #214 over `main` lie between 0.7085 and 0.9278; search p50 is 0.8739 on JDK 21 and 0.8974 on JDK 25. This was measured on 2026-12-01 on one laptop (Intel Core Ultra X9 388H, two efficiency cores, turbo on), JDK 21.0.12 and 25.0.5, 24 rounds of fresh JVMs; another job used one other core for under four minutes of the reported run, against the rules. These figures are not comparable with the table above. The table, the conditions, and the files are in [results/169](../results/169/README.md#third-study-result).

## Many small collections

**The size of a small memory is an assumption.** The figure used for it, a few hundred to a few thousand vectors per user, is an estimate and not a measurement. The sources found for it are benchmark work on data that its authors built or edited ([Mem0's evaluation](https://arxiv.org/abs/2504.19413), [LoCoMo](https://arxiv.org/abs/2402.17753), [LongMemEval](https://arxiv.org/abs/2410.10813)), and no figure from a real deployment was found ([#263](https://github.com/humemai/tiervec/issues/263)). The layout advice below rests on it.

**Lay out many small collections as one `TieredIndex` per collection on one `HostEnv`.** The study of [#165](https://github.com/humemai/tiervec/issues/165) compared that with one shared `TieredIndex` that holds every row and is searched with a `SizedIdFilter` for one collection. Its [rules](https://github.com/humemai/tiervec/issues/165#issuecomment-7256944338) were posted before the first timed run and named the three cells marked "decides". The files and the scripts are in [`results/165`](https://github.com/humemai/tiervec/tree/main/results/165).

| Collections x rows | Per tier p50, µs | Shared p50, µs | Recall@10, per tier / shared | Heap, per tier / shared | Verdict |
|---|---:|---:|---:|---:|---|
| 1,000 x 200 (decides) | 57.2 | 4,059 | 1.0000 / 1.0000 | 1.33 | one tier per collection |
| 1,000 x 2,000 (decides) | 149.8 | 4,361 | 1.0000 / 0.9920 | 1.02 | one tier per collection |
| 10,000 x 200 (decides) | 57.4 | 52,826 | 1.0000 / 1.0000 | 1.34 | one tier per collection |
| 10,000 x 20 | 6.5 | 741.1 | 1.0000 / 1.0000 | 4.53 | trade-off |
| 100 x 200 | 45.9 | 1,069 | 1.0000 / 1.0000 | 1.29 | one tier per collection |
| 100 x 2,000 | 146.4 | 506.0 | 1.0000 / 0.9998 | 1.33 | one tier per collection |

The conditions: generated data, 384 dimensions, one search thread, 5 rounds per cell, one laptop with turbo on, JDK 25.0.5, code `7d954a3`. The study sealed each collection by hand before it timed it. On the defaults, a collection under `smallLimit` (1,000 live rows) is not sealed and keeps its rows in the tail, so the search, reopen, and unload figures at 20 and 200 rows describe a state that the defaults do not reach by themselves. The proposed release bars for this shape are on [#331](https://github.com/humemai/tiervec/issues/331). The skewed mix, 100 x 20, and 1,000 x 20 were not read, because p50 differed between rounds by more than the limit. No other library took part, and nothing was written while the searches ran.

What a host should also know:

- **Very small collections are a trade-off.** At 10,000 x 20, one tier per collection used 4.5 times the heap of the shared tier.
- **An empty tier held about 115 KiB of heap** ([#227](https://github.com/humemai/tiervec/issues/227)). That is the code of the study. After the change for that issue, an empty tier held 17.4 to 17.6 KiB ([one untimed run per cell on CI](https://github.com/humemai/tiervec/pull/239#issuecomment-7264504421)).
- **Reopening an idle tier is cheap.** A cold open plus the first search took 1.2 to 6.6 ms at p50 (16.2 ms at the worst p99) for 20 to 2,000 rows, in 3 runs of 200 tiers per size.
- **Unloading cost more.** `checkpoint` took 26.1 to 26.6 ms at p50, with or without a change since the last one, and `close` 0.024 to 0.027 ms ([#226](https://github.com/humemai/tiervec/issues/226)). Since that study, a `checkpoint` with nothing to record writes no new generation ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#a-checkpoint-with-nothing-to-record)), so these figures no longer describe an unchanged tier; the study did not measure the new path. A checkpoint after a change works as it did.
- **Use a `HostEnv`.** Without one every tier starts its own thread (1,000 threads for 1,000 tiers).
- **Raise the file limit.** A tier that was opened from a directory, or checkpointed into one, keeps the lock file of that directory open until `close` (see the doc comments of `checkpoint` and `open`). A host with 10,000 such tiers needs a limit above that.

## The release gates

The data of the gates is one manifest, [`bench/vectors/manifest.json`](../bench/vectors/manifest.json) (issue [#338](https://github.com/humemai/tiervec/issues/338)): the URL, size, sha256 and, where the host sends one, md5 of every published file, and the byte range of a prefix. `uv run python bench/vectors/vectors.py verify DIR` checks a directory against it and `download DIR` fetches what is missing and checks it before it moves the file into place. Its `entries` hold the small size (the first 1,000,000 rows of both base files with the published queries and answers). Its `derived` section holds my own answers for the first 3,000,000 Wikipedia rows, which no host serves: the `rebuild` commands there make the file, and `vectors.py verify DIR FILE --source BASE` checks it together with the rows it was made from. The large sizes follow with the gates. A prefix file is stored as served, so its header still holds the row count of the whole file and a reader takes the count from the file size, as `InputVectors` does.

The workflow `verify-vectors.yml` checks the manifest against the hosts every day, on a change to `bench/vectors/`, and by hand (`bench/vectors/verify_remote.py`, about one minute, 0.9 GB): the size, header and host MD5 of all 8 files, the first 100,000 rows of both base files and the first 100 Caselaw queries by byte range against the `checks` section of the manifest, and the exact top 10 of 100 queries over those rows against the published answers (`wikipedia-100K`, `caselaw_gt_100K.bin`). It names the file that differs. `uv run --no-project --with numpy python bench/vectors/verify_remote.py` runs it by hand.

`ScaleGate` runs the gates of the release plan ([issue #321](https://github.com/humemai/tiervec/issues/321)): ingest, memory, recall, filtered search, latency, behaviour under writes, restart, and survival of `SIGKILL`. The pass values are in [`results/321/gates.properties`](../results/321/gates.properties), copied from the plan, with the choices that the plan does not make listed apart. One call takes one data set, so a release needs one call at 768 and one at 1,536 dimensions.

```text
(the command ran the Java harness at java-final; it is not on main)
```

| Option | Meaning |
|---|---|
| `--data` | The rows, from one or more parts separated by commas; `part@r` skips the first `r` rows of a part. A part is a `.fbin` file (or a downloaded prefix of one), a multi-vector file of the Caselaw set (every vector is a row), or the directory of a [prepared set](#real-data) |
| `--queries` | The query vectors, in the same formats. The first `queries` of them are measured and the next ones warm up before a latency series. Not needed when `--data` is one prepared set |
| `--n` | The rows that are loaded. The new vectors of the churn and the writes (5% of `--n` plus 360,000 with the posted values) are the rows after them while those last, then the vectors of the replaced and the deleted rows under new ids. So `--n` may be every row of the data: the whole Caselaw set is a gate |
| `--truth` | Published answers of the first `--n` rows (big-ann-benchmarks format: queries x `k` ids as `uint32`, best first, then as many `float32` scores; 5,000 queries at 768 dimensions, 89,812 at 1,536, `k` 100). The run computes its own too and stops when the two disagree. Without it the computed answers are used |
| `--only-run` | `0` (default) runs every run of the gates file, one after the other. `N` runs the Nth alone, in `--dir/run-N`, so that a long gate is one job per run and a failure costs one run. The result says `of=<runs> first=N runs=1`, its bars stay the posted ones when no `--gates` is given, and its verdict is the verdict of that run. A release needs the posted bars to pass in every run: one result per `N` from 1 to `runs`, all with the same gates file checksum |
| `--metric` | `dot` (default), `cosine`, or `l2` |
| `--memory-budget-gb` | The memory budget that the host gives the library (GiB) |
| `--threads` | Threads of the host's executor and `buildThreads`; without it the library's default |

`gate` runs on the library's defaults, so the library picks the layout and the segment size from the budget, and a `LAYOUT` line states after the load how many segments are mapped and how many have SQ8 codes. It takes the memory budget and the thread count as a host gives them, and refuses `--set` and every `-Dai.humem.*` property. `study` is the same program with `--set key=value` for any [configuration key](DESIGN.md), and its result says `mode=study`. A study is not a gate result. `--gates FILE` reads other bars and workload sizes, and the result then says `bars=custom`.

Each of the `runs` runs starts fresh JVMs with the flags of the first one:

1. `run`: exact answers; load through `add` until idle (ingest, and `bytesHeld`); recall, latency, and filtered search; the churn and recall again; paced searches of the idle index, then the same pace beside paced adds and deletes (under writes); `checkpoint`; peak anonymous memory, sampled every 100 ms.

    In the paced series beside the writes the run prints a `WINDOW` line every minute: the searches of that minute (count, p50, p99), the segments and the tail now, the seals, merges, collections (`gcCount`, `gcMs`) and major faults counted since the start of the process, then `endUtc` (the UTC wall time of the end of the minute, ISO 8601), `maxSealDoneMs` and `maxMergeDoneMs` (the longest seal and the longest merge that finished in the minute; a task is logged when it ends, so a running one counts in the minute where it ends) and `droppedTasks` (tasks that did not fit the 4096 slots of the task log). After each paced series the run prints one `TASK phase=... kind=seal|merge startUtc=... endUtc=... ms=... rows=...` line per seal or merge that ended after the series began, so a slow minute can be matched to a task that spanned it. Two lines give what changed over the minute between them, so a slow minute can be read against the segments the search walked, the collections, and the page faults ([issue #321](https://github.com/humemai/tiervec/issues/321)).
2. `reopen`: the index files are synced and dropped from the page cache (`sync`, `dd iflag=nocache`, checked with `fincore`), then `open` without a rebuild source, the first search, and the same answers as before. A second drop and one pass of the queries give the cold-cache series, which is reported and not judged.
3. `writer` and `verify`, in turn: the writer adds, replaces, deletes, seals, and checkpoints until it is killed inside a seal, a merge, or a checkpoint. `verify` opens the directory and compares every live id, and the score of its vector, with the last checkpoint that returned (or, for a kill during a checkpoint, that one or the new one), by exact searches over ranges of ids.

The result is `result.txt` and `gates.tsv` (`run`, `gate`, `check`, `value`, `op`, `bar`, `status`) in `--dir`. Every run starts with the settings in effect (`HOST`, `CONFIG`, `EFFECTIVE`). A gate passes when every run has its checks and all of them passed; a check that could not be taken is `NOT_MEASURED`, which does not pass. Exit code 0 means every gate passed, 1 that one did not, and 2 a wrong option.

The input files are read with direct I/O, so they take no heap and no page cache beside the index, and the run checks what stayed cached (`inputCachedShare`). Restart, the cache checks, and the memory figures need Linux. Each run keeps its index under `--dir`.

What the program does not measure:

- Which rows of fp32 a search reads from storage and which from the heap: `READS` lines give the fp32 rows that a search reads from any segment (`fp32RowsPerSearch`, the library's counter `tiervec.fp32RowsRead`), the 4 KiB pages fetched from storage, and the major page faults per search; a row that was already cached still counts as an fp32 row and not as a page. The `LAYOUT` line lists the rows, hidden rows, mapping, and codes of each segment.
- A peak of anonymous memory that lasts less than the sampling interval, and the memory of a writer that is killed.
- A kill is placed by the writer's own report of `activity()`, polled every 0.2 ms, so a phase that ended just before the kill can still be counted.
- The page cache after `open`: what `open` read, and pages that a mapping still holds, may stay cached in the cold-cache series. Its line states the share before it.
- The exact answers of a filter are those of a hash of the id (as in `Bench`), uniform and independent of the vector. A filter that goes with the vectors is not measured.

Recall counts a hit when its score is no worse than the score of the last exact answer (within `1e-4 * (1 + abs(score))`, the tolerance of the check of the scores), not when its id is in the list: the published 768 answers swap near-tied neighbours between sizes, and a vector that comes back under another id ties with its old row. The workflow `scale-gates.yml` runs every gate at 12,000 generated rows of 768 and 1,536 dimensions (and once at 768 with no row after the loaded ones) with loose bars, checks that `verify` sees a lost id, a deleted id that came back, and a wrong vector, and checks the refusals of `gate`. It measures nothing.

### The release gates for the Rust build

Since the Java library is parked and the Python and Node packages ship the Rust crate, the release gate of [issue #321](https://github.com/humemai/tiervec/issues/321) is run by [`rust/examples/scale_gate.rs`](../rust/examples/scale_gate.rs). It reads the same gates file (`results/321/gates.properties`), the same data files and published answers, runs the same phases, and writes the same `result.txt` and `gates.tsv` (same gate and check names, bars, summary lines), so one scoring reads both. It starts its own children (`run`, `reopen`, `writer`, `verify`) from the same executable, with the same fresh-process rule.

```
cargo build --release --locked --example scale_gate
rust/target/release/examples/scale_gate gate --data base.fbin --queries query.fbin --truth gt.ibin --metric dot \
  --n 10000000 --memory-budget-gb 48 --only-run 1 --dir /path/to/empty --repo . --host-label NAME
```

Differences from `ScaleGate`, all stated in the result file:

- Memory is the resident set of the process, not a JVM heap. The check `memory peakAnonGiB` is the peak of `RssAnon` plus `VmSwap` sampled every 100 ms (the same rule as Java), `MEM` lines say `kind=rss`, and `MEM-PEAK` adds `VmHWM`. There is no heap cap, so the library budget and the claim's memory limit are the only caps. `gcCount` and `gcMs` of the `WINDOW` lines are 0.
- A process that runs out of memory is killed, so `memory outOfMemory` is 0 when the run reaches its end, and the killed child shows as a failed `harness` row of the driver, as in Java.
- Only `gate` is ported (`gen` and `study` are not), and the inputs are `.fbin` files (the multi-vector Caselaw file and prepared sets are not read). `SplittableRandom` is reimplemented, so the churn order and the crash writer's choices equal Java's for the same seed.
- The defaults are the crate's own (`Config::defaults()`), which equal the Java defaults after #627 (`compactEfSearch` 70 then; 80 since #736); the `CONFIG` line prints them.

The tiny-scale test (`cargo test --release --example scale_gate`) runs every phase on 2,600 rows of 16 dimensions, including real `SIGKILL`s of the writer, and checks that the correctness checks pass.

### The release gates on GitHub runners

The workflow `release-gates-runner.yml` (issue [#369](https://github.com/humemai/tiervec/issues/369), plan in [#321](https://github.com/humemai/tiervec/issues/321#issuecomment-7469220744)) runs the gates on a GitHub runner, on the published files of the manifest, at 100,000 rows or at 1,000,000 rows, at 768 and at 1,536 dimensions. **GitHub runner, correctness only, no timing claims.** Of the 45 checks that a run prints, 32 do not depend on timing and are judged; 13 do and are not judged and not shown. A run is one job per dimension and run (`--only-run N`), all at once (12 at most), and the workflow takes one slot group for itself. It runs every day at 100,000 rows, every day at 1,000,000 rows, by hand at either, and on a push to `main` that changes what it reads. The job time of a runner is not a figure of the library: the jobs of the first runs took 15 to 22 minutes at 100,000 rows and 46 minutes (768 dimensions) and 62 minutes (1,536) at 1,000,000 rows, with a peak of 10.2 and 5.0 GiB of anonymous memory, against the runner's 6 hours and 16 GB. The image had 87 GB of free disk, not the documented 14 GB, and 80 GB were still free after the 1,536-dimension download of 6.8 GB (the disk that the index files take was not measured). The 3,000,000 rows and the large sizes do not fit and stay on the mini.

| Gate | Judged on the runner (32 checks) | Not judged (13 checks) |
|---|---|---|
| ingest | | `settleHours` |
| recall | `afterLoad`, `afterChurn`, and their wrong hits | |
| filtered | `recall@share`, `wrongHits@share` at 4 shares | `p99Ms@share` |
| latency | | `p50Ms`, `p99Ms` |
| writes | `wrongAnswers`, `failedSealsOrMerges` | `p99OverIdleP99`, `maxAddMs`, the three pace shares |
| restart | `rebuilt`, `changedAnswers`, `residentShareBeforeOpen` | `openPlusFirstSearchSeconds` |
| crash | all 10 checks | |
| memory | `bytesHeldOverExpected`, `outOfMemory`, `peakAnonGiB`, `peakAnonReopenGiB`, `inputCachedShare` | |

`.github/scripts/runner-gates.sh` holds the two lists. `bars` writes the gates file of the run from the posted one: it loosens only the keys that a timing check reads, shortens the write phase (600 seconds at 50 adds a second by default; the data file of exactly 1,000,000 rows has 50,000 new vectors after the churn) and sets the largest peak to the memory of the runner, and it fails when the posted file lacks a key. Every correctness bar stays the posted one. `verdict` reads `gates.tsv` and `result.txt`, prints the correctness checks only, and fails when one is not `PASS`, when the count is not 32, when a check is in neither list (a new check of the program must be put in one), when a timing check failed although its bar was loosened, or when the result does not say `host=github-runner` and `bars=custom`. The log of a job shows no line with a timing figure, and the files of the program are kept only for a failed run, for 7 days, under the name `raw-do-not-quote`.

The runner is a shared machine of 4 vCPU and 16 GB, so the budget that a run gives the library is not the posted one: 10 GiB at 768 dimensions (the posted 48 GiB cannot be given), and at 1,536 dimensions 4.8 GiB, the budget of the plan scaled to 1,000,000 rows, so that the library takes the layout of the large size at that size (SQ8 codes in memory, fp32 vectors mapped from disk). The same 4.8 GiB is given at 100,000 rows: a budget scaled to the rows (0.48 GiB) is too small for the library to merge two segments of 100,000 rows, and the load never settled in the first run of the workflow (the `LAYOUT` line of a job says which layout the library chose). At 100,000 rows and 1,536 dimensions the library then keeps fp32 on the heap (as it does at 1,000,000 rows with the default 48 GiB), and the check `bytesHeldOverExpected`, which is written for the layout of the large size, is shown there as not judged (31 checks judged); it is judged at 1,000,000 rows. The JVM maximum heap is the budget, and the whole job runs in a control group with a memory limit of the budget plus 3 GiB and no swap. The data is downloaded from the host of the manifest and checked (size, sha256, md5) before the run; the same base prefix of 1,000,000 rows serves both sizes, with the published answers of the size. A run that finds less free disk than it needs stops with a message before it downloads.

What a run shows: a wrong answer, a lost or resurrected row, a rebuild or changed answers after a restart, a recall below its bar, a memory limit that the layout does not keep, a kill that the library does not survive. The recall is not the same number twice (merges run in the background and the segment layout varies), so a runner verdict is one pass or fail, not a figure to compare to the mini's. The verdict of the release is still the three runs on the mini with the posted bars, and the sizes of 3,000,000 rows and above stay there.

## The small-memory gates

`small_gate` (`rust/examples/small_gate.rs`) runs the gates of [issue #331](https://github.com/humemai/tiervec/issues/331): thousands of small collections on one machine, one `TieredIndex` per collection, one `HostEnv` for all, the library's defaults, and no call of `sealNow`. The pass values are in [`results/331/bars.properties`](https://github.com/humemai/tiervec/blob/main/results/331/bars.properties), the bars of the issue as confirmed on 2026-12-02. A change to a bar is posted on the issue before the run it applies to, and is made in that file with it.

```text
cargo build --release --locked --example small_gate
small_gate gate --dim 768 --scale 100 --dir EMPTY_DIR --drop-cache 'sync; uv run --no-project python -I research/331-small-memory-gates/kits/20261218/dropcache.py EMPTY_DIR'
small_gate gate --smoke --dim 128 --dir EMPTY_DIR
small_gate gate --dim 768 --scale 100 --data wiki-cohere-768/wikipedia_base_prefix10M.bin --queries wiki-cohere-768/wikipedia_query.bin --dir EMPTY_DIR
uv run --no-project python -I research/331-small-memory-gates/score.py results/331/bars.properties EMPTY_DIR
```

The program is the Rust port of the Java `SmallMemoryGate` (removed with the Java build, [#651](https://github.com/humemai/tiervec/issues/651); `git show a178fa60^:java/src/bench/java/ai/humem/tiervec/SmallMemoryGate.java`): the same eleven gates, the same check names, the same bars file. It shares its output, host, random-number, and file-reading code with `scale_gate` (`rust/examples/gate_common/mod.rs`). It prints one line per check as it is made (`GATE gate=G check=NAME value=V op=<= bar=B status=PASS|FAIL|NOT-MEASURED|NOT-RUN|REPORTED`), and exits 0 when every check passed, 1 when one failed, 2 for a wrong option, 3 when nothing failed but a check was not measured or a gate was not run, 4 when the program itself failed. A gate that cannot run says so and is never counted as passed. `research/331-small-memory-gates/score.py` reads the bars from `bars.properties`, works the bar of every check out again from the run's own shape (dimension, collections of each size, the sum of `bytes_held()`), compares it with the program's row and the status with the value, and checks that every check the run had to make is there.

| Option | Meaning |
|---|---|
| `--dim` | 768 or 1,536 (any dimension works) |
| `--scale` | The mix of the issue in steps of 100 collections: 80 of 20 rows, 15 of 200, 4.5 of 2,000, and 0.5 of 20,000, so the scale must be even. `10` is the 1,000-collection rehearsal (800, 150, 45, 5), `100` the 10,000 of the gate (8,000, 1,500, 450, 50: 2.36 million rows, 7.25 GB raw at 768). The Java program built 4 and 1 per step, 400 of 2,000 rows and 100 of 20,000 (3.26 million rows), which is not the mix of the issue |
| `--smoke` | 8 collections of 20 rows, 2 of 200, and 1 of 2,000, for a check of the program. Gate 1 is only `REPORTED` in a smoke: a figure per collection over 11 collections divides the fixed cost of the process by 11 |
| `--data`, `--queries` | The published vectors, as `.fbin` files (uint32 rows, uint32 dimension, float32 values), the files of the #321 gates. Collection `c` takes one contiguous slice of `--data` in the order of the collections, slices do not overlap, and a file with fewer rows than the mix (2.36 million at `--scale 100`) is refused. Rows that no collection holds (the adds of gates 4 and 8, and everything of gate 11) are held-out rows after the last slice (at least 100,000 must be left, or `--allow-short`, for a smoke). Queries are the rows of `--queries` when it has at least 2,000, else held-out rows from the end of `--data`. Rows are scaled to unit length when read (the index measures by cosine) and read with `pread` row by row, so the file is not in the heap or in the anonymous memory. The result lines say `data=<name>`, the folder of the file or `--data-name`. Without `--data` the vectors are generated and a run that is not a `--smoke` exits 3 (a rehearsal is not the gate) |
| `--timer-drain-seconds` | After gate 1, wait this long and report the heap per closed collection again (`SMALLGATE-TIMERS-DRAINED`): a diagnosis of what the host's timer holds, not a gate |
| `--dir` | An empty directory for the collections and the results |
| `--drop-cache` | A shell command that drops the file cache. It runs once, before the cold opens of gate 6. Without it gate 6 prints its figures as `NOT-MEASURED` |
| `--host-timer` | `true` (default): the host has a timer. `false`: it has none, and the library asks for `maintain()` calls instead |
| `--repo` | The repository root that the posted bars file is read from (default `.`) |
| `--mixed-seconds` | Length of gate 8 in seconds (3,600 by default, 8 with `--smoke`) |
| `--kills`, `--crash-collections` | Gate 11: the number of SIGKILLs (20 by default, 3 with `--smoke`) and the collections they run over (100, 10 with `--smoke`) |
| `--no-mixed`, `--no-crash` | Skip gate 8 or gate 11. They print `NOT-RUN` |
| `--bars`, `--threads`, `--memory-budget-gb`, `--host-label` | The bars file (default: the posted one under `--repo`), the threads of the host's executor (4), the memory budget given to the library in GiB (48), and a label for the result |

What each gate measures here:

| Gate | Measured as |
|---|---|
| 1 closed | The heap that one more closed collection leaves (the slope over the second half of the build), and the open file descriptors below the directory |
| 2 empty | The heap of 1,000 open empty collections, divided by 1,000 |
| 3 idle | Per size, the heap that the collections of that size add when they are opened from their directories, divided by their number, against 1.25 x raw + 64 KiB (raw is rows x dimensions x 4 bytes) |
| 4 active | The idle heap of the size plus what up to 5 collections of it add when they take writes (5 percent more rows and 3 searches), against 3 x raw + 256 KiB |
| 5 memory | The heap of all collections open against 1.1 x the sum of `bytesHeld()` + 16 KiB per collection, and the peak of `RssAnon`, sampled every 200 ms, against 48 GiB |
| 6 cold open | One cache drop, then in a seeded order `open` and the first search of every collection, p50 and p99 by size |
| 7 unload | `checkpoint` and `close` of a collection that was not changed since it was opened, of one that got one more vector, and (on its own line) of one that gate 4 wrote 5% more rows to, p50 and p99 by size |
| 8 mixed load | After gate 7, for `--mixed-seconds`: one thread searches at 100 per second, one thread adds 100 and deletes 20 per second, latency counted from the scheduled start. 90 percent of the operations go to the 1/10 of the collections that are the active set, 10 percent to a collection drawn uniformly from the others. A delete takes a row that is still there, and one that finds no row is not counted as a delete. An operation that ends after the window counts in the latency figures and not in the operations done of those offered. A thread of the program keeps at most as many collections open as the active set has and unloads the least recently used one (`checkpoint` if it took a write, then `close`). Search p50 and p99 on an open collection, p99 of a search that had to open one (the bar of gate 6 plus 50 ms, by size), add p99 and the slowest add, and the collections whose `health()` was not OK when they were unloaded |
| 9 recall | Mean recall@10 at the default `ef` against the exact answers, over up to 20 unwritten collections of each size, and the hits that belong to another collection |
| 10 threads, files | The threads that opening all collections adds with the host's `HostEnv` (baseline taken after the host's own threads exist), and the descriptors per open collection |
| 11 crash safety | `--crash-collections` collections (every fifth of 1,500 rows, the others of 50) are built and checkpointed, then `--kills` times: a child process runs random writes (10 adds and the deletes of the ids i with i % 5 == 2, as one batch), checkpoints, `sealNow` on the large ones, unloads, and opens across them, and appends `collection high delHigh` to a ledger after each checkpoint that returned with rows that no record covered yet, the checkpoints of unloads and evictions included. After the parent kills it with SIGKILL after 0.3 to 2.5 s, every collection is opened with no rebuild source and no manual step, and a sample of the ledger's live ids has to be found and a sample of its deleted ids must not be returned. Power loss is not covered |

The result is `result.txt` and `gates.tsv` (`gate`, `check`, `value`, `op`, `bar`, `status`, `note`) in `--dir`; the status is `PASS`, `FAIL`, `NOT-MEASURED` (no cache-drop command, no `/proc`), `NOT-RUN` (`--no-mixed`, `--no-crash`), or `REPORTED` (a figure without a bar: the delete and unload p99 of gate 8).

What "heap" is. The Java program read the live heap after full collections. This program installs a counting global allocator and reads the bytes that the process has asked of it and not yet freed: the arrays of the segments, the tails, the tasks, everything the library owns on the heap, exact to the byte, after the background tasks have settled. Files that the library maps into memory are not on the heap and are not counted (a mapped segment's vectors are no heap in the Java build either). What the allocator keeps from the system after a free is not counted; the peak of `RssAnon` plus `VmSwap` of gate 5 does count it. A tier that runs on a host has to be shared (`TieredIndex::shared`), or it cannot hand itself to the host's tasks and no seal ever runs; the program does that for every collection.

What the program does not do yet, and what to read with its figures:

- Without `--data` the vectors are generated (clustered unit vectors, seeded) and the result lines say `data=generated`; such a run is a rehearsal (exit 3) unless it is a smoke. The gate itself runs with `--data` on the published vectors. Generated rows have the construction of the Java rows, not the same numbers (`SplittableRandom.nextGaussian` is not ported).
- Gate 1 at the full mix is bounded below by what the host's timer holds: the library asks the timer for a seal by age (60 s), and the task keeps the memory of the tier struct (about 1.6 KB) alive until it runs, also after `close` ([#711](https://github.com/humemai/tiervec/issues/711)). `SMALLGATE-TIMERS` prints the tasks that wait.
- The mix is the one of the issue (450 collections of 2,000 rows and 50 of 20,000). The Java program built 400 and 100, so its figures at 10,000 collections are for 3.26 million rows, not 2.36 million.
- Each run is one run of one process. The gate asks for three runs per dimension; the kit [`research/331-small-memory-gates/kits/20261218b`](../research/331-small-memory-gates/kits/20261218b) has one claim for each, and says in its README how a loaded host affects each gate.
- The unload of gates 6 and 7 times `checkpoint` and `close`; the release of the memory when the tier is dropped afterwards is not timed, as the garbage collection after `close` was not in Java.

The tests of the example (`cargo test --release --locked`, which CI runs) check the mix of the issue, the percentile and the ledger, the counting allocator (an allocator of the test's own), the slices and held-out rows of `--data`, and run every gate at the smoke size (11 collections, 2 s of mixed load, 2 kills): the correctness checks must pass, a timing or memory bar may fail on a shared runner. There is no rehearsal workflow yet; the kit in [`research/331-small-memory-gates/kits/20261218b`](../research/331-small-memory-gates/kits/20261218b) is the run on the benchmark host (the kit `20261218` ran generated data and is a first look).

## Memory per row

The program `MemoryPerRow` (`java/src/bench/java/ai/humem/tiervec/MemoryPerRow.java`) measures the memory that the library holds per row, in counts and bytes. It reads no clock, so a shared runner changes none of its figures ([issue #181](https://github.com/humemai/tiervec/issues/181), the memory half; [issue #164](https://github.com/humemai/tiervec/issues/164)). The script `.github/scripts/memory-per-row.sh` runs it, and the workflow `memory-per-row.yml` runs the script.

| Job | When | What it does | What fails it |
| --- | --- | --- | --- |
| `bytes per row` | a pull request or a push to `main` that changes `java/src/main`, the program, its bars, or the workflow (about 3 minutes) | the live graph (`GraphIndex`) and the tier at 20, 200, and 2,000 rows at 768 dimensions, each in a fresh JVM, first with the library as it is (`CHUNK_SHIFT` 10, chunks of 1,024 slots) and then with `CHUNK_SHIFT` 6 in a copy of it | the graph or the tier holds more `bytesHeld` per row than in `results/memory-per-row/bars.properties`; chunks of 64 slots hold a larger share of the bytes of chunks of 1,024 than the bars say; the tier changes with the constant; the heap that stays used after three `System.gc()` calls is outside the share of `bytesHeld` that the bars name |
| `heap at N rows` | by hand (`workflow_dispatch`, inputs `rows` and `dims`) | one rebuild of N rows with the library's defaults, a checkpoint, and four openings of it in fresh JVMs: `vectorStorage` AUTO with a budget that the rows fit in, AUTO with a budget that they do not fit in, `HEAP`, and `MAPPED`. It prints the heap that stays used after a full GC, `bytesHeld`, and the bytes that the JVM has mapped, per row | AUTO takes another layout than the arithmetic gives; the compact layout holds more heap per row than half of the fp32 bytes of a row, or maps less than they are; fp32 on the heap holds less than they are |

The two budgets of the AUTO openings are computed from `Layout.tierBytes`, the arithmetic that the library's own choice rests on (`TieredIndex.wantsCompact`), and not from a number in the program. A change of that arithmetic changes the budgets and the job still asks whether the library took the layout that the arithmetic gives. `bytesHeld` is a count of arrays, so it does not move between runs or JDKs; the heap is a measurement, and a chunk of 1,024 slots at 768 dimensions is a humongous object of G1 that takes whole regions, so the job fixes the region size (`-XX:G1HeapRegionSize=1m`) in the first job.

When `CHUNK_SHIFT` in `GraphIndex.java` changes, the bars file changes in the same pull request. What the job does not say: how long a write or a search takes with chunks of 64 slots (the timed half of [issue #181](https://github.com/humemai/tiervec/issues/181) stays open), the first read of a file from disk, and resident memory (`VmRSS`), which the program does not read.

## Recall of the quantized codes

The program `QuantRecall` (`java/src/bench/java/ai/humem/tiervec/QuantRecall.java`) measures recall and bytes of the codes on real embedding sets that `scripts/prep_real_dataset.py` or `scripts/prep_ann_hdf5.py` wrote ([issue #73](https://github.com/humemai/tiervec/issues/73) and [issue #72](https://github.com/humemai/tiervec/issues/72)). It reads no clock, so a shared runner changes none of its figures. A hit counts when its id is among the exact top 10 or when its exact score is at least the 10th exact score minus a rounding tolerance (relative 1e-6).

| Study | What it does | What fails it |
| --- | --- | --- |
| `--study binary` | a `FlatIndex` with `Quant.BINARY` at each `--rows` and each `--rerank` factor (the default calibration, the first 512 rows) against an exact scan of the same rows; the mean and the lowest recall over the queries, and the bytes held with and without the codes | the exact index (`Quant.NONE`) differing from the scan of the program, or a cell where `rerankFactor * k` reaches the rows and is not exact |
| `--study sq8` | one sealed `GraphIndex` of `--rows` rows, built in one thread with `--seed`, `--arm fp32` or `--arm sq8`: recall at each `--efs` beam width, `bytesHeld` and the heap that stays used after full collections, with the builder and with the sealed graph only. Each arm runs in its own JVM | a hit twice in an answer |

The workflow `quant-recall.yml` starts by hand only (`workflow_dispatch`, inputs `study` and `seeds`), runs all its jobs at once, and prints the tables from the result lines with `.github/scripts/quant-recall-summary.py`. It changes no default and no bar. What it does not say: time of any kind (`sq8` against fp32 at matched recall is a timed question and stays with a quiet host), the native image, and rows that drift after the calibration of the binary codes.

## Graph rows built by the seal by age

`AgeSealCheck work` (`java/src/bench/java/ai/humem/tiervec/AgeSealCheck.java`) counts the graph rows that a tier builds per row written, for a slow writer, on the library's own clock ([issue #297](https://github.com/humemai/tiervec/issues/297)). Counts only. A tier with `smallLimit` 100, `tailLimit` 200, and `tailAgeMs` 20 gets 100 rows at once and then 500 rows one at a time, each followed by a pause longer than `tailAgeMs` and a call of `maintain()`, as a host's timer makes. A second tier gets the same rows with `tailAgeMs` 0 (no seal by age) and no pause. The program prints one `AGE-WORK` line for each, with `sealedVectors`, `mergedVectors`, and `rowsBuiltPerRowWritten` (their sum over the rows written), and checks them against `results/297/bars.properties`.

| Check | Fails the job when |
| --- | --- |
| `rows-kept`, `none-lost` | a tier does not hold the 600 rows, or one of every 7th row is not its own first answer |
| `age-sealed` | the seal by age made fewer seals than the bars name, or the control made more than they allow (the check would mean nothing) |
| `ratio-not-worse` | the rows built per row written of the first tier, over those of the control, are above `regression.maxRatio`, the ratio of today's code with room for a change of the merge policy |
| `ratio-target` | the same ratio is above `target.maxRatio` (2, the first bar of the screens S27 and S28 of `docs/SCREEN-IDEAS.md`) and `target.enforced` is true |

Today the target is not met (the ratio is a count and does not move between runs), so `target.enforced` is false and the job prints the bar and its status `NOT-MET` as a notice. The pull request that fixes #297 sets `target.enforced` to true, and the job then fails on any change that builds more graph rows for a slow writer than the bar allows. Whichever fix is chosen (the options are in the issue), this is its acceptance test. The same script runs by hand: `.github/scripts/age-seal-work.sh` (about 20 seconds), and it also checks that each bar fails when it is not met. The workflow is `age-seal-work.yml`. The screens S26 to S28 measure the same quantity at 2,000 and 10,000 rows on a clock of their own; this check is small so that it runs on every change of the library.

## The CI smoke

The jobs of `ci.yml` that ran the Java benchmark smoke were removed with the Java implementation. Their description is in the branch `java-final`.
