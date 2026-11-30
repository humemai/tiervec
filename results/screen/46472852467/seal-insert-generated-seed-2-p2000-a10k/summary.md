## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=7133f85a2fd651dfe904c4e4b1e465c560c51527, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `c53613699565`

How hard the queries of the checkpoints are: local intrinsic dimension 68.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1027 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6252 | 7297 |
| d-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1917.1 | 19.082 | 8753.7 | 3406 | 3474 |
| d-a0 | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1567.3 | 1.368 | 1379.5 | 6569 | 6700 |
| i-a60 | 0 | 0 | 0.9985 | 0.9997 | 1.0000 | 914.1 | 1.918 | 4239.4 | 3564 | 3584 |
| fast-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1985.8 | 2.721 | 1405.8 | 3889 | 3900 |
| fast-i-a60 | 0 | 0 | 0.9985 | 0.9994 | 0.9995 | 610.6 | 0.961 | 2830.6 | 3747 | 4886 |

### a10k: 1 x 10000 rows, runbook `ce69cfeb0887`

How hard the queries of the checkpoints are: local intrinsic dimension 102.7 (from 100 neighbours), relative contrast 1.595 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1030 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6565 |
| d-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 3066.5 | 99.844 | 113828.8 | 3261 | 5216 |
| d-a0 | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 5313.4 | 2.670 | 3152.5 | 4408 | 6119 |
| i-a60 | 0 | 0 | 0.9960 | 0.9987 | 0.9990 | 4363.5 | 2.523 | 3679.7 | 3714 | 5084 |
| fast-a60 | 0 | 0 | 0.9970 | 0.9992 | 1.0000 | 4585.5 | 3.921 | 4347.6 | 3855 | 5401 |
| fast-i-a60 | 0 | 0 | 0.9970 | 0.9993 | 0.9990 | 4298.7 | 2.494 | 3367.9 | 3659 | 4667 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a0 | 0.0000 | 0.0001 | 0.0000 | 0.9700 | 0.9000 | 0.9000 |
| p2000 | i-a60 | 0.0003 | 0.0003 | 0.0000 | 0.9700 | 0.9000 | 0.9000 |
| p2000 | fast-a60 | 0.0000 | 0.0002 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | fast-i-a60 | 0.0002 | 0.0003 | 0.0000 | 0.9700 | 0.9000 | 0.9000 |
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a60 | 0.0002 | 0.0004 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0001 | 0.0003 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | i-a60 | 0.0000 | 0.0004 | 0.0000 | 0.9200 | 0.9000 | 0.9000 |
| a10k | fast-a60 | 0.0001 | 0.0005 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | fast-i-a60 | 0.0001 | 0.0002 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
