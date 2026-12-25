# Tier policy: which algorithm and which codes each tier uses

Design proposal of 2026-11-30 for [#275](https://github.com/humemai/tiervec/issues/275), written against `main` at `a5a3757`. It says which search algorithm and which vector codes each tier of `TieredIndex` uses today and why, which methods from research and shipping software could serve each tier under heavy churn and small collections, how a host could configure them per tier, and which studies would decide each open default. **It changes no code and no default, and it decides nothing.** One default changed after it was written: since [#325](https://github.com/humemai/tiervec/issues/325), `vectorStorage` is `AUTO`, and the library picks fp32 on the heap or SQ8 codes with mapped fp32 for the sealed segments from the memory budget ([DESIGN.md](DESIGN.md#memory-budget-and-layout)). Checked against `main` at `0b07a883` on 2026-12-08: every default named on this page equals the code's `TieredIndex.Config.defaults()`, `GraphIndex.Params.defaults()` and `FilterPlan.DEFAULT_BELOW`, except the `vectorStorage` default, which is `AUTO`; the `HEAP` default and the "codes off" statements below describe the code before [#325](https://github.com/humemai/tiervec/issues/325) and are marked where they occur.

**Update 2026-12-17.** The target grew after this page was written: 0.2.0 stays at 10 million ([#321](https://github.com/humemai/tiervec/issues/321)), and the next target is 100 million vectors at 768 dimensions on a 64 GB machine, with codes of 1, 2 or 4 bits in memory and the full vectors on disk, measured small first ([#60](https://github.com/humemai/tiervec/issues/60)). So the lines below that call trained codebooks, partition indexes and RaBitQ codes "not to build" or "not tried" describe the 10-million target. Today: RaBitQ codes of 1, 2 and 4 bits are on `main` ([PR #655](https://github.com/humemai/tiervec/pull/655)); the code widths are screened side by side ([#74](https://github.com/humemai/tiervec/issues/74)); IVF as a segment format is reopened for the 100M tier, graph with RaBitQ codes against IVF with the same codes ([#404](https://github.com/humemai/tiervec/issues/404)); the on-disk graph stays a question ([#405](https://github.com/humemai/tiervec/issues/405)). Nothing here changes a default.

**Update 2026-12-22.** The core bake-off ([#752](https://github.com/humemai/tiervec/issues/752)) decides what this page leaves open: the code width and what stays on disk are settings, chosen from the memory budget by default ([#774](https://github.com/humemai/tiervec/issues/774)), and there is one index algorithm with settings, not one to choose ([ROADMAP.md](ROADMAP.md#three-choices-each-compared-alone)).

How to read it:

- A statement about tiervec comes from the code or from [DESIGN.md](DESIGN.md), and a figure from the linked screen, study, or issue. A statement about another system comes from the linked source; its numbers are the authors' own, not reproduced here.
- *(inference)* marks a conclusion drawn here that no source states. *(claim)* marks a project's statement about itself.
- Papers are graded by venue and citation count in Semantic Scholar on 2026-11-30, and no reproduction was searched for. Projects get date flags under [Projects named](#projects-named).
- "Screen" means a counting run on CI that times nothing ([SCREEN-IDEAS.md](SCREEN-IDEAS.md)). No default changes on a screen alone.

## Answer

- **Two algorithms serve every tier today.** An exact scan answers the tail, every collection below `smallLimit` (1,000 live rows), and the fallbacks of filtered search. One HNSW graph per segment answers the rest, built in fp32 with the same parameters for every segment, fresh or merged. The only codes on the tier are SQ8 with one scale per vector, off by default, in the tail kernel and on the graph walk.
- **Under churn and at these sizes, the evidence supports today's shape.** No screened alternative to the exact tail, the per-segment HNSW at `alpha` 1.0, or rebuild merges passed its bars on both generated and real data, and on real embeddings the live graph at the default parameters held the recall of a rebuild over 150 rounds up to 100,000 rows ([S23](SCREEN-IDEAS.md#s23-results)).
- **The strongest candidate change is in the codes of sealed segments.** Rotated 1-bit codes with an exact rescore held 0.26 to 0.29 times the bytes per row of SQ8 and, at matched recall, read 0.99 to 1.27 times its fp32 rows ([S20 and S21](SCREEN-IDEAS.md#s20-and-s21-results), untimed). They need only a centroid per segment, which a seal or merge can set, so churn cannot make them stale between merges *(inference)*. Two engines changed their default to codes without trained codebooks: Weaviate (8-bit rotational quantization, 1.33) and Elasticsearch (BBQ at 384 dimensions or more, 9.1).
- **Not to build for this workload at 10 million (see the update above for 100 million):** product quantization and its variants (trained codebooks; [#74](https://github.com/humemai/tiervec/issues/74) is now the screen of all code widths), partition indexes (SPANN, SPFresh, ScaNN aim at sizes far above one memory; [#404](https://github.com/humemai/tiervec/issues/404) is reopened for 100 million), disk-resident graph layouts (DiskANN, Starling), GPU graphs (CAGRA, a [non-goal](ROADMAP.md#non-goals)), and LVQ or LeanVec (closed source, Intel hardware only).
- **A per-tier configuration can stay backward compatible.** New keys default to today's behaviour, so `Config.fromMap` of every stored map gives today's index, and a key that changes segment data enters the fingerprint text only when it is not at its default.
- **The cheapest open default is already measured:** `filterScanBelow` 0.02 passed its timed rule in 243 of 243 cells ([#12](https://github.com/humemai/tiervec/issues/12)) and is the default since [#272](https://github.com/humemai/tiervec/pull/272), with walk first since [#298](https://github.com/humemai/tiervec/issues/298). If an agent memory holds at most about 1,000 rows ([#263](https://github.com/humemai/tiervec/issues/263)), only the tail kernel and the size thresholds matter. The size thresholds were swept as counts in screen [S26](SCREEN-IDEAS.md#s26-results) and no other value passed; the tail kernel has not been measured.

## Comparison

| Tier | Today | Evidence | Candidate | Decided by |
|---|---|---|---|---|
| Tail | fp32 scan | Not swept | SQ8 kernel | Rank 2 |
| Small collection | fp32 scan | 1 study | SQ8 or 1-bit scan | Ranks 2, 3, 6 |
| Sealed segment | HNSW, fp32 | Screens | 1-bit codes | Rank 7 |
| Merged segment | Rebuild | Studies, screens | Insert merge | Ranks 4, 5, 9 |
| Reopened, idle | Heap fp32 | 1 screen | Mapped fp32 + codes | Rank 7 |
| Filtered | Walk, budget, scan | Timed | Scan first below 0.02 | Rank 1 |

## 1. The tiers today

### Tail

`add` writes into the active tail, a `FlatIndex`, and every search scans all of it ([DESIGN.md](DESIGN.md#exact-tail)). With `tailQuant` `NONE` the scan is fp32. With `SQ8` it scans int8 codes with one scale per vector and rescores in fp32 every row that the codes' error leaves among the best `k` (the interval bounds the error, so the hits are those of the fp32 scan up to rounding) (`BINARY` is refused for the tail). The default `AUTO` is `SQ8` for an index with `graph.sq8` whose list reaches 4 MiB of fp32 rows (1,366 rows of 768 dimensions), by the seal threshold in force or by `smallLimit` when that is larger, and reads the codes from that size on; it is `NONE` otherwise ([#722](https://github.com/humemai/tiervec/issues/722)). Once the tier holds `smallLimit` live rows, a seal freezes the tail at `tailLimit` (2,000) rows or when its oldest row is older than `tailAgeMs` (60,000 ms), and writers wait at `hardTailFactor` times `max(tailLimit, smallLimit)`, 8,000 rows with the defaults ([DESIGN.md](DESIGN.md#bounds-and-threads)).

Evidence: none for the values. The tail size and whether a small graph on the tail would pay are unmeasured, and the sweep of `smallLimit` and `tailLimit` that [#4](https://github.com/humemai/tiervec/issues/4) asks for ran as screen [S26](SCREEN-IDEAS.md#s26-results) after this proposal was written (counts only, no timing): no other value of either passed its bars, so both stay. SQ8 in the tail was measured on one laptop (`rust/examples/tailcodes722.rs`). `hardTailFactor` ran as counts in screen [S44](SCREEN-IDEAS.md#s44-results): 2 and 8 each passed rule 3 against 4 on `a10k` (a tail of half the peak with more build work, or less build work with a larger peak), so they are candidates and 4 stays until a change of default is decided on its own issue.

From the code (`TieredIndex.sealDue`): once the tier holds `smallLimit` live rows, any non-empty tail that is older than `tailAgeMs` is sealed, a tail of one row included. A memory above 1,000 rows that receives a few writes a minute therefore seals a small graph segment about once a minute, and the count rule merges them later. Screen [S26](SCREEN-IDEAS.md#s26-results) measured it, [#297](https://github.com/humemai/tiervec/issues/297).

### Small collection below `smallLimit`

Below `smallLimit` (1,000) live rows no graph is built and every search is the brute-force tail scan ([DESIGN.md](DESIGN.md#sealed-hnsw-segments)). The idea matches practice: Lucene builds no graph for a tiny segment (a threshold of 100 expected visits), and Weaviate's dynamic index starts flat and switches to HNSW above 10,000 objects by default.

Evidence: the value 1,000 is unproven. In the study of many small collections, one tier per collection answered at a p50 of 57.2 µs for 200 rows, below `smallLimit`, and 149.8 µs for 2,000 rows, at recall 1.0000, on generated data of 384 dimensions; at 10,000 collections of 20 rows it used 4.53 times the heap of one shared tier, and an empty tier held about 115 KiB, about 17 KiB since [#239](https://github.com/humemai/tiervec/pull/239) ([BENCHMARKS.md](BENCHMARKS.md#many-small-collections)). In the screen, the tier built no graph on the shapes `p20` and `p200` ([results](SCREEN-IDEAS.md#segments-against-one-graph-results)).

### Freshly sealed segment

A seal builds a `GraphIndex` from the frozen tail and seals it into a compact `SealedGraph`: HNSW with `M` 16 (32 links on layer 0), `efConstruction` 200, `alpha` 1.0, the walk in fp32 unless `graph.sq8`, and the beam `efSearch` 200 in every segment unless `splitBeam` ([DESIGN.md](DESIGN.md#tier-configuration)). Every segment of a tier uses the same parameters.

Evidence:

| Choice | Result | Source |
|---|---|---|
| `alpha` 1.2 in one pass | Recall under churn 0.023 to 0.059 lower | [S1](SCREEN-IDEAS.md#s1-results) |
| `alpha` 1.2 in two passes | Within the bar; in the library, not the default | [S4](SCREEN-IDEAS.md#s4-results) |
| The outside slot (8 draws), generated clusters | No row unreached (6,836 to 8,523 without it), but 1.186 to 1.222 times the filtered distances (bar 1.1); in the library, not the default | [S22](SCREEN-IDEAS.md#s22-results), [DESIGN.md](DESIGN.md#the-outside-slot) |
| The outside slot (8 draws), real embeddings | All four bars held in 9 cells; the graph without it lost no row either | [S23](SCREEN-IDEAS.md#s23-results) |
| `graph.sq8` at 1M on sift128 | Same recall, slower query, more memory (one run) | [#72](https://github.com/humemai/tiervec/issues/72) |
| `graph.sq8` with `MAPPED` | 0.306 times the bytes per row at 100,000 rows | [S14](SCREEN-IDEAS.md#s14-results) |
| Beam split by size, shared beam | Recall bar missed | [S10, S11](SCREEN-IDEAS.md#s10-and-s11-results) |
| Full beam in 6 segments | 1.70 and 2.33 times the p50 of one graph | [#4](https://github.com/humemai/tiervec/issues/4) |

### Merged segment

A merge rebuilds one graph from the valid rows of its inputs (`mergeMode` `REBUILD`), when there are more than `maxSegments` (2) segments, taking the `mergeFan` (2) smallest, or when the segments other than the largest hold more than `mergeTriggerRatio` (0.10) times its live rows (then all of them are merged into one), or when a segment is `deadFraction` (0.3) hidden, at most `mergeRatePerSec` (50,000) inserts per second ([DESIGN.md](DESIGN.md#merge)). `INSERT`, off by default, copies the graph of the largest input and inserts the rest. It does about half the merge work of a rebuild, but its graph gets denser over the merges and self searches at `ef` 10 lose more rows, most of which `ef` 100 finds ([results/283](https://github.com/humemai/tiervec/blob/main/results/283/README.md), 1,000,000 generated and 100,000 DBpedia rows, 20% churn, 10 merges). `GROW`, off by default, is for a tier under `graph.sq8Only`: a seal links its rows into the large graph instead of building a small segment, and a segment with `deadFraction` hidden rows is compacted by copying its graph without them; a segment that a seal beside a compaction left is folded into the large one at once. An id that comes back takes the row that it left, and the links to its old vector are dropped. Without `graph.sq8Only`, `GROW` is `INSERT`.

| Study or screen | Result | Source |
|---|---|---|
| `INSERT`, 100,000 rows, 10 generations | p50 1.09 and 1.07 times a rebuild's in the cells with deletes, so not the default | [#16 study](BENCHMARKS.md#the-study-at-100000-rows) |
| `INSERT` on the screen | Recall bar missed with seed 1 (0.0103 lower) | [S2](SCREEN-IDEAS.md#s2-results) |
| Long churn of reused graphs, generated data | Up to 8,523 rows unreached | [S6](SCREEN-IDEAS.md#s6-results) |
| Long churn of the live graph, real embeddings | No row unreached up to 100,000 rows | [S23](SCREEN-IDEAS.md#s23-results) |
| Merge work against JVector's compactor | `INSERT` 0.26 and 0.68 of a rebuild, 5.15 to 38.59 times less than the compactor, no row unreached | [#249](https://github.com/humemai/tiervec/issues/249) |
| The same, real embeddings at 100,000 rows and generated rows at 1,000,000, `ef` 10 | `INSERT` 2.00 to 79.34 times less work than the compactor and holds recall where the compactor drifts at 1M, but more rows lost by self search, growing with the merges ([#283](https://github.com/humemai/tiervec/issues/283)) | [results/249](https://github.com/humemai/tiervec/blob/main/results/249/README.md#second-run-real-data-ef-10-1m-rows) |
| `INSERT` self-search losses against in-degree, 1,000,000 generated rows and 100,000 DBpedia rows at 20% churn | Not explained by low in-degree: after ten merges the `INSERT` graph is denser than a rebuild (mean layer-0 degree 26.31 against 20.80 on the generated rows), its searches compute 1.10 and 1.05 times the distances at `ef` 10, and it loses more rows at almost every in-degree. Each merge refills the layer-0 lists of 0.78 and 0.79 of the live rows to about 32 in the repair of deleted rows, which only `INSERT` runs; two repairs that keep those lists shorter (S29, S30) lost more rows, so `INSERT` stays as it is ([#283](https://github.com/humemai/tiervec/issues/283)) | [results/283](https://github.com/humemai/tiervec/blob/main/results/283/README.md) |
| `deadFraction` 0.1, 0.2, 0.5 against 0.3, long delete-heavy churn, counts | No candidate: 0.1 and 0.5 passed on `p2000` and failed on `a10k`, and 0.2 failed on both, so 0.3 stays | [S44](SCREEN-IDEAS.md#s44-results) |
| One large plus one small segment | p50 0.47 and 0.35 of the default at recall 0.95, but the writer waited in every run | [#4](https://github.com/humemai/tiervec/issues/4) |

A seal can now run beside a long merge ([#216](https://github.com/humemai/tiervec/issues/216)), which the merge policy study of #4 did not have, and the small segments that such seals leave are merged beside it by the count rule (`maxSegments`, `mergeFan`, [#560](https://github.com/humemai/tiervec/issues/560), [DESIGN.md](DESIGN.md#sealing-beside-a-merge)); the Rust build has no seal beside a merge, so it does not pile segments up that way (`max_segments` is still not an unconditional cap: the count rule leaves segments that are more than half of `max_segment_rows`). [S24](https://github.com/humemai/tiervec/issues/161) re-screens the arms of S2, S6, S9, and S17 on the real embeddings of S23; its rules are posted and it changes no default.

### Reopened and idle tiers

`open` reads a checkpointed tier. With `vectorStorage` `HEAP` (the default before [#325](https://github.com/humemai/tiervec/issues/325); it is `AUTO` now, which chooses between this and `MAPPED` with SQ8 codes from the memory budget) the fp32 vectors are copied into the heap, and with `MAPPED` they stay in the mapped segment file, while the graph, the ids, and the SQ8 codes stay heap arrays ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#mapped-vectors)). With `MAPPED`, a tier with a directory also writes and maps each segment that it seals, merges, or rebuilds ([#327](https://github.com/humemai/tiervec/issues/327)); a segment built without a directory stays on the heap until the next `open`.

Evidence: a walk of fp32 vectors took 0.92 to 1.40 times as long on mapped rows ([BENCHMARKS.md](BENCHMARKS.md#the-cost-of-a-row-copy)). At 100,000 rows of 768 dimensions, mapped vectors without codes held 266 to 271 bytes per live row and with SQ8 codes 1,178 to 1,184 ([S14](SCREEN-IDEAS.md#s14-results)). A cold open plus the first search of an idle tier took 1.2 to 6.6 ms at p50 for 20 to 2,000 rows, and a `checkpoint` 26.1 to 26.6 ms, measured before an unchanged checkpoint stopped writing ([BENCHMARKS.md](BENCHMARKS.md#many-small-collections), [#226](https://github.com/humemai/tiervec/issues/226)). Neither setting is recommended yet: resident memory and time are unmeasured ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#sq8-codes-with-mapped-vectors-not-measured-yet)).

### Filtered search

The tails are always scanned whole. In a segment, a `SizedIdFilter` that allows at most `ef` ids is scanned exactly; otherwise the walk runs with a budget of `max(50 * ef, rows / 20)` visits, and a walk that its budget stops is replaced by an exact scan ([DESIGN.md](DESIGN.md#segment-graphs)). With `filterScanBelow` above 0 (default 0.02 since [#272](https://github.com/humemai/tiervec/pull/272); 0 is off), a walk that has asked the filter more than 5 times `ef` and has not ended takes a sample of 256 rows, and a sampled share at or below the threshold is scanned exactly (walk first, since [#298](https://github.com/humemai/tiervec/issues/298)). A segment with hidden rows takes this path even without a filter.

| Study or screen | Result | Source |
|---|---|---|
| Scan when the budget stops a walk | Passed, in the library | [S15](SCREEN-IDEAS.md#s15-results) |
| Walk against scan first, real embeddings | At shares up to 0.02 a scan first had a 2.4 to 62.7 times lower p50 | [S19](SCREEN-IDEAS.md#s19-results) |
| `filterScanBelow` 0.02 against 0, timed | Passed in 243 of 243 cells: none slower, none more than 0.001 lower in recall | [#12](https://github.com/humemai/tiervec/issues/12) |
| `filterScanBelow` 0.02 with walk first against 0, timed, both ports | Passed in 60 of 60 cells per port, also with filters that allow exactly the rows nearest the query: none slower, none more than 0.001 lower in recall | [#298](https://github.com/humemai/tiervec/issues/298), [results/298w](https://github.com/humemai/tiervec/blob/main/results/298w/README.md) |
| ACORN-1 and NaviX walks | Parked (missed a correctness bar: recall), with and without hidden rows | [S7, S8](SCREEN-IDEAS.md#s7-and-s8-results), [S16](SCREEN-IDEAS.md#s16-results) |
| Filtered walks across clusters, real embeddings | 0.906 to 0.978 ended in a scan, all by the budget | [S23](SCREEN-IDEAS.md#s23-results) |

Two limits of the timed result: a scan first asks the filter about every row, and in the least favorable cell up to 0.02 it stays ahead only while one filter call costs less than about 32 ns ([S19](SCREEN-IDEAS.md#s19-results)); and no tier with rows in its tail and no 1,000,000-row cell was timed.

### Not a tier: `IvfIndex`

`IvfIndex` (k-means lists, lazy training, a background retrain on drift) exists as a standalone index with no file format, and is not a segment type of the tier ([DESIGN.md](DESIGN.md#ivf-index), [#19](https://github.com/humemai/tiervec/issues/19)). Whether it should be one is the study of [#404](https://github.com/humemai/tiervec/issues/404), which starts with the counting screen [S32](SCREEN-IDEAS.md#the-ivf-screen).

## 2. Candidate methods per tier

Each table gives the claim from the source, the credibility grade, what tiervec tested, and the fit for heavy churn and small collections. The projects behind them, with licence and activity, are under [Projects named](#projects-named).

### Graph indexes

| Method | Claim | Grade | Tested here | Fit |
|---|---|---|---|---|
| [HNSW](https://arxiv.org/abs/1603.09320) | Incremental multi-layer graph with logarithmic scaling (abstract) | TPAMI, 3,054 citations | It is the segment graph; S1 to S23 | Fits sealed and merged segments; deletes need marks or repair |
| [Vamana, DiskANN](https://proceedings.neurips.cc/paper_files/paper/2019/file/09853c7fb1d3f8ee67a61b6bf4a7f8e6-Paper.pdf) | Robust prune with `alpha`; a billion points from 64 GB and an SSD | solid | The prune is `graph.alpha`: S1 and S9 parked on generated data (missed a correctness bar), S4 adopted | The prune fits; the SSD layout aims at data far above memory *(inference)* |
| [NSG](https://arxiv.org/abs/1707.00143) | Connectivity, low out-degree, short search paths (abstract) | PVLDB, 671 citations | Its spanning tree as S12: no row unreached, mean recall bar missed | Built over a whole data set, so a candidate for a rebuild merge only *(inference)* |
| [CAGRA](https://arxiv.org/abs/2308.15136) | Parallel graph build and search on GPUs (abstract) | ICDE, 142 citations | No | Built on GPUs; context, not a candidate |
| [SymphonyQG](https://arxiv.org/abs/2411.12229) | Quantization codes of a node's neighbors stored with its list, no final rerank (abstract) | Proc. ACM Manag. Data, 42 citations; code archived | No | Every list rewrite moves codes, so only for immutable segments *(inference)* |

JVector ships the same idea as fused PQ and fused ASH ([README](https://github.com/datastax/jvector#readme), *(claim)*).

### Partition indexes

| Method | Claim | Grade | Tested here | Fit |
|---|---|---|---|---|
| [IVF with PQ](https://doi.org/10.1109/TPAMI.2010.57) | k-means lists, probe the nearest (not read) | TPAMI, 4,036 citations | `IvfIndex` exists; not on the churn ([#19](https://github.com/humemai/tiervec/issues/19)) | Needs training; at a few thousand rows a probe costs about what a scan does *(inference)* |
| [SPANN](https://arxiv.org/abs/2111.08566) | Centroids in memory, posting lists on SSD, billion scale (abstract) | solid | No | Built for SSD and billions |
| [SPFresh](https://arxiv.org/abs/2410.14452) | In-place updates by splitting and reassigning partitions | solid | No | Billion scale with 1% daily updates |
| [ScaNN](https://proceedings.mlr.press/v119/guo20h.html), [SOAR](https://arxiv.org/abs/2404.00774) | Anisotropic quantization loss; spilled assignments with amplified residuals (abstracts) | ICML 2020 and NeurIPS, 39 citations for SOAR | No | Trained partitions and codebooks, which drift degrades unless retrained |

Of the newer partition work (UBIS, Quake, MicroNN, PrairieFire), MicroNN is the one that bears on tight memory.

### Quantization

| Method | Claim | Grade | Tested here | Fit |
|---|---|---|---|---|
| SQ8, one scale per vector (tiervec) | No training, so churn cannot make it stale | - | S14 passed; #72 one run | Fits every tier; adds bytes while fp32 stays |
| [PQ](https://doi.org/10.1109/TPAMI.2010.57), [OPQ](https://doi.org/10.1109/TPAMI.2013.240) | Trained subspace codebooks; OPQ adds a learned rotation (not read) | TPAMI, 4,036 and 568 citations | No; [#74](https://github.com/humemai/tiervec/issues/74): none unless the SQ8 screen shows a need | Codebooks retrained per merge and degraded by drift ([DeDrift](https://arxiv.org/abs/2308.02752)) |
| [RaBitQ](https://arxiv.org/abs/2405.12497), [extended RaBitQ](https://arxiv.org/abs/2409.09913) | D-bit codes with an error bound; more bits per dimension in the extension | solid | 1 bit: S20, S21 passed, untimed; more bits not tried | Needs one centroid per segment; best candidate for segments |
| [LVQ](https://arxiv.org/abs/2304.04759), [LeanVec](https://arxiv.org/abs/2312.16335) | Per-vector scaled codes; LeanVec adds a linear projection (abstracts) | LVQ solid; LeanVec TMLR, 19 citations, closed source | No | Both closed source and for Intel hardware only ([SVS README](https://github.com/intel/ScalableVectorSearch#readme)); LVQ's per-vector scale is what SQ8 already does, without the centering *(inference)* |
| Sign bits (`Quant.BINARY`) | One bit per dimension, thresholds frozen after calibration | - | [#73](https://github.com/humemai/tiervec/issues/73); `ham` in S20 | Weaker than RaBitQ-style codes in S20; frozen thresholds drift |

What S20 and S21 measured, at 100,000 DBpedia embeddings with one graph, mapped vectors, and an exact fp32 rescore ([results](SCREEN-IDEAS.md#s20-and-s21-results)): rotated 1-bit codes read 0.99 to 1.27 times the fp32 rows of SQ8 at matched recall, and the variant that rescores only while the error bound allows it read 0.19 to 0.95 times. A centroid taken from 512 rows of one cluster cost at most 0.0026 of recall at `ef` 100 or more. The sign bits of `Quant.BINARY` read 1.86 to 1.93 times the fp32 rows of SQ8 at 0.99 on 768 dimensions, and with thresholds from one cluster lost up to 0.0199 of recall there. Nothing was timed, and the screen had no updates, deletes, filters, or several segments.

What shipping software uses (documentation of the named version; figures are *(claim)*):

| Software | Codes | Default | Source |
|---|---|---|---|
| Weaviate 1.33 | Rotational quantization, "No training phase required" | 8-bit RQ for new collections | [release post](https://weaviate.io/blog/weaviate-1-33-release), 2025-10-02 |
| Elasticsearch 9.1 | BBQ, Lucene's binary codes | BBQ at 384 dimensions or more | [post](https://www.elastic.co/search-labs/blog/elasticsearch-9-1-bbq-acorn-vector-search), 2025-07-29 |
| Lucene | 4-bit and 8-bit scalar, binary formats with a centroid | Not checked | - |
| JVector | PQ ("the stable, widely deployed way"), binary, ASH for the walk; fp32 or NVQ to rerank | Not checked | [README](https://github.com/datastax/jvector#readme) |
| DiskANN3 | PQ, MinMax, Scalar, Spherical | Not checked | [README](https://github.com/microsoft/DiskANN#readme) |
| Faiss | RaBitQ since 1.11.0 (2025-04-25) | Not checked | [release](https://github.com/facebookresearch/faiss/releases/tag/v1.11.0) |
| Milvus 2.6 | `IVF_RABITQ`, binary codes with an optional refinement (SQ6 to FP32) | Not checked | [docs](https://milvus.io/docs/ivf-rabitq.md) |
| pgvectorscale | Statistical binary quantization in StreamingDiskANN | Not checked | [README](https://github.com/timescale/pgvectorscale#readme) |

The two engines that changed their default in 2025 moved to codes without trained codebooks, not to PQ *(inference from the two posts)*.

### Disk layouts

| Method | Claim | Grade | Tested here | Fit |
|---|---|---|---|---|
| [DiskANN](https://proceedings.neurips.cc/paper_files/paper/2019/file/09853c7fb1d3f8ee67a61b6bf4a7f8e6-Paper.pdf) | Graph and full vectors on SSD, compressed vectors in memory | solid | No | A tier that does not fit in memory ([#60](https://github.com/humemai/tiervec/issues/60)), not one memory |
| [Starling](https://arxiv.org/abs/2401.02116) | A disk graph per segment with an in-memory navigation graph, for segments with little memory and disk (abstract) | Proc. ACM Manag. Data, 151 citations; code archived | No | The nearest design to tiervec's segments, for disk; `MAPPED` vectors are the cheaper step that exists *(inference)* |

Reopening an idle tier from its files already takes 1.2 to 6.6 ms at p50 for 20 to 2,000 rows, so for small memories the need is a cheap close and reopen, not an on-disk graph.

### Filtered search

| Method | Claim | Grade | Tested here | Fit |
|---|---|---|---|---|
| [ACORN](https://arxiv.org/abs/2403.04871) | Predicate subgraph traversal, any predicate (abstract) | solid | S7, S16 parked (missed the recall bar at a share of 0.01) | Lucene, Elasticsearch 9.1, and Qdrant ship ACORN-style search; on tiervec's graphs it lost recall |
| [Filtered-DiskANN](https://harsha-simhadri.org/pubs/Filtered-DiskANN23.pdf) | Labels built into the graph | solid | No | Needs labels at build; the host's filter is an id predicate, and filter-aware construction is out of scope of [#12](https://github.com/humemai/tiervec/issues/12) |
| [NaviX](https://arxiv.org/abs/2506.23397) | Adaptive rule per step, inside a graph database (abstract) | caution | S8, S16 parked (missed the recall bar) | As ACORN |
| Scan below a share | Qdrant, Lucene, and tiervec answer small or costly filters exactly | documentation | S19 and the timed #12 study passed | Fits every segment; the default waits for [#272](https://github.com/humemai/tiervec/pull/272) |

### Updatable graphs

| Method | Claim | Grade | Tested here | Fit |
|---|---|---|---|---|
| [FreshDiskANN](https://arxiv.org/abs/2105.09613) | Stable recall over update cycles with `alpha` above 1 and batch consolidation | caution | `consolidate()` exists; S1, S4, S6, S9 | tiervec's live graph repairs with `consolidate()`; it lost rows on generated data (S6) and none on real data (S23) |
| [IP-DiskANN](https://arxiv.org/abs/2502.13826) | Each delete repaired in place with a few new edges | caution | No | Candidate for the live graph and `INSERT` merges; DiskANN3 ships it |
| [SPFresh](https://arxiv.org/abs/2410.14452) | In-place partition updates | solid | No | Billion scale |
| Segments, row marks, rebuild merges (tiervec) | Matches SingleStore-V, Milvus, and Lucene | - | All screens | Today's design |

Users of other libraries report the failure that these methods target: "Live records become unreachable by query() after deletes and upserts" ([Chroma #7758](https://github.com/chroma-core/chroma/issues/7758)), and JVector graphs that "routinely contain nodes that are unreachable" ([JVector #804](https://github.com/datastax/jvector/issues/804); fixed for graphs that go through `cleanup()` by [JVector #863](https://github.com/datastax/jvector/pull/863) on 2026-12-01, while deletes without `cleanup()` and compaction are not covered by it). Both are single voices.

Intel's SVS documents a streaming benchmark against FreshVamana and hnswlib with delete consolidation up to 17.7 times faster and stable recall *(claim)* ([benchmark page](https://intel.github.io/ScalableVectorSearch/benchs/dynamic.html)); the page does not say which codes that run used, and hnswlib has no consolidation step to compare.

### What each tier can use

| Tier | Use now | Screen or time next | Do not build |
|---|---|---|---|
| Tail | fp32 scan | SQ8 kernel (exists) | A graph on the tail |
| Small collection | fp32 scan | SQ8 or 1-bit scan with rescore | Graphs, partitions |
| Sealed segment | HNSW, `alpha` 1.0, fp32 | 1-bit codes per segment; a flat segment below a size | OPQ, LeanVec, CAGRA (PQ and IVF: see the update at the top) |
| Merged segment | Rebuild | `INSERT`; in-place delete repair | SPANN, SPFresh |
| Reopened, idle | Heap | `MAPPED` with codes | DiskANN or Starling layouts before #60 |
| Filtered | Walk, budget, scan | Scan first below 0.02 | Filter-aware walks (parked), label graphs |

## 3. A configuration shape per tier (proposal)

Nothing below exists. It shows how per-tier choices could be configured without breaking a stored definition.

### Compatibility rules

1. **Today's behaviour is the default of every new key.** `Config.defaults()` and `Config.fromMap` of an empty map give today's index, and so does a map that a 0.1.x host stored, which has none of the new keys. No existing key is renamed or given an alias, so `toMap()` stays one key per setting.
2. **A key that changes segment data is protected by the file, not by the map.** `fromStoredMap` reports an unknown key and ignores it, so that a downgrade opens ([DESIGN.md](DESIGN.md#configuration-as-a-map)). That is right for policy and search keys. For a key such as `graph.bits`, the segment would hold a new section marked required, which an older reader refuses ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#versioning-and-compatibility)), so a downgrade fails at `open` and the host rebuilds from its rows, as with any file that a reader does not understand *(inference)*.
3. **The fingerprint text grows only off the default.** Today it is `tiervec-fingerprint=1;dim=...;metric=...;idBytes=8;graph.M=...;graph.efConstruction=...;graph.alpha=...;graph.sq8=...;layer0=csr`. A data key would append `;graph.bits=1` after `layer0=csr` only when it is not 0 (`graph.outsideDraws` is the first key that does it, but it comes before `layer0=csr`: `...;graph.sq8=...;graph.outsideDraws=8;layer0=csr`, and its segment files need no field because the entry is an ordinary neighbor), so the text and the SHA-256 of every existing configuration stay the same. The manifest would record the same field, so that `open` compares it as it compares `graph.sq8`.
4. **Search-time keys stay reconfigurable, the rest refused,** as `reconfigure` does today for `graph.efSearch` and `splitBeam`.
5. **One set of build parameters per tier.** Per-segment build parameters stay out of scope, as in [#4](https://github.com/humemai/tiervec/issues/4), so the fingerprint stays a property of the tier.

### Keys

"Exists" keys keep their meaning; "new" keys are the proposal. Each new key would come with the study that sets its default (section 4), in its own pull request.

| Key | Tier | Default | Fingerprint | Rank |
|---|---|---|---|---|
| `tailQuant` (exists) | Tail, small | `AUTO` | No | 2 |
| `smallLimit`, `tailLimit`, `tailAgeMs`, `hardTailFactor` (exist) | Tail, small | 1000, 2000, 60000, 4 | No | 3, 6 |
| `seal.graphMinRows` (new) | Sealed | 0: every seal builds a graph | No; the file says its kind | 3 |
| `graph.M`, `graph.efConstruction`, `graph.alpha`, `graph.sq8` (exist) | Sealed, merged | 16, 200, 1.0, false | Yes, as today | 4, 7 |
| `graph.outsideDraws` (exists since [#315](https://github.com/humemai/tiervec/issues/315)) | Sealed, merged | 0: no outside entry | Only when not 0 | 4 |
| `graph.fp16` (exists since [#568](https://github.com/humemai/tiervec/issues/568)) | Sealed, merged | false: the fp32 copy | Only when true, after `graph.outsideDraws` | 4 |
| `graph.bits` (new) | Sealed, merged | 0: no 1-bit codes | Only when not 0 | 7, 10 |
| `graph.rescore` (new) | Sealed, merged | `ALL`: every `ef` result in fp32 | No, search time | 7 |
| `graph.efSearch`, `compactEfSearch`, `splitBeam` (exist) | Search | 200, 80, true | No | 9 |
| `mergeMode` (exists) | Merged | `REBUILD` | No | 4, 5 |
| `merge.deleteRepair` (new) | Merged, live graph | `NONE` | No | 8 |
| `maxSegments`, `mergeFan`, `mergeTriggerRatio`, `deadFraction`, `mergeRatePerSec` (exist) | Merged | 2, 2, 0.10, 0.3, 50000 | No | 9 |
| `maxSegmentRows` (exists since [#322](https://github.com/humemai/tiervec/issues/322), [Segment size](DESIGN.md#segment-size)) | Sealed and merged | 0 (automatic: from the dimension and the memory budget) | No | 9 |
| `vectorStorage` (exists; new value `MAPPED_WRITTEN`) | Reopened | `AUTO` since #325 (`HEAP` before) | No | 7 |
| `filter.scanBelow` (new key for the method) | Filtered | 0.02 with walk first, the method's default today | No, search time | 1 |

Notes on the new keys:

- `seal.graphMinRows`: a seal of fewer rows would write a flat segment (codes optional, no graph), which the next merge folds in. It needs a segment kind that the format does not have ("Formats for the flat tail" is listed as left out in [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#what-the-first-cut-leaves-out)), so it is the largest change here.
- `graph.bits` and `graph.rescore`: the scope that [#164](https://github.com/humemai/tiervec/issues/164) recommends as option B, a centroid per segment set at seal and merge, the rescore of all `ef` results first and the error bound (`BOUND`) later. `graph.sq8=true` together with `graph.bits` above 0 would be refused: one code per segment.
- `MAPPED_WRITTEN`: also map the segments that a running tier writes, after the checkpoint that writes them, which item 2 of [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#sq8-codes-with-mapped-vectors-not-measured-yet) says needs its own issue.
- `filter.scanBelow`: today `filterScanBelow(fraction)` is a method and not in the map, so a host has to set it after every `open`. As a key it would follow the method's default, 0.02 with walk first (#12, #298).

Not proposed: presets such as a "small" profile (they hide which setting changed), keys for the filter visit budget (S23 shows that the budget decides most filtered walks on real data, so it is a policy to study before it becomes a knob), per-segment build parameters, product quantization, and IVF or disk segment types.

## 4. Studies that would decide the open defaults

Cheapest first. Every screen runs on generated data and on the real-data pool of S23 ([#270](https://github.com/humemai/tiervec/issues/270)): the generated clusters share almost no graph edges (0.0001 to 0.0008 of edges between clusters at the last checkpoint of S22, against 0.2725 to 0.3691 on real embeddings in S23), so a default changes only on a result that holds on real data and in a timed run. Each needs its rules posted before its first run. A CI screen sets `strategy.max-parallel` so that it does not hold the shared runners.

| Rank | Study | Decides | Kind | Status |
|---|---|---|---|---|
| 1 | None more | `filterScanBelow` | Decision | Default since [#272](https://github.com/humemai/tiervec/pull/272); walk first since [#298](https://github.com/humemai/tiervec/issues/298) |
| 2 | Tail kernel: SQ8 against fp32 | `tailQuant`, rescore factor | Timed, short | Not registered |
| 3 | Size thresholds and seals by age | `smallLimit`, `tailLimit`, `tailAgeMs`, `seal.graphMinRows` | Screen | Ran ([S26](SCREEN-IDEAS.md#s26-results)): no other value passed; the seal by age makes tiny segments, [#297](https://github.com/humemai/tiervec/issues/297) |
| 4 | S24: reuse arms on real data | `mergeMode`, `alpha` | Screen | Ran ([S24](https://github.com/humemai/tiervec/blob/main/results/161/s24.txt)): on real embeddings `alpha` 1.0 and 1.2 keep every row reached and recall within a few thousandths of a rebuild; `alpha` stays 1.0 ([#161](https://github.com/humemai/tiervec/issues/161), closed) |
| 5 | Compactor comparison, second run | `mergeMode`, [#78](https://github.com/humemai/tiervec/issues/78) | Screen | Ran ([results/249](https://github.com/humemai/tiervec/blob/main/results/249/README.md#second-run-real-data-ef-10-1m-rows)) |
| 6 | Exact scan against one graph | `smallLimit` | Timed | After 3 |
| 7 | SQ8 with mapped fp32, and a 1-bit prototype | `graph.sq8`, `graph.bits`, `vectorStorage` | Timed, long | Waits for the answer on [#164](https://github.com/humemai/tiervec/issues/164) |
| 8 | In-place deletion with a control | `merge.deleteRepair` | Branch, screen | Not needed: S24 shows no loss on real data, and S25 (in-place delete) failed its write-cost bar ([#161](https://github.com/humemai/tiervec/issues/161)) |
| 9 | Merge policy with seals beside merges | `maxSegments`, `mergeFan`, ratio, `splitBeam` | Timed, long | Ran: the default 2, 2, 0.10 with `splitBeam` true was chosen in [#353](https://github.com/humemai/tiervec/pull/353) (closes [#4](https://github.com/humemai/tiervec/issues/4)) |
| 10 | 2-bit and 4-bit codes | `graph.bits` | Screen, then timed | After 7 |

1. **`filterScanBelow`.** The timed rule passed: no cell slower or lower in recall, and every cell at shares up to 0.01 faster by p50. What it does not cover is listed on #12 (more search threads, 1,000,000 rows, rows in the tail, costlier filters). Nothing more needs to run before the decision.
2. **Tail kernel.** p50 and recall@10 of the tail scan in fp32 and in SQ8 with rescore factors 2, 5, and 10, at 500, 2,000, and 8,000 rows (the default limits), on DBpedia at 768 and 1536 dimensions and on generated data. One timed JVM per cell as in the #12 studies. This is the whole index for a collection below `smallLimit`, so it matters most if #263 confirms small memories.
3. **Size thresholds.** The runbook shapes `p200`, `p2000`, and `a10k` with `smallLimit` 250, 1,000, and 4,000, `tailLimit` 500, 2,000, and 8,000, and `tailAgeMs` 60,000 and 0, plus a slow write rate at which seals by age happen. Columns: distances per search, rows built per written row, segments, bytes held, and recall under churn. It shows where graphs pay in work, not in time.
4. **S24.** Already registered: `INSERT`, the live graph, and `alpha` 1.2 over the long churn on the real pool, at 10,000, 30,000, and 100,000 rows. The S23 comment estimated about 4.5 hours of CI for the insert merge alone on 9 cells.
5. **#249, second run.** Ran: real embeddings at `ef` 10, and 1,000,000 generated rows. `INSERT` was cheaper than the compactor in every cell and held recall where the compactor drifted, and it showed a weakness of its own, rows lost by self search growing with the merges (#283).
6. **Exact scan against one graph.** Timed p50 at matched recall@10 of 0.95 and 0.99 between the exact scan and one sealed graph from 1,000 to 20,000 rows at 384, 768, and 1536 dimensions, with the graph build cost per written row from rank 3 added at the churn rates of the runbook. Counts do not decide this: a scan reads vectors in order and a walk does not ([#12](https://github.com/humemai/tiervec/issues/12)).
7. **Segment codes.** The timed measurement that #164 asks for (float32 and SQ8, each with `HEAP` and `MAPPED`, at 100,000 and 1,000,000 rows of 768 and 1536 dimensions, heap and resident bytes per row, p50 at matched recall), with the 1-bit kernel prototyped in the benchmark if option B is chosen.
8. **In-place deletion.** The IP-DiskANN variant and its control at the same distance spend. On real data S23 found nothing to repair in the live graph, so this runs only if S24 finds a loss there.
9. **Merge policy.** The #4 study again, now that a seal can run beside a long merge. Its first run was 80 timed runs from 2026-11-28 20:39 to 2026-11-29 11:56 UTC.
10. **More bits.** Extended RaBitQ at 2 and 4 bits per dimension, and a query reduced to a few bits, judged by recall on the graph as S20 was.

### How the memory size changes the order

Whether an agent memory holds hundreds, thousands, or millions of rows is an assumption ([#263](https://github.com/humemai/tiervec/issues/263)); questions to Mem0, cognee, and Graphiti were asked there on 2026-11-30.

| Rows per collection | What answers searches | Studies that matter |
|---|---|---|
| Up to `smallLimit` (1,000) | The exact tail only; no graph, code, or merge runs | 2, 3 (rank 1 does not apply: tails are always scanned exactly) |
| 1,000 to 100,000 | Tail and a few segments | 1, 3 to 6, 9 |
| 1,000,000 or more ([#60](https://github.com/humemai/tiervec/issues/60)) | Many segments; memory per row decides | 7, 10, then partition and disk layouts ([#19](https://github.com/humemai/tiervec/issues/19)); at 100,000,000 the code widths ([#74](https://github.com/humemai/tiervec/issues/74)) and IVF ([#404](https://github.com/humemai/tiervec/issues/404)) |

If real memories are small, ranks 2 and 3 move ahead of everything else, and the fixed cost of one tier ([#227](https://github.com/humemai/tiervec/issues/227), [#226](https://github.com/humemai/tiervec/issues/226)) matters more than any code or graph setting *(inference)*.

## The case against a per-tier policy

- **Most memories may never leave the tail.** If one memory holds a few hundred rows, a graph is never built, and keys for segment codes, merges, and filtered walks are configuration that most hosts never reach *(inference)*.
- **Every key widens the test matrix.** The fast tests, the slow tests, the scalar twin, the crash tests, and the format tests would each have to cover every value that changes data.
- **One updatable graph may do without tiers.** DiskANN3 claims real-time updates with stable recall and "no merges, rebuilds, patches needed" ([README](https://github.com/microsoft/DiskANN#readme), *(claim)*). No arm compares it with the tier.
- **Shipping engines ask users for less.** Weaviate and Elasticsearch changed one default code for all users rather than exposing a choice per stage *(inference from their posts)*.
- **The candidates are untimed.** S14, S20, S21, and S23 passed as screens only.

## What this changes

| Plan or open decision | Recommendation |
|---|---|
| `filterScanBelow` default ([#12](https://github.com/humemai/tiervec/issues/12), [#272](https://github.com/humemai/tiervec/pull/272)) | Decided: 0.02 ([#272](https://github.com/humemai/tiervec/pull/272)), with walk first ([#298](https://github.com/humemai/tiervec/issues/298)) |
| 1-bit codes ([#164](https://github.com/humemai/tiervec/issues/164)) | Option B, scoped as `graph.bits` with a centroid per segment |
| Product quantization ([#74](https://github.com/humemai/tiervec/issues/74)) | At 10 million: keep the decision; nothing here favors trained codebooks under churn. Since 2026-12-17 the issue screens every code width, 4-bit fast-scan PQ included, for the 100M tier |
| Sign bits ([#73](https://github.com/humemai/tiervec/issues/73)) | Document `BINARY` as the flat-index code, and put no new work into frozen thresholds |
| Size thresholds ([#4](https://github.com/humemai/tiervec/issues/4)) | Run ranks 2 and 3 before the next merge-policy study |
| Graph reuse ([#161](https://github.com/humemai/tiervec/issues/161)) | S24 first; in-place deletion only if it shows a loss |
| Generated data ([#270](https://github.com/humemai/tiervec/issues/270)) | Run every rank on both data |
| IVF segments ([#19](https://github.com/humemai/tiervec/issues/19)), team scale ([#60](https://github.com/humemai/tiervec/issues/60)) | No change |
| Memory size ([#263](https://github.com/humemai/tiervec/issues/263)) | Until it is answered, run ranks 2 and 3 before rank 7 |
| The keys of section 3 | Add one at a time, with the study that sets its default |

## Not found and not covered

- Searched and not found: current Milvus documentation of how growing segments are searched (only [design proposals](https://wiki.lfaidata.foundation/x/KADOAw) and an [old discussion](https://github.com/milvus-io/milvus/discussions/5023) came up), documentation of the delete consolidation of SVS's dynamic index, and which codes SVS's streaming benchmark used.
- Not reached: the Semantic Scholar records of Starling, SymphonyQG, and ScaNN at the first try (rate limit); Starling and SymphonyQG came from a second query, and ScaNN's venue is from its [proceedings page](https://proceedings.mlr.press/v119/guo20h.html), with no citation count.
- Not read beyond the abstract: HNSW, NSG, CAGRA, ScaNN, SOAR, LeanVec, Starling, SymphonyQG. No reproduction was searched for the papers.
- Not covered: GPU indexes beyond CAGRA as context, sparse and multi-vector search, learned indexes, and range filters.

## Projects named

Read from GitHub on 2026-11-30 by a script. "Open" counts open issues and pull requests together, and commits are those on the default branch since 2026-09-01. The date flags apply the `archived`, `dormant`, `quiet`, and `old-release` rules. ScaNN lives in the `google-research` repository, so its commit figures are that repository's; its PyPI package `scann` was last released as 1.4.2 on 2025-08-29.

<!-- projects:begin -->
| Project | Licence | Latest GitHub release | Last commit | Commits since 09-01 | Open | Date flags |
|---|---|---|---|---|---|---|
| [Lucene](https://github.com/apache/lucene) | Apache-2.0 | releases/lucene/10.6.0 (2026-10-30) | 2026-11-30 | 100 or more | 2,744 | - |
| [JVector](https://github.com/datastax/jvector) | Apache-2.0 | 4.1.0-rc.1 (2026-11-23) | 2026-11-29 | 68 | 52 | - |
| [DiskANN (DiskANN3)](https://github.com/microsoft/DiskANN) | MIT | v0.62.0 (2026-11-12) | 2026-11-27 | 100 or more | 198 | - |
| [hnswlib](https://github.com/nmslib/hnswlib) | Apache-2.0 | v0.10.0-rc.2 (2026-09-14) | 2026-09-14 | 8 | 318 | - |
| [Faiss](https://github.com/facebookresearch/faiss) | MIT | v1.16.0 (2026-11-10) | 2026-11-25 | 100 or more | 412 | - |
| [Qdrant](https://github.com/qdrant/qdrant) | Apache-2.0 | v1.20.2 (2026-11-16) | 2026-11-16 | 100 or more | 896 | - |
| [Milvus](https://github.com/milvus-io/milvus) | Apache-2.0 | v3.0.7 (2026-11-30) | 2026-11-30 | 100 or more | 1,551 | - |
| [Weaviate](https://github.com/weaviate/weaviate) | not detected | v1.41.0 (2026-11-23) | 2026-11-30 | 100 or more | 909 | - |
| [Elasticsearch](https://github.com/elastic/elasticsearch) | not detected | v9.4.10 (2026-11-23) | 2026-11-30 | 100 or more | 6,731 | - |
| [pgvectorscale](https://github.com/timescale/pgvectorscale) | PostgreSQL | 0.9.1 (2026-09-04) | 2026-10-14 | 15 | 20 | - |
| [Intel SVS](https://github.com/intel/ScalableVectorSearch) | Apache-2.0 | v0.5.1 (2026-11-02) | 2026-11-25 | 50 | 83 | - |
| [cuVS (CAGRA)](https://github.com/NVIDIA/cuvs) | Apache-2.0 | v26.10.00 (2026-10-08) | 2026-11-24 | 100 or more | 859 | - |
| [RaBitQ-Library](https://github.com/VectorDB-NTU/RaBitQ-Library) | Apache-2.0 | v0.9.0 (2026-11-23) | 2026-11-27 | 100 or more | 4 | - |
| [RaBitQ (paper code)](https://github.com/gaoj0017/RaBitQ) | Apache-2.0 | none on GitHub | 2026-04-22 | 0 | 0 | `quiet`, `old-release` |
| [Extended-RaBitQ (paper code)](https://github.com/VectorDB-NTU/Extended-RaBitQ) | Apache-2.0 | none on GitHub | 2026-03-30 | 0 | 1 | `archived`, `quiet`, `old-release` |
| [SPTAG (SPANN)](https://github.com/microsoft/SPTAG) | MIT | none on GitHub | 2026-09-29 | 1 | 144 | `old-release` |
| [SPFresh](https://github.com/SPFresh/SPFresh) | MIT | none on GitHub | 2025-05-31 | 0 | 9 | `dormant`, `old-release` |
| [ACORN (paper code)](https://github.com/guestrin-lab/ACORN) | MIT | none on GitHub | 2025-03-06 | 0 | 14 | `dormant`, `old-release` |
| [NSG (paper code)](https://github.com/ZJULearning/nsg) | MIT | none on GitHub | 2025-09-26 | 0 | 11 | `dormant`, `old-release` |
| [Starling (paper code)](https://github.com/zilliztech/starling) | not detected | none on GitHub | 2024-09-04 | 0 | 2 | `archived`, `dormant`, `old-release` |
| [SymphonyQG (paper code)](https://github.com/gouyt13/SymphonyQG) | Apache-2.0 | none on GitHub | 2025-06-18 | 0 | 0 | `archived`, `dormant`, `old-release` |
| [NaviX (paper code, Kuzu fork)](https://github.com/gaurav8297/kuzu) | MIT | none on GitHub | 2025-10-30 | 0 | 0 | `dormant`, `old-release` |
| [ScaNN (in google-research)](https://github.com/google-research/google-research) | Apache-2.0 | none on GitHub | 2026-11-27 | 90 | 2,025 | `old-release` |
<!-- projects:end -->

## Sources

"Abstract" means the abstract as arXiv serves it. "Passages" and "Searched" give how much of the source was read and how far it was searched.

| Source | Read |
|---|---|
| HNSW, NSG, CAGRA, ScaNN, SOAR, LeanVec, Starling, SymphonyQG, and the abstracts of RaBitQ, extended RaBitQ, LVQ, SPANN, SPFresh, FreshDiskANN, IP-DiskANN, ACORN, and NaviX | Abstract |
| PQ, OPQ | Semantic Scholar record only, so their claims are marked "not read" |
| Weaviate 1.33 post, Elasticsearch 9.1 post, SVS streaming benchmark page, ScaNN proceedings page, pgvectorscale README, Milvus `IVF_RABITQ` page | Passages |
| JVector, DiskANN, and SVS READMEs, Faiss 1.11.0 release notes | Searched |
| tiervec's issues #4, #12, #72, #73, #74, #161, #164, #249, #263, and the pages they link | Whole thread |
