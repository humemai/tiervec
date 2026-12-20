# Screen ideas

New screens run on the Rust build from S46 on (the Java implementation was removed on 2026-12-17, [#649](https://github.com/humemai/tiervec/issues/649)); S1 to S45 ran on Java and stay as recorded.

Every idea for the index is listed here before its first run, with its source, what it is expected to do, and the bar it has to pass. The result is added after the run. An idea that misses its bar stays in the list as parked, with its numbers and a condition under which to try it again.

The ideas are tested in two stages ([plan on #159](https://github.com/humemai/tiervec/issues/159#issuecomment-7222822816)): many quick rounds on the [screen](AGENT-MEMORY-BENCHMARK.md#the-screen), at small sizes, and then a confirmation at larger sizes only for the ideas that pass, under rules written before that run. A screen has no timing, and its sizes and data are small and generated, so no default changes on a screen result alone.

Since 2026-12-01 ([decision on #270](https://github.com/humemai/tiervec/issues/270#issuecomment-7284245156)), every screen also runs on one real-data pool, to start with the DBpedia pool of [S23](#the-outside-slot-on-real-embeddings), and reports the share of graph edges between clusters next to its verdict. The verdicts of S1 to S18 and S22 rest on generated data only and stay as recorded, as generated-data verdicts, and a library change that rested on one of them is checked again on the pool when it is next touched.

The links to runs on this page lead to GitHub Actions, which deletes the files of a run after 90 days. The result files of the cited runs are kept in [results/screen/](../results/screen/README.md), one folder per run, with an [index](../results/screen/index.md) of what each run belongs to and which commit it ran on.

## The data of the screen

The [first run](https://github.com/humemai/tiervec/actions/runs/46041361120) used 128 dimensions with noise in all of them and queries near stored rows. It ran the exact and tier arms only, and their lowest recall was 0.999 or more at every size, so a difference between two designs had no room to show.

Harder data is chosen once, by this rule, written before any run on it. Only the baseline arms run while it is chosen (`exact`, `tier`, and `graph-a10`, the live graph at `alpha` 1.0), never an idea.

- The candidates are 768 dimensions with `--latent` 32, 64, 128, 256, and 768, in this order ([the two kinds of data](AGENT-MEMORY-BENCHMARK.md#the-runbook)).
- The choice is the first candidate at which, on `a10k` with seed 1 and the write mix, `recallLowest` of both `tier` and `graph-a10` is at most 0.97. If none is, the choice is 768.
- The chosen data, its difficulty (the `DATA` lines), and the runs of every candidate that was tried are recorded here.

### Step 1: dimensions that the noise spans

All five candidates ran on `a10k`, seed 1, on commit `d84f2c6` ([#175](https://github.com/humemai/tiervec/pull/175)), with 0 violations. Intrinsic dimension and contrast are the `DATA` line.

| `--latent` | Intrinsic dimension | Contrast | `recallLowest` of `tier` | `recallLowest` of `graph-a10` | Run |
|---|---|---|---|---|---|
| 32 | 16.5 | 2.036 | 1.0000 | 0.9990 | [46042784692](https://github.com/humemai/tiervec/actions/runs/46042784692) |
| 64 | 24.3 | 1.868 | 1.0000 | 0.9980 | [46042789843](https://github.com/humemai/tiervec/actions/runs/46042789843) |
| 128 | 34.6 | 1.766 | 0.9990 | 0.9960 | [46042794754](https://github.com/humemai/tiervec/actions/runs/46042794754) |
| 256 | 47.2 | 1.710 | 0.9980 | 0.9870 | [46042798887](https://github.com/humemai/tiervec/actions/runs/46042798887) |
| 768 | 91.3 | 1.631 | 0.9970 | 0.9850 | [46042803864](https://github.com/humemai/tiervec/actions/runs/46042803864) |

No candidate reached the threshold, so by the rule `--latent` is 768. That still leaves the baselines little room, so a second step follows.

### Step 2: clusters, written before any run of it

- At 768 dimensions with `--latent` 768, the clusters of a collection (`--clusters`, 16 on `a10k` so far) take 8, 4, and 2, in this order: with fewer clusters, more rows are near each query. 2 is the least that lets the distribution move.
- Only baselines run: `exact`, `tier`, `graph-a10`, and `tier-m1` (`tier maxSegments=1`, where every seal rebuilds all rows into one graph segment: the arm that idea S2 will be compared with).
- The choice is the first candidate at which, on `a10k` with seed 1 and the write mix, `recallLowest` of both `graph-a10` and `tier-m1` is at most 0.97. If none is, the choice is 2. The default tier is reported and does not decide: it searches several segments with a full beam each, and in step 1 at `--latent` 768 it computed 6.3 times the distances per search of `graph-a10`.

All three ran on `a10k`, seed 1, on commit `d342987` ([#176](https://github.com/humemai/tiervec/pull/176)), with 0 violations.

| `--clusters` | Intrinsic dimension | Contrast | `recallLowest` of `graph-a10` | `recallLowest` of `tier-m1` | `recallLowest` of `tier` | Run |
|---|---|---|---|---|---|---|
| 8 | 103.4 | 1.599 | 0.9530 | 0.9530 | 0.9980 | [46045542559](https://github.com/humemai/tiervec/actions/runs/46045542559) |
| 4 | 114.1 | 1.507 | 0.8560 | 0.8560 | 0.9950 | [46045546229](https://github.com/humemai/tiervec/actions/runs/46045546229) |
| 2 | 124.0 | 1.315 | 0.7750 | 0.7750 | 0.9850 | [46045549908](https://github.com/humemai/tiervec/actions/runs/46045549908) |

**The data of the screen from now on: 768 dimensions, `--latent` 768, `--clusters` 8**, the first candidate of step 2 that met the threshold. On `a10k` with seed 1 its queries have an intrinsic dimension of 103.4 and a relative contrast of 1.599. It is harder than real text embeddings are likely to be, so it stretches the designs and says little about the recall a host would see. The default tier stays close to 1 on it. The other shapes, with seed 1 on the same data settings: intrinsic dimension 9.8 and contrast 0.935 on `p20` (from 19 neighbours), 7.4 and 1.517 on `p200`, and 68.1 and 1.571 on `p2000`.

The lowest recall of `graph-a10` and `tier-m1` is at the first checkpoint, right after the load, which puts all rows into half of the clusters. A bar on `recallLowest` would so judge the load and not the churn. `results.tsv` has a new column, `recallChurnMean`, the mean recall of the ten checkpoints after the load, and the bars below use it.

## When segments lose on a shape

This is the rule for the comparison with one graph that is updated in place ([#160](https://github.com/humemai/tiervec/issues/160)). It was written on 2026-11-28, before any run of a JVector or Lucene arm. The numbers of the live graph on `a10k` were already known then ([S1](#s1-results)).

The tier here is the variant `tier`, its default settings. The challengers are `graph-a10` and `graph-a12` (the live graph), `jvector` and `jvector-a10`, and the two Lucene variants once their arm exists, `lucene` and `lucene-int8`. Tier and challengers run in the screen preset on its data above, in the same run and on one commit, with each of the seeds 1, 2, and 3.

- The rule judges a shape only if `tier` built graphs on it (`rowsBuiltPerRowWritten` above 0). Where it built none, the exact tail answers, and there are no segments to judge.
- Segments lose to a challenger on a shape if, with each of the three seeds, the challenger has 0 violations that fail a run and no search with fewer than `k` ids (`tooFewHits`, which does not fail the run of the JVector arm; this condition was added on 2026-11-28, after a CI smoke on other data showed such searches, and before any run of the arm on the data of the screen), a `recallChurnMean` that is at most 0.005 below that of `tier`, a `distancesPerSearch` that is at most that of `tier`, and a `distancesPerRowWritten` that is below that of `tier`.
- Segments lose on a shape if they lose to at least one challenger there. Every other outcome is reported as its numbers: a challenger can be better in one column and worse in another, and this rule does not rank that.
- A distance computation is not a time. A computation on quantized codes counts as one, each library runs its own kernels, and the arms run at fixed settings, not at matched recall. The write cost of Lucene includes the refresh that the replay asks for before every search, which on a shape that probes every write is one refresh per write.
- A shape that segments lose goes to a timed run, under rules written before that run. A screen changes no default.

The rule was applied to screen runs on 2026-11-28: segments lose on none of the shapes that it judges ([results](#segments-against-one-graph-results)).

## How to add an idea

1. Add a row below with its source, hypothesis, and pass bar, and the status `not run`. The bar names a shape, a column of `results.tsv`, and a number.
2. Add its variants to `java/src/bench/agent-memory-screen.variants`, or give them to the run. A change in the library is tried on its branch, as a new setting or a new arm.
3. Commit, then run the screen on that commit: `gh workflow run screen.yml --ref <branch>`.
4. Write the result and the link to the run into the row, and set the status ([below](#statuses)). Change a bar only before the first run.
5. In the same pull request, [add the result files of the run](../results/screen/README.md#add-a-run) to `results/screen/`, whether the idea passed or was parked, and name the commit of any code that is not merged ([the rule](../CONTRIBUTING.md#measurements)).

### Statuses

A bar decides whether an idea becomes a default, not whether it stays: how an idea compares can change with the library, the data, and the hosts, so an idea that misses a bar is parked, not dropped.

- `adopted`: it passed and became a default or an option of the library.
- `passed`: it passed and is not adopted yet.
- `parked`: it missed a bar. The row gives the result, the bar it missed and by how much, where its branch or patch is, and a "revisit when" condition. If the bar is a correctness bar, the status is `parked (missed a correctness bar)`.
- `not run`.

Correctness bars (wrong answers, recall or lost rows beyond the noise band, data loss) and the validity rules (an A/A control, the throttle counters, the rule written before the run, a bar changed only before the first run) stay as strict as before. A parked idea comes back only through a new run under a rule written before it.

## Ideas

| Id | Idea and source | Hypothesis | Pass bar | Status and result |
|---|---|---|---|---|
| S1 | A live graph with `alpha` 1.2. [FreshDiskANN](https://arxiv.org/abs/2105.09613) reports stable recall under churn with its repair rules for the values of `alpha` it tried except 1; [#161](https://github.com/humemai/tiervec/issues/161) | Over three replacements of the live rows, `alpha` 1.2 keeps recall better than `alpha` 1.0 | On `a10k`, with each of the seeds 1, 2, and 3: `recallChurnMean` of `graph-a12` is at least 0.005 above that of `graph-a10`, with at most 1.25 times its `distancesPerSearch` | parked (missed a correctness bar): `recallChurnMean` 0.023 to 0.059 lower with `alpha` 1.2 ([results](#s1-results)); revisit if the two passes of [S4](#s4-results), which replaced it, are ever dropped |
| S2 | Merge by insertion into the largest segment, `MergeMode.INSERT` ([#16](https://github.com/humemai/tiervec/issues/16), [#161](https://github.com/humemai/tiervec/issues/161)) | It keeps the recall of a rebuild and writes cost less graph work | On `a10k`, with each of the seeds 1, 2, and 3: `recallChurnMean` of `tier-m1-insert` is at most 0.005 below that of `tier-m1`, with at most 0.7 times its `distancesPerRowWritten` | parked (missed a correctness bar): the recall bar was missed with seed 1 (0.0103 lower); the cost bar held with every seed ([results](#s2-results)); revisit if `INSERT` merges get a new repair rule ([#283](https://github.com/humemai/tiervec/issues/283)) |
| S3 | A live graph with chunks of 64 slots. On the first data, at 20 rows, the graph held about four times the bytes per row of the tier. The cause in the code: `GraphIndex` allocates a whole chunk of 1,024 slots (`CHUNK_SHIFT` 10) for its first node, with vectors, ids, link references, states, and in-degrees for every slot, and `bytesHeld` counts it all. At 768 dimensions one chunk is 3,166,224 bytes, or 158,311 bytes for each of 20 rows before any link list | The chunk is why a small live graph takes so much memory, and chunks of 64 slots remove most of it without changing the graph | With seed 1: `bytesHeldPerRow` of `graph-a10` with `CHUNK_SHIFT` 6 is at most 1.5 times that of `tier` on `p20` and on `p200`, and on every shape of the screen its `recallChurnMean`, `distancesPerSearch`, and `distancesPerRowWritten` equal those of a run with `CHUNK_SHIFT` 10 that reports the same vector lanes | passed: 0.30 and 0.23 times the tier on `p20` and `p200`, the other columns equal ([results](#s3-results)); not merged |
| S4 | `alpha` above 1 in two passes over the candidates, as `occlude_list` of [DiskANN's code](https://github.com/microsoft/DiskANN/blob/cpp_main/src/index.cpp) does: the first pass keeps what the rule keeps at `alpha` 1, and only the room that is left goes to candidates that pass at the configured `alpha`. At `alpha` 1.0 nothing changes. [#161](https://github.com/humemai/tiervec/issues/161) | One pass at `alpha` 1.2 fills a list with the nearest candidates before it looks at the far ones ([measured](#why-alpha-12-failed)). Two passes keep the far ones, so the layer-0 graph stays connected under churn and recall at `alpha` 1.2 is no lower than at 1.0 | On the data of the screen, with each of the seeds 1, 2, and 3: on `a10k` and on `p2000`, `recallChurnMean` of `graph-a12` with the change is at least that of `graph-a10` minus 0.002, with at most 1.25 times its `distancesPerSearch`; and on `a10k`, `unreached` of `graph-a12` in `graph.tsv` is at most 10 at every checkpoint | adopted: with every seed, `recallChurnMean` of `graph-a12` was within the bar of `graph-a10` on both shapes, and no checkpoint of `a10k` had more than 1 unreached row ([results](#s4-results)); the change is in the library |
| S5 | Repair of low-degree nodes in `consolidate()`, after Lucene's [GITHUB#16552](https://github.com/apache/lucene/pull/16559): there, a node that lost a neighbor and fell below half of its limit searches from its neighbors, adds the candidates that the rule keeps beside them, and gets their reverse links. Here the loss is not asked for, because `consolidate()` already refills a list that lost a neighbor, and the low degrees measured here come from insertion: every live node with fewer than `M` layer-0 entries searches (beam `efConstruction`) and is repaired the same way | 21.6% of the rows of `graph-a10` have fewer than `M` live neighbors after the load. More ways in and out of them keep recall closer to a rebuild's over a long churn | The [long churn](#the-long-churn) with each of the seeds 1, 2, and 3: `recallChurnMean` of `graph-a10` with the repair is at least 0.005 above that of `graph-a10` without it, with at most 1.25 times its `distancesPerRowWritten` | parked: with every seed the gain bar was missed (`recallChurnMean` -0.0001 / -0.0012 / +0.0004 against `graph-a10`), at 1.041 to 1.084 times its `distancesPerRowWritten` ([results](#s5-and-s17-results)); not merged; revisit when a data set shows low-degree rows costing recall |
| S6 | The [long churn](#the-long-churn) of the live graph and of the insert merge against a rebuild of the same live rows, the test that [#161](https://github.com/humemai/tiervec/issues/161) asks for. [FreshDiskANN](https://arxiv.org/abs/2105.09613) reports falling recall and degree over cycles at `alpha` 1; Lucene measured its decay over [100 generations](https://github.com/apache/lucene/issues/16552) | A graph that lives through 15 turnovers keeps the recall of a rebuild | On `a10k` with `--turnover 15 --checkpoints 15`, with each of the seeds 1, 2, and 3: for `graph-a10` against `rebuild`, and for `tier-m1-insert` against `tier-m1`, `recallChurnMean` is at least the control's minus 0.005 and `recallFinal` at least the control's minus 0.01; and `unreached` in `graph.tsv` is at most 10, 0.1% of the live rows, at every checkpoint | parked (missed a correctness bar): `graph-a10` and `tier-m1-insert` missed the bound on unreached rows with every seed (up to 8,523 rows), and `graph-a10` also missed the mean-recall bound with seed 3; the final-recall bounds held ([results](#s6-results)); revisit when the live graph or the insert merge gets a change that keeps every row reached |
| S7 | A filter-aware walk after Lucene's ACORN-1 based search: only rows that pass are scored, and neighbors that fail are expanded to their own neighbors. [ACORN](https://arxiv.org/abs/2403.04871) (section 5.3), Lucene's [`FilteredHnswGraphSearcher`](https://github.com/apache/lucene/blob/main/lucene/core/src/java/org/apache/lucene/util/hnsw/FilteredHnswGraphSearcher.java) ([apache/lucene#14160](https://github.com/apache/lucene/pull/14160)), arm `acorn`; [#162](https://github.com/humemai/tiervec/issues/162) | On the existing graph, where the shipped walk spends distances on rows that fail, this walk keeps its recall with fewer distance computations than both the walk and a scan | The three bars of the [filter screen](#the-filter-screen), with each of the seeds 1, 2, and 3 | parked (missed a correctness bar): missed bar 1 at random 0.01 with every seed; missed bar 3 at positive 0.1 and negative 0.1 with every seed; bar 2 held ([results](#s7-and-s8-results)); revisit when filter-aware walks are screened on the real pool of [S23](#s23-results) |
| S8 | The adaptive-local walk of [NaviX](https://arxiv.org/abs/2506.23397) (section 3): at each node, the share of its neighbors that pass picks one of three rules, arm `navix`; [#162](https://github.com/humemai/tiervec/issues/162) | As S7, and because the rule follows the share near each node, it holds when the filter is correlated with the query | The three bars of the [filter screen](#the-filter-screen), with each of the seeds 1, 2, and 3 | parked (missed a correctness bar): missed bar 1 at random 0.01, positive 0.1, and negative 0.5 with every seed; missed bar 3 at negative 0.1 with every seed and at positive 0.1 with seed 3; bar 2 held ([results](#s7-and-s8-results)); revisit when filter-aware walks are screened on the real pool of [S23](#s23-results) |
| S9 | The [long churn](#the-long-churn) of the live graph at `alpha` 1.2 in two passes ([S4](#s4-results)), [proposed on #161](https://github.com/humemai/tiervec/issues/161#issuecomment-7237301893) | A graph at `alpha` 1.2 in two passes lives through 15 turnovers with the recall of a rebuild. It is not expected to: at checkpoint 10 of S4 on `a10k` its share of edges between clusters was 0.0001 to 0.0003, below the 0.0004 to 0.0006 of `alpha` 1.0, which came apart in the long churn | The bar of S6 for the live graph, at `alpha` 1.2. On `a10k` with `--turnover 15 --checkpoints 15`, with each of the seeds 1, 2, and 3: for `graph-a12` against `rebuild`, `recallChurnMean` is at least the control's minus 0.005 and `recallFinal` at least the control's minus 0.01; and `unreached` of `graph-a12` in `graph.tsv` is at most 10 at every checkpoint. The insert merge is not judged, because the long churn runs it at the default `alpha` only | parked (missed a correctness bar): `graph-a12` missed the bound on unreached rows with every seed (up to 9,213 rows), and the mean-recall bound with seed 3 (0.0060 below `rebuild`); the final-recall bound held ([results](#s9-results)); revisit with S6, when a change keeps every row reached |
| S10 | A beam for each segment by its size: the existing setting `splitBeam`, with which segment s gets max(k, ceil(`ef` × rows(s) / rows of all searched segments)) instead of `ef`. Lucene 10.6.0 also sizes its first pass over a segment by the segment's share, with a margin, and then searches again the segments whose hits all made the global top ([`AbstractKnnVectorQuery`](https://github.com/apache/lucene/blob/releases/lucene/10.6.0/lucene/core/src/java/org/apache/lucene/search/AbstractKnnVectorQuery.java)); that second pass is not part of this idea. [#4](https://github.com/humemai/tiervec/issues/4) | The full beam in every segment computes far more distances than the answer needs, and a beam by size keeps the recall of the tier. It may miss the recall bound: the distribution moves, so segments hold different clusters, and a split by size does not know which segment holds the neighbors of a query | The [segment search screen](#the-segment-search-screen), with each of the seeds 1, 2, and 3: on `a10k` and `a100k`, `recallChurnMean` of `tier-split` is at least that of `tier` minus 0.005 and its `distancesPerSearch` at most 0.6 times that of `tier`; on `p2000`, `recallChurnMean` is at least that of `tier` minus 0.005 and `distancesPerSearch` at most that of `tier`; no run has a failing violation | parked (missed a correctness bar): with every seed, recall below `tier` by 0.1069 to 0.1137 on `a10k` and 0.3386 to 0.3409 on `a100k`; the distance bounds held ([results](#s10-and-s11-results)); revisit if Lucene's second pass over the segments whose hits all made the top is added |
| S11 | One beam over all segments (`sharedBeam`, new, off by default): the walks of the segments take turns, always the one whose nearest candidate is nearest of all, and a walk ends when that candidate is farther than both the `ef`-th nearest row found in all segments and the `k`-th nearest row found in its own. The shared queue and the floor per segment follow Lucene's [`MultiLeafKnnCollector`](https://github.com/apache/lucene/blob/releases/lucene/10.6.0/lucene/core/src/java/org/apache/lucene/search/knn/MultiLeafKnnCollector.java), whose greediness of 0.9 leaves a tenth of the beam to each segment on its own (here `k` 10 of `ef` 100), and which Elastic [describes](https://www.elastic.co/search-labs/blog/multi-graph-vector-search) as faster at slightly lower recall. [#4](https://github.com/humemai/tiervec/issues/4) | The work goes to the segments that hold rows near the query, and the walks of the others end early, so the recall stays near that of the tier with far fewer distance computations | As S10, with `tier-shared` in place of `tier-split` | parked (missed a correctness bar): with every seed, recall below `tier` by 0.0168 to 0.0197 on `a10k` and 0.1930 to 0.1978 on `a100k`; the distance bounds held ([results](#s10-and-s11-results)); not merged; revisit if each segment gets a floor larger than `k` of the beam |
| S12 | Keep a spanning tree of layer 0 (`keepReachable`, new, off by default), for the [measured causes](#why-rows-lose-all-ways-in): [the repair](#the-repair-of-s12). [NSG](https://arxiv.org/abs/1707.00143) spans its graph once after the build and links the nodes that the tree misses to their approximate nearest neighbors (section 3.5, step iv). Lucene 10.6.0 has a pass that connects the components of a finished graph and does not call it, as too expensive by the comment in [`HnswGraphBuilder`](https://github.com/apache/lucene/blob/releases/lucene/10.6.0/lucene/core/src/java/org/apache/lucene/util/hnsw/HnswGraphBuilder.java). [#161](https://github.com/humemai/tiervec/issues/161) | The tree forbids or repairs each measured cause (removed rows, dropped edges, a moved entry), so no live row is unreached at any checkpoint, and recall stays within the bounds of S6 | The bar of S6 with the repair on. On `a10k` with `--turnover 15 --checkpoints 15`, with each of the seeds 1, 2, and 3: for `graph-a10-tree` against `rebuild`, and for `tier-m1-insert-tree` against `tier-m1`, `recallChurnMean` is at least the control's minus 0.005 and `recallFinal` at least the control's minus 0.01; `unreached` of `graph-a10-tree` and of `tier-m1-insert-tree` in `graph.tsv` is at most 10 at every checkpoint; and no run has a failing violation. The controls run without the repair | parked (missed a correctness bar): no checkpoint had an unreached row, but the mean-recall bound was missed with the seeds 2 and 3 by `graph-a10-tree` (0.0062 and 0.0066 below `rebuild`) and with seed 3 by `tier-m1-insert-tree` (0.0055 below `tier-m1`); the final-recall bounds held ([results](#s12-results)); not merged; revisit when a workload loses rows to churn ([S24](#s24-results) found no unreached row on real embeddings) |
| S13 | A plan per query from two samples of the filter: the exact scan when few rows are expected to pass or few of the rows near the query pass, the walk of [S8](#s7-and-s8-results) when the filter looks unrelated to the query, and the shipped walk when it follows the query ([the rule](#the-filter-pick-screen)), arm `pick`; [#162](https://github.com/humemai/tiervec/issues/162) | In every cell the rule costs about what the better of today's two plans costs, at the recall of the walk, and the filter-aware walk makes it cheaper on random filters of a large share | The three bars of the [filter pick screen](#the-filter-pick-screen), with each of the seeds 1, 2, and 3 | parked: bars 1 and 2 held in all 18 cells with every seed; bar 3 was missed with every seed (0.944 to 0.996 times the distances of the best current plan on the random filter at shares of 0.1 or more) ([results](#s13-results)); revisit when the filter-aware walk gets cheaper on random filters at shares of 0.1 or more |
| S14 | SQ8 codes on the heap and the fp32 vectors left in the mapped segment files: the existing settings `graph.sq8=true` and `vectorStorage=MAPPED`, on a tier that is reopened from its checkpoint; the first step of [#164](https://github.com/humemai/tiervec/issues/164) | Most of the memory of a row in a segment is its fp32 vector, so this holds at most half the bytes per row of fp32 on the heap, and with the rerank in fp32 the recall stays | The four bars of the [storage screen](#the-storage-screen), with each of the seeds 1, 2, and 3 | passed with every seed: on `a10k`, 0.437 times the bytes per row held and 0.316 to 0.339 times the heap; passed [at 100,000 rows](#the-storage-screen-at-100000-rows) too with every seed, on commit `c7ea44d`: 0.306 times the bytes held, 0.308 to 0.309 times the heap, 1.055 times the distances per search, and `recallChurnMean` from 0.0011 below to 0.0014 above the control; without codes (`tier-mapped`) 266 to 271 bytes per row against 1,178 to 1,184 with them (runs [46222058386](https://github.com/humemai/tiervec/actions/runs/46222058386), [46222060463](https://github.com/humemai/tiervec/actions/runs/46222060463), [46222062566](https://github.com/humemai/tiervec/actions/runs/46222062566); [results at the small sizes](#s14-results)) |
| S15 | Scan whenever a filtered walk passes its budget, whatever it collected ([the rules](#the-budget-scan-screen)). Lucene 10.6.0 also replaces a filtered search that passes its visit limit with an exact search: [`AbstractKnnVectorQuery.getLeafResults`](https://github.com/apache/lucene/blob/releases/lucene/10.6.0/lucene/core/src/java/org/apache/lucene/search/AbstractKnnVectorQuery.java) returns the hits of the approximate search only when its count of visited vectors is exact and it holds enough of them, and a search that [reached the limit](https://github.com/apache/lucene/blob/releases/lucene/10.6.0/lucene/core/src/java/org/apache/lucene/search/AbstractKnnCollector.java) [does not report one](https://github.com/apache/lucene/blob/releases/lucene/10.6.0/lucene/core/src/java/org/apache/lucene/search/TopKnnCollector.java). There the limit is the number of documents that pass the filter plus one; here the budget stays as it is. [#209](https://github.com/humemai/tiervec/issues/209) | A walk that its budget stops has not finished, so the rows that it holds can miss much of the answer, and the scan returns the exact answer | The two bars of the [budget scan screen](#the-budget-scan-screen), with each of the seeds 1, 2, and 3 | adopted (passed with every seed): recall@10 of at least 0.9998 in each of the 10 cells past the budget, and the recall and distances of the rule before in the other 8 ([results](#s15-results)); the change is in the library |
| S16 | The filter-aware walks of [S7 and S8](#s7-and-s8-results) against the walk of [S15](#s15-results), on a segment with and without hidden rows, with the beam of the walk and with twice that beam, arms `acorn`, `navix`, `acorn-wide`, and `navix-wide`; [#162](https://github.com/humemai/tiervec/issues/162) | Since S15 the shipped walk is followed by a scan whenever it passes its budget, so a filter-aware walk that ends within the budget saves both. A beam of twice the size may close the gap in recall that failed S7 and S8. In a segment with hidden rows, these walks compute no distance for a hidden row | The three bars of the [deleted filter screen](#the-deleted-filter-screen), with each of the seeds 1, 2, and 3 | parked (missed a correctness bar): with every seed, each arm missed the recall bar, in 16 (`acorn`), 27 (`navix`), 15 (`acorn-wide`), 10 (`navix-wide`) of the 76 cells of the two sizes (a cell counts when any seed misses it); `acorn` and `navix` held the cost bar and the wide arms missed it; `navix` and `navix-wide` also missed the gain bar in one cell ([results](#s16-results)); revisit when filter-aware walks are screened on the real pool of [S23](#s23-results) |
| S17 | The [long churn](#the-long-churn) with `alpha` and a [repair of low-degree rows](#the-low-degree-repair) together, the arms that the acceptance test of [#161](https://github.com/humemai/tiervec/issues/161) names, with two triggers of the repair: every row below `M` ([S5](#ideas)), and only the rows that lost a neighbor, as [Lucene](https://github.com/apache/lucene/pull/16559) does | A graph that gets edges back keeps the recall of a rebuild. It is not expected to keep every row reached, because the repair looks for rows near a row, and what the long churn loses are the [links between clusters](#why-rows-lose-all-ways-in) | The bar of S6 for each repaired arm and each arm at `alpha` 1.2 on its own, with each of the seeds 1, 2, and 3 ([the arms](#the-low-degree-repair)) | parked (missed a correctness bar): each of the 10 judged arms missed the bound on unreached rows with every seed (6,836 to 9,213 rows at the worst checkpoint); all 5 judged graph arms also missed the mean-recall bound with at least one seed, and the 5 judged tier arms held both recall bounds ([results](#s5-and-s17-results)); not merged; revisit if a repair adds links between clusters |
| S18 | Queries of one cluster filtered to the rows of another, over the [long churn](#the-long-churn), live graph against rebuild; measurement only, no change of the library ([proposal](https://github.com/humemai/tiervec/issues/161#issuecomment-7258365123)); [#161](https://github.com/humemai/tiervec/issues/161) | The rows that the live graph cannot reach matter to searches that start elsewhere, and a filtered walk that runs out of rows does not fall back to the scan | At every seed and checkpoint, recall@10 of `graph-a10` is at least that of `rebuild` minus 0.01, and no search of `graph-a10` returns fewer than 10 hits while 10 allowed rows are live ([the rule](https://github.com/humemai/tiervec/issues/161#issuecomment-7258486522)) | parked (missed a correctness bar): with every seed, the largest recall@10 gap below `rebuild` was 0.6886 to 0.8791 by seed (the bound was missed at 14 of 16 checkpoints), and 5,513 to 6,705 of 21,700 searches returned fewer than 10 hits ([results](#s18-results)); the short answers were a bug ([#220](https://github.com/humemai/tiervec/issues/220)); revisit when the live graph keeps rows between clusters reached |
| S19 | Filtered search over a range of allowed shares on real embeddings of 128, 768, and 1536 dimensions: which plan answers, with what recall and work; measurement only, no change of the library; [#12](https://github.com/humemai/tiervec/issues/12) | Where the shipped walk always ends in a scan, its work is thrown away, and a scan from the start returns the same hits | [The filter range screen](#the-filter-range-screen) | the walk met its recall bound (lowest 0.9868); candidate shares went to timed runs; no change of the library ([results](#s19-results)) |
| S20 | One sign bit per dimension of a rotated residual, two floats per row, a distance estimate in the way of [RaBitQ](https://arxiv.org/abs/2405.12497), and an exact fp32 rerank of the `ef` results, walked on the graph; arm `rabitq` of the [1-bit code screen](#the-1-bit-code-screen); [#164](https://github.com/humemai/tiervec/issues/164) | At most half the bytes per row of SQ8 codes with mapped fp32, for at most 3 times its fp32 reads at the same recall, and a centroid taken from part of the data costs at most 0.01 of recall | The six bars of the [1-bit code screen](#the-1-bit-code-screen), on both data sets with each of the seeds 1, 2, and 3 | passed with every seed on `dbpedia768` and `dbpedia1536` at 100,000 rows: 0.26 to 0.29 times the bytes per row of `sq8`, 0.99 to 1.27 times its fp32 rows at recall 0.95 and 0.99; no time measured (run [46319515881](https://github.com/humemai/tiervec/actions/runs/46319515881); [results](#s20-and-s21-results)) |
| S21 | As S20, but the rerank reads a row only while the error bound of the estimate allows it to be among the best 10; arm `rabitq-bound`; [#164](https://github.com/humemai/tiervec/issues/164) | Far fewer fp32 reads than S20 at about the same recall | As S20 | passed with every seed on `dbpedia768` and `dbpedia1536` at 100,000 rows: 0.26 to 0.29 times the bytes per row of `sq8`, 0.19 to 0.95 times its fp32 rows at recall 0.95 and 0.99; no time measured (run [46319515881](https://github.com/humemai/tiervec/actions/runs/46319515881); [results](#s20-and-s21-results)) |
| S22 | One more layer-0 entry per row, beside the 32: the nearest of 8 live rows drawn at random, taken at an insert and at a repair of `consolidate()`, and kept without the pruning rule while its target lives (`outsideDraws`, new, off by default); first proposed as S19 in [a comment](https://github.com/humemai/tiervec/issues/161#issuecomment-7258365123); [#161](https://github.com/humemai/tiervec/issues/161) | The long churn cuts rows off by whole clusters, and random entries keep links between clusters, so no row is lost and filtered searches across clusters keep the recall of the rebuild | The four bars of [the outside slot](#the-outside-slot), with each of the seeds 1, 2, and 3 | parked: bars 1 to 3 held with every seed (no unreached row at any checkpoint), and bar 4 was missed: 1.186 to 1.222 times the distances per filtered search of `graph-a10`, bound 1.1 ([results](#s22-results)); not merged; revisit when a workload loses rows between clusters ([S23](#s23-results) found none to repair on real embeddings) |
| S23 | The slot of S22 on real embeddings (DBpedia entities, `text-embedding-3-large`, 768 dimensions) at 10,000, 30,000, and 100,000 rows, with the filtered search cost judged against `rebuild`, and counters for how each filtered walk ends; [#161](https://github.com/humemai/tiervec/issues/161) | On real embeddings the extra entry costs little and keeps the recall of the rebuild | The four bars of [the outside slot on real embeddings](#the-outside-slot-on-real-embeddings), in each of 9 cells | passed: all four bars held in all 9 cells, and `graph-a10` held bars 1 and 2 in all 9 as well, so there was no failure for the slot to repair ([results](#s23-results)); not merged |
| S24 | The arms of S2, S6, S9, and S17 whose failures were about one graph updated in place (`graph-a10`, `graph-a12`, `tier-m1-insert`, `tier-m1-insert-a12`), again on the real embeddings of [S23](#s23-results) at 10,000, 30,000, and 100,000 rows: a second data set, not a correction; [#161](https://github.com/humemai/tiervec/issues/161) | On real embeddings, where a graph keeps many edges between clusters, the live graph and the insert merge keep the recall of a rebuild and every row reached | The bars of S2, S6, S9, and S17, unchanged ([the rule](#the-re-screen-on-real-embeddings)) | passed where it ran: every judged arm held its bars in every cell that finished, and no arm or control had an unreached row at any checkpoint; on the churn of S2 at 100,000 rows `tier-m1` hit the job limit with seeds 2 and 3, so S2 is not judged at that size ([results](#s24-results)). S2, S6, S9, and S17 stay parked on the generated data; not merged |
| S26 | The size thresholds `smallLimit`, `tailLimit`, and `tailAgeMs` on a slow writer, with the seal by age on a clock of the replay; rank 3 of the [tier policy](TIER-POLICY.md), [#275](https://github.com/humemai/tiervec/issues/275), [#4](https://github.com/humemai/tiervec/issues/4) | Once a tier holds `smallLimit` rows, a writer of a few rows a minute gets a segment of a few rows about once a minute, and the merges that follow cost more graph work than a tail sealed by size | The three rules of [the size-threshold screen](#the-size-threshold-screen), with each of the seeds 1, 2, and 3 on both data | rule 1 held on `p2000` and `a10k`: the seal by age makes segments of about 5 rows and many times the graph work, bug [#297](https://github.com/humemai/tiervec/issues/297); rules 2 and 3 found no candidate ([results](#s26-results)) |
| S25 | An in-place delete after [IP-DiskANN](https://arxiv.org/abs/2502.13826) (a preprint): a delete searches for the removed row (list 128), gives each in-neighbour it finds the 3 nearest of the 50 nearest live rows, and adds each live out-neighbour to the lists of its 3 nearest of them; `consolidate()` then only drops removed entries from layer-0 lists (`inPlaceDelete`, new, off by default); rank 3 of [the research page](RESEARCH-2026-11-30.md); [#161](https://github.com/humemai/tiervec/issues/161) | New paths at each delete keep the rows that `consolidate()` cuts off now, at a cost near that of consolidating more often | The five bars of [the in-place delete](#s25-results), in 12 cells: generated data and the pool of S23, 10,000 and 100,000 rows, seeds 1 to 3 | parked (missed a correctness bar): 1.510 to 2.214 times the write distances of `graph-a10` in every cell that finished (bound 1.25), and lost rows and filtered recall missed their bars on generated data; 5 cells at 100,000 rows not run ([results](#s25-results)); not merged; revisit if the delete's search gets cheaper than the 1.25 times write-cost bar |
| S27 | Option A of [#297](https://github.com/humemai/tiervec/issues/297): the seal by age inserts the tail into the graph of the newest segment while that segment holds fewer than `tailLimit` visible rows, instead of sealing a new segment; a research method only the benchmark calls (`ageSeal=insert`) | On a slow writer the tail stays short, as with today's seal by age, without the stream of segments of about 5 rows and the merges that rewrite them | The four bars of [the seal-insert screen](#the-seal-insert-screen), in each of 12 cells | parked: bars 1, 3, and 4 held in all 12 cells and bar 2 in the 6 cells of `p2000`; on `a10k` a search computed 1.165 to 1.423 times the distances of `d-a60` (bound 1.05) with every seed on both data. Rows built per row written fell to 0.024 to 0.026 times those of `d-a60` at 10,000 rows ([results](#s27-results)); not merged; revisit when a slow writer case is reported or search cost per segment drops |
| S28 | Option A of [#297](https://github.com/humemai/tiervec/issues/297) with a fold of the segments it fills into the largest: `ageSeal=insert` with `mergeTriggerRatio` 0.25 or 0.10 and `mergeMode=INSERT` (`i-r25-a60`, `i-r10-a60`), existing keys on top of the research commit of S27 | The fold removes the segments of up to `tailLimit` rows that S27 left at 10,000 rows, so a search computes no more distances than today, while the graph work stays a small share of today's | The four bars of [the seal-fold screen](#the-seal-fold-screen), for each arm in each of 12 cells | parked (missed a correctness bar), both arms on bar 3 alone: at 10,000 rows on the generated data `recallChurnMean` minus that of `d-a60` was -0.0234 to -0.0199 (`i-r25-a60`) and -0.0266 to -0.0213 (`i-r10-a60`), while a search computed 0.368 to 0.595 and 0.317 to 0.492 times its distances ([results](#s28-results)); not merged; revisit if `INSERT` merges get a new pruning rule |
| S29 | The repair of the tombstones of an `INSERT` merge (`repairNode` of `consolidate()`, which only `INSERT` runs) chooses each list it rewrites with the `select` rule of an insert, without filling it to 32; a research switch only the benchmark calls (arm `tier-insert-prune`); [#283](https://github.com/humemai/tiervec/issues/283) | Ten rounds of today's repair turn pruned lists into lists of the nearest candidates, so `INSERT` loses more rows than `REBUILD` to a self search at `ef` 10; a repair that prunes closes at least half of that gap | The five bars of step 2 of [the #283 rule](https://github.com/humemai/tiervec/issues/283#issuecomment-7282163654), on 1,000,000 generated rows and 100,000 DBpedia rows ([the S29 rule](https://github.com/humemai/tiervec/issues/283#issuecomment-7288873675)) | parked (missed a correctness bar): bars 1 and 2 were missed on both shapes, as it lost more rows than `INSERT` with a mean degree of 12.52 and 17.15 at checkpoint 10 (`REBUILD` 20.80 and 24.73); bars 3 to 5 held ([results](#s29-results)); not merged; revisit if `INSERT` merges get a new pruning rule |
| S30 | The repair of the tombstones of an `INSERT` merge chooses each list it rewrites with the `select` rule of an insert at the length the list had before the merge, and fills it up to that length; a research switch only the benchmark calls (arm `tier-insert-keep`); [#283](https://github.com/humemai/tiervec/issues/283) | Today's repair raises the degree (it fills each list to 32) and that of S29 lowered it (no fill); a repair that keeps each list's length keeps the degree, so `INSERT` closes at least half of its gap to `REBUILD` | The five bars of step 2 of [the #283 rule](https://github.com/humemai/tiervec/issues/283#issuecomment-7282163654), on 1,000,000 generated rows and 100,000 DBpedia rows ([the S30 rule](https://github.com/humemai/tiervec/issues/283#issuecomment-7291288938)) | parked (missed a correctness bar): bars 1 and 2 were missed on both shapes; the rewritten lists kept their old length unless they had fewer candidates, but the mean degree still fell at every merge, to 14.81 and 17.74 at checkpoint 10 (`REBUILD` 20.80 and 24.73), and it lost more rows than `INSERT`; bars 3 to 5 held ([results](#s30-results)); not merged; revisit if `INSERT` merges get a new pruning rule |
| S31 | The repair of the tombstones of an `INSERT` merge keeps the live entries of each list it touches and replaces each deleted entry `v` by at most one row, the first live entry of `v` by distance from `v`, with no `select`, no fill, and no reverse link; a research switch only the benchmark calls (arm `tier-insert-patch`, with the diagnostic arm `tier-insert-patch-near`); [#318](https://github.com/humemai/tiervec/issues/318) | The three repairs before it choose the whole list again for almost every older row at every merge; a repair that only replaces the deleted entries keeps the lists of a build, so `INSERT` closes at least half of its gap to `REBUILD` | The five bars of S29 with bar 2 judged against `REBUILD` minus 0.005, on 1,000,000 generated rows and 100,000 DBpedia rows ([the S31 rule](https://github.com/humemai/tiervec/issues/318#issuecomment-7301140156)) | parked (missed a correctness bar): bars 1 and 2 were missed on both shapes; the mean degree at checkpoint 10 stayed near that of `REBUILD` (20.39 and 24.23, against 20.81 and 24.73), yet it lost more rows than `INSERT`, so the first kill condition of #318 applied; bars 3 to 5 held ([results](#s31-results)); not merged; revisit if a measurement of the edges of lost rows names a cause other than the degree and the choice of whole lists |
| S32 | `IvfIndex` (k-means lists, `overlap` 1 and 2, retrain on drift) against one sealed graph, each at fp32 and with SQ8 codes, on the [long churn](#the-long-churn), counted; after the inverted-file indexes that take appends (LanceDB, Milvus `IVF_RABITQ`); [#404](https://github.com/humemai/tiervec/issues/404) | `IvfIndex` reaches the recall of the graph at the same distance computations, loses no more rows by their own vector, drifts no more between retrains, and costs less per written row or per row held | The four bars of [the IVF screen](#the-ivf-screen), in each of 12 cells | parked (missed a correctness bar): no arm held bars 1 and 2 in every cell; bar 1 held in 0 of 12 cells for each of the four arms (fp32 and SQ8, overlap 1 and 2), bar 2 in 12 of 12, and bars 3 and 4 in 0 of 12; the recall of `IvfIndex` was below that of the graph at the same distances in every cell, and its bytes per row were 1.45 to 3.29 times those of the graph ([results](#s32-results)); not merged; revisit when the graph misses the memory or latency gates of [#321](https://github.com/humemai/tiervec/issues/321) at 10 million rows, or when `IvfIndex` changes how it assigns rows |
| S33 | SQ8 codes without fp32 vectors and without an fp32 rerank, for a host that stores the vectors itself; arm `sq8-only` of the [1-bit code screen](#the-1-bit-code-screen); [#518](https://github.com/humemai/tiervec/issues/518) | The arm reaches recall@10 of 0.95 and of 0.99 at some `ef` of the grid, and computes at most 1.5 times the code distances of `sq8` at the same recall | Two bars of the [1-bit code screen](#the-1-bit-code-screen), on both data sets with each of the seeds 1, 2, and 3 | not run yet; the arm is in `OneBitScreen.java`, rules written before any run |
| S34 | The full-precision copy of each vector held as fp16 instead of fp32, for the rerank of the SQ8 codes on the graph and for storage; arms `sq8-f16` (judged) and `sq8-bf16` (reported) of the [quantization screens](#the-quantization-screens); [#563](https://github.com/humemai/tiervec/issues/563) | Recall@10 at matched recall of 0.95 and 0.99 within 1.05 times the code distances of `sq8` (the fp32 copy), at most 0.002 apart at any `ef`, and at most 0.61 times its bytes per vector for code and copy | The four bars of the [quantization screens](#the-quantization-screens), on `dbpedia768` and `dbpedia1536` with each of the seeds 1, 2, and 3 | passed: `sq8-f16` held all four bars in each of the 6 runs (36 of 36 bar checks), with no recall difference to `sq8` over the grid and 0.6004 to 0.6008 times its bytes of code and copy ([results](#s34-results)); a pass leads to an issue for the format change, no default changes |
| S35 | 4-bit codes (16 levels per dimension of the rotated residual, two floats per row) between SQ8 and the 1-bit codes, with and without the fp32 rerank, and after rounds of updates and merges; arms `q4` and `q4-only` of the [quantization screens](#the-quantization-screens); [#564](https://github.com/humemai/tiervec/issues/564) | Both targets reached, at most 1.5 times the code distances of `sq8` (`sq8-only` for `q4-only`), at most 0.55 times its code bytes, and the same after the churn | The bars 1 to 5 of the [quantization screens](#the-quantization-screens), on both data sets with each of the seeds 1, 2, and 3 | passed with the rerank, parked without it: `q4`, `q4-stale` and `q4-refit` held every bar in each of the 6 runs (126 of 126 bar checks); `q4-only` and its churn arms held 40 of 126, reaching the 0.99 target in 0 of 30 cases ([results](#s35-results)); revisit `q4-only` if a code without the rerank becomes a goal of its own |
| S36 | Prefetch the rows of the unvisited neighbors before scoring them: gather first, score second. Glass does it with auto-tuned `po` and `pl` lookahead ([graph_searcher.hpp lines 162-220](https://github.com/zilliztech/pyglass/blob/d2296ec447/glass/searcher/graph_searcher.hpp)); hnswlib ([lines 288-313](https://github.com/nmslib/hnswlib/blob/ca42672960/hnswlib/hnswalg.h)), USearch ([quads with next-quad prefetch, lines 3421-3480](https://github.com/unum-cloud/usearch/blob/6c0fe56fa2/include/usearch/dense/ram_metric.hpp)), FAISS ([`distances_batch_4`, line 529](https://github.com/facebookresearch/faiss/blob/00469604c3/faiss/impl/HNSW.cpp)), and Lucene ([`bulkScore`, line 336](https://github.com/apache/lucene/blob/e5684a3887/lucene/core/src/java/org/apache/lucene/util/hnsw/HnswGraphSearcher.java)) do the same. Item 1 of [#607](https://github.com/humemai/tiervec/issues/607). | Today the Rust walk (`rust/src/graph.rs:399`) and the Java walk (`SealedGraph.java:592`) score one neighbor at a time, and `rust/src` and `java/src/main` have no prefetch. Cited: Glass is in the VIBE top 3, and its author credits adaptive prefetching for its speed. Laptop mechanism check, not a result: at 768 dimensions, 100,000 random rows and 32 neighbors, Rust takes 209.7 ns per distance without a prefetch, 178.1 ns with a first-line prefetch (1.18x), and 124.2 ns with all 12 lines (1.69x). Java cannot prefetch; gather-then-touch gave 1.07x at 100,000 rows. | The hits of the prefetch arm must equal those of the control in every cell, since a prefetch cannot change an answer. A screen has no timing, so the speed claim waits for a timed head-to-head on the mini through the Tower. | run on EX63 (one thread, 768 dimensions, loaded host; [results/607-small](../results/607-small)): the SQ8 walk is 0.93 times as fast with the prefetch at 2,000 rows and faster from 5,000 rows (1.08x), 1.5x to 1.7x at 1,000,000; the fp32 walk is slower or undecided up to 100,000 rows and 1.13x to 1.23x faster at 1,000,000. Shipped for the SQ8 walk of a segment with at least 2 MiB of codes; fp32 and fp16 stay off, and their crossover (and fp16 at any size) is not measured |
| S37 | Walk with `ef`, then rescore only about `k` times a small factor in fp32, so the rerank count is decoupled from the beam. Glass does it with `reorder_mul` ([refiner.hpp:46](https://github.com/zilliztech/pyglass/blob/d2296ec447/glass/searcher/refiner.hpp)), and JVector with `rerankK` separate from `topK` ([GraphSearcher.java](https://github.com/datastax/jvector/blob/be97ed66ba/jvector-base/src/main/java/io/github/jbellis/jvector/graph/GraphSearcher.java)). Item 2 of [#607](https://github.com/humemai/tiervec/issues/607). | Today `SealedGraph.collect` (`SealedGraph.java:724`) rescores all `ef` code-ranked candidates in fp32 (`compactEfSearch` 70 since #627), and Rust `graph.rs:537` does the same. Inferred: up to `ef` minus the new rerank count fewer random fp32 or fp16 row reads per segment (3 KB each at 768 dimensions). The recall cost is not measured. | recall@10 no lower than the control at every `ef` of the grid, with the fp32 rows read per query reported beside it. Speed waits for a timed run on the mini through the Tower. | not run |
| S38 | More than one accumulator in the SQ8 walk kernel, as FAISS's four-accumulator inner product for its 8-bit quantizer does ([sq-dispatch.h:379](https://github.com/facebookresearch/faiss/blob/00469604c3/faiss/impl/scalar_quantizer/sq-dispatch.h)). tiervec's flat path already has this (`dotF8x4`, `VKernels.java:116`). Item 3 of [#607](https://github.com/humemai/tiervec/issues/607). | Today `VKern.dotQ8` (`VKern.java:85`) and Rust `l8` (`kernel.rs:578`, `N` = 1) use one accumulator, a chain of dependent FMAs. The sum order is pinned across both builds and the conformance files. Laptop mechanism check, not a result: cache-resident at 768 dimensions, Java goes from 1 to 4 accumulators at 167.8 to 83.9 ns per call (2.00x), and Rust at 122.1 to 66.2 ns (1.84x). At 100,000 random rows the memory wait hides most of it: Java 1.32x, Rust 1.10x. | Both builds agree bit for bit on conformance files regenerated with the new order, following the order spec in `docs/GRAPH-BUILD.md`. No timing here; the speed claim waits for a timed run on the mini through the Tower. | not run |
| S39 | An int8 query and an integer dot in the walk (VNNI `dpbusd`, NEON `sdot`). The Glass author credits VNNI for the NeurIPS'23 wins ([report](https://arxiv.org/abs/2409.17424)); ScaNN has [`avx512_vnni.h`](https://github.com/google-research/google-research/tree/master/scann); Lucene (`NativeVectorUtilSupport`) and JVector (`jvector-native`) have native paths, and whether they use VNNI was not checked; [NumKong](https://github.com/ashvardanian/NumKong) has `dot/sierra.h`. Item 4 of [#607](https://github.com/humemai/tiervec/issues/607). | Today a float query is scored against widened codes (`VKern.java:85`, `kernel.rs:425`). Laptop mechanism check, not a result: Rust with AVX-VNNI at 768 dimensions goes from 122.1 ns (current form) to 24.1 ns cache-resident (5.07x), and from 223.0 to 71.8 ns at 100,000 random rows (3.11x). The recall loss from quantizing the query is not measured. Integer sums are exact, so bit parity between the builds is easy here. | recall@10 at matched `ef` against the float-query walk, with the bar written before the run. Timing only after that recall screen passes; on the JVM the pure-Java integer dot `VKernels.dotI8` (`VKernels.java:86`, `jdk.incubator.vector`) runs it, and whether the JIT emits VNNI for it is not checked. | not run |
| S40 | 1-bit codes with a random rotation, a centroid, and an unbiased estimator with an error bound (RaBitQ and extended RaBitQ), as in [RaBitQ-Library](https://github.com/VectorDB-NTU/RaBitQ-Library/tree/74330c8072) and [SymphonyQG](https://arxiv.org/abs/2411.12229); papers [2405.12497](https://arxiv.org/abs/2405.12497) (SIGMOD 2024) and [2409.09913](https://arxiv.org/abs/2409.09913). Item 5 of [#607](https://github.com/humemai/tiervec/issues/607). It overlaps [S20 and S21](#s20-and-s21-results), which screened rotated one-bit codes with exact rescoring at 100,000 vectors. | Today: a per-dimension mean threshold and Hamming distance, on the flat index only (`FlatIndex.java:46`). On sift128 its recall fell from 0.9859 at 100k to 0.8990 at 1M vectors (`docs/RELATED-WORK.md`). Cited: the papers claim better recall at equal bits. Not microchecked. | recall@10 at equal bits against the current one-bit scan, at 100k and 1M vectors, with the bar written before the run. Counts only; the cost is high, so it comes after the cheaper items. | not run |
| S41 | 4-bit product quantization with a SIMD lookup (fast scan) for the IVF index, as FAISS `fast_scan`, ScaNN LUT16, and [NGT-QG](https://github.com/NGT-labs/NGT) do. Item 6 of [#607](https://github.com/humemai/tiervec/issues/607). | Today the IVF index scans SQ8 codes by default or fp32 with `Quant.NONE` (`IvfIndex.java:80`); a 4-bit fast scan would replace the SQ8 path only. Cited only: VIBE says all top clustering methods use it. The IVF index is not a segment type of the tier, so the effect on the tier is nil. | Not screened. Revisit if IVF becomes a segment type of the tier; [S32](#s32-results) is the IVF screen. | not run |
| S42 | Neighbor codes stored with the adjacency list (fused), with delta-compressed links, as JVector does with fused PQ and ASH, Qdrant with `CompressedWithVectors` ([graph_links](https://github.com/qdrant/qdrant/tree/f3b7a4fba9/lib/segment/src/index/hnsw_index/graph_links)), and SymphonyQG do. Item 7 of [#607](https://github.com/humemai/tiervec/issues/607). | Today the arrays `codes`, `qbase`, `qdelta`, `qnorm`, `ids`, `sortedIds`, `sortedRows`, `level`, `off0`, and `edges0` (`SealedGraph.java:25-33`) hold about 12 + 8 + 12 + 5 bytes per row of metadata and 128 bytes of layer-0 edges at `M` 16, beside 768 bytes of codes at 768 dimensions. Inferred: this is part of why memory is above JVector's ([#121](https://github.com/humemai/tiervec/issues/121)). Bytes per row by array were not measured. | `bytesHeldPerRow` at equal recall against the current layout. A format change first needs its decision in `docs/SEGMENT-FORMAT.md`. | not run |
| S43 | A flat graph without upper layers, as FlatNav does ([arXiv 2412.01940](https://arxiv.org/abs/2412.01940), in VIBE). Item 8 of [#607](https://github.com/humemai/tiervec/issues/607). | Today the upper layers are `upIdx`, `upOff`, and `upEdges` (`SealedGraph.java:29`). Cited: about equal recall with less memory in high dimensions. Here the saving is small, since only about 1 in 16 rows has an upper list, and it is not measured. | recall@10 at matched `ef` against the layered graph, with `bytesHeldPerRow`. Equal recall is the bar; the memory saving is expected to be small here. | not run |
| S44 | The two defaults of the tier that no screen has swept: `deadFraction` (0.3, the share of hidden rows above which a segment is compacted) and `hardTailFactor` (4, the bound on the tail as a multiple of `max(tailLimit, smallLimit)` when seals fall behind), both marked "not swept" in [TIER-POLICY.md](TIER-POLICY.md#3-a-configuration-shape-per-tier-proposal); [#636](https://github.com/humemai/tiervec/issues/636) | Under a long delete-heavy churn a compaction at 0.1 or 0.2 holds fewer hidden rows (fewer distances and bytes per search) and a compaction at 0.5 builds fewer rows per row written. Against a writer faster than its seals, a factor of 2 caps the tail at half the rows and a factor of 8 seals less often, so it builds fewer rows per row written. | The three rules of [the dead-share and hard-tail screen](#the-dead-share-and-hard-tail-screen), in each of 6 cells per shape | no candidate for `deadFraction` (0.1, 0.2, and 0.5 each failed a rule on `a10k`), so 0.3 stays; `hardTailFactor` 2 and 8 each passed rule 3 and are candidates, and 4 stays until a change of default is decided on its own issue ([results](#s44-results)) |
| S45 | Graph construction that reads the fp16 copy (widened per distance) or the SQ8 codes (code distances during neighbour selection) instead of the fp32 vectors, so that a large seal or merge needs half or a quarter of the vector bytes at its peak; arms `fp16` and `sq8` against `fp32` (today) of the [construction precision screen](#the-construction-precision-screen); [#642](https://github.com/humemai/tiervec/issues/642), step 1 | Recall@10 within 0.005 of the fp32 build at every `ef` of the grid, build time within 2.0 times, and at most 0.51 (`fp16`) and 0.30 (`sq8`) times the bytes per vector that construction reads | The three bars of the [construction precision screen](#the-construction-precision-screen), on `dbpedia768` and `dbpedia1536` with each of the seeds 1, 2, and 3 | both arms miss bar 2 (build time); recall and bytes held, also at 768 and with the fp16 widening vectorized; see [S45 results](#s45-results) and [S45 rerun](#s45-rerun) |
| S46 | The Rust form of S45, with the instructions that the CPU has for int8 and fp16: arms `fp32` (today), `fp16` (rows widened with F16C), `sq8` (today's asymmetric SQ8 kernel), and `sq8sym` (the query row quantized like the rows, and an int8 dot product with AVX-VNNI `vpdpbusd`, AVX2 `vpmovsxbw` and `vpmaddwd`, or NEON `sdot`, with a portable form that every SIMD form equals exactly); [#642](https://github.com/humemai/tiervec/issues/642), step 2 (the plan of its [comment of 2026-12-17](https://github.com/humemai/tiervec/issues/642#issuecomment-7809833321)) | The Java `sq8` arm was no faster than `fp32` because its distance does more arithmetic per code than the fp32 one. An integer dot product does less, so `sq8sym` is expected to build faster than `fp32`; that is the question, not a given. | The three bars of [S45](#the-construction-precision-screen), unchanged, on `dbpedia768` and `dbpedia1536` with each of the seeds 1, 2, and 3, judged for each architecture (x86-64 and Arm runners) on its own; the rules are those of the plan comment | run 50084356699, 12 jobs; `sq8sym` passes the three bars on both architectures, `fp16` and `sq8` miss bar 2; see [S46 results](#s46-results) |
| S47 | The code width of the walk: the arms `rabitq1`, `rabitq2` and `rabitq4` (graph built from fp32, walk on RaBitQ codes of that many bits, rerank on fp32, `graph.codes`) next to `fp32`, `sq8` and `sq8sym` of S46; [#74](https://github.com/humemai/tiervec/issues/74), scope update of 2026-12-17 | The width of the codes decides the bytes a row costs in memory and the beam that a walk needs for a recall; 1 bit has the cheapest distance and the most error, and the screen shows where the rerank makes up for it. | Recall@10 over the `ef` grid, build time and resident bytes after the build, on `dbpedia768` and `dbpedia1536` with the seeds 1, 2 and 3, per architecture; no bar is set before the first run, `results/74/report.py` prints the table | not run; the program is `rust/examples/build642.rs`, and the workflow is `quant-recall.yml` with `study=codes-rust` |

### The long churn

`--turnover 15 --checkpoints 15` on `a10k`: 150 rounds, each retiring a tenth of the rows, with a checkpoint every 10 rounds, on the data and the write mix of the screen. The rows that arrive come from one cluster after another, so the distribution goes around the 8 clusters many times. The control of the live graph is the arm `rebuild`, a new graph from the live rows at every checkpoint; the control of the insert merge is `tier-m1`, whose every merge rebuilds the same layout. The variants are `graph-a10`, `graph-a12`, `rebuild`, `tier-m1`, and `tier-m1-insert`. The bars of S4, S5, and S6 were written on 2026-11-28, before any run of them. The bar of S9 was written on 2026-11-28, after the runs of S4 and S6 and before any long churn with two passes.

The bars of S1 and S2 were changed on 2026-11-28, before their first run on `a10k`. They named `recallLowest` (see [above](#the-data-of-the-screen)), one seed, and for S2 the default tier. At the default `maxSegments` of 8 the count rule merges the smallest segments, so by the code the largest one, which `MergeMode.INSERT` needs, is not among them under churn. S2 is so judged with `maxSegments` 1, where every merge takes the largest segment; `tier` and `tier-insert` still run, to show what the default layout does.

### The segment search screen

The screen of S10 and S11: the screen preset on its data above, with `-f shapes=p2000,a10k,a100k`, 3 turnovers and 10 checkpoints (the defaults), once for each of the seeds 1, 2, and 3. The judged variants are `tier`, `tier-split` (`tier splitBeam=true`), and `tier-shared` (`tier sharedBeam=true`), compared in the same run. Three more variants are reported and decide nothing: `tier-split-ef200` and `tier-shared-ef200` (the same with `graph.efSearch=200`), and `graph-a10`, one graph that is updated in place. The bars of S10 and S11 were written on 2026-11-29, before any run of these variants on these shapes and before the code of S11. The setting `sharedBeam` exists on commit `4b10483` only: the idea [failed](#s10-and-s11-results), and the code was not merged.

`sharedBeam`, in detail:

- It applies to a search without a filter of the host, with scan-first off (`filterScanBelow` 0), over two or more segments. Every other search takes the path it takes without the setting. The tails are scanned exactly, as before.
- In each segment the upper layers are searched as before. The node reached on layer 0 is the first candidate of that segment.
- Two sets hold distances of rows that may be returned: one for all segments, of the `ef` nearest, and one for each segment, of its `k` nearest. A candidate or a neighbor is worth following when the first set has fewer than `ef` rows or it is nearer than their farthest, or when the same holds for the set of its segment and `k`.
- The segment whose nearest candidate is nearest of all takes the next step: the candidate is removed, and its neighbors that are worth following become candidates and enter the sets. The walk of a segment ends when its nearest candidate is farther than both sets allow, or when it has none left.
- In a segment with hidden rows, a walk that has computed more than `max(50 * ef, rows / 20)` distances on layer 0 with fewer than `k` rows that may be returned is replaced by an exact scan of the segment, as a filtered walk is.
- Each segment returns its best rows as before, and the tier merges them with the hits of the tails.

### The repair of S12

The bar of S12 was written on 2026-11-29, after the [connectivity trace](#why-rows-lose-all-ways-in) and before the code of the repair or any run with it. The variants are those of the long churn without `graph-a12`, with `graph-a10-tree` (`graph graph.alpha=1.0 reachable=true`) and `tier-m1-insert-tree` (`tier maxSegments=1 mergeMode=INSERT reachable=true`). `graph-a10` and `tier-m1-insert` run beside them and are reported, as are the distance computations per search and per written row, which have no bar. The setting `reachable` exists on commit `c3b638c` only: the idea [failed](#s12-results), and the code was not merged.

`reachable=true`, in detail. Every live row but the entry has a parent, a row that lists it on layer 0, and following parents leads to the entry.

- A list that is pruned keeps every row whose parent is its owner, in place of another entry, or beside them when all its entries are such rows. A repair that forces an edge into a full list does not replace such a row either.
- A new row takes as its parent the neighbor with the fewest children among those that list it. When none lists it, the nearest one is made to list it.
- When a new row of a higher level becomes the entry, it is made to list the old entry and becomes its parent.
- Deleted rows keep their lists and are walked until `consolidate()` removes them, so the tree holds between two calls.
- `consolidate()` builds the tree again after its repairs, breadth first from the entry, each row taking at most 2 children in a first pass and any number in a second. Then it takes every live row that the tree does not reach, searches layer 0 from the entry with the vector of the row (beam 64), makes the nearest row found list it, and grows the tree on from it. One link so brings back a whole cut part.
- A graph that is sealed has been through `consolidate()`. A graph that is made from a sealed one builds its tree before its first change.

### The low-degree repair

The rules of S5 and S17 were written on 2026-11-29, before the code of the repair and before any run with it. The bar of S5 is the one in its row, unchanged.

The repair acts in a `consolidate()` that removes rows, after the lists that held them are repaired, the entry is replaced if it was deleted, and the deleted rows are marked removed, and before the unreached rows are repaired. For each live row with fewer than `M` (16) layer-0 entries, in the order of the node numbers:

- A beam of `efConstruction` (200) on layer 0 starts at the entries of the row, as the repair of Lucene starts at the neighbors that are left. A row with no entry starts where the upper layers lead to.
- The rows that the beam returns, nearest first, are added to the list while it has fewer than `M` entries, each only when the rule keeps it beside every entry that the list holds then. At `alpha` 1.0 a row `c` is added when it is nearer to the row than to each entry. At `alpha` above 1 the rows that pass at 1.0 are added first, and rows that pass at `alpha` take the room that is left. No entry is removed.
- Each added row gets the link back, as after an insert.

The trigger `low` takes every such row (S5). The trigger `fallen` takes only those whose layer-0 list held a deleted row when this `consolidate()` began, which is Lucene's trigger: a row that lost a neighbor and is below half of its limit. The setting of the repair is not part of the library: it exists on the branch of the study only, unless the idea passes and a later pull request adds it.

The runs are the [long churn](#the-long-churn) with each of the seeds 1, 2, and 3, two runs per seed, and every comparison is within one run:

| Run | Control | Judged arms | Reported beside them |
|---|---|---|---|
| graph | `rebuild` | `graph-a10-low`, `graph-a10-fallen`, `graph-a12`, `graph-a12-low`, `graph-a12-fallen` | `graph-a10`, and `graph-a11` (`alpha` 1.1, no repair) |
| tier | `tier-m1` | `tier-m1-insert-low`, `tier-m1-insert-fallen`, `tier-m1-insert-a12`, `tier-m1-insert-a12-low`, `tier-m1-insert-a12-fallen` | `tier-m1-insert` |

- S17: an arm passes when, with each seed, `recallChurnMean` is at least that of its control minus 0.005, `recallFinal` at least that of its control minus 0.01, `unreached` in `graph.tsv` is at most 10 at every checkpoint, and the run has no failing violation. The controls run at `alpha` 1.0 without a repair.
- S5: `graph-a10-low` against `graph-a10` in the graph run, as its row says.
- Reported without a bar: `distancesPerSearch`, `distancesPerRowWritten`, the out-degrees (mean, 10th percentile, share below `M`), the share of edges between clusters, and the numbers of rows repaired and entries added.
- No default and no public API changes on this screen. An arm that passes goes to the study on a real embedding set that [#161](https://github.com/humemai/tiervec/issues/161) asks for, with latency and build time, under rules written before that run.

### The outside slot

The screen of S22, first [proposed as S19](https://github.com/humemai/tiervec/issues/161#issuecomment-7258365123); the number S19 went to another screen before this one ran. [The rule](https://github.com/humemai/tiervec/issues/161#issuecomment-7264050996) was posted on 2026-11-30, after a rerun of [S18](#s18-results) on `main` and before the code of the switch had been compiled or run. It changes the proposal in one point: since [#221](https://github.com/humemai/tiervec/pull/221) a search that finds fewer than `k` rows scans, and a scan is exact, so an arm could pass the recall half of the S18 rule by scanning more; bar 4 limits that.

- The slot: when a row is inserted, it draws 8 distinct live rows uniformly at random, and the nearest of them that its list does not hold takes one layer-0 entry beyond the 32. Pruning, reverse links, and forced links never remove that entry. The refill of `consolidate()` keeps it while its target is live, and draws again only when the target is deleted or the entry is missing. The drawn rows compete for this entry only, and it gets no reverse link.
- The switch was `GraphIndex.outsideDraws`, package-private and off by default, set by the arm setting `outside=`, on a research branch ([`s22-8320a1a.patch`](https://github.com/humemai/tiervec/blob/main/results/screen/s22-8320a1a.patch)). Since [#315](https://github.com/humemai/tiervec/issues/315) it is the library setting `graph.outsideDraws` ([DESIGN.md](DESIGN.md#the-outside-slot)), off by default; the arm setting is `graph.outsideDraws=8`.
- Data: the [long churn](#the-long-churn), seeds 1, 2, and 3, with the filtered searches of [S18](#s18-results), counted by the copy of the library that counts distances.
- Arms: `graph-a10-out` (8 draws, judged), `rebuild` (without the slot) and `graph-a10` (controls), and `graph-a10-out1` (1 draw, reported only).

`graph-a10-out` passes when all four hold with every seed:

1. At every checkpoint its filtered recall@10 is at least that of `rebuild` minus 0.01, and no search returns fewer than 10 hits while 10 or more allowed rows are live.
2. The bar of [S6](#s6-results): `recallChurnMean` at least that of `rebuild` minus 0.005, `recallFinal` at least that of `rebuild` minus 0.01, `unreached` in `graph.tsv` at most 10 at every checkpoint, and no failing violation.
3. `distancesPerRowWritten` at most 1.25 times that of `graph-a10`.
4. Distance computations per filtered search, over all 16 checkpoints, at most 1.1 times those of `graph-a10`.

A pass sends the idea to a confirmation on larger and real data under rules written before that run. No default and no public API changes.

### The outside slot on real embeddings

The confirmation of [S22](#s22-results), screen S23. [The rule](https://github.com/humemai/tiervec/issues/161#issuecomment-7265257219) was posted on 2026-11-30 before the first run of the program; the code had only been compiled. S22 stays failed on the rule that it ran under. One bar differs, and the rule says why: S22 held the distance computations of a filtered search to at most 1.1 times those of `graph-a10`; S23 holds them to at most 1.1 times those of `rebuild`. The reason given there is that `graph-a10` is not a graph to aim for, since over the generated long churn it leaves thousands of rows unreached, while `rebuild` holds the recall. The bar was chosen after S22, where the arm computed 1.060 to 1.065 times what `rebuild` computes, so on the data of S22 it would have passed; for that reason S23 runs on other data and sizes. The ratio to `graph-a10` is reported in every cell.

- Data: DBpedia entities embedded with OpenAI `text-embedding-3-large`, the first 13 of 26 shards at revision `4a9731217921bc476a0f03544f11f22ae4903fa5`, the set that the [filter range screen](#the-filter-range-screen) already downloads in CI, and the one real text embedding set of the workflow (the other, SIFT, holds image descriptors under the Euclidean distance, and the runbook is cosine only). The first 768 coordinates scaled to length 1, as `dbpedia768` there, so the dimension is that of S22. Exact duplicates dropped; 8 clusters by spherical k-means (seed 42). The set is made by `scripts/prep_pool.py` on the research branch.
- Runbook: the [long churn](#the-long-churn) of S22 (15 turnovers, 15 checkpoints, write mix, 100 queries per checkpoint) with every vector taken from the set. A new or replaced row takes a vector of its cluster that no live row holds; the vector of a deleted or replaced row goes back and can be taken again, so at larger sizes vectors come back as new rows. Queries are held out and never rows: 25 per cluster for the filtered searches (the same at every checkpoint) and 2,000 per cluster for the runbook.
- Filtered searches as in [S18](#s18-results): queries of one cluster, filtered to the live rows of another, `k` 10, `ef` 100.
- Sizes 10,000, 30,000, and 100,000 rows, seeds 1, 2, and 3: 9 cells. The replay probes after every 10th single write at 10,000 rows and every 100th above.
- Arms: `graph-a10-out` (8 draws, judged), `graph-a10` and `rebuild` (controls; `rebuild` has no slot). The switch is that of S22 ([`s23-b41a860.patch`](https://github.com/humemai/tiervec/blob/main/results/screen/s23-b41a860.patch)), now the library setting `graph.outsideDraws` (#315), off by default.

`graph-a10-out` passes when all four hold in every one of the 9 cells; a cell that does not finish counts as not run, and then S23 does not pass:

1. At every checkpoint its filtered recall@10 is at least that of `rebuild` minus 0.01, and no search returns fewer than 10 hits while 10 or more allowed rows are live (as S22).
2. The bar of [S6](#s6-results): `recallChurnMean` at least that of `rebuild` minus 0.005, `recallFinal` at least that of `rebuild` minus 0.01, at most 10 unreached rows at every checkpoint (a count at every size), and no failing violation (as S22).
3. `distancesPerRowWritten` at most 1.25 times that of `graph-a10` (as S22).
4. Distance computations per filtered search, over all 16 checkpoints, at most 1.1 times those of `rebuild` (S22: times `graph-a10`).

A cell in which `graph-a10` also holds bars 1 and 2 shows no failure there for the slot to repair; it is judged all the same. Counters, reported and not judged: how the walk of each filtered search ended (`budget`: the visit budget, the larger of 50 `ef` and the node slots divided by 20, stopped it, and a scan answers; `short`: it ended with fewer than 10 results, and a scan answers; `drained`: it ran out of nodes with 10 to 99 results, and it answers; `full`: it ended with 100 results, and it answers), with the nodes visited, the results held, the hits, and the distances, and the same search paired between the arms.

### The re-screen on real embeddings

Screen S24. [The rule](https://github.com/humemai/tiervec/issues/161#issuecomment-7269442247) was posted on 2026-11-30, after [S23](#s23-results) and before any run of the program. On the real embeddings of S23, `graph-a10` left no row unreached up to 100,000 rows, while on the generated data of S6, S18, and S22 it left 6,836 to 8,523, and the share of edges between clusters was 0.27 to 0.37 against 0.0001 to 0.0008. So the failures of the screens about one graph updated in place may come from the data, not from the method. S24 runs their arms again on the real data, under their own bars. It is a second data set, not a correction: S2, S6, S9, and S17 stay failed on the generated data.

- Data: the pool of S23, unchanged (DBpedia entities, `text-embedding-3-large`, first 768 coordinates scaled to length 1, 8 clusters by spherical k-means). Rows and queries are drawn as in S23, so a runbook is the one of S23 for the same seed and size, which the results check.
- Program: the agent-memory benchmark of `main`, with the lost-row count of [#250](https://github.com/humemai/tiervec/issues/250), and a research-only option `--pool` that takes rows and queries from the pool and the cluster centres from the k-means, plus a shape `a30k` (30,000 rows, a probe after every 100th write). Screen preset, write mix, GitHub CI, JDK 25, distances counted, nothing timed. The option is on commit `9f86d83` only, not merged; no library code changed.
- Cells: 10,000, 30,000, and 100,000 rows, seeds 1, 2, and 3, one job per arm (all arms in one job at 10,000 rows).
- Bars, those of the original rows: S2 on its churn (3 turnovers, 10 checkpoints), `tier-m1-insert` against `tier-m1`; S6 on the [long churn](#the-long-churn), `graph-a10` against `rebuild` and `tier-m1-insert` against `tier-m1`; S9, `graph-a12` against `rebuild`; S17, `graph-a12` against `rebuild` and `tier-m1-insert-a12` against `tier-m1`. A failing violation fails an arm.
- Not run: the repaired arms of S17 and so S5 (the repair is on `bd61d0c` only), and `tier-m1` on the long churn at 100,000 rows, which would rebuild its segment 800 times at 100,000 rows. There `tier-m1-insert` and `tier-m1-insert-a12` are judged on unreached rows and violations only, with recall reported against `rebuild`. A job that does not finish counts as not run, and its arm is not judged at that size.
- Reported, not judged: lost rows (#250), the share of edges between clusters, distances per search and per written row, and the runbooks and controls against S23.

### The filter screen

The screen of S7 and S8. It replays no runbook: the program `FilterScreen` (in `java/src/bench/java`) builds one graph and searches it with filters. `gh workflow run screen.yml --ref <branch> -f program=filtered-walk` runs it once for each of the seeds 1, 2, and 3. The cells, the arms, and the bars were written on 2026-11-28, before the program or any run of it existed.

**Data and graph.** 100,000 rows of 768 dimensions, cosine, drawn as the screen draws them (8 clusters, noise of length 0.8 in every dimension), except that each row takes one of all 8 clusters at random (the load of a runbook fills half of them). A query is a new row of a random cluster. No row is deleted. One `GraphIndex` with the default parameters (`M` 16, `efConstruction` 200, `alpha` 1.0, fp32) is built on one thread and sealed, so it is a `SealedGraph`, what a tier searches as a segment. All arms search that one graph with `k` 10 and `ef` 100, and the same 500 queries are used in every cell.

**Cells.** The allowed shares 0.5, 0.1, 0.01, and 0.001 (50,000, 10,000, 1,000, and 100 rows), each with three filters:

- `random`: a new uniform choice of rows for each query.
- `positive`: the clusters in the order of the similarity of their centre to the query, the most similar first. Whole clusters are allowed in this order until the next one does not fit, and from that one a uniform choice fills the share.
- `negative`: the same with the least similar cluster first.

Each cell reports its correlation as [NaviX](https://arxiv.org/abs/2506.23397) measures it, here with 100 neighbors: the share of the 100 nearest of all rows that are allowed, divided by the allowed share. 1 means no correlation.

**Arms.**

- `walk`: the shipped filtered search with `filterScanBelow` 0. The walk traverses every neighbor and collects those that pass. When it has computed more than `max(50 * ef, rows / 20)` distances, 5,000 here, and has collected fewer than `ef`, an exact scan follows. That is the walk of the runs of S7, S8, and S13. Since [S15](#s15-results) the library scans after every walk that passes that budget, and the arm `walk-ef` keeps the rule described here.
- `scanfirst`: the shipped filtered search with `filterScanBelow` 1: the upper layers, the 256-row sample of the share, then the exact scan.
- `acorn` (S7) and `navix` (S8): benchmark code only. The upper layers are searched as shipped, without the filter. On layer 0 the node reached there is a candidate whether it passes or not, and apart from it only rows that pass become candidates. A walk stops when its nearest candidate is farther than the worst of `ef` collected rows, or when it has computed more than 5,000 distances on layer 0. A walk that ends with fewer than `ef` rows collected, for either reason or because no candidate is left, is followed by the exact scan. The predicate is asked at most once per row in a walk; a scan asks it again.

`acorn`, from the Lucene source above, with `r` the share of the rows of the 256-row sample that pass (Lucene knows the count of its filter) and `M` 16:

- At `r` of 0.6 or more (Lucene's default threshold) the shipped walk is used.
- The expansion multiplier is `round(min(1 / r, M / 2))`, and the minimum to find is `round(min(max(0, 1 / r - 2 * M), M))`.
- At each candidate, the neighbors not seen before are split into passing and failing ones. The target is the degree of the candidate times `min(multiplier, 1 / (1 - f))`, rounded down, where `f` is the number of failing ones over the degree. If `f` is above 0.10 and fewer passing rows than the target were found, the neighbors of the failing ones are read in list order, until the target is reached or the rows looked at reach `2 * M * multiplier - 1`. A failing row of this second step is expanded as well while fewer passing rows than the minimum were found.
- The passing rows found this way are then scored.

`navix`, from section 3 of the paper, with `D` 32, the degree limit of layer 0 (the paper writes `M` for the limit that its rule counts to):

- At each candidate, `s` is the share of all its layer-0 neighbors that pass.
- `s` of 0.5 or more (`onehop-s`): score the passing neighbors.
- Otherwise, if `s * (D + 1) * D` is below `3 * D` (`blind`): score the passing neighbors, then read the neighbor lists of all neighbors in list order and score passing rows from them, until `D` rows were scored at this candidate.
- Otherwise (`directed`): compute the distance of every neighbor, passing or not, score the passing ones, then read the neighbor lists in the order of increasing distance of the neighbor and score passing rows from them, until `D` rows were scored at this candidate.
- "Scored at this candidate" counts passing rows that were not scored before in this walk.

**Figures.** Per seed, cell, and arm, in `filter.tsv`:

- `recall`: recall@10 against a brute force scan of the allowed rows, made by the benchmark's own loop.
- `distancesPerQuery`: distance computations of a query on all layers, a scan included, counted by the instrumented kernels. The brute force of the benchmark is not counted.
- `filterCallsPerQuery`: calls of the predicate, with those of the share sample and of a scan.
- `scanRate`: the share of the queries answered by an exact scan (1 for `scanfirst`).
- `shortAnswers`: queries with fewer than 10 hits.

A hit that the filter does not allow fails the run.

**Pass bars**, judged for S7 and for S8 separately. Each holds with each of the seeds 1, 2, and 3, with the arm and `walk` from the same run:

1. Recall: in each of the 12 cells, `recall` of the arm is at least that of `walk` minus 0.01.
2. Cost: in each of the 12 cells, `distancesPerQuery` of the arm is at most 1.1 times that of `walk`.
3. Gain: in each of the three cells with share 0.1, `distancesPerQuery` of the arm is at most 0.7 times the smaller of those of `walk` and `scanfirst`.

An idea passes when all three hold. `filterCallsPerQuery` and `scanRate` have no bar: what a call costs depends on the predicate of the host, so the timed comparison has to weigh them. A screen times nothing. A pass only sends an arm to the timed comparison of [#162](https://github.com/humemai/tiervec/issues/162), under the adoption rule that is to be written there before it, and no default or threshold changes.

### The storage screen

The screen of S14: the screen preset on its data above with its defaults (shapes `p20`, `p200`, `p2000`, and `a10k`, 3 turnovers, 10 checkpoints, the write mix), once for each of the seeds 1, 2, and 3, with these variants, given to the run. The bars were written on 2026-11-29, before the arm could reopen a tier and before any run of these variants.

| Variant | Settings of the arm `tier` | |
|---|---|---|
| `tier` | none | Today's default, never reopened. Reported. |
| `tier-reopen` | `reopen=true` | Today's storage after a reopen: fp32 vectors on the heap. The control. |
| `tier-mapped` | `reopen=true vectorStorage=MAPPED` | Reported. |
| `tier-sq8` | `reopen=true graph.sq8=true` | Reported. |
| `tier-sq8-mapped` | `reopen=true graph.sq8=true vectorStorage=MAPPED` | The idea: SQ8 codes on the heap, fp32 vectors in the mapped segment files. |

`reopen=true` is a setting of the benchmark arm, not of the library: before the searches of each checkpoint, the arm writes the tier with `checkpoint`, closes it, and opens it again. `vectorStorage` acts on the segments that `open` reads and on no others, so a segment that a seal or a merge builds between two reopens holds its vectors on the heap until the next one. The memory columns are read right after the last reopen. The tail is on the heap in fp32 with every variant.

**Metrics.** `bytesHeldPerRow` is what the index says it holds on the heap, without mapped bytes, and `heapBytesPerRow` is the heap that a full collection gives back after the close; both are per live row. `recallChurnMean`, `distancesPerSearch`, and `quantizedPerSearch` are as in the screen, and a computation on codes counts as one. The `COUNTERS` lines of `result.txt` say how many rows are in segments and in tails after the last reopen, the bytes of the mapped vectors, and the bytes of the files. Resident memory is not measured. The pages of a mapped file that searches and merges read take memory too, which these columns leave out.

**Pass bars.** Each holds with each of the seeds 1, 2, and 3, with `tier-sq8-mapped` and `tier-reopen` from the same run:

1. Memory: on `a10k`, `bytesHeldPerRow` and `heapBytesPerRow` of `tier-sq8-mapped` are each at most 0.5 times those of `tier-reopen`. The other shapes are reported: `p20` and `p200` build no segment, and on `p2000` the tail limit of 2,000 rows is the size of a collection, so much of it is in the tail, which neither setting changes.
2. Recall: on `p2000` and `a10k`, `recallChurnMean` of `tier-sq8-mapped` is at least that of `tier-reopen` minus 0.005.
3. Cost: on `p2000` and `a10k`, `distancesPerSearch` of `tier-sq8-mapped` is at most 1.25 times that of `tier-reopen`.
4. No run has a failing violation.

S14 passes when all four hold. A pass sends it to a run at 100,000 rows, under bars written before that run, and no default changes.

#### The storage screen at 100,000 rows

S14 passed the storage screen with each of the three seeds. These rules were written on 2026-11-29, after those runs and before any run of the storage screen at this size.

`gh workflow run screen.yml --ref <branch> -f shapes=a100k -f seed=<seed> -f variants=<variants>`, once for each of the seeds 1, 2, and 3, with the variants `tier-reopen` (the control), `tier-mapped` (reported), and `tier-sq8-mapped` (the idea), and everything else as in the storage screen. The four bars are those above, each judged on `a100k`: `bytesHeldPerRow` and `heapBytesPerRow` of `tier-sq8-mapped` are each at most 0.5 times those of `tier-reopen`; its `recallChurnMean` is at least that of `tier-reopen` minus 0.005; its `distancesPerSearch` is at most 1.25 times that of `tier-reopen`; and no run has a failing violation. Each holds with each seed. A pass changes no default and times nothing. The measurement of [#164](https://github.com/humemai/tiervec/issues/164), with latency at matched recall and resident bytes, stays open.

### The filter pick screen

The screen of S13. It is the [filter screen](#the-filter-screen) at 10,000 rows, with its data, graph parameters, `k`, `ef`, queries, kinds of filter, and metrics, and with these differences: the allowed shares are 0.5, 0.3, 0.1, 0.03, 0.01, and 0.001 (5,000 down to 10 rows), which makes 18 cells, and the arms are `walk`, `scanfirst`, `acorn`, `navix`, `pick`, and `pick-current`. `gh workflow run screen.yml --ref <branch> -f program=filtered-pick` runs it once for each of the seeds 1, 2, and 3. The rule, the cells, and the bars were written on 2026-11-29, before the program that follows the rule had run. The constants of the rule come from the cells of [S7 and S8](#s7-and-s8-results) at 100,000 rows, not from a run at this size.

**The rule** (arm `pick`, class `FilterPick` in `java/src/bench/java`), for one query with beam `ef` and one sealed segment with `n` live rows:

1. `s` is the share of passing rows among the live rows of the 256-row sample that the library takes for `filterScanBelow`. If `s` × `n` is at most 20 × `ef`, 2,000 rows here, scan. A filter that states a count of at most `ef` is scanned without a sample, as today.
2. Else search the upper layers. From the node reached there, take the first 256 live rows breadth first on layer 0 and ask the predicate about them. `l` is the share of them that passes. No distance is computed for them. `c` = `l` / `s` estimates how the filter follows the query.
3. If `c` is below 0.5, scan. Else, if `c` is at most 1.5, take the walk of `navix` ([S8](#s7-and-s8-results)). Else take the shipped walk.

`pick-current` is the same rule with the shipped walk in place of the walk of `navix`. It has no bar and shows what the filter-aware walk adds.

**Counting.** `filterCallsPerQuery` includes the calls of both samples. The distances of the upper layers count once: where the plan of step 3 is a walk, which searches them a second time in the benchmark, the first count is left out, and a scan chosen in step 3 pays for them. `pick.tsv` has for each cell how often each plan was chosen and the two sampled shares.

**Pass bars.** The best current plan of a cell is the one of `walk` and `scanfirst` with the fewer `distancesPerQuery` among those whose `recall` is at least that of `walk` minus 0.01. Each bar holds with each of the seeds 1, 2, and 3, with all arms from the same run:

1. Recall: in each of the 18 cells, `recall` of `pick` is at least that of `walk` minus 0.01.
2. Cost: in each of the 18 cells, `distancesPerQuery` of `pick` is at most 1.1 times that of the best current plan.
3. Gain: there is a share of 0.1 or more, the same with all three seeds, at which with the random filter `distancesPerQuery` of `pick` is at most 0.7 times that of the best current plan.

S13 passes when all three hold. `filterCallsPerQuery` has no bar. A pass sends the rule to a confirmation at 100,000 rows, under rules written before that run, and no default or threshold changes.

### The budget scan screen

The screen of S15. It is the [filter pick screen](#the-filter-pick-screen) with its 18 cells, its data, graph, `k`, `ef`, queries, and metrics at 10,000 rows, and with other arms, all from one run. `gh workflow run screen.yml --ref <branch> -f program=filtered-budget` runs it once for each of the seeds 1, 2, and 3. These rules were written on 2026-11-29, before the arm `walk-ef`, the change, or any run of them existed. The recall of the walk with the rule before was known then from the same cells ([S13](#s13-results)).

**The rules.** A filtered walk has a budget of `max(50 * ef, rows / 20)` distance computations on layer 0, 5,000 here. A walk passes its budget when the budget stops it, which is when it has computed more than that and its own stop rule has not ended it.

- Before: the exact scan follows a walk that passed its budget only when it has collected fewer than `ef` rows. Otherwise the walk returns the rows that it holds.
- S15: the exact scan follows every walk that passed its budget, whatever it collected.

**Arms.**

- `walk-ef`: the rule before, as benchmark code that copies the walk of the library, so that it stays measurable when the library has changed.
- `walk`: the shipped filtered search with `filterScanBelow` 0, from the library of the commit of the run, which has the rule of S15.
- `scanfirst`: as in the filter screen. Reported.

`filter.tsv` has a new column, `budgetRate`: for `walk-ef`, the share of the queries of the cell whose walk passed its budget. A cell passes its budget with a seed when at least one of its queries does with that seed.

**Pass bars.** Each holds with each of the seeds 1, 2, and 3, with `walk` and `walk-ef` from the same run:

1. Recall: in every cell that passes its budget, `recall` of `walk` is at least 0.99.
2. Unchanged: in every cell where no query passes its budget, `recall` and `distancesPerQuery` of `walk` equal those of `walk-ef`, as `filter.tsv` writes them.

Reported, without a bar: for every cell that passes its budget, what `walk` computes more than `walk-ef`, in distances and in filter calls per query.

S15 passes when both hold. It is a fix of a low recall, decided on [#209](https://github.com/humemai/tiervec/issues/209), and not a tuning: a pass merges the change, and nothing is timed.

### The deleted filter screen

The screen of S16. These rules were written on 2026-11-29, before the program, the changed arms, or any run of them existed. Known then: the cells of [S7 and S8](#s7-and-s8-results) at 100,000 rows and of [S13](#s13-results) at 10,000 rows (the filter-aware walks with their first rule for the scan, without hidden rows), and those of [S15](#s15-results) (the shipped walk of today at 10,000 rows, without hidden rows). `gh workflow run screen.yml --ref <branch> -f program=filtered-deleted` runs it once for each size and each of the seeds 1, 2, and 3.

**Data and graph.** As the [filter screen](#the-filter-screen): 768 dimensions, cosine, 8 clusters, noise of length 0.8, each row in one of the clusters at random, queries that are new rows of a random cluster, one `GraphIndex` with the default parameters built on one thread and sealed, `k` 10, `ef` 100, and the same 500 queries in every cell. Two sizes: 10,000 and 100,000 rows.

**States.** Hidden rows are passed to the search as a tier passes the rows of a segment that a delete or a replace has hidden (`rows` of the search of `SealedGraph` that the tier calls). The graph does not change, and a search with hidden rows is a filtered search with a budget, with or without a filter of the host.

- `fresh`: no hidden row.
- `random30`: 30% of the rows hidden, a uniform choice. 30% is the default of `deadFraction`, above which a tier compacts a segment.
- `cluster30`: 30% of the rows hidden by whole clusters in a random order, and from the first cluster that does not fit a uniform choice, as when one user or topic is forgotten.

The hidden rows are drawn once for each seed and state and are the same in every cell of it.

**Cells.** In each state, the allowed shares 0.5, 0.1, 0.01, and 0.001 of the rows that are not hidden, each with the random, positive, and negative filters of the filter screen, drawn among those rows. The two states with hidden rows also have one cell without a filter of the host (`none`, share 1). That is 38 cells for each size.

**Arms.**

- `walk`: the shipped search with `filterScanBelow` 0, from the library of the commit of the run, so with the rule of S15. A copy of it in the benchmark runs beside it to count rows and list entries. A query on which the two differ in a hit, a score, the distances, or the filter calls fails the run.
- `scanfirst`: the shipped search with `filterScanBelow` 1. Reported. In the cells without a filter of the host it is the scan of the rows that are not hidden.
- `acorn` and `navix`: the walks of S7 and S8 with three changes. The exact scan follows a walk that its budget stops, as it follows the shipped walk since S15, and, as before, a walk that ends with fewer than 100 (`ef`) rows collected. A hidden row fails like a row that the filter does not allow, and the filter of the host is not asked about it. Without a filter of the host, a row passes when it is not hidden. The share `r` of `acorn` is that of the passing rows in its 256-row sample, hidden rows counted as failing, and at `r` of 0.6 or more `acorn` is the shipped walk.
- `acorn-wide` and `navix-wide`: the same with a beam of 200 in place of 100: the walk collects up to 200 rows and stops against the farthest of 200. The budget stays at 5,000 distances, `max(50 * ef, rows / 20)` with `ef` 100 at both sizes, and the scan follows under the same two conditions, with the same 100. Where `acorn-wide` takes the shipped walk, it takes it with the beam of 100.

**Figures** per size, seed, state, cell, and arm, in `deleted.tsv`:

- `recall`: recall@10 against a brute force scan, made by the benchmark's own loop, of the rows that are allowed and not hidden.
- `distancesPerQuery` (all layers, a scan included), `filterCallsPerQuery` (calls of the filter of the host), and `scanRate` (the share of the queries answered by an exact scan).
- `walkRowsPerQuery`: rows of layer 0 that the walk looked at (its mark, the filter, or a distance), each once, without those of a scan.
- `rowsVisitedPerQuery`: `walkRowsPerQuery`, plus all rows of the segment for a query that a scan answered, because a scan reads each of them.
- `listEntriesPerQuery`: entries of layer-0 neighbor lists that the walk read.
- `shortAnswers`: queries with fewer hits than 10 or, if fewer rows are allowed and not hidden, than that many.

A hit that is hidden or not allowed fails the run.

**Pass bars**, judged for each of `acorn`, `navix`, `acorn-wide`, and `navix-wide` on its own. Each holds at both sizes with each of the seeds 1, 2, and 3, with the arm and `walk` from the same run:

1. Recall: in each of the 38 cells, `recall` of the arm is at least that of `walk` minus 0.01.
2. Cost: in each of the 38 cells, `distancesPerQuery` of the arm is at most 1.1 times that of `walk`.
3. Gain: at 100,000 rows, in each of the three states, with the random filter at the share 0.1 and at the share 0.01, `distancesPerQuery` of the arm is at most 0.7 times the smaller of those of `walk` and `scanfirst`.

An arm passes when all three hold. `filterCallsPerQuery`, `scanRate`, the rows, and the list entries have no bar: what they cost depends on the predicate and the machine, which a timed run has to weigh. A pass only sends the arm to the timed comparison of [#162](https://github.com/humemai/tiervec/issues/162), under rules written there before it, and no default, threshold, or API changes.

## The filter range screen

These rules of S19 were written on 2026-11-30, before any run on the data of this screen. The program is `java/src/bench/java/ai/humem/tiervec/FilterRange.java`, run with `-f program=filtered-range`. It times nothing here. Timed runs of the same program have their own rules on [#12](https://github.com/humemai/tiervec/issues/12), posted before the first of them.

- Data: `sift128`, the first rows of `sift-128-euclidean.hdf5` of ann-benchmarks (L2). `dbpedia1536`, the first three shards of [the DBpedia set](BENCHMARKS.md#real-data) at the revision pinned in `screen.yml`, 100,000 rows and 1,000 held-out queries (cosine). `dbpedia768`, the first 768 coordinates of the same rows, scaled to length 1 again.
- One sealed graph with the default build parameters, 10,000 and 100,000 rows, the sizes of a segment. `k` 10, `ef` 100, 500 queries, seeds 1, 2, and 3.
- Filters: random, positive, and negative. A positive filter allows whole clusters, the most similar to the query first; a negative one the least similar first. The 8 clusters come from 5 rounds of k-means that start from rows drawn with the seed. Shares: 0.5, 0.3, 0.2, 0.1, 0.05, 0.03, 0.02, 0.01, 0.005, 0.002, and 0.001.
- Arms: `walk`, the shipped search with a plain predicate and `filterScanBelow` 0; `scanfirst`, the same with `filterScanBelow` 1; `hint`, the shipped search with a `SizedIdFilter` that states the true count.
- Reported per cell: recall@10 against a brute force scan of the allowed rows, distance computations per search, those computed outside the final scan, filter calls, the share of searches that a scan answered, and short answers.
- Recall bound of the walk, which [#12](https://github.com/humemai/tiervec/issues/12) asks to write before its study: recall@10 of `walk` is at least 0.95 in every cell with every seed. The result says whether it holds.
- Candidate for a fast path: for one data set and size, a share `T` such that at every share at or below `T`, with every kind of filter and every seed, `scanfirst` computes no more distances than `walk` and its recall@10 is at least that of `walk` minus 0.001. A candidate only goes to the timed runs. A threshold changes which hits a search can return, so this screen changes none.

## The 1-bit code screen

These rules of S20 and S21 were written on 2026-11-30, before any run of the program on the data of this screen. The program is `java/src/bench/java/ai/humem/tiervec/OneBitScreen.java`, run with `gh workflow run screen.yml --ref <branch> -f program=one-bit`. It asks whether 1-bit codes with an exact rerank are worth building, next to the SQ8 codes with mapped fp32 vectors that [S14](#s14-results) passed. It times nothing and changes nothing in the library.

- Data: `dbpedia1536`, the first three shards of [the DBpedia set](BENCHMARKS.md#real-data) at the revision pinned in `screen.yml`, 100,000 rows and 1,000 held-out queries, cosine. `dbpedia768`, the first 768 coordinates of the same rows, scaled to length 1 again. Seeds 1, 2, and 3. The seed orders the rows, and so the build, and draws the clusters and the rotation.
- One sealed graph with the default build parameters, built in fp32, as the library builds an SQ8 index too. Every variant walks this graph. `k` 10. The beam widths `ef` are 10, 20, 30, 40, 60, 80, 100, 140, 200, 280, 400, 560, 800, 1120, 1600, 2240, and 3200.
- The walk is a copy of the shipped walk of a sealed segment without a filter. With fp32 and with the SQ8 codes of the library, the program compares its hits with those of the library for every query at `ef` 10, 100, and 800, and any difference makes the job red.

| Variant | Walk | Rerank in fp32 | Judged |
|---|---|---|---|
| `fp32` | fp32 rows, so every distance reads the mapped file: `vectorStorage=MAPPED` without codes | none | control |
| `sq8` | the SQ8 codes of the library: `graph.sq8=true` with `vectorStorage=MAPPED`, the idea of S14 | the `ef` results | control |
| `ham` | one sign bit per dimension against the mean of that dimension, Hamming distance (the scheme of `quant=BINARY` of the flat index, [#73](https://github.com/humemai/tiervec/issues/73), on the graph) | the `ef` results | reported |
| `rabitq` | one sign bit per dimension of the residual against the centroid after a random orthogonal rotation, and per row the length of the residual and the cosine between the unit residual and its code; the estimate of RaBitQ with the query in fp32 | the `ef` results | S20 |
| `rabitq-bound` | the codes and the walk of `rabitq` | in the order of the estimates, a row only while its lower bound (epsilon 1.9) is below the 10th exact distance so far | S21 |
| `norot` | `rabitq` without the rotation | the `ef` results | reported |
| `sq8-only` | the codes and the walk of `sq8` | none: the hits are ranked and scored by the code distance; fp32 rows read: zero (S33, [#518](https://github.com/humemai/tiervec/issues/518)) | S33 |

- Parameters from part of the data: the variants with `-a` and `-one` (of `ham`, `rabitq`, and `rabitq-bound`) take the threshold or the centroid from some rows only and encode every row with it, as when rows of another distribution arrive after the parameters were set. The 16 clusters come from 10 rounds of spherical k-means that start from rows drawn with the seed. `-a` takes the rows of clusters in a random order until they hold at least half of the rows. `-one` takes the first 512 rows, in the order of the build, of the largest cluster; 512 is the calibration size of the flat index. SQ8 codes have no shared parameter, so they have no such variant.
- Query subsets: all queries; `outsideA`, those whose nearest cluster is not in the half of `-a`; `outsideOne`, those whose nearest cluster is not the largest.
- Reported per variant, subset, and `ef`: recall@10 against a brute force scan, distances computed on codes per query, and fp32 rows read per query (for `fp32` every distance of the walk, else the rerank).
- Bytes per row: those of one segment whose vectors are mapped (ids, graph, id order, codes), plus the shared parameters of the codes, a dense rotation matrix included, divided by the 100,000 rows. The id maps and the tail of the tier are not counted. Neither resident memory nor time is measured.
- Matched recall: for the targets 0.95 and 0.99, the first `ef` of the grid at which a variant reaches the target, with its costs interpolated linearly in recall between that `ef` and the one before it.

**Bars of `sq8-only` (S33)**, written on 2026-12-12 before any run of the arm, judged in each run: (1) reach, recall@10 of 0.95 and of 0.99 on all queries at some `ef` of the grid; (2) walk, at matched recall of 0.95 and of 0.99 at most 1.5 times the code distances of `sq8`. The curve file also gives, per `ef`, the largest difference between a returned score and its exact fp32 score (`scoreError`, measured, not a bar). A pass leads to a design issue for a per-index storage choice set at creation; it changes no default and no public API. A miss parks the idea, with the measured recall gap as the revisit condition.

**Bars**, judged for `rabitq` (S20) and for `rabitq-bound` (S21), in each run:

1. Reach: the arm reaches recall@10 of 0.99 on all queries at an `ef` of the grid.
2. Memory: its bytes per row are at most 0.5 times those of `sq8`.
3. Reads against SQ8: at matched recall of 0.95 and of 0.99, it reads at most 3 times the fp32 rows of `sq8`.
4. Reads against no codes: at both targets, it reads at most 0.25 times the fp32 rows of `fp32`.
5. Walk: at both targets, it computes at most 3 times the code distances of `sq8`.
6. Parameters from part of the data: for `-a` on `outsideA` and for `-one` on `outsideOne`, at each target, take the first `ef` at which the arm with parameters from all rows reaches the target on that subset; there the arm with parameters from the part has a recall on the same queries of at least that of the arm minus 0.01.

Where a control does not reach a target, bars 3 to 5 against it hold if the arm reaches it. An arm passes when all six bars hold on both data sets with each of the three seeds. A pass sends the code to the timed measurement of [#164](https://github.com/humemai/tiervec/issues/164), under rules written before it; it does not add a code to the library. No default and no public API changes on this screen.

## The quantization screens

The rules of S34 and S35 were written on 2026-12-14, before any run of the program. The program is `java/src/bench/java/ai/humem/tiervec/QuantScreen.java`, run on GitHub runners by the workflow `quant-recall.yml`: `gh workflow run quant-recall.yml --ref <branch> -f study=f16 -f seeds=1,2,3` for S34 and `-f study=q4` for S35. It is Java because the walk copy and the data of the [1-bit code screen](#the-1-bit-code-screen) are there, and a screen needs no Rust parity. It times nothing and changes nothing in the library: the fp16 copy and the 4-bit codes are made inside the program, so no segment format changes. A format change that a pass leads to goes through `docs/SEGMENT-FORMAT.md` in its own issue, for both builds.

- Data, graph, queries, walk, and grid as in the [1-bit code screen](#the-1-bit-code-screen): `dbpedia768` and `dbpedia1536`, 100,000 rows, 1,000 queries, cosine, `k` 10, one sealed graph built in fp32 with the default parameters and SQ8 codes, seeds 1, 2, and 3. The program fails the job when its copy of the walk returns other hits than the library does for the arm `sq8` at `ef` 10, 100, and 800.
- Every arm walks that graph with the distance of its codes and answers from the `ef` results: `fp32` (exact distances, so every distance reads a full row; control), `sq8` (the library codes, then an fp32 rerank; control), `sq8-f16` and `sq8-bf16` (the same walk, the rerank reads the copy rounded to fp16 or bf16), `sq8-only` (no rerank, the hits ranked by the code distance), `q4` (4-bit codes, fp32 rerank), `q4-only` (4-bit codes, no rerank).
- The 4-bit code of a row: the residual of the row against a centroid, rotated by a random orthogonal matrix (drawn from the seed) and scaled to length 1, coded to 16 levels per dimension with the scale (of 16 tried) that maximizes the cosine between the row and its code; per row the residual length and one correction factor, so `dim / 2 + 8` bytes. The distance is the estimate of the inner product of the unit residuals of query and row, as in RaBitQ (Gao and Long, 2024, and its extension to more bits, 2025), with the query in fp32. The program also prints the error of the code distance of `sq8` and of `q4` as a share of the spread of the exact distance (not a bar).
- Churn (S35): 50,000 live ids, 3 rounds. In a round 20% of the live ids (exactly that many distinct ids, drawn at random; an id can be drawn again in a later round) get a new vector from a pool that is used once, then the sealed graph is rebuilt over the live rows (the merge of this screen, a rebuild from the full-precision copy with fresh SQ8 codes). The kind `same` draws the pool from the same mix as the first rows. The kind `shift` takes the first 50,000 rows of some of 8 clusters (spherical k-means on 20,000 rows) as the live set and orders the pool with the rows of the other clusters first, then the unused rows of the selected ones, so the rows drift; a run with no row outside the selected clusters fails. The 4-bit codes are made with the centroid of the first rows kept for all rounds (`q4-stale`) and with the centroid of the live rows at each merge (`q4-refit`); SQ8 has no shared parameter. Beam widths 20, 40, 80, 160, 320, 640, 1280, and 2560. What it does not cover: rows that sit in the tail before the merge, deletes, and the time of a merge.
- Matched recall as in the 1-bit code screen: for 0.95 and 0.99 the first `ef` of the grid that reaches the target, with the costs interpolated linearly in recall between it and the one before.
- Bytes (S34), measured and not computed: the files of the fp32, fp16, and bf16 copies and of the SQ8 codes (codes, base, and delta) written for the graph, divided by its rows, and the heap that each held array takes after full collections.

**Bars of S34**, judged for `sq8-f16` in each run: (1) reach, both targets at some `ef` of the grid whenever `sq8` reaches them; (2) at most 1.05 times the code distances of `sq8` at each target, and when neither `sq8` nor `sq8-f16` reaches a target (a joint miss) the bar holds for that target, so identical curves that both top out below it do not park `sq8-f16`; (3) the largest difference of recall@10 to `sq8` over the grid is at most 0.002; (4) the bytes per vector of the SQ8 codes plus the copy are at most 0.61 times those of `sq8` with the fp32 copy (arithmetic: 0.60 at both dimensions). A pass leads to an issue for the format change (a copy in fp16 for the rerank, in both builds); it changes no default. A miss parks the idea with the measured gap as its revisit condition. `sq8-bf16` is reported only. The joint-miss outcome in bar (2) was written into the rule on 2026-12-14 after the f16 run and before its verdict was read; the verdict is recomputed from that run's raw files with the clarified rule.

**Bars of S35**, judged for `q4` against `sq8` and for `q4-only` against `sq8-only`: (1) reach, both targets at some `ef` of the grid; (2) at most 1.5 times the code distances of the control at each target; (3) at most 0.55 times the code bytes of `sq8` (arithmetic: 0.50); (4) and (5) the bars 1 and 2 again after the third round, for `q4-stale` and `q4-refit` (with the rerank) and for `q4-stale-only` and `q4-refit-only` (without it), in each kind. The curves of every round, and the difference between `stale` and `refit`, are reported and not judged. A pass leads to a design issue for a code in the tier through its updates and merges; a miss parks it, with the gap as the revisit condition. Related and not repeated here: SQ8 without the rerank ([#562](https://github.com/humemai/tiervec/issues/562), `sq8-only` of the 1-bit code screen).

## The construction precision screen

The rules of S45 were written on 2026-12-17, before any run of the program on the data. The dispatched run 50058834316 was labelled S44 at dispatch and is the same registration (S44 went to the dead-share and hard-tail screen of #636, so this one is S45). The program is `java/src/bench/java/ai/humem/tiervec/BuildPrecisionScreen.java`, run on GitHub runners by the workflow `quant-recall.yml`: `gh workflow run quant-recall.yml --ref <branch> -f study=build -f seeds=1,2,3`. It is step 1 of [#642](https://github.com/humemai/tiervec/issues/642): quality and time of the idea, in Java; the Rust build has no such option yet, and the step that measures peak memory comes after this one.

- Option: `new GraphIndex(dim, metric, params, BuildPrecision)` with `FP32` (the default of the three-argument constructor, bit for bit the build of before), `FP16`, or `SQ8` (needs `graph.sq8`). The precision changes only the distances that pick neighbours at insert (the beam walk, the descent, the neighbour selection, the reverse links, the outside slot). `FP16` reads a copy rounded to fp16 and widens it per distance, both for the candidates and for the row that is being inserted; `SQ8` decodes the row that is being inserted from its own codes and walks and selects with the code distance of the library. The stored vectors, the codes, the sealed layout, the search, and the segment format are the same for every arm. A test checks that the default build is identical to `main` before this change (`BuildPrecisionTest`).
- What this step does not do: the fp32 vectors are still held while the graph is built, so no arm lowers the memory of the build here. The bytes that construction reads per vector are the layout of the arrays it reads (fp32 row, fp16 row, or codes plus base, delta, and norm), computed from `dim`; the heap after the build and the peak of the heap pools are printed and not judged. Making the builder drop the fp32 column is step 3, and only for an arm that passes here.
- Data, queries, and seeds as in the [quantization screens](#the-quantization-screens): `dbpedia768` and `dbpedia1536`, 100,000 rows in a random order drawn from the seed, 1,000 queries, cosine, `k` 10, default parameters with SQ8 codes, rows added one at a time in one thread. Every arm is searched by the library the same way (SQ8 walk, fp32 rerank) at `ef` 10, 20, 30, 40, 60, 80, 100, 140, 200, 280, 400, 560, and 800; the truth is an exact scan in fp32. Each arm runs in its own JVM. Build time is wall time on a shared runner, with the arms one after the other in the same job.

**Bars of S45**, judged for `fp16` and for `sq8` against `fp32`, in each run: (1) the largest recall@10 deficit to `fp32` over the grid is at most 0.005; (2) the build time is at most 2.0 times that of `fp32`; (3) the bytes per vector that construction reads are at most 0.51 times (`fp16`, arithmetic 0.50) and 0.30 times (`sq8`, arithmetic 0.25 at both dimensions) those of `fp32`. The first `ef` that reaches recall 0.95 and 0.99, the heap after the build, and the heap peak are reported and not judged. A pass leads to step 2 (the fp16 copy at 1M on Wikipedia Cohere 768 and Caselaw 1536) and step 3 (peak memory of the largest merge) for that arm, and changes no default. A miss parks the arm with the measured gap as its revisit condition; a miss of bar 2 alone, caused by the scalar widening loop of the `fp16` arm, would be revisited with a vectorized widening. A smoke of the program on generated vectors (20,000 rows, 128 dimensions, not data of the screen) ran before the bound of bar 2 was set to 2.0; it showed build times of about 2.2 times (`fp16`) and 1.7 times (`sq8`) with no recall difference.

### S46: the Rust form

Screen S46 is the Rust form of the construction precision screen. Its rules are the ones of the [plan of #642](https://github.com/humemai/tiervec/issues/642#issuecomment-7809833321), written on 2026-12-17 before any run; this section does not restate or change them. Arms: `fp32`, `fp16`, `sq8`, and `sq8sym`; data, rows, seeds, `ef` grid, and the three bars as in S45. The Rust crate has the option `GraphParams::build_precision` (`BuildPrecision::Fp32`, `Fp16`, `Sq8`, `Sq8Sym`), an `Option` whose default `None` is read as fp32 by the in-memory tiers (the build of before, bit for bit, a test holds its graph hashes; the SQLite adapter reads the codes for `None` since #747). The program is `rust/examples/build642.rs` (one process per arm); it reads the data and draws the row order as `BuildPrecisionScreen` does, writes `arm.tsv` and `curve.tsv` in the same columns with the columns `arch`, `kernel` (the kernel that ran: `avxvnni`, `avx2`, `neon-dotprod`, `f16c`, `avx2-fma`, `neon`, or `portable`) and `cpu` after them, and `results/642/report.py` judges them, per architecture. The `sq8sym` arm reads the sum of the codes of each row beside the codes, base, delta, and norm, so its bytes per vector are `dim + 16`. It is run by `gh workflow run quant-recall.yml --ref <branch> -f study=build-rust -f seeds=1,2,3` on an x86-64 and an Arm GitHub runner (12 jobs); a shared runner has whatever CPU it has, and the `kernel` and `cpu` columns say which path a result measured. Nothing here is a timed run.

## The size-threshold screen

Screen S26, rank 3 of the [tier policy](TIER-POLICY.md): the sweep of `smallLimit` and `tailLimit` that [#4](https://github.com/humemai/tiervec/issues/4) asks for, and the seal by age that the policy read from `TieredIndex.sealDue` (once the tier holds `smallLimit` live rows, a non-empty tail older than `tailAgeMs` is sealed, one row included). These rules were written on 2026-11-30, before the first run on CI. Before them the harness had compiled and run one local smoke (shape `p2000`, one turnover, seed 1) to check the setup and the run time; it is not read as a result. It times nothing and changes no default and no public API.

- Workload: the agent-memory runbook of the screen preset (768 dimensions, creates, updates, deletes, and reuses of ids, 3 turnovers, 10 checkpoints, the write mix: searches between the writes, one per 8 written rows, and a probe after every write, every 10th on `a10k`) on the shapes `p200` (20 collections of 200 rows), `p2000` (5 of 2,000), and `a10k` (1 of 10,000), the sizes of [#263](https://github.com/humemai/tiervec/issues/263), with each of the seeds 1, 2, and 3, on the generated data of the screen and on the real pool of [S23](#the-outside-slot-on-real-embeddings). With the pool, the collections of a shape are made one after the other from it.
- Time: the tier reads the age of its tail from `System.nanoTime()`, so the benchmark fixes `tailAgeMs` at 0. Each tier variant keeps a clock of its own (`MemoryArm.Tier`): every written row moves it on by 20 s (3 writes a minute; `fast-a60`: 600 a minute), and searches take no time. Before each write the arm runs the seal by age that a host's timer would have run since the last write, under the condition of `sealDue`, with `sealNow()`, and then lets the tier run the merges that became due. `AgeSealCheck` shows the same case on the library's own clock: after a pause longer than `tailAgeMs`, each single row becomes a segment of one row. A run whose check does not print `OK` is not judged.
- Variants (`java/src/bench/size-screen.variants`): `exact`; the defaults (`smallLimit` 1000, `tailLimit` 2000) with the age of the tail at 60 s (`d-a60`, today's default), 0 (`d-a0`, no seal by age), 10 s (`d-a10s`, every write alone), 600 s (`d-a600`), and 3,600 s (`d-a3600`); `smallLimit` 100, 250, and 4000 at 60 s and at 0 (`s100-a60` to `s4000-a0`); `tailLimit` 500 and 8000 at 0 (`t500-a0`, `t8000-a0`; at 60 s and 3 writes a minute no tail reaches 500 rows); and the defaults at 600 writes a minute (`fast-a60`).
- Columns: `recallChurnMean`, `recallFinal`, `distancesPerSearch`, `rowsBuiltPerRowWritten`, and `bytesHeldPerRow` of `results.tsv`, and from the `COUNTERS` line of each tier variant the seals by age and by size with their rows (mean and buckets of 1, 2 to 10, 11 to 100, 101 to 1,000, and more), the merges and the rows they built, the segments per search, and the most segments of a collection.

The rules. A shape is judged for a variant only if that variant and the one it is compared with ran on it with each seed on both data without a failing violation or a failed maintenance; otherwise the rule does not hold there. All comparisons are per seed and data, so each needs 6 of 6.

1. **The seal by age makes tiny segments that cost work.** On `p2000` or `a10k`, with each seed on both data: at least half of the seals of `d-a60` are seals by age, they hold at most 10 rows on average, and at least one of these holds against `d-a0`: `rowsBuiltPerRowWritten` at least 1.5 times as high, `distancesPerSearch` at least 1.1 times as high, or `recallChurnMean` more than 0.005 lower. If it holds, I file a bug with the counts and a proposed fix; the fix and any change of default go through their own issue and pull request.
2. **Another age is a candidate default.** `d-a0`, `d-a600`, or `d-a3600` is a candidate when, on both `p2000` and `a10k`, with each seed on both data, its `recallChurnMean` is at least that of `d-a60` minus 0.005, its `distancesPerSearch` at most that of `d-a60`, and its `rowsBuiltPerRowWritten` at most 0.67 times that of `d-a60`. The counts do not see what a longer age costs: a row that only the tail holds is not in a checkpoint (the tail is not persisted), so the host replays it after a crash. A candidate's issue states that cost in rows and minutes.
3. **Another `smallLimit` or `tailLimit` is a candidate for a timed study.** A value is a candidate when, at the same age (`-a0` with `d-a0`, `-a60` with `d-a60`), on every shape where it or the default built a graph (`rowsBuiltPerRowWritten` above 0), with each seed on both data, its `recallChurnMean` is at least the default's minus 0.005, its `distancesPerSearch` at most 0.8 times the default's, and its `rowsBuiltPerRowWritten` at most the default's plus 1. A `smallLimit` candidate goes to rank 6 of the policy (the timed exact scan against one graph), a `tailLimit` candidate to the next merge study of #4. `exact` shows the work of a tier that never builds a graph.

`fast-a60` and the bytes are reported and not judged. There is no rerun after a result; a job that does not finish is rerun once unchanged.

## The seal-insert screen

Screen S27, option A of [#297](https://github.com/humemai/tiervec/issues/297), the bug that rule 1 of [S26](#s26-results) found. [The rule](https://github.com/humemai/tiervec/issues/297#issuecomment-7285931010) was posted on 2026-12-01, before the first run on CI; a local smoke on `p200` with `smallLimit` 100 and `tailLimit` 300 only checked that the code runs. It times nothing, and changes no default and no public API: the code is on a research commit that is not merged.

- Option A: `TieredIndex.ageSealInsert()`, package-private, called only by the benchmark arm when a variant sets `ageSeal=insert`. While the newest segment holds fewer than `tailLimit` visible rows, it copies the graph of that segment (as `MergeMode.INSERT` copies the largest), deletes its hidden rows, inserts the rows of the tail, and puts the result in place of the newest segment. Otherwise it seals a new segment, as `sealNow()` does. A seal by size is unchanged.
- Workload and clock: those of [the size-threshold screen](#the-size-threshold-screen), on `p2000` and `a10k`, with each of the seeds 1, 2, and 3, on the generated data and on the real pool of S23, one dispatch per data.
- Variants (`java/src/bench/seal-insert.variants` of the research commit): `exact`; `d-a60` (today: 3 writes a minute, `tailAgeMs` 60 s), the control; `d-a0` (no seal by age); `i-a60` (`d-a60` with option A), judged; `fast-a60` and `fast-i-a60` (600 writes a minute without and with option A), reported.

The bars. Option A passes when all four hold for `i-a60` in each of the 12 cells (2 shapes, 2 data, 3 seeds):

1. Write work: `rowsBuiltPerRowWritten` at most 0.25 times that of `d-a60`, and at most 2 times that of `d-a0`.
2. Search work: `distancesPerSearch` at most 1.05 times that of `d-a60`.
3. Recall: `recallChurnMean` at least that of `d-a60` minus 0.005.
4. No failing violation and no search with fewer than `k` ids.

Reported, deciding nothing: the segments per search, the rows per seal by age, the rows of the graphs that option A copied per row written (a copy is not a built row, as with the insert merge), the merges, the share of graph edges between clusters at the last checkpoint, `exact`, `d-a0`, and the fast-writer pair. The cost of writing a replaced segment to disk is not measured.

## The seal-fold screen

Screen S28, option A of [#297](https://github.com/humemai/tiervec/issues/297) together with a merge that folds the full segments into the largest, for the gap that [S27](#s27-results) left at 10,000 rows. [The rule](https://github.com/humemai/tiervec/issues/297#issuecomment-7288395280) was posted on 2026-12-01, before the run. It times nothing, and changes no default and no public API: the arms are settings of existing keys on top of the research commit of S27, and the commit is not merged.

- The fold: `mergeTriggerRatio` X merges all segments into one when the live rows of the others exceed X times those of the largest, and `mergeMode=INSERT` builds that merge from a copy of the graph of the largest, into which the rows of the others are inserted. `MergeMode.INSERT` alone folds nothing: it acts only on a merge that takes the largest segment, and the count rule takes the smallest. With `REBUILD` a fold rebuilds about (1 + X) / X rows per row it adds, which bar 1 leaves no room for, so it was not run.
- Workload, clock, shapes, seeds, and data: those of [the seal-insert screen](#the-seal-insert-screen), in one dispatch with both data, all jobs at once.
- Variants (`java/src/bench/seal-fold.variants` of the research commit): `d-a60`, the control; `d-a0`; `i-a60` (option A), reported and the check of the port; `i-r25-a60` and `i-r10-a60` (option A with `mergeTriggerRatio` 0.25 or 0.10 and `mergeMode=INSERT`), judged. At 10,000 rows, 0.25 folds when the other segments pass about 2,000 live rows, and 0.10 when they pass about 900 (the ratio of the merge study of [#4](https://github.com/humemai/tiervec/issues/4)).

The bars are the four of [the seal-insert screen](#the-seal-insert-screen), for each judged arm on its own, in each of the 12 cells; a cell that does not run counts as not passed. Reported, deciding nothing: the segments per search, the merges and the merges into the largest (`bigMerges`), the rows that option A copied per row written (the rows that a fold copies are not counted), and the share of graph edges between clusters at the last checkpoint.

## The IVF screen

Screen S32, step 1 of [#404](https://github.com/humemai/tiervec/issues/404): whether an inverted file index can keep up with one sealed graph on the long churn, counted, before any serialized IVF segment is built. These rules were written before any run. The program is the agent-memory benchmark with the arm `ivf` and the variants of `java/src/bench/ivf-screen.variants`, run with `gh workflow run screen.yml --ref <branch> -f program=ivf-screen`, and `results/404/report.py` writes the tables and the verdict. Nothing is timed, and no default or public API changes.

- Data and sizes: the generated data of the screen and the real pool of [S23](#s23-results) (DBpedia, `text-embedding-3-large`, first 768 coordinates, 8 k-means clusters), 768 dimensions, cosine. `a10k` on [the long churn](#the-long-churn) (turnover 15, 15 checkpoints) and `a30k` on the defaults of the screen (turnover 3, 10 checkpoints). Seeds 1, 2, and 3; the seed draws the runbook, and the library seeds are fixed. One replay of each variant per cell, so 12 cells.
- Arms: the sweeps below, each at fp32 and with SQ8 codes. `hnsw`: one sealed graph that every seal merges into (`tier maxSegments=1`), swept over `graph.efSearch` 10, 20, 50, 100, 200, 400; the default is 100. A segment that walks on SQ8 codes reads `compactEfSearch` (60 by default) and not `graph.efSearch`, so the SQ8 variants set both to the sweep value; the report refuses a sweep whose distances per search do not rise with its knob. `ivf`: `IvfIndex` as it is (k-means, `nlist` 4 sqrt(n), retrain when `needsRetrain()` says so), with `overlap=1` (the library default) and with `overlap=2`, each swept over `nprobe` 1, 2, 4, 8, 16, 32, 64. Each code and overlap is an arm, judged on its own. SQ8 `ivf` scans the codes and reranks 5 times `k` in fp32 (the default). `exact` is the reference.
- Figures per cell, all from the files of the run: recall@10 (mean over the checkpoints after the load, `recallChurnMean`), the share of live rows that a search by their own vector did not find (`lostShareMax`, every live row up to 10,000 per checkpoint), the largest fall of recall inside a stretch of checkpoints with no training (below), bytes per row (`bytesHeldPerRow`), and distance computations per row written (`distancesPerRowWritten`, trainings included).
- Matched distance computations: distances per search of the segment (float32 and on codes, each counted as one, the centroid ranking of IVF included) are read from each sweep. The exact scan of the tail of the tier, which `hnsw` has and `ivf` has not, is counted apart (`tailPerSearch`, from the copy of the library that counts distances) and left out. The totals with the tail are reported, not judged. Budgets are 0.5, 1, and 2 times those of `hnsw` at `ef` 100. Recall at a budget is interpolated linearly in the logarithm of the distances between the two nearest points of a sweep, with no extrapolation: above the sweep it is the recall of the last point, and a budget below the cheapest point of either sweep counts as a miss for bar 1, so it is never left out. The limits of the bars are inclusive up to a rounding of 1e-9. Bars 2 to 4 are read at the `ivf` point whose segment distances per search are nearest to the budget of 1 (by the difference of the counts).
- Drift: the largest fall of recall from any checkpoint after the load to a later one, over the whole run, the same measure for every arm. The fall of `ivf` inside a stretch of checkpoints with no training of the lists between them (`trainingsAtCheckpoint<n>`) is reported, not judged.

**Bars**, for each arm on its own (`ivf` of one code and one overlap against `hnsw` of the same code), in each cell:

1. Recall: `ivf` minus `hnsw` at the budgets is at least -0.02 at each of them.
2. Own vector: `lostShareMax` of `ivf` is at most that of `hnsw` plus 0.005.
3. Drift: the fall of `ivf` is at most that of `hnsw` plus 0.01.
4. It pays for itself: its distances per row written are at most 0.8 times those of `hnsw` and its bytes per row at most 1.25 times, or its bytes per row at most 0.8 times and its distances per row written at most 1.25 times.

**Outcomes.** Passed: all four bars hold in all 12 cells for one arm, so a code passes if either overlap does; the report says which overlap passed and gives both. A pass sends the code to the serialized IVF segment and the timed comparison at 1M and 10M rows of #404, under rules written before it. Second batch, 1-bit codes (RaBitQ-style, as in Milvus `IVF_RABITQ`): bars 1 to 3 hold in all cells for one arm, its distances per row written are at most 0.8 times those of `hnsw`, and its bytes per row are more than 1.25 times. Second batch, split and merge of lists instead of a retrain (SPFresh's LIRE): bars 1 and 2 hold in all cells for one arm, and in at least one cell bar 3 fails or its distances per row written are more than 0.8 times those of `hnsw` (the problem a split and merge would remove shows somewhere, while recall holds everywhere). Parked, with the revisit condition below: no code passes and no second batch is admitted. A second batch can be admitted together with a pass. The two second-batch arms need new index code and get their own rules.

What is not claimed: no time, so nothing about latency or throughput; no size above 30,000 rows, so nothing about the 1M and 10M rows of the release gates; no tuning of `IvfIndex` (its retrain triggers, `nlist`, and `rerankFactor` are as shipped, and only `overlap` and `nprobe` are set, and `overlap` is swept); 1-bit codes on the graph (#164) are not an arm, because they exist only as a walk over a static sealed graph in `OneBitScreen`, not under churn. A parked result says that `IvfIndex` as it is does not match the graph on these sizes and this churn, not that no partition index could; it is revisited when the graph misses the memory or latency gates of [#321](https://github.com/humemai/tiervec/issues/321) at 10 million rows, or when `IvfIndex` changes how it assigns rows.

## The dead-share and hard-tail screen

Screen S44, [#636](https://github.com/humemai/tiervec/issues/636): the sweep of `deadFraction` and `hardTailFactor`, the two defaults of the tier that [the tier policy](TIER-POLICY.md) still lists as not swept, in the form of [S26](#s26-results): counts only, generated data and the real pool, seeds 1, 2, and 3. These rules were written before the first run. It times nothing and changes no default and no public API; a value that passes is a candidate, and a change of default goes through its own issue and pull request.

- Data: the generated data of the screen and the real pool of [S23](#the-outside-slot-on-real-embeddings) (DBpedia, `text-embedding-3-large`, first 768 coordinates, 8 k-means clusters), 768 dimensions, cosine, with each of the seeds 1, 2, and 3, so 6 cells per shape. With the pool, the collections of a shape are made one after the other from it. The counters of a shape add up over its collections, so the peak tail of `p2000` is a sum over 5 collections and is not judged; only `a10k` (one collection) is judged on it.
- Shapes. Part `dead`: the long delete-heavy churn, `p2000` and `a10k` with turnover 15 and 15 checkpoints (the settings of [the long churn](#the-long-churn)), so that every row is replaced 15 times and segments gather hidden rows. Part `hard`: a writer faster than the seals, `a10k` with the defaults of the screen (turnover 3, 10 checkpoints). There the host's executor keeps the maintenance task and runs it only every 20,000 written rows (`sealLag=20000` of the arm `tier`, new in the benchmark), so seals fall behind; a write that finds the tail at `hardTailFactor * max(tailLimit, smallLimit)` rows (`awaitCapacity` says no) runs the task at once, as a host that waits for room does. At the defaults (`tailLimit` 2000, `smallLimit` 1000) that is 4,000, 8,000, and 16,000 rows for the factors 2, 4, and 8, and the 10,000 rows of the load fill the tail past the first two.
- Arms (`java/src/bench/dead-screen.variants`, `java/src/bench/hard-screen.variants`): `exact`; `df10`, `df20`, `df30` (the default and the control), and `df50` for `deadFraction` 0.1, 0.2, 0.3, and 0.5; `hf2`, `hf4` (the default and the control), and `hf8` for `hardTailFactor` 2, 4, and 8. Every tier arm keeps the clock of S26 at 3 written rows a minute with no seal by age (`virtualAgeMs=0`), so that the tiny segments of the seal by age ([#297](https://github.com/humemai/tiervec/issues/297)) do not mix into the compactions; the other settings are the defaults.
- Columns, counts only: `recallChurnMean` (recall@10 under churn), `rowsBuiltPerRowWritten`, segments met per search (`segmentsSearched / searchCalls` of the `COUNTERS` line), `distancesPerSearch`, `bytesHeldPerRow`, and the peak tail rows (`tailMax` of the `COUNTERS` line, new), with the merges, `bigMerges`, `hostWaits` (the writes that found the tail full), and `segmentsMax` reported.

The rules. A shape is judged for an arm only if that arm and its control ran on it with each seed on both data without a failing violation or a failed maintenance; otherwise the rule does not hold there. All comparisons are per seed and data, so each needs 6 of 6 on each shape named. The tolerance of recall is that of S26: `recallChurnMean` at least the control's minus 0.005.

1. **A lower `deadFraction` is a candidate.** `df10` or `df20` is a candidate when, on `p2000` and `a10k`, its `recallChurnMean` is within the tolerance and one of `distancesPerSearch` or `bytesHeldPerRow` is at most 0.9 times that of `df30`.
2. **A higher `deadFraction` is a candidate.** `df50` is a candidate when, on `p2000` and `a10k`, its `recallChurnMean` is within the tolerance and its `rowsBuiltPerRowWritten` is at most 0.8 times that of `df30`.
3. **Another `hardTailFactor` is a candidate.** On `a10k`, `hf2` is a candidate when its `recallChurnMean` is within the tolerance and its peak tail rows are at most 0.6 times those of `hf4`; `hf8` is a candidate when its `recallChurnMean` is within the tolerance and its `rowsBuiltPerRowWritten` is at most 0.8 times that of `hf4`.

The columns that a rule does not name are reported next to it and decide nothing; a candidate's issue states what it costs in them. A value that fails its rule stays as a parked idea with the numbers and the condition "revisit when a timed study or a larger churn shows a cost the counts do not". `exact` shows the work of a tier that never builds a graph. There is no rerun after a result; a job that does not finish is rerun once unchanged.

## Results

All runs are the screen preset on its data above, and none has a violation. Nothing is timed. Every variant and shape ran on commit `9754ef8` ([#177](https://github.com/humemai/tiervec/pull/177)), the commit with the bars, once for each of the seeds 1, 2, and 3.

### S1 results

`alpha` 1.2 failed: with every seed it lost recall. On `a10k`:

| Seed | `recallChurnMean` `graph-a10` | `recallChurnMean` `graph-a12` | Difference (needs +0.005 or more) | `distancesPerSearch` ratio (at most 1.25) | Holds | Run |
|---|---|---|---|---|---|---|
| 1 | 0.9747 | 0.9176 | -0.0571 | 0.828 | no | [46047276298](https://github.com/humemai/tiervec/actions/runs/46047276298) |
| 2 | 0.9741 | 0.9508 | -0.0233 | 0.839 | no | [46047279946](https://github.com/humemai/tiervec/actions/runs/46047279946) |
| 3 | 0.9733 | 0.9140 | -0.0593 | 0.820 | no | [46047284166](https://github.com/humemai/tiervec/actions/runs/46047284166) |

It also computed 2.0 to 2.1 times the distances per written row. The gap was larger on `p2000`: `recallChurnMean` 0.7694, 0.7565, and 0.7653 for `graph-a12` against 0.9994, 0.9994, and 0.9997 for `graph-a10` with the seeds 1, 2, and 3.

The cause was measured afterwards ([next section](#why-alpha-12-failed)). No data with a lower intrinsic dimension at these sizes was run. The result is about `alpha` in this graph, which does not have the repair rules of FreshDiskANN. It belongs to [#161](https://github.com/humemai/tiervec/issues/161).

### Why alpha 1.2 failed

Until the change of [S4](#s4-results), `GraphIndex` took the candidates of a list in increasing distance and dropped one only when `alpha` times its distance to a kept neighbor was at most its distance to the node. It did this in one pass and stopped when the list was full. On this data the candidates of a node are nearly all about as far from each other as from the node, so at `alpha` 1.2 the rule dropped almost none, the list was full before the far candidates were looked at, and the far candidates are the ones that lead to other clusters. The layer-0 graph then came apart under churn. Low out-degrees were not the cause: they were no more common at `alpha` 1.2.

Measured on `a10k` with seed 1, on commit `79199be`, run [46123331066](https://github.com/humemai/tiervec/actions/runs/46123331066), with the [shape of the graphs](AGENT-MEMORY-BENCHMARK.md#the-shape-of-the-graphs). The recall of both variants equals that of S1, so the counting changed nothing.

| Checkpoint | Variant | Recall | Degree, median | Degree, 10th percentile | Share below `M` | Cross-cluster share | Live rows listed by no live row | Live rows unreached at layer 0 |
|---|---|---|---|---|---|---|---|---|
| 0 | `graph-a10` | 0.9530 | 21 | 10 | 0.2164 | 0.0037 | 0 | 0 |
| 0 | `graph-a12` | 0.9330 | 19 | 16 | 0.0005 | 0.0003 | 0 | 0 |
| 1 | `graph-a10` | 0.9750 | 28 | 16 | 0.0969 | 0.0044 | 7 | 0 |
| 1 | `graph-a12` | 0.9260 | 28 | 17 | 0.0330 | 0.0006 | 253 | 6147 |
| 4 | `graph-a10` | 0.9790 | 25 | 14 | 0.1280 | 0.0027 | 51 | 0 |
| 4 | `graph-a12` | 0.9420 | 25 | 16 | 0.0697 | 0.0010 | 354 | 5090 |
| 7 | `graph-a10` | 0.9710 | 29 | 16 | 0.0876 | 0.0012 | 21 | 2 |
| 7 | `graph-a12` | 0.8640 | 29 | 18 | 0.0319 | 0.0004 | 722 | 6363 |
| 10 | `graph-a10` | 0.9830 | 25 | 14 | 0.1386 | 0.0006 | 33 | 0 |
| 10 | `graph-a12` | 0.9140 | 26 | 16 | 0.0864 | 0.0027 | 672 | 8215 |

| Caller | Variant | Selections | Stopped at the limit before the last candidate | Candidates examined | Kept entries that came from the fill |
|---|---|---|---|---|---|
| insert | `graph-a10` | 42,687 | 51.7% | 62.1% | 0.0% |
| insert | `graph-a12` | 42,687 | 98.1% | 9.3% | 0.0% |
| reverse | `graph-a10` | 303,345 | 15.1% | 99.5% | 33.5% |
| reverse | `graph-a12` | 479,210 | 99.6% | 96.9% | 0.1% |
| repair | `graph-a10` | 127,701 | 2.4% | 98.7% | 54.3% |
| repair | `graph-a12` | 131,066 | 99.1% | 26.8% | 0.2% |

An unreached row can still be found, because a search starts on layer 0 at the node that the upper layers lead to. Read from the code and not measured: `consolidate()` links an unreached row only when a search through those upper layers finds a row that the walk from the entry reaches, so it does not join a part that the upper layers lead into. At `alpha` 1.0 the graph stayed in one piece in these three turnovers, but its share of cross-cluster edges fell from 0.0044 at checkpoint 1 to 0.0006 at checkpoint 10; the [long churn](#the-long-churn) follows it further.

### S2 results

| Seed | `recallChurnMean` `tier-m1` | `recallChurnMean` `tier-m1-insert` | Difference (needs -0.005 or more) | `distancesPerRowWritten` ratio (at most 0.7) | Holds | Run |
|---|---|---|---|---|---|---|
| 1 | 0.9851 | 0.9748 | -0.0103 | 0.528 | no | [46047276298](https://github.com/humemai/tiervec/actions/runs/46047276298) |
| 2 | 0.9837 | 0.9796 | -0.0041 | 0.529 | yes | [46047279946](https://github.com/humemai/tiervec/actions/runs/46047279946) |
| 3 | 0.9821 | 0.9788 | -0.0033 | 0.523 | yes | [46047284166](https://github.com/humemai/tiervec/actions/runs/46047284166) |

Insertion cost 0.52 to 0.53 times the distances of a rebuild per written row, so the cost bar held. The recall bar failed with seed 1, so the idea failed. With all three seeds insertion ended below the rebuild, by 0.0033 to 0.0103.

At the default `maxSegments` of 8, `tier-insert` gave the same number as `tier` in every column but the heap, and the same curve, on every shape and seed: `MergeMode.INSERT` changed nothing there.

### S3 results

The change is `CHUNK_SHIFT` from 10 to 6 in `GraphIndex.java` (commit `570cfcc`, on a branch that is not merged). `tier` and `graph-a10` ran with seed 1 on two runners with 8 lanes: with 1,024 slots on `9754ef8` ([46048690710](https://github.com/humemai/tiervec/actions/runs/46048690710)), with 64 slots on `570cfcc` ([46048694959](https://github.com/humemai/tiervec/actions/runs/46048694959)). An earlier run of `570cfcc` landed on 16 lanes ([46047308966](https://github.com/humemai/tiervec/actions/runs/46047308966)) and is not used for the bar; it held the same bytes per row.

| Shape | `bytesHeldPerRow` `tier` | `graph-a10`, 1,024 slots | `graph-a10`, 64 slots | 64 slots over `tier` | `heapBytesPerRow` `tier` | 1,024 slots | 64 slots |
|---|---|---|---|---|---|---|---|
| `p20` | 33,621 | 158,512 | 10,096 | 0.30 | 39149 | 159526 | 11110 |
| `p200` | 18,049 | 16,079 | 4,206 | 0.23 | 18744 | 16183 | 4311 |
| `p2000` | 6,510 | 5,009 | 4,020 | 0.62 | 6578 | 5022 | 4066 |
| `a10k` | 4,403 | 4,067 | 3,988 | 0.91 | 5670 | 4071 | 3994 |

On every shape `recallChurnMean`, `distancesPerSearch`, `distancesPerRowWritten`, and the recall curve of `graph-a10` were equal in the two runs, so the bar was passed. The factor of about four is a matter of small collections: at 200 rows the graph with 1,024 slots already held less than the tier. A pass here changes no default. The screen runs none of the library's tests and times nothing, so the change needs both before it can ship.

The first run of the timed comparison of [#181](https://github.com/humemai/tiervec/issues/181), on 2026-11-29, read 1 of its 8 figures, so by the rules posted before it, it did not decide whether 64 slots pass, and the whole study ran once more, unchanged ([result](https://github.com/humemai/tiervec/issues/181#issuecomment-7263159932)). The second run, on 2026-12-01, read none of the 8 figures (2 WEAK, 6 INVALID) and has no COST figure, so by the same rules 64 slots neither passes nor fails, the timed condition stays open, and there is no further rerun ([files of both runs](../results/181/README.md)).

### S4 results

Two passes passed with every seed. The runs are on commit `7995ddd`, once per seed, all on runners with 16 vector lanes, and none has a violation. `graph-a12` and `graph-a10` are compared in the same run.

| Seed | Shape | `recallChurnMean` `graph-a12` | `graph-a10` | Difference (needs -0.002 or more) | `distancesPerSearch` ratio (at most 1.25) | Holds | Run |
|---|---|---|---|---|---|---|---|
| 1 | `a10k` | 0.9743 | 0.9747 | -0.0004 | 1.035 | yes | [46125751544](https://github.com/humemai/tiervec/actions/runs/46125751544) |
| 1 | `p2000` | 0.9998 | 0.9994 | +0.0004 | 0.994 | yes | [46125751544](https://github.com/humemai/tiervec/actions/runs/46125751544) |
| 2 | `a10k` | 0.9771 | 0.9741 | +0.0030 | 1.033 | yes | [46125754168](https://github.com/humemai/tiervec/actions/runs/46125754168) |
| 2 | `p2000` | 0.9999 | 0.9994 | +0.0005 | 0.992 | yes | [46125754168](https://github.com/humemai/tiervec/actions/runs/46125754168) |
| 3 | `a10k` | 0.9741 | 0.9733 | +0.0008 | 1.033 | yes | [46125756314](https://github.com/humemai/tiervec/actions/runs/46125756314) |
| 3 | `p2000` | 0.9999 | 0.9997 | +0.0002 | 0.990 | yes | [46125756314](https://github.com/humemai/tiervec/actions/runs/46125756314) |

| Seed | Most unreached rows of `graph-a12` on `a10k` at any checkpoint (at most 10) | Checkpoints above 10 | First of them | Holds |
|---|---|---|---|---|
| 1 | 1 | 0 of 11 | none | yes |
| 2 | 0 | 0 of 11 | none | yes |
| 3 | 0 | 0 of 11 | none | yes |

| Seed | Shape | `distancesPerRowWritten` ratio | `recallFinal`, `graph-a12` / `graph-a10` | Most unreached rows, `graph-a12` / `graph-a10` | Cross-cluster share at checkpoint 10, `graph-a12` / `graph-a10` |
|---|---|---|---|---|---|
| 1 | `a10k` | 2.516 | 0.9850 / 0.9830 | 1 / 2 | 0.0003 / 0.0006 |
| 1 | `p2000` | 3.594 | 0.9990 / 0.9990 | 0 / 0 | 0.0150 / 0.0202 |
| 2 | `a10k` | 2.521 | 0.9760 / 0.9560 | 0 / 3 | 0.0001 / 0.0006 |
| 2 | `p2000` | 3.611 | 1.0000 / 1.0000 | 0 / 0 | 0.0156 / 0.0203 |
| 3 | `a10k` | 2.515 | 0.9830 / 0.9830 | 0 / 1 | 0.0002 / 0.0004 |
| 3 | `p2000` | 3.614 | 0.9995 / 0.9995 | 0 / 1 | 0.0161 / 0.0203 |

With one pass, in the runs of [S1](#s1-results), `recallChurnMean` of `graph-a12` was 0.9140 to 0.9508 on `a10k` and 0.7565 to 0.7694 on `p2000`; with two passes it was 0.9741 to 0.9771 and 0.9998 to 0.9999. At `alpha` 1.0 nothing moved: with every seed and on both shapes, `recallChurnMean`, `recallFinal`, `recallLowest`, `distancesPerSearch`, and `distancesPerRowWritten` of `graph-a10` equal those of the S1 runs on commit `9754ef8`.

Two passes bring `alpha` 1.2 level with `alpha` 1.0 in recall, not clearly above it: the difference was -0.0004 to +0.0030 on `a10k` and +0.0002 to +0.0005 on `p2000`. The writes cost much more. A written row took 2.5 times the distance computations of `graph-a10` on `a10k` and 3.6 times on `p2000`, which is 1.19 to 1.23 and 1.29 to 1.30 times those of one pass at `alpha` 1.2. The default `alpha` stays 1.0. The runs cover three turnovers. At checkpoint 10 `graph-a12` had a smaller share of edges between clusters than `graph-a10` in every run and shape, and the [long churn](#the-long-churn), in which `graph-a10` came apart, was not part of these runs; it ran with two passes afterwards ([S9](#s9-results)). Nothing is timed. The library's fast tests passed on the same commit (run [46125748729](https://github.com/humemai/tiervec/actions/runs/46125748729)).

### S6 results

The [long churn](#the-long-churn) ran on commit `7ab31fd`, once per seed, with seed 1 on a runner with 8 vector lanes and the seeds 2 and 3 on runners with 16. No run has a failing violation. Each variant is compared with its control in the same run.

| Seed | Variant / control | `recallChurnMean` | Difference (needs -0.005 or more) | `recallFinal` | Difference (needs -0.01 or more) | Most unreached rows at any checkpoint (at most 10) | Run |
|---|---|---|---|---|---|---|---|
| 1 | `graph-a10` / `rebuild` | 0.9772 / 0.9799 | -0.0027 (holds) | 0.9800 / 0.9850 | -0.0050 (holds) | 8523 / 0 (fails) | [46123693234](https://github.com/humemai/tiervec/actions/runs/46123693234) |
| 1 | `tier-m1-insert` / `tier-m1` | 0.9836 / 0.9869 | -0.0033 (holds) | 0.9860 / 0.9870 | -0.0010 (holds) | 7954 / 0 (fails) | [46123693234](https://github.com/humemai/tiervec/actions/runs/46123693234) |
| 2 | `graph-a10` / `rebuild` | 0.9750 / 0.9800 | -0.0050 (holds) | 0.9720 / 0.9730 | -0.0010 (holds) | 6836 / 2 (fails) | [46123694997](https://github.com/humemai/tiervec/actions/runs/46123694997) |
| 2 | `tier-m1-insert` / `tier-m1` | 0.9824 / 0.9865 | -0.0041 (holds) | 0.9760 / 0.9710 | +0.0050 (holds) | 8391 / 0 (fails) | [46123694997](https://github.com/humemai/tiervec/actions/runs/46123694997) |
| 3 | `graph-a10` / `rebuild` | 0.9700 / 0.9793 | -0.0093 (fails) | 0.9730 / 0.9790 | -0.0060 (holds) | 8469 / 0 (fails) | [46123696956](https://github.com/humemai/tiervec/actions/runs/46123696956) |
| 3 | `tier-m1-insert` / `tier-m1` | 0.9810 / 0.9850 | -0.0040 (holds) | 0.9800 / 0.9830 | -0.0030 (holds) | 8105 / 0 (fails) | [46123696956](https://github.com/humemai/tiervec/actions/runs/46123696956) |

| Seed | Variant | First checkpoint with more than 10 unreached rows | Checkpoints above 10 | Cross-cluster share at checkpoint 15 | The control's |
|---|---|---|---|---|---|
| 1 | `graph-a10` | 5 | 8 of 16 | 0.0008 | 0.0142 |
| 1 | `tier-m1-insert` | 5 | 9 of 16 | 0.0004 | 0.0116 |
| 2 | `graph-a10` | 7 | 8 of 16 | 0.0001 | 0.0153 |
| 2 | `tier-m1-insert` | 4 | 12 of 16 | 0.0006 | 0.0130 |
| 3 | `graph-a10` | 5 | 9 of 16 | 0.0002 | 0.0148 |
| 3 | `tier-m1-insert` | 5 | 11 of 16 | 0.0002 | 0.0118 |

S6 failed, also at the default `alpha` 1.0. The live graph and the insert merge both came apart on layer 0 with every seed, while no control had more than 2 unreached rows at any checkpoint, and they ended with far fewer edges between clusters than their controls. Recall stayed within its bounds in all comparisons but one while this happened. A probable reason, read from the code and not measured, is that a search starts layer 0 at the node that the upper layers lead to. `graph-a12`, which the bar does not judge and which here still selected in one pass, had a `recallChurnMean` 0.0448 to 0.0751 below that of `rebuild`, and up to 9,223 unreached rows. `INSERT` so stays off by default.

### S7 and S8 results

Both failed. Each held bar 2 in every cell and missed bars 1 and 3. The bars are those of commit `3dfa6b6`, written before the code and before the run, and are unchanged.

The run is on commit `fb2fd59` ([#189](https://github.com/humemai/tiervec/pull/189)), [46135128948](https://github.com/humemai/tiervec/actions/runs/46135128948), one job per seed. The vector lanes of the runners were 16 with seed 1, 16 with seed 2, and 8 with seed 3. No job has a failure, and no query of any arm had fewer than 10 hits. Without a filter, the graph at `ef` 100 has a recall of 0.7128 to 0.7238 with 2,244 to 2,249 distances per query, so this data is hard for the graph before any filter. The recall of the exact scan is 0.9998 or more and not always 1; a probable reason, not checked, is that the brute force of the benchmark and the kernels of the library round differently where two rows are about equally near.

| Idea | Bar | Cells that hold, seed 1 | seed 2 | seed 3 | Holds |
|---|---|---|---|---|---|
| S7 `acorn` | 1, recall | 11 of 12 | 11 of 12 | 11 of 12 | no |
| S7 `acorn` | 2, cost | 12 of 12 | 12 of 12 | 12 of 12 | yes |
| S7 `acorn` | 3, gain at share 0.1 | 1 of 3 | 1 of 3 | 1 of 3 | no |
| S8 `navix` | 1, recall | 9 of 12 | 9 of 12 | 9 of 12 | no |
| S8 `navix` | 2, cost | 12 of 12 | 12 of 12 | 12 of 12 | yes |
| S8 `navix` | 3, gain at share 0.1 | 2 of 3 | 2 of 3 | 1 of 3 | no |

Every miss:

| Idea | Bar | Filter | Share | Seeds that miss it | Measured with those seeds |
|---|---|---|---|---|---|
| S7 `acorn` | 1 | random | 0.01 | 1, 2, 3 | recall below that of `walk` by 0.0432 to 0.0510 |
| S7 `acorn` | 3 | positive | 0.1 | 1, 2, 3 | 1.029 to 1.041 times the distances of the cheaper plan |
| S7 `acorn` | 3 | negative | 0.1 | 1, 2, 3 | 1.000 times the distances of the cheaper plan |
| S8 `navix` | 1 | random | 0.01 | 1, 2, 3 | recall below that of `walk` by 0.0246 to 0.0262 |
| S8 `navix` | 1 | positive | 0.1 | 1, 2, 3 | recall below that of `walk` by 0.0544 to 0.0580 |
| S8 `navix` | 1 | negative | 0.5 | 1, 2, 3 | recall below that of `walk` by 0.0300 to 0.0442 |
| S8 `navix` | 3 | positive | 0.1 | 3 | 0.702 times the distances of the cheaper plan |
| S8 `navix` | 3 | negative | 0.1 | 1, 2, 3 | 0.989 to 0.997 times the distances of the cheaper plan |

Recall@10, the lowest to the highest of the three seeds:

| Filter | Share | Correlation | `walk` | `scanfirst` | `acorn` | `navix` |
|---|---|---|---|---|---|---|
| random | 0.5 | 1.00 | 0.8314 to 0.8366 | 1.0000 | 0.8774 to 0.8828 | 0.8396 to 0.8488 |
| random | 0.1 | 0.99 to 1.00 | 0.8602 to 0.8660 | 1.0000 | 0.9044 to 0.9120 | 0.9854 to 0.9884 |
| random | 0.01 | 0.96 to 1.04 | 0.9998 to 1.0000 | 0.9998 to 1.0000 | 0.9490 to 0.9566 | 0.9738 to 0.9754 |
| random | 0.001 | 0.94 to 1.04 | 1.0000 | 1.0000 | 1.0000 | 1.0000 |
| positive | 0.5 | 2.00 | 0.7150 to 0.7238 | 0.9998 to 1.0000 | 0.7168 to 0.7238 | 0.7168 to 0.7238 |
| positive | 0.1 | 7.99 to 8.00 | 0.7606 to 0.7670 | 1.0000 | 0.7930 to 0.8020 | 0.7032 to 0.7096 |
| positive | 0.01 | 7.85 to 8.12 | 0.8596 to 0.8662 | 0.9998 to 1.0000 | 0.9666 to 0.9736 | 0.9880 to 0.9906 |
| positive | 0.001 | 7.12 to 8.00 | 1.0000 | 1.0000 | 1.0000 | 1.0000 |
| negative | 0.5 | 0.00 | 0.9968 to 1.0000 | 1.0000 | 0.9950 to 1.0000 | 0.9526 to 0.9700 |
| negative | 0.1 | 0.00 | 1.0000 | 1.0000 | 1.0000 | 0.9904 to 0.9968 |
| negative | 0.01 | 0.00 | 1.0000 | 1.0000 | 1.0000 | 1.0000 |
| negative | 0.001 | 0.00 | 1.0000 | 1.0000 | 1.0000 | 1.0000 |

Distance computations per query:

| Filter | Share | `walk` | `scanfirst` | `acorn` | `navix` |
|---|---|---|---|---|---|
| random | 0.5 | 3,611 to 3,623 | 50,081 to 50,082 | 2,881 to 2,884 | 2,614 to 2,628 |
| random | 0.1 | 5,086 to 5,088 | 10,081 to 10,082 | 866 to 868 | 2,349 to 2,368 |
| random | 0.01 | 6,086 to 6,088 | 1,081 to 1,082 | 272 to 301 | 322 to 348 |
| random | 0.001 | 5,186 to 5,188 | 181 to 182 | 181 to 182 | 182 to 183 |
| positive | 0.5 | 2,245 to 2,255 | 50,081 to 50,082 | 2,245 to 2,435 | 2,245 to 2,435 |
| positive | 0.1 | 2,634 to 2,636 | 10,081 to 10,082 | 2,710 to 2,743 | 1,822 to 1,850 |
| positive | 0.01 | 5,086 to 5,089 | 1,081 to 1,082 | 929 to 934 | 1,871 to 1,877 |
| positive | 0.001 | 5,186 to 5,188 | 181 to 182 | 252 to 255 | 275 to 276 |
| negative | 0.5 | 54,875 to 55,088 | 50,081 to 50,082 | 49,794 to 50,082 | 47,591 to 48,458 |
| negative | 0.1 | 15,086 to 15,088 | 10,081 to 10,082 | 10,081 to 10,082 | 9,965 to 10,049 |
| negative | 0.01 | 6,086 to 6,088 | 1,081 to 1,082 | 1,081 to 1,082 | 1,081 to 1,082 |
| negative | 0.001 | 5,186 to 5,188 | 181 to 182 | 181 to 182 | 181 to 182 |

Filter calls per query:

| Filter | Share | `walk` | `scanfirst` | `acorn` | `navix` |
|---|---|---|---|---|---|
| random | 0.5 | 673 to 675 | 100,256 | 5,841 to 5,867 | 3,816 to 3,841 |
| random | 0.1 | 2,288 to 2,295 | 100,256 | 8,100 to 8,108 | 10,613 to 10,631 |
| random | 0.01 | 105,007 | 100,256 | 19,402 to 22,212 | 21,756 to 24,599 |
| random | 0.001 | 105,007 | 100,256 | 100,619 to 100,630 | 101,382 to 101,408 |
| positive | 0.5 | 369 to 384 | 100,256 | 2,420 to 2,812 | 2,164 to 2,558 |
| positive | 0.1 | 450 to 463 | 100,256 | 3,540 to 3,936 | 2,174 to 2,564 |
| positive | 0.01 | 2,654 to 2,867 | 100,256 | 11,498 to 11,833 | 10,677 to 11,034 |
| positive | 0.001 | 105,007 | 100,256 | 109,737 to 110,074 | 110,335 to 110,370 |
| negative | 0.5 | 104,588 to 105,007 | 100,256 | 99,741 to 100,330 | 95,633 to 97,399 |
| negative | 0.1 | 105,007 | 100,256 | 100,524 | 99,361 to 100,332 |
| negative | 0.01 | 105,007 | 100,256 | 100,524 to 100,525 | 100,723 to 100,731 |
| negative | 0.001 | 105,007 | 100,256 | 100,524 to 100,525 | 100,723 to 100,766 |

Scan rate (`scanfirst` is 1 in every cell):

| Filter | Share | `walk` | `acorn` | `navix` |
|---|---|---|---|---|
| random | 0.5 | 0.000 | 0.000 | 0.000 |
| random | 0.1 | 0.000 | 0.000 | 0.000 |
| random | 0.01 | 1.000 | 0.080 to 0.112 | 0.106 to 0.134 |
| random | 0.001 | 1.000 | 1.000 | 1.000 |
| positive | 0.5 | 0.000 | 0.000 to 0.004 | 0.000 to 0.004 |
| positive | 0.1 | 0.000 | 0.000 to 0.004 | 0.000 to 0.004 |
| positive | 0.01 | 0.000 to 0.002 | 0.000 to 0.004 | 0.000 to 0.004 |
| positive | 0.001 | 1.000 | 1.000 | 1.000 |
| negative | 0.5 | 0.996 to 1.000 | 0.994 to 1.000 | 0.948 to 0.966 |
| negative | 0.1 | 1.000 | 1.000 | 0.986 to 0.996 |
| negative | 0.01 | 1.000 | 1.000 | 1.000 |
| negative | 0.001 | 1.000 | 1.000 | 1.000 |

What the cells show:

- Random filters, share 0.1: `acorn` computed 0.17 times the distances of `walk` with a recall of 0.9044 to 0.9120 against 0.8602 to 0.8660, and `navix` 0.46 to 0.47 times with 0.9854 to 0.9884.
- Random filters, share 0.01: `walk` scans every query. The new walks computed 272 to 301 (`acorn`) and 322 to 348 (`navix`) distances against 1,081 to 1,082 of `scanfirst`, at a recall of 0.9490 to 0.9566 and 0.9738 to 0.9754, which misses bar 1.
- Negatively correlated filters: the new walks ended in a scan in a share of 0.948 to 1.000 of the queries of a cell, with 0.95 to 1.00 times the distances of `scanfirst`, so they gained little or nothing over a scan. A probable reason, read from the code and not measured, is that only passing rows become candidates and few or none is within two hops of the node where layer 0 starts.
- Filter calls are the price where no scan runs. With random filters at share 0.1, `walk` asked 2,288 to 2,295 times per query, `acorn` 8,100 to 8,108, and `navix` 10,613 to 10,631.

Neither arm goes to a timed comparison as registered. A rule that uses a walk only where it gained here would be a new idea, with bars written before its run. The timed comparison and the adoption rule stay open on [#162](https://github.com/humemai/tiervec/issues/162), and the library is unchanged.

### S9 results

S9 failed. The runs are on commit `0191197` ([#188](https://github.com/humemai/tiervec/pull/188)), once per seed, all on runners with 16 vector lanes, and none has a failing violation. `graph-a12` selects in two passes here ([S4](#s4-results)) and is compared with `rebuild` in the same run. The columns for one pass come from the runs of [S6](#s6-results).

| Seed | `recallChurnMean` `graph-a12` / `rebuild` | Difference (needs -0.005 or more) | `recallFinal` `graph-a12` / `rebuild` | Difference (needs -0.01 or more) | Most unreached rows at any checkpoint, `graph-a12` / `rebuild` (`graph-a12` at most 10) | Run |
|---|---|---|---|---|---|---|
| 1 | 0.9783 / 0.9799 | -0.0016 (holds) | 0.9800 / 0.9850 | -0.0050 (holds) | 9204 / 0 (fails) | [46134859212](https://github.com/humemai/tiervec/actions/runs/46134859212) |
| 2 | 0.9769 / 0.9800 | -0.0031 (holds) | 0.9780 / 0.9730 | +0.0050 (holds) | 9213 / 2 (fails) | [46134861588](https://github.com/humemai/tiervec/actions/runs/46134861588) |
| 3 | 0.9733 / 0.9793 | -0.0060 (fails) | 0.9770 / 0.9790 | -0.0020 (holds) | 9139 / 0 (fails) | [46134863884](https://github.com/humemai/tiervec/actions/runs/46134863884) |

| Seed | First checkpoint with more than 10 unreached rows, two passes / one pass | Checkpoints above 10, two passes / one pass | Most unreached rows, two passes / one pass | Cross-cluster share at checkpoint 15, two passes / one pass / `rebuild` |
|---|---|---|---|---|
| 1 | 4 / 1 | 12 of 16 / 15 of 16 | 9204 / 9212 | 0.0003 / 0.0006 / 0.0142 |
| 2 | 6 / 1 | 10 of 16 / 15 of 16 | 9213 / 9223 | 0.0000 / 0.0000 / 0.0153 |
| 3 | 4 / 1 | 12 of 16 / 15 of 16 | 9139 / 9138 | 0.0000 / 0.0000 / 0.0148 |

| Seed | `recallChurnMean` of `graph-a12`, two passes / one pass | `distancesPerSearch`, two passes over `rebuild` | over `graph-a10` | `distancesPerRowWritten`, two passes over `rebuild` | over `graph-a10` | over one pass |
|---|---|---|---|---|---|---|
| 1 | 0.9783 / 0.9313 | 1.140 | 1.041 | 7.236 | 2.460 | 1.357 |
| 2 | 0.9769 / 0.9049 | 1.134 | 1.042 | 6.992 | 2.480 | 1.330 |
| 3 | 0.9733 / 0.9345 | 1.129 | 1.039 | 7.246 | 2.678 | 1.360 |

The bound on unreached rows failed with every seed: at its worst checkpoint `graph-a12` left 9,139 to 9,213 of 10,000 rows unreached at layer 0, and `rebuild` at most 2. The mean-recall bound failed with seed 3, and the final-recall bound held with every seed. The graph came apart, as was expected when the bar was registered. The default `alpha` stays 1.0.

Two passes still did better than one. `recallChurnMean` was 0.0016 to 0.0060 below that of `rebuild`, against 0.0448 to 0.0751 with one pass, and more than 10 rows were first unreached at checkpoint 4 to 6, against checkpoint 1. The most unreached rows stayed about the same (9,138 to 9,223 with one pass). A written row took 1.33 to 1.36 times the distance computations of one pass, 2.46 to 2.68 times those of `graph-a10`, and 6.99 to 7.25 times those of `rebuild`.

The other four variants repeat their runs of S6. With the seeds 2 and 3, every column of `results.tsv` but the heap and all of `graph.tsv` are equal. With seed 1, whose runner in S6 had 8 vector lanes, one `distancesPerRowWritten` differs by 0.1 and a few cells of `graph.tsv` differ, while the unreached rows are equal at every checkpoint.

### S10 and S11 results

Both failed. With every seed, `tier-split` and `tier-shared` held the distance bound on `a10k` and `a100k` and missed the recall bound there. The runs are on commit `4b10483`, once per seed, with seed 1 on a runner with 8 vector lanes and the seeds 2 and 3 on runners with 16, and none has a failing violation. `sharedBeam` was tried on a branch and is not in the library.

`tier-split` (S10):

| Seed | Shape | `recallChurnMean` `tier-split` / `tier` | Difference (needs -0.005 or more) | `distancesPerSearch` `tier-split` / `tier` | Ratio | Bound of the ratio | Failing violations | Holds | Run |
|---|---|---|---|---|---|---|---|---|---|
| 1 | `p2000` | 0.9999 / 0.9999 | +0.0000 (holds) | 1559.1 / 1559.1 | 1.000 (holds) | 1 | 0 | yes | [46204347973](https://github.com/humemai/tiervec/actions/runs/46204347973) |
| 1 | `a10k` | 0.8922 / 0.9991 | -0.1069 (fails) | 3003.8 / 5326.5 | 0.564 (holds) | 0.6 | 0 | no | [46204347973](https://github.com/humemai/tiervec/actions/runs/46204347973) |
| 1 | `a100k` | 0.5803 / 0.9198 | -0.3395 (fails) | 5310.3 / 12758.7 | 0.416 (holds) | 0.6 | 0 | no | [46204347973](https://github.com/humemai/tiervec/actions/runs/46204347973) |
| 2 | `p2000` | 0.9999 / 0.9999 | +0.0000 (holds) | 1567.3 / 1567.3 | 1.000 (holds) | 1 | 0 | yes | [46204350868](https://github.com/humemai/tiervec/actions/runs/46204350868) |
| 2 | `a10k` | 0.8856 / 0.9993 | -0.1137 (fails) | 3029.4 / 5313.4 | 0.570 (holds) | 0.6 | 0 | no | [46204350868](https://github.com/humemai/tiervec/actions/runs/46204350868) |
| 2 | `a100k` | 0.5772 / 0.9158 | -0.3386 (fails) | 5324.5 / 12876.8 | 0.413 (holds) | 0.6 | 0 | no | [46204350868](https://github.com/humemai/tiervec/actions/runs/46204350868) |
| 3 | `p2000` | 1.0000 / 1.0000 | +0.0000 (holds) | 1570.2 / 1570.2 | 1.000 (holds) | 1 | 0 | yes | [46204353550](https://github.com/humemai/tiervec/actions/runs/46204353550) |
| 3 | `a10k` | 0.8864 / 0.9991 | -0.1127 (fails) | 3063.9 / 5472.9 | 0.560 (holds) | 0.6 | 0 | no | [46204353550](https://github.com/humemai/tiervec/actions/runs/46204353550) |
| 3 | `a100k` | 0.5895 / 0.9304 | -0.3409 (fails) | 5415.9 / 12951.9 | 0.418 (holds) | 0.6 | 0 | no | [46204353550](https://github.com/humemai/tiervec/actions/runs/46204353550) |

`tier-shared` (S11):

| Seed | Shape | `recallChurnMean` `tier-shared` / `tier` | Difference (needs -0.005 or more) | `distancesPerSearch` `tier-shared` / `tier` | Ratio | Bound of the ratio | Failing violations | Holds | Run |
|---|---|---|---|---|---|---|---|---|---|
| 1 | `p2000` | 0.9999 / 0.9999 | +0.0000 (holds) | 1559.1 / 1559.1 | 1.000 (holds) | 1 | 0 | yes | [46204347973](https://github.com/humemai/tiervec/actions/runs/46204347973) |
| 1 | `a10k` | 0.9823 / 0.9991 | -0.0168 (fails) | 3147.2 / 5326.5 | 0.591 (holds) | 0.6 | 0 | no | [46204347973](https://github.com/humemai/tiervec/actions/runs/46204347973) |
| 1 | `a100k` | 0.7246 / 0.9198 | -0.1952 (fails) | 6185.2 / 12758.7 | 0.485 (holds) | 0.6 | 0 | no | [46204347973](https://github.com/humemai/tiervec/actions/runs/46204347973) |
| 2 | `p2000` | 0.9999 / 0.9999 | +0.0000 (holds) | 1567.3 / 1567.3 | 1.000 (holds) | 1 | 0 | yes | [46204350868](https://github.com/humemai/tiervec/actions/runs/46204350868) |
| 2 | `a10k` | 0.9797 / 0.9993 | -0.0196 (fails) | 3168.5 / 5313.4 | 0.596 (holds) | 0.6 | 0 | no | [46204350868](https://github.com/humemai/tiervec/actions/runs/46204350868) |
| 2 | `a100k` | 0.7228 / 0.9158 | -0.1930 (fails) | 6244.4 / 12876.8 | 0.485 (holds) | 0.6 | 0 | no | [46204350868](https://github.com/humemai/tiervec/actions/runs/46204350868) |
| 3 | `p2000` | 1.0000 / 1.0000 | +0.0000 (holds) | 1570.2 / 1570.2 | 1.000 (holds) | 1 | 0 | yes | [46204353550](https://github.com/humemai/tiervec/actions/runs/46204353550) |
| 3 | `a10k` | 0.9794 / 0.9991 | -0.0197 (fails) | 3194.3 / 5472.9 | 0.584 (holds) | 0.6 | 0 | no | [46204353550](https://github.com/humemai/tiervec/actions/runs/46204353550) |
| 3 | `a100k` | 0.7326 / 0.9304 | -0.1978 (fails) | 6230.4 / 12951.9 | 0.481 (holds) | 0.6 | 0 | no | [46204353550](https://github.com/humemai/tiervec/actions/runs/46204353550) |

All variants of the runs; the last three decide nothing:

| Shape | Variant | `recallChurnMean`, seeds 1 / 2 / 3 | Difference to `tier` | `distancesPerSearch` over `tier` | `distancesPerRowWritten` over `tier` |
|---|---|---|---|---|---|
| `p2000` | `tier` | 0.9999 / 0.9999 / 1.0000 | - | 1 (1559.1 / 1567.3 / 1570.2 distances) | 1 |
| `p2000` | `tier-split` | 0.9999 / 0.9999 / 1.0000 | +0.0000 to +0.0000 | 1.000 to 1.000 | 1.000 to 1.000 |
| `p2000` | `tier-shared` | 0.9999 / 0.9999 / 1.0000 | +0.0000 to +0.0000 | 1.000 to 1.000 | 1.000 to 1.000 |
| `p2000` | `tier-split-ef200` | 1.0000 / 1.0000 / 1.0000 | +0.0000 to +0.0001 | 1.099 to 1.102 | 1.000 to 1.000 |
| `p2000` | `tier-shared-ef200` | 1.0000 / 1.0000 / 1.0000 | +0.0000 to +0.0001 | 1.099 to 1.102 | 1.000 to 1.000 |
| `p2000` | `graph-a10` | 0.9994 / 0.9994 / 0.9997 | -0.0005 to -0.0003 | 0.283 to 0.286 | 2.057 to 2.076 |
| `a10k` | `tier` | 0.9991 / 0.9993 / 0.9991 | - | 1 (5326.5 / 5313.4 / 5472.9 distances) | 1 |
| `a10k` | `tier-split` | 0.8922 / 0.8856 / 0.8864 | -0.1137 to -0.1069 | 0.560 to 0.570 | 1.000 to 1.000 |
| `a10k` | `tier-shared` | 0.9823 / 0.9797 / 0.9794 | -0.0197 to -0.0168 | 0.584 to 0.596 | 1.000 to 1.000 |
| `a10k` | `tier-split-ef200` | 0.9657 / 0.9647 / 0.9630 | -0.0361 to -0.0334 | 0.695 to 0.705 | 1.000 to 1.000 |
| `a10k` | `tier-shared-ef200` | 0.9967 / 0.9971 / 0.9967 | -0.0024 to -0.0022 | 0.632 to 0.646 | 1.000 to 1.000 |
| `a10k` | `graph-a10` | 0.9747 / 0.9741 / 0.9733 | -0.0258 to -0.0244 | 0.225 to 0.231 | 1.654 to 1.679 |
| `a100k` | `tier` | 0.9198 / 0.9158 / 0.9304 | - | 1 (12758.7 / 12876.8 / 12951.9 distances) | 1 |
| `a100k` | `tier-split` | 0.5803 / 0.5772 / 0.5895 | -0.3409 to -0.3386 | 0.413 to 0.418 | 1.000 to 1.000 |
| `a100k` | `tier-shared` | 0.7246 / 0.7228 / 0.7326 | -0.1978 to -0.1930 | 0.481 to 0.485 | 1.000 to 1.000 |
| `a100k` | `tier-split-ef200` | 0.7306 / 0.7236 / 0.7353 | -0.1951 to -0.1892 | 0.550 to 0.553 | 1.000 to 1.000 |
| `a100k` | `tier-shared-ef200` | 0.8435 / 0.8501 / 0.8574 | -0.0763 to -0.0657 | 0.615 to 0.618 | 1.000 to 1.000 |
| `a100k` | `graph-a10` | 0.7089 / 0.7116 / 0.7182 | -0.2122 to -0.2042 | 0.195 to 0.198 | 0.549 to 0.552 |

- On `p2000` the tier had 5 graphs for its 5 collections at every checkpoint (`graph.tsv`), and the two ideas computed exactly the distances of `tier`, as they do with one segment in each collection, so the shape says nothing about them. On `a10k` the tier had 5 to 8 segments, and on `a100k` 7 or 8.
- The shared bound lost far less recall than the split at about the same distances on `a10k`, and less on `a100k`, where it computed more.
- `tier-shared` ended close to one graph of all rows at the same `ef`: 0.9794 to 0.9823 against 0.9733 to 0.9747 of `graph-a10` on `a10k`, and 0.7228 to 0.7326 against 0.7089 to 0.7182 on `a100k`, with 2.45 to 2.59 times the distances of that graph. A probable reading: with one bound the segments are searched like one set of rows with a beam of `ef`, and the lead of the tier in recall at equal `ef` comes from giving each segment a beam of its own, which is the work that these ideas take away.
- `tier-shared-ef200` held the recall bound on `a10k` at 0.632 to 0.646 times the distances, above the 0.6 of the bar, and missed it on `a100k`. It was registered as reported only and decides nothing.
- All variants ran at fixed settings. Whether any of them needs fewer distances than the tier at equal recall is not measured: that takes a run of each over several values of `ef`, registered with its bar first.

### Why rows lose all ways in

Measured on 2026-11-29 on the live graph at `alpha` 1.0 over the [long churn](#the-long-churn), with the program `ConnectivityTrace` (`gh workflow run screen.yml --ref <branch> -f program=connectivity`), on commit `822d964`, run [46205112393](https://github.com/humemai/tiervec/actions/runs/46205112393), one job per seed. It drives the graph as the arm `graph-a10` does. With each seed its runbook has the SHA-256 of the runbook of [S6](#s6-results), and its unreached rows at the 16 checkpoints equal those of `graph-a10` there.

It compares the layer-0 graph before and after every `consolidate()` with the graph before it, so each change falls into a `consolidate()` or into the writes between two of them. A row is newly cut off when the walk from the entry reached it before and does not after. For those rows the later graph is walked again with one change undone: with the rows that the phase removed still walked, with the dropped edges between rows that live in both graphs put back, with both, or from the entry of the earlier graph.

| Seed | Phase | Entry moved | Comparisons that cut rows off | Rows newly cut off | Reached if the removed rows are still walked | Reached if the dropped edges are put back | Reached with both | Reached from the old entry |
|---|---|---|---|---|---|---|---|---|
| 1 | `consolidate()` | no | 15 of 58 | 20,798 | 19,027 | 3,305 | 20,798 | - |
| 1 | `consolidate()` | yes | 11 of 16 | 26,180 | 3,389 | 12 | 3,404 | - |
| 1 | writes between two | no | 7 of 71 | 3,366 | - | 2,462 | 2,462 | - |
| 1 | writes between two | yes | 1 of 3 | 887 | - | 0 | 0 | 887 |
| 2 | `consolidate()` | no | 26 of 62 | 21,010 | 14,366 | 7,509 | 21,010 | - |
| 2 | `consolidate()` | yes | 5 of 12 | 6,080 | 25 | 25 | 46 | - |
| 2 | writes between two | no | 12 of 72 | 3,652 | - | 3,649 | 3,649 | - |
| 2 | writes between two | yes | 1 of 2 | 2,364 | - | 0 | 0 | 2,364 |
| 3 | `consolidate()` | no | 22 of 62 | 19,541 | 19,479 | 2,593 | 19,541 | - |
| 3 | `consolidate()` | yes | 7 of 12 | 10,025 | 3,379 | 23 | 3,393 | - |
| 3 | writes between two | no | 9 of 72 | 4,797 | - | 4,796 | 4,796 | - |
| 3 | writes between two | yes | 0 of 2 | 0 | - | 0 | 0 | 0 |

| Seed | Edges between clusters after the load | Fewest at any comparison | Unreached rows, all comparisons: in clusters at least 99% unreached | In other clusters | Rows born unreached in the write phases | Most unreached rows at a checkpoint |
|---|---|---|---|---|---|---|
| 1 | 806 | 13 | 364,032 | 889 | 27,869 | 8,523 |
| 2 | 939 | 1 | 259,937 | 693 | 20,952 | 6,836 |
| 3 | 913 | 10 | 174,900 | 10,635 | 14,222 | 8,469 |

What was observed:

- The clusters hang together by few edges, 806 to 939 after the load and 1 to 13 at the fewest, and rows are cut off by whole clusters: 94.3% to 99.8% of the unreached rows were in clusters that were unreached almost entirely.
- A `consolidate()` that kept the entry cut rows off only through what it changed: with both changes undone, every one of them is reached. Walking the removed rows alone reaches 68.4% to 99.7% of them, and putting the dropped edges back alone 13.3% to 35.7%. So the main cause is that paths went through deleted rows, which `consolidate()` removes.
- A `consolidate()` that moved the entry, because the old one was deleted, cut off rows of which 0.8% to 33.8% are reached even with both changes undone. The others could not be reached from the new entry before it either: the connections between those parts run one way.
- Between two calls, the cuts came from dropped edges while the entry stayed (all but a few rows with the seeds 2 and 3, 2,462 of 3,366 with seed 1, where the edges put back are only those between rows that live in both graphs), and from a new entry when it moved.
- Rows that arrive in a cluster that is cut off are born unreached.

Read from the code and not measured: `consolidate()` refills a list from the live neighbors of the removed row, one step only, and the rule drops far candidates; a full list that takes a new neighbor keeps an old one that would have no other incoming edge, which a whole cluster does not trigger; the new entry is a row of the highest level, whatever it reaches; and the repair of unreached rows searches from the row that the upper layers lead to, which lies inside the cut part.

### S12 results

S12 failed. [The repair](#the-repair-of-s12) left no row unreached at any checkpoint, and recall under churn did not follow: the mean-recall bound was missed with the seeds 2 and 3 by `graph-a10-tree` and with seed 3 by `tier-m1-insert-tree`. The final-recall bound held in every comparison. The runs are on commit `c3b638c`, once per seed, with seed 1 on a runner with 8 vector lanes and the seeds 2 and 3 on runners with 16, and none has a failing violation. The repair was tried on a branch and is not in the library.

| Seed | Variant / control | `recallChurnMean` | Difference (needs -0.005 or more) | `recallFinal` | Difference (needs -0.01 or more) | Most unreached rows at any checkpoint, variant / control (variant at most 10) | Run |
|---|---|---|---|---|---|---|---|
| 1 | `graph-a10-tree` / `rebuild` | 0.9767 / 0.9799 | -0.0032 (holds) | 0.9810 / 0.9850 | -0.0040 (holds) | 0 / 0 (holds) | [46206014338](https://github.com/humemai/tiervec/actions/runs/46206014338) |
| 1 | `tier-m1-insert-tree` / `tier-m1` | 0.9829 / 0.9869 | -0.0040 (holds) | 0.9840 / 0.9870 | -0.0030 (holds) | 0 / 0 (holds) | [46206014338](https://github.com/humemai/tiervec/actions/runs/46206014338) |
| 2 | `graph-a10-tree` / `rebuild` | 0.9738 / 0.9800 | -0.0062 (fails) | 0.9710 / 0.9730 | -0.0020 (holds) | 0 / 2 (holds) | [46206016728](https://github.com/humemai/tiervec/actions/runs/46206016728) |
| 2 | `tier-m1-insert-tree` / `tier-m1` | 0.9829 / 0.9865 | -0.0036 (holds) | 0.9770 / 0.9710 | +0.0060 (holds) | 0 / 0 (holds) | [46206016728](https://github.com/humemai/tiervec/actions/runs/46206016728) |
| 3 | `graph-a10-tree` / `rebuild` | 0.9727 / 0.9793 | -0.0066 (fails) | 0.9700 / 0.9790 | -0.0090 (holds) | 0 / 0 (holds) | [46206019117](https://github.com/humemai/tiervec/actions/runs/46206019117) |
| 3 | `tier-m1-insert-tree` / `tier-m1` | 0.9795 / 0.9850 | -0.0055 (fails) | 0.9800 / 0.9830 | -0.0030 (holds) | 0 / 0 (holds) | [46206019117](https://github.com/humemai/tiervec/actions/runs/46206019117) |

| Seed | Variant | The same without the repair: `recallChurnMean` / `recallFinal` / most unreached rows | With the repair over without: `distancesPerSearch` | `distancesPerRowWritten` | Over the control: `distancesPerSearch` | `distancesPerRowWritten` | Edges between clusters at checkpoint 15, with / without / control |
|---|---|---|---|---|---|---|---|
| 1 | `graph-a10-tree` | 0.9772 / 0.9800 / 8,523 | 1.002 | 0.831 | 1.098 | 2.445 | 0.0004 / 0.0008 / 0.0142 |
| 1 | `tier-m1-insert-tree` | 0.9836 / 0.9860 / 7,954 | 1.000 | 0.846 | 0.973 | 0.554 | 0.0005 / 0.0004 / 0.0116 |
| 2 | `graph-a10-tree` | 0.9750 / 0.9720 / 6,836 | 1.002 | 0.863 | 1.090 | 2.432 | 0.0002 / 0.0001 / 0.0153 |
| 2 | `tier-m1-insert-tree` | 0.9824 / 0.9760 / 8,391 | 1.001 | 0.788 | 0.972 | 0.553 | 0.0008 / 0.0006 / 0.0130 |
| 3 | `graph-a10-tree` | 0.9700 / 0.9730 / 8,469 | 1.003 | 0.897 | 1.090 | 2.426 | 0.0004 / 0.0002 / 0.0148 |
| 3 | `tier-m1-insert-tree` | 0.9810 / 0.9800 / 8,105 | 1.000 | 0.841 | 0.972 | 0.551 | 0.0005 / 0.0002 / 0.0118 |

- The tree cost nothing in distances: a written row took 0.79 to 0.90 times what it took without the repair, and a search 1.000 to 1.003 times. A probable reason for the cheaper writes, read from the code and not measured: without the repair, `consolidate()` searches once for every row that is unreached, and the tree searches once for each part that is cut off.
- Against the same variant without the repair, `recallChurnMean` moved by -0.0015 to +0.0027. So the recall that the long churn loses against a rebuild does not come mainly from rows that the entry cannot reach, which fits a search that starts layer 0 where the upper layers lead. What it comes from is not measured. The graphs with the repair still ended with far fewer edges between clusters (0.0002 to 0.0008 of their edges) than the rebuilds (0.0116 to 0.0153).

`INSERT` stays off by default.

### S13 results

S13 failed. It held bars 1 and 2 in every cell with every seed and missed bar 3: with the random filter at the shares of 0.1 or more, `pick` computed 0.944 to 0.996 times the distances of the best current plan, and the bar asks for at most 0.7 at one of these shares. The bars are those of commit `0097fb0`, written before the first run, and are unchanged. The library is unchanged.

The run is on commit `907b7ed` ([#207](https://github.com/humemai/tiervec/pull/207)), [46221561641](https://github.com/humemai/tiervec/actions/runs/46221561641), one job per seed, all on runners with 16 vector lanes. No job has a failure, and no query of any arm had fewer than 10 hits. The run on `0097fb0` itself did not compile; the commit after it renames a variable and changes nothing else. Without a filter, the graph at `ef` 100 has a recall of 0.9834 to 0.9840 with 1,053 to 1,060 distances per query at this size.

| Bar | Cells that hold, seed 1 | seed 2 | seed 3 | Holds |
|---|---|---|---|---|
| 1, recall | 18 of 18 | 18 of 18 | 18 of 18 | yes |
| 2, cost | 18 of 18 | 18 of 18 | 18 of 18 | yes |
| 3, gain with the random filter, shares 0.5, 0.3, and 0.1 | 0 of 3 | 0 of 3 | 0 of 3 | no |

| Random filter, share | Best current plan | Distances of `pick` over those of that plan, lowest to highest of the seeds (bar 3 asks 0.7 or less) |
|---|---|---|
| 0.5 | `walk` | 0.944 to 0.949 |
| 0.3 | `walk` | 0.991 to 0.996 |
| 0.1 | `scanfirst` | 0.946 to 0.950 |

Recall@10 / distances per query, the mean of the three seeds, and the plans that `pick` chose:

| Filter, share | `walk` | `scanfirst` | `navix` | `pick` | `pick-current` | Plan of `pick`: walk / scan / NaviX walk |
|---|---|---|---|---|---|---|
| random, 0.5 | 0.9971 / 1,248 | 0.9999 / 5,055 | 0.9998 / 1,181 | 0.9998 / 1,181 | 0.9971 / 1,248 | 0.00 / 0.00 / 1.00 |
| random, 0.3 | 0.9992 / 1,339 | 1.0000 / 3,055 | 0.9998 / 1,330 | 0.9998 / 1,330 | 0.9992 / 1,339 | 0.00 / 0.00 / 1.00 |
| random, 0.1 | 0.9999 / 1,527 | 0.9999 / 1,055 | 0.9999 / 942 | 0.9999 / 1,000 | 0.9999 / 1,000 | 0.00 / 1.00 / 0.00 |
| random, 0.03 | 1.0000 / 5,056 | 1.0000 / 355 | 0.9993 / 407 | 1.0000 / 300 | 1.0000 / 300 | 0.00 / 1.00 / 0.00 |
| random, 0.01 | 0.9999 / 5,161 | 0.9999 / 155 | 0.9999 / 221 | 0.9999 / 100 | 0.9999 / 100 | 0.00 / 1.00 / 0.00 |
| random, 0.001 | 1.0000 / 5,071 | 1.0000 / 65 | 1.0000 / 66 | 1.0000 / 10 | 1.0000 / 10 | 0.00 / 1.00 / 0.00 |
| positive, 0.5 | 0.9837 / 1,056 | 0.9999 / 5,055 | 0.9837 / 1,049 | 0.9837 / 1,066 | 0.9837 / 1,066 | 1.00 / 0.00 / 0.00 |
| positive, 0.3 | 0.9837 / 1,056 | 0.9999 / 3,055 | 0.9837 / 1,045 | 0.9837 / 1,062 | 0.9837 / 1,062 | 1.00 / 0.00 / 0.00 |
| positive, 0.1 | 0.9907 / 1,127 | 1.0000 / 1,055 | 0.9794 / 848 | 1.0000 / 1,000 | 1.0000 / 1,000 | 0.00 / 1.00 / 0.00 |
| positive, 0.03 | 0.9994 / 1,371 | 1.0000 / 355 | 1.0000 / 1,109 | 1.0000 / 300 | 1.0000 / 300 | 0.00 / 1.00 / 0.00 |
| positive, 0.01 | 1.0000 / 1,588 | 1.0000 / 155 | 1.0000 / 702 | 1.0000 / 100 | 1.0000 / 100 | 0.00 / 1.00 / 0.00 |
| positive, 0.001 | 1.0000 / 5,071 | 1.0000 / 65 | 1.0000 / 75 | 1.0000 / 10 | 1.0000 / 10 | 0.00 / 1.00 / 0.00 |
| negative, 0.5 | 0.3862 / 5,061 | 1.0000 / 5,055 | 0.6339 / 1,987 | 0.9982 / 5,052 | 0.9979 / 5,055 | 0.00 / 1.00 / 0.00 |
| negative, 0.3 | 0.2179 / 5,109 | 1.0000 / 3,055 | 0.7585 / 2,005 | 0.9991 / 3,051 | 0.9980 / 3,060 | 0.00 / 1.00 / 0.00 |
| negative, 0.1 | 0.9768 / 6,028 | 1.0000 / 1,055 | 0.9514 / 983 | 1.0000 / 1,000 | 1.0000 / 1,000 | 0.00 / 1.00 / 0.00 |
| negative, 0.03 | 1.0000 / 5,361 | 1.0000 / 355 | 0.9999 / 457 | 1.0000 / 300 | 1.0000 / 300 | 0.00 / 1.00 / 0.00 |
| negative, 0.01 | 1.0000 / 5,161 | 1.0000 / 155 | 1.0000 / 188 | 1.0000 / 100 | 1.0000 / 100 | 0.00 / 1.00 / 0.00 |
| negative, 0.001 | 1.0000 / 5,071 | 1.0000 / 65 | 1.0000 / 65 | 1.0000 / 10 | 1.0000 / 10 | 0.00 / 1.00 / 0.00 |

- The two samples told the three kinds of filter apart. At the shares 0.5 and 0.3, the share of passing rows near the query was 0.982 to 0.996 with the positive filter, 0.002 to 0.011 with the negative one, and within 0.001 of the share of the first sample with the random one (all as means of a run). In every cell and seed, at least 0.99 of the queries took the plan in the last column.
- At 10,000 rows a share of 0.1 or less allows at most 1,000 rows, so step 1 scans there whatever the filter is. `pick` computes 0.15 to 0.95 times the distances of the best current plan in those cells only because it does not search the upper layers before such a scan, which `scanfirst` does.
- The walk of NaviX was chosen with the random filter at 0.5 and 0.3. It saved 0.4% to 5.6% of the distances of the shipped walk there, with a recall of 0.9998 against 0.9971 and 0.9992, and it asked the filter 4.3 and 3.7 times as often. At this size the shipped walk is already cheap on such a filter, which leaves little to gain.
- `pick-current`, the rule without the walk of NaviX, held bars 1 and 2 too.
- The run also shows a weakness of the shipped search. With the negative filter at the shares 0.5 and 0.3, `walk` had a recall of 0.37 to 0.41 and of 0.21 to 0.22, with 5,059 to 5,137 distances per query, and it scanned for at most 2.6% of the queries. In the code, a walk that goes past its budget, 5,000 distances here, is replaced by the scan only when it has collected fewer than `ef` rows; with `ef` rows it returns them ([#209](https://github.com/humemai/tiervec/issues/209)). In the runs of [S7 and S8](#s7-and-s8-results) at 100,000 rows the negative filters ended in a scan. `pick` scanned these cells, with a recall of 0.996 to 1.000 and no more distances than `walk`. [S15](#s15-results) changed this rule.

### S14 results

S14 passed the [storage screen](#the-storage-screen): every bar held with every seed. The bars are those of commit `5f1855d`, written before the first run, and are unchanged. The library is unchanged, because both settings are in it already.

The runs are on commit `5f1855d` ([#208](https://github.com/humemai/tiervec/pull/208)), once per seed, all on runners with 16 vector lanes, and none has a violation.

| Seed | Shape | `bytesHeldPerRow` ratio (at most 0.5) | `heapBytesPerRow` ratio (at most 0.5) | `recallChurnMean`, idea / control (difference of -0.005 or more) | `distancesPerSearch` ratio (at most 1.25) | Holds | Run |
|---|---|---|---|---|---|---|---|
| 1 | `p2000` | 0.829, not judged | 0.835, not judged | 0.9999 / 0.9999 (+0.0000) | 1.060 | yes | [46221536230](https://github.com/humemai/tiervec/actions/runs/46221536230) |
| 1 | `a10k` | 0.437 | 0.339 | 0.9992 / 0.9991 (+0.0001) | 1.130 | yes | [46221536230](https://github.com/humemai/tiervec/actions/runs/46221536230) |
| 2 | `p2000` | 0.830, not judged | 0.826, not judged | 0.9999 / 0.9999 (+0.0000) | 1.060 | yes | [46221538368](https://github.com/humemai/tiervec/actions/runs/46221538368) |
| 2 | `a10k` | 0.437 | 0.316 | 0.9993 / 0.9993 (+0.0000) | 1.131 | yes | [46221538368](https://github.com/humemai/tiervec/actions/runs/46221538368) |
| 3 | `p2000` | 0.830, not judged | 0.833, not judged | 1.0000 / 1.0000 (+0.0000) | 1.059 | yes | [46221540515](https://github.com/humemai/tiervec/actions/runs/46221540515) |
| 3 | `a10k` | 0.437 | 0.317 | 0.9991 / 0.9991 (+0.0000) | 1.126 | yes | [46221540515](https://github.com/humemai/tiervec/actions/runs/46221540515) |

All variants, the lowest to the highest of the three seeds. Bytes are per live row; the distances of the last column are computed on codes.

| Shape | Variant | `bytesHeldPerRow` | `heapBytesPerRow` | `recallChurnMean` | `distancesPerSearch` | Of them on codes |
|---|---|---|---|---|---|---|
| `p20` | `tier` | 33,699 to 33,700 | 38,377 to 39,281 | 1.0000 | 20 | 0 |
| `p20` | `tier-reopen` | 13,903 | 19,015 to 19,188 | 1.0000 | 20 | 0 |
| `p20` | `tier-mapped` | 13,903 | 18,882 to 19,179 | 1.0000 | 20 | 0 |
| `p20` | `tier-sq8` | 13,903 | 18,882 to 19,075 | 1.0000 | 20 | 0 |
| `p20` | `tier-sq8-mapped` | 13,903 | 18,882 | 1.0000 | 20 | 0 |
| `p200` | `tier` | 18,088 | 18,599 to 18,739 | 1.0000 | 200 | 0 |
| `p200` | `tier-reopen` | 10,164 | 10,666 to 10,765 | 1.0000 | 200 | 0 |
| `p200` | `tier-mapped` | 10,164 | 10,719 to 10,858 | 1.0000 | 200 | 0 |
| `p200` | `tier-sq8` | 10,164 | 10,685 to 10,891 | 1.0000 | 200 | 0 |
| `p200` | `tier-sq8-mapped` | 10,164 | 10,724 to 10,798 | 1.0000 | 200 | 0 |
| `p2000` | `tier` | 6,516 to 6,581 | 6,578 to 6,627 | 0.9999 to 1.0000 | 1,559 to 1,570 | 0 |
| `p2000` | `tier-reopen` | 6,508 to 6,572 | 6,553 to 6,645 | 0.9999 to 1.0000 | 1,559 to 1,570 | 0 |
| `p2000` | `tier-mapped` | 5,018 to 5,078 | 5,077 to 5,150 | 0.9999 to 1.0000 | 1,559 to 1,570 | 0 |
| `p2000` | `tier-sq8` | 6,886 to 6,952 | 6,932 to 7,040 | 0.9999 to 1.0000 | 1,652 to 1,663 | 448 to 451 |
| `p2000` | `tier-sq8-mapped` | 5,396 to 5,457 | 5,470 to 5,511 | 0.9999 to 1.0000 | 1,652 to 1,663 | 448 to 451 |
| `a10k` | `tier` | 4,398 to 4,415 | 5,646 to 6,108 | 0.9991 to 0.9993 | 5,313 to 5,473 | 0 |
| `a10k` | `tier-reopen` | 4,398 to 4,415 | 5,665 to 6,092 | 0.9991 to 0.9993 | 5,313 to 5,473 | 0 |
| `a10k` | `tier-mapped` | 1,077 to 1,083 | 1,079 to 1,085 | 0.9991 to 0.9993 | 5,313 to 5,473 | 0 |
| `a10k` | `tier-sq8` | 5,242 to 5,261 | 6,509 to 6,938 | 0.9991 to 0.9993 | 6,007 to 6,164 | 4,444 to 4,572 |
| `a10k` | `tier-sq8-mapped` | 1,920 to 1,929 | 1,922 to 1,931 | 0.9991 to 0.9993 | 6,007 to 6,164 | 4,444 to 4,572 |

- The fewest bytes on the heap are not those of the idea but of `tier-mapped`, without codes: on `a10k` the codes add 843 to 846 bytes per live row. What they buy is fewer fp32 distances, 1,544 to 1,591 per search against 5,313 to 5,473, and both counts include the exact scan of the tail on the heap. With `tier-mapped` every distance in a segment reads the mapped file; with codes the walk reads the heap, and the file is read for the rerank. Neither the pages that this touches nor the time is measured.
- Codes without mapping (`tier-sq8`) hold more than today, 5,242 to 5,261 bytes per row against 4,398 to 4,415 on `a10k`.
- On `p2000` the idea holds 0.83 times the bytes of the control: 5,903 to 6,090 of the 10,000 live rows of its five collections were in tails after the last reopen.
- `p20` and `p200` build no segment, so the four reopened variants hold the same. The tier that is never reopened holds more there, 33,699 to 33,700 bytes per row against 13,903 on `p20` and 18,088 against 10,164 on `p200`. A probable reason, read from the design and not measured: a tail keeps the slots of replaced and deleted rows, and a tail that `open` restores holds the live rows only.
- On `a10k` with the vectors on the heap, `heapBytesPerRow` is 1,267 to 1,683 above `bytesHeldPerRow`; with them mapped, the two differ by 2 bytes. Why the heap holds more than the index counts is not measured.
- `vectorStorage` acts on the segments that `open` reads only. A tier that runs holds the vectors of the segments that it built since then on the heap, so these figures are those of a tier right after it was opened.

### S15 results

S15 passed the [budget scan screen](#the-budget-scan-screen): both bars held with every seed, so the library now scans after every filtered walk that passes its budget. The bars are those of commit `86261fa`, written before the arm, the change, and the first run, and are unchanged.

The run is on commit `f6929e7` ([#211](https://github.com/humemai/tiervec/pull/211)), [46230569895](https://github.com/humemai/tiervec/actions/runs/46230569895), one job per seed, on runners with 16 vector lanes with the seeds 1 and 3 and with 8 with seed 2. No job has a failure, and no query of any arm had fewer than 10 hits. The run on `96e1aab`, the commit before it, did not compile; the commit after it renames a variable of the benchmark and changes nothing else.

| Bar | Cells that hold, seed 1 | seed 2 | seed 3 | Holds |
|---|---|---|---|---|
| 1, recall of 0.99 or more where the budget is passed | 10 of 10 | 10 of 10 | 10 of 10 | yes |
| 2, unchanged where no query passes the budget | 8 of 8 | 8 of 8 | 8 of 8 | yes |

All 18 cells. The share of the queries past the budget and the added distances are the lowest to the highest of the three seeds; the other figures are their means.

| Filter, share | Queries past the budget | `walk-ef`: recall@10 / distances | `walk`: recall@10 / distances | Distances added | Filter calls, `walk-ef` / `walk` | `scanfirst`: recall@10 / distances |
|---|---|---|---|---|---|---|
| random, 0.5 | 0.000 | 0.9971 / 1,248 | 0.9971 / 1,248 | 0 | 465 / 465 | 0.9999 / 5,055 |
| random, 0.3 | 0.000 | 0.9992 / 1,339 | 0.9992 / 1,339 | 0 | 653 / 653 | 1.0000 / 3,055 |
| random, 0.1 | 0.000 | 0.9999 / 1,527 | 0.9999 / 1,527 | 0 | 1,192 / 1,192 | 0.9999 / 1,055 |
| random, 0.03 | 0.986 to 0.994 | 1.0000 / 5,056 | 1.0000 / 5,353 | 296 to 298 | 4,257 / 14,150 | 1.0000 / 355 |
| random, 0.01 | 1.000 | 0.9999 / 5,161 | 0.9999 / 5,161 | 0 | 15,007 / 15,007 | 0.9999 / 155 |
| random, 0.001 | 1.000 | 1.0000 / 5,071 | 1.0000 / 5,071 | 0 | 15,007 / 15,007 | 1.0000 / 65 |
| positive, 0.5 | 0.000 | 0.9837 / 1,056 | 0.9837 / 1,056 | 0 | 282 / 282 | 0.9999 / 5,055 |
| positive, 0.3 | 0.000 | 0.9837 / 1,056 | 0.9837 / 1,056 | 0 | 282 / 282 | 0.9999 / 3,055 |
| positive, 0.1 | 0.000 | 0.9907 / 1,127 | 0.9907 / 1,127 | 0 | 333 / 333 | 1.0000 / 1,055 |
| positive, 0.03 | 0.000 | 0.9994 / 1,371 | 0.9994 / 1,371 | 0 | 750 / 750 | 1.0000 / 355 |
| positive, 0.01 | 0.000 | 1.0000 / 1,588 | 1.0000 / 1,588 | 0 | 1,374 / 1,374 | 1.0000 / 155 |
| positive, 0.001 | 1.000 | 1.0000 / 5,071 | 1.0000 / 5,071 | 0 | 15,007 / 15,007 | 1.0000 / 65 |
| negative, 0.5 | 1.000 | 0.3862 / 5,061 | 1.0000 / 10,061 | 5,000 | 3,807 / 13,807 | 1.0000 / 5,055 |
| negative, 0.3 | 1.000 | 0.2179 / 5,109 | 1.0000 / 8,061 | 2,922 to 2,982 | 4,896 / 14,736 | 1.0000 / 3,055 |
| negative, 0.1 | 1.000 | 0.9768 / 6,028 | 1.0000 / 6,061 | 26 to 40 | 14,678 / 15,005 | 1.0000 / 1,055 |
| negative, 0.03 | 1.000 | 1.0000 / 5,361 | 1.0000 / 5,361 | 0 | 15,007 / 15,007 | 1.0000 / 355 |
| negative, 0.01 | 1.000 | 1.0000 / 5,161 | 1.0000 / 5,161 | 0 | 15,007 / 15,007 | 1.0000 / 155 |
| negative, 0.001 | 1.000 | 1.0000 / 5,071 | 1.0000 / 5,071 | 0 | 15,007 / 15,007 | 1.0000 / 65 |

- In the 10 cells past the budget, the recall@10 of `walk` was at least 0.9998 with every seed. In every cell and seed, the share of the queries that `walk` answered with a scan equals the share whose walk of `walk-ef` passed the budget.
- With the negative filter, recall@10 rose from 0.3706 to 0.4064 at the share 0.5, from 0.2146 to 0.2198 at 0.3, and from 0.9722 to 0.9808 at 0.1, to 1.0000. The cost was 5,000, 2,922 to 2,982, and 26 to 40 more distances per query, 1.988, 1.569 to 1.587, and 1.004 to 1.007 times as many as before, and up to 10,000 more filter calls. At 0.1 most of these walks had ended in a scan before (0.960 to 0.974 of the queries).
- One cell pays without a gain. With the random filter at 0.03, the rule before already had a recall of 1.0000; the scan adds 296 to 298 distances (1.059 times as many) and 9,860 to 9,940 filter calls per query, so the filter is asked 3.3 times as often (means).
- In the other 6 cells past the budget every query had ended in a scan before, and nothing changed.
- With the negative filter at 0.5, `walk` now computes 10,061 distances per query, where `scanfirst` computes 5,055: the walk comes on top of the scan. A host that expects such filters can set `filterScanBelow`.
- The copy agrees with the library that had the rule before: with the seeds 1 and 3, on runners with the 16 lanes of the [S13](#s13-results) run, `walk-ef` has the recall, distances, filter calls, scan rate, and short answers that `walk` had there in all 18 cells. With seed 2, on 8 lanes here and 16 there, it does in 11 of 18.
- At 100,000 rows the change reaches more filters. This is read from the numbers of [S7 and S8](#s7-and-s8-results) and not measured. With the random filter at 0.1 and the positive filter at 0.01, the walk of the rule before computed 5,086 to 5,089 distances per query, the budget of 5,000 plus the upper layers, and scanned at most 0.2% of the queries, at a recall of 0.8596 to 0.8662. Such walks are now followed by a scan, which adds a distance for every allowed row (10,000 and 1,000) and a filter call for every row.
- Nothing is timed. What the added filter calls cost depends on the predicate of the host. A segment with rows hidden by a replace or a delete is also searched as a filtered search, and the screen has no such cell.

### S16 results

S16 failed: each of its four arms missed bar 1, so none goes to a timed comparison, and the library is unchanged. The bars are those of commit `3d3ff89`, written before the program and the first run, and are unchanged.

The run is on commit `f6ecf2d` ([#212](https://github.com/humemai/tiervec/pull/212)), [46269155629](https://github.com/humemai/tiervec/actions/runs/46269155629), one job per size and seed. Vector lanes of the runners: 10,000 rows: 16 with seed 1, 8 with seed 2, 8 with seed 3; 100,000 rows: 8 with seed 1, 16 with seed 2, 16 with seed 3. No job has a failure: no hit was hidden or not allowed, and the copy of the shipped walk returned the hits of the library with the same distances and filter calls on every query. No query had too few hits.

| Arm | Bar | 10,000 rows: cells that hold, seeds 1 / 2 / 3 | 100,000 rows: cells that hold, seeds 1 / 2 / 3 | Holds | Worst miss |
|---|---|---|---|---|---|
| S16 `acorn` | 1, recall | 32 of 38 / 31 of 38 / 31 of 38 | 29 of 38 / 29 of 38 / 29 of 38 | no | recall 0.1052 below `walk` (100,000 rows, random30, random 0.1) |
| S16 `acorn` | 2, cost | 38 of 38 / 38 of 38 / 38 of 38 | 38 of 38 / 38 of 38 / 38 of 38 | yes | - |
| S16 `acorn` | 3, gain | not judged | 6 of 6 / 6 of 6 / 6 of 6 | yes | - |
| S16 `navix` | 1, recall | 32 of 38 / 30 of 38 / 33 of 38 | 20 of 38 / 21 of 38 / 19 of 38 | no | recall 0.3788 below `walk` (10,000 rows, fresh, negative 0.5) |
| S16 `navix` | 2, cost | 38 of 38 / 38 of 38 / 38 of 38 | 38 of 38 / 38 of 38 / 38 of 38 | yes | - |
| S16 `navix` | 3, gain | not judged | 5 of 6 / 5 of 6 / 5 of 6 | no | 0.914 times the distances of the cheaper current plan (100,000 rows, random30, random 0.01) |
| S16 `acorn-wide` | 1, recall | 33 of 38 / 34 of 38 / 33 of 38 | 29 of 38 / 29 of 38 / 29 of 38 | no | recall 0.0686 below `walk` (100,000 rows, random30, random 0.1) |
| S16 `acorn-wide` | 2, cost | 36 of 38 / 37 of 38 / 37 of 38 | 34 of 38 / 34 of 38 / 34 of 38 | no | 1.658 times the distances of `walk` (100,000 rows, fresh, positive 0.5) |
| S16 `acorn-wide` | 3, gain | not judged | 6 of 6 / 6 of 6 / 6 of 6 | yes | - |
| S16 `navix-wide` | 1, recall | 34 of 38 / 34 of 38 / 34 of 38 | 32 of 38 / 32 of 38 / 32 of 38 | no | recall 0.2240 below `walk` (10,000 rows, fresh, negative 0.5) |
| S16 `navix-wide` | 2, cost | 34 of 38 / 34 of 38 / 34 of 38 | 33 of 38 / 33 of 38 / 33 of 38 | no | 8.353 times the distances of `walk` (100,000 rows, random30, random 0.5) |
| S16 `navix-wide` | 3, gain | not judged | 5 of 6 / 5 of 6 / 5 of 6 | no | 0.932 times the distances of the cheaper current plan (100,000 rows, random30, random 0.01) |

What the cells show:

- At 100,000 rows with the random filter at 0.1, today's walk scanned every query in all three states and computed 1.50 to 1.71 times the distances of `scanfirst`. `navix-wide` held bars 1 and 3 in those cells: recall@10 of 0.9940 to 0.9974 with 0.32 to 0.59 times the distances of `scanfirst`. The other three arms computed fewer distances there, but `acorn` and `acorn-wide` missed the recall bar in all three states, and `navix` in at least two seeds of each.
- At the share 0.01 with the random filter, `navix-wide` missed the recall bar in all three states, with a recall@10 of 0.9762 to 0.9860 against 0.9998 to 1.0000 of the walk, which scans there. `navix` and `navix-wide` missed the gain bar in one cell, 30% hidden at random with the random filter at 0.01: they scanned 0.700 to 0.776 of the queries there. A probable reason, read from the code and not measured, is that only passing rows become candidates, and with 700 of 100,000 rows passing a walk often ends with fewer than 100.
- Without hidden rows, the walk of today pays what [S15](#s15-results) expected at this size. With the random filter at 0.1 the walk before S15 had a recall@10 of 0.8602 to 0.8660 with 5,086 to 5,088 distances and no scan ([S7 and S8](#s7-and-s8-results), the same data and seeds). It now has 1.0000 with 15,086 to 15,088 distances and 102,288 to 102,295 filter calls.
- Rows hidden by whole clusters cost far more than rows hidden at random. Without a filter at 100,000 rows, the walk scanned 0.234 to 0.260 of the queries and computed 19,403 to 21,290 distances, against no scan and 2,872 to 2,890 distances with the same share hidden at random. Two of the 8 clusters were hidden whole; that the scans are those of queries about them is a probable reason and not checked. At 10,000 rows, where the budget is half the segment, the walk scanned no query and had a recall@10 of 0.9222 to 0.9438, against 0.9938 at random. No arm removed the scans: at 100,000 rows `navix`, the cheapest arm in that cell, scanned 0.226 to 0.244.
- With rows hidden at random and no filter, `navix` computed 0.56 to 0.57 times the distances of the walk at 100,000 rows but its recall@10 was 0.6882 to 0.6978 against 0.7730 to 0.7882. `navix-wide` had 0.8362 to 0.8424 with 0.91 times the distances. No arm runs the shipped walk with a beam of 200, so this does not show that `navix-wide` is better than the walk at the same recall. `acorn` and `acorn-wide` are the shipped walk in this cell.
- A beam of 200 under a budget set by `ef` can end in a scan where the walk of 100 did not: with 30% hidden at random and the random filter at 0.5, `navix-wide` scanned every query at 100,000 rows and computed 8.22 to 8.35 times the distances of the walk. The wide arms also missed the cost bar on cells that the shipped walk answers cheaply.
- `navix` and `navix-wide` lose recall on negatively correlated filters at 10,000 rows: at the share 0.5, where they ended in a scan for 0.166 to 0.250 of the queries, their recall@10 was 0.6212 to 0.7090 and 0.7760 to 0.8570, where the walk, with the scan of S15, had 0.9806 to 1.0000.
- Nothing is timed. The data is generated, each cell searches one sealed fp32 segment, and 30% is the only hidden share. The rows were hidden by marks on a sealed graph, so the live graph and `consolidate()` are not covered.

Recall@10 / distance computations per query, 100,000 rows, the means of the three seeds:

| State | Filter, share | `walk` | `scanfirst` | `acorn` | `navix` | `acorn-wide` | `navix-wide` |
|---|---|---|---|---|---|---|---|
| fresh | random, 0.5 | 0.8345 / 3,682 | 1.0000 / 50,081 | 0.8795 / 2,916 | 0.8456 / 2,623 | 0.9460 / 3,880 | 0.9618 / 9,315 |
| fresh | random, 0.1 | 1.0000 / 15,087 | 1.0000 / 10,081 | 0.9080 / 867 | 0.9874 / 2,357 | 0.9470 / 996 | 0.9969 / 3,370 |
| fresh | random, 0.01 | 0.9999 / 6,087 | 0.9999 / 1,081 | 0.9533 / 291 | 0.9747 / 334 | 0.9547 / 443 | 0.9768 / 417 |
| fresh | random, 0.001 | 1.0000 / 5,187 | 1.0000 / 181 | 1.0000 / 182 | 1.0000 / 183 | 1.0000 / 182 | 1.0000 / 183 |
| fresh | positive, 0.5 | 0.7199 / 2,316 | 0.9999 / 50,081 | 0.7199 / 2,310 | 0.7199 / 2,310 | 0.8566 / 3,719 | 0.8566 / 3,719 |
| fresh | positive, 0.1 | 0.7641 / 2,655 | 1.0000 / 10,081 | 0.7961 / 2,726 | 0.7063 / 1,835 | 0.9039 / 4,097 | 0.8478 / 2,940 |
| fresh | positive, 0.01 | 0.9999 / 6,087 | 0.9999 / 1,081 | 0.9703 / 931 | 0.9895 / 1,875 | 0.9783 / 953 | 0.9975 / 2,679 |
| fresh | positive, 0.001 | 1.0000 / 5,187 | 1.0000 / 181 | 1.0000 / 253 | 1.0000 / 276 | 1.0000 / 253 | 1.0000 / 276 |
| fresh | negative, 0.5 | 0.9989 / 55,016 | 1.0000 / 50,081 | 0.9983 / 49,985 | 0.9596 / 47,976 | 0.9984 / 49,988 | 0.9629 / 48,139 |
| fresh | negative, 0.1 | 1.0000 / 15,087 | 1.0000 / 10,081 | 1.0000 / 10,081 | 0.9927 / 9,998 | 1.0000 / 10,081 | 0.9941 / 10,010 |
| fresh | negative, 0.01 | 1.0000 / 6,087 | 1.0000 / 1,081 | 1.0000 / 1,081 | 1.0000 / 1,081 | 1.0000 / 1,081 | 1.0000 / 1,081 |
| fresh | negative, 0.001 | 1.0000 / 5,187 | 1.0000 / 181 | 1.0000 / 181 | 1.0000 / 181 | 1.0000 / 181 | 1.0000 / 181 |
| random30 | random, 0.5 | 0.8773 / 4,828 | 0.9999 / 35,081 | 0.9035 / 2,455 | 0.9713 / 4,371 | 0.9529 / 3,008 | 0.9999 / 40,095 |
| random30 | random, 0.1 | 0.9999 / 12,087 | 0.9999 / 7,081 | 0.8980 / 636 | 0.9859 / 1,618 | 0.9371 / 726 | 0.9950 / 2,310 |
| random30 | random, 0.01 | 1.0000 / 5,787 | 1.0000 / 781 | 0.9583 / 407 | 0.9823 / 688 | 0.9589 / 491 | 0.9823 / 704 |
| random30 | random, 0.001 | 1.0000 / 5,157 | 1.0000 / 151 | 1.0000 / 151 | 1.0000 / 152 | 1.0000 / 151 | 1.0000 / 152 |
| random30 | positive, 0.5 | 0.7827 / 2,932 | 0.9999 / 35,081 | 0.8395 / 3,134 | 0.6945 / 1,673 | 0.9252 / 4,430 | 0.8399 / 2,667 |
| random30 | positive, 0.1 | 0.8230 / 3,373 | 0.9999 / 7,081 | 0.8867 / 3,194 | 0.7668 / 1,945 | 0.9458 / 4,147 | 0.9049 / 3,358 |
| random30 | positive, 0.01 | 1.0000 / 5,787 | 1.0000 / 781 | 0.9690 / 680 | 0.9872 / 1,234 | 0.9767 / 694 | 0.9961 / 1,746 |
| random30 | positive, 0.001 | 1.0000 / 5,157 | 1.0000 / 151 | 1.0000 / 186 | 1.0000 / 205 | 1.0000 / 186 | 1.0000 / 205 |
| random30 | negative, 0.5 | 0.9989 / 40,037 | 1.0000 / 35,081 | 0.9983 / 35,017 | 0.9701 / 33,990 | 0.9985 / 35,020 | 0.9721 / 34,047 |
| random30 | negative, 0.1 | 1.0000 / 12,087 | 1.0000 / 7,081 | 1.0000 / 7,081 | 0.9967 / 7,058 | 1.0000 / 7,081 | 0.9979 / 7,065 |
| random30 | negative, 0.01 | 1.0000 / 5,787 | 1.0000 / 781 | 1.0000 / 781 | 1.0000 / 781 | 1.0000 / 781 | 1.0000 / 781 |
| random30 | negative, 0.001 | 0.9999 / 5,157 | 0.9999 / 151 | 0.9999 / 151 | 0.9999 / 151 | 0.9999 / 151 | 0.9999 / 151 |
| random30 | none | 0.7813 / 2,883 | 0.9999 / 70,081 | 0.7813 / 2,883 | 0.6937 / 1,629 | 0.7813 / 2,883 | 0.8391 / 2,624 |
| cluster30 | random, 0.5 | 0.8893 / 14,256 | 0.9999 / 35,081 | 0.9211 / 10,880 | 0.8928 / 10,613 | 0.9614 / 11,483 | 0.9739 / 18,353 |
| cluster30 | random, 0.1 | 1.0000 / 12,087 | 1.0000 / 7,081 | 0.9259 / 2,364 | 0.9872 / 3,390 | 0.9567 / 2,455 | 0.9964 / 4,114 |
| cluster30 | random, 0.01 | 1.0000 / 5,787 | 1.0000 / 781 | 0.9676 / 416 | 0.9810 / 471 | 0.9678 / 510 | 0.9825 / 510 |
| cluster30 | random, 0.001 | 1.0000 / 5,157 | 1.0000 / 151 | 1.0000 / 151 | 1.0000 / 152 | 1.0000 / 151 | 1.0000 / 152 |
| cluster30 | positive, 0.5 | 0.7989 / 11,739 | 0.9999 / 35,081 | 0.8069 / 10,500 | 0.7841 / 10,109 | 0.9025 / 11,500 | 0.8895 / 11,132 |
| cluster30 | positive, 0.1 | 0.8637 / 5,529 | 1.0000 / 7,081 | 0.9103 / 4,152 | 0.8208 / 3,210 | 0.9579 / 4,874 | 0.9257 / 4,288 |
| cluster30 | positive, 0.01 | 0.9999 / 5,787 | 0.9999 / 781 | 0.9767 / 705 | 0.9878 / 1,128 | 0.9819 / 715 | 0.9961 / 1,512 |
| cluster30 | positive, 0.001 | 1.0000 / 5,157 | 1.0000 / 151 | 1.0000 / 179 | 1.0000 / 192 | 1.0000 / 179 | 1.0000 / 192 |
| cluster30 | negative, 0.5 | 0.9989 / 40,037 | 1.0000 / 35,081 | 0.9989 / 35,038 | 0.9670 / 33,874 | 0.9990 / 35,039 | 0.9687 / 33,923 |
| cluster30 | negative, 0.1 | 1.0000 / 12,087 | 1.0000 / 7,081 | 1.0000 / 7,081 | 0.9970 / 7,054 | 1.0000 / 7,081 | 0.9977 / 7,061 |
| cluster30 | negative, 0.01 | 1.0000 / 5,787 | 1.0000 / 781 | 1.0000 / 781 | 1.0000 / 781 | 1.0000 / 781 | 1.0000 / 781 |
| cluster30 | negative, 0.001 | 1.0000 / 5,157 | 1.0000 / 151 | 1.0000 / 151 | 1.0000 / 151 | 1.0000 / 151 | 1.0000 / 151 |
| cluster30 | none | 0.7976 / 20,321 | 0.9999 / 70,081 | 0.7976 / 20,321 | 0.7796 / 18,283 | 0.7976 / 20,321 | 0.8863 / 19,408 |

The same at 10,000 rows:

| State | Filter, share | `walk` | `scanfirst` | `acorn` | `navix` | `acorn-wide` | `navix-wide` |
|---|---|---|---|---|---|---|---|
| fresh | random, 0.5 | 0.9971 / 1,248 | 0.9999 / 5,055 | 0.9951 / 690 | 0.9998 / 1,181 | 0.9992 / 757 | 0.9999 / 1,458 |
| fresh | random, 0.1 | 1.0000 / 1,528 | 1.0000 / 1,055 | 0.9885 / 228 | 0.9999 / 945 | 0.9904 / 552 | 1.0000 / 2,051 |
| fresh | random, 0.01 | 1.0000 / 5,161 | 1.0000 / 155 | 1.0000 / 238 | 1.0000 / 223 | 1.0000 / 238 | 1.0000 / 223 |
| fresh | random, 0.001 | 1.0000 / 5,071 | 1.0000 / 65 | 1.0000 / 65 | 1.0000 / 66 | 1.0000 / 65 | 1.0000 / 66 |
| fresh | positive, 0.5 | 0.9837 / 1,056 | 0.9999 / 5,055 | 0.9837 / 1,060 | 0.9837 / 1,049 | 0.9975 / 1,244 | 0.9975 / 1,232 |
| fresh | positive, 0.1 | 0.9903 / 1,127 | 0.9999 / 1,055 | 0.9902 / 913 | 0.9809 / 848 | 0.9987 / 1,002 | 0.9977 / 987 |
| fresh | positive, 0.01 | 1.0000 / 1,588 | 1.0000 / 155 | 1.0000 / 248 | 1.0000 / 701 | 1.0000 / 248 | 1.0000 / 701 |
| fresh | positive, 0.001 | 1.0000 / 5,071 | 1.0000 / 65 | 1.0000 / 73 | 1.0000 / 75 | 1.0000 / 73 | 1.0000 / 75 |
| fresh | negative, 0.5 | 1.0000 / 10,061 | 1.0000 / 5,055 | 0.9516 / 4,623 | 0.6339 / 1,987 | 0.9732 / 4,693 | 0.7920 / 2,518 |
| fresh | negative, 0.1 | 1.0000 / 6,061 | 1.0000 / 1,055 | 0.9852 / 1,034 | 0.9479 / 981 | 0.9947 / 1,047 | 0.9843 / 1,035 |
| fresh | negative, 0.01 | 1.0000 / 5,161 | 1.0000 / 155 | 1.0000 / 157 | 1.0000 / 188 | 1.0000 / 157 | 1.0000 / 188 |
| fresh | negative, 0.001 | 1.0000 / 5,071 | 1.0000 / 65 | 1.0000 / 65 | 1.0000 / 65 | 1.0000 / 65 | 1.0000 / 65 |
| random30 | random, 0.5 | 0.9989 / 1,315 | 0.9999 / 3,555 | 0.9930 / 532 | 1.0000 / 1,339 | 0.9983 / 596 | 1.0000 / 1,666 |
| random30 | random, 0.1 | 1.0000 / 3,074 | 1.0000 / 755 | 0.9813 / 276 | 1.0000 / 847 | 0.9813 / 475 | 1.0000 / 1,663 |
| random30 | random, 0.01 | 1.0000 / 5,131 | 1.0000 / 125 | 1.0000 / 163 | 1.0000 / 147 | 1.0000 / 163 | 1.0000 / 147 |
| random30 | random, 0.001 | 1.0000 / 5,068 | 1.0000 / 62 | 1.0000 / 62 | 1.0000 / 62 | 1.0000 / 62 | 1.0000 / 62 |
| random30 | positive, 0.5 | 0.9938 / 1,165 | 1.0000 / 3,555 | 0.9929 / 868 | 0.9841 / 796 | 0.9991 / 952 | 0.9987 / 950 |
| random30 | positive, 0.1 | 0.9963 / 1,223 | 0.9999 / 755 | 0.9933 / 693 | 0.9993 / 979 | 0.9988 / 730 | 0.9998 / 1,120 |
| random30 | positive, 0.01 | 0.9999 / 5,131 | 0.9999 / 125 | 0.9999 / 191 | 0.9999 / 463 | 0.9999 / 191 | 0.9999 / 463 |
| random30 | positive, 0.001 | 1.0000 / 5,068 | 1.0000 / 62 | 1.0000 / 66 | 1.0000 / 68 | 1.0000 / 66 | 1.0000 / 68 |
| random30 | negative, 0.5 | 1.0000 / 8,561 | 1.0000 / 3,555 | 0.9621 / 3,279 | 0.6784 / 1,678 | 0.9799 / 3,344 | 0.8323 / 2,083 |
| random30 | negative, 0.1 | 1.0000 / 5,761 | 1.0000 / 755 | 0.9924 / 749 | 0.9958 / 818 | 0.9969 / 752 | 0.9992 / 857 |
| random30 | negative, 0.01 | 1.0000 / 5,131 | 1.0000 / 125 | 1.0000 / 126 | 1.0000 / 142 | 1.0000 / 126 | 1.0000 / 142 |
| random30 | negative, 0.001 | 1.0000 / 5,068 | 1.0000 / 62 | 1.0000 / 62 | 1.0000 / 62 | 1.0000 / 62 | 1.0000 / 62 |
| random30 | none | 0.9938 / 1,165 | 1.0000 / 7,055 | 0.9938 / 1,165 | 0.9839 / 797 | 0.9938 / 1,165 | 0.9987 / 958 |
| cluster30 | random, 0.5 | 0.9704 / 1,822 | 1.0000 / 3,555 | 0.9887 / 1,208 | 0.9837 / 1,384 | 0.9958 / 1,273 | 0.9955 / 1,725 |
| cluster30 | random, 0.1 | 0.9998 / 2,701 | 1.0000 / 755 | 0.9850 / 335 | 0.9983 / 925 | 0.9881 / 524 | 0.9999 / 1,722 |
| cluster30 | random, 0.01 | 1.0000 / 5,131 | 1.0000 / 125 | 1.0000 / 162 | 1.0000 / 152 | 1.0000 / 162 | 1.0000 / 152 |
| cluster30 | random, 0.001 | 1.0000 / 5,068 | 1.0000 / 62 | 1.0000 / 62 | 1.0000 / 62 | 1.0000 / 62 | 1.0000 / 62 |
| cluster30 | positive, 0.5 | 0.9363 / 1,520 | 0.9999 / 3,555 | 0.9715 / 1,468 | 0.9276 / 1,160 | 0.9907 / 1,622 | 0.9693 / 1,378 |
| cluster30 | positive, 0.1 | 0.9873 / 1,830 | 1.0000 / 755 | 0.9922 / 704 | 0.9985 / 949 | 0.9980 / 734 | 0.9997 / 1,074 |
| cluster30 | positive, 0.01 | 1.0000 / 5,131 | 1.0000 / 125 | 1.0000 / 176 | 1.0000 / 392 | 1.0000 / 176 | 1.0000 / 392 |
| cluster30 | positive, 0.001 | 1.0000 / 5,068 | 1.0000 / 62 | 1.0000 / 65 | 1.0000 / 66 | 1.0000 / 65 | 1.0000 / 66 |
| cluster30 | negative, 0.5 | 0.9889 / 8,320 | 1.0000 / 3,555 | 0.9571 / 3,227 | 0.7021 / 1,858 | 0.9809 / 3,297 | 0.8442 / 2,319 |
| cluster30 | negative, 0.1 | 1.0000 / 5,761 | 1.0000 / 755 | 0.9934 / 749 | 0.9951 / 817 | 0.9971 / 752 | 0.9993 / 855 |
| cluster30 | negative, 0.01 | 1.0000 / 5,131 | 1.0000 / 125 | 1.0000 / 126 | 1.0000 / 138 | 1.0000 / 126 | 1.0000 / 138 |
| cluster30 | negative, 0.001 | 1.0000 / 5,068 | 1.0000 / 62 | 1.0000 / 62 | 1.0000 / 62 | 1.0000 / 62 | 1.0000 / 62 |
| cluster30 | none | 0.9327 / 1,515 | 0.9999 / 7,055 | 0.9327 / 1,515 | 0.9142 / 1,196 | 0.9327 / 1,515 | 0.9605 / 1,439 |

Share of the queries answered by a scan / rows visited per query / filter calls per query, 100,000 rows, the means of the three seeds (`scanfirst` scans every query and visits all 100,000 rows):

| State | Filter, share | `walk` | `acorn` | `navix` | `acorn-wide` | `navix-wide` |
|---|---|---|---|---|---|---|
| fresh | random, 0.5 | 0.001 / 3,669 / 807 | 0.001 / 5,669 / 5,923 | 0.000 / 3,831 / 3,831 | 0.001 / 7,595 / 7,849 | 0.093 / 16,266 / 16,266 |
| fresh | random, 0.1 | 1.000 / 105,007 / 102,292 | 0.000 / 7,847 / 8,103 | 0.000 / 10,624 / 10,624 | 0.000 / 9,137 / 9,393 | 0.001 / 11,903 / 11,903 |
| fresh | random, 0.01 | 1.000 / 105,007 / 105,007 | 0.101 / 20,978 / 21,234 | 0.120 / 23,165 / 23,165 | 0.101 / 36,174 / 36,430 | 0.120 / 30,027 / 30,027 |
| fresh | random, 0.001 | 1.000 / 105,007 / 105,007 | 1.000 / 100,367 / 100,623 | 1.000 / 101,397 / 101,397 | 1.000 / 100,367 / 100,623 | 1.000 / 101,397 / 101,397 |
| fresh | positive, 0.5 | 0.001 / 2,303 / 508 | 0.001 / 2,296 / 2,552 | 0.001 / 2,297 / 2,297 | 0.002 / 3,739 / 3,995 | 0.002 / 3,739 / 3,739 |
| fresh | positive, 0.1 | 0.002 / 2,755 / 656 | 0.002 / 3,482 / 3,738 | 0.002 / 2,368 / 2,368 | 0.002 / 5,198 / 5,454 | 0.002 / 3,750 / 3,750 |
| fresh | positive, 0.01 | 1.000 / 105,007 / 102,661 | 0.002 / 11,399 / 11,655 | 0.002 / 10,855 / 10,855 | 0.002 / 11,886 / 12,142 | 0.002 / 11,957 / 11,957 |
| fresh | positive, 0.001 | 1.000 / 105,007 / 105,007 | 1.000 / 109,667 / 109,923 | 1.000 / 110,356 / 110,356 | 1.000 / 109,667 / 109,923 | 1.000 / 110,356 / 110,356 |
| fresh | negative, 0.5 | 0.999 / 104,870 / 104,867 | 0.998 / 99,878 / 100,134 | 0.956 / 96,421 / 96,421 | 0.998 / 99,881 / 100,137 | 0.958 / 96,684 / 96,684 |
| fresh | negative, 0.1 | 1.000 / 105,007 / 105,007 | 1.000 / 100,268 / 100,524 | 0.990 / 99,748 / 99,748 | 1.000 / 100,268 / 100,524 | 0.990 / 99,762 / 99,762 |
| fresh | negative, 0.01 | 1.000 / 105,007 / 105,007 | 1.000 / 100,269 / 100,525 | 1.000 / 100,726 / 100,726 | 1.000 / 100,269 / 100,525 | 1.000 / 100,726 / 100,726 |
| fresh | negative, 0.001 | 1.000 / 105,007 / 105,007 | 1.000 / 100,269 / 100,525 | 1.000 / 100,740 / 100,740 | 1.000 / 100,269 / 100,525 | 1.000 / 100,740 / 100,740 |
| random30 | random, 0.5 | 0.009 / 5,311 / 1,244 | 0.001 / 6,780 / 4,927 | 0.001 / 8,388 / 5,872 | 0.001 / 8,357 / 6,030 | 1.000 / 109,616 / 76,731 |
| random30 | random, 0.1 | 1.000 / 105,007 / 72,027 | 0.000 / 7,933 / 5,732 | 0.000 / 10,707 / 7,496 | 0.000 / 9,233 / 6,642 | 0.000 / 11,807 / 8,266 |
| random30 | random, 0.01 | 1.000 / 105,007 / 73,507 | 0.329 / 46,484 / 32,716 | 0.733 / 85,280 / 59,696 | 0.329 / 58,556 / 41,170 | 0.733 / 87,320 / 61,124 |
| random30 | random, 0.001 | 1.000 / 105,007 / 73,507 | 1.000 / 100,342 / 70,420 | 1.000 / 101,144 / 70,801 | 1.000 / 100,342 / 70,420 | 1.000 / 101,144 / 70,801 |
| random30 | positive, 0.5 | 0.001 / 2,939 / 450 | 0.002 / 4,460 / 3,304 | 0.001 / 2,327 / 1,629 | 0.002 / 6,315 / 4,602 | 0.001 / 3,730 / 2,612 |
| random30 | positive, 0.1 | 0.002 / 3,479 / 573 | 0.002 / 5,739 / 4,198 | 0.002 / 2,975 / 2,084 | 0.002 / 7,451 / 5,397 | 0.002 / 5,035 / 3,526 |
| random30 | positive, 0.01 | 1.000 / 105,007 / 72,324 | 0.002 / 11,477 / 8,214 | 0.002 / 10,923 / 7,647 | 0.002 / 11,936 / 8,535 | 0.002 / 11,997 / 8,400 |
| random30 | positive, 0.001 | 1.000 / 105,007 / 73,507 | 1.000 / 106,670 / 74,848 | 1.000 / 108,964 / 76,274 | 1.000 / 106,670 / 74,848 | 1.000 / 108,964 / 76,274 |
| random30 | negative, 0.5 | 0.999 / 104,871 / 73,409 | 0.998 / 99,925 / 70,128 | 0.967 / 97,534 / 68,274 | 0.998 / 99,928 / 70,130 | 0.968 / 97,649 / 68,355 |
| random30 | negative, 0.1 | 1.000 / 105,007 / 73,507 | 1.000 / 100,269 / 70,368 | 0.995 / 100,274 / 70,192 | 1.000 / 100,269 / 70,368 | 0.995 / 100,284 / 70,200 |
| random30 | negative, 0.01 | 1.000 / 105,007 / 73,507 | 1.000 / 100,269 / 70,368 | 1.000 / 100,726 / 70,509 | 1.000 / 100,269 / 70,368 | 1.000 / 100,726 / 70,509 |
| random30 | negative, 0.001 | 1.000 / 105,007 / 73,507 | 1.000 / 100,269 / 70,368 | 1.000 / 100,726 / 70,509 | 1.000 / 100,269 / 70,368 | 1.000 / 100,726 / 70,509 |
| random30 | none | 0.000 / 2,803 / 0 | 0.000 / 2,803 / 0 | 0.000 / 2,196 / 0 | 0.000 / 2,803 / 0 | 0.000 / 3,601 / 0 |
| cluster30 | random, 0.5 | 0.289 / 32,983 / 20,755 | 0.247 / 29,356 / 21,774 | 0.240 / 27,710 / 19,909 | 0.248 / 30,658 / 22,981 | 0.421 / 47,960 / 34,685 |
| cluster30 | random, 0.1 | 1.000 / 105,007 / 71,687 | 0.247 / 30,668 / 23,011 | 0.244 / 32,622 / 24,627 | 0.247 / 31,639 / 23,915 | 0.246 / 33,709 / 25,592 |
| cluster30 | random, 0.01 | 1.000 / 105,007 / 73,544 | 0.367 / 45,088 / 33,700 | 0.423 / 50,862 / 37,542 | 0.367 / 55,081 / 43,129 | 0.423 / 54,252 / 40,752 |
| cluster30 | random, 0.001 | 1.000 / 105,007 / 73,544 | 1.000 / 100,343 / 70,440 | 1.000 / 101,211 / 70,983 | 1.000 / 100,343 / 70,440 | 1.000 / 101,211 / 70,983 |
| cluster30 | positive, 0.5 | 0.248 / 27,778 / 17,639 | 0.248 / 26,809 / 19,279 | 0.241 / 25,990 / 18,460 | 0.248 / 27,890 / 20,280 | 0.241 / 27,074 / 19,465 |
| cluster30 | positive, 0.1 | 0.249 / 28,575 / 17,846 | 0.249 / 29,100 / 21,497 | 0.246 / 26,887 / 19,200 | 0.249 / 30,399 / 22,716 | 0.246 / 28,457 / 20,674 |
| cluster30 | positive, 0.01 | 1.000 / 105,007 / 72,347 | 0.249 / 33,428 / 25,434 | 0.248 / 33,068 / 24,954 | 0.249 / 33,786 / 25,723 | 0.248 / 33,874 / 25,700 |
| cluster30 | positive, 0.001 | 1.000 / 105,007 / 73,544 | 1.000 / 105,360 / 75,089 | 1.000 / 106,944 / 76,346 | 1.000 / 105,360 / 75,089 | 1.000 / 106,944 / 76,346 |
| cluster30 | negative, 0.5 | 0.999 / 104,870 / 73,445 | 0.999 / 99,988 / 70,171 | 0.963 / 97,144 / 68,031 | 0.999 / 99,989 / 70,173 | 0.963 / 97,196 / 68,081 |
| cluster30 | negative, 0.1 | 1.000 / 105,007 / 73,544 | 1.000 / 100,269 / 70,368 | 0.995 / 100,209 / 70,157 | 1.000 / 100,269 / 70,368 | 0.995 / 100,220 / 70,168 |
| cluster30 | negative, 0.01 | 1.000 / 105,007 / 73,544 | 1.000 / 100,269 / 70,368 | 1.000 / 100,726 / 70,515 | 1.000 / 100,269 / 70,368 | 1.000 / 100,726 / 70,515 |
| cluster30 | negative, 0.001 | 1.000 / 105,007 / 73,544 | 1.000 / 100,269 / 70,368 | 1.000 / 100,733 / 70,522 | 1.000 / 100,269 / 70,368 | 1.000 / 100,733 / 70,522 |
| cluster30 | none | 0.247 / 27,641 / 0 | 0.247 / 27,641 / 0 | 0.237 / 25,597 / 0 | 0.247 / 27,641 / 0 | 0.239 / 26,824 / 0 |

### S5 and S17 results

S5 and S17 failed: neither the repair of low-degree rows nor `alpha` above 1, alone or together, keeps a graph that lives through the long churn within the bar. The runs are on commit `bd61d0c`, a graph run and a tier run per seed, all on runners with 16 vector lanes, and none has a failing violation: seed 1 [46270094607](https://github.com/humemai/tiervec/actions/runs/46270094607) and [46270097142](https://github.com/humemai/tiervec/actions/runs/46270097142), seed 2 [46270099703](https://github.com/humemai/tiervec/actions/runs/46270099703) and [46270102116](https://github.com/humemai/tiervec/actions/runs/46270102116), seed 3 [46270104648](https://github.com/humemai/tiervec/actions/runs/46270104648) and [46270107054](https://github.com/humemai/tiervec/actions/runs/46270107054). The repair is not in the library; its code is [`s5-bd61d0c.patch`](../results/screen/s5-bd61d0c.patch). All tables, with the degrees and the counts per seed, are in [`results/161/analysis.txt`](../results/161/analysis.txt), which [`results/161/judge.py`](../results/161/judge.py) writes.

S5, `graph-a10-low` against `graph-a10`:

| Seed | `recallChurnMean` `graph-a10-low` / `graph-a10` | Difference (needs +0.005 or more) | `distancesPerRowWritten` ratio (at most 1.25) |
|---|---|---|---|
| 1 | 0.9771 / 0.9772 | -0.0001 (fails) | 1.041 (holds) |
| 2 | 0.9738 / 0.9750 | -0.0012 (fails) | 1.057 (holds) |
| 3 | 0.9704 / 0.9700 | +0.0004 (fails) | 1.084 (holds) |

S17, each arm against the control of its run (`rebuild` for the graphs, `tier-m1` for the tiers):

| Arm | `recallChurnMean` minus control, seeds 1 / 2 / 3 (needs -0.005 or more) | `recallFinal` minus control, seeds 1 / 2 / 3 (needs -0.01 or more) | Most unreached rows, seeds 1 / 2 / 3 (at most 10) | Distances per search over control | Distances per row written over control | Verdict |
|---|---|---|---|---|---|---|
| `graph-a10` | -0.0027 / -0.0050 / -0.0093 | -0.0050 / -0.0010 / -0.0060 | 8,523 / 6,836 / 8,469 | 1.087 to 1.096 | 2.706 to 2.942 | not judged |
| `graph-a10-low` | -0.0028 / -0.0062 / -0.0089 | -0.0050 / -0.0020 / -0.0070 | 8,523 / 9,212 / 8,469 | 1.092 to 1.102 | 2.933 to 3.061 | failed |
| `graph-a10-fallen` | -0.0027 / -0.0058 / -0.0094 | -0.0050 / -0.0010 / -0.0060 | 8,523 / 6,836 / 8,469 | 1.087 to 1.096 | 2.707 to 2.943 | failed |
| `graph-a11` | -0.0009 / -0.0012 / -0.0052 | -0.0020 / +0.0040 / +0.0020 | 9,204 / 9,213 / 9,101 | 1.137 to 1.149 | 6.508 to 6.674 | not judged |
| `graph-a12` | -0.0016 / -0.0031 / -0.0060 | -0.0050 / +0.0050 / -0.0020 | 9,204 / 9,213 / 9,139 | 1.129 to 1.140 | 6.992 to 7.246 | failed |
| `graph-a12-low` | -0.0016 / -0.0031 / -0.0060 | -0.0050 / +0.0050 / -0.0020 | 9,204 / 9,213 / 9,139 | 1.129 to 1.140 | 7.024 to 7.246 | failed |
| `graph-a12-fallen` | -0.0016 / -0.0031 / -0.0060 | -0.0050 / +0.0050 / -0.0020 | 9,204 / 9,213 / 9,139 | 1.129 to 1.140 | 6.992 to 7.246 | failed |
| `tier-m1-insert` | -0.0033 / -0.0041 / -0.0040 | -0.0010 / +0.0050 / -0.0030 | 7,954 / 8,391 / 8,105 | 0.971 to 0.973 | 0.655 to 0.702 | not judged |
| `tier-m1-insert-low` | -0.0030 / -0.0038 / -0.0039 | -0.0010 / +0.0040 / -0.0030 | 7,954 / 7,905 / 8,105 | 0.977 to 0.979 | 0.696 to 0.722 | failed |
| `tier-m1-insert-fallen` | -0.0033 / -0.0041 / -0.0040 | +0.0000 / +0.0050 / -0.0030 | 7,954 / 8,391 / 8,105 | 0.971 to 0.973 | 0.644 to 0.701 | failed |
| `tier-m1-insert-a12` | -0.0025 / -0.0025 / -0.0033 | -0.0010 / +0.0080 / -0.0020 | 8,265 / 8,656 / 9,000 | 0.990 to 0.992 | 1.639 to 1.694 | failed |
| `tier-m1-insert-a12-low` | -0.0026 / -0.0025 / -0.0033 | -0.0010 / +0.0080 / -0.0020 | 8,265 / 8,656 / 9,000 | 0.990 to 0.992 | 1.646 to 1.694 | failed |
| `tier-m1-insert-a12-fallen` | -0.0026 / -0.0025 / -0.0033 | -0.0010 / +0.0080 / -0.0020 | 8,265 / 8,656 / 9,000 | 0.990 to 0.992 | 1.639 to 1.694 | failed |

What the repair changed:

| Arm | Rows repaired in a run | Entries added in a run | Share of rows below `M`, mean of checkpoints 1 to 15 (same arm without repair) | `recallChurnMean` over the same arm without repair, seeds 1 / 2 / 3 |
|---|---|---|---|---|
| `graph-a10-low` | 19,524 to 19,984 | 33,127 to 33,776 | 0.1338 (0.1393) | -0.0001 / -0.0012 / +0.0004 |
| `graph-a10-fallen` | 65 to 96 | 85 to 138 | 0.1394 (0.1393) | +0.0000 / -0.0008 / -0.0001 |
| `graph-a12-low` | 1 to 15 | 10 to 157 | 0.0552 (0.0552) | +0.0000 / +0.0000 / +0.0000 |
| `graph-a12-fallen` | 0 | 0 | 0.0552 (0.0552) | +0.0000 / +0.0000 / +0.0000 |
| `tier-m1-insert-low` | 30,298 to 30,545 | 50,628 to 51,266 | 0.0991 (0.1133) | +0.0003 / +0.0003 / +0.0001 |
| `tier-m1-insert-fallen` | 83 to 94 | 112 to 178 | 0.1133 (0.1133) | +0.0000 / +0.0000 / +0.0000 |
| `tier-m1-insert-a12-low` | 3 to 14 | 30 to 137 | 0.0472 (0.0472) | -0.0001 / +0.0000 / +0.0000 |
| `tier-m1-insert-a12-fallen` | 0 to 5 | 0 to 35 | 0.0472 (0.0472) | -0.0001 / +0.0000 / +0.0000 |

What was observed:

- Every judged arm missed the bound on unreached rows with every seed, with 6,836 to 9,213 rows unreached at its worst checkpoint; the controls had at most 2. At checkpoint 15 the judged arms had 0.0000 to 0.0008 of their edges between clusters, and the controls 0.0116 to 0.0153.
- The judged graph arms also missed the mean-recall bound, at `alpha` 1.0 with the seeds 2 and 3 and at `alpha` 1.2 with seed 3. Every tier arm held both recall bounds with every seed, as `tier-m1-insert` did in S6.
- The repair changed little. With the trigger `low` at `alpha` 1.0 it added 1.7 entries to each row that it repaired, and the share of rows below `M` moved from 0.1393 to 0.1338. At `alpha` 1.2 it repaired at most 15 rows of a graph in a whole run. With Lucene's trigger `fallen` it repaired 65 to 96 rows at `alpha` 1.0 and none at `alpha` 1.2.
- `alpha` 1.1 (`graph-a11`, not judged) took 6.51 to 6.67 times the distances per written row of `rebuild` and left up to 9,213 rows unreached.
- Insertion at `alpha` 1.2 was closer to the rebuild in mean recall than at 1.0 (-0.0033 to -0.0025 against -0.0041 to -0.0033), but took 1.64 to 1.69 times the distances per written row of `tier-m1`, against 0.66 to 0.70 at 1.0. At 1.2, insertion so computes more distances than the rebuild that it is meant to replace.
- `graph-a10`, `tier-m1-insert` ([S6](#s6-results)), and `graph-a12` ([S9](#s9-results)) repeat their earlier runs: recall, distance counts, and the unreached rows at every checkpoint are equal, except one `distancesPerRowWritten` of `tier-m1-insert` with seed 1, 8189.2 here and 8189.3 in S6, whose runner had 8 vector lanes.

Read from the code and not measured: a probable reason that the repair finds so little is that `consolidate()` already fills a list that lost a neighbor with the nearest of its candidates, and that a new search mostly returns rows that the rule drops again, as it did at the insert. The counts of `graph.tsv` are of live neighbors, so a row also counts as below `M` while its deleted neighbors wait for a `consolidate()`, which the repair does not see before that call. These runs say nothing about latency, build time, or real embeddings. `alpha` stays 1.0 and `INSERT` stays off by default.

### Which operation cuts a lost row off

Measured on 2026-11-30 on the live graph at `alpha` 1.0 over the [long churn](#the-long-churn), seeds 1 to 3, with the program `LostWays` on commit [`345286c`](https://github.com/humemai/tiervec/commit/345286c2417f1a564cd546a570368a92bdea765d) of a research branch, run [46279017547](https://github.com/humemai/tiervec/actions/runs/46279017547). [The questions and what counts as an answer](https://github.com/humemai/tiervec/issues/161#issuecomment-7257968483) were written before the first run. It drives the graph as `graph-a10` does, keeps the set of rows that the walk from the entry reaches up to date after every change of a layer-0 list, and at every checkpoint builds the graph of `rebuild` from the same rows. A lost row is a live row that this walk does not reach at a checkpoint, and it counts once for each such checkpoint. With every seed the runbook, recall, and the unreached rows of both graphs at all 16 checkpoints equal those of the earlier runs. The program and the hooks that it needs in `GraphIndex` are not in the library; they are in [`lost-ways-345286c.patch`](../results/screen/lost-ways-345286c.patch). All tables are in [`results/161/lost_ways.txt`](../results/161/lost_ways.txt), which [`results/161/lost_ways.py`](../results/161/lost_ways.py) writes.

The operation that last cut the row off. A row that was born unreached counts under the operation that cut off the rows it chose.

| Seed | Lost rows (row and checkpoint) | `consolidate()`: list refill | `consolidate()`: new entry | Insert: a reverse link replaces an entry | Insert: new entry | Of all lost rows, born unreached |
|---|---|---|---|---|---|---|
| 1 | 29,535 | 64.1% | 32.8% | 0.0% | 3.0% | 38.8% |
| 2 | 25,014 | 58.8% | 14.6% | 26.5% | 0.0% | 64.8% |
| 3 | 23,042 | 59.8% | 40.2% | 0.1% | 0.0% | 42.2% |

What the rebuild has: the first edge of its shortest path to a lost row from the rows that the live graph reaches.

| Seed | Lost rows whose missing edge was never made | Missing edges (per checkpoint) | Of them between clusters | Rows of the newer end's cluster when it arrived, live graph (median) | The same in the rebuild (median) | Edges where the rebuild had under 200 / the live graph had |
|---|---|---|---|---|---|---|
| 1 | 99.97% | 2,060 | 95.1% | 1,088 | 86 | 96.2% / 0.0% |
| 2 | 99.99% | 2,688 | 95.6% | 1,057 | 90 | 96.0% / 0.0% |
| 3 | 99.98% | 2,600 | 78.7% | 1,095 | 110 | 79.2% / 0.0% |

Searches, with `k` 10 and `efSearch` 100: each row's own vector, and the 100 queries of each checkpoint.

| Seed | Own-vector search finds: reached rows | Lost rows | The same rows in the rebuild | Lost rows that layer 0 can reach from where their search starts it | Query neighbors returned: lost rows / reached rows | The same by the rebuild |
|---|---|---|---|---|---|---|
| 1 | 99.2% | 98.4% | 99.9% | 99.1% | 97.7% / 97.5% | 97.6% / 97.9% |
| 2 | 99.2% | 98.5% | 99.9% | 99.0% | 97.4% / 97.3% | 97.7% / 97.8% |
| 3 | 99.2% | 98.5% | 99.9% | 99.1% | 96.8% / 96.9% | 97.4% / 97.8% |

What was observed:

- Operation: the list refill of `consolidate()` cut off 58.8 to 64.1% of the lost rows, so by the registered rule it is the main cause. That holds with born rows counted under the cut that they joined; with born rows as their own kind (38.8 to 64.8%), no operation has more than half. The refill is judged from the old entry, also when that row is deleted, and the new entry after it.
- Few calls do the damage: 104 to 111 calls in a run cut any row off, calls that cut 100 rows or more made 96.7 to 98.0% of all cuts, and the largest cut 8,318 rows. In each of the 30 inserts (all seeds) that cut rows off by dropping one edge, the target kept another incoming edge, from a row that the walk does not reach, so `protect()`, which counts any incoming edge, did not act.
- The last incoming edge: only 1.0 to 1.2% of the lost rows are listed by no live row. Of those, 63.0 to 64.9% lost their last live listing when the listing row was deleted, and 32.9 to 35.3% in the refill. All others are still listed, by rows that are lost too.
- Node numbers: no list held a removed row after a `consolidate()`, no number was reachable when it was used again, and the in-degree counts equalled the lists at every checkpoint.
- Against the rebuild: for 99.97 to 99.99% of the lost rows the missing edge had never been in the live graph, mostly because the older end was not among the candidates of the newer one when it arrived (99.8 to 99.9% of the rows). The rebuild made these edges while the newer end's cluster was small (median 86 to 110 rows, and `efConstruction` is 200); in the live graph that cluster held a median of 1,057 to 1,095 rows then. My inference: once a cluster has more rows than a search returns, an insert is no longer offered a row of another cluster. This count, from every reached row, was added after a first run on commit `d6164ec`. The registered count, along the path from the rebuild's entry, has no such edge for 45.0 to 69.2% of the rows, whose path starts in a lost part, so it shows "never made" for 30.8 to 55.0% of all lost rows (99.96 to 99.98% of those with an edge) and alone does not meet the rule.
- Embedding space and age: 92.8 to 99.8% of the lost rows are in clusters that are lost at 99% or more, as [before](#why-rows-lose-all-ways-in). In the clusters lost in part (0.2 to 7.2% of the lost rows) the share of lost rows among the 10 nearest neighbors was 0.5%, 0.0%, 79.2% for lost rows and 0.0%, 0.1%, 0.9% for reached ones (seeds 1, 2, 3), which does not meet the rule with every seed. Lost rows are not older or younger: the median age is 1.05 to 1.12 times that of reached rows.
- Searches: a search with its own vector finds 98.4 to 98.5% of the lost rows, and layer 0 can reach 99.0 to 99.1% of them from the node that the upper layers hand over. Of the searches that fail, 57.4 to 66.1% start layer 0 where the row cannot be reached, so by the rule they fail at an upper layer, and for 75.6 to 87.9% of those no row of an upper layer reaches it.
- Recall: 14.6 to 18.6% of the true neighbors of the checkpoint queries were lost rows. The live graph returned 96.8 to 97.7% of them and 96.9 to 97.5% of the reached ones; the rebuild returned 97.4 to 97.7% and 97.8 to 97.9%. So the lost rows are not where the live graph's recall falls behind the rebuild.

These runs use generated data with 8 clusters, one writer, and searches without a filter, and nothing is timed. Two next ideas are on [the issue](https://github.com/humemai/tiervec/issues/161); the first is [S18](#s18-results), and the second has not run.

### S18 results

S18 failed with every seed. [The rule](https://github.com/humemai/tiervec/issues/161#issuecomment-7258486522) was posted before the first run: at every checkpoint of the [long churn](#the-long-churn), each ordered pair of different clusters (from, to) with a live row in `to` is searched with 25 queries of `from` (new rows drawn from a random stream of their own, the same at every checkpoint), `k` 10, `ef` 100, and a filter that allows only the live rows of `to`; a row belongs to the nearest of the 8 centres. Recall@10 counts the hits among the min(10, allowed) nearest allowed rows of an exact scan. An arm passes when, with every seed at every checkpoint, the mean recall of `graph-a10` is at least that of `rebuild` minus 0.01 and no search of `graph-a10` returns fewer than 10 hits while 10 or more allowed rows are live. A search counts as ending in a scan when it asks the filter at least once per live row.

Judged, on the library at [`dace03d`](https://github.com/humemai/tiervec/commit/dace03d), program at commit [`bd163b6`](https://github.com/humemai/tiervec/commit/bd163b6fc0b9744f1eded9da3c71623ec768fcdb), run [46281192590](https://github.com/humemai/tiervec/actions/runs/46281192590):

| Seed | Lowest recall difference, `graph-a10` minus `rebuild` (checkpoint) | Checkpoints below -0.01, of 16 | Searches with fewer than 10 hits while 10 or more rows are allowed: `graph-a10` / `rebuild` | Checkpoints with such a `graph-a10` search | Holds |
|---|---|---|---|---|---|
| 1 | -0.8049 (7) | 14 | 6,705 of 21,700 / 0 of 21,700 | 9 | no |
| 2 | -0.8791 (15) | 14 | 5,513 of 21,700 / 0 of 21,700 | 9 | no |
| 3 | -0.6886 (15) | 14 | 5,899 of 21,700 / 0 of 21,700 | 12 | no |

| Seed | recall@10: `graph-a10` / `rebuild` | Share ending in a scan | Empty answers | Fewer than min(10, allowed) hits | Worst pair difference |
|---|---|---|---|---|---|
| 1 | 0.6438 / 0.9582 | 0.468 / 0.700 | 6,102 / 0 | 6,705 / 0 | -1.0000 |
| 2 | 0.6965 / 0.9596 | 0.505 / 0.716 | 5,088 / 0 | 5,513 / 0 | -1.0000 |
| 3 | 0.6807 / 0.9584 | 0.506 / 0.712 | 5,536 / 0 | 5,899 / 0 | -1.0000 |

Not judged, the same on the library with the fix of [#220](https://github.com/humemai/tiervec/issues/220) ([#221](https://github.com/humemai/tiervec/pull/221), commit `a0bc4c5`), program at commit [`8c0eee6`](https://github.com/humemai/tiervec/commit/8c0eee602c9506d3081f1e06bf9423dd7a9c486b), run [46281245213](https://github.com/humemai/tiervec/actions/runs/46281245213):

| Seed | Lowest recall difference, `graph-a10` minus `rebuild` (checkpoint) | Checkpoints below -0.01, of 16 | Searches with fewer than 10 hits while 10 or more rows are allowed: `graph-a10` / `rebuild` | Checkpoints with such a `graph-a10` search | Holds |
|---|---|---|---|---|---|
| 1 | -0.0270 (4) | 7 | 0 of 21,700 / 0 of 21,700 | 0 | no |
| 2 | -0.0275 (7) | 7 | 0 of 21,700 / 0 of 21,700 | 0 | no |
| 3 | -0.0194 (7) | 6 | 0 of 21,700 / 0 of 21,700 | 0 | no |

| Seed | recall@10: `graph-a10` / `rebuild` | Share ending in a scan | Empty answers | Fewer than min(10, allowed) hits | Worst pair difference |
|---|---|---|---|---|---|
| 1 | 0.9527 / 0.9582 | 0.777 / 0.700 | 0 / 0 | 0 / 0 | -0.9600 |
| 2 | 0.9505 / 0.9596 | 0.760 / 0.716 | 0 / 0 | 0 / 0 | -0.3520 |
| 3 | 0.9525 / 0.9584 | 0.777 / 0.712 | 0 / 0 | 0 / 0 | -0.3000 |

What was observed:

- Before the fix, recall@10 over all searches was 0.6438 to 0.6965 for `graph-a10` and 0.9582 to 0.9596 for `rebuild`. `rebuild` never returned fewer than 10 hits where 10 rows were allowed.
- With the fix, no search of either arm returned fewer than min(10, allowed) hits. The recall bound was still missed at 6 to 7 of 16 checkpoints, with a largest gap of 0.0194 to 0.0275 by seed; over all searches recall@10 was 0.9505 to 0.9527 against 0.9582 to 0.9596.
- A scan is exact, so what is left comes from walks that end with their own 10 hits, which the fix does not look at. I did not trace why they miss nearer allowed rows. By [the proposal](https://github.com/humemai/tiervec/issues/161#issuecomment-7258365123), a fail means that a repair is needed.

No run had a replay violation or a hit that the filter does not allow. The data is generated, the runs are on shared x86-64 GitHub runners with JDK 25 (vector lanes in the result files), and nothing is timed. The program is not in the library; it is in [`s18-bd163b6.patch`](../results/screen/s18-bd163b6.patch), and the same program on `a0bc4c5` is in [`s18-8c0eee6.patch`](../results/screen/s18-8c0eee6.patch). All checkpoints are in [`results/161/s18.txt`](../results/161/s18.txt), which [`results/161/s18.py`](../results/161/s18.py) writes from the folders of the two runs.

### Segments against one graph: results

By the [rule](#when-segments-lose-on-a-shape), segments lose on no shape that it judges, so it sends no shape to a timed run. These are screen results on generated data: nothing is timed, and no default changes.

The runs are on commit `86d0138` ([#187](https://github.com/humemai/tiervec/pull/187)), once per seed ([46135169572](https://github.com/humemai/tiervec/actions/runs/46135169572) with seed 1, [46135171683](https://github.com/humemai/tiervec/actions/runs/46135171683) with seed 2, [46135174329](https://github.com/humemai/tiervec/actions/runs/46135174329) with seed 3), all on runners with 16 vector lanes, and none has a failing violation. `tier` built no graph on `p20` and `p200` (`rowsBuiltPerRowWritten` 0.000 with every seed), so the rule judges neither; their numbers are in the summaries of the runs. It judges `p2000` and `a10k`.

The cells of the first table say with how many of the three seeds a condition holds.

| Shape | Challenger | No failing violation | No short search | `recallChurnMean` at most 0.005 below `tier` | `distancesPerSearch` at most that of `tier` | `distancesPerRowWritten` below that of `tier` | Segments lose to it |
|---|---|---|---|---|---|---|---|
| `p2000` | `graph-a10` | 3 of 3 | 3 of 3 | 3 of 3 | 3 of 3 | 0 of 3 | no |
| `p2000` | `graph-a12` | 3 of 3 | 3 of 3 | 3 of 3 | 3 of 3 | 0 of 3 | no |
| `p2000` | `jvector` | 3 of 3 | 3 of 3 | 0 of 3 | 3 of 3 | 0 of 3 | no |
| `p2000` | `jvector-a10` | 3 of 3 | 3 of 3 | 0 of 3 | 3 of 3 | 0 of 3 | no |
| `p2000` | `lucene` | 3 of 3 | 3 of 3 | 3 of 3 | 3 of 3 | 0 of 3 | no |
| `p2000` | `lucene-int8` | 3 of 3 | 3 of 3 | 3 of 3 | 3 of 3 | 0 of 3 | no |
| `a10k` | `graph-a10` | 3 of 3 | 3 of 3 | 0 of 3 | 3 of 3 | 0 of 3 | no |
| `a10k` | `graph-a12` | 3 of 3 | 3 of 3 | 0 of 3 | 3 of 3 | 0 of 3 | no |
| `a10k` | `jvector` | 3 of 3 | 3 of 3 | 0 of 3 | 3 of 3 | 0 of 3 | no |
| `a10k` | `jvector-a10` | 3 of 3 | 3 of 3 | 0 of 3 | 3 of 3 | 3 of 3 | no |
| `a10k` | `lucene` | 3 of 3 | 3 of 3 | 0 of 3 | 3 of 3 | 0 of 3 | no |
| `a10k` | `lucene-int8` | 3 of 3 | 3 of 3 | 0 of 3 | 3 of 3 | 0 of 3 | no |

| Shape | Challenger | Seed | Failing violations (0) | Short searches (0) | `recallChurnMean`, challenger / `tier` | Difference (needs -0.005 or more) | `distancesPerSearch`, challenger / `tier` | Ratio (at most 1) | `distancesPerRowWritten`, challenger / `tier` | Ratio (below 1) |
|---|---|---|---|---|---|---|---|---|---|---|
| `p2000` | `graph-a10` | 1 | 0 (holds) | 0 (holds) | 0.9994 / 0.9999 | -0.0005 (holds) | 444.9 / 1559.1 | 0.285 (holds) | 2864.7 / 1388.6 | 2.063 (fails) |
| `p2000` | `graph-a10` | 2 | 0 (holds) | 0 (holds) | 0.9994 / 0.9999 | -0.0005 (holds) | 448.6 / 1567.3 | 0.286 (holds) | 2863.4 / 1379.5 | 2.076 (fails) |
| `p2000` | `graph-a10` | 3 | 0 (holds) | 0 (holds) | 0.9997 / 1.0000 | -0.0003 (holds) | 444.8 / 1570.2 | 0.283 (holds) | 2858.8 / 1390.0 | 2.057 (fails) |
| `p2000` | `graph-a12` | 1 | 0 (holds) | 0 (holds) | 0.9998 / 0.9999 | -0.0001 (holds) | 442.2 / 1559.1 | 0.284 (holds) | 10294.9 / 1388.6 | 7.414 (fails) |
| `p2000` | `graph-a12` | 2 | 0 (holds) | 0 (holds) | 0.9999 / 0.9999 | +0.0000 (holds) | 444.9 / 1567.3 | 0.284 (holds) | 10340.2 / 1379.5 | 7.496 (fails) |
| `p2000` | `graph-a12` | 3 | 0 (holds) | 0 (holds) | 0.9999 / 1.0000 | -0.0001 (holds) | 440.3 / 1570.2 | 0.280 (holds) | 10332.0 / 1390.0 | 7.433 (fails) |
| `p2000` | `jvector` | 1 | 0 (holds) | 0 (holds) | 0.9845 / 0.9999 | -0.0154 (fails) | 409.2 / 1559.1 | 0.262 (holds) | 5747.9 / 1388.6 | 4.139 (fails) |
| `p2000` | `jvector` | 2 | 0 (holds) | 0 (holds) | 0.9904 / 0.9999 | -0.0095 (fails) | 411.5 / 1567.3 | 0.263 (holds) | 5781.8 / 1379.5 | 4.191 (fails) |
| `p2000` | `jvector` | 3 | 0 (holds) | 0 (holds) | 0.9842 / 1.0000 | -0.0158 (fails) | 409.6 / 1570.2 | 0.261 (holds) | 5766.3 / 1390.0 | 4.148 (fails) |
| `p2000` | `jvector-a10` | 1 | 0 (holds) | 0 (holds) | 0.9844 / 0.9999 | -0.0155 (fails) | 409.4 / 1559.1 | 0.263 (holds) | 1423.0 / 1388.6 | 1.025 (fails) |
| `p2000` | `jvector-a10` | 2 | 0 (holds) | 0 (holds) | 0.9896 / 0.9999 | -0.0103 (fails) | 411.0 / 1567.3 | 0.262 (holds) | 1427.2 / 1379.5 | 1.035 (fails) |
| `p2000` | `jvector-a10` | 3 | 0 (holds) | 0 (holds) | 0.9836 / 1.0000 | -0.0164 (fails) | 408.2 / 1570.2 | 0.260 (holds) | 1425.4 / 1390.0 | 1.025 (fails) |
| `p2000` | `lucene` | 1 | 0 (holds) | 0 (holds) | 0.9999 / 0.9999 | +0.0000 (holds) | 763.7 / 1559.1 | 0.490 (holds) | 5793.7 / 1388.6 | 4.172 (fails) |
| `p2000` | `lucene` | 2 | 0 (holds) | 0 (holds) | 0.9999 / 0.9999 | +0.0000 (holds) | 751.9 / 1567.3 | 0.480 (holds) | 5806.2 / 1379.5 | 4.209 (fails) |
| `p2000` | `lucene` | 3 | 0 (holds) | 0 (holds) | 0.9999 / 1.0000 | -0.0001 (holds) | 759.2 / 1570.2 | 0.484 (holds) | 5780.2 / 1390.0 | 4.158 (fails) |
| `p2000` | `lucene-int8` | 1 | 0 (holds) | 0 (holds) | 1.0000 / 0.9999 | +0.0001 (holds) | 819.6 / 1559.1 | 0.526 (holds) | 5922.4 / 1388.6 | 4.265 (fails) |
| `p2000` | `lucene-int8` | 2 | 0 (holds) | 0 (holds) | 0.9999 / 0.9999 | +0.0000 (holds) | 842.2 / 1567.3 | 0.537 (holds) | 5908.0 / 1379.5 | 4.283 (fails) |
| `p2000` | `lucene-int8` | 3 | 0 (holds) | 0 (holds) | 1.0000 / 1.0000 | +0.0000 (holds) | 834.3 / 1570.2 | 0.531 (holds) | 5835.5 / 1390.0 | 4.198 (fails) |
| `a10k` | `graph-a10` | 1 | 0 (holds) | 0 (holds) | 0.9747 / 0.9991 | -0.0244 (fails) | 1218.4 / 5326.5 | 0.229 (holds) | 5256.9 / 3131.0 | 1.679 (fails) |
| `a10k` | `graph-a10` | 2 | 0 (holds) | 0 (holds) | 0.9741 / 0.9993 | -0.0252 (fails) | 1228.9 / 5313.4 | 0.231 (holds) | 5214.7 / 3152.5 | 1.654 (fails) |
| `a10k` | `graph-a10` | 3 | 0 (holds) | 0 (holds) | 0.9733 / 0.9991 | -0.0258 (fails) | 1231.0 / 5472.9 | 0.225 (holds) | 5264.8 / 3153.2 | 1.670 (fails) |
| `a10k` | `graph-a12` | 1 | 0 (holds) | 0 (holds) | 0.9743 / 0.9991 | -0.0248 (fails) | 1261.1 / 5326.5 | 0.237 (holds) | 13228.3 / 3131.0 | 4.225 (fails) |
| `a10k` | `graph-a12` | 2 | 0 (holds) | 0 (holds) | 0.9771 / 0.9993 | -0.0222 (fails) | 1269.1 / 5313.4 | 0.239 (holds) | 13145.2 / 3152.5 | 4.170 (fails) |
| `a10k` | `graph-a12` | 3 | 0 (holds) | 0 (holds) | 0.9741 / 0.9991 | -0.0250 (fails) | 1271.8 / 5472.9 | 0.232 (holds) | 13238.5 / 3153.2 | 4.198 (fails) |
| `a10k` | `jvector` | 1 | 0 (holds) | 0 (holds) | 0.9748 / 0.9991 | -0.0243 (fails) | 1279.0 / 5326.5 | 0.240 (holds) | 6728.0 / 3131.0 | 2.149 (fails) |
| `a10k` | `jvector` | 2 | 0 (holds) | 0 (holds) | 0.9806 / 0.9993 | -0.0187 (fails) | 1284.9 / 5313.4 | 0.242 (holds) | 6725.5 / 3152.5 | 2.133 (fails) |
| `a10k` | `jvector` | 3 | 0 (holds) | 0 (holds) | 0.9725 / 0.9991 | -0.0266 (fails) | 1290.8 / 5472.9 | 0.236 (holds) | 6742.1 / 3153.2 | 2.138 (fails) |
| `a10k` | `jvector-a10` | 1 | 0 (holds) | 0 (holds) | 0.9732 / 0.9991 | -0.0259 (fails) | 1247.9 / 5326.5 | 0.234 (holds) | 3006.1 / 3131.0 | 0.960 (holds) |
| `a10k` | `jvector-a10` | 2 | 0 (holds) | 0 (holds) | 0.9719 / 0.9993 | -0.0274 (fails) | 1255.8 / 5313.4 | 0.236 (holds) | 2995.8 / 3152.5 | 0.950 (holds) |
| `a10k` | `jvector-a10` | 3 | 0 (holds) | 0 (holds) | 0.9649 / 0.9991 | -0.0342 (fails) | 1255.6 / 5472.9 | 0.229 (holds) | 3018.7 / 3153.2 | 0.957 (holds) |
| `a10k` | `lucene` | 1 | 0 (holds) | 0 (holds) | 0.9926 / 0.9991 | -0.0065 (fails) | 1952.3 / 5326.5 | 0.367 (holds) | 9314.7 / 3131.0 | 2.975 (fails) |
| `a10k` | `lucene` | 2 | 0 (holds) | 0 (holds) | 0.9861 / 0.9993 | -0.0132 (fails) | 1922.8 / 5313.4 | 0.362 (holds) | 9264.6 / 3152.5 | 2.939 (fails) |
| `a10k` | `lucene` | 3 | 0 (holds) | 0 (holds) | 0.9872 / 0.9991 | -0.0119 (fails) | 1885.6 / 5472.9 | 0.345 (holds) | 9266.5 / 3153.2 | 2.939 (fails) |
| `a10k` | `lucene-int8` | 1 | 0 (holds) | 0 (holds) | 0.9933 / 0.9991 | -0.0058 (fails) | 2002.6 / 5326.5 | 0.376 (holds) | 9237.0 / 3131.0 | 2.950 (fails) |
| `a10k` | `lucene-int8` | 2 | 0 (holds) | 0 (holds) | 0.9903 / 0.9993 | -0.0090 (fails) | 2101.3 / 5313.4 | 0.395 (holds) | 9235.1 / 3152.5 | 2.929 (fails) |
| `a10k` | `lucene-int8` | 3 | 0 (holds) | 0 (holds) | 0.9907 / 0.9991 | -0.0084 (fails) | 2090.6 / 5472.9 | 0.382 (holds) | 9218.1 / 3153.2 | 2.923 (fails) |

- On `p2000`, `graph-a10`, `graph-a12`, `lucene`, and `lucene-int8` held the recall bound with every seed and computed 0.280 to 0.537 times the distances of `tier` per search, but 2.057 to 7.496 times per written row. `jvector` and `jvector-a10` missed the recall bound, 0.0095 to 0.0164 below `tier`, and computed 1.025 to 4.191 times the distances per written row. This shape probes every write, so the write cost of the Lucene arms includes one refresh per write.
- On `a10k`, every challenger missed the recall bound with every seed, 0.0058 to 0.0342 below `tier`, and computed 0.225 to 0.395 times the distances per search. Only `jvector-a10` computed fewer distances per written row than `tier` (0.950 to 0.960 times); the others computed 1.654 to 4.225 times as many.

This does not show that segments are better. Every challenger computed fewer distances per search than `tier` on both shapes, and the rule does not rank a trade between columns. A distance computation is not a time, and the arms ran at fixed settings, not at matched recall.

### S19 results

The counting run is [46287299837](https://github.com/humemai/tiervec/actions/runs/46287299837) on `b424063`, nine jobs (three data sets, seeds 1, 2, and 3), all green, with no hit that a filter rejects and no short answer. Its files are in [`results/screen/46287299837`](../results/screen/46287299837). The timed runs are 18 runs on one laptop on 2026-11-30 under [the rules posted before them](https://github.com/humemai/tiervec/issues/12#issuecomment-7259373683), none of them invalid. All tables are in [`results/12/analysis.txt`](../results/12/analysis.txt), which [`results/12/analyze.py`](../results/12/analyze.py) writes.

- The walk met the recall bound written before the study: recall@10 was at least 0.9868 in all 198 cells with every seed (bound 0.95).
- Where the walk ends in a scan for every search, it first computes 5,056 to 5,100 distances (its budget) and throws them away.
- At shares up to 0.02, scanning from the start had a p50 2.4 to 62.7 times lower than the shipped search, in every data set, size, and kind of filter.
- Scanning first at every share is wrong: in the worst cell it was 19.5 times slower than the walk (dbpedia-1536, 100,000 rows, positive filter, share 0.5).
- A filter with a count of at most `ef` led to a scan alone in all 135 cells and seeds that have such a count.

The table below was added to the analysis after the runs, as a summary of the registered measures. T0 is the smallest candidate share of the six.

| Data | Rows | Candidate T, all filters | Candidate T, random only | Walk p50 over scan first p50 at shares up to T0 | Lowest share of walks that end in a scan there | Smallest break-even cost of one filter call |
|---|---|---|---|---|---|---|
| sift-128 | 10,000 | 0.1 | 0.3 | 9.0 to 25.8 | 0.00 | 38 ns |
| sift-128 | 100,000 | 0.02 | 0.1 | 2.4 to 4.7 | 0.73 | 32 ns |
| dbpedia-768 | 10,000 | 0.2 | 0.3 | 17.5 to 41.9 | 0.99 | none (scan first asks no more often) |
| dbpedia-768 | 100,000 | 0.05 | 0.2 | 2.9 to 8.3 | 0.93 | 395 ns |
| dbpedia-1536 | 10,000 | 0.2 | 0.3 | 19.3 to 62.7 | 0.98 | none (scan first asks no more often) |
| dbpedia-1536 | 100,000 | 0.05 | 0.2 | 3.1 to 10.8 | 0.97 | 7,223 ns |

Scan first asks the filter about every row. In the least favorable cell up to 0.02 it stays ahead only while one filter call costs less than about 32 ns. The timed arm scans at every share (`filterScanBelow` 1). A threshold such as 0.02 decides from a sample of 256 rows and was not timed itself. These runs use one sealed graph of at most 100,000 vectors, not a tier, and a filter that is a lookup in an array. No default, threshold, or API changes.

### S20 and S21 results

S20 and S21 passed the [1-bit code screen](#the-1-bit-code-screen): `rabitq` and `rabitq-bound` held all six bars on both data sets with every seed, 144 of 144 checks. The bars are those of commit `9c02f90`, written before the first run, and are unchanged. The library is unchanged, and has no such code.

The run is on commit `9c02f90` ([#243](https://github.com/humemai/tiervec/pull/243)), [46319515881](https://github.com/humemai/tiervec/actions/runs/46319515881), one job per data set and seed, on runners with 16 vector lanes, and with 8 for `dbpedia768` with seed 2. The copy of the walk returned the hits of the library in all 36,000 compared searches. Every figure below is the lowest to the highest of the three seeds.

| Bar | `rabitq`, `dbpedia768` | `rabitq`, `dbpedia1536` | `rabitq-bound`, `dbpedia768` | `rabitq-bound`, `dbpedia1536` | Bound |
|---|---|---|---|---|---|
| 1. first `ef` with recall 0.99 | 200 | 200 | 200 to 280 | 200 | an `ef` of the grid |
| 2. bytes per row over `sq8` | 0.288 | 0.255 | 0.288 | 0.255 | at most 0.5 |
| 3. fp32 rows over `sq8`, at 0.95 / 0.99 | 1.17 to 1.27 / 1.14 to 1.25 | 0.99 to 1.11 / 1.07 to 1.08 | 0.88 to 0.95 / 0.35 to 0.37 | 0.56 to 0.65 / 0.19 to 0.21 | at most 3 |
| 4. fp32 rows over `fp32`, at 0.95 / 0.99 | 0.053 to 0.057 / 0.066 to 0.074 | 0.046 to 0.050 / 0.063 to 0.065 | 0.040 to 0.042 / 0.020 to 0.021 | 0.026 to 0.029 / 0.011 to 0.013 | at most 0.25 |
| 5. code distances over `sq8`, at 0.95 / 0.99 | 1.15 to 1.22 / 1.14 to 1.22 | 1.01 to 1.09 / 1.07 to 1.08 | 1.16 to 1.23 / 1.31 to 1.58 | 1.03 to 1.11 / 1.26 to 1.29 | at most 3 |
| 6. lowest recall change with a centroid from a part, `-a` / `-one` | -0.0002 / -0.0060 | -0.0027 / -0.0008 | -0.0019 / -0.0057 | -0.0025 / -0.0006 | at least -0.01 |

All variants, on all queries. Bytes are per row of one segment with its vectors mapped; the figures at 0.95 and 0.99 are at matched recall@10.

| `dbpedia768` | Bytes per row | `ef` at 0.95 / 0.99 | fp32 rows read at 0.95 | at 0.99 | Distances on codes at 0.95 | at 0.99 |
|---|---|---|---|---|---|---|
| `fp32` | 136 | 40 to 60 / 140 | 902 to 972 | 2,227 to 2,332 | - | - |
| `sq8` | 916 | 60 / 140 | 40 to 44 | 128 to 138 | 906 to 971 | 2,194 to 2,332 |
| `ham` | 232 | 100 / 280 | 81 to 85 | 247 to 256 | 1,631 to 1,687 | 4,004 to 4,133 |
| `ham-a` | 232 | 100 / 280 | 80 to 84 | 245 to 263 | 1,618 to 1,686 | 3,986 to 4,240 |
| `ham-one` | 232 | 140 / 400 to 560 | 105 to 120 | 325 to 496 | 2,052 to 2,269 | 5,206 to 7,374 |
| `rabitq` | 263 | 60 / 200 | 50 to 53 | 146 to 172 | 1,088 to 1,136 | 2,493 to 2,846 |
| `rabitq-a` | 263 | 60 / 200 | 49 to 52 | 151 to 162 | 1,064 to 1,112 | 2,564 to 2,710 |
| `rabitq-one` | 263 | 60 / 200 | 52 to 54 | 149 to 184 | 1,116 to 1,143 | 2,544 to 3,022 |
| `rabitq-bound` | 263 | 60 / 200 to 280 | 38 to 39 | 47 to 48 | 1,102 to 1,150 | 2,974 to 3,676 |
| `rabitq-bound-a` | 263 | 60 / 200 to 280 | 37 to 39 | 47 to 48 | 1,076 to 1,126 | 3,017 to 3,623 |
| `rabitq-bound-one` | 263 | 60 / 200 to 280 | 41 to 42 | 52 to 57 | 1,127 to 1,150 | 2,999 to 3,768 |
| `norot` | 240 | 60 / 200 | 51 to 53 | 148 to 158 | 1,092 to 1,128 | 2,517 to 2,668 |

| `dbpedia1536` | Bytes per row | `ef` at 0.95 / 0.99 | fp32 rows read at 0.95 | at 0.99 | Distances on codes at 0.95 | at 0.99 |
|---|---|---|---|---|---|---|
| `fp32` | 136 | 60 / 140 to 200 | 930 to 1,030 | 2,287 to 2,532 | - | - |
| `sq8` | 1,684 | 60 / 140 to 200 | 42 to 48 | 136 to 153 | 932 to 1,030 | 2,309 to 2,532 |
| `ham` | 328 | 60 / 200 | 56 to 58 | 166 to 188 | 1,192 to 1,227 | 2,798 to 3,108 |
| `ham-a` | 328 | 60 to 80 / 200 | 57 to 60 | 183 to 193 | 1,211 to 1,263 | 3,040 to 3,180 |
| `ham-one` | 328 | 80 / 280 | 63 to 71 | 202 to 257 | 1,335 to 1,451 | 3,371 to 4,105 |
| `rabitq` | 430 | 60 / 200 | 46 to 48 | 147 to 165 | 1,009 to 1,038 | 2,484 to 2,730 |
| `rabitq-a` | 430 | 60 / 200 | 45 to 48 | 158 to 162 | 983 to 1,039 | 2,634 to 2,696 |
| `rabitq-one` | 430 | 60 / 200 | 46 to 47 | 142 to 158 | 1,016 to 1,027 | 2,426 to 2,637 |
| `rabitq-bound` | 430 | 60 / 200 | 27 | 29 | 1,032 to 1,066 | 2,982 to 3,196 |
| `rabitq-bound-a` | 430 | 60 / 200 to 280 | 27 | 29 | 1,005 to 1,060 | 3,028 to 3,402 |
| `rabitq-bound-one` | 430 | 60 / 200 | 29 to 30 | 31 to 34 | 1,036 to 1,041 | 2,853 to 3,160 |
| `norot` | 336 | 60 / 200 | 46 to 50 | 150 to 160 | 1,007 to 1,075 | 2,545 to 2,670 |

Parameters from a part of the data, on the queries outside that part:

| Variant against the same with parameters from all rows | Queries | Lowest change of recall over all `ef`, `dbpedia768` | `dbpedia1536` | Lowest at `ef` 100 or more, `dbpedia768` | `dbpedia1536` |
|---|---|---|---|---|---|
| `ham-a` | `outsideA` | -0.0108 | -0.0132 | -0.0038 | -0.0040 |
| `ham-one` | `outsideOne` | -0.0403 | -0.0271 | -0.0199 | -0.0087 |
| `rabitq-a` | `outsideA` | -0.0025 | -0.0119 | -0.0012 | -0.0009 |
| `rabitq-one` | `outsideOne` | -0.0205 | -0.0228 | -0.0026 | -0.0008 |
| `rabitq-bound-a` | `outsideA` | -0.0029 | -0.0119 | -0.0029 | -0.0012 |
| `rabitq-bound-one` | `outsideOne` | -0.0205 | -0.0228 | -0.0023 | -0.0012 |

- On these embeddings and at matched recall, `rabitq` computed 1.01 to 1.22 times the code distances of `sq8` and read 0.99 to 1.27 times its fp32 rows, at 0.26 to 0.29 times the bytes per row of the segment.
- `ham`, the sign bits that `quant=BINARY` uses today, read 1.86 to 1.93 times the fp32 rows of `sq8` at 0.99 on `dbpedia768` and 1.20 to 1.30 times on `dbpedia1536`. With its thresholds taken from 512 rows of one cluster it read 2.54 to 3.60 times on `dbpedia768`, and its mean recall at `ef` 100 there fell from 0.9618 to 0.9431.
- A centroid from 512 rows of one cluster cost `rabitq` at most 0.0026 of recall at `ef` 100 or more, and up to 0.0228 at narrower beams.
- `norot`, without the rotation, read 1.04 to 1.26 times the fp32 rows of `sq8` at 0.95 and 0.99, close to `rabitq`, and holds fewer bytes because it stores no matrix. This says something about these embeddings only: the error bound of RaBitQ rests on the rotation.
- `rabitq-bound` read 0.19 to 0.37 times the fp32 rows of `sq8` at 0.99. Part of that gap comes from the control: the library rescores all `ef` results of an SQ8 walk, and a partial rescoring of SQ8 was not tried. The bound also skips some true neighbors: at `ef` 3200 its mean recall is 0.9969 and 0.9975, where `rabitq` reaches 0.9999 and 1.0000.
- The bytes of `rabitq` include a dense rotation matrix of 2.4 MB or 9.4 MB shared by 100,000 rows. They do not include the id maps and the tail of a tier.
- Not measured: time, resident memory, a SIMD kernel for the codes, a query reduced to a few bits as fast kernels do, any other embedding set (1-bit codes are known to be weak on the 128 dimensions of [#73](https://github.com/humemai/tiervec/issues/73)), a shift to another model or domain (the parts here are clusters of one set), updates, deletes, filters, and a tier of several segments.

### S22 results

S22 failed. `graph-a10-out` held bars 1, 2, and 3 with every seed and missed bar 4: a filtered search computed 1.186 to 1.222 times the distances of `graph-a10`, above the bound of 1.1. [The rule](https://github.com/humemai/tiervec/issues/161#issuecomment-7264050996) was posted before the runs and is unchanged. The code is not in the library.

The filtered queries ran as [46322903539](https://github.com/humemai/tiervec/actions/runs/46322903539) on commit [`43958f0`](https://github.com/humemai/tiervec/commit/43958f08bf06189cec957f0bd4124cf444e6e913), and the long churn as [46320426251](https://github.com/humemai/tiervec/actions/runs/46320426251), [46320429151](https://github.com/humemai/tiervec/actions/runs/46320429151), [46320432031](https://github.com/humemai/tiervec/actions/runs/46320432031) (seeds 1, 2, and 3) on [`8320a1a`](https://github.com/humemai/tiervec/commit/8320a1a03048367ee984f2b2c521c3be83ed0752). The two commits differ in one file, the smoke check. The first filtered run, [46320423442](https://github.com/humemai/tiervec/actions/runs/46320423442) on `8320a1a`, stopped in that check before the screen started: it asked for an extra entry on nearly every row also with 1 draw, where the rule gives none to a row whose drawn row is already a neighbor ([note](https://github.com/humemai/tiervec/issues/161#issuecomment-7264402936)).

| Bar | `graph-a10-out`, seeds 1 / 2 / 3 | Bound | Holds |
|---|---|---|---|
| 1. Lowest filtered recall@10 difference to `rebuild` at any checkpoint | +0.0078 / +0.0094 / +0.0064 | at least -0.01 | yes |
| 1. Searches with fewer than 10 hits | 0 / 0 / 0 | 0 | yes |
| 2. `recallChurnMean` minus that of `rebuild` | -0.0010 / -0.0027 / -0.0040 | at least -0.005 | yes |
| 2. `recallFinal` minus that of `rebuild` | +0.0000 / +0.0020 / -0.0040 | at least -0.01 | yes |
| 2. Most unreached rows at any checkpoint | 0 / 0 / 0 | at most 10 | yes |
| 3. Distances per row written, times `graph-a10` | 0.864 / 0.898 / 0.933 | at most 1.25 | yes |
| 4. Distances per filtered search, times `graph-a10` | 1.222 / 1.186 / 1.218 | at most 1.1 | **no** |

| Over seeds 1 to 3 | `graph-a10` | `graph-a10-out` (judged) | `graph-a10-out1` (reported) | `rebuild` |
|---|---|---|---|---|
| Filtered recall@10 | 0.9506 to 0.9527 | 0.9700 to 0.9721 | 0.9778 to 0.9793 | 0.9582 to 0.9596 |
| Share of filtered searches that end in a scan | 0.760 to 0.777 | 0.801 to 0.816 | 0.873 to 0.885 | 0.700 to 0.716 |
| Distances per filtered search | 4,797 to 4,962 | 5,859 to 5,901 | 6,084 to 6,113 | 5,503 to 5,552 |
| `recallChurnMean` | 0.9700 to 0.9772 | 0.9753 to 0.9789 | 0.9752 to 0.9777 | 0.9793 to 0.9800 |
| Distances per unfiltered search | 1,212 to 1,217 | 1,281 to 1,287 | 1,333 to 1,341 | 1,110 to 1,116 |
| Distances per row written | 6,544 to 7,094 | 6,106 to 6,143 | 6,245 to 6,283 | 2,411 to 2,427\* |
| Bytes held per row | 4,065 to 4,066 | 4,078 to 4,079 | 4,078 to 4,079 | 3,374 to 3,375 |
| Most unreached rows at any checkpoint | 6,836 to 8,523 | 0 | 0 | 0 to 2 |
| Share of edges between clusters, checkpoint 15 | 0.0001 to 0.0008 | 0.0178 to 0.0188 | 0.0408 to 0.0414 | 0.0142 to 0.0153 |

\* `rebuild` builds a graph at each checkpoint only, so its write figure is not that of a live graph.

What was observed:

- No row of `graph-a10-out` was unreached at any checkpoint with any seed; `graph-a10` had 6,836 to 8,523 unreached rows at its worst checkpoint.
- More of its filtered searches ended in a scan than with `graph-a10` (0.801 to 0.816 against 0.760 to 0.777). A scan is exact, so part of its recall can come from that; I did not separate it from what the walks gained, and I did not trace why more walks end in a scan.
- Against `rebuild` instead of `graph-a10`, its filtered searches computed 1.060 to 1.065 times the distances. The posted bar is against `graph-a10`, and it stays.
- With 1 draw (reported only), filtered recall and the scan share were higher still, and so were the distances per filtered search.

Before the screen, [S18](#s18-results) ran again on `main` at `6c1fa22` with its program on commit [`a72bf23`](https://github.com/humemai/tiervec/commit/a72bf23d950a2f7a517f57fce8abca93453c33ae), run [46319046959](https://github.com/humemai/tiervec/actions/runs/46319046959). It failed as on the fix of [#220](https://github.com/humemai/tiervec/issues/220): the worst checkpoint of `graph-a10` was 0.0194 to 0.0275 below `rebuild`. With the switch off, `graph-a10` and `rebuild` of the S22 run match that rerun in 5,206 of 5,208 lines, and their long churn recall means and final recalls equal those of [S6](#s6-results) with every seed. The 2 lines that differ are of seed 1, which ran on runners with different vector widths.

The data is generated, the runs are on shared x86-64 GitHub runners with JDK 25, and nothing is timed. The programs and the switch are in [`s18-a72bf23.patch`](../results/screen/s18-a72bf23.patch), [`s22-8320a1a.patch`](../results/screen/s22-8320a1a.patch), and [`s22-43958f0.patch`](../results/screen/s22-43958f0.patch). All tables and checkpoints are in [`results/161/s22.txt`](../results/161/s22.txt), which [`results/161/s22.py`](../results/161/s22.py) writes from the folders of the runs.

### S23 results

S23 passed: `graph-a10-out` held all four bars in all 9 cells. [The rule](https://github.com/humemai/tiervec/issues/161#issuecomment-7265257219) was posted before the run, and bar 4 is the one that differs from [S22](#s22-results), which stays failed. The 27 jobs are in run [46328889160](https://github.com/humemai/tiervec/actions/runs/46328889160) on commit [`b41a860`](https://github.com/humemai/tiervec/commit/b41a8604fc61bbc6efd4b952481ec2f2e25ec8c4). The commit of the posted rule, `f352d10`, differs from it in one check of the program: the check that a walk asks the filter about fewer rows than are live failed in the smoke at 400 rows, where a walk reaches every row, and now applies only when the walk visited fewer nodes than there are rows. The data is a set of real embeddings, the runs are on shared x86-64 GitHub runners with JDK 25, nothing is timed, and the code is not in the library. Each row of the table is one size over the seeds 1 to 3 (the lowest value of a difference, the highest of a count, the range of a ratio), for `graph-a10-out` and in the last two columns for `graph-a10`; every cell is in the file named below.

| Rows | Bar 1: lowest filtered recall difference to `rebuild` at any checkpoint (at least -0.01) | Bar 1: searches with fewer than 10 hits | Bar 2: `recallChurnMean` difference (at least -0.005) | Bar 2: `recallFinal` difference (at least -0.01) | Bar 2: most unreached rows (at most 10) | Bar 3: distances per row written, times `graph-a10` (at most 1.25) | Bar 4: distances per filtered search, times `rebuild` (at most 1.1) | Not judged: the same, times `graph-a10` | `graph-a10`: lowest filtered recall difference | `graph-a10`: most unreached rows |
|---|---|---|---|---|---|---|---|---|---|---|
| 10000 | -0.0001 | 0 | -0.0006 to +0.0008 | +0.0010 to +0.0040 | 0 | 1.023 | 1.020 to 1.021 | 1.003 | -0.0001 | 0 |
| 30000 | -0.0001 | 0 | +0.0003 to +0.0010 | -0.0050 to +0.0030 | 0 | 1.028 | 1.014 | 1.002 to 1.003 | -0.0001 | 0 |
| 100000 | -0.0001 | 0 | -0.0001 to +0.0006 | -0.0010 to +0.0010 | 0 | 1.031 | 1.061 to 1.063 | 1.003 to 1.004 | -0.0003 | 0 |

All cells, the 21,700 filtered searches of each, and the checkpoints are in [`results/161/s23.txt`](../results/161/s23.txt), which [`results/161/s23.py`](../results/161/s23.py) writes from the folders of the run. The pool: 500,006 vectors, no duplicate, clusters of 43,985, 57,686, 29,376, 67,513, 131,203, 52,907, 56,898, and 60,438 vectors; k-means stopped after 87 rounds with no label changing. Over the cells, the local intrinsic dimension of the checkpoint queries is 30.6 to 35.0 and the relative contrast 1.212 to 1.334.

What was observed:

- `graph-a10` held bars 1 and 2 as well, in all 9 cells: no arm had an unreached row at any checkpoint, and the filtered recall of `graph-a10` was at most 0.0003 below that of `rebuild`. On this data the long churn does not cut rows off, so these runs do not show that the slot repairs anything. They show what it costs where nothing needs repair. By the S22 record the share of edges between clusters of `graph-a10` at checkpoint 15 was 0.0001 to 0.0008 on the generated data; here it is 0.2725 to 0.3691. I did not trace why the two differ; my guess is that clusters of real embeddings touch each other, so a walk and an insert find neighbors across them.
- Cost of the slot against `graph-a10`: 1.023 to 1.031 times the distances per row written, 1.002 to 1.004 times those per filtered search, and 13 to 14 more bytes held per row. Against `rebuild`, a filtered search computed 1.014 to 1.021 times the distances at 10,000 and 30,000 rows and 1.061 to 1.063 at 100,000 rows (bound 1.1).
- The 100,000-row figure is not the slot's. Its walks computed 6,036 distances per search on average, those of `graph-a10` 6,027, and those of `rebuild` 5,053; the scans computed 12,399, 12,337, and 12,309. By the code the budget is the larger of 50 `ef` and the node slots divided by 20, and a live graph also holds the slots of deleted rows that are not recycled yet; the walks that the budget stopped visited 5,982 nodes in the two live graphs and 5,008 in `rebuild`. That is my reading; the number of slots was not recorded.
- Over all cells, 0.906 to 0.978 of the filtered searches of each arm ended in a scan (S22: 0.700 to 0.816), and every one of those ended in `budget`: no walk of any arm ended `short` or `drained`. A scan is exact, so the filtered recall of 0.9996 to 1.0000 is mostly the scan's, and bar 1 says little on this data. My guess before the run, that the arm's extra scans are searches that `graph-a10` answered from a drained walk, was wrong, because no walk drained.
- Which searches the slot sends to a scan: the first table below lists the searches that `graph-a10` answered by a `full` walk, by how the arm ended them. Those that ended in `budget` with the slot (385 of 3,659, 230 of 1,855, and 268 of 2,225, by size) had all visited at least 0.9 of the budget in `graph-a10`, 4,924, 4,893, and 5,724 nodes on average, against 3,883, 3,671, and 3,936 for those that stayed `full`. No search went the other way. A walk that expands each node with one entry more visits more nodes, so those that were close to the budget cross it; that is my reading, not tested.

| Rows | End in `graph-a10-out` | Searches that end in `full` in `graph-a10` | Nodes that `graph-a10` visited, mean | Share that visited at least 0.9 of the budget |
|---|---|---|---|---|
| 10000 | `budget` | 385 | 4,924 | 1.000 |
| 10000 | `full` | 3,274 | 3,883 | 0.230 |
| 30000 | `budget` | 230 | 4,893 | 1.000 |
| 30000 | `full` | 1,625 | 3,671 | 0.159 |
| 100000 | `budget` | 268 | 5,724 | 1.000 |
| 100000 | `full` | 1,957 | 3,936 | 0.354 |

How the filtered walks ended, per size and arm, seeds pooled:

| Rows | Arm | End | Share of searches | Recall@10 of the answers | Nodes the walk visited, mean | Results the walk held at its end, mean | Distances per search, mean |
|---|---|---|---|---|---|---|---|
| 10000 | `graph-a10-out` | `budget` | 0.950 | 1.0000 | 5,006 | 100.0 | 6,349 |
| 10000 | `graph-a10-out` | `short` | 0.000 | - | - | - | - |
| 10000 | `graph-a10-out` | `drained` | 0.000 | - | - | - | - |
| 10000 | `graph-a10-out` | `full` | 0.050 | 0.9990 | 4,023 | 100.0 | 4,096 |
| 10000 | `graph-a10` | `budget` | 0.944 | 1.0000 | 5,006 | 99.9 | 6,347 |
| 10000 | `graph-a10` | `short` | 0.000 | - | - | - | - |
| 10000 | `graph-a10` | `drained` | 0.000 | - | - | - | - |
| 10000 | `graph-a10` | `full` | 0.056 | 0.9990 | 3,992 | 100.0 | 4,065 |
| 10000 | `rebuild` | `budget` | 0.907 | 1.0000 | 5,005 | 100.0 | 6,327 |
| 10000 | `rebuild` | `short` | 0.000 | - | - | - | - |
| 10000 | `rebuild` | `drained` | 0.000 | - | - | - | - |
| 10000 | `rebuild` | `full` | 0.093 | 0.9992 | 3,937 | 100.0 | 3,997 |
| 30000 | `graph-a10-out` | `budget` | 0.975 | 1.0000 | 5,008 | 97.3 | 8,926 |
| 30000 | `graph-a10-out` | `short` | 0.000 | - | - | - | - |
| 30000 | `graph-a10-out` | `drained` | 0.000 | - | - | - | - |
| 30000 | `graph-a10-out` | `full` | 0.025 | 0.9951 | 3,864 | 100.0 | 3,947 |
| 30000 | `graph-a10` | `budget` | 0.972 | 1.0000 | 5,008 | 96.2 | 8,923 |
| 30000 | `graph-a10` | `short` | 0.000 | - | - | - | - |
| 30000 | `graph-a10` | `drained` | 0.000 | - | - | - | - |
| 30000 | `graph-a10` | `full` | 0.028 | 0.9954 | 3,823 | 100.0 | 3,906 |
| 30000 | `rebuild` | `budget` | 0.955 | 1.0000 | 5,007 | 98.3 | 8,906 |
| 30000 | `rebuild` | `short` | 0.000 | - | - | - | - |
| 30000 | `rebuild` | `drained` | 0.000 | - | - | - | - |
| 30000 | `rebuild` | `full` | 0.045 | 0.9966 | 3,781 | 100.0 | 3,858 |
| 100000 | `graph-a10-out` | `budget` | 0.970 | 1.0000 | 5,982 | 92.6 | 18,873 |
| 100000 | `graph-a10-out` | `short` | 0.000 | - | - | - | - |
| 100000 | `graph-a10-out` | `drained` | 0.000 | - | - | - | - |
| 100000 | `graph-a10-out` | `full` | 0.030 | 0.9920 | 4,185 | 100.0 | 4,289 |
| 100000 | `graph-a10` | `budget` | 0.966 | 1.0000 | 5,982 | 89.0 | 18,864 |
| 100000 | `graph-a10` | `short` | 0.000 | - | - | - | - |
| 100000 | `graph-a10` | `drained` | 0.000 | - | - | - | - |
| 100000 | `graph-a10` | `full` | 0.034 | 0.9919 | 4,151 | 100.0 | 4,256 |
| 100000 | `rebuild` | `budget` | 0.964 | 1.0000 | 5,008 | 88.5 | 17,875 |
| 100000 | `rebuild` | `short` | 0.000 | - | - | - | - |
| 100000 | `rebuild` | `drained` | 0.000 | - | - | - | - |
| 100000 | `rebuild` | `full` | 0.036 | 0.9922 | 3,612 | 100.0 | 3,706 |

Not tested here: the insert merge (`MergeMode.INSERT`) and the tier, `alpha` above 1, other embedding models and dimensions (only the first 768 of 1536 coordinates of one model), data with fewer or more than 8 clusters, and any timing. At 100,000 rows each vector of the set was taken about three times over the run, as new rows. The arms of a cell ran on runners with 8 or 16 vector lanes, so a count can differ in a few lines between arms of one cell, as it did in S22 (not checked). No default and no public API changes, and the slot is not merged.

### S24 results

S24 passed where it ran: on the real embeddings every judged arm held the bars of its original screen in every cell that finished, and no arm or control had an unreached row at any checkpoint. [The rule](https://github.com/humemai/tiervec/issues/161#issuecomment-7269442247) was posted before the run. The 46 jobs that finished are in run [46358308296](https://github.com/humemai/tiervec/actions/runs/46358308296), on commit `9f86d83` ([patch](../results/screen/s24-9f86d83.patch)). Two jobs did not finish: `tier-m1` on the churn of S2 at 100,000 rows with seeds 2 and 3 reached the 355 minute job limit (seed 1 took 316 minutes), so S2 is not judged at 100,000 rows. Nothing is timed, and no default or public API changes: `alpha` stays 1.0 and `INSERT` stays off.

The long churn, one row per arm and size over the seeds:

| Screen | Arm / control | Rows | `recallChurnMean` minus control (at least -0.005) | `recallFinal` minus control (at least -0.01) | Most unreached rows (at most 10) | Most lost rows (#256), arm | Distances per row written, times control | Bar |
|---|---|---|---|---|---|---|---|---|
| S6 | `graph-a10` / `rebuild` | 10,000 | -0.0006 to +0.0006 | +0.0010 to +0.0040 | 0 | 0 | 2.314 to 2.319 | holds |
| S6 | `graph-a10` / `rebuild` | 30,000 | +0.0000 to +0.0009 | -0.0040 to +0.0030 | 0 | 0 | 2.027 to 2.029 | holds |
| S6 | `graph-a10` / `rebuild` | 100,000 | -0.0004 to +0.0006 | -0.0010 to +0.0010 | 0 | 0 to 1 | 1.878 to 1.879 | holds |
| S6 | `tier-m1-insert` / `tier-m1` | 10,000 | -0.0010 to -0.0004 | -0.0020 to +0.0000 | 0 | 0 | 0.500 to 0.501 | holds |
| S6 | `tier-m1-insert` / `tier-m1` | 30,000 | -0.0001 to +0.0008 | -0.0020 to +0.0010 | 0 | 0 to 1 | 0.200 to 0.201 | holds |
| S6 | `tier-m1-insert` / `rebuild` | 100,000 | +0.0000 to +0.0005 (not judged) | -0.0020 to +0.0030 (not judged) | 0 | 1 | 3.369 to 3.372 | holds |
| S9 and S17 | `graph-a12` / `rebuild` | 10,000 | -0.0001 to +0.0013 | +0.0010 to +0.0050 | 0 | 0 to 1 | 4.563 to 4.576 | holds |
| S9 and S17 | `graph-a12` / `rebuild` | 30,000 | +0.0002 to +0.0008 | -0.0030 to +0.0010 | 0 | 0 | 3.841 to 3.843 | holds |
| S9 and S17 | `graph-a12` / `rebuild` | 100,000 | -0.0003 to +0.0015 | +0.0000 to +0.0020 | 0 | 1 to 2 | 3.490 to 3.493 | holds |
| S17 | `tier-m1-insert-a12` / `tier-m1` | 10,000 | -0.0009 to +0.0000 | -0.0010 to +0.0010 | 0 | 0 | 1.021 to 1.023 | holds |
| S17 | `tier-m1-insert-a12` / `tier-m1` | 30,000 | +0.0007 to +0.0010 | -0.0060 to +0.0020 | 0 | 0 | 0.419 | holds |
| S17 | `tier-m1-insert-a12` / `rebuild` | 100,000 | +0.0000 to +0.0024 (not judged) | -0.0040 to +0.0010 (not judged) | 0 | 0 to 1 | 6.898 to 6.901 | holds |

The churn of S2:

| Rows | Seeds that ran | `recallChurnMean` minus `tier-m1` (at least -0.005) | `distancesPerRowWritten` times `tier-m1` (at most 0.7) | Most unreached rows | Bar |
|---|---|---|---|---|---|
| 10,000 | 1, 2, 3 | -0.0008 to +0.0005 | 0.496 to 0.497 | 0 | holds |
| 30,000 | 1, 2, 3 | -0.0006 to +0.0007 | 0.200 to 0.201 | 0 | holds |
| 100,000 | 1 | +0.0003 | 0.069 | 0 | seed 1 holds; seeds 2 and 3 not run, so not judged |

All cells, every arm, and the checks against S23 are in [`results/161/s24.txt`](../results/161/s24.txt), which [`results/161/s24.py`](../results/161/s24.py) writes from the folders of the run.

What was observed:

- The runbooks are those of S23 (equal SHA-256 in all 9 cells), and `graph-a10` and `rebuild` repeat the `recallChurnMean`, `recallFinal`, and unreached rows of S23 in all 9 cells, so the port to the agent-memory benchmark changed nothing.
- No arm and no control had an unreached row at any checkpoint, and at most 2 live rows were not found by a search with their own vector. On the generated data the same arms had 6,836 to 9,213 unreached rows at their worst checkpoint ([S6](#s6-results), [S9](#s9-results), [S5 and S17](#s5-and-s17-results)).
- At the last checkpoint of the long churn the share of edges between clusters was 0.2725 to 0.3691 for `graph-a10`, 0.2807 to 0.3818 for `graph-a12`, 0.2807 to 0.3664 for `tier-m1-insert`, and 0.2870 to 0.4104 for `rebuild` (generated data: 0.0001 to 0.0008 for `graph-a10`, 0.0142 to 0.0153 for `rebuild`).
- The write cost of `tier-m1`, which rebuilds its one segment at every merge, grows with the rows: the insert merge took 0.500 to 0.501 of its distances per row written at 10,000 rows, 0.200 to 0.201 at 30,000, and 0.069 on the churn of S2 at 100,000. `graph-a12` took 1.86 to 1.97 times the distances per row written of `graph-a10`, less at larger sizes (S9 on generated data: 2.46 to 2.68).

Not tested here: timing, other embedding models, other cluster counts, the repaired arms of S17, `tier-m1` on the long churn at 100,000 rows, and the screens on generated data other than these four. Whether the generated data should stay the reference of the screens is [#270](https://github.com/humemai/tiervec/issues/270).

### S26 results

The [size-threshold screen](#the-size-threshold-screen), runs [46384064542](https://github.com/humemai/tiervec/actions/runs/46384064542) (`p200`, `p2000`) and [46404204516](https://github.com/humemai/tiervec/actions/runs/46404204516) (`a10k`) on `6424495`, files in [results/275](../results/275/README.md). Rule 1 held on `p2000` and `a10k` with every seed on both data: today's defaults on a writer of 3 rows a minute seal by age only, in segments of about 5 rows, and build 13.6 to 14.1 times the rows per written row of the same tier without the seal by age at 2,000 rows and 37.4 to 38.4 times at 10,000. Rules 2 and 3 found no candidate: no other age, `smallLimit`, or `tailLimit` passed its bars on every shape, seed, and data. Recall was not the issue anywhere (`recallChurnMean` 0.9961 or more in every cell).

Range over seeds 1 to 3. Seals and merges per collection.

| shape, data | variant | seals by age | rows per age seal | rows built per row written | distances per search | segments per search | recallChurnMean |
|---|---|---|---|---|---|---|---|
| p2000, generated | `exact` | - | - | 0.0 | 2,000 | - | 1.0000 |
| p2000, generated | `d-a60` | 1,491 to 1,520 | 5.3 to 5.4 | 18.9 to 19.3 | 1,917 to 1,924 | 7.79 to 8.00 | 1.0000 |
| p2000, generated | `d-a0` | 0 | - | 1.4 | 1,559 to 1,570 | 0.95 to 0.96 | 0.9999 to 1.0000 |
| p2000, generated | `d-a600` | 290 to 294 | 27.2 to 27.5 | 5.1 | 2,007 to 2,022 | 7.55 to 7.74 | 1.0000 |
| p2000, generated | `d-a3600` | 60 | 131.6 to 132.3 | 3.5 | 2,017 to 2,051 | 7.00 to 7.16 | 1.0000 |
| p2000, real | `exact` | - | - | 0.0 | 2,000 | - | 1.0000 |
| p2000, real | `d-a60` | 1,469 to 1,483 | 5.4 | 18.7 to 18.8 | 2,096 to 2,103 | 7.83 to 7.90 | 1.0000 |
| p2000, real | `d-a0` | 0 | - | 1.4 | 1,919 to 1,926 | 0.88 to 0.97 | 0.9999 to 1.0000 |
| p2000, real | `d-a600` | 287 to 290 | 27.6 to 27.8 | 5.0 to 5.1 | 2,234 to 2,247 | 7.59 to 7.69 | 0.9999 to 1.0000 |
| p2000, real | `d-a3600` | 60 | 131.7 to 132.7 | 3.5 | 2,287 to 2,303 | 7.03 to 7.15 | 1.0000 |
| a10k, generated | `exact` | - | - | 0.0 | 10,000 | - | 1.0000 |
| a10k, generated | `d-a60` | 8,197 to 8,388 | 4.8 to 4.9 | 99.8 to 102.5 | 3,043 to 3,088 | 8.67 to 8.70 | 0.9999 to 1.0000 |
| a10k, generated | `d-a0` | 0 | - | 2.7 | 5,313 to 5,473 | 6.99 to 7.08 | 0.9991 to 0.9993 |
| a10k, generated | `d-a600` | 1,546 to 1,551 | 25.8 to 25.9 | 20.9 | 3,100 to 3,161 | 8.62 to 8.66 | 0.9998 to 1.0000 |
| a10k, generated | `d-a3600` | 319 to 321 | 124.6 to 125.3 | 5.5 | 3,663 to 3,812 | 8.15 to 8.28 | 0.9998 to 1.0000 |
| a10k, real | `exact` | - | - | 0.0 | 10,000 | - | 1.0000 |
| a10k, real | `d-a60` | 8,241 to 8,263 | 4.8 to 4.9 | 100.5 to 100.8 | 6,480 to 6,508 | 8.78 to 8.83 | 0.9997 to 0.9999 |
| a10k, real | `d-a0` | 0 | - | 2.6 to 2.7 | 8,044 to 8,197 | 6.96 to 7.07 | 0.9997 to 0.9999 |
| a10k, real | `d-a600` | 1,539 to 1,566 | 25.5 to 26.0 | 20.8 to 21.2 | 6,576 to 6,617 | 8.69 to 8.76 | 0.9999 to 1.0000 |
| a10k, real | `d-a3600` | 318 to 319 | 125.1 to 125.6 | 5.5 | 7,139 to 7,222 | 8.14 to 8.47 | 0.9997 to 0.9999 |

How to read it: with the seal by age, the tail stays at a few rows and nearly every row of a search is in a graph, so at 10,000 rows a search computes fewer distances (0.56 to 0.81 times those without the seal by age); at 2,000 rows it computes more (1.09 to 1.23 times). The cost is in the writes: a seal every minute or so, and a merge that rewrites the small segments every few seals (about 1,450 rows per merge at 10,000 rows, [analysis](../results/275/analysis.txt)). At 200 rows no default variant built a graph; with `smallLimit` 100 and the seal by age the graphs computed more distances than the scan. The bug is [#297](https://github.com/humemai/tiervec/issues/297).

S26 ran on the generated data and on the real pool of S23, as [the rule of #270](https://github.com/humemai/tiervec/issues/270#issuecomment-7284245156) asks, and both gave the same verdict. The share of graph edges between clusters at the last checkpoint was 0.0352 to 0.2097 on the generated data at 10,000 rows and 0.2486 to 0.5564 on the pool ([analysis](../results/275/analysis.txt)).

### S25 results

S25 failed. [The rule](https://github.com/humemai/tiervec/issues/161#issuecomment-7272589752) was posted before the runs. Bar 3 alone fails it: in every cell that finished, the in-place delete computed 1.510 to 2.214 times the write distances of `graph-a10` (bound 1.25). On generated data it also missed bars 1 and 2.

Runs: the smoke [46372427911](https://github.com/humemai/tiervec/actions/runs/46372427911); the first full run [46379551350](https://github.com/humemai/tiervec/actions/runs/46379551350) on `92ea8a6`, whose calibration and 7 jobs at 100,000 rows finished before it was cancelled because it held about 9 of the org's 20 CI job slots; and part 1 of the rest, [46440812026](https://github.com/humemai/tiervec/actions/runs/46440812026) on `7638f0a`, with all cells at 10,000 rows and 2 jobs at 100,000 rows, 4 jobs at a time. The second commit only adds the job that runs named cells and sets the scan-first plan to 0, as the first commit had it before #12 made 0.02 the default; the arm's code is the same. I did not run the other 15 jobs at 100,000 rows (about 40 job-hours), because bar 3 had already failed at that size in both cells whose arm and `graph-a10` had finished: 2.095 (generated, seed 1) and 1.549 (pool, seed 1). By the rule a cell that did not run is not passed. All tables are in [`results/161/s25.txt`](../results/161/s25.txt), which [`results/161/s25.py`](../results/161/s25.py) writes from the run folders in `results/screen/`; the code is in the patches `s25-92ea8a6.patch` and `s25-7638f0a.patch` there.

| Data, rows | Cells | 1. Lost share minus `rebuild`, worst checkpoint (at most +0.002) | 2. Filtered recall minus `rebuild`, worst checkpoint (at least -0.01) | 3. Write distances times `graph-a10` (at most 1.25) | 4. Distances per search times `rebuild`, filtered / unfiltered (at most 1.1) | 5. Against the control |
|---|---|---|---|---|---|---|
| generated, 10,000 | seeds 1 to 3 | +0.0068 to +0.0077 (fails) | -0.0292 to -0.0248 (fails) | 2.089 to 2.214 (fails) | 0.853 to 0.901 / 1.005 to 1.009 | holds |
| generated, 100,000 | seed 1 | +0.0658 (fails) | +0.0000 | 2.095 (fails) | 1.055 / 0.994 | holds |
| pool, 10,000 | seeds 1 to 3 | +0.0000 | -0.0001 to +0.0000 | 1.510 to 1.513 (fails) | 1.009 / 1.044 to 1.046 | holds |
| pool, 100,000 | seed 1, arm and `graph-a10` only | not run | not run | 1.549 (fails) | not run | not run |

The control is `graph-a10` with `consolidate()` when deleted rows pass 0.02 of the live ones. The calibration (seed 4, 10,000 rows) picked 0.02 for both data sets, at 0.906 (generated) and 1.073 (pool) times the arm's write distances.

What was observed:

- The search of the delete found 0.711 to 0.712 (generated, 10,000 rows), 0.436 (generated, 100,000 rows), and 0.819 to 0.820 (pool) of the lists that held the deleted row.
- On generated data at 10,000 rows the worst lost share was 0.0080 to 0.0088 with the in-place delete, 0.0148 to 0.0262 with `graph-a10`, 0.0101 to 0.0247 with the control, and 0.0036 to 0.0059 with `rebuild`. The delete lowered lost rows, but not to the level of the rebuild. Unreached rows on layer 0 hardly moved: 6,793 to 8,523 at the worst checkpoint, against 6,836 to 8,523 for `graph-a10`. At 100,000 generated rows it left 58,780 unreached, against 26,518.
- Bar 5 held in every judged cell, but the control did not hold bars 1 and 2 either, so neither way of spending the distances repaired the generated data. In two cells the control's write distances were outside 0.8 to 1.25 times the arm's: 0.790 (generated, 10,000 rows, seed 3) and 0.648 (generated, 100,000 rows).
- An unfiltered search computed 0.869 to 0.925 times the distances of `graph-a10` in every judged cell. I did not trace why.
- On the pool every arm held bars 1 and 2, as `graph-a10` did in S23, so there was nothing there to repair.
- On generated data at 100,000 rows every arm, `rebuild` included, lost 0.229 of the rows searched for at its worst checkpoint and had a `recallChurnMean` of 0.712 to 0.732. At that size the generated set is too hard at `ef` 100 for bars 1 and 2 to tell the arms apart (inferred).
- Check of the port: on generated data at 10,000 rows the runbook SHA-256 of each seed is the one of S22 (`fe44f195f0e6`, `4a95eaa58908`, `8be6237aa630`), and `graph-a10` had the `recallChurnMean` of S22 (0.9772, 0.9750, 0.9700).

Not tested: the paper's `alpha` 1.2, the paper's removal of the deleted point at once (here it stays a tombstone that walks pass through until `consolidate()`), DiskANN's own code, and any timing. The arm is not in the library, and no default or public API changed.

### S27 results

The [seal-insert screen](#the-seal-insert-screen), runs [46472852467](https://github.com/humemai/tiervec/actions/runs/46472852467) (generated data) and [46472857732](https://github.com/humemai/tiervec/actions/runs/46472857732) (the real pool) on the research commit `7133f85` ([patch](../results/screen/s297-7133f85.patch)), files in [results/297](../results/297/README.md). Option A failed: bars 1, 3, and 4 held in all 12 cells, and bar 2 held on `p2000` and was missed on `a10k` with every seed on both data. `d-a60` and `d-a0` repeat the figures of S26 in every cell. Nothing is timed, and no default or public API changes.

| shape | `i-a60`: rows built, times `d-a60` | times `d-a0` | distances per search, times `d-a60` | times `d-a0` | `recallChurnMean` minus `d-a60` | rows copied per row written |
|---|---|---|---|---|---|---|
| `p2000` | 0.100 to 0.104 | 1.390 to 1.416 | 0.472 to 0.821 | 0.581 to 0.898 | -0.0003 to -0.0001 | 193.9 to 202.9 |
| `a10k` | 0.024 to 0.026 | 0.936 to 0.978 | 1.165 to 1.423 | 0.761 to 0.958 | -0.0013 to +0.0003 | 232.8 to 252.8 |

What was observed: option A takes the same seals by age as `d-a60` (about 5 rows each) and puts nearly all of them into the newest segment, so a collection merges 8 to 52 times instead of 491 to 2,794 times, and the graph work per written row is that of a tier without the seal by age. At 2,000 rows a search then meets about 2 segments instead of about 8 and computes fewer distances. At 10,000 rows it meets 7.0 to 7.4 segments instead of 8.7 to 8.8, and computes more distances than `d-a60`, though fewer than `d-a0`. Inferred, not measured: today's merges fold the segments into a few large ones and leave several segments of a few rows, each of which costs a search only a few distances, while option A leaves several segments of up to `tailLimit` rows that each get a full beam. Each seal by age of option A copies the graph of the newest segment, 194 to 253 rows per written row; a copy is not a built row, and its time is not measured. The fast writer (`fast-i-a60` against `fast-a60`, not judged) built 0.353 to 0.647 times the rows and computed 0.296 to 1.034 times the distances, with `recallChurnMean` from 0.0008 below to 0.0004 above. All tables, cell by cell, are in [`results/297/analysis.txt`](../results/297/analysis.txt), which [`results/297/report.py`](../results/297/report.py) writes.

### S28 results

The [seal-fold screen](#the-seal-fold-screen), run [46488369045](https://github.com/humemai/tiervec/actions/runs/46488369045) on both data, on the research commit `d24d2b9` ([patch](../results/screen/s28-d24d2b9.patch)), files in [results/297](../results/297/README.md). Both arms failed, on bar 3 alone. Bars 1, 2, and 4 held in all 12 cells for both, and bar 3 held on `p2000`; it was missed by `i-r25-a60` in the 3 cells of `a10k` on the generated data, and by `i-r10-a60` in those 3 and on `a10k` on the pool with seed 1. Nothing is timed, and no default or public API changes.

| shape | variant | rows built, times `d-a60` (bar 1: at most 0.25) | times `d-a0` (at most 2) | distances per search, times `d-a60` (bar 2: at most 1.05) | `recallChurnMean` minus `d-a60` (bar 3: at least -0.005) | cells that hold |
|---|---|---|---|---|---|---|
| `p2000` | `i-a60` | 0.100 to 0.104 | 1.390 to 1.416 | 0.472 to 0.821 | -0.0003 to -0.0001 | 6 of 6 |
| `a10k` | `i-a60` | 0.024 to 0.026 | 0.936 to 0.978 | 1.165 to 1.423 | -0.0013 to 0.0003 | 0 of 6 (bar 2) |
| `p2000` | `i-r25-a60` | 0.072 to 0.078 | 1.010 to 1.077 | 0.265 to 0.641 | -0.0010 to -0.0003 | 6 of 6 |
| `a10k` | `i-r25-a60` | 0.018 to 0.019 | 0.706 to 0.719 | 0.368 to 0.595 | -0.0234 to -0.0018 | 3 of 6 (bar 3) |
| `p2000` | `i-r10-a60` | 0.068 to 0.072 | 0.952 to 1.005 | 0.223 to 0.573 | -0.0010 to -0.0005 | 6 of 6 |
| `a10k` | `i-r10-a60` | 0.019 | 0.722 to 0.736 | 0.317 to 0.492 | -0.0266 to -0.0032 | 2 of 6 (bar 3) |

What was observed: the fold changes the layout as intended. At 10,000 rows a search meets 2.00 segments with both arms on both data, against 7.16 to 7.35 (generated) and 7.02 to 7.39 (pool) with option A alone and 8.72 to 8.74 and 8.80 to 8.82 today, and computes 0.368 to 0.595 (`i-r25-a60`) and 0.317 to 0.492 (`i-r10-a60`) times the distances of `d-a60`. The rows built per row written stay below those of `d-a0` at 10,000 rows (0.706 to 0.719 and 0.722 to 0.736 times). The cost is in the graph: on the generated data at 10,000 rows `recallChurnMean` is 0.9765 to 0.9800 and 0.9734 to 0.9786, against 0.9999 to 1.0000 for `d-a60` (-0.0234 to -0.0199 and -0.0266 to -0.0213), and the share of graph edges between clusters at the last checkpoint is 0.0014 to 0.0015 and 0.0005 to 0.0008, against 0.2055 to 0.2097 for `d-a60`, 0.0352 to 0.0367 for `d-a0`, and 0.0709 to 0.0815 for option A alone. A collection of `a10k` had 21 (`i-r25-a60`) and 49 (`i-r10-a60`) merges into the largest, which `mergeMode=INSERT` builds from a copy of its graph unless more than `deadFraction` of it is hidden. On the pool the share stayed at 0.3319 to 0.3329 and 0.3550 to 0.3608, and `recallChurnMean` moved by -0.0049 to -0.0018 and -0.0052 to -0.0032 against `d-a60`. Inferred, not measured: many insert merges into one graph leave almost no edges between the clusters of the generated data, so a search misses rows in other clusters; the note on `MergeMode` already says that the graph of repeated insert merges is not the graph a rebuild makes ([#16](https://github.com/humemai/tiervec/issues/16)).

Check of the port: `d-a60` and `i-a60` repeat S27 in every column of `results.tsv` in all 12 cells, and `d-a0` in 11; in the twelfth (`a10k`, generated, seed 3) `distancesPerSearch` is 5472.9 against 5473.0. The `COUNTERS` lines differ from S27 only in `searchCalls` and `segmentsSearched`, so the segments per search moved slightly between the runs; the seals, merges, and rows are the same. All tables, cell by cell, are in [`results/297/s28.txt`](../results/297/s28.txt), which [`results/297/s28.py`](../results/297/s28.py) writes.

### S29 results

S29 failed. [The rule](https://github.com/humemai/tiervec/issues/283#issuecomment-7288873675) was posted before the runs: [46495528488](https://github.com/humemai/tiervec/actions/runs/46495528488) (1,000,000 generated rows) and [46491977591](https://github.com/humemai/tiervec/actions/runs/46491977591) (100,000 DBpedia rows) on the research commit `b8a6eae` ([patch](../results/screen/s29-b8a6eae.patch)), each with `tier-rebuild`, `tier-insert`, and `tier-insert-prune`, one run per arm. All tables and the method are in [results/283](../results/283/README.md#screen-s29-a-repair-that-prunes-like-an-insert), which `results/283/report.py` writes. Nothing is timed, and no default or public API changes.

| Shape | 1. Mean lost, 6 to 10 (at most the bound) | 2. Largest recall drop below `INSERT` (at most 0.005) | 3. Merge work, times `INSERT` (at most 1.25) | 4. Distances per search, times `INSERT` (at most 1.1) | 5. Files | Verdict |
|---|---|---|---|---|---|---|
| 1M generated | 429.2 (bound 108.8) (fails) | 0.1402 (fails) | 0.483 | 0.652 | `status=OK`, unreached 0, bad 0 | not passed |
| DBpedia 100k | 143.8 (bound 73.0) (fails) | 0.0922 (fails) | 0.532 | 0.763 | `status=OK`, unreached 0, bad 0 | not passed |

What the repair of the tombstones did on layer 0 over the 10 merges:

| Shape | Merge | Lists rewritten, 10 merges | Live entries before, per list | Candidates per list | Entries kept per list | Rows the orphan pass linked |
|---|---|---|---|---|---|---|
| 1M generated | `INSERT` | 7,836,490 | 23.06 | 128.03 | 31.86 | 1,149 |
| 1M generated | `INSERT`, pruning repair | 7,256,362 | 13.90 | 48.59 | 12.78 | 1,504 |
| DBpedia 100k | `INSERT` | 793,597 | 24.03 | 134.41 | 31.98 | 2 |
| DBpedia 100k | `INSERT`, pruning repair | 775,811 | 17.89 | 74.74 | 17.93 | 3 |

What was observed: each `INSERT` merge rewrites the layer-0 lists of 0.784 and 0.794 of the live rows and fills them to about 32, which measures what step 1 of #283 inferred. The pruning repair keeps 12.78 and 17.93 entries per list, the mean degree falls below that of `REBUILD`, and the self searches lose more rows than with either control. The controls repeat step 1 of #283 (mean degree within 0.0046, merge work within 0.03%).

### S30 results

S30 failed. [The rule](https://github.com/humemai/tiervec/issues/283#issuecomment-7291288938) was posted before the runs: [46513541772](https://github.com/humemai/tiervec/actions/runs/46513541772) (1,000,000 generated rows) and [46508851532](https://github.com/humemai/tiervec/actions/runs/46508851532) (100,000 DBpedia rows) on the research commit `c2a2bb7` ([patch](../results/screen/s30-c2a2bb7.patch)), each with `tier-rebuild`, `tier-insert`, and `tier-insert-keep`, one run per arm. All tables and the method are in [results/283](../results/283/README.md#screen-s30-a-repair-that-keeps-the-length-of-each-list), which `results/283/report.py` writes. Nothing is timed, and no default or public API changes.

| Shape | 1. Mean lost, 6 to 10 (at most the bound) | 2. Largest recall drop below `INSERT` (at most 0.005) | 3. Merge work, times `INSERT` (at most 1.25) | 4. Distances per search, times `INSERT` (at most 1.1) | 5. Files | Verdict |
|---|---|---|---|---|---|---|
| 1M generated | 332.6 (bound 111.5) (fails) | 0.1001 (fails) | 0.567 | 0.711 | `status=OK`, unreached 0, bad 0 | not passed |
| DBpedia 100k | 203.6 (bound 68.2) (fails) | 0.0737 (fails) | 0.561 | 0.768 | `status=OK`, unreached 0, bad 0 | not passed |

Mean layer-0 degree at each checkpoint (0 is the base build):

| Shape | Merge | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1M generated | `REBUILD` | 20.81 | 20.81 | 20.82 | 20.82 | 20.81 | 20.81 | 20.81 | 20.81 | 20.82 | 20.81 | 20.80 |
| 1M generated | `INSERT` | 20.81 | 26.82 | 26.87 | 26.59 | 26.43 | 26.36 | 26.32 | 26.31 | 26.31 | 26.31 | 26.31 |
| 1M generated | `INSERT`, length-keeping repair | 20.81 | 19.44 | 18.35 | 17.50 | 16.81 | 16.27 | 15.83 | 15.49 | 15.21 | 14.99 | 14.81 |
| DBpedia 100k | `REBUILD` | 24.72 | 24.73 | 24.74 | 24.74 | 24.73 | 24.74 | 24.71 | 24.72 | 24.73 | 24.72 | 24.73 |
| DBpedia 100k | `INSERT` | 24.72 | 28.64 | 28.68 | 28.65 | 28.63 | 28.61 | 28.61 | 28.60 | 28.59 | 28.59 | 28.59 |
| DBpedia 100k | `INSERT`, length-keeping repair | 24.73 | 23.17 | 21.94 | 20.92 | 20.10 | 19.46 | 18.95 | 18.55 | 18.22 | 17.97 | 17.74 |

What the repair of the tombstones did on layer 0 over the 10 merges:

| Shape | Merge | Lists rewritten, 10 merges | Live entries before, per list | Candidates per list | Entries kept per list | Rows the orphan pass linked | Length before the merge, per list |
|---|---|---|---|---|---|---|---|
| 1M generated | `INSERT` | 7,836,259 | 23.06 | 128.02 | 31.86 | 1,146 | - |
| 1M generated | `INSERT`, length-keeping repair | 7,559,641 | 16.37 | 66.95 | 17.49 | 2,820 | 17.49 |
| DBpedia 100k | `INSERT` | 793,611 | 24.03 | 134.40 | 31.98 | 1 | - |
| DBpedia 100k | `INSERT`, length-keeping repair | 783,046 | 19.19 | 84.98 | 20.52 | 2 | 20.52 |

What was observed: the lists the repair rewrote ended at their length from before the merge unless they had fewer candidates, yet the mean degree fell at every merge and stayed below that of `REBUILD`, and the self searches lost more rows than with either control. The controls repeat S29 (mean degree within 0.0019, merge work within 0.06%). With S29 this ends the repair screens of #283: today's repair raises the degree, and both repairs that hold it down lower it below that of a build and lose more rows.

### S31 results

S31 failed. [The rule](https://github.com/humemai/tiervec/issues/318#issuecomment-7301140156) was posted before the runs: [46581050812](https://github.com/humemai/tiervec/actions/runs/46581050812) (1,000,000 generated rows) and [46578747271](https://github.com/humemai/tiervec/actions/runs/46578747271) (100,000 DBpedia rows) on the research commit `229e9ce` ([patch](../results/screen/s31-229e9ce.patch)), each with `tier-rebuild`, `tier-insert`, `tier-insert-patch`, and `tier-insert-patch-near`, one run per arm. Bar 2 is judged against `REBUILD` minus 0.005 ([the answer on #318](https://github.com/humemai/tiervec/issues/318#issuecomment-7301038549)). All tables and the method are in [results/283](../results/283/README.md#screen-s31-of-318-a-repair-that-replaces-only-the-deleted-entries), which `results/283/report.py` writes. Nothing is timed, and no default or public API changes.

| Shape | 1. Mean lost, 6 to 10 (at most the bound) | 2. Mean recall@10, 6 to 10, minus `REBUILD` at `ef` 10 / 20 / 100 (at least -0.005) | 3. Merge work, times `INSERT` (at most 1.25) | 4. Distances per search, times `INSERT` (at most 1.1) | 5. Files | Verdict |
|---|---|---|---|---|---|---|
| 1M generated | 272.6 (bound 104.0) (fails) | -0.0498 / -0.0377 / -0.0079 (fails) | 0.482 | 0.942 | 4 of 4 files `status=OK`, unreached 0, bad 0 | not passed |
| DBpedia 100k | 191.8 (bound 66.8) (fails) | -0.0367 / -0.0261 / -0.0088 (fails) | 0.459 | 0.940 | 4 of 4 files `status=OK`, unreached 0, bad 0 | not passed |

What would kill the idea, as #318 states it:

| Condition (#318) | Read | Applies |
|---|---|---|
| The degree stays within 2.0 of `REBUILD` and bar 1 is still missed on both shapes | degree at 10 minus `REBUILD`: 1M generated -0.42, DBpedia 100k -0.50; bar 1: 1M generated missed, DBpedia 100k missed | yes |
| The degree drifts more than 2.0 from `REBUILD` by checkpoint 10 | 1M generated -0.42, DBpedia 100k -0.50 | no |
| `tier-insert-patch-near` does as well as `tier-insert-patch` (its mean lost, 6 to 10, at most that of `tier-insert-patch` on both shapes) | 1M generated 328.2 against 272.6, DBpedia 100k 172.4 against 191.8 | no |

The predictions of #318 that are not bars ("outside" marks a figure outside the predicted range):

| Shape | Merge | Mean degree at 10, minus `REBUILD` (within 2.0) | Older rows, lost rate / `REBUILD`, in-degree 9 to 16, 17 to 24, 25 to 32, 33 or more (at most 1.3 each) | Mean in-degree of the rows of the last merge, minus `REBUILD` (within 1.0) | Merge work, times `INSERT` (0.3 to 0.6) | Distances per search, times `INSERT` (below 1) and `REBUILD` (at most 1.05) |
|---|---|---|---|---|---|---|
| 1M generated | `INSERT`, patch repair | -0.42 | 2.17, 2.57, 4.24, 7.24 (outside) | -1.32 (outside) | 0.482 | 0.942 and 1.020 |
| 1M generated | `INSERT`, patch repair, nearest to the row | -0.20 | 2.72, 3.44, 4.78, 8.38 (outside) | -1.70 (outside) | 0.523 | 0.904 and 0.978 |
| DBpedia 100k | `INSERT`, patch repair | -0.50 | 2.91, 3.22, 3.42, 4.28 (outside) | -1.24 (outside) | 0.459 | 0.940 and 0.989 |
| DBpedia 100k | `INSERT`, patch repair, nearest to the row | -0.31 | 3.30, 2.79, 3.79, 3.56 (outside) | -1.70 (outside) | 0.503 | 0.915 and 0.963 |

What was observed: the repair replaced 0.9999 and 1.0000 of the deleted entries and kept the live ones, and the mean degree stayed near that of a build, yet the self searches lost more rows than with either control: 272.6 and 191.8 over checkpoints 6 to 10, against 136.6 and 83.0 for `INSERT` and 71.4 and 50.6 for `REBUILD`. At equal in-degree, older rows are lost 2.17 to 7.24 and 2.91 to 4.28 times as often as under `REBUILD` from 9 in-links up. The share of layer-0 edges whose reverse edge exists, a new counter, is 0.679 and 0.701 at checkpoint 10, against 0.559 and 0.658 for `INSERT` and 0.927 and 0.891 for `REBUILD`. The controls repeat S29 and S30 (mean degree within 0.0032 and 0.0035, merge work within 0.08% and 0.14%). By the first kill condition of #318, neither the degree nor choosing whole lists again explains the extra losses of `INSERT` merges, and the repair screens of the tombstones stop here.


### S32 results

S32 is parked. [The rule](#the-ivf-screen) was posted on [#404](https://github.com/humemai/tiervec/issues/404) before the runs: [48382826954](https://github.com/humemai/tiervec/actions/runs/48382826954) on commit `22a00ca148ecab8808a44d115e82bef274ce9867` of main, 36 jobs (data, seed, and a part of the variants), 12 cells and 4 arms, one replay of each variant. The first run, [48272612531](https://github.com/humemai/tiervec/actions/runs/48272612531), gave no result: the jobs hit the 6 hour limit, and only the three jobs of the real pool uploaded files, of `a10k` alone, which are kept in [results/screen/48272612531](../results/screen/48272612531/) and not used. This run is after the amendment on #404: the IVF arm includes the skew-trigger fix of [#515](https://github.com/humemai/tiervec/pull/515), and each job is split into six parts of the variants ([#517](https://github.com/humemai/tiervec/pull/517)). Nothing is timed, and no default or public API changes. The result files are in [results/screen/48382826954](../results/screen/48382826954/), `results/404/report.py` writes [analysis.txt](../results/404/analysis.txt), and the figures below are printed from it.

The verdict of the report is "parked: no arm holds bars 1 and 2 on every cell". No code passes, and neither second batch is admitted. Per arm, over the 6 cells of each data (recall difference at the budget of 1 time the segment distances per search of the graph at `ef` 100, `ivf` minus `hnsw`; lost rows are `lostShareMax` of `ivf` minus that of `hnsw`):

| Arm | Cells where bars 1 / 2 / 3 / 4 held | Data | Recall difference at budget 1 | Lost rows, IVF minus graph | Write distances, IVF / graph | Bytes per row, IVF / graph |
|---|---|---|---|---|---|---|
| fp32, overlap 1 | 0 / 12 / 0 / 0 of 12 | generated | -0.560 to -0.351 | -0.057 to -0.004 | 0.60 to 2.10 | 1.55 to 2.02 |
| fp32, overlap 1 | 0 / 12 / 0 / 0 of 12 | real | -0.177 to -0.073 | +0.000 to +0.000 | 0.04 to 0.08 | 1.45 to 1.61 |
| fp32, overlap 2 | 0 / 12 / 0 / 0 of 12 | generated | -0.612 to -0.439 | -0.057 to -0.004 | 0.16 to 0.62 | 2.61 to 3.25 |
| fp32, overlap 2 | 0 / 12 / 0 / 0 of 12 | real | -0.191 to -0.076 | +0.000 to +0.000 | 0.01 to 0.16 | 2.76 to 2.88 |
| sq8, overlap 1 | 0 / 12 / 0 / 0 of 12 | generated | -0.548 to -0.333 | -0.056 to -0.004 | 0.60 to 1.83 | 1.60 to 1.89 |
| sq8, overlap 1 | 0 / 12 / 0 / 0 of 12 | real | -0.172 to -0.071 | +0.000 to +0.000 | 0.04 to 0.08 | 1.47 to 1.64 |
| sq8, overlap 2 | 0 / 12 / 0 / 0 of 12 | generated | -0.596 to -0.412 | -0.056 to -0.004 | 0.12 to 0.66 | 2.65 to 3.29 |
| sq8, overlap 2 | 0 / 12 / 0 / 0 of 12 | real | -0.188 to -0.074 | +0.000 to +0.000 | 0.01 to 0.16 | 2.83 to 2.93 |

What was observed: bar 1 failed in every cell. The budget of 0.5 was a miss (below the cheapest point of the `ivf` sweep) in 18 of the 24 rows of cell and arm on the generated data and in none on the real pool. Bar 2 held in every cell because `IvfIndex` lost no more rows by their own vector than the graph: it lost fewer on the generated data and the same on the real pool. Bars 3 and 4 held in no cell; for bar 4 the bytes per row of `IvfIndex` were above 1.25 times those of the graph in every cell, and none was at most 0.8 times. What is inferred: at these sizes and this churn the lists of `IvfIndex` as shipped do not reach the recall of the graph at the same distances.

What is not claimed: nothing about time, so nothing about latency or throughput; nothing above 30,000 rows, so nothing about the 1M and 10M rows of the release gates; nothing about a tuned `IvfIndex` (its retrain triggers, `nlist`, and `rerankFactor` are as shipped, and only `overlap` and `nprobe` were set). A parked result says that `IvfIndex` as it is does not match the graph at these sizes and this churn, not that no partition index could. The issue stays open. It is revisited when the graph misses the memory or latency gates of [#321](https://github.com/humemai/tiervec/issues/321) at 10 million rows, or when `IvfIndex` changes how it assigns rows.

### S34 results

S34 passed. [The rule](#the-quantization-screens) was written before the runs. Run [49288555382](https://github.com/humemai/tiervec/actions/runs/49288555382) on commit `d617b063ef84aed21ad150205811d102bb15bcb0` (one job per data set and seed: `dbpedia768` and `dbpedia1536` at 100,000 rows, seeds 1, 2, and 3). It ran before the review fixes of [#567](https://github.com/humemai/tiervec/pull/567); of those, only the joint-miss outcome of bar 2 concerns this arm, and `sq8` reached both targets in every run, so no target was a joint miss and the verdict is the same under the clarified rule. The files are in [results/screen/49288555382](../results/screen/49288555382).

| Arm | Kind | Bar | Target | Value over the 6 runs | Runs where it holds |
|---|---|---|---|---|---|
| `sq8-f16` | static | 1 reach | 0.95 | ef 60 | 6 of 6 |
| `sq8-f16` | static | 2 code distances over sq8 | 0.95 | 1.0000 | 6 of 6 |
| `sq8-f16` | static | 1 reach | 0.99 | ef 140; ef 200 | 6 of 6 |
| `sq8-f16` | static | 2 code distances over sq8 | 0.99 | 1.0000 | 6 of 6 |
| `sq8-f16` | static | 3 largest recall difference to sq8 over the grid | - | 0.0000 | 6 of 6 |
| `sq8-f16` | static | 4 bytes of code and copy over sq8 | - | 0.6004 to 0.6008 | 6 of 6 |

What is not claimed: nothing about time; nothing above 100,000 rows; `sq8-bf16` is reported in `matched.tsv` and `curve.tsv` and judged by no bar.

### S35 results

S35 passed for the 4-bit codes with the fp32 rerank and is parked for the codes alone. [The rule](#the-quantization-screens) was written before the runs. Run [49291650460](https://github.com/humemai/tiervec/actions/runs/49291650460) on commit `76911583900bac1996151ee9716c853c2defdcf3` (the same data sets and seeds as S34; each job printed `distinctIds` equal to the 20% of the live ids in every round).

| Arm | Kind | Bar | Target | Value over the 6 runs | Runs where it holds |
|---|---|---|---|---|---|
| `q4` | static | 1 reach | 0.95 | ef 60 | 6 of 6 |
| `q4` | static | 2 code distances over sq8 | 0.95 | 0.9872 to 1.0081 | 6 of 6 |
| `q4` | static | 1 reach | 0.99 | ef 140; ef 200 | 6 of 6 |
| `q4` | static | 2 code distances over sq8 | 0.99 | 0.9996 to 1.0376 | 6 of 6 |
| `q4` | static | 3 code bytes over sq8 | - | 0.5013 to 0.5026 | 6 of 6 |
| `q4-only` | static | 1 reach | 0.95 | ef 80; ef 100; ef 140; ef 200 | 6 of 6 |
| `q4-only` | static | 2 code distances over sq8-only | 0.95 | 1.4900 to 3.0308 | 1 of 6 |
| `q4-only` | static | 1 reach | 0.99 | not reached | 0 of 6 |
| `q4-only` | static | 2 code distances over sq8-only | 0.99 | not reached | 0 of 6 |
| `q4-only` | static | 3 code bytes over sq8 | - | 0.5013 to 0.5026 | 6 of 6 |
| `q4-stale` | same | 4 reach after churn | 0.95 | ef 40; ef 80 | 6 of 6 |
| `q4-stale` | same | 5 code distances over sq8 after churn | 0.95 | 0.9766 to 1.0452 | 6 of 6 |
| `q4-stale` | same | 4 reach after churn | 0.99 | ef 160 | 6 of 6 |
| `q4-stale` | same | 5 code distances over sq8 after churn | 0.99 | 0.9808 to 1.0167 | 6 of 6 |
| `q4-stale-only` | same | 4 reach after churn | 0.95 | ef 80; ef 160; ef 320 | 6 of 6 |
| `q4-stale-only` | same | 5 code distances over sq8-only after churn | 0.95 | 1.4918 to 3.1463 | 1 of 6 |
| `q4-stale-only` | same | 4 reach after churn | 0.99 | not reached | 0 of 6 |
| `q4-stale-only` | same | 5 code distances over sq8-only after churn | 0.99 | not reached | 0 of 6 |
| `q4-refit` | same | 4 reach after churn | 0.95 | ef 40; ef 80 | 6 of 6 |
| `q4-refit` | same | 5 code distances over sq8 after churn | 0.95 | 0.9878 to 1.0171 | 6 of 6 |
| `q4-refit` | same | 4 reach after churn | 0.99 | ef 160 | 6 of 6 |
| `q4-refit` | same | 5 code distances over sq8 after churn | 0.99 | 0.9742 to 1.0110 | 6 of 6 |
| `q4-refit-only` | same | 4 reach after churn | 0.95 | ef 80; ef 160 | 6 of 6 |
| `q4-refit-only` | same | 5 code distances over sq8-only after churn | 0.95 | 1.4938 to 2.8789 | 1 of 6 |
| `q4-refit-only` | same | 4 reach after churn | 0.99 | not reached | 0 of 6 |
| `q4-refit-only` | same | 5 code distances over sq8-only after churn | 0.99 | not reached | 0 of 6 |
| `q4-stale` | shift | 4 reach after churn | 0.95 | ef 40 | 6 of 6 |
| `q4-stale` | shift | 5 code distances over sq8 after churn | 0.95 | 0.9970 to 1.0073 | 6 of 6 |
| `q4-stale` | shift | 4 reach after churn | 0.99 | ef 160 | 6 of 6 |
| `q4-stale` | shift | 5 code distances over sq8 after churn | 0.99 | 0.9675 to 1.0271 | 6 of 6 |
| `q4-stale-only` | shift | 4 reach after churn | 0.95 | ef 80; ef 160 | 6 of 6 |
| `q4-stale-only` | shift | 5 code distances over sq8-only after churn | 0.95 | 1.5225 to 2.9660 | 0 of 6 |
| `q4-stale-only` | shift | 4 reach after churn | 0.99 | not reached | 0 of 6 |
| `q4-stale-only` | shift | 5 code distances over sq8-only after churn | 0.99 | not reached | 0 of 6 |
| `q4-refit` | shift | 4 reach after churn | 0.95 | ef 40 | 6 of 6 |
| `q4-refit` | shift | 5 code distances over sq8 after churn | 0.95 | 0.9892 to 1.0090 | 6 of 6 |
| `q4-refit` | shift | 4 reach after churn | 0.99 | ef 160 | 6 of 6 |
| `q4-refit` | shift | 5 code distances over sq8 after churn | 0.99 | 0.9804 to 1.0212 | 6 of 6 |
| `q4-refit-only` | shift | 4 reach after churn | 0.95 | ef 80; ef 160 | 6 of 6 |
| `q4-refit-only` | shift | 5 code distances over sq8-only after churn | 0.95 | 1.4946 to 2.7633 | 1 of 6 |
| `q4-refit-only` | shift | 4 reach after churn | 0.99 | not reached | 0 of 6 |
| `q4-refit-only` | shift | 5 code distances over sq8-only after churn | 0.99 | not reached | 0 of 6 |

What is not claimed: nothing about time, so nothing about the cost of a merge; nothing above 100,000 rows; nothing about deletes or rows in the tail before a merge. The difference between `stale` and `refit` is reported in `curve.tsv` and judged by no bar.


### S44 results

S44 found no candidate for `deadFraction` and two candidates for `hardTailFactor`; no default changes. [The rules](#the-dead-share-and-hard-tail-screen) were registered with [#637](https://github.com/humemai/tiervec/pull/637) before the run. Run [50040072228](https://github.com/humemai/tiervec/actions/runs/50040072228) on commit `4c7520299999d110f9e69d530916ea516e9dd38c` (the commit of #637, `screen.yml` with `program=dead-hard-screen`), 12 jobs (generated data and the real pool, seeds 1, 2, and 3, parts `dead` and `hard`), one replay of each variant, 0 violations and `status=OK failures=0` in every job. Nothing is timed. The result files are in [results/screen/50040072228](../results/screen/50040072228/), `results/636/report.py` judges the rules and writes [analysis.txt](../results/636/analysis.txt), and every figure below is printed from it.

| Setting | Arm | Rule | Cells where it held | Recall difference to the control | Target column, ratio to the control | Verdict |
|---|---|---|---|---|---|---|
| `deadFraction` | 0.1 (`df10`) | 1 | `p2000` 6 of 6, `a10k` 0 of 6 | -0.0003 to +0.0002 | `p2000` bytes held 0.841 to 0.859; `a10k` bytes 1.000, distances 0.956 to 0.976 | no candidate |
| `deadFraction` | 0.2 (`df20`) | 1 | `p2000` 0 of 6, `a10k` 0 of 6 | 0.0000 on both | `p2000` bytes held 0.935 to 0.968, distances 0.970 to 0.982; `a10k` both 1.000 | no candidate |
| `deadFraction` | 0.5 (`df50`) | 2 | `p2000` 6 of 6, `a10k` 0 of 6 | 0.0000 on both | rows built per row written: `p2000` 0.621 to 0.622; `a10k` 1.000 | no candidate |
| `hardTailFactor` | 2 (`hf2`) | 3 | `a10k` 6 of 6 | -0.0011 to -0.0002 | peak tail rows 0.500 to 0.502 | candidate |
| `hardTailFactor` | 8 (`hf8`) | 3 | `a10k` 6 of 6 | 0.0000 to +0.0004 | rows built per row written 0.764 to 0.765 | candidate |

What was observed. On `p2000` the share of 0.1 held 0.841 to 0.859 times the bytes of the control and the share of 0.5 built 0.621 to 0.622 times the rows, both with recall unchanged. On `a10k` (one collection of 10,000 rows) `df50` gave the same counts as `df30` (rows built per row written ratio 1.000, 76.0 big merges each on average), and `df20` gave the same distances and bytes held as `df30` (both 1.000) with more rows built (7.545 against 5.625 on average); only `df10` differed in distances (0.956 to 0.976) and rows built, with the same bytes held. Rules 1 and 2 need both shapes, so each failed on `a10k`. For `hardTailFactor`, the means over the 6 cells against `hf4`: `hf2` peaked at 0.501 times the tail, built 2.095 times the rows per row written, searched 0.567 times the distances, ran 3.000 times the big merges, and made the writer wait 7.000 times as often; `hf8` built 0.764 times the rows, searched 1.139 times the distances, peaked at 1.251 times the tail, ran 0.667 times the big merges, and the writer never waited (`hostWaits` 0.0, against 1.0 for `hf4`). What is inferred: the two values trade the peak tail against the build work in opposite directions, so a change of default would have to name which one the tier wants; the rule names no preference. The values that failed stay parked with the revisit condition "revisit when a timed study or a larger churn shows a cost the counts do not".

What is not claimed: nothing about time, so nothing about latency, write stalls, or throughput (the waits are counts of writes that found the tail full, not durations); nothing above 30,000 rows; the peak tail of `p2000` is a sum over 5 collections and is not judged. The defaults stay (`deadFraction` 0.3, `hardTailFactor` 4); a change of either goes through its own issue and pull request.

### S45 results

Both arms miss bar 2 (build time at most 2.0 times fp32), so neither passes, and no default changes. [The rules](#the-construction-precision-screen) were written before the run. Run [50058834316](https://github.com/humemai/tiervec/actions/runs/50058834316) (`quant-recall.yml`, `study=build`, seeds 1, 2, and 3) on commit `6401a6646421c9f1d9631a96703fc2c7625711ab`, 6 jobs, all finished with success; the branch head differs from that commit only in the S36 to S45 renumbering of a comment and of this file. Nothing here is a timed run: build time is wall time on shared GitHub runners. The result files are in [results/screen/50058834316](../results/screen/50058834316/); `results/642/report.py` recomputes every figure from `arm.tsv` and `curve.tsv` and prints [analysis.txt](../results/642/analysis.txt).

| Arm | Bar 1: largest recall@10 deficit, at most 0.005 | Bar 2: build time over fp32, at most 2.0 | Bar 3: bytes read per vector over fp32 | Verdict |
|---|---|---|---|---|
| `fp16` | 0.0001 in 6 of 6 runs | 3.44 to 5.77, held in 0 of 6 | 0.500 in 6 of 6 (bound 0.51) | miss (bar 2) |
| `sq8` | 0.0000 to 0.0028 in 6 of 6 runs | 1.74 to 2.14, held in 2 of 6 | 0.252 in 6 of 6 (bound 0.30) | miss (bar 2) |

What was observed. Recall did not suffer: the largest deficit over the `ef` grid was 0.0001 for `fp16` and at most 0.0028 for `sq8`, and the first `ef` that reaches recall 0.95 and 0.99 was the same for all three arms in every run. The bytes that construction reads per vector are the layout (0.500 and 0.252 of fp32). Build time is the problem: `fp16`, whose widening loop is scalar, took 3.44 to 5.77 times the fp32 time; `sq8` took 1.74 to 2.14 times, with a mean of 2.01 over the 6 runs, so the bound of 2.0 sits in the middle of its spread. The runs repeat each other (see the next paragraph), and the same seed gave different `sq8` ratios (seed 2: 1.74 and 2.03; seed 1: 2.13 and 1.98), so the spread is runner noise as much as an effect. The heap after the build was 1.258 to 1.262 times fp32 for `fp16` (the fp16 copy sits beside the fp32 vectors) and 1.000 to 1.003 for `sq8`; the heap peak was 1.134 to 1.269 and 0.980 to 1.031 times. These are reported, not judged, and step 1 holds the fp32 vectors on purpose.

What went wrong with the data. The three jobs labelled `dbpedia768` ran on the same 1,536-dimensional vectors as the three labelled `dbpedia1536`: `BuildPrecisionScreen` takes its dimension from the data file and the workflow's `dbpedia768` truncation (`--dim 768`) is passed only to `QuantRecall` and `QuantScreen`, not to this program. All six `arm.tsv` say `dim 1536`, and the vector files have the same sha256 in all six jobs. So the screen measured one data set at dimension 1536 with seeds 1, 2, and 3, each twice. The registered 768-dimensional runs did not happen.

What is not claimed: nothing about dimension 768 (bar 3's arithmetic is 0.50 and 0.25 there too, but it was not measured, and nothing was measured about recall or time); nothing above 100,000 rows; nothing about peak memory, since the fp32 vectors are still held; no figure about the Rust build; the build times are not from a quiet host. The 2.0 bound of bar 2 was set after a smoke on generated vectors and the `sq8` arm lands on it, so a rerun on other runners could move `sq8` either way; this result is not read as "`sq8` fails by a margin".

Next, as the plan of [#642](https://github.com/humemai/tiervec/issues/642) has it. The arms are parked as measured, and the order is: (1) the workflow and the program now cut `dbpedia768` to 768 (`--dim` and `--name` reach `BuildPrecisionScreen`, which writes the dimension it used to `arm.tsv` and refuses a run of another dimension), and (2) `fp16` is re-screened after the widening and the fp16 distances were vectorized (`VKern.widenF16`, `dotF16`, `sqF16`, with scalar twins), on the same workflow at both dimensions; its recall is the figure of that rerun, and its build time stays "not from a quiet host" because the runner is shared. `sq8` goes on to step 2 of the plan, a construction that does not hold the fp32 vectors on the heap, measured for peak RSS and build time on a quiet host as a timed kit (1M Cohere Wikipedia 768, then 10M if the 1M result is worth it); the shared-runner times above do not decide it. No arm passed bar 2 here, so a change of a default goes through its own issue and pull request.

### S45 rerun

The two fixes named above were made (PR [#647](https://github.com/humemai/tiervec/pull/647)) and the screen ran again under the same rules: run [50069486296](https://github.com/humemai/tiervec/actions/runs/50069486296) (`quant-recall.yml`, `study=build`, seeds 1, 2, and 3) on commit `ea9619ada26c79cce314ff110236f78725b4ff03`, the head of that pull request, 6 jobs, all finished with success. Build time is again wall time on shared GitHub runners. Files: [results/screen/50069486296](../results/screen/50069486296/); figures: [analysis-50069486296.txt](../results/642/analysis-50069486296.txt), printed by the same `report.py`.

The data. The three `dbpedia768` jobs now ran at dimension 768: their `arm.tsv` say `dim 768`, and the bytes per vector are those of 768 (3072 for fp32). The vector file has the same sha256 in all six jobs, as it should: the file holds the 1,536-dimensional embeddings, and the program cuts each row to its first 768 coordinates and makes it a unit vector again, as `QuantRecall` does. The embeddings come from OpenAI `text-embedding-3-large`, which was trained so that a prefix of the coordinates is an embedding on its own, so the cut rows are 768-dimensional embeddings of that model, not a second copy of the 1536 data.

| Arm | Bar 1: largest recall@10 deficit, at most 0.005 | Bar 2: build time over fp32, at most 2.0 | Bar 3: bytes read per vector over fp32 | Verdict |
|---|---|---|---|---|
| `fp16` | 0.0001 to 0.0009 in 6 of 6 runs | 2.78 to 3.62, held in 0 of 6 | 0.500 in 6 of 6 (bound 0.51) | miss (bar 2) |
| `sq8` | 0.0000 to 0.0028 in 6 of 6 runs | 1.81 to 2.37, held in 4 of 6 | 0.252 (1536) and 0.254 (768) in 6 of 6 (bound 0.30) | miss (bar 2) |

What was observed. Recall held at both dimensions: the largest deficit at 768 was 0.0009 for `fp16` and 0.0011 for `sq8`, and the first `ef` that reaches recall 0.99 was the same for the three arms in every run. With the widening vectorized, `fp16` built in 2.78 to 3.62 times the fp32 time (3.44 to 5.77 before), still well over the bound; reading an fp16 row and widening it costs more than reading the fp32 row it replaces, when the whole set fits in memory. `sq8` landed at 1.81 to 2.37 (mean 2.03), on the bound again, as in the first run. The heap after the build was 1.263 to 1.307 times fp32 for `fp16` and 0.990 to 1.003 for `sq8`; reported, not judged, since the fp32 vectors are still held.

What is not claimed: the same limits as above (100,000 rows, shared runners, no peak-memory claim, no Rust figure). The 768 result is for a prefix of a 1536 model, not for a model whose native dimension is 768.

Next. `fp16` construction is parked as measured: in memory it is slower than fp32 by about three times, and it has no case unless reading from disk is what bounds the build, which step 2 measures. This does not touch the fp16 copy for the rerank of the search ([#646](https://github.com/humemai/tiervec/issues/646)), which is a different use of the same copy. `sq8` goes on to step 2 of [#642](https://github.com/humemai/tiervec/issues/642) as planned: a construction that does not hold the fp32 vectors, timed for peak memory and build time on a quiet host at 1M rows.

### S46 results

`sq8sym` passes all three bars on both architectures, and `fp16` and `sq8` miss bar 2 on both; no default changes. [The rules](https://github.com/humemai/tiervec/issues/642#issuecomment-7809833321) were written before the run. Run [50084356699](https://github.com/humemai/tiervec/actions/runs/50084356699) (`quant-recall.yml`, `study=build-rust`, seeds 1, 2, and 3) on commit `0313a6bde868e22166ac9f0ffe5b0a6f69bf3b6a`, the head of PR [#650](https://github.com/humemai/tiervec/pull/650), 12 jobs (6 on x86-64, 6 on the Arm runner), all finished with success. Nothing here is a timed run: build time is wall time on shared GitHub runners, so the time ratios are a screen and not a timed result. The result files are in [results/screen/50084356699](../results/screen/50084356699/); `results/642/report.py` recomputes every figure from `arm.tsv` and `curve.tsv` and prints [analysis-50084356699.txt](../results/642/analysis-50084356699.txt), and the ranges below are read from it by script. Each row is one architecture and kernel set, because a shared runner has whatever CPU it has; the report judges each separately.

| Arch, kernel of `sq8sym`, CPU | Arm | Bar 1: largest recall@10 deficit, at most 0.005 | Bar 2: build time over fp32, at most 2.0 | Bar 3: bytes read per vector over fp32 | Verdict |
|---|---|---|---|---|---|
| x86-64, `avxvnni`, AMD EPYC 9V45 and Intel Xeon 6975P-C (5 runs) | `fp16` (`f16c`) | 0.0001 to 0.0009 in 5 of 5 | 2.02 to 2.27, held in 0 of 5 | 0.500 in 5 of 5 (bound 0.51) | miss (bar 2) |
| | `sq8` (`avx2-fma`) | 0.0000 to 0.0028 in 5 of 5 | 2.05 to 2.41, held in 0 of 5 | 0.252 to 0.254 in 5 of 5 (bound 0.30) | miss (bar 2) |
| | `sq8sym` (`avxvnni`) | 0.0000 to 0.0028 in 5 of 5 | 0.46 to 0.50, held in 5 of 5 | 0.253 to 0.255 in 5 of 5 (bound 0.30) | pass |
| x86-64, `avx2`, AMD EPYC 7763, no VNNI (1 run, `dbpedia1536` seed 3) | `fp16` (`f16c`) | 0.0001 in 1 of 1 | 2.83, held in 0 of 1 | 0.500 in 1 of 1 | miss (bar 2) |
| | `sq8` (`avx2-fma`) | 0.0000 in 1 of 1 | 3.21, held in 0 of 1 | 0.252 in 1 of 1 | miss (bar 2) |
| | `sq8sym` (`avx2`) | 0.0000 in 1 of 1 | 0.50, held in 1 of 1 | 0.253 in 1 of 1 | pass (one run) |
| Arm (aarch64), `neon-dotprod`, part 0xd49 (6 runs) | `fp16` (`portable`) | 0.0001 to 0.0009 in 6 of 6 | 5.95 to 8.21, held in 0 of 6 | 0.500 in 6 of 6 | miss (bar 2) |
| | `sq8` (`neon`) | 0.0000 to 0.0028 in 6 of 6 | 1.85 to 2.37, held in 2 of 6 | 0.252 to 0.254 in 6 of 6 | miss (bar 2) |
| | `sq8sym` (`neon-dotprod`) | 0.0000 to 0.0028 in 6 of 6 | 0.41 to 0.45, held in 6 of 6 | 0.253 to 0.255 in 6 of 6 | pass |

What was observed. Recall held in every run and arm: the largest deficit to `fp32` was at most 0.0028, and `sq8sym` has the same deficit as `sq8` in every run. The bytes that construction reads per vector are the layout. Build time separates the arms: `sq8sym` took 0.41 to 0.50 times the fp32 time on both architectures, with the VNNI, AVX2, and `sdot` kernels alike, so the integer dot product is the faster distance, as the plan expected; `sq8`, whose kernel widens each code to fp32, took 1.85 to 3.21 times, as the Java arm did. `fp16` took 2.02 to 2.83 times on x86-64 with F16C, and 5.95 to 8.21 times on Arm, where the program has no hardware widening and ran the `portable` form (the `kernel` column says so). The heap after the build and the heap peak were within 0.997 to 1.002 times of fp32 for all three arms (the fp32 vectors are still held), reported and not judged. The x86-64 runners were of three CPU types (the jobs of one seed differ), and only one run landed on a CPU without AVX-VNNI, so the `avx2` row is one run.

What is inferred: the speed of `sq8sym` is a property of the integer dot product, since the runs of three CPUs and of both architectures agree on a ratio of 0.41 to 0.50. What is not claimed: nothing about a quiet host (the shared-runner times are not a timed result, and bar 2 is read here as a screen); nothing above 100,000 rows; nothing about peak memory, since step 1 holds the fp32 vectors on purpose; nothing about `fp16` on Arm with a hardware widening, which was not written; `sq8sym` quantizes the query, so its recall equals that of `sq8` here and is not claimed for other data.

Next, as the plan of [#642](https://github.com/humemai/tiervec/issues/642) has it: `sq8sym` goes on to step 3, a build that never holds the fp32 vectors, timed on a quiet host for peak RSS and build time at 1M rows, then 10M. `fp16` and `sq8` construction are parked as measured. A change of a default goes through its own issue and pull request.
