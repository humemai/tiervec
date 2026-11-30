# #283: rows a self search loses after `INSERT` merges

After repeated `MergeMode.INSERT` merges, more live rows are missed when searched with their own vector at `ef` 10, and the count grows with the merges, while `REBUILD` stays flat ([#283](https://github.com/humemai/tiervec/issues/283), found in the [second run of #249](../249/README.md#second-run-real-data-ef-10-1m-rows)). The guess was that rows put in by `INSERT` keep fewer in-links. [The rule](https://github.com/humemai/tiervec/issues/283#issuecomment-7282163654) was posted before any run: step 1 measures the in-degree; only if low in-degree explains at least half of the extra losses on both shapes does step 2 screen a change to `INSERT`.

## The run

| | |
|---|---|
| Program | `CompactorMerges` (`src/bench/jvector`) with the in-degree counters of this pull request, one arm per job, a fresh JVM each |
| Workflow | `compactor-merges.yml`, runs `46464437879` (generated rows) and `46464443894` (DBpedia), branch `bench/283-insert-indegree` at `6dd5231` |
| Machine | GitHub `ubuntu-latest`, Temurin JDK 25, two threads for every build, seal, and merge |
| Shapes | 1,000,000 generated rows (128 dimensions, the shape of #249) and 100,000 DBpedia embeddings (the S23 pool, 768 dimensions); both at 20% churn per generation, 10 merges |
| Settings | those of the second run of #249: `M` 16, `efConstruction` 100, 1,000 queries and 10,000 self searches per checkpoint at `ef` 10, recall also at `ef` 20 and 100 |
| Arms | `tier-insert` and `tier-rebuild`, one run each |

New counters at every checkpoint, from the one sealed segment: the layer-0 in-degree histogram of the live rows and of the self-searched rows, by the generation that added the row, and for each lost row its generation, in-degree, level, and whether `ef` 20 and `ef` 100 find it. Distance computations are counted, nothing is timed. Every file ended `status=OK`, with no bad answer and no unreached row at any checkpoint.

## Results

Per arm ("lost" is a self search at `ef` 10 that does not return the row and is not a tie; degree is layer 0; distances per search at `ef` 10):

| Shape | Merge | Lost at checkpoint 0 | Lost at 10 | Mean lost, 6 to 10 | Mean degree at 10 | Rows with in-degree at most 4, at 10 | Rows with in-degree 33 or more, at 10 | Distances per search, 6 to 10 | Merge work, 10 merges |
|---|---|---|---|---|---|---|---|---|---|
| 1M generated | `INSERT` | 85 | 169 | 153.2 | 26.31 | 0.0236 | 0.2950 | 404.1 | 11,990,404,309 |
| 1M generated | `REBUILD` | 85 | 77 | 83.2 | 20.80 | 0.0096 | 0.1250 | 368.5 | 21,551,511,811 |
| DBpedia 100k | `INSERT` | 43 | 86 | 77.6 | 28.59 | 0.0006 | 0.3394 | 399.1 | 1,736,443,544 |
| DBpedia 100k | `REBUILD` | 53 | 54 | 59.0 | 24.73 | 0.0001 | 0.1934 | 379.7 | 4,031,377,011 |

Lost rate of the self searches of checkpoints 6 to 10, per in-degree of the searched row (lost / searched):

| In-degree | 1M generated `INSERT` | 1M generated `REBUILD` | DBpedia 100k `INSERT` | DBpedia 100k `REBUILD` |
|---|---|---|---|---|
| 0 to 2 | 0.3193 (91/285) | 0.2963 (32/108) | 0.0000 (0/5) | none sampled |
| 3 to 4 | 0.1330 (114/857) | 0.1421 (55/387) | 0.0345 (1/29) | 0.0000 (0/9) |
| 5 to 8 | 0.0450 (185/4,115) | 0.0330 (94/2,848) | 0.0292 (15/514) | 0.0121 (3/247) |
| 9 to 16 | 0.0138 (192/13,878) | 0.0089 (138/15,533) | 0.0109 (112/10,252) | 0.0104 (98/9,462) |
| 17 to 24 | 0.0105 (103/9,811) | 0.0041 (67/16,461) | 0.0100 (119/11,916) | 0.0065 (130/19,958) |
| 25 to 32 | 0.0055 (35/6,366) | 0.0021 (18/8,412) | 0.0069 (71/10,290) | 0.0035 (37/10,549) |
| 33 or more | 0.0031 (46/14,688) | 0.0019 (12/6,251) | 0.0041 (70/16,994) | 0.0028 (27/9,775) |

The bar of step 1: the lost rate of `INSERT` per in-degree, applied to the in-degree shares of `REBUILD`. If low in-degree were the cause, `INSERT` with `REBUILD`'s in-degrees would lose about what `REBUILD` loses.

| Shape | Lost, `INSERT` | Lost, `REBUILD` | `INSERT` at `REBUILD`'s in-degree shares | Bound (half the excess) | Share of the excess the shares explain | Lost rate, in-degree at most 4 / above | Verdict |
|---|---|---|---|---|---|---|---|
| 1M generated | 766 | 416 | 667.5 | 591.0 | 0.28 | 0.1795 / 0.0115 (15.6x) | not explained |
| DBpedia 100k | 388 | 295 | 423.3 | 341.5 | 0.00 | 0.0294 / 0.0077 (3.8x) | not explained |

What the lost rows of checkpoints 6 to 10 are (`analysis.txt` has the share of merge-added rows among all searched rows, and the level of each lost row):

| Shape | Merge | Lost rows, 6 to 10 | Added by a merge | Found at `ef` 20 | Found at `ef` 100 |
|---|---|---|---|---|---|
| 1M generated | `INSERT` | 766 | 623 | 235 | 512 |
| 1M generated | `REBUILD` | 416 | 339 | 115 | 289 |
| DBpedia 100k | `INSERT` | 388 | 326 | 310 | 387 |
| DBpedia 100k | `REBUILD` | 295 | 251 | 245 | 295 |

## Verdict by the rule

Not explained by low in-degree, on either shape, so no change was screened. On the generated rows the shift of in-degrees explains 0.28 of the extra losses (the bound was 0.5); on DBpedia, `INSERT` with `REBUILD`'s in-degrees would lose more than it does, so the shift explains none of them. Rows with at most 4 in-links are lost far more often (the second bar holds on both shapes), but there are few of them, and `INSERT` loses more rows than `REBUILD` at almost every in-degree.

The in-degree floor of the rule was built before the result (branch `research/283-in-floor`, commit `0da2e1a`, a package-private switch, run only as a smoke) and was not run, as the rule says.

Observed, on these two shapes:

- `INSERT` makes the graph denser with every merge. At checkpoint 10 its mean layer-0 degree is 26.31 on the generated rows and 28.59 on DBpedia, against 20.80 and 24.73 for `REBUILD`, which does not move; the share of rows with 33 or more in-links is about twice that of `REBUILD`.
- Its searches compute 1.10 and 1.05 times the distances of `REBUILD` at `ef` 10 (checkpoints 6 to 10), and its merges 0.56 and 0.43 times the merge work of `REBUILD`.
- Merge-added rows are lost about in proportion to their share of the searched rows, and most lost rows are found by a wider beam: two thirds at `ef` 100 on the generated rows, all but one on DBpedia.

Inferred, not measured: only `INSERT` repairs tombstones. Its `seal()` runs `consolidate()`, whose repair of a list that points at a deleted row keeps every candidate when there are at most 32 and fills the list to 32 otherwise, with no pruning in the first case; an insert's own list is pruned by the `select` rule and is shorter. A fresh `REBUILD` graph has no tombstone, so it never runs that repair. Ten rounds of repair would so turn pruned lists into lists of the nearest candidates, which fits the rising degree, the concentration of in-links, and the losses at every in-degree. I did not count what the repair changes.

## Options

No default and no public API changes; `REBUILD` stays the default.

1. Screen, under its own rule, a repair that prunes like an insert (the `select` rule without filling) in `consolidate()`, against `REBUILD` and `INSERT` with the bars of step 2 of the #283 rule. It adds no distance computation to the repair beyond the pruning. This is my recommendation.
2. The in-degree floor of the rule. By step 1 it could remove at most about 0.28 of the extra losses on the generated rows and none on DBpedia, so I would not run it.
3. Keep `INSERT` as it is and describe it: about half the merge work of `REBUILD`, slightly more distances per search, and more rows lost by narrow-beam self searches after many merges.

Limits: one run per arm; 20% churn only; ten merges; `ef` 10, a narrow beam chosen to make drift visible.

## Files

- `synthetic-1m/runs/`, `dbpedia-100k/runs/`: the result files of the four jobs, unchanged.
- `analysis.txt`: every figure above and more, from `uv run --no-project python results/283/report.py results/283`.
- `report.py`: the analysis; the tables of this page come from its `--fill` mode.
