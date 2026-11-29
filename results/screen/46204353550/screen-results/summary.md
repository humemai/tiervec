## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=4b104832d475db44440475add5eb6733887a9b98, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `2f7b3f4b7d37`

How hard the queries of the checkpoints are: local intrinsic dimension 67.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1570.2 | 1.366 | 1390.0 | 6581 | 6681 |
| tier-split | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1570.2 | 1.366 | 1390.0 | 6581 | 6682 |
| tier-shared | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1570.2 | 1.366 | 1390.0 | 6581 | 6659 |
| tier-split-ef200 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1729.6 | 1.366 | 1390.0 | 6581 | 6629 |
| tier-shared-ef200 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1729.6 | 1.366 | 1390.0 | 6581 | 6675 |
| graph-a10 \* | 0 | 1086 | 0.9980 | 0.9997 | 0.9995 | 444.8 | 1.000 | 2858.8 | 5008 | 5021 |

### a10k: 1 x 10000 rows, runbook `b7d8e175160c`

How hard the queries of the checkpoints are: local intrinsic dimension 103.9 (from 100 neighbours), relative contrast 1.592 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 5472.9 | 2.669 | 3153.2 | 4415 | 6091 |
| tier-split | 0 | 0 | 0.8440 | 0.8864 | 0.8800 | 3063.9 | 2.669 | 3153.2 | 4415 | 6100 |
| tier-shared | 0 | 0 | 0.9240 | 0.9794 | 0.9850 | 3194.3 | 2.669 | 3153.2 | 4415 | 6100 |
| tier-split-ef200 | 0 | 0 | 0.9410 | 0.9630 | 0.9590 | 3801.6 | 2.669 | 3153.2 | 4415 | 6066 |
| tier-shared-ef200 | 0 | 0 | 0.9800 | 0.9967 | 0.9960 | 3458.7 | 2.669 | 3153.2 | 4415 | 6100 |
| graph-a10 \* | 0 | 986 | 0.9480 | 0.9733 | 0.9830 | 1231.0 | 1.000 | 5264.8 | 4067 | 4070 |

### a100k: 1 x 100000 rows, runbook `fd5665dff1b1`

How hard the queries of the checkpoints are: local intrinsic dimension 137.8 (from 100 neighbours), relative contrast 1.617 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 0.9200 | 0.9304 | 0.9330 | 12951.9 | 4.778 | 17632.2 | 3860 | 4211 |
| tier-split | 0 | 0 | 0.5510 | 0.5895 | 0.6170 | 5415.9 | 4.778 | 17632.2 | 3860 | 4214 |
| tier-shared | 0 | 0 | 0.6090 | 0.7326 | 0.7400 | 6230.4 | 4.778 | 17632.2 | 3860 | 4214 |
| tier-split-ef200 | 0 | 0 | 0.7140 | 0.7353 | 0.7380 | 7129.5 | 4.778 | 17632.2 | 3860 | 4214 |
| tier-shared-ef200 | 0 | 0 | 0.7630 | 0.8574 | 0.8630 | 7964.6 | 4.778 | 17632.2 | 3860 | 4215 |
| graph-a10 \* | 0 | 10096 | 0.5950 | 0.7182 | 0.7390 | 2531.0 | 1.000 | 9726.2 | 4003 | 4019 |

No failure.
