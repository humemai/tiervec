# Two recall screens for fewer fp32 reads, S-R1 and S-R2 (issue #326)

The bars were posted on [#326](https://github.com/humemai/tiervec/issues/326) before any run (two comments of 2026-12-03, the second corrects the shares 0.1 and 0.5). `analysis.txt` is the output of `judge.py` over the files in `runs/`; the tables below are that file, not retyped.

## Rules

| Item | Rule |
|---|---|
| Data | The first 100,000 rows of Cohere Wikipedia at 768 dimensions (`wikipedia-100K`, inner product) and of Caselaw at 1,536 dimensions (`caselaw_gt_100K`, L2); the first 1,000 published queries, `k` 10, `ef` 100; recall judged by score |
| Program | `ScaleGate study` at the commit of this change, on the laptop at nice 19 on cores 12 to 15, JDK 25, `-Xmx3g`, SQ8 codes, fp32 mapped (memory budget 0.5 GB at 768 and 1 GB at 1,536 dimensions), the old merge policy (`maxSegments` 8, `mergeFan` 4, no ratio, no split beam), `graph.seed` 1, 2, 3. Untimed: no latency is claimed |
| Arm A | The same program with `-Dai.humem.tiervec.sharedRescore=false -Dai.humem.tiervec.scanOnCodes=false`: every segment rescores its own `ef` results and the scan reads every passing row in fp32. This is the behaviour of `main` at `371fbd4c` with the counter of #329 added |
| Arm B | The defaults of this change: one shared list of `ef` rescored in fp32, and a scan that ranks on codes and rescores the best 100 |
| Fp32 rows | `tiervec.fp32RowsRead` per search, the `READS` lines of the run (`fp32RowsPerSearch`) |
| Pass, S-R1 | Recall@10 of arm B at most 0.005 below arm A's in every seed pair; fp32 rows per search at most 0.2 times arm A's, on both data sets |
| Pass, S-R2 | At shares 0.01 and 0.001 (the planner scans): recall@10 at least 0.995, and at 0.01 fp32 rows per search at most 0.2 times arm A's. At shares 0.5 and 0.1 (the planner walks): recall@10 at least 0.995 times arm A's per seed, and rows per search at most 0.2 times arm A's |

The segments are built by the background worker, so the layout of a run can differ between two arms of one seed. The last lines of each table list the segment counts: all runs have 8 segments except arm B at 768 dimensions and seed 1, which has 6.

## Result

== 768 dimensions, 3 seed pairs
| Seed | recall A | recall B | rows/search A | rows/search B | B over A |
|---|---|---|---|---|---|
| 1 | 0.9918 | 0.9897 | 800.0 | 100.0 | 0.125 |
| 2 | 0.9929 | 0.9933 | 800.0 | 100.0 | 0.125 |
| 3 | 0.9932 | 0.9935 | 800.0 | 100.0 | 0.125 |
S-R1 PASS
| Share | seed | recall A | recall B | rows/search A | rows/search B | B over A |
|---|---|---|---|---|---|---|
| 0.5 | 1 | 0.9961 | 0.9970 | 900.0 | 100.0 | 0.111 |
| 0.5 | 2 | 0.9970 | 0.9973 | 900.0 | 100.0 | 0.111 |
| 0.5 | 3 | 0.9972 | 0.9974 | 800.0 | 100.0 | 0.125 |
| 0.1 | 1 | 1.0000 | 1.0000 | 9633.1 | 100.0 | 0.010 |
| 0.1 | 2 | 1.0000 | 1.0000 | 9657.9 | 100.0 | 0.010 |
| 0.1 | 3 | 1.0000 | 1.0000 | 9651.4 | 100.0 | 0.010 |
| 0.01 | 1 | 1.0000 | 1.0000 | 1029.0 | 100.0 | 0.097 |
| 0.01 | 2 | 1.0000 | 1.0000 | 1029.0 | 100.0 | 0.097 |
| 0.01 | 3 | 1.0000 | 1.0000 | 1029.0 | 100.0 | 0.097 |
| 0.001 | 1 | 1.0000 | 1.0000 | 87.0 | 87.0 | 1.000 |
| 0.001 | 2 | 1.0000 | 1.0000 | 87.0 | 87.0 | 1.000 |
| 0.001 | 3 | 1.0000 | 1.0000 | 87.0 | 87.0 | 1.000 |
S-R2 PASS
layout seed 1: arm A segments/mapped/sq8 = 8/8/8, arm B = 6/6/6
layout seed 2: arm A segments/mapped/sq8 = 8/8/8, arm B = 8/8/8
layout seed 3: arm A segments/mapped/sq8 = 8/8/8, arm B = 8/8/8

== 1536 dimensions, 3 seed pairs
| Seed | recall A | recall B | rows/search A | rows/search B | B over A |
|---|---|---|---|---|---|
| 1 | 0.9953 | 0.9952 | 800.0 | 100.0 | 0.125 |
| 2 | 0.9957 | 0.9949 | 800.0 | 100.0 | 0.125 |
| 3 | 0.9951 | 0.9950 | 800.0 | 100.0 | 0.125 |
S-R1 PASS
| Share | seed | recall A | recall B | rows/search A | rows/search B | B over A |
|---|---|---|---|---|---|---|
| 0.5 | 1 | 0.9981 | 0.9976 | 879.7 | 100.0 | 0.114 |
| 0.5 | 2 | 0.9976 | 0.9970 | 800.0 | 100.0 | 0.125 |
| 0.5 | 3 | 0.9977 | 0.9969 | 800.0 | 100.0 | 0.125 |
| 0.1 | 1 | 1.0000 | 1.0000 | 6925.3 | 100.0 | 0.014 |
| 0.1 | 2 | 1.0000 | 1.0000 | 6330.3 | 100.0 | 0.016 |
| 0.1 | 3 | 1.0000 | 1.0000 | 6934.3 | 100.0 | 0.014 |
| 0.01 | 1 | 1.0000 | 1.0000 | 1029.0 | 100.0 | 0.097 |
| 0.01 | 2 | 1.0000 | 1.0000 | 1029.0 | 100.0 | 0.097 |
| 0.01 | 3 | 1.0000 | 1.0000 | 1029.0 | 100.0 | 0.097 |
| 0.001 | 1 | 1.0000 | 1.0000 | 87.0 | 87.0 | 1.000 |
| 0.001 | 2 | 1.0000 | 1.0000 | 87.0 | 87.0 | 1.000 |
| 0.001 | 3 | 1.0000 | 1.0000 | 87.0 | 87.0 | 1.000 |
S-R2 PASS
layout seed 1: arm A segments/mapped/sq8 = 8/8/8, arm B = 8/8/8
layout seed 2: arm A segments/mapped/sq8 = 8/8/8, arm B = 8/8/8
layout seed 3: arm A segments/mapped/sq8 = 8/8/8, arm B = 8/8/8

OVERALL PASS


Files: `runs/d<dim>-<arm>-s<seed>.log` (the full output of each run), `runs/d<dim>-<arm>-s<seed>/gates.tsv` and `result.txt`, `run1.sh` (one run), `gates.properties`, `judge.py`. The index files and the answers of each run are not kept. Local paths are shortened to `~/`.
