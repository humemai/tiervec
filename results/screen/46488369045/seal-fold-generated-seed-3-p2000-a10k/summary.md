## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=d24d2b91527154ca9253c5f3c476981bcc4268e8, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `2f7b3f4b7d37`

How hard the queries of the checkpoints are: local intrinsic dimension 67.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| d-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1924.1 | 18.934 | 8712.8 | 3406 | 3477 |
| d-a0 | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1570.2 | 1.366 | 1390.0 | 6581 | 6648 |
| i-a60 | 0 | 0 | 0.9980 | 0.9999 | 1.0000 | 922.7 | 1.918 | 4172.7 | 3692 | 3711 |
| i-r25-a60 | 0 | 0 | 0.9980 | 0.9997 | 1.0000 | 529.8 | 1.461 | 4150.8 | 3550 | 4691 |
| i-r10-a60 | 0 | 0 | 0.9980 | 0.9995 | 0.9995 | 441.7 | 1.358 | 5047.3 | 3389 | 4533 |

### a10k: 1 x 10000 rows, runbook `b7d8e175160c`

How hard the queries of the checkpoints are: local intrinsic dimension 103.9 (from 100 neighbours), relative contrast 1.592 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| d-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 3088.5 | 102.523 | 118632.5 | 3254 | 5197 |
| d-a0 | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 5472.9 | 2.669 | 3153.2 | 4415 | 6091 |
| i-a60 | 0 | 0 | 0.9950 | 0.9986 | 1.0000 | 4327.1 | 2.498 | 3645.5 | 3660 | 5351 |
| i-r25-a60 | 0 | 0 | 0.9570 | 0.9765 | 0.9830 | 1772.0 | 1.888 | 6336.6 | 3740 | 4429 |
| i-r10-a60 | 0 | 0 | 0.9580 | 0.9734 | 0.9820 | 1481.1 | 1.934 | 7185.3 | 3382 | 3690 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | d-a60 | 0.0000 | 0.0001 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a0 | 0.0001 | 0.0004 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| p2000 | i-a60 | 0.0002 | 0.0003 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| p2000 | i-r25-a60 | 0.0002 | 0.0005 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| p2000 | i-r10-a60 | 0.0006 | 0.0006 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | d-a60 | 0.0002 | 0.0003 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0003 | 0.0005 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | i-a60 | 0.0002 | 0.0002 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a10k | i-r25-a60 | 0.0034 | 0.0075 | 0.0600 | 0.7600 | 0.7000 | 0.7000 |
| a10k | i-r10-a60 | 0.0046 | 0.0084 | 0.0500 | 0.6600 | 0.0000 | 0.0000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
