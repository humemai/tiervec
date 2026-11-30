## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=7133f85a2fd651dfe904c4e4b1e465c560c51527, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `b2693ab10aaa`

How hard the queries of the checkpoints are: local intrinsic dimension 36.3 (from 100 neighbours), relative contrast 1.150 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1068 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6253 | 7339 |
| d-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2095.8 | 18.658 | 8624.0 | 3406 | 3502 |
| d-a0 | 0 | 0 | 0.9995 | 1.0000 | 1.0000 | 1919.0 | 1.372 | 2079.5 | 6592 | 6743 |
| i-a60 | 0 | 0 | 0.9990 | 0.9998 | 1.0000 | 1719.6 | 1.940 | 6907.0 | 3598 | 3617 |
| fast-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2283.1 | 2.681 | 1475.2 | 4085 | 4092 |
| fast-i-a60 | 0 | 0 | 0.9990 | 0.9995 | 1.0000 | 1361.8 | 0.957 | 5745.4 | 3898 | 5034 |

### a10k: 1 x 10000 rows, runbook `41a5109f276d`

How hard the queries of the checkpoints are: local intrinsic dimension 34.5 (from 100 neighbours), relative contrast 1.215 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 995 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6534 |
| d-a60 | 0 | 0 | 0.9990 | 0.9997 | 0.9990 | 6480.0 | 100.560 | 174558.9 | 3270 | 5232 |
| d-a0 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 8095.8 | 2.667 | 4004.1 | 4054 | 5667 |
| i-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 7548.7 | 2.561 | 5957.3 | 3717 | 5525 |
| fast-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 7618.1 | 3.908 | 5684.5 | 3901 | 5428 |
| fast-i-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 7879.1 | 2.448 | 4778.7 | 3765 | 4587 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9900 | 0.9500 | 0.9000 |
| p2000 | i-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| p2000 | fast-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | fast-i-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | i-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | fast-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | fast-i-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
