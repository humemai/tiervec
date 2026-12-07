# Own-vector experiment: pre-registration

This file is immutable except by dated amendments. It holds the rules, arms, thresholds and readings written before the runs, moved on 2026-11-08 from the old long README of this directory (snapshot sha256 `ac07ba1d56e82d43b4bf5ea6f42cb144f85aef3cb345bf0d5062a68f46ba6d61`, 611 lines, 148758 bytes). Every section below is byte-identical to the original: no byte inside a section changed, only anchor lines and notes were added between sections (the notes say where the neighbouring non-rule sections went). A change after a run is a new experiment: append a dated amendment or a new group at the END of this file, before the run, and put findings in RESULTS.md, never here. The file `PREREGISTRATION.sha256` holds the hash of each moved section.

## Rule index

Each rule id has a stable lowercase anchor, for example `PREREGISTRATION.md#t13`. The anchor sits on the section that defines the rule.

| id | rule group | section | old README lines |
|---|---|---|---|
| [F1](#f1) | Pre-registered rules | Pre-registered rules | 13-20 |
| [F2](#f2) | Pre-registered rules | Pre-registered rules | 13-20 |
| [G1](#g1) | Pre-registered rules | Pre-registered rules | 13-20 |
| [G2](#g2) | Pre-registered rules | Pre-registered rules | 13-20 |
| [T1](#t1) | Tier rules | Tier rules | 21-30 |
| [T2](#t2) | Tier rules | Tier rules | 21-30 |
| [T3](#t3) | Tier rules | Tier rules | 21-30 |
| [T4](#t4) | Tier rules | Tier rules | 21-30 |
| [T5](#t5) | Tier rules | Tier rules | 21-30 |
| [R-res](#r-res) | Scale and resource rules | R-res: the resource columns | 92-101 |
| [S1](#s1) | Scale and resource rules | S1: the graph tier at 1M | 105-107 |
| [S2](#s2) | Scale and resource rules | S2: the reload equals the original | 108-110 |
| [T6](#t6) | Tier diagnosis rules T6 to T8, pre-registered BEFORE the diagnostic run | Rules | 210-227 |
| [T7](#t7) | Tier diagnosis rules T6 to T8, pre-registered BEFORE the diagnostic run | Rules | 210-227 |
| [T8](#t8) | Tier diagnosis rules T6 to T8, pre-registered BEFORE the diagnostic run | Rules | 210-227 |
| [I1](#i1) | IVF rules | IVF rules | 232-242 |
| [I2](#i2) | IVF rules | IVF rules | 232-242 |
| [I3](#i3) | IVF rules | IVF rules | 232-242 |
| [I4](#i4) | IVF rules | IVF rules | 232-242 |
| [T9](#t9) | Tier policy rules T9 to T12 | Rules | 287-293 |
| [T10](#t10) | Tier policy rules T9 to T12 | Rules | 287-293 |
| [T11](#t11) | Tier policy rules T9 to T12 | Rules | 287-293 |
| [T12](#t12) | Tier policy rules T9 to T12 | Rules | 287-293 |
| [T13](#t13) | Tier p99 under heavy inserts: rules T13 to T16 | Rules | 357-364 |
| [T14](#t14) | Tier p99 under heavy inserts: rules T13 to T16 | Rules | 357-364 |
| [T15](#t15) | Tier p99 under heavy inserts: rules T13 to T16 | Rules | 357-364 |
| [T16](#t16) | Tier p99 under heavy inserts: rules T13 to T16 | Rules | 357-364 |
| [T17](#t17) | Tier layout rules T17 to T20 | Rules | 412-419 |
| [T18](#t18) | Tier layout rules T17 to T20 | Rules | 412-419 |
| [T19](#t19) | Tier layout rules T17 to T20 | Rules | 412-419 |
| [T20](#t20) | Tier layout rules T17 to T20 | Rules | 412-419 |
| [T21](#t21) | Tier p99 warm-up control: rule T21 | Rule T21 | 455-460 |
| [T22](#t22) | Rust smoke: rule T22 | Rules | 494-500 |
| [T22a](#t22a) | Rust smoke: rule T22 | Rules | 494-500 |
| [T22b](#t22b) | Rust smoke: rule T22 | Rules | 494-500 |
| [T22c](#t22c) | Rust smoke: rule T22 | Rules | 494-500 |
| [T23](#t23) | Record-id reuse probe: rules T23 to T25 | Rules | 538-549 |
| [T24](#t24) | Record-id reuse probe: rules T23 to T25 | Rules | 538-549 |
| [T25](#t25) | Record-id reuse probe: rules T23 to T25 | Rules | 538-549 |
| [T26](#t26) | Filter pushdown rules: T26 to T29 | Rules | 596-604 |
| [T27](#t27) | Filter pushdown rules: T26 to T29 | Rules | 596-604 |
| [T28](#t28) | Filter pushdown rules: T26 to T29 | Rules | 596-604 |
| [T29](#t29) | Filter pushdown rules: T26 to T29 | Rules | 596-604 |

## Sections

| old README lines | section | anchor | sha256 (first 12) |
|---|---|---|---|
| 13-20 | Pre-registered rules | [#prereg-fg](#prereg-fg) | `3fe46e7c8bd0` |
| 21-30 | Tier rules | [#tier-rules](#tier-rules) | `800d94f9dc64` |
| 46-59 | the ladder, how much of the gap to hnswlib and FAISS is inherent to Java | [#ladder](#ladder) | `9ec97e1b2e2c` |
| 60-69 | Design: one graph, five rungs | [#ladder--design-one-graph-five-rungs](#ladder--design-one-graph-five-rungs) | `db464fe6d251` |
| 70-72 | Measurement protocol | [#ladder--measurement-protocol](#ladder--measurement-protocol) | `f8fcf8d7fd46` |
| 73-75 | Repetition rule | [#ladder--repetition-rule](#ladder--repetition-rule) | `4c51f5b88807` |
| 76-78 | Gate and rules | [#ladder--gate-and-rules](#ladder--gate-and-rules) | `9124eee9ab81` |
| 79-85 | Decision reading | [#ladder--decision-reading](#ladder--decision-reading) | `55a6cdd31133` |
| 89-91 | Scale and resource rules | [#scale-rules](#scale-rules) | `82585548c8e3` |
| 92-101 | R-res: the resource columns | [#scale-rules--r-res-the-resource-columns](#scale-rules--r-res-the-resource-columns) | `d9cfcad6ecb0` |
| 102-104 | Heap formula | [#scale-rules--heap-formula](#scale-rules--heap-formula) | `a838b7b23c7d` |
| 105-107 | S1: the graph tier at 1M | [#scale-rules--s1-the-graph-tier-at-1m](#scale-rules--s1-the-graph-tier-at-1m) | `75f603fefdef` |
| 108-110 | S2: the reload equals the original | [#scale-rules--s2-the-reload-equals-the-original](#scale-rules--s2-the-reload-equals-the-original) | `9832c5b7e6f8` |
| 111-113 | Repetition rule | [#scale-rules--repetition-rule](#scale-rules--repetition-rule) | `70be46436e42` |
| 114-139 | Amendment 1 to the scale and resource rules | [#amendment-1](#amendment-1) | `f49687b1116a` |
| 149-152 | Tier diagnosis rules T6 to T8, pre-registered BEFORE the diagnostic run | [#tier-diagnosis](#tier-diagnosis) | `16ee8a0d251c` |
| 153-176 | sift128: the tier against the graph tier | [#tier-diagnosis--sift128-the-tier-against-the-graph](#tier-diagnosis--sift128-the-tier-against-the-graph) | `cb0c6d9e8e22` |
| 177-202 | dbpedia768: the tier against the graph tier | [#tier-diagnosis--dbpedia768-the-tier-against-the](#tier-diagnosis--dbpedia768-the-tier-against-the) | `8c6577e972ea` |
| 210-227 | Rules | [#tier-diagnosis--rules](#tier-diagnosis--rules) | `76151b3348d6` |
| 232-242 | IVF rules | [#ivf-rules](#ivf-rules) | `e1da2d426ba2` |
| 254-257 | Tier policy rules T9 to T12 | [#tier-policy](#tier-policy) | `6c875ecd4bdd` |
| 258-260 | The question and its four parts | [#tier-policy--the-question-and-its-four-parts](#tier-policy--the-question-and-its-four-parts) | `fe8e4cd55b71` |
| 261-267 | Evidence from the sift128 diagnostic | [#tier-policy--evidence-from-the-sift128-diagnostic](#tier-policy--evidence-from-the-sift128-diagnostic) | `d3158b4140d5` |
| 275-286 | Arms | [#tier-policy--arms](#tier-policy--arms) | `4862d6f6047c` |
| 287-293 | Rules | [#tier-policy--rules](#tier-policy--rules) | `a9b13e264c82` |
| 294-300 | The reading, written before any row | [#tier-policy--the-reading-written-before-any-row](#tier-policy--the-reading-written-before-any-row) | `807324bc9572` |
| 307-310 | Tier p99 under heavy inserts: rules T13 to T16 | [#tier-p99](#tier-p99) | `ae5d7d0994c0` |
| 311-313 | The finding to explain | [#tier-p99--the-finding-to-explain](#tier-p99--the-finding-to-explain) | `4863364f3db7` |
| 314-321 | What the code and the rows say before any run | [#tier-p99--what-the-code-and-the-rows-say](#tier-p99--what-the-code-and-the-rows-say) | `99e0844f86af` |
| 322-332 | Hypotheses and the measurement that settles each | [#tier-p99--hypotheses-and-the-measurement-that](#tier-p99--hypotheses-and-the-measurement-that) | `027e3c1dbccd` |
| 341-356 | Arms | [#tier-p99--arms](#tier-p99--arms) | `e6f8612c68eb` |
| 357-364 | Rules | [#tier-p99--rules](#tier-p99--rules) | `f8558501b73c` |
| 371-374 | Tier layout rules T17 to T20 | [#tier-layout](#tier-layout) | `72cb09670572` |
| 375-379 | The question and what the policy reports say | [#tier-layout--the-question-and-what-the-policy](#tier-layout--the-question-and-what-the-policy) | `2f87055e4f03` |
| 400-411 | Arms | [#tier-layout--arms](#tier-layout--arms) | `889fc7c6018a` |
| 412-419 | Rules | [#tier-layout--rules](#tier-layout--rules) | `58dc110b6344` |
| 426-429 | Tier p99 warm-up control: rule T21 | [#tier-p99-warm](#tier-p99-warm) | `fe3f7415d0c3` |
| 430-437 | What the sift128 p99 report says | [#tier-p99-warm--what-the-sift128-p99-report-says](#tier-p99-warm--what-the-sift128-p99-report-says) | `c512d63c6a9e` |
| 445-454 | Arms | [#tier-p99-warm--arms](#tier-p99-warm--arms) | `8031452367ab` |
| 455-460 | Rule T21 | [#tier-p99-warm--rule-t21](#tier-p99-warm--rule-t21) | `7e9dc760a1dc` |
| 461-465 | The reading in advance, and what it means for T10 | [#tier-p99-warm--the-reading-in-advance-and-what-it](#tier-p99-warm--the-reading-in-advance-and-what-it) | `e2ff2f59de66` |
| 472-475 | Rust smoke: rule T22 | [#rust-smoke](#rust-smoke) | `96da6a54ac91` |
| 476-478 | Question | [#rust-smoke--question](#rust-smoke--question) | `c1832c4fa2fd` |
| 489-493 | Arms, datasets, protocol | [#rust-smoke--arms-datasets-protocol](#rust-smoke--arms-datasets-protocol) | `0f936f46c49b` |
| 494-500 | Rules | [#rust-smoke--rules](#rust-smoke--rules) | `61606da7c463` |
| 501-503 | What the result does not show | [#rust-smoke--what-the-result-does-not-show](#rust-smoke--what-the-result-does-not-show) | `ba1e1b90863a` |
| 513-516 | Record-id reuse probe: rules T23 to T25 | [#rid-reuse](#rid-reuse) | `9575f07d1573` |
| 517-522 | What the code does | [#rid-reuse--what-the-code-does](#rid-reuse--what-the-code-does) | `c6b839d33138` |
| 523-537 | Cases | [#rid-reuse--cases](#rid-reuse--cases) | `f94e22ef78fc` |
| 538-549 | Rules | [#rid-reuse--rules](#rid-reuse--rules) | `06d3f85a8452` |
| 568-571 | Filter pushdown rules: T26 to T29 | [#filter-pushdown-rules-t26-to-t29](#filter-pushdown-rules-t26-to-t29) | `dea5b6c104b8` |
| 572-575 | The question | [#filter-pushdown-rules-t26-to-t29--the-question](#filter-pushdown-rules-t26-to-t29--the-question) | `881204b2ad37` |
| 576-585 | What the code does with an allow predicate | [#filter-pushdown-rules-t26-to-t29--what-the-code-does-with-an-allow](#filter-pushdown-rules-t26-to-t29--what-the-code-does-with-an-allow) | `e8b542f0b2df` |
| 596-604 | Rules | [#filter-pushdown-rules-t26-to-t29--rules](#filter-pushdown-rules-t26-to-t29--rules) | `e27754fd3d87` |

---

*Moved out of this place (old README): lines 1-4 (RUN) to [RUNBOOK.md#title](RUNBOOK.md#title); lines 5-7 (RUN) to [RUNBOOK.md#shape](RUNBOOK.md#shape); lines 8-12 (RUN) to [RUNBOOK.md#parts](RUNBOOK.md#parts).*

<a id="f1"></a><a id="f2"></a><a id="g1"></a><a id="g2"></a><a id="prereg-fg"></a>
## Pre-registered rules (written before any run; a change after a run is a new experiment)
Metrics: recall@10 against exact ground truth; query latency p50 and p99 (single thread, warm, per query); build time; insert throughput; resident memory (heap plus off-heap, after a full GC); mixed workload (1 insert then 4 queries per turn, as in the agent-memory study) q p99.
F1 (flat, 10k to 100k, 128 to 1536 dims): SQ8 flat scan with fp32 rerank of the top 5k candidates reaches recall@10 >= 0.99. Binary flat with rerank reaches recall@10 >= 0.95. Both are faster than the exact fp32 scan (the Vector API one). Report their p50 against jvector's graph p50 at recall >= 0.95 at 10k and 100k: descriptive.
F2 (flat correctness): after random inserts and deletes, search results equal a brute-force reference exactly for the exact path; deleted ids never returned; 8 writer threads plus 8 reader threads for 60 s: zero exceptions, every writer finds its own last 100 inserts.
G1 (graph, 100k): recall@10 >= 0.95 at some beam width; report latency at 0.95 and 0.99 against jvector 4.0.2 at the same recall (descriptive; the verdict on speed is a timed A/B later, DECISIONS #240, not this experiment).
G2 (graph correctness): same threaded test as F2; a background rebuild with an atomic swap during the test: zero lost or phantom vectors, p99 of a query during the swap reported.
Verdict at the checkpoint: "how far we got" = which of F1, F2, G1, G2 passed, with the numbers; no claim against jvector beyond the descriptive rows.

<a id="t1"></a><a id="t2"></a><a id="t3"></a><a id="t4"></a><a id="t5"></a><a id="tier-rules"></a>
## Tier rules (pre-registered 2026-11-07 20:06 KST, BEFORE any `ownvec-*-tier` run; the F and G rules above do not cover the tiered index)
The group `suite.sh <dataset> tier` runs an ef sweep (50, 100, 200; a rebuild per value) and the `mixed` workload with tailLimit 2000 (the default), 500 and 10000, 500 turns each (1 insert, then 4 queries; the first query of a turn is the vector just inserted). 100k vectors, three datasets. The thresholds are first drafts written by the parent session from the 20k smoke; a change after the first tier row is a new experiment.
T1 (recall): recall@10 >= 0.95 at some ef, and the tier's recall at equal ef is within 0.01 of the sealed graph tier's (the tail and tombstone layer must not cost recall). Report p50 and p99 at recall 0.95 and 0.99 next to the graph tier and jvector at matched recall (descriptive; tier p50 over graph p50 is the overhead of the tier).
T2 (freshness): `fresh_hit_rate` = 1.000 in all three mixed runs (500 of 500: the vector inserted in a turn is found by that turn's first query), including turns that overlap a seal or a merge. One miss is a fail.
T3 (agent-rate latency): in the mixed run at tailLimit 2000, `q_p99_us` <= 2.0 x the tier's own quiet p99 at ef 100 from the recall sweep of the same dataset, and `ins_p99_us` <= 50. For scale only (20k smoke): quiet 166 µs, during a seal 190, during a merge 221, insert p99 <= 12 µs.
T4 (tail size, descriptive): `q_p50_us` and `q_p99_us` against tailLimit 500, 2000, 10000. No default is chosen from this, only from a later timed A/B (DECISIONS #240).
T5 (correctness gate): `ownvec-tier-test` (threaded test with seal and merge: deleted ids never returned, no lost or phantom vectors) must be `.done` before the first tier row counts (it is, as of 20:06); a later failure voids the tier rows.
Amendment (2026-11-07 21:37 KST, after the sift128 and dbpedia768 tier rows were read; the figures are printed by `src/harness/tier_diag_report.py --existing` from results/recall.jsonl): T1's "within 0.01 of the sealed graph tier" was meant as "not lower than the graph tier by more than 0.01" (the tail and tombstone layer must not cost recall). Read literally as an absolute difference it FAILS on sift128 (ef 50 tier 0.9979 against graph 0.9828 (+0.0151)) and on dbpedia768 (ef 50 tier 0.9865 against graph 0.9598 (+0.0267); ef 100 tier 0.9956 against graph 0.9841 (+0.0115)), because the tier's recall is HIGHER than the graph tier's, which fits a fan-out over several segments (each segment returns its own beam). No threshold was changed. Both readings are reported: the literal one as failing where listed, the intended one as passing at every ef measured on both datasets.
Verdict at the checkpoint: which of T1 to T3 passed per dataset, with the numbers. Every figure is n=1 until the DECISIONS #240 repetition bar is met. These are the numbers behind the first kill condition (the tier loses recall or latency at 100k).

*Moved out of this place (old README): lines 31-33 (RUN) to [RUNBOOK.md#rules-for-working](RUNBOOK.md#rules-for-working); lines 34-45 (LOG) to [CHANGELOG.md#fairness-fixes](CHANGELOG.md#fairness-fixes).*

<a id="ladder"></a>
## 2026-11-07 19:5x KST: the ladder, how much of the gap to hnswlib and FAISS is inherent to Java (pre-registered BEFORE any ladder run or queue line; sources in `src/ladder`)
Question (the user): "our own Java vector index is 1.4x to 1.8x slower than hnswlib/FAISS (C++): how much of that gap is inherent to Java?" This is one more study inside DECISIONS #262, no plan changes. Untimed lane, cores 8-11, so the result is descriptive (DECISIONS #240): it answers where the time goes, it is not a speed claim for the paper.

State at registration (the existing n=1 rows, computed by script from `results/recall.jsonl` and `results/yardstick.jsonl`, graph tier default `M=16, efConstruction=200` against hnswlib `M=16, efConstruction=200`, same `efSearch`, p50 per query, single thread):

| dataset | ef | graph p50 us | graph recall@10 | hnswlib p50 us | hnswlib recall@10 | ratio |
|---|---|---|---|---|---|---|
| sift128 | 50 | 125.4 | 0.9828 | 80.2 | 0.9802 | 1.56 |
| sift128 | 100 | 217.4 | 0.9967 | 145.3 | 0.9958 | 1.50 |
| dbpedia768 | 50 | 452.7 | 0.9598 | 350.6 | 0.9562 | 1.29 |
| dbpedia768 | 100 | 802.9 | 0.9841 | 614.3 | 0.9828 | 1.31 |

The ladder replaces these n=1 rows by 5 fresh processes per arm and adds the decomposition below.

<a id="ladder--design-one-graph-five-rungs"></a>
### Design: one graph, five rungs
All rungs traverse the SAME graph with the SAME algorithm and stop rules as `GraphIndex.search` (greedy descent through the upper layers, then the layer-0 beam of width `ef`, candidates in a min-heap, results in a bounded max-heap, a visited stamp array). The graph is built by the in-house builder (`GraphIndex`, `Params.defaults()`: `M=16`, `efConstruction=200`, seed 42, adds in row order, one thread; the build is deterministic, the test checks it), sealed, and packed by `Ladder pack` into one file; every arm JVM except L0 loads that file. Every row carries `fp`, a hash of the layer-0 lists and entry; rows of one dataset with different `fp` are reported as "graph differs, not comparable".
- L0 current code: `GraphIndex.search` on the mutable index built natively in the arm JVM (chunked nodes, per-node copy-on-write `int[]` lists, acquire loads). L0b, descriptive and not a rung: the existing `SealedGraph` (flat vectors, CSR lists), measured in the same JVM after L0.
- L1 layout: `LadGraph`: one `float[]` block with every vector, one `int[]` of fixed-stride neighbor rows (count plus `2M` slots), no per-node arrays, no chunk indirection; Java pair kernels (`Kern`, Vector API); traversal as L0 otherwise.
- L2 memory-latency tricks in Java, on top of L1: (a) gather the unvisited neighbors of the expanded node first and touch the first cache line of every gathered vector (L2w: four lines spread over the vector) plus the neighbor row of the next candidate, before any distance is computed (software prefetch emulation by independent loads; the sum is stored in a field so the JIT keeps them); (b) one batched distance call per expanded node (four vectors per pass, query chunk loaded once).
- L3 native kernel through FFM (`java.lang.foreign`, JDK 25, final API, no preview flag) with our own Java traversal loop. L3p: pair form, one downcall per distance (the L1 loop). L3b: batch form, one downcall per expanded node, N ids in and N distances out, the C batch prefetches (the L2 gather loop). L3pn and L3bn: the same with ordinary downcalls instead of `Linker.Option.critical`, to show the thread-state transition cost. The vectors are copied once to native memory (not timed); per query the query vector is copied to native memory (timed). Downcalls per query are counted in every row.
- L4 control (not in the user's list; added because L3 alone cannot separate "Java" from "our traversal code and our graph"): the whole search (descent, layer-0 beam with the L3b gather-and-batch structure, heap tie rules identical to `Heap`) in C, over native copies of the same arrays, ONE ordinary downcall per query.
- Native code: `src/ladder/native/ladder.c`, gcc 15 (`/usr/bin/gcc`, read, not run), `-O3 -mavx2 -mfma`, AVX2 and FMA intrinsics (two accumulators of 8 lanes), no `-ffast-math`. Scalar twin of every kernel: the Java kernels have `LadK.Scalar` (four accumulators, plain loops, what a native image runs); the C kernels are built a second time with `-O2 -fno-tree-vectorize -fno-tree-slp-vectorize -mno-avx` into `libladder_scalar.so`; `build.sh` checks with objdump that the vec library contains `vfmadd` and the scalar library no `ymm`, and every native arm checks `lad_flavor_code()` against the requested flavor (verify the arm, not the file). L0 and L0b use the existing `Kern` (Vector API only; it has no scalar twin, reported as such). The FFM API names were NOT checked against JDK source (the JDK has no `src.zip`): `critical` is looked up by reflection, with and without the `allowHeapAccess` parameter.
- FFM overhead, measured separately (`Ladder ffm`, 5 fresh JVMs per configuration and library): empty functions of the three shapes (no arguments, pair-shaped, batch-shaped) and the real pair kernel at the dataset's dimension, 20M calls each, critical and ordinary, ns per call. With the downcalls per query of each row this gives the FFM tax of L3 as calls times ns, separate from the kernel work.

<a id="ladder--measurement-protocol"></a>
### Measurement protocol
Per arm JVM: 5 warm passes over the 1000 queries, then 5 measured passes; per query `System.nanoTime`; p50, p99, mean of the 5000 measured latencies, recall@10 of the first measured pass against the existing exact ground truth (`gt/*.gt`, top 100; same 1000 queries for every arm), QPS = 1e6 / mean us (one thread). `ef` in {50, 100} on sift128 100k (L2) and dbpedia768 100k (cosine); the order of the two `ef` alternates by repetition. JVM flags as the harness runs them (default G1, `-Xmx4g`, cgroup 6G, `--add-modules jdk.incubator.vector`) plus `--enable-native-access=ALL-UNNAMED`. The yardstick side: hnswlib and FAISS HNSW (`M=16`, `efConstruction=200`, same `ef`, same queries, 5 passes) in 5 fresh Python processes, plus `pyoverhead.py`: the same `idx.knn_query(q[None, :], k)[0][0]` wrapper on a two-element index, which is the per-query Python, pybind and numpy cost that the yardstick p50 contains and a JVM arm does not. The hnswlib reference H is its median p50 minus that floor; the raw median is reported next to it. The ISA line (avx2, fma, avx512 flags, CPU model) is in every row; hnswlib is built by `uv` from its source distribution on the same machine.

<a id="ladder--repetition-rule"></a>
### Repetition rule (DECISIONS #240)
The claim is about 1.3x to 1.8x, so 5 fresh JVMs per arm (the rule says 3 for larger effects, 5+ for this size), 5 fresh Python processes for hnswlib and FAISS, the arm order rotated by repetition so a drift does not favour one arm. Statistic: the median over repetitions of the per-JVM p50, spread = min to max. Two arms differ only when their min-max ranges do not overlap; otherwise "inconclusive" and 5 more repetitions are queued, never a verdict. A rung whose median recall differs from L0 by more than 0.002 at the same dataset and `ef` is reported as NOT COMPARABLE and left out of every fraction below.

<a id="ladder--gate-and-rules"></a>
### Gate and rules
`ownvec-ladder-test` (compile, kernel twins against a double reference, pack round trip, build determinism, every rung against L0 and brute force on a synthetic clustered set, the native rungs in separate JVMs for the vec library, the scalar library and non-critical calls) must pass before the run lines start (`after=` its `.done` marker). A change of rung definitions after a run is a new experiment.

<a id="ladder--decision-reading"></a>
### Decision reading (pre-registered; computed by `src/ladder/report.py`)
Per dataset and `ef`: T = p50(L0) - H (the gap to hnswlib, Python floor removed). c(X) = (p50(L0) - p50(X)) / T, the fraction of the gap a rung closes. If T is smaller than 10 percent of H there is no gap to explain at that point.
1. The user's reading, on L3b (primary) and L3p: if c(L3) is below 1/3, the remaining gap is traversal and memory, i.e. inherent to the JVM; if c(L3) is 2/3 or more, the hot-path kernel should be native; in between it is mixed (the kernel is part of it, report both numbers). The overall verdict needs the same reading in all four cells (two datasets, two `ef`); otherwise "mixed across cells".
2. Decomposition (from the L4 control): F = p50(L0) - p50(best Java rung of L1, L2, L2w with the vec kernel), the part that is fixable in Java; J = p50(best Java rung) - p50(L4 vec), the part that native traversal on the same graph and layout buys beyond the best Java, i.e. the Java tax; R = p50(L4 vec) - H, what is left against hnswlib even in C (graph, algorithm and layout differences; negative when our layout in C is faster than hnswlib). F + J + R = T. "Inherent to Java" is J / T, with F / T the part that was never inherent. If J / T is below 0.15 the gap is not Java; if R / T is above 0.5 most of the gap is not Java even with a native traversal.
3. Reading of L3 against L4: g3 = p50(L0) - p50(L3b), g4 = p50(L0) - p50(L4); if g3 / g4 is 2/3 or more, a native kernel is the cheap way; if it is below 1/2, L4 recovers much more than L3b and the traversal itself (heaps, stamps, branches) is where Java loses, and only a native search path would help; in between, both matter. The scalar twins (native-image case) are reported next to their vector rungs and are never used for a fraction of the gap: the gap is defined against hnswlib on this CPU, and the engine's native image runs scalar, so the scalar rows answer a different question (what a native image pays), shown as is. A negative c(L3p) means the downcall cost exceeds the kernel gain, and is read together with the FFM overhead table.
No rung result changes the plan by itself: a change to the engine's default search path from this study is a timed A/B later (DECISIONS #240).

*Moved out of this place (old README): lines 86-88 (RUN) to [RUNBOOK.md#ladder--where-things-are](RUNBOOK.md#ladder--where-things-are).*

<a id="scale-rules"></a>
## Scale and resource rules (pre-registered BEFORE any 1M or fix2 run; 2026-11-07 20:51 KST)
Two additions to the harness, one pre-registration. (a) Resource columns in every row: memory split, disk size, reopen time. (b) The 1M scale: datasets `sift128m` (`sift128-1000000`) and `dbpedia1536m` (`dbpedia-openai3-1536-1000000`), suite groups `flat-1m` and `graph-1m`. `dbpedia768` and `dbpedia256` stay at 100k. Sources: `src/harness/Resource.java` (new), `Bench.java`, `Datasets.java`, `TierShims.java` (one accessor), `suite.sh` (groups `flat-res`, `graph-res`, `flat-1m`, `graph-1m`), `heap_formula.py`, `scale_report.py`, test `src/harness-test/Fix2Test.java` run by `src/harness/test-fix2.sh` (queue line `ownvec-fix2-test`). Every row of these groups carries harness tag `own-vector-20261107-fix2` and NEW FIELDS ONLY: older rows stay valid and are never edited. A change of a rule below after the first fix2 or 1M row is a new experiment. Untimed (cores 8-11), descriptive (DECISIONS #240): nothing here is a speed claim.

<a id="r-res"></a><a id="scale-rules--r-res-the-resource-columns"></a>
### R-res: the resource columns
Which rows: `recall` rows (all of the columns), `mixed` rows and `build` rows (the memory columns only; a mixed index has absorbed inserts, so there is no reload and no recall to compare, and `build` has no queries).
1. Memory. Process RSS from `/proc/self/status`, split into RssAnon, RssFile and RssShmem, in MiB (`rss_<point>_mb` is VmRSS, then `rss_<point>_anon_mb`, `_file_mb`, `_shmem_mb`), read after `System.gc()` three times, at three points: `before_build` (the dataset is in the heap, the index object does not exist), `after_build` (after add and build), `after_sweep` (after the timed passes of that row; for `mixed` after the 500 turns; `build` rows have none). `rss_hwm_mb` (VmHWM, the process peak so far) is read with `after_sweep`. They sit next to the existing `bytes_held_mb` (the index's own estimate), `heap_delta_mb` and `rss_mb` (VmRSS after the build, unchanged). Why the split: anon is the heap and native allocations, file is mapped jars and mapped files, shmem is shared memory; a total alone confounds them (the benchmark-memory-confounds lesson).
2. JVM carry-over. A JVM keeps pages it has touched, so the RSS of a second build in the same process starts from the first one's footprint (the old flat sweeps showed `rss_mb` of 370, 455, 537, 571, 614 MB for the same index, a retained-page effect, not the index). Every row carries `jvm_build_no` (1 for the first build in the process). The groups `flat-res` and `flat-1m` therefore run ONE JVM PER ROW, so every row has `jvm_build_no` 1; the graph groups sweep `efSearch` on one build per process (the sweep needs no rebuild), so all their rows share one build and `jvm_build_no` 1. Only rows with `jvm_build_no` 1 enter a memory figure.
3. Disk. `disk_bytes` and `disk_mb`: the size of the index serialized by its own `serialize` to a temp file in the job's scratch directory (`OWNVEC_SCRATCH`, else `TMPDIR`, which `quiet_build` sets to a disk folder; a path under `/tmp`, `/dev/shm` or `/run` is refused loudly because tmpfs is RAM), deleted afterwards (also on failure). Only `recall` rows carry it, once per built index (a row after the first sweep value of the same build repeats that build's numbers; `reopen_at_sweep_val` says at which value they were taken).
4. Reopen. After the timed passes and the third RSS reading, the original index is released (one index copy in the heap, not two) and the file is loaded into a FRESH object: `reopen_load_s` is the wall time of the load; `reopen_first_q_us` the latency of query 0 on the fresh object; `reopen_next_p50_us` the p50 of the next 200 queries (queries 1 to 200, `reopen_next_n` says how many); then one full pass gives `reload_recall10`. Page cache cannot be dropped without root, so the first query is "fresh object, warm page cache": every row says so in `reopen_note`, and so does the first line of a new results file. "Cold" in this experiment means a fresh object (JIT of the search path is warm from the process, the caches of the index are not); it is NOT a cold disk.
5. Equality. `reload_recall10` must equal `recall10` of the same row at 4 decimals (the rows print 4 decimals; with 1000 queries at k 10 that is the same hit count). A mismatch FAILS the row loudly: the process writes a `recall_fail` row, throws and exits nonzero, and the queue line goes `.fail`. No row is written for it.
6. Which index types serialize. Flat (`FlatIndex.serialize` and `load`: the file holds the fp32 STORED vectors and ids only; SQ8 and binary codes are recomputed at load, so the file has the fp32 size for every `quant`, and `disk_bytes` does not compare quantizers). Cannot: graph (`GraphIndex`, `SealedGraph`), tier (`TieredIndex`), IVF (its header says serialize and load are not done), brute force, the jvector adapter (jvector has an on-disk graph writer, the adapter does not use it). For those the fields are JSON `null` and `reopen_why` names the class ("no serialize/load on ..."). `null` means "not measured, for the stated reason", never zero and never an estimate; this fix does not add a graph or tier serializer (a separate design question, not decided here).
7. Scratch and heap. The reopen block needs the file on disk (about `n * dim * 4` bytes plus ids) and the page cache of it (reclaimable).

<a id="scale-rules--heap-formula"></a>
### Heap formula (pre-registered; the numbers are printed by `heap_formula.py` from the 100k rows, never typed)
`live = B + I`, `B = n * (4 * dim + 16) + 4 * n` bytes (the dataset as `float[][]`: rows plus the reference array), `I = (n / 100000) * heap_delta_mb of the 100k row of the same index, ctor and dataset family` (linear in n; `heap_delta`, not `bytes_held`, because it includes G1 humongous-region waste: 1.0 to 1.4x of the estimate at 100k). `Xmx = ceil(1.5 * live + 1 GiB)`, at least 4g; `MEMMAX = Xmx + 2 GiB` (metaspace, code cache, thread stacks, jars, the same +2 as the existing 4g and 6G); `JOB_MEM_GB = MEMMAX`, `NEED_GB = JOB_MEM_GB + 1` (as the existing lines, 7 and 6). The heavy lane takes `JOB_MEM_GB >= 8` and opens at 03:00 KST. The laptop limit is 12 GB (about 15 GB free with the user's own work). Memory-mapped npy reading was considered and NOT built: the graph tier keeps its own fp32 copy in its chunks (`GraphIndex` header: "the fp32 vectors stay in memory"; `sq8=true` ADDS the codes), so mapping the base removes only the harness's `float[][]` copy while the mapped pages show up as RssFile; in-graph SQ8 without fp32 does not exist. If the formula exceeds 12 GB the dataset goes to the mini plan (below), not to the laptop. `suite.sh` refuses `dbpedia1536m` unless `OWNVEC_ALLOW_BIG=1`.

<a id="s1"></a><a id="scale-rules--s1-the-graph-tier-at-1m"></a>
### S1: the graph tier at 1M (descriptive; n=1 until repeated)
At 1M vectors (`sift128m`): the graph tier (fp32 and `sq8=true`, M 16, efConstruction 200, the same `efSearch` values 20:50:100:200:400 as at 100k, no new values after the fact) reaches recall@10 >= 0.95 at some `efSearch`. If a variant does not reach 0.95 by ef 400, S1 fails for it and that is the finding. Every row reports p50 and p99, `build_s`, the RSS split at the three points, `disk_bytes` and the reopen fields (graph: null, rule R-res 6). The flat tiers report the same, plus the F1 thresholds re-read at 1M with the 100k sweeps (SQ8 with fp32 rerank >= 0.99 recall@10 at some rerankFactor in 1:5:20:100:500; binary >= 0.95 at some rerankFactor in 10:50:200:500; the exact fp32 scan 1.0000), reported pass or fail, no claim. The comparison against the 100k rows is done by script (`scale_report.py`: rows of the same index and ctor at 100k and 1M, tag fix2 only, ratios of p50, p99, `build_s`, RSS anon, disk), descriptive, in `logs/scale-report.md`. `dbpedia1536m` (about 6.1 GB of float32): by the formula above it does not fit the laptop; its S1 reading waits for the mini plan. There is no `tier` or `ivf` group at 1M until the tier rules T1 to T3 have been read at 100k (the groups do not exist in `suite.sh` on purpose).

<a id="s2"></a><a id="scale-rules--s2-the-reload-equals-the-original"></a>
### S2: the reload equals the original
Every flat fix2 row (100k: `flat-res`, 1M: `flat-1m`) has `reload_equal` true and `reload_recall10` equal to `recall10` at 4 decimals. A failure is loud (R-res 5). A row that SHOULD exist and does not (a `recall_fail`, a killed job) counts as an S2 failure; `scale_report.py` expects 10 recall rows per flat dataset (1 NONE, 5 SQ8, 4 binary) and prints MISSING otherwise.

<a id="scale-rules--repetition-rule"></a>
### Repetition rule (DECISIONS #240)
Each configuration runs once (n=1) and is descriptive. A claim of 1.3x or more (for example "p50 at 1M is more than 1.3x what linear scaling predicts", or any memory or latency ratio between two configurations) needs 5+ runs per configuration; 3+ for 2x or more; fewer is "n=1, descriptive" and the report says so. RSS figures from one JVM per row are single readings of a process: two rows differing by less than 10 percent are not different. A change of these rules after the first fix2 or 1M row is a new experiment.

<a id="amendment-1"></a>
## Amendment 1 to the scale and resource rules (2026-11-07 21:02 KST, written before any fix2 or 1M run; the text above stays as written and is superseded only where named here)
Why: the user said the laptop has free memory and heavy work is fine (about 22 GiB available at 20:5x KST) and the heavy lane was opened by hand; the coordinator therefore allowed `dbpedia1536m` on the laptop's heavy lane when the formula gives `JOB_MEM_GB <= 16`, with the memory-mapped npy path if that brings it down. This supersedes three sentences above: "Memory-mapped npy reading was considered and NOT built ...", "The laptop limit is 12 GB ...", and, in S1, "`dbpedia1536m` ... does not fit the laptop; its S1 reading waits for the mini plan". Nothing else changes: R-res, S2, the repetition rule and the tag stay.
1. `--mmap 1` (suite.sh sets it for `dbpedia1536m` and its ground truth). `Datasets.load(name, n, nq, true)` maps `base.npy` in 1 GiB segments (a row never spans two) and `Datasets.row(i)` copies one row on demand into a fresh array (so an index may keep what it is given); `base` is null and the 5.74 GiB `float[][]` copy is not in the heap: B = 0 in the formula. Checked in `GraphIndex`: the graph tier keeps its own fp32 copy and `sq8=true` ADDS codes, so I (the index heap) does not shrink. The mapped pages are file-backed: they show up in `rss_*_file_mb` (up to the base size, 5.7 GiB) and are evictable page cache, NOT index memory; read `rss_*_anon_mb` for the index. The build reads the base once. The exact ground truth reads it 1000 times, so its job keeps the file in the cgroup's page cache: `Xmx 4g`, `MEMMAX = Xmx + 2 + ceil(mapped GiB)`. `Fix2Test` checks the mapped reader against the file (across the segment boundary at row 174762 for 1536 dims) and the ground truth through a mapped base against the heap path.
2. The laptop limit for a heavy-lane job is `JOB_MEM_GB <= 16`.
3. Sizing per group. `graph-1m` is the fp32 efSearch sweep plus the mixed run (I from the fp32 rows, ctor empty); the new group `graph-sq8-1m` is the `sq8=true` sweep (I from the sq8 rows), so the larger sq8 heap does not size the fp32 jobs. `graph-res` (100k) keeps fp32, sq8 and mixed (the larger of the two). The numbers, printed by `heap_formula.py` from the 100k rows of `results/recall.jsonl` (`--check suite.sh` asserts that the defaults in `suite.sh` equal them):

| group | dataset | n | mmap | B GiB (heap) | I GiB | live GiB | Xmx | MEMMAX | JOB_MEM_GB | NEED_GB | lane | fits the laptop (<= 16 GB) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| flat-res | sift128 | 100000 | no | 0.05 | 0.11 | 0.16 | 4g | 6G | 6 | 7 | normal | yes |
| flat-res | dbpedia768 | 100000 | no | 0.29 | 0.44 | 0.73 | 4g | 6G | 6 | 7 | normal | yes |
| flat-res | dbpedia1536 | 100000 | no | 0.57 | 0.84 | 1.41 | 4g | 6G | 6 | 7 | normal | yes |
| graph-res | sift128 | 100000 | no | 0.05 | 0.09 | 0.14 | 4g | 6G | 6 | 7 | normal | yes |
| graph-res | dbpedia768 | 100000 | no | 0.29 | 0.48 | 0.77 | 4g | 6G | 6 | 7 | normal | yes |
| graph-res | dbpedia1536 | 100000 | no | 0.57 | 0.98 | 1.56 | 4g | 6G | 6 | 7 | normal | yes |
| flat-1m | sift128m | 1000000 | no | 0.50 | 1.13 | 1.63 | 4g | 6G | 6 | 7 | normal | yes |
| graph-1m | sift128m | 1000000 | no | 0.50 | 0.73 | 1.22 | 4g | 6G | 6 | 7 | normal | yes |
| graph-sq8-1m | sift128m | 1000000 | no | 0.50 | 0.86 | 1.35 | 4g | 6G | 6 | 7 | normal | yes |
| flat-1m | dbpedia1536m | 1000000 | yes | 0.00 | 8.37 | 8.37 | 14g | 16G | 16 | 17 | heavy | yes |
| graph-1m | dbpedia1536m | 1000000 | yes | 0.00 | 7.91 | 7.91 | 13g | 15G | 15 | 16 | heavy | yes |
| graph-sq8-1m | dbpedia1536m | 1000000 | yes | 0.00 | 9.83 | 9.83 | 16g | 18G | 18 | 19 | heavy | NO |
| gt | sift128m | 1000000 | no | 0.50 | 0.00 | 0.50 | 4g | 6G | 6 | 7 | normal | yes |
| gt | dbpedia1536m | 1000000 | yes | 0.00 | 0.00 | 0.00 | 4g | 12G | 12 | 13 | heavy | yes |

4. Result. On the laptop (heavy lane where JOB_MEM_GB >= 8): `dbpedia1536m` `flat-1m` (JOB_MEM_GB 16, NEED_GB 17), `graph-1m` (15, 16), the ground truth (12, 13); `sift128m` all three groups and its ground truth (6, 7, not heavy). NOT on the laptop: `dbpedia1536m` `graph-sq8-1m` (JOB_MEM_GB 18 is above 16): `suite.sh` refuses it without `OWNVEC_ALLOW_BIG=1`. S1 for `dbpedia1536m` is read from `graph-1m` (fp32) and the F1 re-read from `flat-1m`; its sq8 variant waits for the mini plan. The sq8 variant of `sift128m` is in `graph-sq8-1m`. `scale_report.py` pairs rows by index, ctor and sweep value, so the group split does not matter to it.
5. A figure caveat for the memory columns of the mapped runs: `rss_after_build_file_mb` includes the mapped base pages, so a file figure of the 1536-d rows is not comparable with the 128-d rows, which hold the base in the heap (anon).

*Moved out of this place (old README): lines 140-142 (RUN) to [RUNBOOK.md#amendment-1--queue-lines](RUNBOOK.md#amendment-1--queue-lines); lines 143-145 (RUN) to [RUNBOOK.md#amendment-1--mini-plan](RUNBOOK.md#amendment-1--mini-plan); lines 146-148 (STATUS) to [CHANGELOG.md#amendment-1--not-verified](CHANGELOG.md#amendment-1--not-verified).*

<a id="tier-diagnosis"></a>
## Tier diagnosis rules T6 to T8, pre-registered BEFORE the diagnostic run (2026-11-07 21:37 KST; nothing of the group tier-diag has run when this is written)

Question: why is the tiered index 2 to 3.5 times slower than the plain graph tier at equal ef on sift128 100k (3.25 to 3.55x at ef 50 to 200) and slower still on dbpedia768 (4.33 to 4.85x at ef 50 to 200)? The code reading is `.notes/bench/research/own-vector-tier-latency-20261107.md` (sources: `src/tier/main/TieredIndex.java`, `src/harness/TierShims.java`, `Bench.buildPhase`). Evidence already in results/recall.jsonl, generated by `tier_diag_report.py --existing` (equal ef, equal recall, and both readings of T1):

<a id="tier-diagnosis--sift128-the-tier-against-the-graph"></a>
### sift128: the tier against the graph tier (rows already in the file; the latest row per key; graph = fp32, ctor empty)

| ef | tier recall | graph recall | tier minus graph | literal T1 (abs <= 0.01) | intended T1 (tier >= graph - 0.01) | tier p50 us | graph p50 us | p50 ratio at equal ef |
|---|---|---|---|---|---|---|---|---|
| 50 | 0.9979 | 0.9828 | +0.0151 | FAIL | pass | 441.2 | 124.2 | 3.55 |
| 100 | 0.9996 | 0.9967 | +0.0029 | pass | pass | 754.4 | 221.7 | 3.40 |
| 200 | 0.9999 | 0.9993 | +0.0006 | pass | pass | 1276.0 | 392.2 | 3.25 |

Equal recall (graph p50 interpolated at the tier's recall):

| tier ef | recall | tier p50 us | graph p50 us at that recall | ratio |
|---|---|---|---|---|
| 50 | 0.9979 | 441.2 | 300.4 | 1.47 |
| 100 | 0.9996 | 754.4 | 551.8 | 1.37 |
| 200 | 0.9999 | 1276.0 | 711.5 | 1.79 |

Both curves at fixed recall targets (each curve interpolated; n/a when the target is outside its measured range):

| recall | tier p50 us | graph p50 us | ratio |
|---|---|---|---|
| 0.98 | n/a | 121.5 | n/a |
| 0.99 | n/a | 174.7 | n/a |
| 0.995 | n/a | 209.7 | n/a |

<a id="tier-diagnosis--dbpedia768-the-tier-against-the"></a>
### dbpedia768: the tier against the graph tier (rows already in the file; the latest row per key; graph = fp32, ctor empty)

| ef | tier recall | graph recall | tier minus graph | literal T1 (abs <= 0.01) | intended T1 (tier >= graph - 0.01) | tier p50 us | graph p50 us | p50 ratio at equal ef |
|---|---|---|---|---|---|---|---|---|
| 50 | 0.9865 | 0.9598 | +0.0267 | FAIL | pass | 2196.4 | 452.7 | 4.85 |
| 100 | 0.9956 | 0.9841 | +0.0115 | FAIL | pass | 3705.2 | 802.9 | 4.61 |
| 200 | 0.9988 | 0.9948 | +0.0040 | pass | pass | 6266.2 | 1447.5 | 4.33 |

Equal recall (graph p50 interpolated at the tier's recall):

| tier ef | recall | tier p50 us | graph p50 us at that recall | ratio |
|---|---|---|---|---|
| 50 | 0.9865 | 2196.4 | 947.5 | 2.32 |
| 100 | 0.9956 | 3705.2 | 1702.1 | 2.18 |
| 200 | 0.9988 | 6266.2 | n/a | n/a |

Both curves at fixed recall targets (each curve interpolated; n/a when the target is outside its measured range):

| recall | tier p50 us | graph p50 us | ratio |
|---|---|---|---|
| 0.98 | n/a | 743.8 | n/a |
| 0.99 | 2776.7 | 1158.3 | 2.40 |
| 0.995 | 3605.7 | 1511.1 | 2.39 |

Reading of the code (a prediction, not a rule): the 100k base is built by `add()` calls faster than any graph build, so the tail sits at the back-pressure limit `hardTailFactor x max(tailLimit, smallLimit)` (8000 at the default) and every seal takes about that many rows; the merge runs only when no seal is due, so the build ends with 14 seals (2000, twelve of 8000, 2000), then merges the seven smallest into one segment: PREDICTED layout 8 segments, seven of about 8000 rows and one of about 44000. Every query runs a full beam of `ef` rows in each segment (ef is not divided), merges the S x 10 hits, and returns 10; the recall rows are taken after `sealNow()` with an empty tail and no deletes, so the tail scan (H2) and the floor-map filter (H3) are not on that path, and H4 (a different meaning of ef) is settled: same beam, S times the budget. The prediction is checked by the `tier_segments` and `tier_segmentSizes` columns of the first rows; if it is wrong, the section of the research note says so.

*Moved out of this place (old README): lines 203-209 (LOG) to [CHANGELOG.md#tier-diagnosis--what-was-added](CHANGELOG.md#tier-diagnosis--what-was-added).*

<a id="t6"></a><a id="t7"></a><a id="t8"></a><a id="tier-diagnosis--rules"></a>
### Rules (all descriptive, n=1 per arm; DECISIONS #240: 5+ runs per arm before any claim of 1.3x or more)

A row is VOID (left out of the verdicts, the report marks it) unless `tier_segments` equals the arm's intended count, `tier_tailSize` equals its intended tail, and `tier_failures` is 0.

T6 (forced full merge): on sift128 at ef 50 and at ef 100, the natural tier after `mergeNow()` (one sealed segment, `tier_segments` = 1) has p50 within 1.3 x of the plain graph tier's p50 at the same ef AND recall within 0.01 (absolute) of the graph tier's. The sealed form of the graph is a control reading (it removes the live-versus-sealed difference); the rule is evaluated against the plain graph tier as written. dbpedia768 is reported with the same arithmetic, not as a rule.

T7 (segment count): p50 and recall at ef 50 and 100 for S = 1, 2, 4, 8, 16, 50 segments of n / S rows. Reported: the table, the least-squares line p50 = a + b x S with R^2, and the largest S whose p50 is within 1.3 x of the S=1 p50. No threshold; this decides N of the merge policy below.

T8 (exact tail): on the single-segment tier, p50 with an empty tail (the T7 S=1 arm) against p50 with 2000 rows in the exact tail (`sealEvery = n - 2000`, `noFinalSeal=true`), at ef 50 and 100, with the difference in microseconds and in nanoseconds per tail vector. For H2, which assumed 30 to 60 us.

Equal recall (reading, no threshold): for every arm the report gives p50 against the graph tier's p50 interpolated at the arm's own recall (n/a outside the measured range) next to the equal-ef ratio, because the tier buys extra recall with the same ef.

Reading, written before the rows:

- If T6 holds, the overhead is the segment count, and the fix is a merge policy that keeps the count low, not a redesign. Policy (size-tiered): after every seal, merge when more than N segments exist, or when the sum of the segments other than the largest exceeds X percent of the largest; merge the small ones into the largest. Proposed starting values N = 2 and X = 25, N to be corrected to the largest S that T7 shows within 1.3 x of S=1. The cost to measure afterwards (a separate study, not this one): the rebuild of the largest segment (write amplification roughly 1 / X per insert) and `ins_p99_us` and `q_p99_us` during a merge in the mixed workload (T3).
- If T6 fails, the overhead is in the fan-in (a fixed cost per query beyond the beams: result merge, per-segment setup) or in the tail, and needs a design change; T7's intercept a and T8's difference say which. If a is large at S=1 relative to the graph tier, look at the sealed form of the graph (control arm) first: a difference there is the sealed layout, not the tier.
- Either way no default is changed from these rows (DECISIONS #240).

*Moved out of this place (old README): lines 228-231 (STATUS) to [CHANGELOG.md#tier-diagnosis--not-verified](CHANGELOG.md#tier-diagnosis--not-verified).*

<a id="i1"></a><a id="i2"></a><a id="i3"></a><a id="i4"></a><a id="ivf-rules"></a>
## IVF rules (pre-registered BEFORE the IVF re-run; the first IVF pass of 2026-11-07 21:44 to 21:47 KST had no rules and is EXPLORATORY: nprobe 1, 4, 8 were clamped to 10 by the shim, and the thresholds below were chosen after looking at that pass)

First-pass IVF rows (index `ivf`, no `harness` column, `ts` 2026-11-07 21:44 to 21:47 KST) are EXPLORATORY, and the three clamped rows per dataset (nprobe 1, 4, 8: recall10 0.7907 on sift128, 0.8163 on dbpedia768, 0.8021 on dbpedia1536, equal p50 within each dataset) are INVALID as those nprobe values, because each ran as nprobe 10; the old rows stay in the file, the re-run adds new ones.

Written 2026-11-07 21:53 KST, before `ownvec-ivf-fix4-test` and the three re-armed IVF queue lines have run. A rule change after a run is a new experiment. All rows are n=1 and descriptive (DECISIONS #240: 5+ runs per arm before any claim of 1.3x or more); the rules are thresholds on single rows, not claims.

- I1: recall@10 `>= 0.95` at some nprobe `<= 128` on each of sift128, dbpedia768 and dbpedia1536 (100k). The lowest nprobe that reaches it is reported per dataset. The first pass at nprobe 64 (a valid row) had 0.9461 on dbpedia768 and 0.9344 on dbpedia1536, which is why the sweep now runs to 128.
- I2: `fresh_hit_rate` = 1.000 in the mixed run (500 of 500) on each dataset.
- I3: mixed `ins_p99_us` is reported against the 50 us bar of T3. The first pass saw 27, 155 and 360 us (sift128, dbpedia768, dbpedia1536): an IVF insert ranks all centroids, so its cost grows with nlist x dim. Descriptive, no pass or fail.
- I4: the nprobe curve is strictly increasing in recall and in cost (`p50_us`) for nprobe 1 to 8: the rows for 1, 2, 4 and 8 must differ. This is the check that the shim bug is gone.

*Moved out of this place (old README): lines 243-249 (LOG) to [CHANGELOG.md#ivf-rules--what-was-changed](CHANGELOG.md#ivf-rules--what-was-changed); lines 250-253 (STATUS) to [CHANGELOG.md#ivf-rules--not-verified](CHANGELOG.md#ivf-rules--not-verified).*

<a id="tier-policy"></a>
## Tier policy rules T9 to T12 (pre-registered BEFORE the policy run; thresholds chosen after the sift128 diagnostic and before any policy row)

Written 2026-11-07 22:07 KST. No row of the group `tier-policy` exists and none has run when this is written. The dbpedia768 diagnostic (`ownvec-dbpedia768-tier-diag`) had not finished (no `logs/tier-diag-dbpedia768-report.md` yet), so the thresholds come from the sift128 diagnostic only; dbpedia768 is read with the same rules, and a change of a rule after the first policy row is a new experiment. Every figure below is n=1 per arm and descriptive (DECISIONS #240: 5+ runs before any claim of 1.3x or more).

<a id="tier-policy--the-question-and-its-four-parts"></a>
### The question and its four parts
The user's design question: can the tier match the plain graph while staying fresh and cheap to maintain? Q1: which cap on the segment count N (1, 2, 3, 4, 8 = current) keeps query p50 within 1.3x of the graph at equal recall. Q2: what that costs in maintenance: write amplification (vectors rewritten by merges per vector added), merge time, insert p99 and query p99 during seals and merges, in the 500-turn mixed workload and in a heavier insert-rate phase (20 inserts then 4 queries per turn, 300 turns; the back-pressure waits matter there). Q3: the tail size (250, 500, 1000, 2000) and the tail kernel (exact fp32 scan against the SQ8 flat kernel). Q4: an alternative that avoids merging, the beam split across segments by size (`ef_s = max(k, ceil(ef x size_s / n))` per segment instead of a full beam in each), at S = 4 and 8.

<a id="tier-policy--evidence-from-the-sift128-diagnostic"></a>
### Evidence from the sift128 diagnostic (`logs/tier-diag-sift128-report.md`, rows tagged fix3, n=1; every figure below was checked against that file by script when this section was written)
- T6 holds: after a forced merge into one segment the tier's p50 is 0.85x the live graph at ef 50 and 100 (1.02x and 1.03x the sealed graph); the cost of the tier is the segment count, not a fixed per-query cost.
- T7: p50 is about 143.5 + 52.16 x S us at ef 50 (R^2 0.992). At equal recall against the graph curve: S=2 costs 1.04, 1.07 and 1.06x (ef 20, 50, 100), S=4 costs 1.57, 1.46 and 1.57x, S=8 costs 2.21, 1.87 and 1.72x.
- T8: an exact tail costs 25.1 ns per vector at ef 50 and 26.6 ns at ef 100 (about +50 us at 2000 vectors, about half of a 100 us query).
- The natural layout of the default build left 6 segments (8000;8000;8000;8000;42023;25977; 14 seals, 2 merges, 13656 back-pressure waits).
These readings set the shape of this experiment: a cap of 2 is the candidate (S=2 is the only count near 1.3x), and the open question is what holding the cap costs.

*Moved out of this place (old README): lines 268-274 (LOG) to [CHANGELOG.md#tier-policy--what-was-added](CHANGELOG.md#tier-policy--what-was-added).*

<a id="tier-policy--arms"></a>
### Arms (suite group `tier-policy`; one build per arm; ef 20:50:100:200 as the search-time setter `efSearch`; the graph control sweeps 20:50:100:200:400:800 so the equal-recall interpolation reaches the tier's recall; N = 100000)
| arm | ctor | intended segments | intended tail |
|---|---|---|---|
| graph tier (control) | none | | |
| default config | none (cap 8, mergeFan 4, 50k/s merges) | 1 to 8 | 0 |
| cap 1, 2, 3, 4, 8 | `maxSegments=N,mergeFan=2,mergeRatePerSec=0` | N | 0 |
| S=2 forced, tail 0 (baseline of T11) | `TD,sealEvery=n/2` | 2 | 0 |
| S=2 forced, tail T, kernel K, T in 250, 500, 1000, 2000, K in fp32, sq8 | `TD,sealEvery=(n-T)/2,noFinalSeal=true,tailKernel=K` | 2 | T |
| S=4 and S=8, full beam | `TD,sealEvery=n/S` | S | 0 |
| S=4 and S=8, split beam | `TD,sealEvery=n/S,splitBeam=true` | S | 0 |
`TD` is `tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0` as in tier-diag (the shim then seals by hand, so the layout is exactly the one the knobs make). The tail arms use the cap-2 SHAPE built by forced seals (two segments of (n-T)/2 rows, T rows in the exact tail), so the tail size is exact; the policy-built cap-2 layout is the "cap 2" arm. Mixed arms (rows in `mixed.jsonl`): caps 2 and 4 (`maxSegments=N,mergeFan=2`) and 8 (the default config), each at tailLimit 2000 (default) and 500, each in two phases: 500 turns of 1 insert then 4 queries, and the heavier phase of 300 turns of 20 inserts then 4 queries (so 12 mixed rows per dataset). The mixed arms keep the default merge throttle (50k/s); the recall arms of the caps run unthrottled (same layout, shorter build). A mixed row is the 500-turn phase at tailLimit 2000 only if no seal happens in it (500 inserts stay in the tail); the heavier phase and tailLimit 500 are the rows that exercise seals and merges.

<a id="t9"></a><a id="t10"></a><a id="t11"></a><a id="t12"></a><a id="tier-policy--rules"></a>
### Rules (all descriptive, n=1 per arm; thresholds fixed here)
A recall row is VOID (shown, left out of every verdict) unless `tier_segments` is inside the arm's intended range, `tier_tailSize` equals the intended tail, and `tier_failures` is 0. A mixed row is VOID unless `tier_failures` is 0, `loop_adds` equals turns x inserts per turn, and for caps 2 to 4 `tier_start_segments` equals the cap.
- T9 (the cap): at `maxSegments` 2, on sift128 AND dbpedia768, at ef 50 and ef 100: recall at equal ef not below the graph tier's by more than 0.01, AND p50 at equal recall (the graph curve interpolated at the arm's own recall) at most 1.3x the graph tier's. A point whose recall lies outside the graph curve has no ratio and is reported as incomplete, never as a pass. Q1 is read from the same arithmetic at caps 1, 2, 3, 4 and 8: the largest cap that holds at both ef.
- T10 (maintenance, mixed workload, caps 2, 4 and 8; the verdict is about cap 2): in the 500-turn and the heavier phase, at tailLimit 2000 AND 500: `fresh_hit_rate` is 1.000 (the vector inserted last in a turn is found by that turn's first query, also across a seal or merge), `q_p99_us` is at most 2.0x the tier's own quiet p99 (`p99_us` at ef 100 of the same cap's recall arm, the default arm for cap 8), `ins_p99_us` is at most 50 us. Write amplification (`loop_mergeWriteAmp`, `loop_totalWriteAmp`, and the build's `tier_mergeWriteAmp`), the longest merge, the loop's seals and merges, and the back-pressure waits (`loop_backpressureWaits`) are REPORTED with no bar, because the right bar depends on the insert rate of the user; the p99 per phase (quiet, seal, merge) is reported next to them.
- T11 (the tail): p50 cost per tail vector for fp32 against sq8 (difference to the S=2 tail-0 arm, in us and ns per vector, at ef 50 and 100): descriptive. A tail size is picked only after T9 and T10 hold; nothing is picked by this study.
- T12 (splitBeam): recall and p50 against the graph at equal recall at S=4 and 8, split against full beam: report only, no bar (a design alternative, not a candidate until measured).

<a id="tier-policy--the-reading-written-before-any-row"></a>
### The reading, written before any row
- If T9 and T10 hold at maxSegments 2 on both datasets, and write amplification at cap 2 is not above about 3 (taken as `loop_mergeWriteAmp` of the heavier phases at tailLimit 2000 and 500; either above 3 counts) and `ins_p99_us` stays inside the bar: the proposed default policy is CAP 2 (`maxSegments=2`, `mergeFan=2`, size-tiered: merge the two smallest segments whenever a third appears), and the tier is feasible at the latency of the plain graph.
- If write amplification at cap 2 is above about 3, or `ins_p99_us` breaks the bar, or a T10 bar fails: the next option is cap 3 or 4 combined with splitBeam (T9 per cap and T12 say which), which is a new experiment with its own rules.
- If T9 fails at cap 2: Q1 names the largest cap that holds, and the policy question stays open.
- Mechanism, for reading the write amplification: with cap 2 and `mergeFan` 2 every seal after the second merges the new tail segment with the accumulated small segment, so the vectors rewritten per seal are the size of that small segment plus the tail; the heavier phase inserts 6000 vectors, so it sees only the first merges of a cycle and may understate the steady state. The numbers decide, this is not a prediction of them.
- n=1 everywhere. Before any claim of 1.3x or more, rerun 5+ times: the cap 1 to 4 recall arms at ef 50 and 100 (T9 decision cells, both datasets), the cap-2 mixed rows (T10) and, if a tail size is picked, its tail arm.

*Moved out of this place (old README): lines 301-303 (RUN) to [RUNBOOK.md#tier-policy--queue-lines-and-the-generated-report](RUNBOOK.md#tier-policy--queue-lines-and-the-generated-report); lines 304-306 (STATUS) to [CHANGELOG.md#tier-policy--not-verified](CHANGELOG.md#tier-policy--not-verified).*

<a id="tier-p99"></a>
## Tier p99 under heavy inserts: rules T13 to T16 (pre-registered BEFORE the run)

Written 2026-11-07 22:51 KST. No row tagged `own-vector-20261107-fix6` exists and nothing of the group `tier-p99` has run when this is written. The figures about the finding are from `logs/tier-policy-sift128-report.md` (n=1 per row, fix5; every number was checked against that file by script when this section was written); the dbpedia768 policy report had not been written yet (the policy run was still in its recall arms); it is read with the same rules when it exists. Everything in the arms below is descriptive at n=5 per arm.

<a id="tier-p99--the-finding-to-explain"></a>
### The finding to explain
In the heavy phase (300 turns x 20 inserts, 4 queries per turn, sift128 100k, 1200 timed queries) the tier's query p99 is above its own quiet p99 (the same cap's recall arm at ef 100): cap 2, tail 2000: 2489.4 us against 336.6 us (7.40x); cap 2, tail 500: 2110.5 us (6.27x); cap 4: 6.12x (tail 2000) and 2.96x (tail 500); cap 8, the default: 2.14x (tail 2000) and 3.35x (tail 500). The per-phase split is odd: cap 2, tail 500 has a quiet-labelled p99 of 16609 us while seal says 494 and merge 1081; cap 2, tail 2000 has quiet 2299, seal 3457, merge 811. The 500 x 1 phase at cap 2, tail 2000 sees no seal at all and still has q p99 / quiet 2.00 (674.1 against 336.6 us). Insert p99 is at most 24.8 us in all 12 rows and `fresh_hit_rate` is 1.000.

<a id="tier-p99--what-the-code-and-the-rows-say"></a>
### What the code and the rows say before any run (facts, not results)
- Loop length and sample count: the four cap-2 mixed rows ran their loop in 0.56 to 0.64 s (`loop_s`), so the p99 of 1200 queries is the 12th worst sample, while the quiet reference (the recall arm of that cap, 3 passes of 1000 queries, p99 the 30th worst) comes from another phase of another JVM state (JIT, heap, empty tail). The comparison itself is therefore one of the suspects (HE).
- Build threads: `Config.defaults().buildThreads` is `min(4, cpus - 1)`, 3 on the 4 pinned cores (rows say `cpus` 4). Every seal and every merge starts that many NEW threads (`tiered-build-N`, no pool) next to the worker and the query thread: four runnable threads on four cores while a build runs, before the JIT and GC threads.
- Throttle: `mergeRatePerSec` (default 50000) applies to merges only (`build(..., throttle=true)`); seals are unthrottled. The default is above the unthrottled merge speed of every build the reports show: 68000 merged vectors in 4068 ms (16.7k per second) in the sift128 diagnostic, 68000 in 27077 ms (2.5k per second) in the dbpedia768 diagnostic, 100000 in 9493 ms (10.5k per second) for the cap-2 build of the policy run. So the default never throttles anything.
- Locks: the query path takes no lock; `add` takes `mu` (short); a seal holds `mu` to freeze the tail and to publish; the swap is one volatile write of an immutable view.
- The label: `activity` is 1 from the start of `doSeal` to its end and 2 for a merge, so a query labelled quiet cannot sit in the middle of a task. More than 12 queries above 16 ms in a 1200-query loop labelled quiet therefore points at something between tasks (collections of the builds' garbage, JIT work queued by a build, safepoint waits) or at something no label sees. The classification below does not use the label.
- The tail: the exact tail is empty during warm-up (so its scan path is first used inside the loop) and grows by 20 per turn up to `tailLimit` plus what arrives while a seal runs (hard limit 4 x `tailLimit`): about 2500 vectors at tail 500, up to 6000 at tail 2000, at 25 ns per vector (T8).

<a id="tier-p99--hypotheses-and-the-measurement-that"></a>
### Hypotheses and the measurement that settles each
| id | hypothesis | settled by |
|---|---|---|
| HA | the build threads (3 of 4 cores) compete with the query thread for CPU or memory bandwidth | arms `bt1`, `bt2`, `thr1`, `thr2`, `sthr` against their baseline; `loop_cores_busy` (process CPU seconds over loop seconds, 3.5 or more means saturation); the relative risk of a task overlap (T14) |
| HB | JVM GC pauses from the insert path and the segment builds | GC pauses overlapped with slow queries (T14 b, collector pauses and other safepoints counted apart); `gc_count_loop`, `gc_ms_loop`; arm `nogc` (a 2 GB young generation: no collection in the loop); arm `gcpar` |
| HC | the swap, or the first query after it, pays a cold-cache or lock cost | the first up to 5 loop queries after each task end (within 10 ms), their median over the quiet p50; 2.0 or more supports HC |
| HD | the exact tail grown between seals costs more than T8 says | arm `nomaint` (the tail grows to 6000, nothing else runs); the post-quiet p99 over the pre-quiet p99 (the state without any activity); the median latency of queries that overlap nothing, by third of the loop |
| HE | measurement artifact: the 12th worst of 1200, the racy label, the reference from another phase | the in-JVM quiet baseline (3000 timed queries of the same JVM, same timing code, before the first insert); p99.9, max and the fraction above 2x quiet p99 per run; classification by interval overlap and not by `activity()`; arm `dry` (the harness floor) |
| HF (added) | JIT warm-up of the tail scan and the multi-list merge, first used inside the loop | the share of slow queries in the first 10 percent of the turns (10 percent expected when there is no warm-up effect); `jit_ms_loop` |
| HG (added) | the query kinds differ: query 0 of a turn is a perturbed base vector, 3 of 4 are test queries | the p99 of the j=0 queries against the others, per run |

*Moved out of this place (old README): lines 333-340 (LOG) to [CHANGELOG.md#tier-p99--what-was-added](CHANGELOG.md#tier-p99--what-was-added).*

<a id="tier-p99--arms"></a>
### Arms (suite group `tier-p99`; every arm is the heavy phase, 300 x 20 inserts, in 5 FRESH JVMs; CAP2 is `maxSegments=2,mergeFan=2`; 65 runs per dataset)
| arm | ctor and JVM flag | question |
|---|---|---|
| `c2t2000` | CAP2 | T13: cap 2, one seal and no merge in the loop |
| `c2t500` | CAP2,tailLimit=500 | T13: cap 2, 4 seals and a merge |
| `c8t2000` | default config | T13: cap 8 (the current default) |
| `c8t500` | tailLimit=500 | T13: cap 8, tail 500 |
| `nomaint` | forced layout of two segments of n/2 rows (`tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0,sealEvery=n/2`), nothing runs in the loop | T15: maintenance off; HD, HF, HE |
| `dry` | the same and `--dryInserts 1` | T15: no index activity at all, the harness floor (HE, HG) |
| `bt1`, `bt2` | CAP2,tailLimit=500,buildThreads=1 or 2 (default 3) | T15: HA |
| `thr1`, `thr2` | CAP2,tailLimit=500,mergeRatePerSec=R1 or R2 | T15: HA, merge throttle |
| `sthr` | CAP2,sealRate=S1 (tail 2000: one seal, no merge) | T15 (added): HA, seal throttle, baseline `c2t2000` |
| `gcpar` | CAP2,tailLimit=500 and `-XX:+UseParallelGC` | T15: HB, other collector (JDK 25 default is G1) |
| `nogc` | CAP2,tailLimit=500 and `-Xmn2g` | T15 (added): HB, no collection in the loop |
The controls use cap 2 with tailLimit 500 (seals and a merge both occur) except `sthr`. Throttle values (from the build throughput the diagnostic reports, checked by `tier_p99_report.py --check suite.sh`): the merge speed of the natural build is merged vectors over merge seconds in `logs/tier-diag-<ds>-report.md` (sift128 16.7k per second, dbpedia768 2.5k per second) and the seal speed is sealed vectors over seal seconds (25.3k and 4.9k per second); R1 = 0.5 and R2 = 0.25 of the merge speed, S1 = 0.5 of the seal speed, rounded to 2 significant figures: sift128 8400, 4200 and 13000; dbpedia768 1300, 630 and 2500.

<a id="t13"></a><a id="t14"></a><a id="t15"></a><a id="t16"></a><a id="tier-p99--rules"></a>
### Rules (pre-registered; all descriptive, n=5 per arm)
A run is VOID (shown, left out of every verdict) unless: `tier_failures` 0, the trace has 3000 pre, 1200 loop and 3000 post lines, `cpus` 4, the GC log exists and its clock calibration window is not negative, and (non-dry) `loop_adds` 6000 and `fresh_hit_rate` 1.000; `tier_start_segments` 2 for the cap-2 and forced arms; no seal or merge in the loop for `nomaint` and `dry`; `cfg_buildThreads`, `cfg_mergeRatePerSec` and `cfg_sealRatePerSec` equal to the arm's value; `gc_beans` starting with `PS` for `gcpar`; `gc_count_loop` 0 for `nogc`.
- T13 (the claim): per run, the ratio is the loop p99 over the quiet_pre p99 of the same JVM (percentile = sorted[ceil(p x n) - 1] as the harness). Reported per arm: the distribution of q p99, p99.9, max and the fraction of loop queries above 2x the quiet p99 (the loop p99 is above 2x quiet exactly when more than 1 percent, 13 or more of 1200, are above it). "The tier's p99 under the heavy phase is above 2x quiet" holds for an arm only if at least 4 of its 5 valid runs have a ratio above 2.0 (DECISIONS #240: a claim of 2x and more needs 5+ runs per arm); "not above" holds if at least 4 of 5 are at or below 2.0; otherwise the arm is `split` and nothing is claimed; fewer than 5 valid runs means no verdict. The T10 reference (recall arm p99) is replaced by the in-JVM baseline and is not used here.
- T14 (attribution): a slow query is one above 2x the quiet p99 of its own run. Each is labelled by time overlap (tolerance 200 us each side) with (a) a seal or merge interval of the task log, (b) a VM pause of the GC log (collector pauses and other safepoints, counted apart), (c) neither. Reported per arm, pooled over the valid runs: the slow count, the exclusive classes (a only, b only, a and b, c) and the three shares (a = a only plus both, b = b only plus both, c). Because a task overlaps a large part of the loop, the evidence beyond the share is the relative risk (P(slow | overlap) over P(slow | no overlap)) and the base rate of overlap, both printed; the same table has HC (first queries after a swap), HD (p99 of the queries that overlap nothing over the quiet p99), HF (share of slow queries in the first 10 percent of the turns) and HG (j=0 against the other queries).
- T15 (controls on cap 2, same 5-run protocol, each compared with its baseline by status and median ratio): the arms of the table above. A control only counts if its row proves the knob in force.
- T16 (the fix, in advance; the report computes it from the rows). Take the cap-2 baselines. (1) If neither `c2t2000` nor `c2t500` is `above` (4 of 5 runs above 2.0x): the bar was too strict or the T10 figure was one draw, T10 is re-read with the new statistics (in-JVM quiet p99, p99.9, max, fraction above 2x), no fix. (2) If a baseline is `above` and `dry` is also `above`: HE, the loop and the harness make the excess, no tier fix, T10 is re-read against the `dry` ratio. (3) If `nomaint` is `above`: state or loop, not maintenance (HD, HF, HE), read the post-quiet and first-10-percent columns. (4) Otherwise maintenance activity is involved, and the pooled slow queries of the `above` baselines decide: if (c) is 50 percent or more, the bar was too strict (as in 1); if (b) is 50 percent or more and `nogc` is at or below 2.0x in 4 of 5 runs, the next change is the allocation that drives the young collections: the candidates by code reading are the segment builds (`GraphIndex.add` garbage, 3 threads), the `Segment` constructor (`Integer[]` sort), `add` (`clone`, `Rec`, two boxed `Long`s in the `ConcurrentHashMap`, the `Probe` record) and, per query, the hit lists and `mergeTopK` arrays; `q_alloc_p50_b`, `loop_alloc_mb` and the dry arm split query, insert and build volume, and one JFR allocation profile of `c2t500` (`jdk.ObjectAllocationSample`, `jfr print --stack-depth 64`, the timed loop only) is queued as a NEW line only then, not part of this study; if (b) dominates but `nogc` does not remove the excess, the pause is not the cause or not a collection; if (a) is 50 percent or more with a relative risk of 2.0 or more, the throttle or thread count that brings q p99 to at most 2.0x quiet in 4 of 5 runs (among `bt1`, `bt2`, `thr1`, `thr2`, `sthr`) is the proposed default, the one with the smallest longest-task time if several do; if none does, a combination is a new experiment. HC (first queries after a swap at 2.0 or more of the quiet p50) would add a warm-up of the new segment before the swap as its own change.
- Rerun with more runs (10+): every arm that is `split` or has a median ratio between 1.5 and 2.5, and every arm a fix is read from.

*Moved out of this place (old README): lines 365-367 (RUN) to [RUNBOOK.md#tier-p99--queue-lines-run-time](RUNBOOK.md#tier-p99--queue-lines-run-time); lines 368-370 (STATUS) to [CHANGELOG.md#tier-p99--not-verified](CHANGELOG.md#tier-p99--not-verified).*

<a id="tier-layout"></a>
## Tier layout rules T17 to T20 (pre-registered BEFORE the run; thresholds chosen after the sift128 and dbpedia768 policy reports)

Written 2026-11-07 23:30 KST. No row tagged `own-vector-20261107-fix7` exists and nothing of the group `tier-layout` has run when this is written. Both policy reports exist (`logs/tier-policy-sift128-report.md`, `logs/tier-policy-dbpedia768-report.md`, fix5, n=1 per row) and every figure quoted from them below was generated from those files by script when this section was written. Everything is descriptive at n=1 per arm until repeated (DECISIONS #240, rule T20).

<a id="tier-layout--the-question-and-what-the-policy"></a>
### The question and what the policy reports say
p50 at equal recall against the graph tier (ef 50 and ef 100): sift128: cap 1 0.83 and 0.87, cap 2 0.97 and 0.96, cap 3 1.20 and 1.19; dbpedia768: cap 1 0.93 and 0.93, cap 2 1.45 and 1.43, cap 3 1.94 and 1.86. So only cap 1 holds on both datasets, and cap 1 rebuilds the whole index at every seal. The split beam (T12, equal-size segments S = 4 and 8) gave p50 of 0.21 to 0.38 of the full beam but recall lower by 0.016 to 0.085, and at equal recall it was no better than the full beam; it was never tested on an unbalanced layout, where the small segment gets about the minimum beam (k = 10) and costs almost nothing while the big segment keeps nearly the full beam. The exact fp32 tail costs 25.1 to 35.1 ns per vector at 128 dimensions and 84.2 to 105.6 ns at 768 (T11). The write amplification of cap 2 in the heavy phase (0.33 to 1.69 in total) counted only the tasks that finished inside a loop of 0.56 to 0.64 s (section "Tier p99 under heavy inserts"), so it is a lower bound of the steady state, and the cap 1 write amplification was not measured in the mixed arms.

Q-A: with one big sealed segment (n - m rows) plus one small segment (m rows), m in 250, 500, 2000, 10000, 50000 (n = 100000), does the full beam or the split beam give p50 at equal recall within 1.3x of the plain graph on sift128 and dbpedia768 (dbpedia1536 once those two show it), and what recall does the split beam cost? Q-B: a size-ratio merge trigger (merge the small segments into the largest when their summed live rows exceed X times the live rows of the largest, X in 0.02, 0.05, 0.10, 0.25, with the exact tail in front): write amplification, merge time per merge, merge count, insert p99, query p99 during merges, and the query p50 over the heavy phase and a long phase. Q-C: cap 1 (merge into the big segment at every seal) as the baseline of Q-B: the maintenance price of the layout that always holds.

*Moved out of this place (old README): lines 380-399 (LOG) to [CHANGELOG.md#tier-layout--what-was-added](CHANGELOG.md#tier-layout--what-was-added).*

<a id="tier-layout--arms"></a>
### Arms (suite group `tier-layout`; rows `recall.jsonl` and `mixed.jsonl`; one JVM per arm; n = 100000; ef 20:50:100:200 as the search-time setter on one build per recall arm, the graph control sweeps 20:50:100:200:400:800)
| arm | ctor | intended |
|---|---|---|
| graph tier (control) | none | |
| (n - m, m) full beam, m in 250, 500, 2000, 10000, 50000 | `TD,sealEvery=n-m` | segments n-m;m, tail 0 |
| (n - m, m) split beam | `TD,sealEvery=n-m,splitBeam=true` | the same |
| one big segment plus an exact tail of m, m in 250, 500, 2000, 10000 (the fallback of T19) | `TD,sealEvery=n-m,noFinalSeal=true` | segments n-m, tail m |
| `cap1-tT-h`, T in 500, 2000: cap 1 baseline, heavy phase | `maxSegments=1,mergeFan=2,mergeRatePerSec=0,mergeAll=true,tailLimit=T` | start [n] |
| `xX-tT-h`: size-ratio trigger, heavy phase (300 turns x 20 inserts), X in 0.02, 0.05, 0.10, 0.25 | `maxSegments=2,mergeFan=2,mergeRatePerSec=0,mergeAll=true,mergeTriggerRatio=X,tailLimit=T` | start [n] |
| `xX-tT-L`: the same, long phase (3000 turns x 20 inserts; 5300 for X = 0.25, so that 3 merges into the big segment happen: (1.25^3 - 1) n = 95300 inserts) | the same | start [n] |
`TD` is `tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0` as in tier-policy. The mixed arms run `--insertsPerTurn 20 --p99 1 --insertRate R --settleMs 1800000 --loopStatsAfterSettle 1`, 4 queries per turn, the base is merged into one segment first (`mergeAll=true`, start layout [n] with an empty tail), merges are unthrottled (the default 50k per second throttle never acted in the earlier runs), cap 1 only in the heavy phase (its cost per seal is known in advance, a long phase would take hours on dbpedia768). The long arms run last: a truncated run loses them first.

<a id="t17"></a><a id="t18"></a><a id="t19"></a><a id="t20"></a><a id="tier-layout--rules"></a>
### Rules (pre-registered; all n=1 per arm)
VOID rows: a recall row is dropped from every verdict (the report shows it) unless `tier_segmentSizes` equals the intended layout exactly (oldest first), `tier_tailSize` the intended tail and `tier_failures` is 0. A mixed row is VOID unless `tier_failures` is 0, `loop_adds` is turns x 20, `tier_start_segmentSizes` is n with an empty tail, `cfg_tailLimit`, `cfg_maxSegments` and `cfg_mergeTriggerRatio` are the arm's, `insert_rate` is the dataset's rate, `loop_stats_after_settle` is 1, the settle did not time out, the trace exists and, in the long phase, `loop_bigMerges` is at least 3.

- T17 (the claim, Q-A): on sift128 AND dbpedia768, for every m in 250, 500, 2000, 10000 (m up to 10 percent of n) the SPLIT-beam layout (n - m, m), at ef 50 and ef 100: recall at equal ef not below the graph tier's by more than 0.01, AND p50 at equal recall (the graph curve interpolated at the arm's own recall; a point outside the curve is incomplete, never a pass) at most 1.3x the graph tier's. The full beam on the same layout is reported next to it with the same arithmetic and no bar; m = 50000 is reported outside the claim. The report also names the largest m for which the split beam holds with every smaller m also holding, and tabulates the recall the split beam costs (split minus full, same layout and ef).
- T18 (maintenance, Q-B, long phase, both tails; the claim is X = 0.10, the other X use the same arithmetic): per row `fresh_hit_rate` is 1.000, `ins_p99_us` is at most 50 us, and the query p99 during a merge is at most 2.0x the quiet p99 of the same arm measured in the same JVM (`quiet_pre_p99_us`, 3000 queries before the first insert, the baseline method of T13). A query is "during a merge" when its interval overlaps a merge interval of the task log (kind 2) within 200 us; at least 100 such queries are needed, fewer is incomplete. T18 holds at X on a dataset when every valid long row of both tails passes. Write amplification has NO bar in T18 (the right bar depends on the insert rate): it is reported, with the cap 1 arm of the same tail as the baseline, as rebuilt vectors per 1000 inserts and as the extra against cap 1, together with merge time per merge (mean and longest, from the task log), merge count, merges into the big segment, back-pressure waits, settle seconds and the worker's busy share (seal plus merge milliseconds over loop plus settle seconds). The bar the PROPOSED default must meet, in terms of the user: at the registered insert rate the rebuilds of 1000 inserts must fit in 0.8 of the time 1000 inserts take to arrive, that is, at most 0.8 x merge speed x (1000 / rate) rebuilt vectors per 1000 inserts, which is about 19,000 on sift128 (400 inserts per second; merge speed 9,500 vectors per second from the cap 1 build of the sift128 policy report) and about 14,000 on dbpedia768 (100 per second, 1,700 per second), with a worker busy share of at most 0.8 and no back-pressure wait. The prediction table above, read against these two numbers, says before any row which arms can keep up; a size-ratio default whose predicted cost is above the bar would need a lower insert rate than the one registered here; the rows decide.
- T19 (the reading in advance): if T17 and T18 hold at some X (T17 at the smallest grid layout m at or above X x n: 2000 for X = 0.02, 10000 for 0.05 and 0.10; X = 0.25 maps to m = 50000, outside the claim, so it is never proposed) and the worker keeps up (judged on the long row of that X and tail; the proposal names the tail), the proposed default is a size-ratio merge at the largest such X with a split beam over the unbalanced layout, and the tier latency problem is solved by policy. If T17 fails (the small segment still costs too much) the next option is a bigger exact tail instead of a small graph segment (25 to 106 ns per tail vector, bounded by T11); the tail arms (one big segment plus an exact tail of m) measure it directly and are in the report. If T18 fails with T17 holding, the cap 1 baseline and the Q-B table say what the layout that always holds costs and the policy question stays open. Any proposal needs the other dataset to agree and the T20 reruns first.
- T20 (repeats): any claim of 1.3x or more is repeated in 5 or more fresh JVMs (DECISIONS #240) before it is quoted outside the notes. The cells: the T17 decision cells (split and full beam, m in 250, 500, 2000, 10000, ef 50 and 100, both datasets), the T18 claim cells (x0.10, both tails, long phase, both datasets) and every cell the report lists under T20 (a layout ratio of 1.3 or more, an in-merge p99 ratio of 1.0 or more). The Q-A rows share one build per arm, so the repeat is 5 builds per arm.

*Moved out of this place (old README): lines 420-422 (RUN) to [RUNBOOK.md#tier-layout--queue-lines-run-time](RUNBOOK.md#tier-layout--queue-lines-run-time); lines 423-425 (STATUS) to [CHANGELOG.md#tier-layout--not-verified](CHANGELOG.md#tier-layout--not-verified).*

<a id="tier-p99-warm"></a>
## Tier p99 warm-up control: rule T21 (pre-registered BEFORE the run; thresholds chosen after the sift128 p99 report)

Written 2026-11-07 23:46 KST. No row tagged `own-vector-20261107-fix6w` exists and nothing of the group `tier-p99-warm` has run when this is written. The figures below are from `logs/tier-p99-sift128-report.md` (rows tagged fix6, 13 arms x 5 fresh JVMs, no run void); every figure was taken from that file by script when this section was written. The dbpedia768 p99 group (`ownvec-dbpedia768-tier-p99`) was still running and its report did not exist: T21 is read on a dataset only where the unwarmed cap-2 arms of that dataset are `above` in its p99 report (the warm report prints `na` otherwise).

<a id="tier-p99-warm--what-the-sift128-p99-report-says"></a>
### What the sift128 p99 report says
- The `dry` control (vectors generated, `idx.add` never called) is clean: median ratio of loop p99 to the JVM's own quiet p99 1.06, max query time 466.9 us. The harness is not the cause.
- The `nomaint` control (forced two segments, no seal or merge in the loop) has a median ratio of 4.09 and is above 2.0x in 5 of 5 runs: the inflation is not maintenance.
- The share of slow queries that overlap a seal or merge is no higher than the share of all loop queries (relative risk of an overlap from 0.0 to 0.8 over the arms with inserts); GC overlaps at most 4 percent of the slow queries; build threads 1 and 2, the merge and seal throttles, ParallelGC and a 2 GB young generation do not change the picture (median ratios 4.8 to 10.9).
- The share of slow queries in the first 10 percent of the turns (the first 30 of 300) is 55 to 100 percent in every arm with inserts (10 percent if the slow queries were spread evenly); the median per-run maximum query time of those arms is 15.7 to 17.8 ms; JIT compile time inside the loop is 462 to 1214 ms (dry: 241 ms).
- The T16 reading printed by that report: state or loop, not maintenance (HD, HF or HE). The data point to HF: the first inserts and the first tail scans of the loop pay JIT and first-touch costs that the quiet baseline (queries only, before the first insert) never exercised.
- The cap-2 baselines carry the claim: c2t2000 median ratio 10.12 (5 of 5 runs above 2.0x), c2t500 7.84 (5 of 5). The cap-8 arms: c8t2000 1.91 (status split, 2 of 5 above), c8t500 4.40 (5 of 5 above).

*Moved out of this place (old README): lines 438-444 (LOG) to [CHANGELOG.md#tier-p99-warm--what-was-added](CHANGELOG.md#tier-p99-warm--what-was-added).*

<a id="tier-p99-warm--arms"></a>
### Arms (suite group `tier-p99-warm`; every arm is the heavy phase, 300 turns x 20 inserts, after 150 untimed warm turns of 20 inserts and 4 queries each, in 5 FRESH JVMs; CAP2 is `maxSegments=2,mergeFan=2`; 20 runs per dataset)
| arm | ctor | read against |
|---|---|---|
| `c2t2000-warm` | CAP2 | `c2t2000` (median ratio 10.12) |
| `c2t500-warm` | CAP2, `tailLimit=500` | `c2t500` (median ratio 7.84) |
| `c8t2000-warm` | the default config | `c8t2000` (median ratio 1.91, split) |
| `c8t500-warm` | `tailLimit=500` | `c8t500` (median ratio 4.40) |

The slow queries of the unwarmed arms sit in the first 10 percent of the 300 turns, which is 30 turns; 150 warm turns are 5 times that, and the 3000 warm inserts are half of the 6000 inserts of the timed loop.

<a id="t21"></a><a id="tier-p99-warm--rule-t21"></a>
### Rule T21 (pre-registered; descriptive, n=5 per arm)
A run is VOID (shown, left out of every verdict) on the checks of T13 (`tier_failures` 0, trace line counts 3000, 1200 and 3000, `cpus` 4, GC log with a consistent clock calibration, `loop_adds` 6000, `fresh_hit_rate` 1.000, the Config knobs in force) except the start-segment check, and on `warm_turns` not 150, `warm_inserts` not 3000, `warm_queries` not 600, or `final_size` minus `loop_start_size` not 6000.
- Claim: "the heavy-phase p99 inflation is a warm-up effect". It holds when, in each of the arms `c2t2000-warm` and `c2t500-warm` (the cap-2 arms with the 10.12 and 7.84 medians), (1) the loop p99 over the quiet p99 of the same JVM is at or below 2.0 in at least 4 of 5 valid runs (the T13 status `below`; the median of five is then at or below 2.0 as well), and (2) the share of slow queries (a query above 2x its run's quiet p99) that sit in the first 10 percent of the turns of the timed loop (turns 0 to 29), as the median over the valid runs of the per-run share, is below 40 percent (it is 65 and 76 percent in the unwarmed c2t2000 and c2t500). A run without a slow query has no share; an arm in which no run has a slow query meets (2). Fewer than 5 valid runs in either deciding arm: no verdict. T21 applies to a dataset only where the unwarmed `c2t2000` and `c2t500` are `above` (4 of 5) in that dataset's p99 report; otherwise the report prints `na`.
- Otherwise the claim is refuted, whatever the reason (a refutation with a `split` arm is called weak, and that arm is rerun). Then HD, the tail grown between seals, is the lead, and the next reading is: the arm `c2t2000-warm`, the report column "clean-query median / quiet p50 by third of the loop" (rising from the first to the third third means the cost grows with the tail), the column "slow in the first 10% of turns" (still at or above 40 percent means the cost recurs at the start of each heavy phase, for instance with every seal) and "post-quiet p99 / quiet p99".
- The cap-8 arms (`c8t2000-warm`, `c8t500-warm`) are descriptive and do not enter the verdict; `c8t2000` was `split` unwarmed (2 of 5 runs above), so it is rerun with 10 or more runs whatever its warmed status.

<a id="tier-p99-warm--the-reading-in-advance-and-what-it"></a>
### The reading in advance, and what it means for T10
- T21 holds: the heavy-phase p99 inflation measured by T13 is a warm-up effect of the first inserts and tail scans of a fresh JVM. T10 (the tier bar: query p99 at most 2.0 x quiet p99 in the heavy insert phase) is re-read as passing at steady state; the proposed policy stays decided by T9 and the layout study (T17 to T20). Nothing about the tail or maintenance is changed.
- T21 is refuted: T10 is a real failure at heavy insert rates (the p99 stays above 2.0x after 150 warm turns), the tail growth (HD) is the lead, and the layout study decides what to change; a change of the exact tail or of the seal trigger is then the next experiment.
- n=5 per arm, descriptive. Rerun with 10 or more runs: every arm that is `split` or `short`, every arm with a median ratio between 1.5 and 2.5 (the report lists them), `c8t2000-warm` always, and the two cap-2 warmed arms if either verdict is within one run of its threshold (3 or 4 of 5 at or under 2.0, or a share between 30 and 50 percent).

*Moved out of this place (old README): lines 466-468 (RUN) to [RUNBOOK.md#tier-p99-warm--queue-lines-run-time](RUNBOOK.md#tier-p99-warm--queue-lines-run-time); lines 469-471 (STATUS) to [CHANGELOG.md#tier-p99-warm--not-verified](CHANGELOG.md#tier-p99-warm--not-verified).*

<a id="rust-smoke"></a>
## Rust smoke: rule T22 (pre-registered BEFORE any Rust row)

Written 2026-11-08 01:16 KST. No row with the arm `L4r`, `L3br` or `L3pr` exists and no Rust library has been built. Nothing of this section was compiled or run from a shell (the queue guard denies javac, java, cargo and gcc): the Rust, the Java, the shell and the Python were read twice, and the shell and Python files were syntax-checked. Toolchain: rustc 1.99.1 and cargo 1.99.1, installed by the coordinator with the user's approval (rustup, profile minimal, no PATH change), so every script calls `~/.cargo/bin/cargo` by full path and builds with `cargo build --offline` (no dependencies, no network). State of the gate at registration: `~/.cargo/bin/cargo` exists and `~/build-scratch/measure-queue/rust-toolchain.ok` exists (written 2026-11-08 01:03:55 KST, text "rustc 1.99.1 cargo 1.99.1 installed ... by rustup-init ... with the user permission"), so the two queue lines below are released as soon as the queue reaches them. `src/ladder/install-rust.sh` (rustup, profile minimal, `--no-modify-path`, installer sha256 checked before it runs, no sudo) was written before the install, is NOT needed any more (it exits at once when `~/.cargo/bin/cargo` exists), stays as documentation of the install route, and was not run by this work.

<a id="rust-smoke--question"></a>
### Question
The user: "Rust vs Java for tiervec", as a quick, really simple smoke test between queue items. Inside the ladder study (DECISIONS #262), untimed lane, so descriptive (DECISIONS #240). Question: is a Rust port of the native search at parity with the C one on the SAME packed graph, and where do the Java rungs sit against both. The ladder already has the two native references: L3 (our Java traversal, C kernel through FFM) and L4 (the whole search in C, one downcall per query). The smallest honest Rust test is a Rust port of `ladder.c` with the same C ABI, loaded by the same Java FFM code.

*Moved out of this place (old README): lines 479-485 (LOG) to [CHANGELOG.md#rust-smoke--what-is-ported](CHANGELOG.md#rust-smoke--what-is-ported); lines 486-488 (LOG) to [CHANGELOG.md#rust-smoke--java-side](CHANGELOG.md#rust-smoke--java-side).*

<a id="rust-smoke--arms-datasets-protocol"></a>
### Arms, datasets, protocol
- Arms, all vec flavor: L1 (Java layout), L3p, L3b, L4 (C library), L3pr, L3br, L4r (Rust library). Optional, off by default: `WITH_SCALAR=1` adds L4 and L4r with the scalar libraries (the native-image case), `WITH_L0=1` adds L0. By default L0, L2, L2w and the hnswlib reference H are NOT re-measured here: the report takes them from the newest ladder result directory of the same dataset whose graph fingerprint `fp` equals the smoke rows' (none found means T22c is not computed for that dataset and says so).
- Datasets and cells: sift128 and dbpedia768, 100k vectors, 1000 queries, `ef` 50 and 100: four cells. The graph is the ladder's packed graph (`<build>/<dataset>.pack`; `rust-smoke.sh` builds it with `Ladder pack` only when the file does not exist yet, the build is deterministic and every row carries `fp`; rows of one dataset with different `fp` are reported as not comparable).
- Protocol: the ladder's (5 warm passes then 5 measured passes of the 1000 queries per `ef`, `System.nanoTime` per query, p50 and p99 of the 5000 measured latencies, recall@10 of the first measured pass against the exact ground truth), 5 fresh JVMs per arm with the arm order rotated by repetition, `-Xmx4g`, cgroup 6G, `--add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED`, cores 8-11 by the queue line, critical downcalls for the kernel handles as in the ladder. The rows carry CPU, ISA flags and JDK.

<a id="t22"></a><a id="t22a"></a><a id="t22b"></a><a id="t22c"></a><a id="rust-smoke--rules"></a>
### Rules (pre-registered; computed by `src/ladder/rust_smoke_report.py`)
- T22a, correctness. On the synthetic clustered graph (gate test `ownvec-rust-test`, `RustSmokeTest`, 3000 vectors, 150 queries, L2 and cosine, dimension 40 and 37): L4r, L3br and L3pr return the same top-10 id set as L0 for at least 98 percent of the queries and their recall differs from L0 by at most 0.002. On the real graph (the smoke rows): each Rust arm returns the same top-10 id set as its C counterpart for at least 98 percent of the queries in every repetition and its median recall differs from the counterpart's by at most 0.002 (and from L0's when L0 rows exist). A cell that fails is NOT COMPARABLE and does not count in T22b.
- T22b, parity (the claim). The Rust whole search L4r has p50 within 1.10x of the C whole search L4 (ratio of the medians over repetitions of the per-JVM p50) in at least 3 of the 4 cells. Otherwise the ratios are reported as the result. A cell with a ratio above 1.10 whose min to max ranges overlap is inconclusive (DECISIONS #240), and if inconclusive cells could change the outcome, 5 more repetitions are queued before any verdict. The ratios L3br / L3b and L3pr / L3p (kernel only) are reported with the same rule, as description, not as claims.
- T22c, the Java-versus-native reading. The ladder's decision reading, copied from the ladder section above with L4r in place of L4 (reading 1 on L3br and L3pr, reading 2 with F, J, R and the thresholds 0.15 and 0.5, reading 3 as L3br against L4r); T, H and the best Java rung come from the ladder rows of the same graph as described above. Also reported, without a threshold: p50 and p99 of every arm at equal `ef`, the ratios Rust / C and Java / Rust (L1 and L0 against L4r, L3br, L3pr).
- Repetition rule (DECISIONS #240): the claim is a ratio of about 1.1x, so 5 fresh JVMs per arm (the rule says 10 or more below 1.3x; the smoke test is pre-registered as a smoke test at 5, and a ratio that decides T22b within 5 percent of the threshold is re-run with 10 or more before it is quoted outside the notes).
- A change of these rules or of the arm definitions after the first Rust row is a new experiment.

<a id="rust-smoke--what-the-result-does-not-show"></a>
### What the result does not show
One machine, one ISA (x86-64 with AVX2 and FMA), no engine integration, no filtering, no build or update path, a port of the search only. Rust measured here is bounds-checked idiomatic Rust, not the fastest possible Rust. A Rust result says nothing about the engine's native image (the scalar rows answer that question separately and are optional), about memory safety in an engine, or about the cost of writing and maintaining the rest of tiervec in Rust.

*Moved out of this place (old README): lines 504-506 (RUN) to [RUNBOOK.md#rust-smoke--queue-lines](RUNBOOK.md#rust-smoke--queue-lines); lines 507-509 (RUN) to [RUNBOOK.md#rust-smoke--sources](RUNBOOK.md#rust-smoke--sources); lines 510-512 (STATUS) to [CHANGELOG.md#rust-smoke--not-verified](CHANGELOG.md#rust-smoke--not-verified).*

<a id="rid-reuse"></a>
## Record-id reuse probe: rules T23 to T25 (pre-registered BEFORE the run)

2026-11-08. Criterion 2 of `research/tiervec-scope-now-next-later-20261108.md` ("update and delete with record-id reuse: a freed RID that is reused must drop the old tombstone") and NOW item 5. ArcadeDB hands a freed record position to the next insert, so the tier sees `delete(id)` followed later by `add(id, newVector)` with the same id. A reused id must not inherit the dead vector, a delete must never be lost, and a re-add must never be hidden by the old delete. Lesson behind it: `arcadedb-reuses-deleted-rids` (a harness that kept "every RID ever deleted" counted about 12k live reused records as ghosts). Nothing here is a timing claim: counts and exact score checks only. Probe: `src/harness-test/RidReuseProbe.java`, runner `src/harness/test-ridreuse.sh`, queue line `ownvec-tier-ridreuse-test`. The probe was written after these rules.

<a id="rid-reuse--what-the-code-does"></a>
### What the code does (read on 2026-11-08, `TieredIndex.java`; not measured)

- The tier has no per-id tombstone to "drop". A delete or replace of an id that has a copy in a segment (or in the frozen tail) writes `floor[id] = version`; a segment copy counts only when its version is at least the floor. A re-add takes a NEWER version, so the old copy stays below the floor and the new copy is valid. The two bugs the lesson names map to: (1) the floor is dropped or lowered on a re-add, the old vector returns under the reused id (ghost); (2) the floor is not versioned, the new vector is hidden by the old delete (lost add).
- Existing coverage (`TierTests.testDeleteReplace`, `testMerge`, `testSwapInstantHooks`, `testConcurrent`): deletes and in-place replaces with the live worker, quiet and after `mergeNow`, old and deleted vectors as queries, floor empty after a merge. NOT covered: a `delete(id)` followed by `add(id, ...)`, any delete or re-add inside a seal's publish window, any operation while a merge builds, a chain of generations of one id across segments. A grep of `src/tier/test` for reuse, recycle and same id finds nothing.
- Hook gaps. (1) There is no merge hook (only `setSealHooks`, which runs on the sealing thread before and after the publish). The closest deterministic sequencing: `Config.mergeRatePerSec` throttles the build to about 5 s, the probe starts `mergeNow()` on a helper thread, waits for `activity() == 2` plus 250 ms (the collect loop over the rows is done), runs its operations, and counts a group of operations as "in the window" only when `activity() == 2` and `stats().merges()` was unchanged before AND after the group; a group outside the window is a VOID case and fails the probe. (2) `floor` and `counter` are private and `TieredIndex` is final: no direct fault knob, so T25 mutates a COPY of the source at build time (below). (3) No hook between a search's read of the view and its floor lookups. Source-read suspicion, not tested deterministically: `cleanupFloor` runs right after a merge swap while a search that began on the old view may still scan an old segment; if the floor entry of a hidden copy is gone by then, `segFilter` returns true and that stale copy can come back. The concurrent reader of T24 can only catch it by chance.

<a id="rid-reuse--cases"></a>
### Cases (each on a fresh index; `detCfg`: `tailLimit` 2^28, no age seal, `maxSegments` 1000, `deadFraction` 1.01, so only `sealNow` and `mergeNow` seal and merge)

| case | rule | sequence |
|---|---|---|
| `a_tail` | T23 a | add n ids (vectors A, all in the tail), delete a random 30 percent, re-add 80 percent of them with NEW vectors B, then delete 30 percent again and re-add all with C, then `sealNow` |
| `a2_tail_and_segments` | T23 a | half sealed, half in the tail, delete 30 percent across both, re-add 80 percent, seal, merge |
| `b_sealed` | T23 b | 3 sealed segments, delete 30 percent, re-add 80 percent (B in the tail, A in segments below the floor), `sealNow` (B beside A in a 4th segment), delete and re-add again (C), seal, merge |
| `c1_reuse_in_merge` then (d) | T23 c, d | 3 segments, 30 percent deleted BEFORE the merge, throttled `mergeNow` on a thread, inside the window: re-add 80 percent of the deleted ids and delete-then-re-add another 10 percent; reader thread runs the whole time; after the swap: check, seal, then (d) re-add the rest of the dead ids (stale copy gone from disk), delete and re-add 30 percent of the merged segment, seal, merge |
| `c2_delete_in_merge` | T24 | 3 segments, throttled `mergeNow`, inside the window: delete 10 percent, delete then re-add 10 percent, delete, re-add, delete 5 percent (ends dead), replace 5 percent, add 5 percent brand-new ids; reader thread throughout; then check, seal, merge |
| `e_floor_chain` | T23 e | one big segment, 4 generations of a set of about n/50 ids: delete, re-add, `sealNow` each (the floor moves up each round, every older generation sits in its own segment), then `mergeNow`, then one more delete and re-add |
| `s_seal_window` | T24 | n ids in the tail, `sealNow` with both hooks: before the publish (frozen tail holds all n, segment built) delete 10 percent, delete and re-add 10 percent, replace 10 percent, delete-re-add-delete 5 percent, add 5 percent new ids, full check inside the hook; right after the swap delete 5 percent more and check again; then second seal, merge |
| `f_fuzz_background` | T24 | background worker (`tailLimit` max(200, n/12), `maxSegments` 3, `mergeFan` 2, `deadFraction` 0.3, throttled merges): fill, settle, then n random operations by one writer (35 percent delete, 30 percent reuse of a dead id, 15 percent replace, 10 percent delete and re-add, 5 percent delete-re-add-delete, 5 percent new id) while one reader searches all the time; operations that fall inside a seal or merge are counted, not required |

Every `checkpoint` compares the index with a model (current vector of every id, every older vector kept): `size()` equals the model, then for a sample (up to 1200 ids at n=3000, 800 at n=20000; a quarter dead ids, half touched live ids, a quarter untouched live ids as the control): the id's current (or last) vector as the query, the id alone allowed (`allow = id`, k=1, ef 400: the graph then falls back to an exact scan of the segment), and an OLDER vector of the same id as the query. Every hit of every search is verified against the model: ids distinct, scores sorted, id known, id live, the score equals the score of the CURRENT vector for that query (1e-3 relative); a hit that matches an OLDER vector's score is a stale hit (resurrected dead vector). The concurrent reader uses a per-id sequence counter (odd while the writer touches the id): a hit counts only when its id was untouched for the whole search.

<a id="t23"></a><a id="t24"></a><a id="t25"></a><a id="rid-reuse--rules"></a>
### Rules (pre-registered; all are counts or rates, n = seeds x configs)

Configs (name, n, dim, metric): `n3000d32` L2, `n3000d128` COSINE, `n3000d32c` COSINE, `n20000d32` COSINE, `n20000d128` L2; seeds 11, 12, 13 at n=3000 and 21, 22 at n=20000 (13 runs). Exactness: scores are fp32 (`sq8` false, tail `NONE`).

- T23 (reuse): in every run, in every case, with every counter exactly 0: `lostDeletes` (a deleted id returned), `staleHits` (a live reused id returned with an older vector's score), `wrongScore`, `oldRank1` (a reused id at rank 1 for a query equal to one of its OLD vectors), `dups` (an id twice in one result), `unsorted`, `phantoms` (an id never added), `sizeMismatch`, `badDeleteReturn` (`delete` returning something else than "id was live").
- T23 rates (the ANN allowance, not an exactness claim): the share of reused (touched live) ids not found at rank 1 by the allow-one search is at most max(0.002, 3 x the same share for untouched ids), the share not found at rank 1 by the plain self query at most max(0.01, 3 x untouched) and not found in the top 10 at most max(0.005, 3 x untouched). A failing rate with every exact counter at 0 is reported as RATE and is read against the control rate first, not called a reuse bug.
- T24 (survival): in the cases `c2_delete_in_merge`, `s_seal_window` and `f_fuzz_background`, `lostDeletes` = 0 and `staleHits` = 0 (a lost delete and a resurrected ghost), and a delete followed by a re-add inside the window gives a found new vector (the allow-one rate above); the concurrent reader's self-query miss rate at most 0.01. No `tierFailures` (worker error, `stats().failures()` above 0), no `timeouts` (`awaitIdle` or a helper thread above its bound).
- Coverage (a case that did not reach its window is not a pass): `coverageFail` = 0: `a_tail` has 0 segments and n vectors in the tail when the reuse starts, `b_sealed` has 3 segments and an empty tail, every operation group of `c1`/`c2` is confirmed inside the running merge, `s_seal_window` ran both hooks with n vectors in the frozen tail at entry, `f_fuzz_background` completed at least 3 seals and 1 merge, `e_floor_chain` has at least n/100 floor entries after generation 2.
- T25 (the probe must fail on a broken tier): the runner copies `TieredIndex.java` at build time, applies ONE single-line mutation (anchor counted once, diff printed), compiles the copy into its own directory placed first on the class path, and runs the same probe class (n3000d32c, seeds 11, 12, 13). `X0` (no change) must pass; `M1` (`add` removes the floor entry instead of raising it) must give `staleHits` above 0 in every run and `case_b_sealed` above 0; `M2` (a delete takes a version but writes no floor entry) must give `lostDeletes` above 0 in every run and `case_b_sealed` above 0; `M3` (`cleanupFloor` drops every floor entry after a merge, needed or not) must give a violation in `case_c2_delete_in_merge` in every run. The probe prints the class file's location (`tier-class=`) and the runner requires the mutant directory in it.
- The line writes `.done` only when the real-tier runs pass T23 and T24 (13 of 13 runs `pass=true`, 13 RUN lines) AND `X0` passes AND `M1`, `M2`, `M3` are all caught. A real bug found by the probe is not fixed here.
- Informational, not a rule: `floorEntries` after a full `mergeNow` with no seal running (`FLOOR` lines; `TierTests` already asserts 0), the number of operations that fell inside a background seal or merge, segment counts per checkpoint.

*Moved out of this place (old README): lines 550-553 (RUN) to [RUNBOOK.md#rid-reuse--queue-line-run-time](RUNBOOK.md#rid-reuse--queue-line-run-time); lines 554-557 (STATUS) to [CHANGELOG.md#rid-reuse--not-verified](CHANGELOG.md#rid-reuse--not-verified); lines 558-567 (LOG) to [CHANGELOG.md#fix8-graphindex-consolidate-race](CHANGELOG.md#fix8-graphindex-consolidate-race).*

<a id="filter-pushdown-rules-t26-to-t29"></a>
## Filter pushdown rules: T26 to T29 (pre-registered BEFORE the run)

Written 2026-11-08 01:50 KST. Private notes, never push. Fitness criterion 5 of `research/tiervec-scope-now-next-later-20261108.md` (rank 7, NEXT item 1) has no measured evidence for the tier: `search(q, k, allow)` exists, `TierTests` has unit asserts (a tail allow-list equals brute force; a segment's filtered recall is at least 0.90), and `Bench.java` passes `null` as the predicate in every search it times (0 allow-list uses), so no filtered row exists. Nothing below has run: the Java was never compiled (the queue guard denies it).

<a id="filter-pushdown-rules-t26-to-t29--the-question"></a>
### The question

With an allowed-id predicate of selectivity s (the fraction of the n live ids it allows) in 0.5, 0.1, 0.01 and 0.001, under three allow patterns, what are recall@10 (against the exact top 10 over the allowed set only), p50 and p99 of the live graph, the sealed graph, the tier at its default layout, the tier at cap 1, the exact scan (flat, fp32) and IVF? What does each index do to reach k results, and which path ran?

<a id="filter-pushdown-rules-t26-to-t29--what-the-code-does-with-an-allow"></a>
### What the code does with an allow predicate (source read on 2026-11-08, not measured)

- Flat (`FlatIndex.scan`): the predicate is tested for every scanned id inside the scan, so a filtered exact scan makes n predicate calls per query and equals the exact answer.
- Graph, live (`GraphIndex.beam`) and sealed (`SealedGraph.beam`): the walk traverses filtered-out nodes but collects only live nodes that pass the predicate. With a filter the walk stops after a visit budget of `max(50 ef, n / 20)` nodes; if the budget ran out with fewer than ef collected, `scanExact` scans every live node (one predicate call per live node) and returns the exact top k of the allowed set. So a walk makes at most about the budget in predicate calls, and the fallback adds n.
- Tier (`TieredIndex.searchImpl`): the exact tail is a flat scan with the predicate; each segment runs its own graph search with its own budget (`max(50 ef, rows / 20)`) and its own exact-scan fallback; the lists are merged. `segFilter` (floor map) is only used for a segment with dead rows, none here.
- IVF (`IvfIndex.search`): probes nprobe lists, then keeps probing down the centroid ranking until k candidates qualify (k times the rerank factor for a coded index); a full scan is the limit.
- No counter of the path exists in any index. The harness infers it from the number of predicate calls per query (an untimed counting pass over the first 200 queries): for graph and tier rows `fallback_any_share` is the share of counted queries whose call count exceeds the bound of a walk that never fell back (sum over segments of `max(50 ef, rows / 20) + 70`, plus the tail rows). A tier row cannot say how many of its segments fell back; a share above 0 means at least one did. `FilterTest` part D checks this inference in both directions at n = 20000.

What the existing code measures: the unit asserts above and nothing else for filters. What it does not: filtered recall or latency at 100k, any selectivity below 0.5 at scale, the walk-to-scan switch and its cost, the clustered case, the tier with several segments under a filter, IVF under a filter, p99 under a filter.

*Moved out of this place (old README): lines 586-595 (LOG) to [CHANGELOG.md#filter-pushdown-rules-t26-to-t29--what-was-added](CHANGELOG.md#filter-pushdown-rules-t26-to-t29--what-was-added).*

<a id="t26"></a><a id="t27"></a><a id="t28"></a><a id="t29"></a><a id="filter-pushdown-rules-t26-to-t29--rules"></a>
### Rules (pre-registered; all n=1 per cell, descriptive per DECISIONS #240)

- T26 correctness. In every row of every arm: zero returned ids outside the allowed set, zero duplicate ids, zero exceptions. The exact paths equal the exact answer: the flat arm has recall10 at least 0.9995 in every filtered cell (0.0005 is 5 of 10000 slots, for float tie flips), and so does every graph (live or sealed) cell whose counted queries all ran the exact scan (`fallback_any_share` at least 0.999). Any violation fails T26 and nothing else is read until it is explained.
- T27 recall. For the four graph-based arms, per pattern and per ef, recall10 at s = 0.5 and at s = 0.1 is at least the unfiltered recall10 of the same arm and ef minus 0.02 (the claim: a filter at 10 percent or more costs the walk nothing). At s below 0.1: no bar; the report gives the path, recall10, p50 and the ratio to the flat exact scan in the same cell, which is what the fallback costs.
- T28 latency. At s = 0.01, per graph-based arm, pattern and ef: p50 is at most 3.0 times the unfiltered p50 of the same arm and ef, OR the index ran its exact scan (`fallback_any_share` at least 0.5), in which case the scan's p50 is reported beside the flat exact p50. Break-even, computed by the report from the rows (A* = unfiltered graph p50 divided by the flat exact p50 per id; s* = A* / n): enumerating only the allowed ids beats one beam search below A* ids. The build-cost note puts one scan equal to one beam at about 4000 rows on sift128 and 4900 on dbpedia768, which at n = 100000 is s* of about 0.04 and 0.049; the report prints A* and s* per ef next to those two numbers. The harness cannot enumerate: every fallback tests all n ids, so A* describes what an engine-style pre-filter plan (score the allow-list directly) could do, not what these indexes do.
- T29 the engine's thresholds. The engine plans a direct scoring of the allow-list at or below selectivity 0.2 (0.05 on the PQ path) and otherwise walks with a bits filter (`LSMVectorIndex.preFilterPlan`, `GlobalConfiguration` 1453 to 1488; the 0.05 sits below a measured crossover of 6 to 7 percent on a 20,000-vector 128-d index). The report gives, per pattern and s, the arm and ef with the lowest p50 among valid rows with recall10 at least 0.95, whether that path is a scan or a walk, the largest s at which a scan is best and the smallest s above it where a walk is best, and sets them beside 0.2 and 0.05. Descriptive, no bar.
- Repetition. n=1 per cell, one draw of each allow set. A claim of 1.3 times or more between two paths needs repeats (DECISIONS #240: at least 2 times, 3 runs per arm; 1.3 to 2 times, 5 or more; below 1.3 times, 10 or more); the report lists the cells where the best path and the runner-up are within 1.3 times.
- VOID. A tier row whose `tier_failures` is not 0, or whose segment count is outside its arm's layout (cap 1: exactly 1; default: 1 to 8), is shown VOID and left out of T27 to T29 (T26 counts every row).


*Moved out of this place (old README): lines 605-608 (RUN) to [RUNBOOK.md#filter-pushdown-rules-t26-to-t29--queue-lines-run-time](RUNBOOK.md#filter-pushdown-rules-t26-to-t29--queue-lines-run-time); lines 609-611 (STATUS) to [CHANGELOG.md#filter-pushdown-rules-t26-to-t29--not-verified](CHANGELOG.md#filter-pushdown-rules-t26-to-t29--not-verified).*

## T21 rerun of `c2t500-warm` on sift128: rules T21a to T21d (pre-registered BEFORE the rerun, written 2026-11-08 08:31 KST (committed 08:32 KST; the first version said 08:45 by mistake))

Why: the first scoring of T21 (`research/own-vector-t21-warm-control-20261108.md`) gave REFUTED, weak on sift128: `c2t2000-warm` meets both conditions (1 of 5 runs above 2.0x), but `c2t500-warm` is `split` (3 of 5 runs above 2.0x). T21 says a refutation with a `split` arm is weak and that arm is rerun with 10 or more runs. The rule text does not say whether those 10 are fresh or total, and it has no cutoff for a 10-run verdict (its "at least 4 of 5" fits 5 runs only). The two choices are made here, before the rerun starts.

- T21a Count. The rerun is 10 fresh-JVM runs of `c2t500-warm` on sift128, same build, workload, 150 warm-up turns and trace as the first five (queue line `ownvec-sift128-tier-p99-warm-c2t500-rerun`, wrapper `t21-rerun/run_rerun.sh`). The verdict is computed on the rerun alone. The first five and the pooled fifteen are printed for description and decide nothing. A void run (a tier failure, a missing trace) does not count: the verdict needs 10 valid runs of the rerun, otherwise it is `none` and the missing runs are rerun.
- T21b Cutoff. The "at least 4 of 5" of T21 scaled to 10 runs is at least 8 of 10 on one side: `below` when at least 8 of 10 runs have loop p99 / quiet p99 at or below 2.0, `above` when at least 8 of 10 are above 2.0, otherwise `split`. The scorer's `rerun_status` is the arbiter (the old `status()` is right only for 5 runs: at 10 runs 5 above and 5 below both pass its "at least 4").
- T21c Outcomes. `below`, with the median share of slow queries in turns 0 to 29 under 40 percent (condition 2) and `c2t2000-warm` unchanged (`below`): T21 HOLDS on sift128, the heavy-phase p99 inflation is a warm-up effect. `above`: the refutation is firm (not warm-up; the tail growth of the lead hypothesis stays the lead). `split` again: still refuted, weak, and the finding reads "partly warm-up"; T10 treats the p99 reading as unresolved.
- T21d One rerun only. There is no second rerun of this arm after a `split`: a new rule would be written before any further run. dbpedia768 is not rerun (the rule did not apply there).

## Tier merge latency diagnostic: rules T30 to T37 (pre-registered BEFORE the run)

Written 2026-11-08 20:40 KST. No row tagged `own-vector-20261107-fix10md` exists and nothing of the group `tier-merge-diag` has run when this is written.

### The finding to explain, and a premise that the scored traces already put in doubt
T18 fails in all 16 long rows: the query p99 during a merge is 3.0 to 4.9 times the quiet p99 on sift128 and 3.1 to 13.7 times on dbpedia768 (`research/own-vector-t17-t20-layout-20261108.md`, T18 tables). On sift128 the worker often does not keep up (busy fraction 0.38 to 0.97, back-pressure waits up to 207873). The natural reading is "the merge steals the cores from the queries". The traces say something else first. Re-scoring the same 16 rows with the T18 window definition (a query overlaps a kind-2 task within 200 us, which reproduces the T18 ratio column exactly: cross-check against the T18 table of research/own-vector-t17-t20-layout-20261108.md: ratio column of all 16 long rows reproduced to 2 decimals (16 of 16)) and adding one more window, CLEAN-STEADY (the query overlaps no seal and no merge and starts at least 1 s after the end of the last task), gives:

sift128 (n = 100000, 400 inserts per second, 3000 turns x 20 inserts, 4 queries per turn):
| arm | quiet_pre p99 us | in-merge n | in-merge p99 us | T18 ratio | clean-steady n | clean-steady p99 us | clean/quiet | in-merge / clean (F_merge) | in-merge p50 / quiet p50 | clean p50 / quiet p50 | post-publish n | post-publish p99 / clean p99 | gc n, ms (loop) | process cores busy over the loop |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| x0.02-t2000-L | 232.6 | 11056 | 737 | 3.17 | 703 | 3134 | 13.47 | 0.24 | 2.84 | 4.75 | 0 | na | 63, 287 | 2.80 |
| x0.05-t2000-L | 231.9 | 8260 | 853 | 3.68 | 2825 | 1515 | 6.53 | 0.56 | 3.35 | 5.14 | 210 | 0.85 | 53, 228 | 2.14 |
| x0.10-t2000-L | 228.6 | 5124 | 938 | 4.11 | 5299 | 1555 | 6.80 | 0.60 | 3.58 | 5.74 | 592 | 0.91 | 39, 149 | 1.39 |
| x0.25-t2000-L | 235.2 | 7190 | 1031 | 4.38 | 10119 | 1614 | 6.86 | 0.64 | 3.60 | 6.10 | 1554 | 0.91 | 54, 168 | 1.19 |
| x0.02-t500-L | 227.1 | 7903 | 800 | 3.52 | 148 | 3919 | 17.26 | 0.20 | 2.99 | 4.35 | 120 | 0.31 | 51, 284 | 2.87 |
| x0.05-t500-L | 240.7 | 7203 | 718 | 2.98 | 212 | 2353 | 9.77 | 0.30 | 2.81 | 1.95 | 640 | 0.34 | 52, 248 | 2.60 |
| x0.10-t500-L | 230.2 | 5231 | 1126 | 4.89 | 166 | 4192 | 18.21 | 0.27 | 3.05 | 4.68 | 2791 | 0.32 | 38, 139 | 1.74 |
| x0.25-t500-L | 231.7 | 14347 | 1089 | 4.70 | 163 | 4092 | 17.66 | 0.27 | 3.02 | 4.53 | 3501 | 0.34 | 101, 206 | 2.27 |

dbpedia768 (100 inserts per second):
| arm | quiet_pre p99 us | in-merge n | in-merge p99 us | T18 ratio | clean-steady n | clean-steady p99 us | clean/quiet | in-merge / clean (F_merge) | in-merge p50 / quiet p50 | clean p50 / quiet p50 | post-publish n | post-publish p99 / clean p99 | gc n, ms (loop) | process cores busy over the loop |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| x0.02-t2000-L | 895.3 | 10913 | 3365 | 3.76 | 768 | 4618 | 5.16 | 0.73 | 3.31 | 3.80 | 0 | na | 19, 115 | 2.84 |
| x0.05-t2000-L | 906.2 | 10612 | 3362 | 3.71 | 1130 | 4629 | 5.11 | 0.73 | 3.32 | 3.88 | 8 | na | 19, 78 | 2.75 |
| x0.10-t2000-L | 904.7 | 6012 | 3936 | 4.35 | 5484 | 5209 | 5.76 | 0.76 | 3.91 | 4.66 | 108 | 0.92 | 14, 65 | 1.61 |
| x0.25-t2000-L | 887.6 | 10642 | 4070 | 4.59 | 8958 | 5448 | 6.14 | 0.75 | 3.38 | 4.91 | 367 | 0.91 | 28, 94 | 1.68 |
| x0.02-t500-L | 909.4 | 7312 | 3329 | 3.66 | 392 | 4324 | 4.75 | 0.77 | 3.38 | 3.74 | 29 | na | 43, 285 | 2.93 |
| x0.05-t500-L | 900.3 | 6416 | 5683 | 6.31 | 767 | 4575 | 5.08 | 1.24 | 3.59 | 4.02 | 95 | na | 19, 80 | 2.79 |
| x0.10-t500-L | 996.0 | 6090 | 3135 | 3.15 | 2587 | 4486 | 4.50 | 0.70 | 2.71 | 3.77 | 607 | 0.92 | 24, 57 | 2.05 |
| x0.25-t500-L | 1075.5 | 16821 | 14727 | 13.69 | 1310 | 3964 | 3.69 | 3.71 | 2.79 | 2.04 | 427 | 1.02 | 58, 162 | 2.69 |

- F_merge (in-merge p99 over clean-steady p99 of the same run) is below 1.0 in 14 of the 16 rows with a usable clean window (range 0.20 to 0.77 among them; sift128 0.20 to 0.64). Rows with 1.0 or more: dbpedia768 x0.05-t500-L F_merge 1.24 (busy 2.79, back-pressure waits 1100807); dbpedia768 x0.25-t500-L F_merge 3.71 (busy 2.69, back-pressure waits 681028). Rows without a clean window of 100 queries: none. The queries that overlap no task at all have a higher median than the queries inside a merge in 14 of the 16 rows. Caution: some sift128 rows have fewer than 300 CLEAN-STEADY queries (x0.02-t500-L (148), x0.05-t500-L (212), x0.10-t500-L (166), x0.25-t500-L (163); with tail 500 or X = 0.02 the worker is almost always inside a task), so their clean p99 is the 2nd to 3rd worst sample and their F_merge is noisy; the rows with thousands of clean queries (the `-t2000` rows at X of 0.05 to 0.25) are the firm ones. A look at the swap (read-only, same traces): POST-PUBLISH p99 over CLEAN-STEADY p99 is 0.31 to 1.02 in the 11 rows that have 100 or more queries in both windows (last columns of the tables); that is the number T36's 1.3 line is read against, and it is a pooled n=1 look, not a verdict.
- So the in-merge inflation over `quiet_pre` is present in every state of the paced loop, merge or not. `quiet_pre` is 3000 queries back to back on one segment with an empty tail; the loop is a paced open loop (`parkNanos` until the next turn, 50 ms apart at 400 inserts per second on sift128, 200 ms on dbpedia768), on a layout of a big segment plus a small one plus a growing exact tail, with live inserts. Four things differ at once between the baseline and the loop (pacing, layout, tail and insert path, the merge), and T18 as written attributes the whole ratio to the last one.
- GC is small in these rows: 38 to 101 collections and 139 to 287 ms of GC in loops of 150 to 271 s (sift128 long rows, `gc_count_loop` and `gc_ms_loop`). The layout lane wrote no GC log, so the longest single pause is not known; the new group writes one.
- Machine: Intel Core Ultra X9 388H, cpufreq governor `powersave`, energy performance preference `balance_performance`, cpu8 minimum 400000 kHz and maximum 4000000 kHz, `no_turbo` 0 (read from `/sys/devices/system/cpu` at drafting time). The pinned cores 8 to 11 share one L2 (`shared_cpu_list` 8-11) and the L3 is 18432K; the sealed graph held is about 62 MB on sift128 and 307 MB on dbpedia768 (T17 tables, held MB), both larger than the L3. A thread that runs 4 queries and sleeps 50 ms between turns is the pattern a powersave governor does not clock up; the quiet baseline never sleeps. That is a hypothesis (H-P below), not a finding.
- Heavy phase, unpaced, earlier groups: `dry` (vectors generated, `idx.add` never called) has a median loop p99 over quiet p99 of 1.06, `nomaint` (forced two segments, no seal or merge in the loop) 4.09 with 5 of 5 runs above 2.0x (T21 section, from `logs/tier-p99-sift128-report.md`). So an unpaced loop with live inserts and a growing tail is already inflated without any merge, and an unpaced loop without inserts is not. The paced long-phase rows have never had the matching `dry` control.
- Between-JVM spread is large in the heavy phase: the ten fresh `c2t500-warm` runs of the T21 rerun have ratios 1.45 9.51 1.70 4.39 9.15 6.79 1.68 11.21 1.90 3.14 (`research/own-vector-t21-rerun-20261108.md`). All factors below are therefore computed inside one run first, and 5 fresh JVMs per arm are the floor (DECISIONS #240).
- Code facts (tiervec main `TieredIndex.java`, and the same lines in the harness copy `src/tier/main/TieredIndex.java`: `doMerge`, `build`, `copyOfRange`, `countDead(merged)`, `tiered-build-` all present in both): a merge rebuilds the whole graph from scratch (`doMerge` copies every input vector with `Arrays.copyOfRange` and calls `build`); `build` starts `min(buildThreads, n / 256 + 1)` new threads `tiered-build-N` per task, no pool, `buildThreads` defaults to `min(4, cpus - 1)` which is 3 on the 4 pinned cores; the worker waits in `join`. The harness loop is one thread that inserts and queries. The query path takes no lock (a volatile `view`, a reader count); publish takes `mu`, which only blocks `add`; `mergeRatePerSec` defaults to 50000 and never binds (T13 section). The pinning (cores 8 to 11 by the queue line, `cpus` 4), the heap (`XMX=4g`, `MEMMAX=6G`) and the collector (JDK 25 G1, `run.sh`) are the same for every arm below. There is no per-thread CPU pinning in the JVM: the build threads and the query thread compete for the same 4 cores by construction.

### Hypotheses and what settles each
| id | hypothesis | settled by |
|---|---|---|
| H-P | pacing: a thread that wakes every 50 ms to run 4 queries runs slower than a back-to-back thread (idle states, clock ramp, cold L2), independent of the tier | arms `d400`, `d4000`, `d0` (no inserts, no tasks, one segment, same pacing, one pacing step each); the frequency log (P4) |
| H-S | state: the second segment (full beam on both), the exact tail and the live insert path make queries slower in every phase | arms `st1`, `st2` against `d400` by turn bucket; CLEAN-STEADY p99 of `m0` against `d400` |
| H-C | CPU contention: the 3 build threads and the query thread share 4 cores | `m0bt2`, `m0`, `m0bt6` (dose); optional `sp3` (CPU-only load) |
| H-B | memory bandwidth or shared-L2 pollution by the graph build | same dose arms; optional `sm3` (memory-heavy load, no tier) against `sp3` |
| H-G | GC or allocation inside the merge window | GC log in every arm: pause time in merge windows, slow in-merge queries that overlap a pause (T14 b) |
| H-W | the swap: the publish or the first queries on the new segment pay a lock, a cold-cache or a floor-cleanup cost (outside the T18 window by construction) | POST-PUBLISH p99 over CLEAN-STEADY p99; the longest single query in the publish window of every big merge |
| H-L | layout: one big segment against two | `st1` against `st2` (no tasks, same pacing and tail) |
| H-K | keep-up regime: merges back to back (busy above 0.9, back-pressure waits) | only the two dbpedia768 rows with F_merge of 1.0 or more point to it; not tested here (sift128 only), reported if a run shows waits |

### Arms (suite group `tier-merge-diag`, run by the wrapper `tier-merge-diag/run_diag.sh`, sift128 only, n = 100000, `--nq 1000 --mmap 0`, `XMX=4g`, `MEMMAX=6G`, every arm in 5 FRESH JVMs with a GC log (`JAVA_TOOL_OPTIONS=-Xlog:gc*,safepoint:file=<log>:uptimenanos,tags:filecount=0`, as `p99arm`) and a trace; rows tagged `own-vector-20261107-fix10md`)
`TD` = `tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0` (the worker never seals or merges), `LB` = `mergeFan=2,mergeRatePerSec=0,mergeAll=true`, `MX` = `maxSegments=2,$LB,mergeTriggerRatio=0.10,tailLimit=2000`. Common Bench arguments: `--index tier --insertsPerTurn 20 --p99 1 --settleMs 1800000 --loopStatsAfterSettle 1 --arm NAME --rep R --traceOut TRACE`.
| arm | ctor | extra Bench arguments | what it holds fixed or varies |
|---|---|---|---|
| `m0` | `$MX` | `--turns 3000 --insertRate 400` | the T18 claim cell x0.10, tail 2000, long phase, sift128; identical to the scored row `x0.10-t2000-L`; also the T20 repeat of that cell |
| `m0bt2` | `$MX,buildThreads=2` | same | fewer builders: dose |
| `m0bt6` | `$MX,buildThreads=6` | same | more builders than cores: dose |
| `d400` | `$TD,mergeAll=true` | `--turns 3000 --insertRate 400 --dryInserts 1` | pacing floor: one segment, empty tail, no index activity, 50 ms between turns |
| `d4000` | `$TD,mergeAll=true` | `--turns 3000 --insertRate 4000 --dryInserts 1` | the same with 5 ms between turns |
| `d0` | `$TD,mergeAll=true` | `--turns 3000 --dryInserts 1` (unpaced) | no pause at all (the `dry` of T15, but 3000 turns) |
| `st1` | `$TD,mergeAll=true` | `--turns 300 --insertRate 400` | live inserts, one segment, exact tail grows to 6000, no seal, no merge |
| `st2` | `$TD,sealEvery=90000` | `--turns 300 --insertRate 400` | the same on two segments of 90000 and 10000 rows (the layout of the x0.10 claim) |
| `sp3` (optional, needs P5) | `$TD,mergeAll=true` | as `d400` plus `--bgLoad spin:3` | three CPU-only threads (registers, no memory traffic) beside the paced dry loop |
| `sm3` (optional, needs P5) | `$TD,mergeAll=true` | as `d400` plus `--bgLoad stream:3` | three threads streaming a 256 MB array (larger than the L3), no tier |
Why this set is the smallest: `d400` against `quiet_pre` isolates pacing (H-P) with the layout, tail and merges absent; `d4000` and `d0` give the pacing dose without new code; `st1` against `d400` isolates the insert path and the tail (H-S), `st2` against `st1` isolates the second segment (H-L); `m0` carries the within-run comparison in-merge against CLEAN-STEADY (H-C, H-B, H-G, H-W) and `m0bt2`, `m0bt6` give the builder dose. GC (H-G) and the swap (H-W) need no arm: they are read from the GC log and the trace of `m0`. dbpedia768 is not in the group (one run is 12 min: build 124 s plus a 600 s loop); see T37.

### Figures (per run unless said; all from existing row columns, traces, task logs and GC logs; percentile = `sorted[ceil(p x n) - 1]` as the harness)
- Windows: IN-MERGE (T18: overlaps a kind-2 task within 200 us); CLEAN-STEADY (overlaps no seal and no merge within 200 us and starts at least 1.0 s after the end of the last task, so that the first queries on a fresh segment, T36, stay out of the reference); PUBLISH WINDOW (starts from 5 ms before to 500 ms after the end stamp of a kind-2 task; the end stamp is taken right after the swap, inside the same `doMerge`); POST-PUBLISH (starts more than 200 us and at most 500 ms after the end stamp of a kind-2 task and overlaps no seal and no merge; T18's window ends at the swap, so a swap cost is outside T18 by construction); BIG MERGE = a kind-2 task with at least 0.5 n rows.
- `quiet_pre_p99_us`, `quiet_pre_p50_us` (columns). F_total = in-merge p99 over `quiet_pre` p99 (the T18 ratio). F_clean = CLEAN-STEADY p99 over `quiet_pre` p99. F_merge = in-merge p99 over CLEAN-STEADY p99 (both windows need at least 100 queries, else the run has no F_merge). F_pace = loop p99 over `quiet_pre` p99 for the dry arms.
- By turn bucket for the arms of 300 turns and the first 300 turns of the others: p50 and p99 of loop queries in turns 0 to 99 (tail at most 2000), 100 to 199 and 200 to 299 (the trace has the turn). The bucket 0 to 99 is the one read against the clean state of `m0` (tail between 0 and the tail limit); a run's first bucket also holds the JIT warm-up (T21), which is why all three are printed.
- Per merge: duration (mean, longest, from the task log) by kind and size; share of loop time inside merges; `loop_cores_busy`; back-pressure waits.
- Merge CPU seconds: no per-thread figure exists today. The proxy is `loop_cpu_s` of an `m0`-type run minus the median `loop_cpu_s` of `d400` (same loop length), divided by the number of merges; it includes seals and the insert path and is printed as a proxy only. The exact figure needs P7.
- GC: from the GC log, the sum of VM pause milliseconds (collector pauses and other safepoints counted apart) that fall inside merge intervals, the same as a share of merge wall time, the longest single pause, and the T14 label of the slow in-merge queries (a query above 2x the run's `quiet_pre` p99; tolerance 200 us): the share that overlaps a pause, and the relative risk P(slow | overlaps a pause) over P(slow | not).
- Swap: POST-PUBLISH p99 over CLEAN-STEADY p99 (both windows need at least 100 queries); and the longest single query in the PUBLISH WINDOW of each big merge (the maximum of the queries starting there), its median over the big merges of the run, as a multiple of the run's CLEAN-STEADY p99.
- Frequency (when P4 exists): mean and 10th percentile of the `scaling_cur_freq` of cpus 8 to 11 inside the `quiet_pre` interval (`pre_t0_ns`, `pre_t1_ns`), inside IN-MERGE intervals and inside CLEAN-STEADY windows; the ratio loop over `quiet_pre`.
- Optional (P6): per-query thread CPU time; off-CPU share = (wall minus CPU) over wall of the slow in-merge queries against the clean ones.

### Rules (pre-registered; all n = 5 per arm, descriptive; status words as T13: `above` = at least 4 of 5 valid runs above the threshold, `below` = at least 4 of 5 at or below it, else `split`)
VOID (T30). A run is VOID (shown, left out of every verdict, rerun under the same rep number so that it does not count) unless: `tier_failures` is 0; `cpus` is 4; the trace has 3000 `pre`, turns x 4 `loop` and 3000 `post` lines; the GC log exists and its clock calibration window is not negative (T13); `insert_rate` equals the arm's (0 for `d0`), `loop_stats_after_settle` is 1 and the settle did not time out; the `cfg_*` columns equal the arm's (`cfg_buildThreads` 3, 2 or 6; `cfg_mergeTriggerRatio` 0.10 for the `m` arms); live arms have `loop_adds` equal to turns x 20 and `fresh_hit_rate` 1.000, dry arms have `dry_inserts` 1 and `loop_adds` 0; `m` arms have `loop_bigMerges` at least 3; `st1` and `st2` have `loop_seals` 0 and `loop_merges` 0 and `tier_start_segments` 1 and 2; `quiet_pre_p99_us` is within 1.25 times of the median of the group's `quiet_pre` p99 (the 8 sift128 long rows span 227.1 to 240.7 us (ratio 1.060), so 1.25 is several times that spread); the wrapper's foreign-load check of cores 8 to 11 (busy share at most 0.05 over the 3 s before the JVM starts, from `/proc/stat`) left its file empty. A `m` arm run with a back-pressure wait (`loop_backpressureWaits` above 0) is NOKEEPUP: kept in the tables and in T34, left out of T33, T35 and T36 (the merges then run back to back, the regime of the two dbpedia768 rows above). Fewer than 5 valid runs in an arm: no verdict for that arm.

- T31 (pacing, H-P). F_pace per run for `d400`, `d4000`, `d0`, status against 2.0 (the T13 and T18 bar). H-P holds ("the T18 baseline gap is pacing, not the tier") iff `d400` is `above` AND `d0` is `below`. `d4000` is printed as the dose and decides nothing. Consistency check, reported and not decisive: the median `d400` loop p50 within 25 percent of the median `m0` CLEAN-STEADY p50 (the scored sift128 rows show clean p50 at 1.9 to 6.1 times the quiet p50, the `x0.10-t2000-L` row first; see the table above).
- T32 (state, H-S and H-L). Per arm the median over the 5 runs of the p99 over turns 0 to 99. F_ins = `st1` over `d400`; F_seg = `st2` over `st1`; F_state = median `m0` CLEAN-STEADY p99 over median `d400` loop p99. H-S holds iff F_ins is 1.3 or more, H-L iff F_seg is 1.3 or more, each only if the 5-run ranges do not overlap (minimum of the larger arm above the maximum of the smaller). 1.3 is the effect size of the T17 bar and the line of T20, which cites DECISIONS #240 ("any claim of 1.3x or more is repeated in 5 or more fresh JVMs"). Both are printed for turns 100 to 199 and 200 to 299 too; a factor that holds in turns 0 to 99 and not later is a warm-up effect (T21) and is called so.
- T33 (the claim: is the in-merge excess merge-specific?). On the valid, keeping-up `m0` runs: `merge-specific` iff F_merge is 1.3 or more in at least 4 of 5 runs AND the median F_merge is at least (median F_total) / 2.0, that is, removing the merge-specific factor would bring the in-merge p99 inside the T18 bar of 2.0 x quiet. `not merge-specific` iff F_merge is at most 1.0 in at least 4 of 5 runs (14 of the 16 scored rows are below 1.0, so this is the expected outcome and is written down as such before the run). Otherwise `split`: nothing is claimed and `m0` is rerun with 10 runs under a new written rule. The 1.3 floor is the same effect size as T32; the 1.0 line is the value at which the merge adds nothing to the clean state.
- T34 (dose and resource, H-C and H-B; read only if T33 is `merge-specific` or `split`). Median F_merge of `m0bt2`, `m0`, `m0bt6`. CPU contention (H-C) is supported iff the medians rise monotonically with the builder count (bt2 at most bt3 at most bt6) and F_merge(bt6) is at least 1.3 x F_merge(bt2). No dose (all three medians within 1.3 of each other) means the number of builder threads is not the cause and T35 is read next (T36 is a separate question). Where `sp3` and `sm3` exist: the resource is CPU iff the median `sp3` loop p99 over the median `d400` loop p99 is 1.3 or more and the median `sp3` loop p99 is within 25 percent of the median `m0` in-merge p99; memory or shared cache iff only `sm3` shows it; both or neither is `unsettled`.
- T35 (GC and allocation, H-G; read on `m0` runs). GC explains the in-merge excess iff, pooled over the valid `m0` runs, at least 50 percent of the slow in-merge queries overlap a VM pause (the T16 (b) criterion) AND the relative risk is 2.0 or more (T16 (a)). Otherwise GC is reported as not the cause. The pause total inside merge windows and its share of merge wall time are printed either way.
- T36 (the swap, H-W; read on `m0` runs). T18's window ends at the swap, so this rule is about a separate effect that T18 cannot see. Per run: POST-PUBLISH p99 over CLEAN-STEADY p99. `swap effect` iff that ratio is 1.3 or more in at least 4 of 5 runs. The longest PUBLISH WINDOW query as a multiple of the run's CLEAN-STEADY p99 is printed per run and per big merge; a multiple of 3 or more in at least 4 of 5 runs is called a `publish spike` even when the p99 of the window is not moved. A swap effect never explains the T18 failure.
- T37 (scope and repeats). The verdicts are for sift128 on this machine, one insert rate, one seed. If T33 is `merge-specific`, the arms `m0` and `d400` are repeated on dbpedia768 (5 runs each, estimate in section C) under the same rules before anything is quoted outside the notes; if `not merge-specific`, dbpedia768 is not run (its rows with F_merge of 1.0 or more are the keep-up regime, H-K, a different question). A ratio of 1.3 or more that decides a reading and comes from fewer than 5 valid runs is not quoted.

### The reading in advance (what each outcome means, and what it implies for the tiervec design)
1. T31 holds (`d400` above, `d0` below). The T18 and T13 baselines compared a hot back-to-back loop with a paced one; most or all of the in-merge ratio is the pacing, outside the tier. No merge fix is indicated. T18 and T10 are re-read against a paced quiet baseline (the harness gets a paced `quiet_pre`, P6a in section B) in a new dated rule written before the next run. For tiervec: nothing to change in `TieredIndex`; the documentation states that the latency of a sparse query stream includes the host's idle states.
2. T32 holds (F_ins or F_seg at 1.3 or more) and T33 is `not merge-specific`. The inflation is the layout, the tail and the insert path, present with the worker idle. T18 as written (in-merge against `quiet_pre`) does not measure merges. The levers are in issue #4 (the default layout, `splitBeam`, `tailLimit`, the size of the small segment) and not in merge scheduling; issue #13 does not follow from these rows.
3. T33 `merge-specific` and T34 shows a dose (CPU contention). The merge's build threads take cores from the queries. For tiervec: a merge throttle in terms of CPU share and a lower default `buildThreads` (leaving cores to the host; today `min(4, cpus - 1)` leaves one), and the host-owned executor and build permits of issue #13 (the host decides how many cores a rebuild gets), then T18 is rerun at that setting. `mergeRatePerSec` in vectors per second is the wrong unit (it never binds by default).
4. T36 shows a swap effect or a publish spike (whatever T33 says). The first queries on the new segment, or the floor cleanup under `mu` at publish, cost something that T18 does not measure: warm or touch the new segment before the swap, or publish in two steps; and a bar for the post-swap window is added by a new dated rule.
5. T33 `merge-specific`, no dose, T35 no: memory bandwidth or shared-cache pollution is the leading explanation; `sp3` and `sm3` (P5) are then the next run, and a CPU-count lever is not enough (the host would have to place the builders on other cache domains, which a JVM cannot do; a bytes-per-second throttle or the host's executor is the option).
6. T35 holds: the merge's garbage drives pauses. For tiervec: reduce the allocation in `doMerge` (the per-vector `Arrays.copyOfRange` copies of every input vector) and size the young generation; the heavy-phase `nogc` arm result (a 2 GB young generation did not change the picture, T21 section) is read against it.
7. Several hold, or none: the factors F_pace x F_state x F_merge are reported as measured; no single cause is named and the unexplained part is stated.
In all cases `m0bt2`, `m0bt6`, `sp3`, `sm3` are descriptive when T33 is `not merge-specific`.

## Amendment 1 to T30 (quiet_pre bound), procedure notes, and a new tag for attempt 2 (written 2026-11-08 22:03 KST, AFTER attempt 1, BEFORE attempt 2)

Why this amendment exists. Attempt 1 of the group (tag `own-vector-20261107-fix10md`, 40 runs, finished 2026-11-08 22:01 KST) produced no verdict: every run is VOID under T30 because the JVM saw {5: 40} cpus instead of 4 (the queue line declared cores 8-11,15 for the frequency sampler, so the runner pinned the whole job to 5 cpus and the JVM inherited them; `cpus` is the harness's own field, `cfg_buildThreads` followed it: min(4, cpus - 1)). No rule T31 to T37 was evaluated on attempt 1 and no figure of it is read: nothing below depends on an outcome. Attempt 1's rows stay in `results-tier-merge-diag/mixed.jsonl` under its tag and are not used.

Rule change (the only one). T30's `quiet_pre` bound compared each run's `quiet_pre_p99_us` with the median of ALL runs of the group (within 1.25 times). That is wrong for `st2`, whose two-segment layout has a legitimately higher quiet baseline: its 5 `quiet_pre` p99 values span 336.2 to 375.3 us, the other 35 runs span 221.3 to 282.4 us, and the all-run median is 230.8 us, so the bound voids every `st2` run for the layout and not for noise. From attempt 2 on, the bound is per ARM: a run is VOID when its `quiet_pre` p99 is more than 1.25 times above or below the median `quiet_pre` p99 of the runs of its own arm. The 1.25 is unchanged. Every other T30 check and every rule T31 to T37 stay as registered.

Procedure notes for attempt 2 (not rule changes): (1) the wrapper pins every JVM to cores 8-11 with an explicit CPU list inside `run_diag.sh` and asserts before each JVM that the pinned process sees exactly 4 cpus; the frequency sampler stays on core 15; the queue line keeps declaring 8-11,15 so that the runner reserves both. T30 still requires `cpus` 4 and `cfg_buildThreads` 3 for the default arms (the VOID reason prints `cpus expected 4`). (2) Before each JVM the wrapper waits for the foreign-load check to pass: it polls the busy share of cores 8-11 in 3 s windows until it is at most 0.05, for up to 120 s, and only if it never gets quiet writes the `.foreign.txt` file that makes the run VOID as registered; the seconds waited are logged per run in `<arm>-r<rep>.waited.txt`. (3) The order of runs is rep-major (rep outer, the 8 arms inner). (4) Attempt 2 uses the tag `own-vector-20261107-fix10me`, the results directory `results-tier-merge-diag-v2` and the trace, GC-log and frequency-log directory `tier-merge-diag-v2`; the scorer reads only that tag and prints one line that attempt 1 was all VOID.


# Record-id reuse probe v2: Amendment 1 to T23 to T25, and the pinned-build questions Q1 and Q2 (pre-registered BEFORE the run; written 2026-11-08 22:31 KST)

Private notes, never push. This file is a SECTION for `PREREGISTRATION.md`: the parent adds the pointer line there and in `CHANGELOG.md` (this session does not edit either file). Nothing below has run: the probe edit and the scripts were never compiled or executed here (the queue guard denies java).

Why this exists. The first run of the probe (queue line `ownvec-tier-ridreuse-test`, digest `research/own-vector-t23-t25-rid-reuse-20261108.md`, scored 2026-11-08 20:31 KST) failed T23 and T25 in ways that `research/own-vector-t23-t25-investigation-20261108.md` explains: `oldRank1` (58 in 10 of 13 runs) counts a chance rank 1, and X0 (an unchanged copy) did not pass because its runs have a free-running reader thread beside a merge swap and the copy has a known race. That digest stays the scored result of the rules AS WRITTEN. This amendment changes one counting rule and the way the T25 variants are run, and asks two new questions on a build that has the race fix. Nothing about the first run's verdicts is edited.

## Facts the amendment rests on (read on 2026-11-08, not measured)

- The study's copy of the tier, `src/tier/main/TieredIndex.java`, is the pre-#26 import: it has no reader count on views, no held views and no deferred floor cleanup (`grep -c 'held\|readers'` gives 0, `grep -c settleFloor` gives 0). The probe's first run, and the harness classes of every study before the pinned build, used this copy.
- The fix of humemai/tiervec #26 (a search that still scans an old segment after a merge swap found no floor entry any more, so a deleted id or an older vector of a re-added id came back) is in tiervec main: its branch commit is `410694a` (2026-11-08 02:51 KST, on `origin/ridreuse-tests`), which main has as part of the squash commit `3172688` (PR #24, 2026-11-08 03:55 KST, `git log -S settleFloor`), and PR #31 (`e87f583`, 05:23 KST) added the same settle to `rebuildFrom`. The pinned build is `981b0b753374` (PR #57 merge, 22:14 KST) and has `settleFloor` in the compiled source (the run script asserts it and the sha256 of `TieredIndex.java` against `PINNED-SOURCES.txt`).
- The old logs (`~/build-scratch/own-vector-20261107/ridreuse/results/*.out`) print no score for a rank 1 hit, so they CANNOT be rescored under the amended rule below. The first run's `oldRank1` numbers stay as the rule as written.

## Amendment 1: three changes

1. `oldRank1` counts a reused id at rank 1 for a query equal to one of its OLD vectors only when the hit's score is that old vector's own score (`close(score, score(qo, qo))`, relative 1e-3, the rule of tiervec's `RidReuseProbe.java` line 443): a resurrected ghost and nothing else. A rank 1 hit of the id with its CURRENT vector's score (a chance event: the current vector is the nearest of about 3000 ids with probability about 1 / live) is not a count. The old count (any score) is kept in the RUN line as `oldRank1Any`, informational, not in the hard sum, so each run shows how many chance rank 1 hits the same checks produced (expected up to about 8 per n=3000 run by the investigation). The T23 text keeps its other eight counters unchanged.
2. A probe flag `--reader on|off` (default on). The free-running reader thread of the cases `c1_reuse_in_merge`, `c2_delete_in_merge` and `f_fuzz_background` is not started with `off`, and the concurrent-reader rate (`concSelfMiss`, not exercised without a reader) is not required. The T25 variants (X0, M1 to M3) and the new control R0 run with `--reader off`. The reader stays in the REAL runs (T23 and T24 as registered) as the race probe. `--matrix one` (n3000d32c, seed 11) exists for the test script only.
3. Every variant runs on the PINNED build (`build-pinned.sh 981b0b753374`, the tiervec repository sources) and not on the harness copy: REAL and R0 use the pinned `TieredIndex`; X0a, X0b and M1 to M3 mutate a copy of the repo's `TieredIndex.java` at that SHA (anchors counted once in the repo file; the three anchors occur once at `981b0b7`). T25's mutation text and its clauses are unchanged.

## Pass conditions (registered now)

- Q1, the investigation's condition. X0a and X0b (two fresh JVMs, the unchanged copy, `--reader off`, n3000d32c, seeds 11, 12, 13) have EQUAL values in all nine exact counters (`lostDeletes`, `staleHits`, `wrongScore`, `oldRank1`, `dups`, `unsorted`, `phantoms`, `sizeMismatch`, `badDeleteReturn`) and equal `CASE` lines (`violations` and `hard_total` of all eight cases) for each seed. Both also have `pass=true` under the amended rule in every seed (X0 must pass, T25 as written).
- Q2, the question for a build with the fix. In the REAL runs (pinned build, reader on, the registered 13 runs of 5 configs) every one of the nine exact counters is 0 in every run (T23 as amended). The reader-off runs R0, X0a and X0b are checked the same way and reported beside it. T23 rates, T24 and Coverage keep their registered text and bars and are reported from the same runs (rates by the probe's `rateFail`, T24 by the case counters, Coverage by `coverageFail` and `windowGroups`).
- T25 on the pinned copy, clauses as written: X0a and X0b pass, M1 gives `staleHits` above 0 in every run and `case_b_sealed` above 0, M2 gives `lostDeletes` above 0 in every run and `case_b_sealed` above 0, M3 gives a violation in `case_c2_delete_in_merge` in every run.
- Descriptive, no bar: R0 (the real pinned tier, reader off) against X0a in counters and CASE lines (the investigation's change 2: "X0 equals the real run").

## What each outcome means (written before any row)

| outcome | reading |
|---|---|
| Q1 holds | with the reader off the probe is deterministic in everything the pass condition looks at, so X0 is a valid control and T25 is a testable claim. The first run's X0 failure was the reader plus the pre-#26 race, as the investigation said. |
| Q1 fails | a source of nondeterminism other than the reader is left. The candidates, in the order the investigation gives: the background worker of `f_fuzz_background` (read the case: a difference only in `f` points at it), `buildThreads` 2 (a parallel graph build can change ANN results), the merge thread timing against the 250 ms wait. Name the differing counter and case, do not call it a tier bug, and keep T25 untestable until the cause is removed (a new probe version, a new amendment). |
| Q2 holds | no stale hit, lost delete, wrong score or resurrected ghost in 13 runs with a reader beside a merge swap, on the build that has the fix. This is "no recurrence seen", not a proof of absence: the pre-#26 copy showed the race in 2 of 16 c1 runs, so a fault at that rate would give 0 of 13 with probability (14/16)^13 = 0.18. The deterministic evidence stays tiervec's `RidReuseSwapRaceTest`. |
| Q2 fails with `staleHits` or `lostDeletes` above 0 | the #26 race, or a relative of it, is in main: a new finding. Do not conclude from one run: rerun the case with the same seed, then file an issue in humemai/tiervec with seed, case and the CASE line (the harness reader is a probe, so a Java repro on the engine API is the next step). |
| Q2 fails with `oldRank1` above 0 (amended rule) | a resurrected ghost: the old vector's own score came back for its id. A real finding, same handling. |
| Q2 fails with only `oldRank1Any` above 0 | not a failure: that is the chance count, reported. |
| T25 fails (X0 does not pass, or a mutant is not caught) | the probe cannot be used as a test on this build. With Q1 holding, an X0 failure with all nine counters 0 means a coverage or rate failure (read `rateFail` and `coverageFail` first). |
| R0 differs from X0a | the copy is not equivalent to the pinned classes (a different compile path, or timing in `f`); descriptive, read the differing case. |

## VOID rules (a VOID variant is rerun under its own name; its outcome is not read)

A variant is VOID when any of these is true: its output file is missing; the header line does not say `reader=` as intended (off for R0, X0a, X0b, M1 to M3, on for REAL) or does not say `oldrank1=own-score` (the probe is not v2); `java` is not 25; `tier-class=` does not contain `/harness-pinned-<sha12>/classes/` (R0, REAL) or `/ridreuse-v2-<sha12>/mutants/<variant>/classes/` (X0a, X0b, M1 to M3); `PLAN runs` is not equal to the number of RUN lines or there is no SUMMARY line, or REAL has not 13 RUN lines; any line says `VOID` or `EXCEPTION`; any run has `timeouts`, `coverageFail`, `tierFailures` or `readerErrors` above 0. The wait-for-quiet files (`.foreign.txt`) are reported as a note: the counts are not timing, but REAL with a reader is the one variant whose race window depends on timing. The JVM of every variant is pinned to cores 8-11 and the script asserts that the pinned process sees exactly 4 cpus (the lesson of the tier-merge-diag attempt 1).

## Procedure (not rules)

- Files: probe `src/harness-test/RidReuseProbe.java` (edited in place: the defaults are the first version's apart from the amended `oldRank1`), runner `src/harness/run-ridreuse-v2.sh <sha12>` (the study) and `src/harness/test-ridreuse-v2.sh <sha12>` (the smoke on matrix `one`), scorer `research/own-vector-ridreuse-v2-20261108.py` (`--selftest`; it writes the report, whose `Verdicts` table is the result). The old `test-ridreuse.sh` is unchanged; if it is run again it now counts `oldRank1` by the amended rule, so its logs are not comparable with the first digest.
- Order inside the runner: R0, X0a, X0b, M1, M2, M3 (matrix mut, three seeds each, about 150 s per variant by the first run's `secs=146.9`), then REAL (matrix full, 13 runs, `secs=1356.0` in the first run), each in its own JVM. About 45 to 50 minutes in all by those numbers (ESTIMATE, not measured), plus about 3 s of quiet check per variant and two compiles of about 30 s.
- Not changed: the probe's cases, the model, the checks, T23 rates, T24, Coverage, the three mutations.
- Not claimed: nothing here says tiervec is correct. Q1 and Q2 are counts of one probe, in 3 to 13 runs per variant.


## Filter scan-below rerun: rules T58 to T59 (pre-registered BEFORE the run; written 2026-11-08 22:31 KST)

Private notes, never push. This file is a SECTION for `PREREGISTRATION.md`: the parent adds the pointer line there and in `CHANGELOG.md` (this session edits neither). Nothing below has run: `FilterBench.java` was edited and never compiled (the queue guard denies java), and no row of this rerun exists.

### The question

tiervec PR #57 (`981b0b7`, merged 2026-11-08 22:14 KST, closes humemai/tiervec #56, refs #12) added an opt-in `filterScanBelow(fraction)` on `GraphIndex`, `SealedGraph` and `TieredIndex` (default 0, off). With a filter and a fraction above 0 the search tests the predicate on 256 live slots spread over the index (`FilterPlan`, a fixed golden-ratio sample, the same for every query), and when at most that share passes it scans the allowed ids exactly instead of walking first; above the threshold nothing changes. The fix9 rows (T26 to T29, `research/own-vector-t26-t29-filter-20261108.md`) say what the walk-then-scan fallback costs: at s = 0.01 the p50 is 5.7 to 12.8 times the unfiltered p50 (T28 held only through its exact-scan clause, 35 of 36 cells on sift128 and 33 of 36 on dbpedia768), and at s = 0.1 under the clustered pattern on dbpedia768 the walk loses recall (T27, open and descriptive). This rerun asks what the option changes, at the settings the PR proposes.

### Arms, settings, protocol

- Build: the pinned build of the tiervec repository at `981b0b753374` (`build-pinned.sh`, built AFTER the edit of `src/harness/FilterBench.java` that adds `--scanBelow`; rows carry the column `sources` = `tiervec@<full sha>`). The fix9 rows came from the harness's own copies of the graph and tier sources (tag `own-vector-20261107-fix9`), a different build: the comparison with fix9 is therefore confounded by the build, and the SAME-BUILD CONTROL (below) is part of the protocol.
- Arms (the strings of the suite group `filter`): live graph, sealed graph (`sealed=true`), tier default, tier cap 1 (`maxSegments=1,mergeFan=2,mergeRatePerSec=0`); one JVM and one build per (arm, setting). The flat exact arm runs once (the same-build exact p50). IVF is not rerun (the option does not touch it).
- Settings: `--scanBelow 0.03` (the registered reading), `--scanBelow 0.1`, and the control: the option not given (nothing called, the index's own default). The option is written through the index's own setter, read back (a mismatch aborts the JVM) and recorded in the column `scan_below`.
- Cells: exactly the grid of T26 to T29: unfiltered baseline, allow-all, selectivities 0.5, 0.1, 0.01, 0.001 under the patterns random, range and clustered, efSearch 50 and 100 for every cell and 200 for the baselines and the cells at s <= 0.01, 1000 queries, one untimed warm pass and 3 timed passes, recall10 against the exact top 10 over the allowed set only (the cached truth of fix9). Datasets sift128 and dbpedia768, n = 100000, one queue line each.
- Predicate-call bound. With the option on, `walk_bound` (the call count above which a walk that never fell back is impossible) gains min(256, rows) per graph or segment for the sample calls that come before the walk; the rows add `scan_first_bound` (calls of a query whose every segment took the scan-first plan: rows + min(256, rows) per segment plus the tail rows) and `walk_then_scan_any_share` (the share of counted queries above it, that is a walk ran before a scan). `fallback_any_share` keeps its fix9 meaning, so a scan-first query counts as the "scan class" of T28 and the share of queries that took a walk first is read from `walk_then_scan_any_share`. Without the option the rows and columns are fix9's.
- Each JVM is pinned to cores 8-11 by the wrapper (assert: 4 cpus; every row carries `cpus`), after a wait for a quiet 8-11.

### Rules (pre-registered; all n = 1 per cell, one JVM per arm and setting, descriptive per DECISIONS #240)

- T26 unchanged, over every row of every arm and setting: zero returned ids outside the allowed set, zero duplicates, zero exceptions; the flat arm has recall10 at least 0.9995 in every filtered cell; every graph, sealed or tier cell whose counted queries all ran the exact scan (`fallback_any_share` at least 0.999) has recall10 at least 0.9995. Any violation fails T26 and nothing else is read until it is explained.
- T58 (the scan path). (a) T26 as above. (b) T28 at s = 0.01 under `--scanBelow 0.03`, per arm, pattern and ef, WITHOUT its exact-scan escape clause: p50 at most 3.0 times the unfiltered p50 of the same arm, setting and ef (the baseline cell of the same JVM). It passes when all 36 cells per dataset hold; the report prints the count, and the same table at 0.1 and the fix9 ratio beside each cell. (c) Answers equal where the plan must walk: at s = 0.5 and 0.1 under `--scanBelow 0.03` (both above 0.03, so the walk runs), per arm, pattern and ef in {50, 100}, recall10 within 0.0005 of the fix9 row of the same cell AND within 0.0005 of the same-build control, and `calls_p50_frac` below 0.5 (not the scan-first path). The rows hold no answers, so equal recall10 is the check; the report prints the largest difference against each. A pass means the option, when it does not choose the scan, changes nothing a user sees.
- T59 (the cost and the open gap). (a) Sampling cost at s = 0.5, ef 100, per arm and pattern, scanBelow 0.03 and 0.1: p50 at most 1.05 times the p50 of the fix9 row of the same cell (the 256 sample calls must not cost more than 5 percent). The same-build control and the control-to-fix9 ratio are printed beside it: a ratio to fix9 that is within the control-to-fix9 spread is the build and the run, not the sampling, and is reported so; the rule's verdict is the one against fix9 as registered. (b) The T27 clustered gap at s = 0.1 (dbpedia768 shows it), reported descriptively with no bar: recall10 off, at 0.03 and at 0.1 beside the unfiltered recall10, the path at 0.1 (scan-first share), and the latency cost of the scan at `--scanBelow 0.1` (p50 at 0.1 divided by the control p50). Whether the gap closes is read from these cells, per pattern and arm, not claimed from one. (c) Repetition: n = 1 per cell. Any claim of 1.3 times or more between two settings needs 5 or more JVMs per arm (DECISIONS #240: at least 2 times, 3 runs per arm; 1.3 to 2 times, 5 or more; below 1.3 times, 10 or more); the report counts the cells within 1.3 times.
- VOID. A row set is VOID when a cell of the grid is missing for an (arm, setting), any row has `cpus` other than 4, `sources` differs between rows or does not start with `tiervec@`, a row of a setting above 0 has a `scan_below` other than the setting, or a tier row has `tier_failures` above 0. A tier arm whose segment count is outside its layout (cap 1: exactly 1; default: 1 to 8) is VOID as in T26 to T29.

### The reading in advance

| outcome | what it means |
|---|---|
| T58 b holds at 0.03 (36 of 36) | at 1 percent allowed the scan-first plan answers in at most 3 times the unfiltered p50 without leaning on the scan class: the wasted walk of fix9 (5.7 to 12.8 times) is gone, and the cost is one predicate call per row plus the scoring of the allowed ids. |
| T58 b fails in some cells | read the failing arm: a tier with several segments pays one scan per segment (one predicate call per row either way, plus 256 sample calls per segment); a tier cell that fails while the graph holds points at segments, not at the option. |
| T58 c holds | at s = 0.1 and 0.5 the option leaves the walk's answers as they were; at 0.1 under scanBelow 0.03 nothing is scanned. |
| T58 c fails by a few 0.0001 | the harness builds in parallel, so the graph may differ between two builds of one seed: compare the control with fix9 first (the control-to-fix9 difference is the build); only a difference of the 0.03 rows from the same-build control is the option's. |
| T59 a holds | the 256 sampled predicate calls cost under 5 percent of the p50 at s = 0.5 and ef 100. |
| T59 a fails | read control/fix9 beside it before the sampling is blamed; the sample is 256 calls per segment, a share of a walk that costs several thousand distance evaluations. |
| T59 b | at `--scanBelow 0.1` and s = 0.1 the 256-slot sample decides the plan once per allow set (the sample is the same for every query), and an allow set at the threshold lands on either side: read the path column, not the setting. Closing the clustered gap through the scan is bought at the latency of the scan (the flat exact p50 of the same cell is the reference: 235 to 262 us at s = 0.01 and 478 to 725 us at s = 0.1 on sift128 in fix9); the gap is not "solved" by one dataset and one draw of the allow set. |

### Procedure (not rules)

- Files: `src/harness/FilterBench.java` (edited: `--scanBelow`, `walkBound` with the sample slack as an overload, `scanFirstBound`, the three columns only when the option is given; the two-argument `walkBound` and `measure` stay, so `FilterTest` parts D and E, which call neither, are unchanged), `filter-scanbelow/run_scanbelow.sh <sha12>` (needs `SB_DS`), `filter-scanbelow/test_scanbelow.sh <sha12>`, scorer `research/own-vector-filter-scanbelow-rerun-20261108.py` (`--selftest`, reads both datasets).
- Order inside the wrapper: scanBelow 0.03 (4 arms), 0.1 (4 arms), off (4 arms), flat. Rows go to `results-filter-scanbelow-<sha12>-<ds>/filter.jsonl`, tag `own-vector-20261107-fix11`; nothing is written to `results/filter.jsonl`.
- Not changed: the cells, the ground truth, the T26 to T29 bars, `suite.sh`, `FilterTest.java`.
- Not claimed: nothing here says the option should be on by default (the PR keeps it off for that reason): the threshold is a product decision for tiervec's maintainers, taken with the DBBench filter lane in view, and these rows are one input.



# Tiervec three-way comparison, phase 1: rules T40 to T47 (pre-registered BEFORE the run)

Written 2026-11-08 22:31 KST (from `date`). Source: the reviewed DRAFT `research/tiervec-three-way-DRAFT-20261108.md`, with the seven decisions of the parent session of 2026-11-08 applied. Nothing in this section has run, no row tagged `own-vector-20261107-fix12tw` exists, and `PREREGISTRATION.md` is NOT edited by this file: the parent appends it after reading. Every figure and threshold below is computed by `research/tiervec-three-way-gen-20261108.py` from the existing rows and files (never typed), and the scorer `research/own-vector-three-way-20261108.py` implements T40 to T47 as written here (`--selftest`, `--check-wrapper`, `--crosscheck`). Files of the study: wrapper `repros/own-vector-20261107/three-way/run_three_way.sh`, test `three-way/test_three_way.sh`, scorer and generator above.

## Decisions applied (binding, from the parent session)

1. The tiervec arms run from the tiervec REPOSITORY at a pinned SHA through the pinned build (`src/harness/build-pinned.sh`, `run-pinned.sh`, `PINNED=<sha12>`), not from the harness copies. The jvector arm is `src/harness/JvectorIndex.java` (jvector 4.0.2) as in the draft, compiled into the SAME harness build, so both arms run in the same JVM harness. The SHA is `THREEWAY_SHA` or, by default, origin/main of the clone as it is when the wrapper starts (no fetch); it is recorded in `PINNED.txt`, in the log and in the `sources` column of every row (`tiervec@<40 hex>`).
2. Headline build profile E: layer 0 degree 32 and efConstruction 100, ArcadeDB's default and the setting that does not flatter tiervec (our default is 200). Profile T (efConstruction 200 at the same degree) is reported next to it and is not the headline.
3. Phase 1 only. There is NO ArcadeDB arm in this section: no `ArcadeIndex`, no real engine, no `AD-*` rows. `JV-*` is jvector standalone shaped like the engine (its parameters and lifecycle), not the engine, and every sentence that quotes a result calls it jvector, never ArcadeDB. A phase 2 with a real engine arm is a dated amendment after `ArcadeIndex` exists.
4. Untimed lane (cores 8 to 11), descriptive per DECISIONS #240: this is the screen. A timed A/B on cores 6 and 7 only follows if a 1.3x claim is to be quoted outside the notes.
5. Foreign-CPU bar: the busy share of cores 8 to 11 at most 0.05 over 3 s windows of `/proc/stat`, with the wait-for-quiet of the diag wrapper (up to 120 s before each JVM).
6. 5 fresh JVMs per arm and run kind, rep-major order (with rotation, see Protocol).
7. The existing `matched-*` suite groups' rows (`matched-jvector`, `matched-graph`) are used in no rule. Their numbers appear below only as the labelled, degree-mismatched columns `JV16-200` and `G32-100`.

## Premises checked against the files

1. Degree matching. Our layer 0 has `2 * M` neighbours (`GraphIndex.java`: `this.maxDeg0 = 2 * p.M()`) and jvector's `maxConn` is the layer 0 degree (`new GraphIndexBuilder(bsp, dim, maxConn, beamWidth, ...)`, no hierarchy). Our default `M=16` (degree 32) matches jvector `M=32` (degree 32, the ArcadeDB default `maxConnections` 32, `beamWidth` 100). `matched-jvector` builds jvector with `M=16` (degree 16) and `matched-graph` builds ours with `M=32` (degree 64): both are mismatched although the suite.sh comments call them matched. The pair of this study is tier `M=16` against jvector `M=32`, and the one remaining difference is efConstruction, which the two profiles close.
2. jvector arm. `JvectorIndex` keeps the engine's lifecycle (adds go to an exact-scanned delta, `build()` is a full rebuild) and the engine's build parameters (`M` 32, `beamWidth` 100, overflow 1.2, alpha 1.2, no hierarchy, one pool of cpus - 1 threads). Its `describe()` line goes to stderr; the wrapper saves it per run and the scorer checks it (T40).
3. No engine arm exists in the harness (decision 3).
4. Hardware: the laptop has no AVX-512 (`/proc/cpuinfo` flags: avx2 yes, any avx512 flag no; model Intel(R) Core(TM) Ultra X9 388H; cores 8 to 11 max 4000000 kHz, `thread_siblings_list` of cpu8 is `8`, no SMT siblings). Every JVM arm uses the 256-bit AVX2 species.
5. Source sets. The existing rows below were measured on the harness COPIES of the tiervec sources (`src/tier`, `src/graph`, `src/flat`), which differ from the repo (`diff` line counts against origin/main `981b0b7 2026-11-08 Filtered search: opt-in scan-first plan for a small allowed share (#57)`: TieredIndex 755, Kernels 121). New rows come from the repo at the pinned SHA. The state table is therefore context for the thresholds, not a baseline of any rule; the regression cell of the queue line `ownvec-pinned-build-test` (T17 cell (99750, 250) split beam at the pinned build against the harness-copy rows) is the check that the two source sets agree, and it is read before this study's result is interpreted.

## The question

Is tiervec at least as good as jvector standalone, per tier, on sift128 (n = 100000, 128 dims, L2) and dbpedia768 (n = 100000, 768 dims, cosine), fp32, k = 10? "Per tier" means the three states the tiered index is in: a sealed graph segment (T1), a split-beam layout of two segments (T2s) and a graph segment plus an exact tail (T1t). "At least as good" is defined by the rules, never by the word. Untimed lane, descriptive: a speed claim for the paper or an upstream post is a timed A/B later.

## State at registration (existing rows; n=1, one build per arm, cores 8 to 11, `cpus` 4; harness-copy sources; computed by the generator)

p50 and p99 at equal recall are linearly interpolated between the two neighbouring ef points of the arm's own sweep (the T17 arithmetic); `out` = the target is outside the arm's sweep. `T1-200`, `T2s-200`, `T1t-200` are the T17 rows of the layouts (n-m, m) = (100000, 0), split beam (98000, 2000) and 99500 plus an exact tail of 500; `G-200` is `--index graph` (the mutable graph); `JV-100` is jvector `M=32,beamWidth=100`; `JV16-200` and `G32-100` are the degree-mismatched rows of premise 1, shown and used in no rule.

| dataset | arm | recall ef50 | recall ef100 | p50 us at 0.95 | p99 us at 0.95 | p50 us at 0.99 | p99 us at 0.99 | build s | held MB | RSS MB after sweep | cpus |
|---|---|---|---|---|---|---|---|---|---|---|---|
| sift128 | T1-200 | 0.9832 | 0.996 | 76.8 | 110.6 | 143.0 | 181.1 | 11.2 | 61.8 | 451 | 4 |
| sift128 | T2s-200 | 0.9839 | 0.9958 | 82.7 | 116.0 | 150.4 | 193.8 | 11.0 | 61.7 | 467 | 4 |
| sift128 | T1t-200 | 0.9835 | 0.9959 | 90.9 | 121.2 | 158.1 | 201.1 | 11.1 | 62.2 | 452 | 4 |
| sift128 | G-200 | 0.9828 | 0.9967 | 88.8 | 118.9 | 166.8 | 214.9 | 27.9 | 70.9 | 338 | 4 |
| sift128 | JV-100 | 0.9916 | 0.9983 | 121.8 | 172.7 | 208.2 | 272.9 | 16.0 | 67.1 | 451 | 4 |
| sift128 | JV16-200 | 0.9634 | 0.9897 | 151.2 | 257.4 | 248.0 | 349.1 | 16.7 | 61.0 | 395 | 4 |
| sift128 | G32-100 | 0.9829 | 0.9968 | 96.3 | 140.0 | 183.0 | 255.6 | 16.6 | 70.6 | 329 | 4 |
| dbpedia768 | T1-200 | 0.9598 | 0.9843 | 378.3 | 501.3 | 1059.8 | 1322.8 | 53.1 | 307.5 | 1885 | 4 |
| dbpedia768 | T2s-200 | 0.9609 | 0.984 | 449.0 | 591.5 | 1159.6 | 1435.9 | 57.5 | 307.5 | 1970 | 4 |
| dbpedia768 | T1t-200 | 0.96 | 0.9853 | 420.9 | 557.4 | 1058.3 | 1315.9 | 52.5 | 310.3 | 1956 | 4 |
| dbpedia768 | G-200 | 0.9598 | 0.9841 | 400.6 | 523.9 | 1085.5 | 1337.3 | 148.6 | 317.3 | 935 | 4 |
| dbpedia768 | JV-100 | 0.9681 | 0.9868 | 505.1 | 741.0 | 1360.1 | 1815.7 | 59.7 | 311.3 | 1243 | 4 |
| dbpedia768 | JV16-200 | 0.9324 | 0.9671 | 517.5 | 716.9 | 1723.2 | 2327.1 | 50.1 | 305.2 | 1190 | 4 |
| dbpedia768 | G32-100 | 0.9772 | 0.9912 | 483.8 | 676.0 | 1089.3 | 1428.9 | 158.6 | 321.9 | 945 | 4 |

Ratios from the same rows (tiervec arm over the other arm; below 1 = tiervec faster at equal recall):

| dataset | recall | tiervec arm | p50 / JV-100 | p99 / JV-100 | p50 / JV16-200 (mismatched) | p50 / T1-200 (the layout cost, T17) |
|---|---|---|---|---|---|---|
| sift128 | 0.95 | T1-200 | 0.63 | 0.64 | 0.51 | 1.00 |
| sift128 | 0.95 | T2s-200 | 0.68 | 0.67 | 0.55 | 1.08 |
| sift128 | 0.95 | T1t-200 | 0.75 | 0.70 | 0.60 | 1.18 |
| sift128 | 0.99 | T1-200 | 0.69 | 0.66 | 0.58 | 1.00 |
| sift128 | 0.99 | T2s-200 | 0.72 | 0.71 | 0.61 | 1.05 |
| sift128 | 0.99 | T1t-200 | 0.76 | 0.74 | 0.64 | 1.11 |
| dbpedia768 | 0.95 | T1-200 | 0.75 | 0.68 | 0.73 | 1.00 |
| dbpedia768 | 0.95 | T2s-200 | 0.89 | 0.80 | 0.87 | 1.19 |
| dbpedia768 | 0.95 | T1t-200 | 0.83 | 0.75 | 0.81 | 1.11 |
| dbpedia768 | 0.99 | T1-200 | 0.78 | 0.73 | 0.62 | 1.00 |
| dbpedia768 | 0.99 | T2s-200 | 0.85 | 0.79 | 0.67 | 1.09 |
| dbpedia768 | 0.99 | T1t-200 | 0.78 | 0.72 | 0.61 | 1.00 |

The largest ratio of any tiervec tier over `JV-100` in p50 or p99, both datasets, both recalls: 0.89. Same-arm session-to-session spread: the ladder registration table of `PREREGISTRATION.md` has the `graph` arm at ef 50 with p50 125.4 us (sift128) and 452.7 us (dbpedia768); the T17 rows of the same arm and ef have 119.2 and 429.8; the ratios are 1.052 and 1.053, so the same arm moves about 5 percent between two sessions on this lane.

Mixed phase rows (500 turns, 1 insert then 4 queries per turn at ef 100, base 100000, the latest row per index; the `tier` row is the natural default policy, NOT the one-segment layout, so it is a reference for the insert path only; the insert p99 of the tier across the 16 long T18 rows is 6.7 to 23.6 us):

| dataset | index | q p50 us | q p99 us | insert p50 us | insert p99 us | fresh hit rate | row time |
|---|---|---|---|---|---|---|---|
| sift128 | jvector | 379 | 548 | 0.458 | 23.8 | 1.0 | 2026-11-07T18:00 |
| sift128 | graph | 229 | 328 | 480.716 | 947.7 | 1.0 | 2026-11-07T20:25 |
| sift128 | tier | 796 | 1252 | 1.585 | 17.9 | 1.0 | 2026-11-07T22:27 |
| dbpedia768 | jvector | 1181 | 1614 | 0.891 | 26.2 | 1.0 | 2026-11-07T18:14 |
| dbpedia768 | graph | 762 | 959 | 1738.465 | 3096.0 | 1.0 | 2026-11-07T19:53 |
| dbpedia768 | tier | 3769 | 4480 | 3.729 | 23.0 | 1.0 | 2026-11-07T23:07 |

## Arms and protocol

Profile E (headline): layer 0 degree 32 (tier `M=16`, jvector `M=32`), efConstruction 100. Profile T: efConstruction 200 at the same degree. Common arguments: `--dataset D --n 100000 --nq 1000 --mmap 0`, `XMX=4g`, `MEMMAX=6G`. TB = `M=16,buildThreads=3,tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0` (the worker never seals or merges, so the layout is what the knobs say; `M` and `buildThreads` are written out so that the row's `ctor` proves them). MB = `M=16,buildThreads=3,maxSegments=1,mergeFan=2,mergeRatePerSec=0,mergeAll=true,tailLimit=2000` (the cap 1 baseline of T18: the base is merged into one segment before the first query, and 500 inserts stay inside the 2000-row tail). The table is exactly the block between `ARM-TABLE-BEGIN` and `ARM-TABLE-END` of the wrapper; the scorer's `--check-wrapper` compares it line by line.

| run | what | build knobs |
|---|---|---|
| recall `T1-100`, `T1-200` | tiervec, one sealed segment (100000, 0) | TB, efConstruction 100 or 200, `sealEvery=100000` |
| recall `T2s-100`, `T2s-200` | tiervec, split beam (98000, 2000) | TB, efConstruction 100 or 200, `sealEvery=98000,splitBeam=true` |
| recall `T1t-100`, `T1t-200` | tiervec, one segment 99500 plus exact tail 500 | TB, efConstruction 100 or 200, `sealEvery=99500,noFinalSeal=true` |
| recall `JV-100`, `JV-200` | jvector 4.0.2 standalone (the engine's parameters and lifecycle, emulated) | `M=32,beamWidth=100` or 200, `threads=3`, `workDir` in the study's own directory |
| mixed `T-100`, `T-200` | tiervec cap 1 plus the exact tail, insert and query loop | MB, efConstruction 100 or 200 |
| mixed `JV-100`, `JV-200` | jvector, adds into its exact delta map | as the recall arms |

Every recall run is one JVM: build, then the sweep `--sweep efSearch=10:20:50:100:200:400` on that one build (1 warm-up pass, then 3 measured passes of 1000 queries per ef), one row per ef. Every mixed run is one JVM: build, then `--turns 500 --insertsPerTurn 1 --set efSearch=100`. 5 fresh JVMs per run kind and arm (repetitions 1 to 5), each with its own build. The tier layouts at the mixed run are states of a workload, so `T2s` and `T1t` take no mixed run.

Protocol (the wrapper enforces each point, the scorer re-checks what a row can show):

- Pinned sources: `build-pinned.sh` is the only thing the wrapper builds, and only if `harness-pinned-<sha12>` does not exist yet (the directory is immutable per SHA and is reused). Batch 2 (T42) reads batch 1's SHA and ground-truth hash and refuses a different one.
- Each JVM is started under `taskset -c 8-11` with the wrapper asserting first that a process so pinned sees exactly 4 cpus; the row's `cpus` must be 4 (the diag attempt 1 lost every run to an inherited 5-cpu pin).
- Wait-for-quiet before every JVM: the busy share of cores 8 to 11 in 3 s windows of `/proc/stat` at most 0.05, for up to 120 s; the seconds waited are recorded; if it never gets quiet the run's `.foreign.txt` is written and the run is VOID. Only the time BEFORE a JVM is checked, not the run window itself (the lane discipline of CORES.md covers that).
- Order: repetition-major. The outer loop is the repetition, the inner loop runs the 12 runs of the table starting at position (rep - 1) mod 12, so the arms are interleaved in time and none always runs first. The registered statistic pairs the runs of one repetition (ratios `X rep i / Y rep i`) only for the top-up and guard words; the cell ratio is the ratio of medians.
- Per run: its own result file `<kind>-<ds>-<arm>-r<rep>.jsonl` (Bench `--results`), a GC log (`-Xlog:gc*,safepoint`), the JVM stderr (INFO and WARN lines, among them the jvector `describe()` line), the command line, the waited and foreign files. Bench has no per-query trace outside its p99 mode (which would change the measured loop), so there is none. Nothing outside `results-three-way-<ds>` and `three-way-<ds>` (and the pinned build) is written; the ground truth is read, never written, and its sha256 is recorded.
- Completeness: the wrapper exits 3 unless every arm of every run kind has 5 valid runs (right row count, `cpus` 4, tag and `sources` on every row, GC and stderr logs present, empty foreign-load file).

Held equal (the rows prove each one, see VOID): dataset files and the 1000 queries, the exact ground truth `gt/<ds>-n100000-nq1000-<metric>-k100.gt` (one file per dataset, its sha256 recorded), k 10, one query thread, the same ef values for every arm, layer 0 degree 32, heap `-Xmx4g`, cgroup 6G, G1 (the JDK 25 default), the same JDK 25, the flags `--add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false` (the harness `run.sh`), cores 8 to 11 with `cpus` 4 (jvector `threads` 3 and tier `buildThreads` 3).

## Figures (per JVM; the report gives the median over the valid JVMs and the min to max; percentile = `sorted[ceil(p x n) - 1]` as the harness)

- F1 recall@10 at every ef of the sweep.
- F2 p50 and p99 per query at equal recall r in {0.95, 0.99}: per JVM, interpolated over that JVM's own sweep; a target outside the sweep makes the cell `incomplete`, never a pass.
- F3 build seconds (`build_s` of the recall run, equal build threads) and, separately, of the mixed run (a second build, policy-built for the tier arm, not comparable with the one-shot seal of `T1`).
- F4 memory: `bytes_held_mb` as the index reports it, `heap_delta_mb` after a full GC, `rss_after_sweep_mb` and its `RssAnon` part.
- F5 insert latency p50 and p99, `fresh_hit_rate` and the query p50 and p99 of the loop at ef 100 (mixed run).
- F6 identity: the `sources` SHA, the jvector `describe()` line, tier `tier_segmentSizes`, `tier_tailSize`, `tier_failures`, the ground-truth hash, `cpus`.

## VOID rules (T40; a run is VOID, shown with its reason and left out of every verdict, when one fails)

`cpus` is not 4; `n`, `dataset`, `index`, `harness` tag, `nq` or `metric` is not the arm's; the `ctor` of a row is not the arm's definition (the `workDir` path aside); no `sources` column, or `sources` not `tiervec@<40 hex>`, or different from the other runs of the dataset; a recall run without all six ef points or without exactly 6 rows (a mixed run without exactly 1 row); for tier arms `tier_segmentSizes` and `tier_tailSize` not the intended layout oldest first (recall: [100000] and 0, [98000, 2000] and 0, [99500] and 500; mixed: the first segment at least 100000 and segments plus tail adding to 100500) or `tier_failures` not 0 (the T17 rule); for jvector arms the stderr `describe()` line not carrying `jvector=4.0.2`, `arm=fp32`, `M=32`, the arm's `beamWidth`, `threads=3` and the `Panama` Vector API provider; a mixed row with `fresh_hit_rate` below 1.000 (reported as a failure, never averaged) or not 500 turns; no ground-truth hash file; foreign CPU load before the JVM (`.foreign.txt` nonempty) or no wait-for-quiet record; no GC log. A run VOID for any reason is replaced only through a dated amendment (the wrapper never overwrites). Fewer than 5 valid JVMs for an arm of a decision cell: the cell is `incomplete`. A change of an arm definition after the first row is a new experiment.

## Rules (pre-registered)

Status words as T13/T21: `above` = at least 4 of 5 valid runs (80 percent with 10) above the threshold, `below` = at least that many at or below it, else `split`. Two arms differ only when the min to max ranges of their 5 values do not overlap, otherwise `inconclusive`, never a verdict. A decision cell is (dataset D, tiervec arm X of the tiers T1, T2s, T1t at a profile, recall target r in {0.95, 0.99}); its comparator Y is the jvector arm of the SAME profile (profile E: `X-100` against `JV-100`; profile T: `X-200` against `JV-200`). q(X, Y) = median p50(X) / median p50(Y) at equal recall over the valid JVMs, and q99 the same for p99.

- T40 (validity). The VOID rules above, computed first. A dataset with an `incomplete` decision cell has no verdict.
- T41 (the latency claim, per tier). Status of a cell: `ahead` when q is at most 0.90 and the ranges are disjoint; `parity` when q is above 0.90 and at most 1.10, or q is at most 1.10 with overlapping ranges; `behind` when q is above 1.10 and the ranges are disjoint; else `inconclusive`. "At least as good" holds for the cell when it is `ahead` or `parity` in BOTH p50 and p99. Thresholds: 1.10 is about twice the 5 percent same-arm spread of the state table (1.052 and 1.053; the generator asserts it); 0.90 is the mirror. The existing rows put every tiervec tier at most 0.89 of `JV-100` (harness copies, profile mismatch included), so the bar leaves headroom and a `behind` result would be a surprise.
- T42 (claim size). A sentence "tiervec is N times faster at equal recall" is quoted only when q is at most 1/1.3 = 0.77 with disjoint ranges in BOTH p50 and p99 (the draft named p50; both is the stricter reading adopted here), with 5 valid JVMs per arm (the repetition rule: 1.3x or more needs 5 or more fresh JVMs), and with the note that it is a screen on the untimed lane; N is the smaller of the two factors, rounded down to 0.1. A cell with q between 0.77 and 1.10 is quoted as `ahead` or `parity` without a factor. Top-up: every cell whose p50 q is above 0.77 and below 1.30 and for which fewer than 4 of the 5 paired ratios (`X rep i / Y rep i`) lie in 0.90 to 1.10 gets 5 more fresh JVMs per arm of that dataset (`THREEWAY_BATCH=2`, repetitions 6 to 10, same SHA and ground truth), reported as a second batch next to batch 1 and as a combined table (80 percent words), never merged silently. By construction an `ahead` cell with q between 0.77 and 0.90 asks for the top-up; the screen is allowed to stay a screen.
- T43 (recall guard). At ef 100 the median recall of a tier arm is not below the matched jvector arm's by more than 0.01 (a curve that sits lower makes the interpolation read at a different ef; both curves are in the table). A miss makes the cell's verdict `NOT SHOWN`; the cells are still read at their interpolated recall.
- T44 (build guard, no speed claim). The recall-run build seconds of a tier arm over the jvector arm of the same profile are at most 2.0, by status words over the paired ratios (`ok` = `below`, `breach` = `above`). Source: the tier layouts build at 0.69 to 0.96 of `JV-100` across both datasets in the existing rows (T1-200: 11.2 s and 53.1 s against JV-100 16.0 s and 59.7 s), and the single-thread mutable graph `G-200` builds at 1.74 (sift128) and 2.49 (dbpedia768) of it. 2.0 is about twice the largest existing tier ratio; it is a generous screen: it flags the one-thread builder on dbpedia768 but NOT on sift128 (1.74 is below 2.0), so it does not separate the two cases there.
- T45 (memory guard). `bytes_held_mb` of a tier arm at most 1.10 of the matched jvector arm's, same status words and pairing. Existing T1 over JV-100: 0.920 (sift128) and 0.988 (dbpedia768); largest of the three tiers 0.997. RSS after the sweep has NO bar and is reported with its ratio; the existing rows have the tier at 1.00 (sift128) and 1.52 (dbpedia768) of JV-100 (1885 MB against 1243 MB), a gap that held memory does not explain; the report prints `RssAnon` and the heap delta next to it so that the reading can be checked.
- T46 (insert path). For the tier mixed arms `T-100` and `T-200`: `ins_p99_us` at most 50 in at least 4 of 5 runs (status words) and `fresh_hit_rate` 1.000 in every run (a miss is a VOID reason). The bar is the T18 bar (the 16 long T18 rows are 6.7 to 23.6 us). jvector (a delta map put: 0.46 and 0.89 us p50 and 23.8 and 26.2 us p99 in the existing rows) has no bar; the table shows both side by side with the semantics of each in the header.
- T47 (verdict, computed by the scorer, never typed). Per dataset, tier and profile: `AT LEAST AS GOOD as jvector` when T41 holds in both cells (recall 0.95 and 0.99) and T43 is `ok`, else `NOT SHOWN` with the reasons, or `NO VERDICT (incomplete)`. The guards T44, T45 (per tier arm) and T46 (per profile) are printed as `ok`, `breach` or `split`. The matrix is 3 tiers x 2 profiles x 2 datasets = 12 verdicts; profile E is the headline. The cross-profile cells (tiervec 200 against jvector 100: what a user gets by default) are printed descriptively and enter no rule.

## The reading in advance (the outcome number the scorer prints; precedence 0, 4, 5, 6, 3, 2, 1)

0. INCOMPLETE: a decision cell lacks valid runs, a dataset is missing, or a guard is incomplete. No outcome number, no verdict for that dataset.
4. A `behind` cell anywhere in the headline matrix (profile E): tiervec costs more than jvector at ArcadeDB's parameters in that cell. If the cell is a layout arm (T2s or T1t) while T1 holds, it is a regression against T17 (which allows 1.3 against the tier's own graph); the first suspect is the source set (premise 5), then the pin. If T1 itself is behind the existing rows were wrong or the pinned sources differ; the pinned regression cell decides which.
5. T43 miss in the headline matrix, nothing behind: not a failure by itself (equal recall is the fair axis) but it moves the interpolated cells to higher ef where the tiers differ in cost; the cells are read as printed.
6. A guard (T44, T45 or T46) not `ok` in the headline matrix with nothing behind: tiervec is faster per query but pays for it in build time, memory or insert latency, and the report says so in the same sentence as the speed result.
3. No `behind`, but at least one headline cell `inconclusive` (ranges overlap with q above 1.10): the top-up of T42 or the timed A/B decides; no sentence of "at least as good" for that tier. (Outcome 3 is new: the draft had no outcome for inconclusive cells.)
2. The headline (profile E) holds everywhere and profile T does not (a `behind`, `inconclusive` or T43 miss at efConstruction 200): the result depends on efConstruction, jvector gains more from the extra build effort than tiervec, and the claim is made at profile E only.
1. T41 holds in every cell of both profiles on both datasets, T43 `ok`, guards `ok`: tiervec's graph tier and its layouts cost no more than jvector's standalone graph at equal recall, on both datasets, on this lane, at ArcadeDB's build parameters and at ours. A screen result, not a speed claim: the next step is the timed A/B on cores 6 and 7 (`T1` against `JV`, A/A control, #240 rules). Where q is at most 0.77 the report may say "faster" only after T42.

(The draft's outcome 3, a real engine arm behind or within jvector, belongs to phase 2 and is dropped here; the numbering above is the registered one.)

## What it does not claim

Nothing about ArcadeDB itself: the arm is jvector standalone with the engine's parameters and lifecycle, one JVM harness, not the engine, SQL or Cypher (those add the path costs of `vector-paths-20261028`), and a faithful emulation is a question phase 2 answers. Nothing about speed on other hardware, at 1M vectors, in other dimensions, with quantization (fp32 only), under concurrent queries or with filters (T26 to T29 cover filters separately). jvector 4.0.2 is the version the engine ships, not the newest jvector. A single SHA of tiervec (the one recorded in the rows) and one JDK (25, untimed; the both-JDKs repeat belongs to a result that goes upstream). The foreign-load bar covers the time before each JVM, not the run window. Untimed lane: no cell of this study is a timed A/B and none is quoted as one.

## Run-time estimate (ESTIMATE from the existing rows, not measured)

Computed by the generator: per run, the build seconds of the existing row of the same layout (`T1-200`, `T2s-200`, `T1t-200`, `JV-100`; the mixed arms use the build of the existing cap 1 and jvector mixed rows), plus for recall runs the sweep at the p50 of the existing rows (6 ef values x 4 x 1000 queries, which underestimates the tail), plus 20 s of JVM start, data and ground-truth read, 6 s of typical wait-for-quiet (ASSUMPTION) and 3 s for the 500-turn loop. EfConstruction 100 builds faster and 200 slower than the rows used, so the figure is an upper bound for the first and a lower bound for the second.

| dataset | seconds per run for one repetition (12 runs) | hours per repetition | hours for 5 repetitions |
|---|---|---|---|
| sift128 | T1-100 44, T2s-100 44, T1t-100 44, JV-100 54, T1-200 44, T2s-200 44, T1t-200 44, JV-200 54, mixed T-100 54, mixed JV-100 44, mixed T-200 54, mixed JV-200 44 | 0.16 | 0.79 |
| dbpedia768 | T1-100 98, T2s-100 104, T1t-100 98, JV-100 117, T1-200 98, T2s-200 104, T1t-200 98, JV-200 117, mixed T-100 152, mixed JV-100 89, mixed T-200 152, mixed JV-200 89 | 0.37 | 1.83 |

About 0.79 h for sift128 and 1.83 h for dbpedia768 on the untimed lane, 2.6 h for the two. The draft's estimate for its six arms without the engine arm was (rows quoted from section C of the draft; it had no `T2s-100`, `T1t-100` or separate recall and mixed runs of profile E):

| dataset | seconds per arm (recall run plus mixed run) | hours (5 JVMs) |
|---|---|---|
| sift128 | T1-100 69, T1-200 69, T2s-200 69, T1t-200 70, JV-100 84, JV-200 84 | 0.62 |
| dbpedia768 | T1-100 165, T1-200 165, T2s-200 175, T1t-200 165, JV-100 191, JV-200 191 | 1.46 |

If the machine never gets quiet the wait-for-quiet adds up to 120 s per JVM, 2.0 h per dataset at most (and those runs are VOID). A T42 top-up adds up to the same again for the datasets concerned. Memory: NEED_GB 7 as the other tier lines (heap 4g, cgroup 6G).

## Procedure notes

- A VOID run is not rerun silently: the wrapper never overwrites, so a replacement is a dated amendment that names the (arm, rep) and the reason, run by a short wrapper call or by hand with the same command line (the `.cmd.txt` file of the run).
- The state table uses harness-copy rows and the pinned build is new: if the pinned regression cell shows the two source sets disagree, the state table stays context and T41 to T47 are read on the new rows only.
- The scorer prints VOID reasons, an INCOMPLETE notice and the outcome number; the verdict is the scorer's text. `--crosscheck` reproduces the draft's tables string for string from the existing rows.
- Phase 2 (a real engine arm) needs `ArcadeIndex` (draft prerequisite P1) and a dated amendment of this section; nothing here changes when it lands.



# Tiervec native rung: rules T50 to T57 (pre-registered BEFORE the run)

Written 2026-11-08 22:36 KST (from `date`) as a section to append to `PREREGISTRATION.md` after the parent has read it; this file does not edit that file. No row tagged `own-vector-20261107-fix12` exists and nothing of the native rung has run or built when this is written. Files: `repros/own-vector-20261107/native-rung/` (`src/com/humemai/vec/NBench.java`, `build_native.sh`, `run_native_rung.sh`, `p0_smoke.sh`, `test_native_rung.sh`) and the scorer `research/own-vector-native-rung-20261108.py`. Derived from `research/tiervec-native-rung-DRAFT-20261108.md` with the parent's decisions applied; the differences from the draft are in the last block.

## The question

How does the tiervec native image compare with the JVM on the cells we already measure on the JVM (the T17 layout cells and the T13 p99 cells), and what does it cost or save for agent-memory use: process start to first query, and RSS idle and loaded at 10000 and 100000 vectors? Untimed lane (cores 8 to 11), descriptive (DECISIONS #240). A speed claim of 1.3x or more that is to be quoted outside the notes needs a timed A/B later; this rung decides what is worth timing.

## Decisions applied (the parent's, binding)

1. Library source: the tiervec repository at a pinned SHA, never the harness copies of `src/flat`, `src/graph`, `src/ivf`, `src/tier`. Proposed pin: `981b0b753374468b0f947a82baf9789e3456f795` (main at registration: "Filtered search: opt-in scan-first plan for a small allowed share (#57)", 2026-11-08 22:14 KST). `build_native.sh SHA` stages `src/main/java` and `src/main/resources` of that commit with `git archive` (a read of committed objects) and compiles NBench against them; the SHA and the sha256 of every compiled source are in `BUILD-RECORD.txt` and, as `tiervec@<sha>`, in the column `sources` of every row.
2. GraalVM: the local Community build `25.4.4.1.1` (`~/build-scratch/graalvm-dl-25.4.4.1.1/graalvm-community-25.4.4.1.1+1.1`), its version in the column `graalvm` of every row and in the name of the build directory. The CI line `GraalVM Community 25.0.2` stays correctness evidence only.
3. sift128 first (stage 1). dbpedia768 (stage 2) only after the stage 1 report has been read and (a) T50 holds in every cell of sift128 and (b) P0 printed `simd=yes`. The gate is a file: `run_native_rung.sh dbpedia768` refuses unless `~/build-scratch/own-vector-20261107/native-rung-stage2.go` exists, which the parent creates by hand after reading both.
4. The JVM arms use the same classes as the image arms: one `javac` of NBench and the pinned sources into `classes/` of the build directory; the images are built from those classes, the JVM arms run them.
5. Foreign CPU: the busy share of cores 8 to 11 over 3 s windows must be at most 0.05 before every process (wait up to 120 s, `waited` and `foreign` files per process); 5 fresh processes per arm and cell; REP-MAJOR order (outer loop the rep, the arm order rotated by one position per rep).
6. Untimed descriptive screen on cores 8 to 11 (see the question).
7. The figures for agent-memory use: process start to first query, idle and loaded RSS at 10000 and 100000 vectors, native against JVM (cell C3).

## State at registration: the JVM rows the native rows are read against (computed by script from the result files: `--reference`)

| dataset | layout | p50 us ef50 | p50 us ef100 |
|---|---|---|---|
| sift128 | T1-200 | 100.9 | 180.3 |
| sift128 | T2s-200 | 109.7 | 189.0 |
| sift128 | T1t-200 | 116.0 | 196.3 |
| dbpedia768 | T1-200 | 407.2 | 717.7 |
| dbpedia768 | T2s-200 | 482.9 | 800.0 |
| dbpedia768 | T1t-200 | 451.0 | 758.7 |

| dataset | arm | runs | loop q p99 us | quiet p99 us | ratio range | ins p99 us | build s |
|---|---|---|---|---|---|---|---|
| sift128 | c8t2000 | 5 | 1841 | 964 | 1.85 to 2.16 | 3.1 | 8.2 |
| sift128 | c2t500 | 5 | 2347 | 303 | 4.38 to 11.56 | 1.8 | 13.5 |
| dbpedia768 | c8t2000 | 5 | 5425 | 4350 | 1.23 to 1.25 | 7.1 | 47.7 |
| dbpedia768 | c2t500 | 5 | 4905 | 1397 | 3.28 to 3.73 | 7.7 | 64.9 |

`check-sources` output (the same tables recomputed and compared with the figures of the draft, and every bar below against its source): "check-sources: 12 T17 reference values and 4 T13 baselines equal the section's figures; ladder ratios [1.56, 1.5, 1.29, 1.31] (min 1.29, max 1.56 = the T51 acceptable bar); T17 bar 1.3x, T13 bar 2.0 with the 4-of-5 rule, NOT COMPARABLE bar 0.002 found in PREREGISTRATION.md; same-arm spread 1.052 and 1.053, T50 bar 0.10 = twice the larger rounded down; the BAR_HELD 0.05 and the 128 MB, 2.5 x persisted rule of J-Ssmall are registered choices without a source row"

## Arms (every row is one fresh process; the same NBench classes and arguments for every arm)

| arm | what | launch |
|---|---|---|
| `J-G1` | JVM, G1 (JDK 25 default), Vector API kernels: the JVM side | `jdk25/bin/java --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Xmx4g -cp classes com.humemai.vec.NBench` |
| `J-S` | as `J-G1` with `-XX:+UseSerialGC`: the collector of the image, to split collector from compilation | same, plus the flag |
| `J-Ssmall` | cold cells only: JVM, Serial GC, `-Xmx` = the larger of 128 MB and 2.5 times the persisted bytes of the cell | same, `-Xmx<small>m` |
| `N-V` | image with the Vector API kernels (the CI vector line) | `native-image -cp classes:<staged src/main/resources> --no-fallback --add-modules jdk.incubator.vector -H:+VectorAPISupport -J-Xmx5g -H:NumberOfThreads=2 -o nbench-vec com.humemai.vec.NBench`; run `nbench-vec -Xmx4g` |
| `N-S` | image with the scalar kernels (the CI scalar line, no module) | `native-image -cp classes --no-fallback -J-Xmx5g -H:NumberOfThreads=2 -o nbench-scalar com.humemai.vec.NBench`; run `nbench-scalar -Xmx4g` |
| `N-E` | image as the ENGINE builds today: the module added and the builder default for `-H:+VectorAPISupport`. `native/pom.xml` passes `--add-modules=jdk.incubator.vector` and no `VectorAPISupport` option; the draft's `N-S` (no module) is what the CI scalar job builds, not what the engine builds | as `N-V` without `-H:+VectorAPISupport` |
| `N-Vsmall` | cold cells only: `N-V` run with the same small `-Xmx` as `J-Ssmall` (the image takes `-Xmx` at run time) | `nbench-vec -Xmx<small>m` |

The resource flags `-J-Xmx5g -H:NumberOfThreads=2` are not code generation (as `native-image-smoke/build.sh`); `-O3` and `-march` are NOT passed (the CI lines pass neither; the default x86-64 level of this GraalVM already has AVX2 and FMA, and the laptop has no AVX-512, so the species is 256 bits in the JVM and in `NKernels`). The P0 toy of `native-image-smoke` (`-O3 -march=x86-64-v3`) therefore differs from the rung in those two flags; P0 here uses the CI lines. Builds run under `systemd-run --user --scope -p MemoryMax=6G -p MemorySwapMax=0 timeout 900`; the build log must show no fallback image; `sha256` and size of every binary are in `BUILD-RECORD.txt`, and `run_native_rung.sh` recomputes them before the first process and passes the sha256 in every row.

## Cells

- C1 layout (the T17 decision cells): dataset in sift128 (stage 1) and dbpedia768 (stage 2), n = 100000, the layouts `T1-200` (`TD,sealEvery=100000`), `T2s-200` (`TD,sealEvery=98000,splitBeam=true`) and `T1t-200` (`TD,sealEvery=99500,noFinalSeal=true`) with `TD = tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0`; `NBench recall --sweep efSearch=20:50:100:200`, 1 warm-up pass and 3 measured passes of 1000 queries per ef. 5 processes per arm and layout, arms `J-G1 J-S N-V N-S N-E`.
- C2 p99: the T13 baselines `c8t2000` (default config) and `c2t500` (`maxSegments=2,mergeFan=2,tailLimit=500`); `NBench mixed-p99`: 300 turns x 20 inserts, 4 queries per turn, in-process quiet baseline of 3000 queries before the first insert and again after the settle, unpaced (as `Bench.mixed --p99 1`). Not in an image and therefore not run: trace files, GC logs, per-thread allocation (the T14 attribution); the figures are those of T13: quiet p99, loop p99, p99.9, max, fraction of loop queries above twice the quiet p99, insert p99. 5 processes per arm and cell, arms `J-G1 J-S N-V N-S N-E`.
- C3 cold start and footprint: n in 10000 and 100000, T1 layout, `TD`. One untimed JVM `NBench prep` per size builds the tier and `TieredIndex.checkpoint(dir)`s it (directory per SHA, reused). Then per rep, arm and size TWO fresh processes: `cold --exitAfterFirst 1` (open, first query, row, exit: the start times) and `cold --exitAfterFirst 0` (open, first query, 2 s idle, 3 passes of the queries: idle and loaded RSS). Arms `J-G1 J-S J-Ssmall N-V N-S N-E N-Vsmall`. The cold processes run under `taskset` and `timeout` only (no `systemd-run` scope: its setup time would sit inside the start time); no GC is induced, so RSS is the footprint of a process as it sits. Ground truth at n = 10000 is made by `NBench gt` on the JVM when the cache lacks it (scalar brute force, ties to the lower row, same file format as `Bench gt`).

## Figures

Same column names as the JVM rows where one exists: `recall10`, `p50_us`, `p99_us`, `mean_us`, `build_s`, `bytes_held_mb`, `rss_mb`, `rss_after_build_*`, `rss_after_sweep_*`, `rss_hwm_mb`, `q_p99_us`, `quiet_pre_p99_us`, `ins_p99_us`, `fresh_hit_rate`, `tier_*`, `cfg_*`; percentile = `sorted[ceil(p x n) - 1]`. New columns: `runtime` (`jvm` or `image`), `arm`, `rep`, `gc`, `heap_flags`, `heap_max_mb`, `graalvm`, `binary_mb`, `binary_sha256`, `sources`, `kernels_vector`, `kernels_native`, `kernels_jvm`, `kernels_lanes`, `nk_init`, `kernels_reason`, `gt_crc32`, `vmhwm_mb`, `ratio_p99`, `q_above2x_frac`, `loop_adds`; cold rows: `t_main_ms`, `t_open_ms`, `t_first_query_ms` (from the wrapper clock `date +%s%N` before the launch), `open_ms`, `first_query_us`, `rss_first_*`, `rss_idle_*`, `rss_loaded_*`, `persisted_bytes`; the wrapper writes `<label>.wrap.txt` (`t0_ns`, `t1_ns`, `rc`), from which the scorer computes `t_wrap_total_ms` of the exit-after-first process (shutdown included, `taskset` and `timeout` launch cost equal for every arm). The kernels line is a set of row columns, not only a log line.

## VOID rules (shown, left out of every verdict)

`cpus` not 4 (an image that does not honour the pin: `IMAGE_EXTRA_FLAGS=-XX:ActiveProcessorCount=4` goes into the run line and the test, and into `heap_flags`); the kernels line not the arm's (`N-V` and `N-Vsmall`: `kernels_vector` and `kernels_native` true, `kernels_lanes` 8, `nk_init` `buildtime`, runtime image; `N-S`: `kernels_vector` false; `N-E`: runtime image and a kernels line present, no expectation on its value; `J-*`: `kernels_jvm` true); a binary whose sha256 differs between the rows of one batch; ground truth `gt_crc32` differing from the `J-G1` rows of the dataset and size; `tier_failures` not 0; for C1 `tier_segmentSizes` and `tier_tailSize` not the layout (T17 rule); for C2 `loop_adds` not turns x inserts per turn (6000) or `fresh_hit_rate` below 1.000; for C3 `size` not n; a recall sweep without all four ef; foreign CPU on cores 8 to 11 (a non-empty `.foreign.txt`) or a missing sidecar; a process exit code other than 0; fewer than 5 valid processes in a decision cell is `incomplete`. A cell where the median recall of N-V and J-G1 differ by more than 0.002 at the same dataset, layout and ef is `NOT COMPARABLE` and left out of every ratio (the ladder rule).

## Thresholds and their sources (each asserted by `--check-sources`, which also recomputes the reference tables above)

| threshold | value | source |
|---|---|---|
| T50 regression bar | 10 percent | twice the 5 percent same-arm session spread (graph arm at ef 50: ladder table 125.4 and 452.7 us against T17 rows 119.2 and 429.8 us, ratios 1.052 and 1.053) |
| T51 parity bar | 1.30 | the T17 layout bar in `PREREGISTRATION.md` ("at most 1.3x") |
| T51 acceptable bar | 1.56 | the largest Java against hnswlib ratio of the ladder table (1.56, 1.50, 1.29, 1.31) |
| T52 bar and status rule | 2.0, 4 of 5 | T13 in `PREREGISTRATION.md` |
| NOT COMPARABLE | recall gap 0.002 | the ladder rule in `PREREGISTRATION.md` |
| bytes held equal | 5 percent | registered choice, no source row |
| J-Ssmall heap | larger of 128 MB and 2.5 x persisted bytes | registered choice, no source row; a JVM tuned for footprint also has `-Xss`, `-XX:TieredStopAtLevel=1` and CDS choices, left at defaults on purpose |
| P0 SIMD rule | R at least 2.0 and at least half the JVM control's R | registered choice, no source row: R = scalar twin time over `Kernels.dot` time at 768 dims in the `SPEED` line of the same job; 8 lanes bound R at about 8, below 1.5 the kernel is no faster than its scalar twin |

## P0 (prerequisite, its own queue line, `p0_smoke.sh`)

Builds the repo's own `NativeSmoke` from the pinned sources with the CI lines (vector image, scalar image, plus the engine-like image informationally) and runs `native-vector`, `native`, and the JVM controls `jvm-vector` and `jvm`, pinned to cores 8 to 11. It writes `P0-VERDICT.txt`: `simd=yes` when the vector image passed its own checks and R(native-vector) is at least 2.0 and at least half of R(jvm-vector); `simd=no` when it failed or R is below 1.5; else `simd=unclear`. It also records the builder default of `-H:+VectorAPISupport` (`native-image --expert-options-all`). Two decisions are read from it before the rung is queued: (1) if the engine-like image runs the Vector API as uncompiled lane loops (its R far below 1, "hundreds of times slower" in the toy's words), the `N-E` arm is removed from the arm tables of `run_native_rung.sh` and of the scorer together (`--check-wrapper` enforces that they agree) so that no process runs for hours; (2) the stage 2 gate above.

## Rules (descriptive, n = 5 processes per arm and cell; status words as T13: `above` = at least 4 of 5 valid runs above the threshold, `below` = at least 4 of 5 at or below, else `split`; ratios are ratios of medians of the valid processes, ranges are min to max)

- T50 (regression and validity). The VOID rules first. `J-G1` of NBench reproduces the T17 rows of the same layout within 10 percent in p50 at ef 50 and ef 100 (the reference rows above ran on the harness copies, so a miss points first at the source pin or at NBench); a cell outside is `DIFFERS FROM T17`, the pair is still read. T50 holds for a dataset when no cell DIFFERS and no decision cell is `incomplete`.
- T51 (query speed, C1; the claim). Per cell (layout, ef 50 or 100): q = median p50(`N-V`) over median p50(`J-G1`). `parity` when q is at most 1.30 in at least 4 of the 6 cells of the dataset; `acceptable` when q is at most 1.56 in all 6; else `slower`; fewer than 5 valid runs per arm in any cell is `incomplete`. A cell with overlapping min-to-max ranges of the two arms is printed as inconclusive and counted in the verdict line (the status word comes from the medians). The same arithmetic for `N-S` (what the CI scalar job builds), `N-E` (what the engine builds today) and `J-S` (the collector effect) over `J-G1` is reported with no bar. A claim of 1.3x or more needs the 5 processes (DECISIONS #240); a q between 0.77 and 1.30 that decides a statement gets 5 more processes per arm.
- T52 (p99 cells, C2). Per process the ratio loop p99 over quiet_pre p99 (T13); status against 2.0 per arm and cell. Native `above` while `J-S` is `below` means the behaviour of the image is not the collector alone. The absolute loop p99 of `N-V` over `J-G1` (paired by rep) is reported with its range. No pass or fail beyond the words: the ratio mixes maintenance and collector effects (T13 to T16).
- T53 (build). `build_s` of `N-V` over `J-G1` per C1 and C2 cell, medians and paired range, with `cfg_buildThreads` of both. No bar (no native build time was measured before; the image has no warm-up, the JVM has a JIT).
- T54 (memory). `bytes_held_mb` is index-reported and equal across arms; a difference over 5 percent is a finding in itself. RSS per arm and cell: C1 `rss_after_sweep_mb`, C2 `rss_after_loop_mb`, C3 `rss_idle_mb`, `rss_loaded_mb`, `vmhwm_mb`, with the ratios native over `J-G1` and over `J-Ssmall`. No bar: no native RSS exists yet.
- T55 (cold start). C3: `t_main_ms`, `t_open_ms`, `t_first_query_ms` and `t_wrap_total_ms` per arm and size, ratios native over `J-G1` and over `J-Ssmall`, with the range of the first-query times. No bar and no expectation is a source: the JVM boot and JIT time on this machine is in no existing row.
- T56 (collector control). For every C1 and C2 cell the report prints `J-S` next to `J-G1`; with x = ln(N-V / J-G1) and y = ln(J-S / J-G1) the difference of `N-V` is attributed to the collector when y has the sign of x and at least half its size, else to compilation or kernels. Arithmetic on medians, written in advance so it is not chosen after.
- T57 (verdict, computed by `own-vector-native-rung-20261108.py`, never typed). Per dataset: T50, T51 status of `N-V`, the T52 statuses, and the T53 to T56 tables; one line per cell, no overall pass.

## The reading in advance

1. `N-V` at parity: the native image runs the tiervec kernels as SIMD and the Vector API option is worth turning on in the engine's native build; the `N-E` row says whether the engine's flags already do it (if the builder default is on, `N-E` equals `N-V`) and the `N-S` row says what a build without the module loses. This holds only if P0 says `simd=yes`; if `N-V` is `slower` than 1.56 while the kernels line says native, the Vector API runs but is not compiled to vector instructions and the rung is read as "no" until the builder version changes.
2. `N-S` within 1.5x of `J-G1`: scalar is fine for agent memory and the build can stay without the module. More than 3x slower: the scalar penalty is the argument for the module and the option in the engine build. Between: a decision for the user (agent-memory query rates), not a rule.
3. The p99 ratio `above` 2.0 in both `J-G1` and `N-V` for `c2t500` (the JVM reference ratios above): maintenance, not the runtime, makes the tail, and the image does not change T16's conclusion. A native ratio far below the JVM's: the JIT or G1 contributed to the JVM tail (T56 splits the two).
4. Cold start: an image starts without class loading, JIT or CDS; a JVM pays them. The hypothesis (not a source) is a large ratio for the image at 10000 vectors and a smaller one at 100000, where the index load dominates. If the image does not win at 100000, the load path (`SegmentReader`, checksums) is the cost, and it is the same code on both.
5. RSS: the JVM idle RSS includes JIT, metaspace and a heap G1 does not return; the image has its image heap. If `N-V` loaded RSS is not below `J-Ssmall` loaded RSS, the advantage is a heap-sizing artefact and the sentence for agent memory becomes "equal when the JVM is sized like the image". `N-Vsmall` against `J-Ssmall` has the same `-Xmx`.

## What it does not claim

ARM (the image builds on arm64 in CI, not measured here), Windows, 1M vectors, concurrent queries, Oracle GraalVM (G1 and PGO exist there; not used), the ArcadeDB server image (the engine around the index; `N-E` copies only the engine's Vector API flags, not its image), a timed claim (this is the untimed lane), a JVM tuned for footprint beyond `-Xmx` and the collector, the T14 attribution (no trace, GC log or task log in an image), and any figure for dbpedia768 before stage 2 has run.

## Differences from the draft (so the parent can object)

- `NBench` is in the package `com.humemai.vec`, not `...harness`: the kernel switch (`Kernels.VECTOR`, `NATIVE_VECTOR`, `JVM_VECTOR`, `scalarReason`) is package-private, as for `NativeSmoke`. It has its own npy reader and ground-truth reader (the harness `Datasets` and `Vec` use the Vector API and regex; `Vec` has a species that an image would initialize at run time) and its own scalar normalization for cosine inserts, so the inserted vectors of dbpedia768 can differ from the harness's by float rounding of the norm; every arm uses the same code.
- Added arm `N-E` (the engine's flags) and `N-Vsmall`; C3 has two processes per rep and arm (start times and footprint); the arm order is rotated by rep (the draft fixed none).
- The cold cells run without a `systemd-run` scope. `-Xmx` in the images is passed at run time, and the images' Serial GC is the only collector of the Community edition.
- P0 uses the repo's `NativeSmoke` and the CI lines (the draft named the existing toy queue line, whose flags `-O3 -march=x86-64-v3` the rung does not use).
- Build and run are separate queue lines (the build makes the immutable directory of the SHA and GraalVM version; the test builds its own `-test-<time>` directory).
- Run-time estimate (ESTIMATE, not measured): the draft's rows for sift128 are C1 0.85 h, C2 0.51 h, C3 0.34 h, total 1.70 h (dbpedia768 6.22 h; 7.9 h in all). Two additions raise stage 1: `N-E` (as slow as `N-V` or as `N-S`, unknown until P0) and C3 with 7 arms and two processes per rep (about 140 processes of 10 to 15 s each), plus at least one 3 s quiet window before each of about 265 processes: about 2.5 h for sift128 stage 1, plus about 5 min for the build, 15 min for the test and 10 min for P0.


## Record-id reuse probe v2: Amendment 2 to the VOID rules of Amendment 1 (written 2026-11-08 23:35 KST, AFTER the first smoke of the test line, BEFORE the registered study has run)

Private notes, never push. Why this exists. The queue ran `ownvec-ridreuse-v2-test` (the smoke: matrix `one`, n3000d32c, seed 11, pinned build `981b0b753374`, one JVM per variant) and `run-ridreuse-v2.sh` exited 3 INVALID. The smoke answers themselves were good: REAL on the pinned build had all nine exact counters at 0 (Q2 held), X0a equalled X0b (Q1 held), M1, M2 and M3 were all caught (T25 held). The validity section voided only the MUTANTS: M1 had 1 VOID line, 7 EXCEPTION lines, `timeouts` 1, `coverageFail` 1 and `tierFailures` 8; M2 had 2 EXCEPTION lines and `tierFailures` 2; M3 had 3 EXCEPTION lines and `tierFailures` 3 (for example `IllegalStateException: merged rows 3150 != 3600`, the probe's own self-check catching the deliberately broken merge). A mutant breaks the tier on purpose, so those conditions are the expected outcome there. The smoke is one seed per variant and has no verdict value; no row of the registered study exists.

### The change (the only one)

The VOID conditions of Amendment 1 on `VOID` lines, `EXCEPTION` lines and on `timeouts`, `coverageFail`, `tierFailures` and `readerErrors` above 0 apply to the NON-mutant variants only: R0, X0a, X0b and REAL.

For the mutants M1, M2 and M3 the VOID conditions are only these: the output file exists; the header mode is as intended (`reader=off`, `oldrank1=own-score`); `java` is 25; `tier-class=` contains `/ridreuse-v2-<sha12>/mutants/<variant>/classes/`; `PLAN runs` equals the number of RUN lines and a SUMMARY line is present. Then the T25 clauses are evaluated as written: M1 gives `staleHits` above 0 in every run and `case_b_sealed` above 0, M2 gives `lostDeletes` above 0 in every run and `case_b_sealed` above 0, M3 gives a violation in `case_c2_delete_in_merge` in every run. A mutant that is NOT caught is a T25 FAIL, a finding about the probe, and not a VOID.

### What does not change

Every other check of Amendment 1 stays for every variant, and the full VOID list stays for R0, X0a, X0b and REAL (an exception, a timeout, a coverage failure, a tier failure or a reader error in a variant that must be healthy still voids it). The pass conditions Q1 and Q2, the T25 clauses, the mutations, the matrices and the readings in advance are unchanged. The exit code of `run-ridreuse-v2.sh` and of `test-ridreuse-v2.sh` follows the scorer's validity as before: 0 when valid, 3 when invalid. The scorer `research/own-vector-ridreuse-v2-20261108.py` implements this (`validity(..., mutant=True)`), with a `--selftest` case that fails on the old logic: a mutant run with EXCEPTION lines and `tierFailures` above 0 does not make the study INVALID, the same lines on REAL do, and an uncaught mutant gives T25 FAILS without a VOID. Rescoring the first smoke with it gives VALID.

## Filter scan-below rerun: Amendment 1 to rule T58 (written 2026-11-09 00:59 KST, AFTER the first smoke of the test line, BEFORE the registered study has run)

Private notes, never push. Why this exists. The queue ran `ownvec-filter-scanbelow-test` (the smoke: sift128, n 3000, nq 50, pinned build `981b0b753374`) and its step 4 failed the assertion that the recall10 of scanBelow 0.03 is within 0.0005 of the control, for arm tier default, pattern clustered, ef 50, s 0.5: 0.998 against 1.0. The three rows (scanBelow 0.03, 0.1 and the control) come from three separate builds of the index, and the tier arm seals its segments on a timer: the `tier_segmentSizes` of the three rows are `2028;972`, `2020;980` and `2022;978`. The answers were compared across different indexes, so the difference is a difference of layout, and the registered comparison cannot say anything about the option. The graph arms and the tier cap 1 arm (equal layouts in the three builds of the smoke) passed. At n = 100000 and nq = 1000 with k = 10 one neighbour is 0.0001 of recall10, so the same build-to-build spread breaks the tolerance of 0.0005 in the real run too. This is a flaw of the design of T58 c, found before any real row exists; nothing of the study has run.

### What changes

T58 c, and every other answers-equal figure of T58, compares the recall10 of a setting above 0 with the control (and with the fix9 row) ONLY between rows whose `tier_segmentSizes` are equal. The graph arms have no such column (one graph, one layout) and are compared as before. For a tier arm a missing `tier_segmentSizes` on either row counts as unequal.

- Where the layouts differ the cell is reported as "not comparable (layout differs)". It counts neither as holding nor as failing.
- The report states, per arm, how many cells were not comparable, and in total.
- If more than half of the cells of an (arm, setting) are not comparable, the verdict for that arm is "not decidable from this run": no pass claim is made for it, and the overall T58 c line names the arms.
- The leg against the fix9 row is a different build with its own layout (the fix9 tier rows have `8000;8000;8000;8000;42019;25981`): it is made only where that layout equals the row's, and dropped otherwise. The count of dropped fix9 legs is printed. The leg against the same-build control decides whether a cell is comparable.
- The walk-path check of T58 c (`calls_p50_frac` below 0.5 at s = 0.5 and 0.1 under scanBelow 0.03) compares no second row, so it is not an answers-equal comparison and is applied to every cell, comparable or not. A violation fails T58 c.
- The scorer prints the segment layouts it compared in the table, so a reader sees which cells were set aside and why.

The mechanism claim is unchanged: the option, when it does not choose the scan, does not change the walk. Only the population on which recall10 may be compared changes. T58 a and b, T59 and every other rule, bar, tolerance (0.0005), cell and arm stay as registered. A run in which every tier cell is not comparable passes no claim for the tier arms; the graph arms, which have one layout, carry the T58 c reading, and deciding the tier arms later, if wanted, needs a new experiment that fixes the layout.

### Readings in advance

| Result | Reading |
|---|---|
| graph arms hold, tier arms mostly not comparable | the option leaves the walk's answers as they were on the arms that have one layout; for the tier arms the run cannot say, and the report does not claim it. |
| a tier cell with equal layouts differs by more than 0.0005 | that is the option's: it fails, as before the amendment. |
| every cell comparable and within 0.0005 | HOLDS as registered. |

### Where it is applied

- `research/own-vector-filter-scanbelow-rerun-20261108.py`: the T58 c block (layout helpers, per-cell "not comparable (layout differs)", the per-arm table with the counts and the "not decidable from this run" verdict); the `--selftest` gained a tier layout column, a case of differing layouts (neither holds nor fails, tier arms not decidable, graph arms hold) and a case of equal layouts with a differing recall (fails).
- `repros/own-vector-20261107/filter-scanbelow/test_scanbelow.sh`, step 4/4: the recall-equality assertion applies only where `tier_segmentSizes` of the two rows are equal (the column must be present on tier rows and absent on graph rows), and the number of cells not comparable is printed. Run against the rows of the failed smoke (`results-filter-scanbelow-981b0b753374-sift128-smoke-20261109005435/filter.jsonl`, read only) the new assertions pass: 18 cells with equal layout within 0.0005, 6 not comparable (all tier default).
- Queue: the runner never retries a failed name, so the lines are copied as `ownvec-filter-scanbelow-test2`, `ownvec-sift128-filter-scanbelow2` and `ownvec-dbpedia768-filter-scanbelow2` (MEASURE-QUEUE.txt), with their markers and logs renamed.


## Amendment 2 to the scale and resource rules: dbpedia1536m uses 999,000 vectors (written 2026-11-09 08:22 KST, BEFORE any dbpedia1536m run; the text above stays as written and is superseded only where named here)
What was found. The first queued run of `ownvec-fix2-test` (2026-11-09 07:25 KST) failed exactly one of its 65 checks: `dbpedia1536m: 1000000 rows available` read 999000. The directory `~/build-scratch/vector-quant-screen/data/dbpedia-openai3-1536-1000000` has `base.npy` shape (999000, 1536) (float32), `q.npy` (1000, 1536) and `gt.npy` (1000, 10): it is the 1M-vector source minus the 1000 held-out queries. The directory of `sift128m` has `base.npy` (1000000, 128), so only `dbpedia1536m` is affected. Nothing of `dbpedia1536m` ran: every queued line of it (`ownvec-gt-dbpedia1536m`, `ownvec-dbpedia1536m-flat-1m`, `ownvec-dbpedia1536m-graph-1m`) was gated on `ownvec-fix2-test.done` and failed at 07:25:33 KST with no output file, and `graph-sq8-1m` of `dbpedia1536m` is not queued. Without this change each of those cells would have asked for n=1000000 of a directory holding 999000 rows (`Datasets.load` throws "holds 999000 rows, asked 1000000").

What changes. The `dbpedia1536m` cells (the exact ground truth and the groups `flat-1m`, `graph-1m`, `graph-sq8-1m`) use ALL 999,000 base vectors of the directory: `N=999000` in `suite.sh`, not 1000000. `Bench.gt` still compares with the shipped `gt.npy` because `ds.rowsAvailable == n` holds. The group names `flat-1m`, `graph-1m`, `graph-sq8-1m` and the queue names stay (they are identities, not sizes). `sift128m` stays at n=1000000. Result rows of `dbpedia1536m` carry `n` 999000; the ground truth cache file is keyed by n, so it cannot be confused with a 1M one. Nothing else in the rules changes: R-res, S1, S2, the repetition rule (n=1, descriptive), the tag and the `efSearch` values stay.

Wording from now on. Every report, table and statement of this study that said "1M vectors" for `dbpedia1536m` reads "999,000 vectors (the 1M-vector dataset minus its held-out queries)". A 100k against 1M comparison of the `dbpedia1536` family is a comparison against 999,000 vectors (a scaling factor of 9.99, not 10). The sentence of the `scale_report.py` output that said "1M over 100k (10x more vectors)" now names both factors (10x for `sift128m`, 9.99x for `dbpedia1536m`).

Sizing. The formula is unchanged (`heap_formula.py` now takes n=999000 for `dbpedia1536m`); with the 0.1 percent smaller n, the printed Xmx, MEMMAX, JOB_MEM_GB and NEED_GB are the same as in the table above, so the queue values are kept. The rows of that table for `dbpedia1536m`, printed by `heap_formula.py --check suite.sh` (which ends `CHECK ok`):

| group | dataset | n | mmap | B GiB (heap) | I GiB | live GiB | Xmx | MEMMAX | JOB_MEM_GB | NEED_GB | lane | fits the laptop (<= 16 GB) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| flat-1m | dbpedia1536m | 999000 | yes | 0.00 | 8.36 | 8.36 | 14g | 16G | 16 | 17 | heavy | yes |
| graph-1m | dbpedia1536m | 999000 | yes | 0.00 | 7.90 | 7.90 | 13g | 15G | 15 | 16 | heavy | yes |
| graph-sq8-1m | dbpedia1536m | 999000 | yes | 0.00 | 9.83 | 9.83 | 16g | 18G | 18 | 19 | heavy | NO |
| gt | dbpedia1536m | 999000 | yes | 0.00 | 0.00 | 0.00 | 4g | 12G | 12 | 13 | heavy | yes |
