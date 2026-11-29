## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=4b104832d475db44440475add5eb6733887a9b98, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `c53613699565`

How hard the queries of the checkpoints are: local intrinsic dimension 68.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1567.3 | 1.368 | 1379.5 | 6568 | 6661 |
| tier-split | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1567.3 | 1.368 | 1379.5 | 6568 | 6620 |
| tier-shared | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1567.3 | 1.368 | 1379.5 | 6568 | 6617 |
| tier-split-ef200 | 0 | 0 | 0.9995 | 1.0000 | 1.0000 | 1722.6 | 1.368 | 1379.5 | 6568 | 6617 |
| tier-shared-ef200 | 0 | 0 | 0.9995 | 1.0000 | 1.0000 | 1722.6 | 1.368 | 1379.5 | 6568 | 6630 |
| graph-a10 \* | 0 | 1027 | 0.9980 | 0.9994 | 1.0000 | 448.6 | 1.000 | 2863.4 | 5008 | 5021 |

### a10k: 1 x 10000 rows, runbook `ce69cfeb0887`

How hard the queries of the checkpoints are: local intrinsic dimension 102.7 (from 100 neighbours), relative contrast 1.595 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 5313.4 | 2.670 | 3152.5 | 4408 | 6090 |
| tier-split | 0 | 0 | 0.8580 | 0.8856 | 0.8670 | 3029.4 | 2.670 | 3152.5 | 4408 | 6100 |
| tier-shared | 0 | 0 | 0.9390 | 0.9797 | 0.9760 | 3168.5 | 2.670 | 3152.5 | 4408 | 6101 |
| tier-split-ef200 | 0 | 0 | 0.9520 | 0.9647 | 0.9600 | 3744.9 | 2.670 | 3152.5 | 4408 | 6100 |
| tier-shared-ef200 | 0 | 0 | 0.9890 | 0.9971 | 0.9950 | 3430.8 | 2.670 | 3152.5 | 4408 | 6100 |
| graph-a10 \* | 0 | 1030 | 0.9400 | 0.9741 | 0.9560 | 1228.9 | 1.000 | 5214.7 | 4066 | 4070 |

### a100k: 1 x 100000 rows, runbook `4efc3c5981db`

How hard the queries of the checkpoints are: local intrinsic dimension 137.0 (from 100 neighbours), relative contrast 1.622 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 0.8920 | 0.9158 | 0.9370 | 12876.8 | 4.746 | 17754.4 | 3864 | 4216 |
| tier-split | 0 | 0 | 0.5320 | 0.5772 | 0.5900 | 5324.5 | 4.746 | 17754.4 | 3864 | 4216 |
| tier-shared | 0 | 0 | 0.6200 | 0.7228 | 0.7180 | 6244.4 | 4.746 | 17754.4 | 3864 | 4215 |
| tier-split-ef200 | 0 | 0 | 0.6950 | 0.7236 | 0.7310 | 7121.2 | 4.746 | 17754.4 | 3864 | 4215 |
| tier-shared-ef200 | 0 | 0 | 0.7390 | 0.8501 | 0.8580 | 7949.5 | 4.746 | 17754.4 | 3864 | 4215 |
| graph-a10 \* | 0 | 10094 | 0.6260 | 0.7116 | 0.7210 | 2538.6 | 1.000 | 9794.2 | 4004 | 4017 |

No failure.
