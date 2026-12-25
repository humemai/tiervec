# Vector libraries: what the core bake-off found

This page collects what reading and running the best vector index libraries showed, for someone who chooses one or builds one.
The test case is narrow: vectors of 768 dimensions that are added, updated, and deleted all the time, in process, searched while they change.
The short version: how a library handles deletes, merges, and memory peaks matters as much as its search speed, and several of the answers below are still open.

Every statement is marked by how it is known:

- **code**: read in source code at a fixed commit (the library's, or its adapter's here), with a link to the line.
- **measured**: measured in this repository, with a link to the result, the comment, or the pull request.
- **claimed**: stated by the project (its documentation, README, paper, or a comment in its code) and not checked here.

A figure without a warning is still **one run**, on a machine shared with other work. Read such figures as "what happened once with these settings", not as a ranking. A weak result can come from the settings or from the adapter, so the settings are named. The adapters are under [`research/752-core-bakeoff`](../research/752-core-bakeoff/README.md), and the result tables are in [`RESULTS.md`](../research/752-core-bakeoff/RESULTS.md). The bake-off is tracked in [#752](https://github.com/humemai/tiervec/issues/752) and is still running.

**Note of 2026-12-24: the speed and CPU figures of the bake-off runs on this page, and some recall and memory figures, are superseded.** The latter include VSAG's recall and memory, and Qdrant's results with its int8 codes. DiskANN3 was compiled without AVX2, so its search, load, add, and update times are too slow (recall does not change). The adapters for VSAG, Qdrant, FAISS, and RaBitQ-Library and the test program also had [mistakes](https://github.com/humemai/tiervec/issues/752#issuecomment-8035822722). The figures stay as a record. The [new comparison](ROADMAP.md#how-the-libraries-are-tested) replaces them for the choice.

## Lessons that hold for all of them

### One flat graph, or a layered one

- DiskANN3, SVS, and NGT's ANNG keep one graph without upper layers. FAISS, hnswlib, usearch, Qdrant, Lucene, vsag, and tiervec are HNSW, with sparse upper layers that find a starting point. JVector puts a hierarchy on top of a Vamana-style base layer ([code](https://github.com/humemai/tiervec/blob/a39699f0fdd74df43f030da0751e5abba02a5664/research/752-core-bakeoff/README.md?plain=1#L550-L571)).
- At equal recall, three layered graphs needed about the same number of distance calculations: 723 for tiervec, 779 for FAISS, and 741 for hnswlib per query at recall 0.95 (100,000 vectors of 1,536 dimensions, L2, float32, 16 links, build beam 200) ([measured](https://github.com/humemai/tiervec/issues/722#issuecomment-7845801384)). The difference in speed came from the cost of one distance, not from the graph.
- **Not known:** whether the upper layers are needed at all for data that keeps changing. No experiment here has compared the two on the same index. A first test is described in [#781](https://github.com/humemai/tiervec/issues/781#issuecomment-7986272038).

### One graph changed in place, or segments that are merged

- Changing one graph in place costs writes when the graph is stored in the database. In a SQLite adapter that keeps the graph in tables, DiskANN3 wrote about 550 kB per changed row, against 30 to 48 kB for tiervec's segments (100,000 vectors, counted, not timed) ([measured](https://github.com/humemai/tiervec/issues/752#issuecomment-7937603870)). In that prototype one add, update, or delete took 10 to 28 ms at the median ([measured](https://github.com/humemai/tiervec/issues/723#issuecomment-7862288519)). In memory, in the aging test, its adds and updates took 1.3 and 2.1 ms ([measured](https://github.com/humemai/tiervec/issues/752#issuecomment-7972941023)). The two runs differ in more than the store under the graph. With the graph in memory, a change log in SQLite, and a snapshot file, DiskANN3 wrote 39 kB per changed row at 100,000 vectors and 37 kB at 1,000,000 ([measured](https://github.com/humemai/tiervec/blob/main/research/723-reuse/diskann3-memory/README.md#results)).
- Segments cost memory instead: a merge holds the old index and the new one at the same time ([measured](https://github.com/humemai/tiervec/issues/773#issuecomment-7975264033)).
- Several projects keep the large graph at a merge and put the other rows into it: Lucene ([code](https://github.com/apache/lucene/blob/e9bf7d4ff571ccd9271c8c7d24943418f5c2ad52/lucene/core/src/java/org/apache/lucene/util/hnsw/InitializedHnswGraphBuilder.java#L376-L392)), Lance ([code](https://github.com/lance-format/lance/blob/12ea5beefc89ec33281a4b606c91a9243326c8ba/rust/lance-index/src/vector/hnsw/merge.rs#L145-L165)), Qdrant ([code](https://github.com/qdrant/qdrant/blob/59dc45d1027ff33546093a6448b28a53d719544b/lib/segment/src/index/hnsw_index/graph_layers_healer.rs#L90)), and tiervec as an option. In ten merges in a row at 1,000,000 vectors, tiervec's kept graph had the recall of a fresh build (within 0.0025) for about a quarter of the CPU time of each large merge (263 s against 1,078 s, one seed) ([measured](https://github.com/humemai/tiervec/issues/773#issuecomment-7965727489)).
- A kept graph can decay. Lucene users reported falling recall over many merges with few deletes ([claimed](https://github.com/apache/lucene/issues/16552)). Over fifty large merges at 100,000 vectors, tiervec's kept graph ended 0.0015 to 0.0070 below a new build at search effort 100 ([measured](https://github.com/humemai/tiervec/issues/773#issuecomment-7965727489)). So there are rules that build anew: Lance does it when more than 30% of the rows are deleted, and also 1% of the time at random ([code](https://github.com/lance-format/lance/blob/12ea5beefc89ec33281a4b606c91a9243326c8ba/rust/lance-index/src/vector/hnsw/merge.rs#L37-L43)); Lucene does it when more than 40% of the graph it would reuse is deleted ([code](https://github.com/apache/lucene/blob/e9bf7d4ff571ccd9271c8c7d24943418f5c2ad52/lucene/core/src/java/org/apache/lucene/util/hnsw/IncrementalHnswGraphMerger.java#L63-L66)).

### How deletes work, and when the space comes back

| Library | What a delete does | When the space comes back | Known by |
|---|---|---|---|
| FAISS HNSW | Nothing: there is no delete | Only by building again | [code](https://github.com/facebookresearch/faiss/blob/44f29b1cbd60a48af764a37d2eacf3fbe3bd004f/faiss/Index.cpp#L67-L68) |
| FAISS IVF | Removes the entry from its list | At once | [code](https://github.com/facebookresearch/faiss/blob/44f29b1cbd60a48af764a37d2eacf3fbe3bd004f/faiss/invlists/DirectMap.cpp#L157-L170) |
| hnswlib | Marks the row, the walk still passes through it | A later add can reuse the slot, if the option is on | [code](https://github.com/nmslib/hnswlib/blob/ca426729609b3221563047ceb269cc1213e0d376/hnswlib/hnswalg.h#L1038-L1056) |
| usearch 2.26.6 | Marks the node, the slot goes on a free list | The next add reuses the slot | [code](https://github.com/unum-cloud/usearch/blob/a985f77553d2d58d5ef1516eafaae81480bb3c30/include/usearch/index_dense.hpp#L1646-L1675) |
| DiskANN3 | Repairs neighbours at once (two hops) | After an epoch passes, on a reclaim call | [code](https://github.com/microsoft/DiskANN/blob/b5030451cabbba0bd66cc3f7155a0d99051317ce/diskann-inmem/src/index/mod.rs#L697-L715) |
| Qdrant | Marks the point | When an optimizer rebuilds the segment (over 20% and at least 1,000 deleted) | [code](https://github.com/qdrant/qdrant/blob/59dc45d1027ff33546093a6448b28a53d719544b/lib/shard/src/update/points/delete.rs#L21), [code](https://github.com/qdrant/qdrant/blob/59dc45d1027ff33546093a6448b28a53d719544b/config/config.yaml#L200-L203) |
| Lance | Writes a deletion file | When compaction rewrites the fragment | [code](https://github.com/lance-format/lance/blob/12ea5beefc89ec33281a4b606c91a9243326c8ba/rust/lance/src/dataset/write/delete.rs#L355-L398) |
| Lucene | Clears a bit | At a merge | [code](https://github.com/apache/lucene/blob/e9bf7d4ff571ccd9271c8c7d24943418f5c2ad52/lucene/core/src/java/org/apache/lucene/index/IndexWriter.java#L1877) |
| JVector | Marks the node | At `cleanup()`, which blocks writes | [code](https://github.com/datastax/jvector/blob/0761a9d0ac38568f5f66ad54698e32cf037470d7/jvector-base/src/main/java/io/github/jbellis/jvector/graph/GraphIndexBuilder.java#L900-L930) |
| ScaNN | Moves the last row into the hole | At once | [code](https://github.com/google-research/google-research/blob/b58316bfe718ba898b4a6f332624186b17140061/scann/scann/data_format/dataset_mutator.cc#L52-L66) |
| SVS | Marks the slot | `consolidate` frees it, an add reuses it, `compact` shrinks | [code](https://github.com/intel/ScalableVectorSearch/blob/919925a56218da10ee4ae0cb8a2124ee96fdf3fd/include/svs/index/vamana/dynamic_index.h#L740-L750) |
| NGT | Unlinks the node and reconnects its neighbours | At once | [code](https://github.com/NGT-labs/NGT/blob/10b0d3039cba772755a803cdec9977e71a4550a8/lib/NGT/Index.h#L1373-L1376) |
| vsag | Mark only by default; force remove repairs and moves the last row into the hole | Force remove shrinks the storage at once | [code](https://github.com/antgroup/vsag/blob/e18db3eb05b645b26a122c34196bd1af58a1c778/src/algorithm/hgraph/hgraph_modify.cpp#L62-L82) |
| RaBitQ-Library | Marks only, the slot is never reused | Only by building again | [claimed](https://github.com/VectorDB-NTU/RaBitQ-Library/blob/68724b362c34fa9e27bab00708735a5195024845/docs/docs/index/hnsw.md?plain=1#L288) |
| tiervec | Marks the row | At a merge | [code](https://github.com/humemai/tiervec/blob/a39699f0fdd74df43f030da0751e5abba02a5664/rust/src/tiered.rs#L1-L10) |

### Age

The aging test holds 100,000 live vectors and replaces them about three times (3.07), with the oldest rows deleted first, drifting topics, and one delete of 10% at once. All eleven runs below met the limits, and no deleted row was returned ([measured](../research/752-core-bakeoff/RESULTS.md)).

- *4 cores:*
    - DiskANN3, 8-bit codes, fp16 recheck: 0.979 at the start, 0.977 at the end, -0.009 against fresh.
    - tiervec, 8-bit codes, fp16 recheck: 0.970 at the start, 0.973 at the end, -0.006 against fresh.
    - FAISS HNSW, 8-bit codes only, 64 links: 0.965 at the start, 0.967 at the end, -0.009 against fresh.
- *2 cores:*
    - Qdrant, 8-bit codes, float32 recheck: 0.974 at the start, 0.983 at the end, +0.003 against fresh.
    - hnswlib, float32: 0.976 at the start, 0.974 at the end, -0.011 against fresh.
    - NGT, float16: 0.979 at the start, 0.959 at the end, -0.022 against fresh.
    - tiervec, 4-bit codes, fp16 recheck: 0.970 at the start, 0.976 at the end, -0.003 against fresh.
    - tiervec, 8-bit codes only, mean subtracted: 0.968 at the start, 0.971 at the end, -0.010 against fresh.
    - RaBitQ-Library, 8-bit codes only: 0.969 at the start, 0.972 at the end, -0.009 against fresh.
    - ScaNN, bfloat16 recheck: 0.967 at the start, 0.968 at the end, -0.007 against fresh.
    - vsag, 8-bit codes, fp16 recheck: 0.972 at the start, 0.975 at the end, -0.006 against fresh.

"Against fresh" compares recall at the end with a fresh index of the same rows. NGT lost the most (-0.022). The others ended within 0.011 of fresh. The settings differ, FAISS rebuilt its graph 28 times ([measured](https://github.com/humemai/tiervec/issues/752#issuecomment-7972941023)), and these are single runs. So at this size, age did not break any of them.

A stream that only marks deleted rows can pass a short test and still get worse later. The 600,000-operation stream of the bake-off renews only about a quarter of 1,000,000 rows, which is why the aging test exists ([measured](../research/752-core-bakeoff/README.md#the-aging-workload)).

### Why graph indexes, and not partitions (IVF), for constant change

The evidence here is thinner than the usual advice suggests.

- FAISS IVF with float32 lists kept recall 0.983 at 100,000 vectors under the update stream ([measured](../research/752-core-bakeoff/README.md#check-at-100000-vectors-not-a-claim-about-faiss)).
- What did fall was a code that is trained once. FAISS IVF with 4-bit PQ (rescore of 400) went from 0.982 to 0.945 as rows were written ([measured](../research/752-core-bakeoff/README.md#check-at-100000-vectors-not-a-claim-about-faiss)).
- At 1,000,000 vectors, FAISS IVF with float32 lists met the limits (2 cores): recall 0.981, search p99 22.3 ms (42.9 ms from the moment due), and a median of 12.3 ms, which is slow beside the graph runs on the same cores ([measured](../research/752-core-bakeoff/RESULTS.md)). With 4-bit PQ codes it reached 0.814 (2 cores), and with 1-bit RaBitQ codes 0.899 (4 cores), both with a float32 recheck of 400. Both missed the limits ([measured](../research/752-core-bakeoff/RESULTS.md)). Other settings were not tried.
- ScaNN, also a partition index, met the limits at 1,000,000 vectors with a float32 recheck (recall 0.978, 2 cores) and with a bfloat16 recheck (0.962, 2 cores), and missed them with an int8 recheck (0.949) ([measured](../research/752-core-bakeoff/RESULTS.md)).
- ScaNN's small aging check reached 0.930, but a fresh index on the same rows reached 0.937 at the same effort, so most of that was harder data, not age ([measured](../research/752-core-bakeoff/README.md#the-scann-adapter-adaptersscann)).
- Lance (IVF-HNSW-SQ with **one** partition, so not a test of partitions) fell behind the stream in every check and in the aging test, because every write is a commit and maintenance runs beside it ([measured](../research/752-core-bakeoff/README.md#check-at-100000-vectors-not-a-claim-about-either-library)).
- The SPFresh authors report that uniform random updates hide the trouble that skewed, drifting data causes for partitions ([claimed](https://doi.org/10.1145/3600006.3613166)).

### Codes

Bytes per vector of 768 numbers, not counting the graph:

| Code | Bytes | What it needs | Where it appears |
|---|---:|---|---|
| float32 | 3,072 | nothing | all |
| float16, bfloat16 | 1,536 | nothing | usearch, FAISS, SVS, NGT, vsag, ScaNN (recheck) |
| 8 bits with a range per vector | 780 in tiervec | nothing | tiervec, SVS LVQ (with a mean) |
| 8 bits with a range per dimension or for all | about 768 | a training sample | FAISS SQ8, vsag, Qdrant, NGT, SVS scalar |
| RaBitQ, 4 bits | 404 | a centroid and a rotation | tiervec, RaBitQ-Library, FAISS |
| RaBitQ, 2 bits | 212 | a centroid and a rotation | tiervec, RaBitQ-Library |
| Product quantization (PQ) | chosen, for example 96 | trained codebooks | FAISS, JVector, DiskANN3, ScaNN (4-bit, anisotropic) |

The sizes of tiervec's codes are from [the reading notes on #752](https://github.com/humemai/tiervec/issues/752#issuecomment-7937603870) (**code**), and the float sizes are arithmetic. Other codes in the list: NVQ (JVector's on-disk rescore code, which cannot be changed after it is written), spherical codes (DiskANN3), and LVQ and LeanVec (SVS).

- **Where 8-bit codes lose recall.** A few dimensions with large values in every vector set the step size for all the others. On 100,000 Cohere Wikipedia vectors, an exact scan over tiervec's codes found recall 0.971; after subtracting the mean vector first it found 0.994, and the coding error was 22 times lower. On a second data set (Caselaw, 1,536 dimensions) the gain was 3.1 times in error and much smaller in recall ([measured](../research/779-sq8-mean/README.md)).
- **It matters without a recheck, not with one.** With codes only, recall at search effort 640 rose from 0.9568 to 0.9907. With a float32 recheck the largest change was 0.0075 ([measured](../research/779-sq8-mean/README.md)).
- **8-bit codes only at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)). Lowest recall, 32 links unless said.
    - *4 cores:* tiervec with a mean subtracted 0.975 to 0.979 (seven runs), FAISS 0.965, an earlier tiervec build without the mean 0.950, DiskANN3 0.922, Qdrant 0.883, and usearch `i8` 0.854.
    - *2 cores:* tiervec with a mean subtracted 0.978, RaBitQ-Library 0.966, FAISS 0.965, and the same tiervec build without the mean 0.949.
- **The limit is 0.95**, so DiskANN3, Qdrant, usearch, and tiervec without the mean (on 2 cores) missed it. DiskANN3's figure is from a scalar range of 1.5 standard deviations, set by my adapter; the library calls 2.0 [a good starting value](https://github.com/microsoft/DiskANN/blob/b5030451cabbba0bd66cc3f7155a0d99051317ce/diskann-quantization/src/scalar/train.rs#L36). The practice step of the [new comparison](ROADMAP.md#how-the-libraries-are-tested) tries 1.5, 2.0, and 3.0. tiervec's two 2-core runs differ only in the centring setting; the search effort is picked per run, so their latencies do not compare at equal effort.
- **One scale for everything can be worse.** Qdrant's int8 codes use the values 0 to 127 with one scale for all dimensions ([code](https://github.com/qdrant/qdrant/blob/59dc45d1027ff33546093a6448b28a53d719544b/lib/quantization/src/encoded_vectors_u8.rs#L108-L112)); codes only, it stayed at 0.876 at 100,000 vectors ([measured](../research/752-core-bakeoff/README.md#the-qdrant-adapter-adaptersqdrant)). usearch's `i8` normalizes the vector and uses one fixed scale ([code](https://github.com/unum-cloud/usearch/blob/a985f77553d2d58d5ef1516eafaae81480bb3c30/include/usearch/index_plugins.hpp#L1975-L1990)), so only a few levels are used per number at 768 dimensions; it is the 0.854 above. vsag's uniform 8-bit and 4-bit codes, cosine, no exact copy, reached 0.388 and 0.013 at 20,000 vectors ([measured](../research/752-core-bakeoff/README.md#vsag-and-ngt-at-20000-vectors-a-check-that-the-program-works-not-a-claim)).
- **Codes only, or codes and a recheck.** A recheck reads fuller vectors (fp16 or fp32) for the last candidates. It buys recall and costs either memory or disk reads. Compare the two only within their own group. Some libraries cannot do a recheck (RaBitQ-Library's HNSW stores no floats), and some keep no exact copy (NGT).
- **4 bits without a recheck fell short** in two libraries: vsag `sq4` (0.672 at 20,000 vectors) and RaBitQ-Library 4-bit (0.941 at 100,000) ([measured](../research/752-core-bakeoff/README.md#vsag-and-ngt-at-20000-vectors-a-check-that-the-program-works-not-a-claim), [measured](../research/752-core-bakeoff/README.md#the-rabitq-library-adapter-adaptersrabitq)).
- **Codes that are trained once** do not follow the data. See the FAISS 4-bit PQ result above.

### Memory: the peak is not the steady state

- **A load peaks** because a build holds more than the finished index. tiervec's first load peaked at 4.9 GiB, then 2.7 GiB after it stopped holding the new segment twice (1,000,000 vectors, 8-bit codes with fp16) ([measured](https://github.com/humemai/tiervec/issues/773#issuecomment-7975264033)). With 8-bit codes only it went from 2.36 to 1.65 GiB when it stopped holding an fp16 copy beside the codes ([#823](https://github.com/humemai/tiervec/pull/823)).
- **A merge or rebuild peaks** because the old index serves searches while the new one is made. tiervec's peak was 7.0 GiB against 2.9 GiB at the end ([measured](https://github.com/humemai/tiervec/issues/773#issuecomment-7975264033)). The FAISS HNSW adapter needs about twice the memory while it rebuilds ([measured](../research/752-core-bakeoff/README.md#the-faiss-adapter-adaptersfaiss)). With 8-bit codes only, sharing the codes between the old and the new segment ([#802](https://github.com/humemai/tiervec/pull/802)) took tiervec's peak during the stream from 3.7 GiB to 2.1 GiB, against 2.3 GiB for FAISS (1,000,000 vectors, 4 cores, 32 links, one run each) ([measured](../research/752-core-bakeoff/RESULTS.md)).
- **Small segments cost CPU when each merge builds its graph again.** tiervec used 5.61 s of CPU per 1,000 operations that way, and 1.39 s since a small merge keeps the largest graph that it takes ([#821](https://github.com/humemai/tiervec/pull/821), with smaller changes beside it). One graph and a list of 5,000 new rows used 1.48 s, so it no longer saves CPU (1,000,000 vectors, one run each) ([measured](../research/752-core-bakeoff/RESULTS.md)). One graph writes the whole index again at every merge ([#781](https://github.com/humemai/tiervec/issues/781)); the bytes written were not measured.
- **Hidden copies.** A tiervec merge once widened fp16 rows to float32 and kept them beside the builder's copy, and freed memory stayed with the process. Fixing both took the peak at 100,000 vectors from 1,721 MB to 1,215 MB ([measured](https://github.com/humemai/tiervec/pull/772)).
- **Saving can be the largest peak.** ScaNN's float32 run peaked at 1,314 MB with saves and 397 MB without (100,000 vectors) ([measured](../research/752-core-bakeoff/README.md#the-scann-adapter-adaptersscann)).
- **Mapped files are not the process's own memory.** tiervec with the fp16 copy in a mapped file held 1.4 GiB of its own at the end of a 1,000,000-vector run; the pages of the file that the system keeps cached are not counted ([measured](https://github.com/humemai/tiervec/issues/752#issuecomment-7957650185)). When memory is short the cost appears as time: with a limit of 130 MiB on a 100,000-vector index, the median search took 7.3 ms in place of 0.22 ms ([measured](https://github.com/humemai/tiervec/pull/777)).
- **A Java heap is a setting.** The Lucene and JVector adapters run with a fixed heap, so their process memory says what the heap was set to, not what the index needs ([code](https://github.com/humemai/tiervec/blob/a39699f0fdd74df43f030da0751e5abba02a5664/research/752-core-bakeoff/README.md?plain=1#L247-L256)).

### Kernels and memory access

With float32 rows of 6 KB, a graph walk mostly waits for memory ([measured](https://github.com/humemai/tiervec/issues/722#issuecomment-7845801384)).

- **Score four rows in one loop**, so four memory reads overlap. FAISS HNSW does this for float32 ([code](https://github.com/facebookresearch/faiss/blob/44f29b1cbd60a48af764a37d2eacf3fbe3bd004f/faiss/impl/HNSW.cpp#L529)). Its 8-bit codes fall back to four single calls ([code](https://github.com/facebookresearch/faiss/blob/44f29b1cbd60a48af764a37d2eacf3fbe3bd004f/faiss/impl/DistanceComputer.h#L36-L50)). After tiervec did the same, with identical results, a search took about a third less time at 100,000 and 1,000,000 vectors and was level with FAISS HNSW at the same search effort (timed, 768 dimensions, float32, 4 build threads, 1 search thread) ([measured](https://github.com/humemai/tiervec/issues/722#issuecomment-7949093316)).
- **Prefetch a little ahead, not everything.** RaBitQ-Library prefetches four neighbours ahead ([code](https://github.com/VectorDB-NTU/RaBitQ-Library/blob/68724b362c34fa9e27bab00708735a5195024845/src/index/hnsw_search_impl.hpp#L251-L270)), and vsag prefetches a stride ahead ([code](https://github.com/antgroup/vsag/blob/e18db3eb05b645b26a122c34196bd1af58a1c778/src/datacell/flatten_datacell.h#L480-L483)). Forcing tiervec to prefetch float32 rows made searches 1.06 to 1.13 times slower at 100,000 vectors ([measured](https://github.com/humemai/tiervec/issues/722#issuecomment-7845801384)). Size decides: a study on 8-bit codes found it helps from about 20,000 rows ([measured](https://github.com/humemai/tiervec/issues/607#issuecomment-7813448232)).
- **Walk on a short code, and read the long one only when it can change the result.** RaBitQ-Library's HNSW does this with 1-bit and 8-bit codes, and it has the fastest search of the 8-bit codes-only runs on 2 cores: p99 0.49 ms at recall 0.966, against 1.37 ms at 0.965 for FAISS HNSW, both with 32 links ([measured](../research/752-core-bakeoff/RESULTS.md)). tiervec does this too since [#826](https://github.com/humemai/tiervec/pull/826), for an index that keeps the 8-bit codes only. At 1,000,000 vectors on 4 cores its search p99 beside writes went from 3.87 to 3.00 ms with the default segments (lowest recall 0.979 before, 0.975 after) and from 2.96 to 2.48 ms with one graph (0.977, 0.976), at the same search effort ([measured](../research/752-core-bakeoff/RESULTS.md)). These are one run each, the later ones on a busier machine.
- **Keep codes next to the neighbour list.** vsag has a layout that stores a row's links and code in one record ([code](https://github.com/antgroup/vsag/blob/e18db3eb05b645b26a122c34196bd1af58a1c778/src/datacell/hgraph_rabitq_fused_datacell.h#L175-L188)). tiervec has not tried this.
- **Integer dot products** (VNNI, `sdot`) cut the instructions per distance. tiervec added VNNI forms for the 4-bit and 2-bit codes, with a small drop in instructions; an 8-bit query in the 8-bit walk is not tried ([measured](https://github.com/humemai/tiervec/pull/760)).
- **Spare room after pruning.** FAISS leaves 20% of a neighbour list free when it prunes, so that the next link does not prune again ([code](https://github.com/facebookresearch/faiss/blob/44f29b1cbd60a48af764a37d2eacf3fbe3bd004f/faiss/impl/HNSW.h#L146-L148)). The effect on recall under change is not measured here.

### What makes a search slow while rows are written

- On a fresh tiervec index of 1,000,000 vectors a search took 0.68 ms at the median and 0.90 ms at p99. During 200 operations per second it took 1.84 ms and 5.07 ms (8-bit codes only, 2 cores) ([measured](https://github.com/humemai/tiervec/issues/722#issuecomment-7985539187)).
- One part was the list of new rows: each search copied every row before it scored it. Reading the rows where they lie cut the cost of 5,000 rows from about 2.5 ms to about 0.6 ms (100,000 vectors) ([measured](https://github.com/humemai/tiervec/issues/722#issuecomment-7987167565)). The rest is not explained yet.
- In other libraries the stalls come from maintenance that holds a lock or runs on the writer's thread: JVector's `cleanup` (up to 5.9 s), SVS's `consolidate` on the single-writer index (about 4 to 6 s), and vsag's batched remove (search p99 from 4.3 ms to 18.6 ms at batches of 16, and 194 ms at 256), all at 100,000 vectors ([measured](../research/752-core-bakeoff/README.md)).
- With one thread searching while a second one writes, the search p99 from the moment due was 1.0 to 7.8 ms across six libraries, and 0.8 to 1.8 ms with writes stopped. All six met the limits (100,000 vectors, one run each, a busy host) ([measured](../research/752-core-bakeoff/RESULTS.md#searches-beside-writes)).

### Searches limited to one user's rows

Six libraries, each with its own filter, at 100,000 vectors, with 0.1% to 50% of the rows belonging to the user ([measured](../research/752-core-bakeoff/RESULTS.md#searches-limited-to-one-users-rows)). One run each on a busy host. DiskANN3's times here are too slow (note of 2026-12-24 at the top).

- Highest search p99 from the moment due over the four shares, users' rows drawn at random and close together by topic: DiskANN3 28.8 ms and 76.4 ms, FAISS 19.6 ms and 28 s, hnswlib 24.5 ms and 46.7 ms, Qdrant 2.6 ms and 1.8 ms, tiervec 3.0 ms and 4.9 ms, vsag 21.9 ms and 49.8 ms. Recall fell under 0.95 for DiskANN3 at 0.1% by topic (0.945) and Qdrant at 50% by topic (0.931).
- By topic, FAISS HNSW could not keep up: a call took 1.3 to 125.7 ms at the median, and from the moment due the median was about 17 s. One thread asks all shares in turn, so the slow shares delayed the fast ones too.
- A host can also scan the rows of a very small group exactly. This test does not do that.

### A short exact list of new rows

Searching new rows exactly until they are indexed makes every write visible at once and keeps the write cheap. tiervec, Qdrant (an appendable segment without a graph), and Lance (fragments that no index covers) work this way ([code](https://github.com/humemai/tiervec/blob/a39699f0fdd74df43f030da0751e5abba02a5664/research/752-core-bakeoff/adapters/qdrant/src/lib.rs#L5-L11), [code](https://github.com/humemai/tiervec/blob/a39699f0fdd74df43f030da0751e5abba02a5664/research/752-core-bakeoff/adapters/lance/src/lib.rs#L4-L7)). The reuse survey found the same idea in LadybugDB, SurrealDB, and Marmot ([claimed](REUSE-SURVEY-2026-12-18.md)). The price is that the list is read by every search, so it must stay short.

### Threads

- usearch adds can run in parallel, but parallel builds lose rows: 3.1% of 50,000 rows were not found by their own vector with 3 threads, and 0.12% with 1 ([measured](https://github.com/humemai/tiervec/pull/763); upstream report [usearch#735](https://github.com/unum-cloud/usearch/issues/735), open).
- hnswlib's Python `add_items` is safe beside other adds, not beside searches ([claimed](https://github.com/nmslib/hnswlib/blob/ca426729609b3221563047ceb269cc1213e0d376/README.md?plain=1#L87)).
- DiskANN3, the SVS concurrent index, and vsag run searches beside writes, each with its own exclusive steps ([code](https://github.com/microsoft/DiskANN/blob/b5030451cabbba0bd66cc3f7155a0d99051317ce/diskann-inmem/src/index/mod.rs#L250-L256), [code](https://github.com/intel/ScalableVectorSearch/blob/919925a56218da10ee4ae0cb8a2124ee96fdf3fd/include/svs/concurrent/README.md?plain=1#L80-L85), [code](https://github.com/antgroup/vsag/blob/e18db3eb05b645b26a122c34196bd1af58a1c778/src/algorithm/hgraph/hgraph_modify.cpp#L76-L80)). RaBitQ-Library needs a lock from the caller for every write ([claimed](https://github.com/VectorDB-NTU/RaBitQ-Library/blob/68724b362c34fa9e27bab00708735a5195024845/docs/docs/index/usage.md?plain=1#L160)).
- **Waiting by spinning can starve a small machine.** The SVS load was not done after 90 minutes on 2 cores: its 3 build threads wait by spinning, and 84% of the CPU samples were in that wait ([measured](../research/752-core-bakeoff/RESULTS.md)). Give such a library as many cores as threads, or set the thread count to the cores.
- Count all threads. Lucene's merge threads run beside its build threads, so up to twice the asked number can be busy in the adapter ([code](https://github.com/humemai/tiervec/blob/a39699f0fdd74df43f030da0751e5abba02a5664/research/752-core-bakeoff/README.md?plain=1#L265)). Lance sizes its own pool from the CPUs it sees ([code](https://github.com/humemai/tiervec/blob/a39699f0fdd74df43f030da0751e5abba02a5664/research/752-core-bakeoff/adapters/lance/src/lib.rs#L17-L19)).

### How to compare libraries fairly

- **Same stored form.** Float32 against float32, 8-bit against 8-bit, and codes only apart from codes with a recheck.
- **Same links and build beam**, or say that they differ. The first FAISS 8-bit run had 64 links per row while tiervec and one DiskANN3 run had 32, so their memory and search times did not compare ([measured](https://github.com/humemai/tiervec/issues/752#issuecomment-7957650185)). Later FAISS runs used 32 links.
- **Same cores.** Never set a 2-core figure next to a 4-core one.
- **Own memory, not mapped file pages**, and peak beside steady state.
- **Same effort rule.** The driver picks the least search effort that reaches recall 0.97 on queries that are not scored, and judges 0.95. Aiming at 0.95 made two libraries fail by chance ([measured](../research/752-core-bakeoff/README.md#fairness-rules-built-in)).
- **Count waiting time.** Latency runs from the moment an operation was due, so a stall shows in every operation behind it.
- **Update while searching**, then **age** the index, and compare the aged index with a fresh one over the same rows.
- **Check the answers**, not only speed: a deleted row must never come back, and a new row must be found. In two 100,000-row checks, hnswlib missed 5 of 5,671 new rows each time, and none of them was found at the highest effort ([measured](../research/752-core-bakeoff/README.md#the-aging-workload)).

## Why these six

Fourteen libraries ran in the screening, and six went on: tiervec, FAISS, Qdrant, DiskANN3, vsag, and RaBitQ-Library. The same six are in the [new comparison](ROADMAP.md#how-the-libraries-are-tested). The table has one plain reason for each of the other eight. Each reason is what counts against that library, not one rule applied to all: Qdrant's 8-bit codes alone were also under the limit of 0.95. It went on because it met the limits with a recheck, and because its clipping of extreme values (`quantile`) had not been varied yet, which could have been the cause. **The screening was not a ranking:** single runs, under less equal rules than the later rounds (different cores, settings, and load beside them). A figure can come from my settings or my adapter, not from the library.

| Library | Reason | Size and cores | Source |
|---|---|---|---|
| usearch | Its 8-bit codes reached a lowest recall of 0.854 (float32: 0.947), under the limit of 0.95. It uses one fixed scale for every vector ([why](#codes)). | 1,000,000 vectors, 4 cores | [measured](../research/752-core-bakeoff/RESULTS.md) |
| hnswlib | Only float32 in this test, and the comparison is 8-bit codes only. Peak own memory 3.8 GiB. | 1,000,000 vectors, 4 cores | [measured](../research/752-core-bakeoff/RESULTS.md) |
| Intel SVS | Its LVQ and LeanVec codes are only in a closed binary. In my adapter, its open 8-bit codes run only in the single-writer index, whose cleanup stopped writes for about 3.9 s, over the limit of 1 s. | 100,000 vectors, 4 cores | [claimed](https://github.com/intel/ScalableVectorSearch/blob/919925a56218da10ee4ae0cb8a2124ee96fdf3fd/README.md?plain=1#L36), [measured](../research/752-core-bakeoff/README.md#the-svs-adapter-adapterssvs) |
| NGT | Run with float16 here, not 8-bit codes. One operation took 7.4 s, over the limit of 1 s. It also lost the most recall in the aging test (-0.022 against a fresh index). | 1,000,000 vectors, 4 cores; 100,000 vectors, 2 cores | [measured](../research/752-core-bakeoff/RESULTS.md) |
| ScaNN | It searches 4-bit codes with a recheck, and the comparison is 8-bit codes only. It also had pauses of up to 0.56 s in the aging test. This is within the limit of 1 s, and it met the limits there. | 100,000 vectors, 2 cores | [measured](../research/752-core-bakeoff/RESULTS.md) |
| Lance | Did not keep up with the stream: both runs of the write mix and the aging run shown here were stopped. It ran with one partition. | 1,000,000 and 100,000 vectors, 2 cores | [measured](../research/752-core-bakeoff/RESULTS.md) |
| Lucene | Java (see below). With 8-bit codes it also had a lowest recall of 0.943 and one operation of 2.3 s. | 1,000,000 vectors, 4 cores | [measured](../research/752-core-bakeoff/RESULTS.md) |
| JVector | Java (see below). No run got through the whole stream: in the run shown here the cleanup held back writes for 94 s. | 1,000,000 vectors, 2 cores | [measured](#jvector), [measured](../research/752-core-bakeoff/RESULTS.md) |

Lucene and JVector are Java. A database that is not written in Java would have to start a JVM inside its own process to embed them.

## The libraries

"Version" is the version the bake-off adapter pins. Where the source was read at another commit, the links show which. In these lists, a statement without its own mark comes from the adapter's source and its README section, or from the files that pin the version (**code**). The exception is the list of index and code types that a project offers, which is **claimed** by the project.

### FAISS

- **Licence, language, version:** MIT, C++, 1.16.1 (`44f29b1c`). Adapter: [`adapters/faiss`](../research/752-core-bakeoff/adapters/faiss).
- **Index and codes:** HNSW and IVF. Codes: fp16, scalar 8 and 4 bits, PQ, and RaBitQ (including a 4-bit block scan, FastScan).
- **Add, update, delete:** IVF lists delete natively. HNSW has no delete ([code](https://github.com/facebookresearch/faiss/blob/44f29b1cbd60a48af764a37d2eacf3fbe3bd004f/faiss/Index.cpp#L67-L68)); the adapter hides dead rows with a selector, which the walk checks ([code](https://github.com/facebookresearch/faiss/blob/44f29b1cbd60a48af764a37d2eacf3fbe3bd004f/faiss/impl/HNSW.cpp#L1142)), and rebuilds at 10% dead. An update is a hide and an add.
- **Memory and disk:** all in memory in this adapter. Flat storage holds 3,072 bytes per row; code storage holds only codes, so a recheck needs a second copy, which the adapter keeps.
- **Surprises:** defaults `efConstruction` 40 and `efSearch` 16 are low, set both ([code](https://github.com/facebookresearch/faiss/blob/44f29b1cbd60a48af764a37d2eacf3fbe3bd004f/faiss/impl/HNSW.h#L140-L145)). `IndexHNSWRaBitQ` is L2 only ([code](https://github.com/facebookresearch/faiss/blob/44f29b1cbd60a48af764a37d2eacf3fbe3bd004f/faiss/IndexHNSW.cpp#L1450)). The refine wrapper cannot remove rows. A rebuild runs on one thread ([measured](../research/752-core-bakeoff/README.md#check-at-100000-vectors-not-a-claim-about-faiss)).
- **Result at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)). One run each. Recall is the lowest of any checkpoint; peak is own (anonymous) memory, the higher of load and stream, with about 0.1 GiB of the test program in it.
- *4 cores:*
    - HNSW, 8-bit codes only, 32 links: recall 0.965, search p99 1.42 ms, peak 2.3 GiB, load 202 s. Meets the limits.
    - HNSW, 8-bit codes, float32 recheck of 100, 32 links: recall 0.963, search p99 1.15 ms, peak 9.1 GiB, load 245 s. Meets the limits.
- *2 cores:*
    - HNSW, 8-bit codes only, 32 links: recall 0.965, search p99 1.37 ms, peak 2.4 GiB, load 326 s. Meets the limits.
    - HNSW, float32, 32 links: recall 0.960, search p99 1.25 ms, peak 8.0 GiB, load 499 s. Meets the limits.
- The runs with 64 links are in the result tables. The IVF runs are [above](#why-graph-indexes-and-not-partitions-ivf-for-constant-change).
- **Worth borrowing:** four rows per kernel call, and spare room after pruning. **tiervec took** the first ([#722](https://github.com/humemai/tiervec/issues/722), [#760](https://github.com/humemai/tiervec/pull/760)).

### hnswlib

- **Licence, language, version:** Apache-2.0, C++ header only, commit `ca426729`. Adapter: [`adapters/hnswlib`](../research/752-core-bakeoff/adapters/hnswlib).
- **Index and codes:** HNSW on float32.
- **Add, update, delete:** `markDelete`, and an add with `replace_deleted` reuses a deleted slot ([code](https://github.com/nmslib/hnswlib/blob/ca426729609b3221563047ceb269cc1213e0d376/hnswlib/hnswalg.h#L1038-L1056)). Adding an existing label updates it in place.
- **Memory and disk:** all in memory, vectors beside the links.
- **Surprises:** no cosine space, so vectors are normalized first. Re-adding a removed id before its slot is reused needs an unmark, or the label table breaks ([code](https://github.com/humemai/tiervec/blob/a39699f0fdd74df43f030da0751e5abba02a5664/research/752-core-bakeoff/adapters/hnswlib/adapter.cpp#L3-L8)). A few rows become unreachable under churn (see above).
- **Result at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)). One run each. Recall is the lowest of any checkpoint; peak is own (anonymous) memory, the higher of load and stream, with about 0.1 GiB of the test program in it.
- *4 cores:*
    - float32, 32 links: recall 0.950, search p99 1.16 ms (2.72 ms from the moment due), peak 3.8 GiB, load 319 s. Meets the limits.
- **Worth borrowing:** reuse of deleted slots. **tiervec took** nothing; its graph was written from the papers ([Third-party code](../THIRD_PARTY.md)).

### usearch

- **Licence, language, version:** Apache-2.0, C++, 2.26.6 (`a985f775`). The `main` branch is a 3.0 rewrite without delete, so it is not used. Adapter: [`adapters/usearch`](../research/752-core-bakeoff/adapters/usearch).
- **Index and codes:** one HNSW graph; `f32`, `f16`, `i8`, and others. `i8` is cosine only and drops the length ([code](https://github.com/unum-cloud/usearch/blob/a985f77553d2d58d5ef1516eafaae81480bb3c30/include/usearch/index_plugins.hpp#L1963-L1995)).
- **Add, update, delete:** `remove` frees the slot and marks the node ([code](https://github.com/unum-cloud/usearch/blob/a985f77553d2d58d5ef1516eafaae81480bb3c30/include/usearch/index_dense.hpp#L1646-L1675)). No update of a live key. The next add re-links the slot, but old incoming links stay and now point to the new vector; the source has a TODO for that ([code](https://github.com/unum-cloud/usearch/blob/a985f77553d2d58d5ef1516eafaae81480bb3c30/include/usearch/index.hpp#L3431)).
- **Memory and disk:** all in memory. `compact` did not reduce memory in a check at 20,000 rows ([measured](https://github.com/humemai/tiervec/blob/a39699f0fdd74df43f030da0751e5abba02a5664/research/752-core-bakeoff/adapters/usearch/adapter.cpp#L15-L17)).
- **Surprises:** recall decays under replace. After 100,000 updates of 100,000 rows, recall at `expansion_search` 128 fell from 0.977 to 0.913 with default settings, and from 0.990 to 0.973 with 32 links and `expansion_add` 256 ([measured](https://github.com/humemai/tiervec/pull/763)). Fixes proposed upstream ([#801](https://github.com/unum-cloud/usearch/pull/801), [#805](https://github.com/unum-cloud/usearch/pull/805), [#821](https://github.com/unum-cloud/usearch/pull/821)) were closed without a merge, with the maintainer pointing to the 3.0 design; reports [#735](https://github.com/unum-cloud/usearch/issues/735) and [#815](https://github.com/unum-cloud/usearch/issues/815) are open.
- **Result at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)). One run each. Recall is the lowest of any checkpoint; peak is own (anonymous) memory, the higher of load and stream, with about 0.1 GiB of the test program in it.
- *4 cores:*
    - `f32`, 32 links: recall 0.947, search p99 2.66 ms, peak 3.8 GiB, load 1,199 s. Misses the limits: lowest recall 0.947.
    - `i8` codes only, 32 links: recall 0.854, search p99 11.2 ms (15.2 ms from the moment due), peak 1.3 GiB, load 363 s. Misses the limits: lowest recall 0.854.
- **Worth borrowing:** run-time choice of SIMD kernels (NumKong). **tiervec took** nothing.

### DiskANN3

- **Licence, language, version:** MIT, Rust, commit `b5030451`. `main` changed its interface after release 0.64.0 while keeping that version number, so pin a commit. Adapter: [`adapters/diskann3`](../research/752-core-bakeoff/adapters/diskann3).
- **Index and codes:** one Vamana graph. float32, scalar 1 to 8 bits, spherical 1, 2, and 4 bits, and PQ, with an optional fp16 copy for the recheck ([code](https://github.com/microsoft/DiskANN/blob/b5030451cabbba0bd66cc3f7155a0d99051317ce/diskann-inmem/src/repr/quantized/mod.rs#L437-L450)).
- **Add, update, delete:** insert, and an in-place delete that repairs neighbours through two hops with 3 replacements, fixed in the code ([code](https://github.com/microsoft/DiskANN/blob/b5030451cabbba0bd66cc3f7155a0d99051317ce/diskann-inmem/src/index/mod.rs#L697-L715)). No update call. A freed slot is reusable after `try_reclaim` ([code](https://github.com/microsoft/DiskANN/blob/b5030451cabbba0bd66cc3f7155a0d99051317ce/diskann-inmem/src/index/mod.rs#L250-L256)).
- **Memory and disk:** this provider is in memory only, with a fixed capacity and no save, so a restart means a full rebuild. A database that wants to keep the index writes its own storage provider on the core crate `diskann`.
- **Surprises:** the public interface has no sweep for the links that stay behind after a delete ([code](https://github.com/humemai/tiervec/blob/a39699f0fdd74df43f030da0751e5abba02a5664/research/752-core-bakeoff/adapters/diskann3/src/lib.rs#L19-L22)). Without a recheck, scalar 8-bit reached 0.902 at 100,000 vectors, and spherical 4-bit adds took 8 ms against 1.4 ms for float32 ([measured](../research/752-core-bakeoff/README.md#the-diskann3-adapter-adaptersdiskann3)).
- **Note of 2026-12-24:** the DiskANN3 times here, above and below, are too slow: it was [compiled without AVX2](https://github.com/humemai/tiervec/issues/752#issuecomment-8035822722).
- **Result at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)). One run each. Recall is the lowest of any checkpoint; peak is own (anonymous) memory, the higher of load and stream, with about 0.1 GiB of the test program in it.
- *4 cores:*
    - 8-bit codes, fp16 recheck, 32 links, build beam 200: recall 0.969, search p99 1.73 ms, peak 3.5 GiB, load 373 s. Meets the limits.
    - 8-bit codes only, 32 links, build beam 200: recall 0.922, search p99 9.16 ms, peak 1.6 GiB, load 528 s. Misses the limits: lowest recall 0.922. This run clips the codes at 1.5 standard deviations, narrower than the 2.0 that the library suggests, so it may understate the library.
- *2 cores:*
    - float32, 32 links, build beam 200: recall 0.953, search p99 1.38 ms, peak 4.3 GiB, load 824 s. Meets the limits.
- With spherical 4-bit codes and an fp16 recheck (2 cores) it was more than 30 s behind the stream after 32,258 of 600,000 operations; the load took 3,718 s ([measured](../research/752-core-bakeoff/RESULTS.md)).
- **Worth borrowing:** repair at delete time, which gives a flat memory profile. **tiervec took** nothing yet. An engine built on DiskANN3 is a candidate in [#723](https://github.com/humemai/tiervec/issues/723).

### Qdrant (qdrant-edge)

- **Licence, language, version:** Apache-2.0, Rust, `qdrant-edge` 0.10.0 (the server's segment code, in process). Source links below are from the server repository at `59dc45d1`. Adapter: [`adapters/qdrant`](../research/752-core-bakeoff/adapters/qdrant).
- **Index and codes:** HNSW in segments. Scalar int8, PQ, binary, and TurboQuant.
- **Add, update, delete:** new and changed points go to a segment without a graph; a delete is a mark; `optimize`, called by the user, indexes, merges, and vacuums ([code](https://github.com/humemai/tiervec/blob/a39699f0fdd74df43f030da0751e5abba02a5664/research/752-core-bakeoff/adapters/qdrant/src/lib.rs#L1-L14)).
- **Memory and disk:** codes pinned in memory, float32 originals in mapped files, in this adapter.
- **Surprises:** nothing optimizes on its own in the edge crate. The server can build large segments with PiPNN, which does not insert row by row; a code comment puts its cost near 0.2 HNSW insertions per point ([claimed](https://github.com/qdrant/qdrant/blob/59dc45d1027ff33546093a6448b28a53d719544b/lib/segment/src/index/hnsw_index/hnsw/build/graph_builder.rs#L87-L93)). int8 codes only reached 0.876 at 100,000 vectors ([measured](../research/752-core-bakeoff/README.md#the-qdrant-adapter-adaptersqdrant)).
- **Result at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)). One run each. Recall is the lowest of any checkpoint; peak is own (anonymous) memory, the higher of load and stream, with about 0.1 GiB of the test program in it.
- *4 cores:*
    - 8-bit codes, float32 recheck, 32 links: recall 0.974, search p99 2.33 ms, peak 2.5 GiB, load 103 s. Meets the limits.
    - 8-bit codes only, 32 links: recall 0.883, search p99 5.63 ms, peak 2.5 GiB, load 117 s. Misses the recall limit.
- *2 cores:*
    - 8-bit codes, float32 recheck, 32 links: recall 0.982, search p99 6.37 ms (8.48 ms from the moment due), peak 2.5 GiB, load 198 s. Meets the limits.
- The runs also held 8.1 GiB (codes only) and 11.3 to 11.4 GiB (with the recheck) of mapped files, which own memory does not count.
- **Worth borrowing:** repair of a kept graph by walking through the deleted region ([code](https://github.com/qdrant/qdrant/blob/59dc45d1027ff33546093a6448b28a53d719544b/lib/segment/src/index/hnsw_index/graph_layers_healer.rs#L90-L115)), and PiPNN for rebuilds. **tiervec plans** to measure both ([#752](https://github.com/humemai/tiervec/issues/752#issuecomment-7937603870)).

### Lance

- **Licence, language, version:** Apache-2.0, Rust, 15.0.0 in the adapter; source links are at `12ea5bee`, a later commit. Adapter: [`adapters/lance`](../research/752-core-bakeoff/adapters/lance).
- **Index and codes:** IVF with flat or HNSW sub-indexes; scalar 8-bit, PQ, and RaBitQ. The adapter uses IVF-HNSW-SQ with one partition.
- **Add, update, delete:** every write is a new dataset version. A delete writes a deletion file. `optimize_indices` and compaction bring rows into the index and reclaim space ([code](https://github.com/humemai/tiervec/blob/a39699f0fdd74df43f030da0751e5abba02a5664/research/752-core-bakeoff/adapters/lance/src/lib.rs#L4-L16)).
- **Memory and disk:** data and index are files.
- **Surprises:** one commit per write did not keep up with 200 operations per second in any check, and the working directory grew from 401 MB to 1,817 MB in one stream ([measured](../research/752-core-bakeoff/README.md#check-at-100000-vectors-not-a-claim-about-either-library)). The maintenance settings were chosen after a few short runs and may not be the best. The write-buffering path (MemWAL) was not used.
- **Result at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)): neither form kept up (2 cores, 32 links). Codes only: more than 30 s behind the stream after 28,817 of 600,000 operations. With a float32 recheck: more than 30 s behind the stream after 30,695 of 600,000 operations. Recall up to the stop was 0.958 and 0.961, the loads took 268 and 272 s, and the peaks were 7.4 and 7.7 GiB.
- **Aging test** (100,000 vectors, 300 operations per second, float32 recheck, 2 cores): more than 30 s behind the stream after 23,948 of 810,000 operations.
- **Worth borrowing:** a smaller search beam on small segments ([code](https://github.com/lance-format/lance/blob/12ea5beefc89ec33281a4b606c91a9243326c8ba/rust/lance-index/src/vector/segment_ef.rs#L122)), and a batched insert against a frozen graph ([code](https://github.com/lance-format/lance/blob/12ea5beefc89ec33281a4b606c91a9243326c8ba/rust/lance-index/src/vector/hnsw/merge.rs#L457)). tiervec tried a beam by segment size and dropped it (S10 in [SCREEN-IDEAS.md](SCREEN-IDEAS.md)).

### Lucene

- **Licence, language, version:** Apache-2.0, Java, 10.6.1 (`e9bf7d4f`). Adapter: [`adapters/lucene`](../research/752-core-bakeoff/adapters/lucene).
- **Index and codes:** HNSW; float32 or scalar codes of 8, 7, 4, 2, and 1 bits ([code](https://github.com/apache/lucene/blob/e9bf7d4ff571ccd9271c8c7d24943418f5c2ad52/lucene/core/src/java/org/apache/lucene/util/quantization/QuantizedByteVectorValues.java#L37-L66)). Vector formats take at most 1,024 dimensions.
- **Add, update, delete:** `updateDocument` and `deleteDocuments` ([code](https://github.com/apache/lucene/blob/e9bf7d4ff571ccd9271c8c7d24943418f5c2ad52/lucene/core/src/java/org/apache/lucene/index/IndexWriter.java#L1925)); a row is visible after a near-real-time refresh. Merges reuse a large graph and repair nodes that kept less than 85% of their links ([code](https://github.com/apache/lucene/blob/e9bf7d4ff571ccd9271c8c7d24943418f5c2ad52/lucene/core/src/java/org/apache/lucene/util/hnsw/InitializedHnswGraphBuilder.java#L376-L392)).
- **Memory and disk:** index files are mapped; float32 vectors stay in the file beside the codes; the Java heap is fixed.
- **Surprises:** by default a refresh can wait 500 ms for merges; the adapter sets that wait to 0 and warms up the JVM before the load. Rare stalls of 0.2 to 2 s remained in the writer thread on a loaded laptop ([measured](../research/752-core-bakeoff/README.md#the-lucene-adapter-adapterslucene)).
- **Result at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)). One run each. Recall is the lowest of any checkpoint; peak is own (anonymous) memory, the higher of load and stream, with about 0.1 GiB of the test program in it.
- *4 cores:*
    - float32, M 16: recall 0.953, search p99 4.58 ms, peak 10.3 GiB, load 172 s. Misses the limits: slowest operation 1.9 s.
    - 8-bit codes, float32 recheck: recall 0.943, search p99 6.33 ms, peak 10.3 GiB, load 152 s. Misses the limits: lowest recall 0.943, slowest operation 2.3 s.
- *2 cores:*
    - 1-bit codes, float32 recheck: recall 0.927, search p99 5.44 ms, peak 10.3 GiB, load 267 s. Misses the limits: lowest recall 0.927.
- The peaks are mostly the fixed Java heap, so they do not say what the index needs.
- **Worth borrowing:** the repair rule, and reusing graphs at merges. tiervec tried Lucene's filtered walk and its low-degree repair; neither passed its screen (S7, S8, S16, S5, S17 in [SCREEN-IDEAS.md](SCREEN-IDEAS.md)).

### JVector

- **Licence, language, version:** Apache-2.0, Java, 4.1.0-rc.2 (`0761a9d0`). Adapter: [`adapters/jvector`](../research/752-core-bakeoff/adapters/jvector).
- **Index and codes:** a hierarchy over a Vamana-style graph. float32, PQ, ASH (experimental), and, in the on-disk index, NVQ.
- **Add, update, delete:** concurrent adds; `markNodeDeleted`; no update, so a new ordinal and a delete. `cleanup()` removes marked nodes and must not run beside changes ([code](https://github.com/datastax/jvector/blob/0761a9d0ac38568f5f66ad54698e32cf037470d7/jvector-base/src/main/java/io/github/jbellis/jvector/graph/GraphIndexBuilder.java#L900-L930)).
- **Memory and disk:** the adapter holds the vectors in the Java heap. The on-disk format cannot be changed after it is written.
- **Surprises:** `cleanup` took up to 5.9 s at 100,000 vectors, and every run where it ran inside the stream missed the limits. With the default of 20% it did not run in the short mixes, so those passes do not include it ([measured](../research/752-core-bakeoff/README.md#the-jvector-adapter-adaptersjvector)).
- **Result at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)): no full run. The first three (float32, PQ, 2-bit ASH; 2 cores, 32 links) left no result, because they ended in the final cleanup: PQ and ASH ran out of the 10 GB Java heap there, and the float32 run, which needs the same memory, was ended by hand. The heap size is a setting of the adapter, so these runs say nothing about JVector's search. A repeat of the PQ run that cleans up at 5% deleted rows in place of 20% left a result: recall 0.971 and search p99 1.81 ms up to the first cleanup, which held back writes for 94 s. So it fell more than 30 s behind the stream after 121,851 of 600,000 operations.
- **Worth borrowing:** a rescore depth that is separate from the number of results ([code](https://github.com/datastax/jvector/blob/0761a9d0ac38568f5f66ad54698e32cf037470d7/jvector-base/src/main/java/io/github/jbellis/jvector/graph/GraphSearcher.java#L355-L378)). **tiervec plans** that (screen S37).

### ScaNN

- **Licence, language, version:** Apache-2.0, C++, commit `b58316bf`. Its README says the code is released for research purposes ([claimed](https://github.com/google-research/google-research/blob/b58316bfe718ba898b4a6f332624186b17140061/scann/README.md?plain=1#L15)). Adapter: [`adapters/scann`](../research/752-core-bakeoff/adapters/scann).
- **Index and codes:** a partition tree, 4-bit anisotropic hashing of residuals, and a recheck in float32, bfloat16, or int8.
- **Add, update, delete:** all native. The library splits and shrinks partitions inside `IncrementalMaintenance`, on the caller's thread ([code](https://github.com/google-research/google-research/blob/b58316bfe718ba898b4a6f332624186b17140061/scann/scann/scann_ops/cc/scann_npy.cc#L104-L136)).
- **Memory and disk:** all in memory in this adapter; saving writes whole files.
- **Surprises:** below about 8,400 rows at 768 dimensions the autopilot scans everything, and the int8 recheck cannot be changed under L2 ([measured](../research/752-core-bakeoff/README.md#the-scann-adapter-adaptersscann)). Latency moved a lot with the load of the machine: the same build had a search p99 of 23 ms once and 148 ms another time ([measured](../research/752-core-bakeoff/README.md#the-scann-adapter-adaptersscann)). Building needs Bazel and Clang.
- **Result at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)). One run each. Recall is the lowest of any checkpoint; peak is own (anonymous) memory, the higher of load and stream, with about 0.1 GiB of the test program in it.
- *2 cores:*
    - float32 recheck: recall 0.978, search p99 5.03 ms (17.7 ms from the moment due), peak 6.2 GiB, load 485 s. Meets the limits.
    - bfloat16 recheck: recall 0.962, search p99 8.21 ms (24.1 ms from the moment due), peak 6.1 GiB, load 483 s. Meets the limits.
    - int8 recheck: recall 0.949, search p99 33.6 ms (154.0 ms from the moment due), peak 6.1 GiB, load 445 s. Misses the limits: lowest recall 0.949, search p99 154 ms.
- **Worth borrowing:** scanning 4-bit codes in blocks. **tiervec took** nothing.

### Intel SVS

- **Licence, language, version:** open part Apache-2.0, C++, 0.5.1 (`919925a5`). **LVQ and LeanVec codes are only in a closed binary** ([claimed](https://github.com/intel/ScalableVectorSearch/blob/919925a56218da10ee4ae0cb8a2124ee96fdf3fd/README.md?plain=1#L36)); older source with them is AGPL. Nothing is copied from either. Adapter: [`adapters/svs`](../research/752-core-bakeoff/adapters/svs).
- **Index and codes:** a Vamana graph; float32, float16, and, in the single-writer index, one global 8-bit scale.
- **Add, update, delete:** delete marks, `consolidate` unlinks, adds reuse slots ([code](https://github.com/intel/ScalableVectorSearch/blob/919925a56218da10ee4ae0cb8a2124ee96fdf3fd/include/svs/index/vamana/dynamic_index.h#L740-L750)). The concurrent index runs search, add, delete, and consolidate together; `compact` blocks everything ([code](https://github.com/intel/ScalableVectorSearch/blob/919925a56218da10ee4ae0cb8a2124ee96fdf3fd/include/svs/concurrent/README.md?plain=1#L80-L85)).
- **Memory and disk:** all in memory; storage in 1 GiB blocks.
- **Surprises:** the single-writer index stalls for seconds in `consolidate` and missed the limits; the 8-bit form did not reach recall 0.95 at the largest window tried. A concurrent graph build with scalar codes did not compile on a commit of `main` ([measured](../research/752-core-bakeoff/README.md#the-svs-adapter-adapterssvs)).
- **Result at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)): one run each, 64 links, build beam 200. Recall is the lowest of any checkpoint; peak is own (anonymous) memory, the higher of load and stream, with about 0.1 GiB of the test program in it.
- *4 cores, float16:* recall 0.949, search p99 0.88 ms, peak 8.9 GiB (7.2 GiB at the end), load 1,053 s. Misses the limits: lowest recall 0.949, and the limit is 0.95. The effort that reached 0.97 in the tuning was 60, so a higher one may pass.
- *4 cores, float32:* recall 0.955, search p99 1.18 ms, peak 10.3 GiB (8.9 GiB at the end), load 1,604 s. Meets the limits.
- *2 cores, float16:* the load was not done after 90 minutes, and no result was written. The 3 build threads of SVS wait by spinning, and 84% of the CPU samples were in that wait.
- **Worth borrowing:** the LVQ idea (subtract a mean, then a range per vector) is close to what tiervec now does ([#779](https://github.com/humemai/tiervec/issues/779)), found by tiervec's own measurement. No code is taken.

### NGT

- **Licence, language, version:** Apache-2.0, C++, 2.9.3 (`10b0d303`). Adapter: [`adapters/ngt`](../research/752-core-bakeoff/adapters/ngt).
- **Index and codes:** ANNG graph with a tree for start points; float32, float16, or one-scale 8-bit (`qsuint8`). The quantized graph (QG) cannot take adds or deletes.
- **Add, update, delete:** single inserts; `remove` unlinks and reconnects ([code](https://github.com/NGT-labs/NGT/blob/10b0d3039cba772755a803cdec9977e71a4550a8/lib/NGT/Index.h#L1373-L1376)). Removal in graphs with incoming-edge indexes came in 2.8.3 ([#217](https://github.com/NGT-labs/NGT/pull/217)).
- **Memory and disk:** all in memory in this adapter, no second exact copy.
- **Surprises:** ANNG has no maximum degree and no build beam. `qsuint8` stopped at 0.933 at the top of the effort grid at 20,000 vectors; `f16` reached 0.968 ([measured](../research/752-core-bakeoff/README.md#vsag-and-ngt-at-20000-vectors-a-check-that-the-program-works-not-a-claim)).
- **Result at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)). One run each. Recall is the lowest of any checkpoint; peak is own (anonymous) memory, the higher of load and stream, with about 0.1 GiB of the test program in it.
- *4 cores:*
    - float16, about 32 links: recall 0.984, search p99 10.6 ms, peak 2.5 GiB, load 441 s. Misses the limits: slowest operation 7.4 s.
- *2 cores:*
    - float16, about 32 links: recall 0.984, search p99 10.4 ms, peak 2.5 GiB, load 642 s. Misses the limits: slowest operation 8.7 s.
- Both runs missed the limit by one long pause. On 4 cores it was a single update that took 7.4 s of work, and the operations after it waited.
- The graph has no second exact copy, and the recall is that of float16 itself.
- **Worth borrowing:** an incoming-edge index built only when a removal needs it ([code](https://github.com/NGT-labs/NGT/blob/10b0d3039cba772755a803cdec9977e71a4550a8/lib/NGT/Graph.h#L744-L750)).

### vsag

- **Licence, language, version:** Apache-2.0, C++, 1.1.0 (`e18db3eb`). Adapter: [`adapters/vsag`](../research/752-core-bakeoff/adapters/vsag).
- **Index and codes:** HGraph (layered); float32, fp16, scalar 8 and 4 bits, PQ, and RaBitQ; the exact copy is optional.
- **Add, update, delete:** `Remove` only marks unless `FORCE_REMOVE` is asked for ([code](https://github.com/antgroup/vsag/blob/e18db3eb05b645b26a122c34196bd1af58a1c778/include/vsag/index.h#L197-L210)). Force remove repairs neighbours, moves the last row into the hole, and shrinks storage ([code](https://github.com/antgroup/vsag/blob/e18db3eb05b645b26a122c34196bd1af58a1c778/src/algorithm/hgraph/hgraph_modify.cpp#L62-L82), [code](https://github.com/antgroup/vsag/blob/e18db3eb05b645b26a122c34196bd1af58a1c778/src/algorithm/hgraph/hgraph_modify.cpp#L203-L211)). The adapter and vsag's own remove test set both `support_force_remove` and `use_reverse_edges` ([code](https://github.com/antgroup/vsag/blob/e18db3eb05b645b26a122c34196bd1af58a1c778/tests/test_hgraph_remove.cpp#L46-L50)); the second about doubles the memory of the links ([claimed](https://github.com/antgroup/vsag/blob/5de2dc57c6b9612e932597e554d32611155b7579/docs/docs/en/src/indexes/hgraph.md?plain=1#L142)).
- **Memory and disk:** in memory in this adapter; the project documents mapped and asynchronous reads for parts.
- **Surprises:** marks are not saved, so marked ids can come back after a reload ([claimed](https://github.com/antgroup/vsag/blob/5de2dc57c6b9612e932597e554d32611155b7579/docs/docs/en/src/indexes/hgraph.md?plain=1#L273)). At 1.1.0 the C API has no remove; on `main` it has one that passes no mode, so it only marks ([code](https://github.com/antgroup/vsag/blob/5de2dc57c6b9612e932597e554d32611155b7579/src/vsag_c_api.cpp#L1100-L1107)). Each force remove shrinks storage, so the next add resizes per-row state, about 13 ms at 1,000,000 rows; the adapter batches removes, which trades that for a longer exclusive lock ([measured](../research/752-core-bakeoff/README.md#the-vsag-adapter-adaptersvsag)). Force remove has had fixes: reports [#2276](https://github.com/antgroup/vsag/issues/2276) (data race) and [#2901](https://github.com/antgroup/vsag/issues/2901) (crash) are both closed.
- **Result at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)). One run each. Recall is the lowest of any checkpoint; peak is own (anonymous) memory, the higher of load and stream, with about 0.1 GiB of the test program in it.
- *2 cores:*
    - 8-bit codes only, 32 links, 16 removes per force remove: recall 0.964, search p99 3.94 ms (20.2 ms from the moment due), peak 1.9 GiB, load 288 s. Meets the limits.
    - 8-bit codes, fp16 recheck, 32 links, 16 removes per force remove: recall 0.946, search p99 1.19 ms (22.4 ms from the moment due), peak 3.6 GiB, load 455 s. Misses the limits: lowest recall 0.946.
    - 4-bit codes, fp16 recheck, 32 links, 16 removes per force remove: recall 0.949, search p99 1.29 ms (22.1 ms from the moment due), peak 3.3 GiB, load 420 s. Misses the limits: lowest recall 0.949.
- With one remove per call, the same setting fell more than 30 s behind the stream after 60,080 of 600,000 operations, because each delete made a later add slow ([#795](https://github.com/humemai/tiervec/pull/795)). So this result depends much on how the adapter calls the library.
- **Worth borrowing:** delete that repairs and returns space, and links stored with codes.

### RaBitQ-Library

- **Licence, language, version:** Apache-2.0 (it carries Eigen, MPL-2.0, and hnswlib headers), C++, 0.10.1 (`68724b36`). Adapter: [`adapters/rabitq`](../research/752-core-bakeoff/adapters/rabitq).
- **Index and codes:** HNSW and IVF with RaBitQ codes of 1 to 9 bits. Its HNSW keeps no raw vector.
- **Add, update, delete:** `add` and `remove`; remove only marks and the slot is never reused ([claimed](https://github.com/VectorDB-NTU/RaBitQ-Library/blob/68724b362c34fa9e27bab00708735a5195024845/docs/docs/index/hnsw.md?plain=1#L288)). No update.
- **Memory and disk:** codes and links only. A rebuild needs the raw vectors from the caller.
- **Surprises:** the first add links by exact distances, later adds link through the codes ([claimed](https://github.com/VectorDB-NTU/RaBitQ-Library/blob/68724b362c34fa9e27bab00708735a5195024845/docs/docs/index/hnsw.md?plain=1#L37)). Writes need exclusive access ([claimed](https://github.com/VectorDB-NTU/RaBitQ-Library/blob/68724b362c34fa9e27bab00708735a5195024845/docs/docs/index/usage.md?plain=1#L160)). 4-bit codes did not reach 0.95 at any effort tried ([measured](../research/752-core-bakeoff/README.md#the-rabitq-library-adapter-adaptersrabitq)).
- **Result at 1,000,000 vectors** ([measured](../research/752-core-bakeoff/RESULTS.md)). One run each. Recall is the lowest of any checkpoint; peak is own (anonymous) memory, the higher of load and stream, with about 0.1 GiB of the test program in it.
- *2 cores:*
    - 8-bit RaBitQ codes only, 32 links: recall 0.966, search p99 0.49 ms, peak 10.8 GiB, load 475 s. Meets the limits.
- **Why the search is fast:** the walk scores each neighbour by its 1-bit code only (96 bytes for 768 numbers), which also gives a lower bound of the distance. The 8-bit distance is computed only when that bound is below the worst result so far ([code](https://github.com/VectorDB-NTU/RaBitQ-Library/blob/68724b362c34fa9e27bab00708735a5195024845/src/index/hnsw_search_impl.hpp#L284-L306)). That this explains the speed is an inference: the two steps were not measured apart.
- **Why the peak is high:** marked slots are never reused, so the adapter builds the graph again at 10% dead rows. For that it holds the old index, the new one, and a float32 copy of all live rows, because `add` takes one block ([code](https://github.com/humemai/tiervec/blob/a39699f0/research/752-core-bakeoff/adapters/rabitq/adapter.cpp#L16-L20)). The index alone is 1.5 GiB at the end.
- **Worth borrowing:** the codes, and the walk on 1-bit codes with the longer code only where it can matter. **tiervec took** the codes: it wrote its own 1, 2, and 4-bit codes after reading this library ([#74](https://github.com/humemai/tiervec/issues/74), [#655](https://github.com/humemai/tiervec/pull/655)).

## Read, not run

| Project | Licence | What was learned | Known by |
|---|---|---|---|
| pgvectorscale (StreamingDiskANN) | PostgreSQL | A delete only marks the node. Neighbour codes are no longer stored in the node | [code](https://github.com/timescale/pgvectorscale/blob/45cf13934d8c7e705b74934d709275217599c8ff/pgvectorscale/src/access_method/vacuum.rs#L110-L125), [code](https://github.com/timescale/pgvectorscale/blob/45cf13934d8c7e705b74934d709275217599c8ff/pgvectorscale/src/access_method/sbq/node.rs#L32) |
| libSQL DiskANN | MIT | A delete looks for the neighbour's own id in the neighbour's list, so the link to the deleted row is likely left in place | [code](https://github.com/tursodatabase/libsql/blob/ebdb7b6ddaf29d2d4d4a1dbcb8ac9a690a7c115e/libsql-sqlite3/src/vectordiskann.c#L1698-L1715) |
| Weaviate | BSD-3 (outside `wl/`) | Rotation, then 8-bit or 4-bit codes, with no training | [code](https://github.com/weaviate/weaviate/blob/9ad68ee6cb8a7f37a6ab2237bcbb8d6b76feee39/adapters/repos/db/vector/compressionhelpers/rotational_quantization.go#L60-L67) |
| SPTAG (SPFresh) | MIT | Splits lists and reassigns rows locally; `ReassignK` is 0 by default, so the nearby check is off unless set | [code](https://github.com/microsoft/SPTAG/blob/cafdd0abf261a8b26fbbb5ece132a46c823572f5/AnnService/inc/Core/SPANN/ParameterDefinitionList.h#L199) |
| SQLite `vec1` | public domain | IVF in SQLite; see [its own page](VEC1-INTERNALS.md) | [measured](https://github.com/humemai/tiervec/issues/723#issuecomment-7862288519) |
| Redis vector sets | RSALv2, SSPLv1, or AGPLv3 (copy no code) | A real HNSW delete: unlink, then pair up the orphaned neighbours | [code](https://github.com/redis/redis/blob/a4bb3543834eb6a0625fb77f182d424a7a05c1c0/modules/vector-sets/hnsw.c#L1985-L1995) |
| CleANN | MIT | Cleans deleted entries and adds "bridge" links during normal work instead of a separate clean-up pass | [claimed](https://github.com/SylviaZiyuZhang/CleANN) |
| skeg | Apache-2.0 | A layered Vamana store that drops a tombstone only when no layer needs it | [code](https://github.com/skegdb/skeg/blob/8147026fb7f64d7447ecbdbac968a0f0b5d0dd22/crates/skeg-vector/src/vamana/reclaim.rs#L1-L10) |
| Manticore columnar | Apache-2.0 | A pass that reconnects HNSW nodes with no incoming link | [code](https://github.com/manticoresoftware/columnar/blob/e4bbc4afdc3ad816aaf8e7d0f938ad9098526ba0/knn/graphrepair.cpp#L230-L240) |
| zvec | Apache-2.0 | Deletes are kept in a separate store and filtered out | [code](https://github.com/alibaba/zvec/blob/e134b7a90b18068f7d4665e886026874541d4620/src/db/collection.cc#L650) |
| Chroma (local index) | Apache-2.0 | Uses an hnswlib wrapper | [code](https://github.com/chroma-core/chroma/blob/de23e66316caa9edbc571427c9d9e617a8abf458/rust/index/src/hnsw.rs#L223) |
| PipeANN, Quake, AlayaLite | Apache-2.0, MIT, AGPL-3.0 | Left out: an SSD graph built for billions; needs libtorch; AGPL | claimed (their READMEs: [PipeANN](https://github.com/thustorage/PipeANN), [Quake](https://github.com/marius-team/quake), [AlayaLite](https://github.com/AlayaDB-AI/AlayaLite)) |

The search for other candidates covered GitHub topics, crates.io, ann-benchmarks, and the streaming track of big-ann-benchmarks. It did not cover projects outside GitHub, and nothing in it was built ([measured](https://github.com/humemai/tiervec/issues/752#issuecomment-7969739219)).

## What tiervec took or plans to take

No code from these libraries is copied into the tiervec library. States are as of 2026-12-23.

| Idea | From | Licence of source | Issue or pull request | State |
|---|---|---|---|---|
| Score four rows per kernel call, prefetch the next four | FAISS | MIT | [#722](https://github.com/humemai/tiervec/issues/722), [#760](https://github.com/humemai/tiervec/pull/760) | merged |
| Prefetch of neighbour rows in the walk | hnswlib, Glass | Apache-2.0, MIT | [#607](https://github.com/humemai/tiervec/issues/607), [#609](https://github.com/humemai/tiervec/pull/609) | merged |
| RaBitQ codes of 1, 2, and 4 bits | RaBitQ-Library | Apache-2.0 | [#74](https://github.com/humemai/tiervec/issues/74), [#655](https://github.com/humemai/tiervec/pull/655) | merged, off by default |
| Keep the fp16 copy on disk for the recheck | common practice (Qdrant, pgvector, and others) | n/a | [#646](https://github.com/humemai/tiervec/issues/646), [#777](https://github.com/humemai/tiervec/pull/777) | merged, not the default |
| Keep the large graph at a merge | Lucene, Lance, Qdrant, FreshDiskANN | Apache-2.0, MIT | [#773](https://github.com/humemai/tiervec/issues/773), [#778](https://github.com/humemai/tiervec/pull/778) | merged, off by default, issue open |
| Subtract a mean before 8-bit coding | same idea as LVQ and RaBitQ's centroid | idea only | [#779](https://github.com/humemai/tiervec/issues/779), [#783](https://github.com/humemai/tiervec/pull/783), [#820](https://github.com/humemai/tiervec/pull/820) | merged, on by default for a new cosine index that keeps the codes alone |
| Repair damaged rows with a search at a merge | Lance, Lucene | Apache-2.0 | [#773](https://github.com/humemai/tiervec/issues/773) | planned (to measure) |
| PiPNN for rebuilds | Qdrant | Apache-2.0 | [#752](https://github.com/humemai/tiervec/issues/752#issuecomment-7937603870) | planned (to measure) |
| 8-bit query in the 8-bit walk | vsag, NumKong, ScaNN | Apache-2.0 | [#607](https://github.com/humemai/tiervec/issues/607) (screen S39) | not run, no open issue |
| Rescore fewer rows than the beam | FAISS, ScaNN, JVector | MIT, Apache-2.0 | [#722](https://github.com/humemai/tiervec/issues/722) (screen S37) | planned, not run |
| Walk on 1-bit codes, 8-bit distance only when the lower bound allows it | RaBitQ-Library | Apache-2.0 | [#826](https://github.com/humemai/tiervec/pull/826) | done in memory, not yet in the SQLite adapter ([#803](https://github.com/humemai/tiervec/issues/803)) |
| Links and codes in one record | vsag, RaBitQ-Library | Apache-2.0 | [#607](https://github.com/humemai/tiervec/issues/607) | not started, no open issue |
| Spare room after pruning | FAISS | MIT | [#760](https://github.com/humemai/tiervec/pull/760) (named as not done) | not tried |
| Graph without upper layers | DiskANN | MIT | [#781](https://github.com/humemai/tiervec/issues/781#issuecomment-7986272038) | planned (first test described) |
| Filtered walks (ACORN, NaviX) | Lucene and papers | Apache-2.0 | [SCREEN-IDEAS.md](SCREEN-IDEAS.md) S7, S8, S16 | tried and dropped |
| Search beam by segment size | Lucene | Apache-2.0 | [SCREEN-IDEAS.md](SCREEN-IDEAS.md) S10 | tried and dropped |
| Repair of low-degree rows, `alpha` above 1 | Lucene, DiskANN | Apache-2.0, MIT | [SCREEN-IDEAS.md](SCREEN-IDEAS.md) S5, S17 | tried and dropped |
| Delete that finds incoming links by a search (IP-DiskANN) | DiskANN family (preprint) | idea only | [SCREEN-IDEAS.md](SCREEN-IDEAS.md) S25 | tried and dropped: 1.51 to 2.21 times the write distances |

## What is not known yet

- **Some libraries at 1,000,000 vectors.** JVector's one run with a result ended at its first cleanup, SVS met the limits with float32 and missed the recall limit by 0.001 with float16, and Lance did not keep up in either form. Other libraries have only one or two settings ([RESULTS.md](../research/752-core-bakeoff/RESULTS.md) has the current state, and [#752](https://github.com/humemai/tiervec/issues/752) the plan).
- **Repeat runs.** The figures above are single runs. Close results are not a ranking.
- **Searches at the same moment as writes, and filtered search, above 100,000 vectors**, tight memory limits, and 10,000,000 vectors are not measured.
- **Age at 1,000,000 vectors**, and age at 100,000 for usearch, Lucene, JVector, and SVS.
- **Skew.** The aging test drifts its topics only modestly ([measured](../research/752-core-bakeoff/README.md#is-the-pool-file-clustered)).
- **One data family.** Almost everything uses Cohere Wikipedia embeddings. The coding results already differ on a second data set.
- **Arm and AVX-512.** No timing on this page is from an Arm machine or uses AVX-512.
- **Why tiervec searches slow down under writes**, beyond the list of new rows.
- **Upper layers, PiPNN, search-based repair, and an 8-bit query**: none measured in tiervec.
