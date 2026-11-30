## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=7133f85a2fd651dfe904c4e4b1e465c560c51527, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `e42595ba4da4`

How hard the queries of the checkpoints are: local intrinsic dimension 36.3 (from 100 neighbours), relative contrast 1.151 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1028 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6252 | 7319 |
| d-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2099.0 | 18.709 | 8637.5 | 3424 | 3482 |
| d-a0 | 0 | 0 | 0.9990 | 0.9999 | 0.9995 | 1926.4 | 1.366 | 2063.4 | 6607 | 6697 |
| i-a60 | 0 | 0 | 0.9995 | 0.9999 | 1.0000 | 1712.2 | 1.899 | 7074.5 | 3599 | 3618 |
| fast-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2289.6 | 2.692 | 1475.9 | 4044 | 4047 |
| fast-i-a60 | 0 | 0 | 0.9990 | 0.9996 | 0.9995 | 1365.8 | 0.957 | 5732.3 | 3806 | 4945 |

### a10k: 1 x 10000 rows, runbook `82096be2e695`

How hard the queries of the checkpoints are: local intrinsic dimension 34.6 (from 100 neighbours), relative contrast 1.221 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1030 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6535 |
| d-a60 | 0 | 0 | 0.9990 | 0.9999 | 0.9990 | 6493.2 | 100.505 | 174385.6 | 3278 | 5260 |
| d-a0 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 8043.6 | 2.626 | 3956.5 | 4050 | 5652 |
| i-a60 | 0 | 0 | 0.9990 | 0.9998 | 1.0000 | 7704.1 | 2.567 | 5641.3 | 3633 | 4546 |
| fast-a60 | 0 | 0 | 0.9980 | 0.9996 | 1.0000 | 7639.6 | 3.997 | 5792.5 | 3644 | 4801 |
| fast-i-a60 | 0 | 0 | 0.9990 | 0.9997 | 1.0000 | 7528.9 | 2.520 | 5020.0 | 3569 | 3929 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| p2000 | i-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9900 | 0.9500 | 0.9000 |
| p2000 | fast-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | fast-i-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | i-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | fast-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | fast-i-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
