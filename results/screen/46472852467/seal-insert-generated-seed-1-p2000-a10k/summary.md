## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=7133f85a2fd651dfe904c4e4b1e465c560c51527, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `cece128346b5`

How hard the queries of the checkpoints are: local intrinsic dimension 68.1 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1045 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6253 | 7298 |
| d-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1919.1 | 19.282 | 8855.2 | 3414 | 3440 |
| d-a0 | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1559.1 | 1.368 | 1388.6 | 6517 | 6577 |
| i-a60 | 0 | 0 | 0.9985 | 0.9998 | 1.0000 | 905.4 | 1.922 | 4312.5 | 3522 | 3542 |
| fast-a60 | 0 | 0 | 0.9995 | 1.0000 | 1.0000 | 1997.4 | 2.696 | 1396.1 | 4020 | 4023 |
| fast-i-a60 | 0 | 0 | 0.9980 | 0.9992 | 0.9980 | 590.3 | 0.961 | 2840.8 | 3767 | 4899 |

### a10k: 1 x 10000 rows, runbook `7228cd10eb08`

How hard the queries of the checkpoints are: local intrinsic dimension 103.4 (from 100 neighbours), relative contrast 1.599 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1015 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6535 |
| d-a60 | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 3042.8 | 100.410 | 113521.8 | 3247 | 5201 |
| d-a0 | 0 | 0 | 0.9980 | 0.9991 | 1.0000 | 5326.5 | 2.677 | 3131.0 | 4399 | 5677 |
| i-a60 | 0 | 0 | 0.9990 | 0.9997 | 1.0000 | 4053.9 | 2.600 | 3745.6 | 3592 | 5062 |
| fast-a60 | 0 | 0 | 0.9960 | 0.9987 | 1.0000 | 4658.2 | 3.847 | 4180.8 | 3913 | 5424 |
| fast-i-a60 | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 4465.5 | 2.445 | 3255.6 | 3763 | 4968 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a60 | 0.0000 | 0.0001 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a0 | 0.0000 | 0.0001 | 0.0000 | 0.9700 | 0.9000 | 0.9000 |
| p2000 | i-a60 | 0.0000 | 0.0004 | 0.0000 | 0.9700 | 0.9000 | 0.9000 |
| p2000 | fast-a60 | 0.0000 | 0.0003 | 0.0000 | 0.9900 | 0.9500 | 0.9000 |
| p2000 | fast-i-a60 | 0.0003 | 0.0007 | 0.0050 | 0.9600 | 0.8500 | 0.8000 |
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a60 | 0.0000 | 0.0005 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0003 | 0.0003 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | i-a60 | 0.0000 | 0.0004 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | fast-a60 | 0.0002 | 0.0003 | 0.0000 | 0.9200 | 0.9000 | 0.9000 |
| a10k | fast-i-a60 | 0.0002 | 0.0004 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
