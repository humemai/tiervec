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

## Screen S29: a repair that prunes like an insert

[The rule](https://github.com/humemai/tiervec/issues/283#issuecomment-7288873675) was posted before any run. Step 1 inferred that the repair of tombstones, which only `INSERT` runs, turns pruned lists into lists of the nearest candidates. S29 counts what that repair does, and screens a repair that chooses each list it rewrites with the `select` rule of an insert at the list's cap, without filling it to 32, also when there are 32 candidates or fewer. The switch is package-private and only the bench sets it (branch `research/283-prune-repair`, commit `b8a6eae`, [patch](../screen/s29-b8a6eae.patch)); it is not merged, and no default or public API changed.

| | |
|---|---|
| Program | `CompactorMerges` of the research commit, with the arm `tier-insert-prune` and one `REPAIR` line per merge (layer 0: lists the repair rewrote, their entries before it, the deleted entries, the candidates, the entries kept, and the rows the orphan pass linked) |
| Workflow | `compactor-merges.yml` on `b8a6eae`: runs `46495528488` (generated rows) and `46491977591` (DBpedia), each with `tier-rebuild`, `tier-insert`, and `tier-insert-prune`, one run per arm; a smoke at 3,000 rows (`46491739171`) decided nothing |
| Settings | those of step 1 above |

Every file ended `status=OK`, with no bad answer and no unreached row at any checkpoint.

Per arm, as in step 1:

| Shape | Merge | Lost at checkpoint 0 | Lost at 10 | Mean lost, 6 to 10 | Mean degree at 10 | Rows with in-degree at most 4, at 10 | Rows with in-degree 33 or more, at 10 | Distances per search, 6 to 10 | Merge work, 10 merges |
|---|---|---|---|---|---|---|---|---|---|
| 1M generated | `REBUILD` | 71 | 88 | 82.6 | 20.80 | 0.0097 | 0.1250 | 367.9 | 21,546,619,620 |
| 1M generated | `INSERT` | 81 | 111 | 135.0 | 26.31 | 0.0234 | 0.2949 | 406.8 | 11,993,505,461 |
| 1M generated | `INSERT`, pruning repair | 57 | 408 | 429.2 | 12.52 | 0.0368 | 0.0006 | 265.3 | 5,797,737,487 |
| DBpedia 100k | `REBUILD` | 57 | 58 | 61.4 | 24.73 | 0.0002 | 0.1932 | 381.6 | 4,031,796,712 |
| DBpedia 100k | `INSERT` | 63 | 83 | 84.6 | 28.59 | 0.0005 | 0.3393 | 403.5 | 1,736,813,340 |
| DBpedia 100k | `INSERT`, pruning repair | 69 | 147 | 143.8 | 17.15 | 0.0043 | 0.0262 | 308.1 | 924,256,457 |

The bars of step 2, against the `INSERT` and `REBUILD` of the same dispatch:

| Shape | 1. Mean lost, 6 to 10 (at most the bound) | 2. Largest recall drop below `INSERT` (at most 0.005) | 3. Merge work, times `INSERT` (at most 1.25) | 4. Distances per search, times `INSERT` (at most 1.1) | 5. Files | Verdict |
|---|---|---|---|---|---|---|
| 1M generated | 429.2 (bound 108.8) (fails) | 0.1402 (fails) | 0.483 | 0.652 | `status=OK`, unreached 0, bad 0 | not passed |
| DBpedia 100k | 143.8 (bound 73.0) (fails) | 0.0922 (fails) | 0.532 | 0.763 | `status=OK`, unreached 0, bad 0 | not passed |

What the repair of the tombstones did on layer 0, summed over the 10 merges (`REBUILD` repairs nothing; live entries are those the merge did not delete):

| Shape | Merge | Lists rewritten, 10 merges | Live entries before, per list | Candidates per list | Entries kept per list | Rows the orphan pass linked |
|---|---|---|---|---|---|---|
| 1M generated | `INSERT` | 7,836,490 | 23.06 | 128.03 | 31.86 | 1,149 |
| 1M generated | `INSERT`, pruning repair | 7,256,362 | 13.90 | 48.59 | 12.78 | 1,504 |
| DBpedia 100k | `INSERT` | 793,597 | 24.03 | 134.41 | 31.98 | 2 |
| DBpedia 100k | `INSERT`, pruning repair | 775,811 | 17.89 | 74.74 | 17.93 | 3 |

### Verdict of S29

Not passed. The pruning repair misses bars 1 and 2 on both shapes: it loses more rows than today's `INSERT`, not fewer, and its mean recall@10 at `ef` 10 over checkpoints 6 to 10 is 0.7077 (generated) and 0.7211 (DBpedia), against 0.8401 and 0.8012 for `INSERT`. Bars 3 to 5 hold: its lists are short, so its merges and searches compute fewer distances.

Observed:

- The counters measure what step 1 inferred. Each `INSERT` merge rewrites the layer-0 lists of 0.784 (generated) and 0.794 (DBpedia) of the live rows, and fills them from 23.06 and 24.03 live entries to 31.86 and 31.98. That is the rise of the mean degree of `INSERT` (26.31 and 28.59 at checkpoint 10, against 20.80 and 24.73 for `REBUILD`).
- The pruning repair keeps 12.78 and 17.93 entries per list, and the mean degree falls below that of `REBUILD`: 12.52 and 17.15 at checkpoint 10.
- The orphan pass linked few rows in either arm (table above), and no row was unreached.

Inferred, not measured: the lost rows follow the degree that the repair leaves, in both directions. Filling to 32 makes the graph denser than a build, and pruning without filling makes it sparser; neither gives the lists of a build. Since the repair rewrites most lists at every merge, the reverse links that an insert adds to a list after its own pruning do not last under the pruning repair.

Port check: the controls repeat step 1. Mean degree at checkpoint 10 differs by at most 0.0046 and merge work by at most 0.03% from step 1. The counts of lost rows move from run to run (the builds use two threads), and in both dispatches `INSERT` loses more rows than `REBUILD` over checkpoints 6 to 10:

| Shape | Merge | Run | Lost at checkpoint 0 | Lost at 10 | Mean lost, 6 to 10 | Mean degree at 10 | Rows with in-degree at most 4, at 10 | Rows with in-degree 33 or more, at 10 | Distances per search, 6 to 10 | Merge work, 10 merges |
|---|---|---|---|---|---|---|---|---|---|---|
| 1M generated | `REBUILD` | step 1 | 85 | 77 | 83.2 | 20.80 | 0.0096 | 0.1250 | 368.5 | 21,551,511,811 |
| 1M generated | `REBUILD` | S29 | 71 | 88 | 82.6 | 20.80 | 0.0097 | 0.1250 | 367.9 | 21,546,619,620 |
| 1M generated | `INSERT` | step 1 | 85 | 169 | 153.2 | 26.31 | 0.0236 | 0.2950 | 404.1 | 11,990,404,309 |
| 1M generated | `INSERT` | S29 | 81 | 111 | 135.0 | 26.31 | 0.0234 | 0.2949 | 406.8 | 11,993,505,461 |
| DBpedia 100k | `REBUILD` | step 1 | 53 | 54 | 59.0 | 24.73 | 0.0001 | 0.1934 | 379.7 | 4,031,377,011 |
| DBpedia 100k | `REBUILD` | S29 | 57 | 58 | 61.4 | 24.73 | 0.0002 | 0.1932 | 381.6 | 4,031,796,712 |
| DBpedia 100k | `INSERT` | step 1 | 43 | 86 | 77.6 | 28.59 | 0.0006 | 0.3394 | 399.1 | 1,736,443,544 |
| DBpedia 100k | `INSERT` | S29 | 63 | 83 | 84.6 | 28.59 | 0.0005 | 0.3393 | 403.5 | 1,736,813,340 |

### Options after S29

No default and no public API changes; `REBUILD` stays the default.

1. Screen, under its own rule, a repair that keeps the length a list had before the merge: the `select` rule, filled only up to the old length (the deleted entries are replaced, nothing is added), so the degree neither rises nor falls over the merges. My recommendation, as the next and last repair screen of #283.
2. Keep `INSERT` as it is and describe it: about half the merge work of `REBUILD`, slightly more distances per search, and more rows lost by narrow-beam self searches after many merges.

Files of S29: the result files are in the run folders `results/screen/46495528488/`, `results/screen/46491977591/`, and `results/screen/46491739171/` (the smoke); `s29-analysis.txt` has every figure, from `uv run --no-project python results/283/report.py results/283 --s29`, and the tables of this section come from its `--fill-s29` mode.

## Screen S30: a repair that keeps the length of each list

[The rule](https://github.com/humemai/tiervec/issues/283#issuecomment-7291288938) was posted before any run. S29 found that the lost rows follow the degree that the repair leaves: today's repair fills each list it rewrites to 32, the pruning repair of S29 left the lists shorter than those of a build, and both lose more rows than `REBUILD`. S30 screens a repair between the two. It chooses each list it rewrites with the `select` rule of an insert at the length the list had before the merge (taken right after the copy of the large segment, before the deletes and inserts), and fills it up to that length with the nearest candidates left; a list of a row that the merge added keeps the length it has when the repair reaches it. The switch is package-private and only the bench sets it (branch `research/283-keep-length`, commit `c2a2bb7`, [patch](../screen/s30-c2a2bb7.patch): the S29 commit and the S30 commit on `8e3c396` of main); it is not merged, and no default or public API changed.

| | |
|---|---|
| Program | `CompactorMerges` of the research commit, with the arm `tier-insert-keep` and the `REPAIR` line of S29 with one more field, `target`: the lengths from before the merge that the repair fills up to, summed over the layer-0 lists it rewrote |
| Workflow | `compactor-merges.yml` on `c2a2bb7`: runs `46513541772` (generated rows) and `46508851532` (DBpedia), each with `tier-rebuild`, `tier-insert`, and `tier-insert-keep`, one run per arm; a smoke at 3,000 rows (`46508587624`) decided nothing |
| Settings | those of step 1 above |

Every file ended `status=OK` with 11 checkpoints, with no bad answer and no unreached row at any checkpoint (6 files).

Per arm, as in step 1:

| Shape | Merge | Lost at checkpoint 0 | Lost at 10 | Mean lost, 6 to 10 | Mean degree at 10 | Rows with in-degree at most 4, at 10 | Rows with in-degree 33 or more, at 10 | Distances per search, 6 to 10 | Merge work, 10 merges |
|---|---|---|---|---|---|---|---|---|---|
| 1M generated | `REBUILD` | 81 | 99 | 82.6 | 20.80 | 0.0097 | 0.1250 | 367.2 | 21,550,065,372 |
| 1M generated | `INSERT` | 94 | 118 | 140.4 | 26.31 | 0.0235 | 0.2950 | 412.2 | 12,001,095,875 |
| 1M generated | `INSERT`, length-keeping repair | 76 | 320 | 332.6 | 14.81 | 0.0431 | 0.0293 | 292.9 | 6,809,376,682 |
| DBpedia 100k | `REBUILD` | 67 | 61 | 56.2 | 24.73 | 0.0002 | 0.1937 | 380.7 | 4,032,161,296 |
| DBpedia 100k | `INSERT` | 63 | 86 | 80.2 | 28.59 | 0.0006 | 0.3389 | 401.5 | 1,737,456,309 |
| DBpedia 100k | `INSERT`, length-keeping repair | 54 | 238 | 203.6 | 17.74 | 0.0034 | 0.0342 | 308.4 | 975,109,551 |

Mean layer-0 degree at each checkpoint (0 is the base build):

| Shape | Merge | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1M generated | `REBUILD` | 20.81 | 20.81 | 20.82 | 20.82 | 20.81 | 20.81 | 20.81 | 20.81 | 20.82 | 20.81 | 20.80 |
| 1M generated | `INSERT` | 20.81 | 26.82 | 26.87 | 26.59 | 26.43 | 26.36 | 26.32 | 26.31 | 26.31 | 26.31 | 26.31 |
| 1M generated | `INSERT`, length-keeping repair | 20.81 | 19.44 | 18.35 | 17.50 | 16.81 | 16.27 | 15.83 | 15.49 | 15.21 | 14.99 | 14.81 |
| DBpedia 100k | `REBUILD` | 24.72 | 24.73 | 24.74 | 24.74 | 24.73 | 24.74 | 24.71 | 24.72 | 24.73 | 24.72 | 24.73 |
| DBpedia 100k | `INSERT` | 24.72 | 28.64 | 28.68 | 28.65 | 28.63 | 28.61 | 28.61 | 28.60 | 28.59 | 28.59 | 28.59 |
| DBpedia 100k | `INSERT`, length-keeping repair | 24.73 | 23.17 | 21.94 | 20.92 | 20.10 | 19.46 | 18.95 | 18.55 | 18.22 | 17.97 | 17.74 |

The bars of step 2, against the `INSERT` and `REBUILD` of the same dispatch:

| Shape | 1. Mean lost, 6 to 10 (at most the bound) | 2. Largest recall drop below `INSERT` (at most 0.005) | 3. Merge work, times `INSERT` (at most 1.25) | 4. Distances per search, times `INSERT` (at most 1.1) | 5. Files | Verdict |
|---|---|---|---|---|---|---|
| 1M generated | 332.6 (bound 111.5) (fails) | 0.1001 (fails) | 0.567 | 0.711 | `status=OK`, unreached 0, bad 0 | not passed |
| DBpedia 100k | 203.6 (bound 68.2) (fails) | 0.0737 (fails) | 0.561 | 0.768 | `status=OK`, unreached 0, bad 0 | not passed |

What the repair of the tombstones did on layer 0, summed over the 10 merges (the last column is the length from before the merge that the new repair fills up to, per list it rewrote):

| Shape | Merge | Lists rewritten, 10 merges | Live entries before, per list | Candidates per list | Entries kept per list | Rows the orphan pass linked | Length before the merge, per list |
|---|---|---|---|---|---|---|---|
| 1M generated | `INSERT` | 7,836,259 | 23.06 | 128.02 | 31.86 | 1,146 | - |
| 1M generated | `INSERT`, length-keeping repair | 7,559,641 | 16.37 | 66.95 | 17.49 | 2,820 | 17.49 |
| DBpedia 100k | `INSERT` | 793,611 | 24.03 | 134.40 | 31.98 | 1 | - |
| DBpedia 100k | `INSERT`, length-keeping repair | 783,046 | 19.19 | 84.98 | 20.52 | 2 | 20.52 |

### Verdict of S30

Not passed. The length-keeping repair misses bars 1 and 2 on both shapes: it loses more rows than today's `INSERT`, not fewer, and its mean recall@10 at `ef` 10 over checkpoints 6 to 10 is 0.7510 (generated) and 0.7318 (DBpedia), against 0.8410 and 0.7998 for `INSERT`. Bars 3 to 5 hold: its lists are short, so its merges and searches compute fewer distances.

Observed:

- The repair did what the rule says: the lists it rewrote ended at their length from before the merge, unless they had fewer candidates. Entries kept minus those lengths, over the 10 merges, is -255 on the generated rows (some lists had fewer candidates than their old length) and 0 on DBpedia.
- The mean degree still fell at every merge, to 14.81 and 17.74 at checkpoint 10, against 20.80 and 24.73 for `REBUILD`. That is above the pruning repair of S29 and below a build. Rows of the base build and rows added by merges both end with fewer in-links than under `REBUILD` (columns `baseMeanIn` and `addedMeanIn` of `s30-analysis.txt`).
- As in S29, the arm with the lowest degree loses the most rows, on both shapes.

Inferred, not measured: keeping the length of each list the repair rewrites does not keep the mean degree, because the rows a merge adds come with shorter lists than the rows they replace. A row that a merge adds starts with the pruned list of an insert and the reverse links of the rows inserted after it in that merge, while a row of a build gets the reverse links of every row built after it. The repair rewrites the lists of 0.756 and 0.783 of the live rows in each merge back to their old length, so the reverse links that later merges add to a list mostly do not last. Each merge then replaces a fifth of the rows with rows of shorter lists. None of the three repairs gives the lists of a build: the degree rises when the repair fills to 32, falls when it prunes without filling, and falls more slowly when it keeps the old length.

Port check: the controls repeat S29. Mean degree at checkpoint 10 differs by at most 0.0019 and merge work by at most 0.06% from S29, and in both dispatches `INSERT` loses more rows than `REBUILD` over checkpoints 6 to 10:

| Shape | Merge | Run | Lost at checkpoint 0 | Lost at 10 | Mean lost, 6 to 10 | Mean degree at 10 | Rows with in-degree at most 4, at 10 | Rows with in-degree 33 or more, at 10 | Distances per search, 6 to 10 | Merge work, 10 merges |
|---|---|---|---|---|---|---|---|---|---|---|
| 1M generated | `REBUILD` | S29 | 71 | 88 | 82.6 | 20.80 | 0.0097 | 0.1250 | 367.9 | 21,546,619,620 |
| 1M generated | `REBUILD` | S30 | 81 | 99 | 82.6 | 20.80 | 0.0097 | 0.1250 | 367.2 | 21,550,065,372 |
| 1M generated | `INSERT` | S29 | 81 | 111 | 135.0 | 26.31 | 0.0234 | 0.2949 | 406.8 | 11,993,505,461 |
| 1M generated | `INSERT` | S30 | 94 | 118 | 140.4 | 26.31 | 0.0235 | 0.2950 | 412.2 | 12,001,095,875 |
| DBpedia 100k | `REBUILD` | S29 | 57 | 58 | 61.4 | 24.73 | 0.0002 | 0.1932 | 381.6 | 4,031,796,712 |
| DBpedia 100k | `REBUILD` | S30 | 67 | 61 | 56.2 | 24.73 | 0.0002 | 0.1937 | 380.7 | 4,032,161,296 |
| DBpedia 100k | `INSERT` | S29 | 63 | 83 | 84.6 | 28.59 | 0.0005 | 0.3393 | 403.5 | 1,736,813,340 |
| DBpedia 100k | `INSERT` | S30 | 63 | 86 | 80.2 | 28.59 | 0.0006 | 0.3389 | 401.5 | 1,737,456,309 |

### Options after S30

No default and no public API changes; `REBUILD` stays the default.

1. Keep `INSERT` as it is and document its trade-off where `MergeMode` is described: on these shapes its 10 merges compute 0.557 and 0.431 times the distances of `REBUILD`, its searches at `ef` 10 compute 1.122 and 1.054 times the distances (checkpoints 6 to 10), and narrow-beam self searches lose more rows after many merges. This is my recommendation, and I stop screening repairs of the tombstones for #283: three repairs (today's fill to 32, the pruning of S29, and the length-keeping of S30) each leave a degree other than that of a build, and both changes lost more rows than today's.

Files of S30: the result files are in the run folders `results/screen/46513541772/`, `results/screen/46508851532/`, and `results/screen/46508587624/` (the smoke); `s30-analysis.txt` has every figure, from `uv run --no-project python results/283/report.py results/283 --s30`, and the tables of this section come from its `--fill-s30` mode.

## Screen S31 of #318: a repair that replaces only the deleted entries

[The rule](https://github.com/humemai/tiervec/issues/318#issuecomment-7301140156) was posted before any run. [#318](https://github.com/humemai/tiervec/issues/318) went back over the files of step 1, S29, and S30: the extra losses of `INSERT` sit in the older rows at equal in-degree and grow with the merges a row lives through, and each of the three repairs chooses the whole list again for almost every older row at every merge. S31 screens a repair that keeps the live entries of each list in their order and replaces each deleted entry `v` by at most one row, the first live entry of `v` in ascending distance from `v` that is not the row itself and not already in its list; with none, the slot is dropped. There is no `select`, no `alpha`, no fill, and no reverse link in the repair, and the insert path and the orphan pass are unchanged. The arm `tier-insert-patch-near` takes the live entry of `v` nearest to the row instead; it is reported, not judged. Bar 2 is judged against `REBUILD` minus 0.005 ([the answer on #318](https://github.com/humemai/tiervec/issues/318#issuecomment-7301038549)); the other bars are those of S29. The switch is package-private and only the bench sets it (branch `research/318-patch-repair`, commit `229e9ce`, [patch](../screen/s31-229e9ce.patch), one commit on `61b9550` of main); it is not merged, and no default or public API changed.

| | |
|---|---|
| Program | `CompactorMerges` of the research commit, with the arms `tier-insert-patch` and `tier-insert-patch-near`; the `REPAIR` line of S29 with two more fields, `replaced` and `dropped` (the deleted entries replaced and the slots dropped, on layer 0); and at every checkpoint a `RECIP` line (the layer-0 edges of the segment and those whose reverse edge exists) |
| Workflow | `compactor-merges.yml` on `229e9ce`: runs `46581050812` (generated rows) and `46578747271` (DBpedia), each with `tier-rebuild`, `tier-insert`, `tier-insert-patch`, and `tier-insert-patch-near`, one run per arm; a smoke at 3,000 rows (`46578539373`) decided nothing |
| Settings | those of step 1 above |

Every file ended `status=OK` with 11 checkpoints, with no bad answer and no unreached row at any checkpoint (8 files).

Per arm, as in step 1:

| Shape | Merge | Lost at checkpoint 0 | Lost at 10 | Mean lost, 6 to 10 | Mean degree at 10 | Rows with in-degree at most 4, at 10 | Rows with in-degree 33 or more, at 10 | Distances per search, 6 to 10 | Merge work, 10 merges |
|---|---|---|---|---|---|---|---|---|---|
| 1M generated | `REBUILD` | 83 | 69 | 71.4 | 20.81 | 0.0095 | 0.1251 | 368.2 | 21,549,504,000 |
| 1M generated | `INSERT` | 76 | 155 | 136.6 | 26.31 | 0.0235 | 0.2950 | 398.7 | 11,983,968,171 |
| 1M generated | `INSERT`, patch repair | 80 | 328 | 272.6 | 20.39 | 0.0349 | 0.1564 | 375.6 | 5,773,377,265 |
| 1M generated | `INSERT`, patch repair, nearest to the row | 88 | 378 | 328.2 | 20.61 | 0.0366 | 0.1592 | 360.2 | 6,261,879,183 |
| DBpedia 100k | `REBUILD` | 60 | 50 | 50.6 | 24.73 | 0.0001 | 0.1932 | 381.4 | 4,031,793,821 |
| DBpedia 100k | `INSERT` | 76 | 84 | 83.0 | 28.59 | 0.0006 | 0.3387 | 401.2 | 1,736,879,022 |
| DBpedia 100k | `INSERT`, patch repair | 59 | 225 | 191.8 | 24.23 | 0.0016 | 0.2055 | 377.0 | 797,539,175 |
| DBpedia 100k | `INSERT`, patch repair, nearest to the row | 59 | 177 | 172.4 | 24.41 | 0.0011 | 0.1935 | 367.3 | 872,891,816 |

The bars of S31, against the `INSERT` and `REBUILD` of the same dispatch (bar 2 is the mean recall@10 of checkpoints 6 to 10 minus that of `REBUILD`, at `ef` 10, 20, and 100):

| Shape | 1. Mean lost, 6 to 10 (at most the bound) | 2. Mean recall@10, 6 to 10, minus `REBUILD` at `ef` 10 / 20 / 100 (at least -0.005) | 3. Merge work, times `INSERT` (at most 1.25) | 4. Distances per search, times `INSERT` (at most 1.1) | 5. Files | Verdict |
|---|---|---|---|---|---|---|
| 1M generated | 272.6 (bound 104.0) (fails) | -0.0498 / -0.0377 / -0.0079 (fails) | 0.482 | 0.942 | 4 of 4 files `status=OK`, unreached 0, bad 0 | not passed |
| DBpedia 100k | 191.8 (bound 66.8) (fails) | -0.0367 / -0.0261 / -0.0088 (fails) | 0.459 | 0.940 | 4 of 4 files `status=OK`, unreached 0, bad 0 | not passed |

Mean layer-0 degree at each checkpoint (0 is the base build):

| Shape | Merge | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1M generated | `REBUILD` | 20.81 | 20.81 | 20.82 | 20.81 | 20.80 | 20.81 | 20.81 | 20.81 | 20.82 | 20.81 | 20.81 |
| 1M generated | `INSERT` | 20.81 | 26.82 | 26.87 | 26.59 | 26.43 | 26.36 | 26.33 | 26.31 | 26.31 | 26.31 | 26.31 |
| 1M generated | `INSERT`, patch repair | 20.81 | 20.84 | 20.79 | 20.72 | 20.64 | 20.57 | 20.51 | 20.48 | 20.44 | 20.42 | 20.39 |
| 1M generated | `INSERT`, patch repair, nearest to the row | 20.81 | 20.94 | 20.97 | 20.92 | 20.83 | 20.76 | 20.71 | 20.68 | 20.64 | 20.63 | 20.61 |
| DBpedia 100k | `REBUILD` | 24.72 | 24.73 | 24.74 | 24.74 | 24.73 | 24.74 | 24.71 | 24.72 | 24.72 | 24.72 | 24.73 |
| DBpedia 100k | `INSERT` | 24.73 | 28.64 | 28.69 | 28.65 | 28.63 | 28.61 | 28.61 | 28.60 | 28.59 | 28.59 | 28.59 |
| DBpedia 100k | `INSERT`, patch repair | 24.73 | 24.55 | 24.46 | 24.38 | 24.30 | 24.26 | 24.25 | 24.25 | 24.25 | 24.24 | 24.23 |
| DBpedia 100k | `INSERT`, patch repair, nearest to the row | 24.72 | 24.67 | 24.63 | 24.55 | 24.49 | 24.46 | 24.44 | 24.44 | 24.43 | 24.42 | 24.41 |

Share of the layer-0 edges whose reverse edge exists, at each checkpoint (the new counter):

| Shape | Merge | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1M generated | `REBUILD` | 0.927 | 0.927 | 0.927 | 0.927 | 0.927 | 0.927 | 0.927 | 0.927 | 0.927 | 0.927 | 0.927 |
| 1M generated | `INSERT` | 0.927 | 0.686 | 0.609 | 0.580 | 0.568 | 0.563 | 0.560 | 0.560 | 0.559 | 0.559 | 0.559 |
| 1M generated | `INSERT`, patch repair | 0.927 | 0.806 | 0.752 | 0.721 | 0.703 | 0.693 | 0.686 | 0.683 | 0.681 | 0.679 | 0.679 |
| 1M generated | `INSERT`, patch repair, nearest to the row | 0.927 | 0.834 | 0.778 | 0.744 | 0.724 | 0.712 | 0.704 | 0.700 | 0.698 | 0.697 | 0.696 |
| DBpedia 100k | `REBUILD` | 0.891 | 0.891 | 0.891 | 0.891 | 0.891 | 0.892 | 0.891 | 0.891 | 0.891 | 0.890 | 0.891 |
| DBpedia 100k | `INSERT` | 0.891 | 0.742 | 0.693 | 0.673 | 0.664 | 0.660 | 0.659 | 0.659 | 0.659 | 0.659 | 0.658 |
| DBpedia 100k | `INSERT`, patch repair | 0.891 | 0.777 | 0.742 | 0.724 | 0.714 | 0.708 | 0.705 | 0.704 | 0.703 | 0.702 | 0.701 |
| DBpedia 100k | `INSERT`, patch repair, nearest to the row | 0.891 | 0.814 | 0.782 | 0.767 | 0.759 | 0.755 | 0.754 | 0.753 | 0.753 | 0.752 | 0.751 |

What the repair of the tombstones did on layer 0, summed over the 10 merges (`REBUILD` repairs nothing; the candidates are those of today's repair, counted in every arm; replaced and dropped entries also as a share of the deleted entries):

| Shape | Merge | Lists rewritten, 10 merges | Live entries before, per list | Deleted entries, per list | Candidates per list | Entries kept per list | Deleted entries replaced | Slots dropped | Rows the orphan pass linked |
|---|---|---|---|---|---|---|---|---|---|
| 1M generated | `INSERT` | 7,836,514 | 23.06 | 5.20 | 128.03 | 31.86 | - | - | 1,145 |
| 1M generated | `INSERT`, patch repair | 7,704,438 | 19.22 | 4.22 | 94.49 | 23.44 | 32,492,860 (0.9999) | 2,379 (0.0001) | 4,546 |
| 1M generated | `INSERT`, patch repair, nearest to the row | 7,702,511 | 19.20 | 4.23 | 92.84 | 23.43 | 32,577,028 (0.9999) | 2,745 (0.0001) | 4,770 |
| DBpedia 100k | `INSERT` | 793,619 | 24.03 | 5.28 | 134.39 | 31.98 | - | - | 1 |
| DBpedia 100k | `INSERT`, patch repair | 790,458 | 21.99 | 4.72 | 112.81 | 26.71 | 3,734,230 (1.0000) | 22 (0.0000) | 11 |
| DBpedia 100k | `INSERT`, patch repair, nearest to the row | 790,481 | 21.96 | 4.74 | 110.86 | 26.70 | 3,745,412 (1.0000) | 26 (0.0000) | 4 |

The predictions of #318 that are not bars ("outside" marks a figure outside the predicted range):

| Shape | Merge | Mean degree at 10, minus `REBUILD` (within 2.0) | Older rows, lost rate / `REBUILD`, in-degree 9 to 16, 17 to 24, 25 to 32, 33 or more (at most 1.3 each) | Mean in-degree of the rows of the last merge, minus `REBUILD` (within 1.0) | Merge work, times `INSERT` (0.3 to 0.6) | Distances per search, times `INSERT` (below 1) and `REBUILD` (at most 1.05) |
|---|---|---|---|---|---|---|
| 1M generated | `INSERT`, patch repair | -0.42 | 2.17, 2.57, 4.24, 7.24 (outside) | -1.32 (outside) | 0.482 | 0.942 and 1.020 |
| 1M generated | `INSERT`, patch repair, nearest to the row | -0.20 | 2.72, 3.44, 4.78, 8.38 (outside) | -1.70 (outside) | 0.523 | 0.904 and 0.978 |
| DBpedia 100k | `INSERT`, patch repair | -0.50 | 2.91, 3.22, 3.42, 4.28 (outside) | -1.24 (outside) | 0.459 | 0.940 and 0.989 |
| DBpedia 100k | `INSERT`, patch repair, nearest to the row | -0.31 | 3.30, 2.79, 3.79, 3.56 (outside) | -1.70 (outside) | 0.503 | 0.915 and 0.963 |

Lost rate of the self searches of checkpoints 6 to 10 at `ef` 10, per in-degree, for the rows the last merge added and for the older rows (lost / searched), as in table 2 of #318:

| Shape | Rows | In-degree | `REBUILD` | `INSERT` | `INSERT`, patch repair | `INSERT`, patch repair, nearest to the row |
|---|---|---|---|---|---|---|
| 1M generated | of the last merge | 0 to 4 | 0.1233 (18/146) | 0.1129 (48/425) | 0.1520 (31/204) | 0.2052 (47/229) |
| 1M generated | of the last merge | 5 to 8 | 0.0139 (14/1,005) | 0.0216 (41/1,900) | 0.0405 (49/1,210) | 0.0502 (69/1,374) |
| 1M generated | of the last merge | 9 to 16 | 0.0053 (26/4,873) | 0.0067 (40/5,972) | 0.0139 (79/5,676) | 0.0177 (104/5,888) |
| 1M generated | of the last merge | 17 to 24 | 0.0023 (8/3,553) | 0.0025 (4/1,571) | 0.0065 (18/2,768) | 0.0088 (21/2,373) |
| 1M generated | of the last merge | 25 to 32 | 0.0000 (0/292) | 0.0000 (0/7) | 0.0000 (0/17) | 0.0000 (0/11) |
| 1M generated | of the last merge | 33 or more | 0.0000 (0/6) | none sampled | none sampled | none sampled |
| 1M generated | older | 0 to 4 | 0.1543 (52/337) | 0.2063 (151/732) | 0.2940 (429/1,459) | 0.3291 (489/1,486) |
| 1M generated | older | 5 to 8 | 0.0324 (60/1,853) | 0.0542 (120/2,215) | 0.0750 (291/3,880) | 0.0935 (353/3,775) |
| 1M generated | older | 9 to 16 | 0.0100 (107/10,682) | 0.0190 (150/7,893) | 0.0217 (281/12,934) | 0.0272 (313/11,488) |
| 1M generated | older | 17 to 24 | 0.0041 (53/12,893) | 0.0079 (65/8,237) | 0.0105 (99/9,385) | 0.0141 (137/9,685) |
| 1M generated | older | 25 to 32 | 0.0016 (13/8,121) | 0.0042 (27/6,378) | 0.0068 (31/4,568) | 0.0076 (44/5,754) |
| 1M generated | older | 33 or more | 0.0010 (6/6,239) | 0.0025 (37/14,670) | 0.0070 (55/7,899) | 0.0081 (64/7,937) |
| DBpedia 100k | of the last merge | 0 to 4 | 0.0000 (0/6) | 0.0476 (1/21) | 0.1429 (1/7) | 0.2500 (2/8) |
| DBpedia 100k | of the last merge | 5 to 8 | 0.0211 (2/95) | 0.0315 (11/349) | 0.0362 (5/138) | 0.0353 (6/170) |
| DBpedia 100k | of the last merge | 9 to 16 | 0.0083 (32/3,876) | 0.0075 (53/7,035) | 0.0182 (88/4,827) | 0.0161 (91/5,653) |
| DBpedia 100k | of the last merge | 17 to 24 | 0.0029 (16/5,542) | 0.0034 (9/2,627) | 0.0101 (51/5,039) | 0.0093 (39/4,190) |
| DBpedia 100k | of the last merge | 25 to 32 | 0.0000 (0/510) | 0.0000 (0/15) | 0.0000 (0/36) | 0.0000 (0/26) |
| DBpedia 100k | of the last merge | 33 or more | 0.0000 (0/18) | none sampled | none sampled | none sampled |
| DBpedia 100k | older | 0 to 4 | 0.0000 (0/5) | 0.0000 (0/15) | 0.3038 (24/79) | 0.3333 (19/57) |
| DBpedia 100k | older | 5 to 8 | 0.0270 (4/148) | 0.0838 (15/179) | 0.0963 (73/758) | 0.1236 (55/445) |
| DBpedia 100k | older | 9 to 16 | 0.0115 (65/5,640) | 0.0200 (63/3,157) | 0.0336 (322/9,596) | 0.0381 (245/6,436) |
| DBpedia 100k | older | 17 to 24 | 0.0057 (82/14,355) | 0.0111 (105/9,422) | 0.0184 (233/12,664) | 0.0159 (218/13,674) |
| DBpedia 100k | older | 25 to 32 | 0.0032 (32/10,067) | 0.0078 (79/10,189) | 0.0109 (73/6,721) | 0.0120 (116/9,628) |
| DBpedia 100k | older | 33 or more | 0.0021 (20/9,738) | 0.0046 (79/16,991) | 0.0088 (89/10,135) | 0.0073 (71/9,713) |

What would kill the idea, as #318 states it:

| Condition (#318) | Read | Applies |
|---|---|---|
| The degree stays within 2.0 of `REBUILD` and bar 1 is still missed on both shapes | degree at 10 minus `REBUILD`: 1M generated -0.42, DBpedia 100k -0.50; bar 1: 1M generated missed, DBpedia 100k missed | yes |
| The degree drifts more than 2.0 from `REBUILD` by checkpoint 10 | 1M generated -0.42, DBpedia 100k -0.50 | no |
| `tier-insert-patch-near` does as well as `tier-insert-patch` (its mean lost, 6 to 10, at most that of `tier-insert-patch` on both shapes) | 1M generated 328.2 against 272.6, DBpedia 100k 172.4 against 191.8 | no |

### Verdict of S31

Not passed. The patch repair misses bars 1 and 2 on both shapes: it loses more rows than today's `INSERT`, not fewer, with a mean lost count over checkpoints 6 to 10 of 272.6 (generated) and 191.8 (DBpedia), against 136.6 and 83.0 for `INSERT` and 71.4 and 50.6 for `REBUILD`. Its mean recall@10 at `ef` 10 over the same checkpoints is 0.7840 and 0.7546, against 0.8338 and 0.7914 for `REBUILD`. Bars 3 to 5 hold: its merges compute 0.482 and 0.459 times the distances of `INSERT`, and its searches 0.942 and 0.940 times.

Observed:

- The repair did what the rule says. It kept the live entries and replaced 0.9999 and 1.0000 of the deleted entries; the rest of the slots were dropped. The mean degree stayed near that of a build at every checkpoint: 20.39 and 24.23 at checkpoint 10, against 20.81 and 24.73 for `REBUILD` and 26.31 and 28.59 for `INSERT`.
- At equal in-degree, older rows are lost 2.17 to 7.24 (generated) and 2.91 to 4.28 (DBpedia) times as often as under `REBUILD` in the bands from 9 in-links up, more than under `INSERT`. The rows of the last merge have a mean in-degree of 13.56 and 16.41, between `INSERT` (12.11 and 14.71) and `REBUILD` (14.88 and 17.64).
- The new counter: at checkpoint 10, the share of layer-0 edges whose reverse edge exists is 0.679 and 0.701 for the patch repair, 0.559 and 0.658 for `INSERT`, and 0.927 and 0.891 for `REBUILD`; every arm starts at 0.927 and 0.891 at checkpoint 0. The share falls over the merges in all three `INSERT` arms, and it does not order them: `INSERT` has the lowest share and loses the fewest rows of the three.
- The diagnostic arm lost 328.2 (generated) and 172.4 (DBpedia) rows: more than the patch repair on the generated rows, fewer on DBpedia, so the third kill condition does not apply.

By the table above, the first condition of #318 applies: the degree stayed within 2.0 of `REBUILD` and bar 1 was missed on both shapes. Then choosing lists again is not the cause of the extra losses, and the degree is not either.

Inferred, not measured: the extra losses of `INSERT` merges come neither from the degree nor from choosing whole lists again, since a repair that keeps the degree of a build and never chooses a list again loses more rows than one that fills every list to 32. The files hold no edge lists, so which edges a lost row is missing is not measured.

Port check: the controls repeat S29 and S30. Mean degree at checkpoint 10 differs by at most 0.0032 from S29 and 0.0035 from S30, and merge work by at most 0.08% and 0.14%. In all three dispatches `INSERT` loses more rows than `REBUILD` over checkpoints 6 to 10:

| Shape | Merge | Run | Lost at checkpoint 0 | Lost at 10 | Mean lost, 6 to 10 | Mean degree at 10 | Rows with in-degree at most 4, at 10 | Rows with in-degree 33 or more, at 10 | Distances per search, 6 to 10 | Merge work, 10 merges |
|---|---|---|---|---|---|---|---|---|---|---|
| 1M generated | `REBUILD` | S29 | 71 | 88 | 82.6 | 20.80 | 0.0097 | 0.1250 | 367.9 | 21,546,619,620 |
| 1M generated | `REBUILD` | S30 | 81 | 99 | 82.6 | 20.80 | 0.0097 | 0.1250 | 367.2 | 21,550,065,372 |
| 1M generated | `REBUILD` | S31 | 83 | 69 | 71.4 | 20.81 | 0.0095 | 0.1251 | 368.2 | 21,549,504,000 |
| 1M generated | `INSERT` | S29 | 81 | 111 | 135.0 | 26.31 | 0.0234 | 0.2949 | 406.8 | 11,993,505,461 |
| 1M generated | `INSERT` | S30 | 94 | 118 | 140.4 | 26.31 | 0.0235 | 0.2950 | 412.2 | 12,001,095,875 |
| 1M generated | `INSERT` | S31 | 76 | 155 | 136.6 | 26.31 | 0.0235 | 0.2950 | 398.7 | 11,983,968,171 |
| DBpedia 100k | `REBUILD` | S29 | 57 | 58 | 61.4 | 24.73 | 0.0002 | 0.1932 | 381.6 | 4,031,796,712 |
| DBpedia 100k | `REBUILD` | S30 | 67 | 61 | 56.2 | 24.73 | 0.0002 | 0.1937 | 380.7 | 4,032,161,296 |
| DBpedia 100k | `REBUILD` | S31 | 60 | 50 | 50.6 | 24.73 | 0.0001 | 0.1932 | 381.4 | 4,031,793,821 |
| DBpedia 100k | `INSERT` | S29 | 63 | 83 | 84.6 | 28.59 | 0.0005 | 0.3393 | 403.5 | 1,736,813,340 |
| DBpedia 100k | `INSERT` | S30 | 63 | 86 | 80.2 | 28.59 | 0.0006 | 0.3389 | 401.5 | 1,737,456,309 |
| DBpedia 100k | `INSERT` | S31 | 76 | 84 | 83.0 | 28.59 | 0.0006 | 0.3387 | 401.2 | 1,736,879,022 |

### Options after S31

No default and no public API changes; `REBUILD` stays the default.

1. Keep `INSERT` as it is and document its trade-off where `MergeMode` is described, as after S30: on these shapes its 10 merges compute 0.556 and 0.431 times the distances of `REBUILD` (this dispatch), and narrow-beam self searches lose more rows after many merges. This is my recommendation. By the first kill condition of #318 I stop screening repairs of the tombstones of `INSERT` merges.

Files of S31: the result files are in the run folders `results/screen/46581050812/`, `results/screen/46578747271/`, and `results/screen/46578539373/` (the smoke); `s31-analysis.txt` has every figure, from `uv run --no-project python results/283/report.py results/283 --s31`, and the tables of this section come from its `--fill-s31` mode.
