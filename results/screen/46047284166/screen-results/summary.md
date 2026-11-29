## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=9754ef8a79672a3fa3df8f826a6d39033cd40c1e, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### p20: 50 x 20 rows, runbook `abfdbecc3c66`

How hard the queries of the checkpoints are: local intrinsic dimension 9.6 (from 19 neighbours), relative contrast 0.935 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 152 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 30420 | 30374 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 38698 |
| tier-insert | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 39340 |
| tier-m1 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 38986 |
| tier-m1-insert | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 38774 |
| graph-a10 \* | 0 | 152 | 1.0000 | 1.0000 | 1.0000 | 23.0 | 1.000 | 79.0 | 158514 | 159595 |
| graph-a12 \* | 0 | 152 | 1.0000 | 1.0000 | 1.0000 | 23.1 | 1.000 | 144.2 | 158534 | 159548 |

### p200: 20 x 200 rows, runbook `e168bb5f39f1`

How hard the queries of the checkpoints are: local intrinsic dimension 7.4 (from 100 neighbours), relative contrast 1.517 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 582 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 14871 | 14871 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18591 |
| tier-insert | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18709 |
| tier-m1 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18610 |
| tier-m1-insert | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18641 |
| graph-a10 \* | 0 | 582 | 1.0000 | 1.0000 | 1.0000 | 238.0 | 1.000 | 1611.8 | 16079 | 16183 |
| graph-a12 \* | 0 | 582 | 0.9800 | 0.9967 | 1.0000 | 221.7 | 1.000 | 5521.2 | 16089 | 16193 |

### p2000: 5 x 2000 rows, runbook `2f7b3f4b7d37`

How hard the queries of the checkpoints are: local intrinsic dimension 67.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1086 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6252 | 7339 |
| tier | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1570.2 | 1.366 | 1390.0 | 6576 | 6611 |
| tier-insert | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1570.2 | 1.366 | 1390.0 | 6576 | 6637 |
| tier-m1 | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1570.2 | 1.516 | 1584.2 | 6576 | 6659 |
| tier-m1-insert | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1570.2 | 1.366 | 1390.1 | 6576 | 6627 |
| graph-a10 \* | 0 | 1086 | 0.9980 | 0.9997 | 0.9995 | 444.8 | 1.000 | 2858.8 | 5008 | 5021 |
| graph-a12 \* | 0 | 1086 | 0.6885 | 0.7653 | 0.7500 | 374.6 | 1.000 | 7959.0 | 5018 | 5031 |

### a10k: 1 x 10000 rows, runbook `b7d8e175160c`

How hard the queries of the checkpoints are: local intrinsic dimension 103.9 (from 100 neighbours), relative contrast 1.592 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 986 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6534 |
| tier | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 5472.9 | 2.669 | 3153.2 | 4420 | 6107 |
| tier-insert | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 5472.9 | 2.669 | 3153.2 | 4420 | 6107 |
| tier-m1 | 0 | 0 | 0.9480 | 0.9821 | 0.9900 | 2075.1 | 5.138 | 11877.6 | 4152 | 4448 |
| tier-m1-insert | 0 | 0 | 0.9480 | 0.9788 | 0.9840 | 2026.8 | 1.853 | 6215.5 | 4181 | 4477 |
| graph-a10 \* | 0 | 986 | 0.9480 | 0.9733 | 0.9830 | 1231.0 | 1.000 | 5264.8 | 4067 | 4070 |
| graph-a12 \* | 0 | 986 | 0.8130 | 0.9140 | 0.9550 | 1009.9 | 1.000 | 11149.0 | 4070 | 4074 |

No failure.
