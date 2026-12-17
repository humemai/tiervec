## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, real vectors of the pool pool. commit=4c7520299999d110f9e69d530916ea516e9dd38c, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `5b27ccffc710`

How hard the queries of the checkpoints are: local intrinsic dimension 36.8 (from 100 neighbours), relative contrast 1.148 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5351 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6351 | 7423 |
| df10 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1969.6 | 4.362 | 5581.5 | 3489 | 3495 |
| df20 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2011.8 | 2.227 | 2936.7 | 3842 | 3847 |
| df30 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2069.3 | 1.500 | 2065.2 | 4103 | 4107 |
| df50 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2213.1 | 0.933 | 1413.4 | 4101 | 4140 |

### a10k: 1 x 10000 rows, runbook `c3a665c7b4fe`

How hard the queries of the checkpoints are: local intrinsic dimension 34.4 (from 100 neighbours), relative contrast 1.214 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5086 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6565 |
| df10 | 0 | 0 | 0.9970 | 0.9993 | 0.9990 | 3652.6 | 13.294 | 49642.2 | 3540 | 3579 |
| df20 | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 3791.8 | 7.571 | 27553.9 | 3539 | 3571 |
| df30 | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 3791.8 | 5.627 | 20255.8 | 3539 | 3558 |
| df50 | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 3791.8 | 5.627 | 20255.8 | 3539 | 3578 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df10 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df20 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df30 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df50 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | df10 | 0.0000 | 0.0000 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | df20 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | df30 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | df50 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
