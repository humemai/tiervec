# Builds of a codes-only index without fp32 rows (#784)

**Result:** with `graph.sq8Only`, a load of 100,000 vectors of 768 dimensions now peaks at 195 MiB instead of 783 MiB, and the graph built on the codes loses at most 0.0043 recall@10 against the graph built on fp32, at any `ef` of two data sets, centered or not (mean of 3 seeds; the limit set for the change was 0.005).

## Peak memory

Anonymous memory of the process (`examples/build_mem.rs`, sampled every 2 ms), 768 dimensions (wiki-cohere), cosine, 3 build threads, one run each, on a shared laptop. MiB.

| build | centered | before | after |
|---|---|---:|---:|
| load of 100,000 rows | off | 783 | 195 |
| load of 100,000 rows | on | 784 | 232 |
| merge that builds again (115,000 rows) | off | 757 | 348 |
| merge that builds again (115,000 rows) | on | 780 | 348 |
| merge that inserts into the large graph (115,000 rows) | off | 1,091 | 376 |
| merge that inserts into the large graph (115,000 rows) | on | 1,098 | 379 |

The peak includes what the index held before the step. Before is commit `45e8848c` with the example of this change.

Recall@10 of the same runs, at the default effort of the index (one seed, so differences of this size are the spread of parallel builds):

| build | centered | before | after |
|---|---|---:|---:|
| load of 100,000 rows | off | 0.9300 | 0.9312 |
| load of 100,000 rows | on | 0.9562 | 0.9555 |
| merge that builds again (115,000 rows) | off | 0.9277 | 0.9282 |
| merge that builds again (115,000 rows) | on | 0.9536 | 0.9536 |
| merge that inserts into the large graph (115,000 rows) | off | 0.9290 | 0.9313 |
| merge that inserts into the large graph (115,000 rows) | on | 0.9546 | 0.9562 |

## Recall at equal effort

The graph runs of [#779](../779-sq8-mean/README.md) (`measure779`): 100,000 rows, 1000 queries, cosine, `M` 16, `efConstruction` 200, one segment, codes-only search. The fp32 columns are what a tier built before this change, the codes columns what it builds now. Mean of 3 seeds.

**wiki-cohere-768** (largest loss 0.0043)

| ef | off, built on fp32 | off, built on codes | on, built on fp32 | on, built on codes |
|---|---:|---:|---:|---:|
| 10 | 0.6774 | 0.6731 | 0.6831 | 0.6857 |
| 20 | 0.8035 | 0.8051 | 0.8121 | 0.8138 |
| 40 | 0.8882 | 0.8913 | 0.9069 | 0.9082 |
| 80 | 0.9319 | 0.9323 | 0.9583 | 0.9582 |
| 160 | 0.9498 | 0.9488 | 0.9807 | 0.9807 |
| 320 | 0.9556 | 0.9551 | 0.9888 | 0.9891 |
| 640 | 0.9568 | 0.9567 | 0.9907 | 0.9907 |

**caselaw-1536** (largest loss 0.0013)

| ef | off, built on fp32 | off, built on codes | on, built on fp32 | on, built on codes |
|---|---:|---:|---:|---:|
| 10 | 0.8128 | 0.8155 | 0.8143 | 0.8170 |
| 20 | 0.9004 | 0.9003 | 0.9037 | 0.9056 |
| 40 | 0.9479 | 0.9466 | 0.9527 | 0.9528 |
| 80 | 0.9707 | 0.9706 | 0.9761 | 0.9752 |
| 160 | 0.9796 | 0.9801 | 0.9853 | 0.9855 |
| 320 | 0.9839 | 0.9844 | 0.9896 | 0.9901 |
| 640 | 0.9868 | 0.9869 | 0.9926 | 0.9928 |

Limits: two sets, both cosine, 100,000 rows, untimed. The graph runs build from fp32 rows that the test holds; a build without them makes the same graph from the same codes (`codes_only_builds_give_the_graph_of_an_sq8sym_build_that_holds_the_fp32_rows`). A centered rebuild codes from a 16-bit copy of each row, which the graph runs do not take and the memory runs do.

Files: `measure.sh`, `raw/`, `tables.py` (writes this file).
