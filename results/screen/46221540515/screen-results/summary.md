## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=5f1855decde343df961cac4b07ee6002efa2b842, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p20: 50 x 20 rows, runbook `abfdbecc3c66`

How hard the queries of the checkpoints are: local intrinsic dimension 9.6 (from 19 neighbours), relative contrast 0.935 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33700 | 38496 |
| tier-reopen | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 13903 | 19188 |
| tier-mapped | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 13903 | 18882 |
| tier-sq8 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 13903 | 18882 |
| tier-sq8-mapped | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 13903 | 18882 |

### p200: 20 x 200 rows, runbook `e168bb5f39f1`

How hard the queries of the checkpoints are: local intrinsic dimension 7.4 (from 100 neighbours), relative contrast 1.517 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18088 | 18638 |
| tier-reopen | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 10164 | 10728 |
| tier-mapped | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 10164 | 10858 |
| tier-sq8 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 10164 | 10685 |
| tier-sq8-mapped | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 10164 | 10798 |

### p2000: 5 x 2000 rows, runbook `2f7b3f4b7d37`

How hard the queries of the checkpoints are: local intrinsic dimension 67.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1570.2 | 1.366 | 1390.0 | 6581 | 6627 |
| tier-reopen | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1570.2 | 1.366 | 1390.0 | 6572 | 6618 |
| tier-mapped | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1570.2 | 1.366 | 1390.0 | 5078 | 5150 |
| tier-sq8 | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1663.1 | 1.366 | 1390.0 | 6952 | 7040 |
| tier-sq8-mapped | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1663.1 | 1.366 | 1390.0 | 5457 | 5511 |

### a10k: 1 x 10000 rows, runbook `b7d8e175160c`

How hard the queries of the checkpoints are: local intrinsic dimension 103.9 (from 100 neighbours), relative contrast 1.592 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 5472.9 | 2.669 | 3153.2 | 4415 | 6081 |
| tier-reopen | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 5472.9 | 2.669 | 3153.2 | 4415 | 6092 |
| tier-mapped | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 5472.9 | 2.669 | 3153.2 | 1083 | 1085 |
| tier-sq8 | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 6163.6 | 2.669 | 3153.2 | 5261 | 6938 |
| tier-sq8-mapped | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 6163.6 | 2.669 | 3153.2 | 1929 | 1931 |

No failure.
