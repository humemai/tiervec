## Rules for timing `filterScanBelow` 0.02 against the default 0, before any timed run

The [study above](https://github.com/humemai/tiervec/issues/12#issuecomment-7260877566) proposed 0.02 as the default, but it timed a scan at every share, not 0.02 itself, which decides from a sample of 256 rows, and it had no tier with several segments. I time exactly that before the default is decided. This study changes no default.

| Item | Rule |
|---|---|
| Arms | `filterScanBelow` 0 (the default) and 0.02, the same filters, in one JVM |
| Build | `main` at `e068d5b` plus a change of the benchmark program only (commit `9b6063f`, to be pushed with the result files) |
| Data | sift128 and DBpedia at 768 and 1536 dimensions, the files of the study above; graphs and tiers are built once from this library and read from disk |
| Layouts | One sealed graph at 10,000 and 100,000 rows, and a tier of 8 equal sealed segments of 12,500 rows (100,000 rows, empty tail, defaults otherwise) |
| Filters | Random, positive, and negative, at the shares 0.001, 0.005, 0.01, 0.015, 0.02, 0.03, 0.05, 0.1, and 0.5: 243 cells |
| Host | My laptop (Intel Core Ultra X9 388H), one search thread, the JVM pinned to cores 6 and 7 (efficiency cores), Temurin 25.0.5+8, `-Xms3g -Xmx3g -XX:+AlwaysPreTouch`, Vector API on, `k` 10, `ef` 100 |
| Runs | 3 rounds, a fresh JVM per layout, data set, and size in each. Per cell one pass that is not counted, then 3 timed passes, the order of the arms alternating. 200 queries per cell, 100 in the tier |
| Isolation | One timed JVM at a time under an exclusive lock, after a quiet check and a start temperature of at most 65 C (or after a 300 s wait) |
| Invalid run | The package throttled for more than 1% of the wall time, or other processes used more than 0.2 of a core on cores 6 and 7. It is repeated once |
| Stop | No run starts after 11:00 KST on 2026-11-30, and a run in flight is stopped then |

**Measures.** Per cell and round, the ratio of the time at 0.02 to the time at 0, for the p50 and for the mean per search (near the threshold only part of the queries change their plan, which a p50 can hide; I report the p95 too). A cell is **slower** at 0.02 when the ratio is above 1.05 in all 3 rounds, **faster** when it is below 0.95 in all 3, and otherwise no difference is shown. I also report recall@10 against a brute force scan of the allowed rows, and the share of queries (in the tier: of searched segments) that were scanned from the start.

**Pass rule.** I recommend 0.02 as the default only if all of these hold:

1. Recall: in every cell, recall@10 at 0.02 is at least recall@10 at 0 minus 0.001.
2. No cost: no cell is slower, by p50 or by mean.
3. Gain: in every cell at a share of 0.01 or less, 0.02 is faster by p50.

If a cell fails 1, 2, or 3, the rule is not passed and I report which. If a cell has fewer than 3 valid rounds at the deadline, the rule is not passed either, and I report what was measured. These runs judge no other threshold. The filter is a lookup in an array, as before; a costlier filter is not covered.
