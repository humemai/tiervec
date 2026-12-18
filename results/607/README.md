# #607: prefetch of the neighbor rows in the layer-0 walk, by segment size (exploratory, EX63 run with co-running jobs)

Kit `tiervec-prefetch607-20261217-ex63` (a copy of `tiervec-prefetch607-20261215`, run on a Hetzner EX63 instead of the mini), code at commit `4e3371c5e1385af0e7deebaf7bc72e175370f4fb` (head of `perf/607-prefetch`, PR #609). Four P cores allocated (queue cpus 0 to 3), turbo on; the build used them, the walk itself ran on one search thread, 15 paired rounds of 500 queries per cell, hits equal in every round. The rules are in [`README.txt`](README.txt). **These numbers are exploratory, not a timing result:** other timed jobs ran on the host during the counted rounds of every cell (list in `ab/run-evidence.json`, `host_co_runners`; per cell in `ab/overlap-by-cell.txt`), which the rule in [`README.txt`](README.txt) (nothing else running beside it) forbids, so load may have hit the off and on arms differently inside a round. An isolated rerun is the claim. Until then, read the ratios as a direction only, not as a measured size. A ratio above 1 means the prefetch helps. Medians over the 15 rounds, off and on in microseconds per search.

| rows | SQ8 walk: off / on us (median) | SQ8 ratio off/on (q1-q3) | fp32 walk: off / on us | fp32 ratio off/on (q1-q3) |
|---|---|---|---|---|
| random 2,000 | 128.03 / 138.45 | 0.924 (0.921-0.926) | 143.86 / 172.91 | 0.832 (0.821-0.838) |
| random 20,000 | 264.30 / 250.59 | 1.057 (1.034-1.067) | 491.60 / 488.61 | 1.006 (1.005-1.007) |
| random 100,000 | 750.88 / 572.38 | 1.321 (1.317-1.334) | 1064.50 / 1054.17 | 1.012 (1.009-1.014) |
| random 1,000,000 | 766.63 / 471.41 | 1.626 (1.620-1.631) | 1159.59 / 1009.83 | 1.148 (1.115-1.177) |
| Cohere 100,000 | 346.90 / 262.37 | 1.326 (1.312-1.337) | 360.98 / 340.29 | 1.066 (1.048-1.080) |
| Cohere 1,000,000 | 553.78 / 369.44 | 1.497 (1.493-1.499) | 547.65 / 473.26 | 1.154 (1.143-1.170) |


Heat check per cell (a cell whose host throttled while its rounds ran is rerun, at most twice; `rand-2k-sq8` ran 2 seconds and no sample followed it within the old helper's span, so it has no heat verdict in `heat.txt`; the bracketing helper of this folder, rerun on the same samples, gives `clean` for it and the same verdict as `heat.txt` for every other attempt, see `ab/heat-recheck.txt`):

| cell | attempts | counting | verdict |
|---|---|---|---|
| rand-100k-fp32 | 1 (clean) | attempt-1 | clean |
| rand-100k-sq8 | 1 (clean) | attempt-1 | clean |
| rand-1m-fp32 | 3 (throttled, throttled, clean) | attempt-3 | clean |
| rand-1m-sq8 | 1 (clean) | attempt-1 | clean |
| rand-20k-fp32 | 1 (clean) | attempt-1 | clean |
| rand-20k-sq8 | 1 (clean) | attempt-1 | clean |
| rand-2k-fp32 | 1 (clean) | attempt-1 | clean |
| rand-2k-sq8 | 1 (no-samples) | attempt-1 | no-samples |
| real-100k-fp32 | 2 (throttled, clean) | attempt-2 | clean |
| real-100k-sq8 | 1 (clean) | attempt-1 | clean |
| real-1m-fp32 | 1 (clean) | attempt-1 | clean |
| real-1m-sq8 | 1 (clean) | attempt-1 | clean |

Files: `ab/cells/<cell>/attempt-N/run.log` and `heat.txt`, `ab/report.md` (printed by `report.py`), `ab/run-evidence.json`, `ab/run-samples.jsonl`, `ab/env.txt`, `night.log`. The tables above are printed from `ab/cells` by a script, not typed.
