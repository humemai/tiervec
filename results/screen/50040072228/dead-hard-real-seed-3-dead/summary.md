## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, real vectors of the pool pool. commit=4c7520299999d110f9e69d530916ea516e9dd38c, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `f29c43b7f4da`

How hard the queries of the checkpoints are: local intrinsic dimension 36.7 (from 100 neighbours), relative contrast 1.148 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5354 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6351 | 7397 |
| df10 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1965.8 | 4.345 | 5557.8 | 3389 | 3395 |
| df20 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2017.4 | 2.210 | 2913.6 | 3815 | 3819 |
| df30 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2074.6 | 1.499 | 2064.9 | 3945 | 3959 |
| df50 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2224.5 | 0.932 | 1411.0 | 3943 | 3979 |

### a10k: 1 x 10000 rows, runbook `4bb8a41e30e8`

How hard the queries of the checkpoints are: local intrinsic dimension 35.0 (from 100 neighbours), relative contrast 1.212 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5129 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6558 |
| df10 | 0 | 0 | 0.9980 | 0.9993 | 1.0000 | 3675.6 | 13.289 | 49592.3 | 3551 | 3591 |
| df20 | 0 | 0 | 0.9970 | 0.9991 | 1.0000 | 3843.2 | 7.618 | 27724.9 | 3550 | 3586 |
| df30 | 0 | 0 | 0.9970 | 0.9991 | 1.0000 | 3843.2 | 5.624 | 20231.8 | 3550 | 3589 |
| df50 | 0 | 0 | 0.9970 | 0.9991 | 1.0000 | 3843.2 | 5.624 | 20231.8 | 3550 | 3596 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df10 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df20 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df30 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df50 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | df10 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | df20 | 0.0000 | 0.0000 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | df30 | 0.0000 | 0.0000 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | df50 | 0.0000 | 0.0000 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
