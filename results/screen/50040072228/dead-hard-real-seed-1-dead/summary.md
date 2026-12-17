## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, real vectors of the pool pool. commit=4c7520299999d110f9e69d530916ea516e9dd38c, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `0147b849f0d5`

How hard the queries of the checkpoints are: local intrinsic dimension 36.7 (from 100 neighbours), relative contrast 1.149 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5331 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6351 | 7428 |
| df10 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1968.9 | 4.360 | 5581.3 | 3405 | 3412 |
| df20 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2009.9 | 2.226 | 2938.4 | 3762 | 3767 |
| df30 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2073.1 | 1.502 | 2069.1 | 4023 | 4031 |
| df50 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2216.1 | 0.933 | 1413.0 | 4022 | 4069 |

### a10k: 1 x 10000 rows, runbook `327b80f554b3`

How hard the queries of the checkpoints are: local intrinsic dimension 34.7 (from 100 neighbours), relative contrast 1.215 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5103 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6565 |
| df10 | 0 | 0 | 0.9980 | 0.9994 | 0.9990 | 3611.9 | 13.286 | 49572.7 | 3541 | 3617 |
| df20 | 0 | 0 | 0.9980 | 0.9995 | 0.9990 | 3738.6 | 7.567 | 27538.1 | 3540 | 3556 |
| df30 | 0 | 0 | 0.9980 | 0.9995 | 0.9990 | 3738.6 | 5.624 | 20232.9 | 3540 | 3580 |
| df50 | 0 | 0 | 0.9980 | 0.9995 | 0.9990 | 3738.6 | 5.624 | 20232.9 | 3540 | 3554 |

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
| a10k | df20 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | df30 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | df50 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
