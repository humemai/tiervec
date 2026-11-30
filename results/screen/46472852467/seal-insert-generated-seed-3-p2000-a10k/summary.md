## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=7133f85a2fd651dfe904c4e4b1e465c560c51527, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `2f7b3f4b7d37`

How hard the queries of the checkpoints are: local intrinsic dimension 67.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1086 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6252 | 7336 |
| d-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1924.1 | 18.934 | 8712.8 | 3406 | 3432 |
| d-a0 | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1570.2 | 1.366 | 1390.0 | 6581 | 6627 |
| i-a60 | 0 | 0 | 0.9980 | 0.9999 | 1.0000 | 922.7 | 1.918 | 4172.7 | 3692 | 3712 |
| fast-a60 | 0 | 0 | 0.9995 | 1.0000 | 1.0000 | 1993.0 | 2.708 | 1394.5 | 4005 | 4007 |
| fast-i-a60 | 0 | 0 | 0.9990 | 0.9997 | 1.0000 | 595.8 | 0.960 | 2828.1 | 3856 | 4994 |

### a10k: 1 x 10000 rows, runbook `b7d8e175160c`

How hard the queries of the checkpoints are: local intrinsic dimension 103.9 (from 100 neighbours), relative contrast 1.592 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 986 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6535 |
| d-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 3088.5 | 102.523 | 118632.5 | 3254 | 5208 |
| d-a0 | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 5473.0 | 2.669 | 3153.2 | 4415 | 6091 |
| i-a60 | 0 | 0 | 0.9950 | 0.9986 | 1.0000 | 4327.1 | 2.498 | 3645.5 | 3660 | 5353 |
| fast-a60 | 0 | 0 | 0.9960 | 0.9984 | 1.0000 | 4756.7 | 3.839 | 4268.9 | 3894 | 5421 |
| fast-i-a60 | 0 | 0 | 0.9980 | 0.9988 | 1.0000 | 4552.7 | 2.485 | 3234.9 | 3855 | 4894 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a60 | 0.0000 | 0.0001 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a0 | 0.0001 | 0.0004 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| p2000 | i-a60 | 0.0002 | 0.0003 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| p2000 | fast-a60 | 0.0000 | 0.0001 | 0.0000 | 0.9900 | 0.9500 | 0.9000 |
| p2000 | fast-i-a60 | 0.0002 | 0.0005 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a60 | 0.0002 | 0.0003 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0003 | 0.0005 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | i-a60 | 0.0002 | 0.0002 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a10k | fast-a60 | 0.0003 | 0.0004 | 0.0100 | 0.9200 | 0.8000 | 0.8000 |
| a10k | fast-i-a60 | 0.0002 | 0.0004 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
