## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=4c7520299999d110f9e69d530916ea516e9dd38c, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `8af4838cc531`

How hard the queries of the checkpoints are: local intrinsic dimension 66.9 (from 100 neighbours), relative contrast 1.576 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5270 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6351 | 7511 |
| df10 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1778.1 | 4.367 | 4090.7 | 3385 | 3392 |
| df20 | 0 | 0 | 0.9995 | 1.0000 | 1.0000 | 1801.1 | 2.226 | 2113.2 | 3739 | 3744 |
| df30 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1835.5 | 1.500 | 1456.7 | 3999 | 4034 |
| df50 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1919.2 | 0.933 | 954.8 | 3997 | 4107 |

### a10k: 1 x 10000 rows, runbook `fe44f195f0e6`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5118 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6551 |
| df10 | 0 | 0 | 0.9910 | 0.9987 | 0.9970 | 2313.3 | 13.295 | 29104.3 | 3518 | 3546 |
| df20 | 0 | 0 | 0.9910 | 0.9987 | 0.9970 | 2373.2 | 7.522 | 16414.2 | 3517 | 3520 |
| df30 | 0 | 0 | 0.9910 | 0.9987 | 0.9970 | 2373.2 | 5.627 | 12499.3 | 3517 | 3534 |
| df50 | 0 | 0 | 0.9910 | 0.9987 | 0.9970 | 2373.2 | 5.627 | 12499.3 | 3517 | 3547 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df10 | 0.0005 | 0.0005 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df20 | 0.0005 | 0.0005 | 0.0000 | 0.9900 | 0.9500 | 0.9000 |
| p2000 | df30 | 0.0002 | 0.0002 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df50 | 0.0002 | 0.0002 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | df10 | 0.0004 | 0.0009 | 0.0000 | 0.9000 | 0.9000 | 0.9000 |
| a10k | df20 | 0.0004 | 0.0009 | 0.0000 | 0.9000 | 0.9000 | 0.9000 |
| a10k | df30 | 0.0004 | 0.0009 | 0.0000 | 0.9000 | 0.9000 | 0.9000 |
| a10k | df50 | 0.0004 | 0.0009 | 0.0000 | 0.9000 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
