## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=9754ef8a79672a3fa3df8f826a6d39033cd40c1e, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### p20: 50 x 20 rows, runbook `c1b5a3ef9e63`

How hard the queries of the checkpoints are: local intrinsic dimension 9.7 (from 19 neighbours), relative contrast 0.937 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 175 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 30420 | 30549 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 38662 |
| tier-insert | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 39135 |
| tier-m1 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 38970 |
| tier-m1-insert | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 38763 |
| graph-a10 \* | 0 | 175 | 1.0000 | 1.0000 | 1.0000 | 22.9 | 1.000 | 78.3 | 158514 | 159528 |
| graph-a12 \* | 0 | 175 | 1.0000 | 1.0000 | 1.0000 | 22.9 | 1.000 | 142.5 | 158535 | 159549 |

### p200: 20 x 200 rows, runbook `f94906e76707`

How hard the queries of the checkpoints are: local intrinsic dimension 7.4 (from 100 neighbours), relative contrast 1.516 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 534 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 14871 | 14869 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18679 |
| tier-insert | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18595 |
| tier-m1 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18753 |
| tier-m1-insert | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18626 |
| graph-a10 \* | 0 | 534 | 1.0000 | 1.0000 | 1.0000 | 237.3 | 1.000 | 1595.4 | 16078 | 16182 |
| graph-a12 \* | 0 | 534 | 0.9640 | 0.9915 | 1.0000 | 220.9 | 1.000 | 5587.0 | 16091 | 16194 |

### p2000: 5 x 2000 rows, runbook `c53613699565`

How hard the queries of the checkpoints are: local intrinsic dimension 68.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1027 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6252 | 7300 |
| tier | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1567.3 | 1.368 | 1379.5 | 6563 | 6614 |
| tier-insert | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1567.3 | 1.368 | 1379.5 | 6563 | 6641 |
| tier-m1 | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1567.3 | 1.518 | 1572.5 | 6567 | 6676 |
| tier-m1-insert | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1567.3 | 1.368 | 1380.3 | 6567 | 6720 |
| graph-a10 \* | 0 | 1027 | 0.9980 | 0.9994 | 1.0000 | 448.6 | 1.000 | 2863.4 | 5008 | 5021 |
| graph-a12 \* | 0 | 1027 | 0.6340 | 0.7565 | 0.7945 | 379.5 | 1.000 | 8017.6 | 5019 | 5032 |

### a10k: 1 x 10000 rows, runbook `ce69cfeb0887`

How hard the queries of the checkpoints are: local intrinsic dimension 102.7 (from 100 neighbours), relative contrast 1.595 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1030 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6534 |
| tier | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 5313.4 | 2.670 | 3152.5 | 4413 | 6106 |
| tier-insert | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 5313.4 | 2.670 | 3152.5 | 4413 | 6106 |
| tier-m1 | 0 | 0 | 0.9400 | 0.9837 | 0.9840 | 2036.0 | 5.142 | 11705.5 | 4148 | 4444 |
| tier-m1-insert | 0 | 0 | 0.9390 | 0.9796 | 0.9690 | 1985.8 | 1.853 | 6188.8 | 4178 | 4473 |
| graph-a10 \* | 0 | 1030 | 0.9400 | 0.9741 | 0.9560 | 1228.9 | 1.000 | 5214.7 | 4066 | 4081 |
| graph-a12 \* | 0 | 1030 | 0.9340 | 0.9508 | 0.9580 | 1031.4 | 1.000 | 10662.9 | 4071 | 4076 |

No failure.
