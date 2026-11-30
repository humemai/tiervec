## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=8320a1a03048367ee984f2b2c521c3be83ed0752, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `fe44f195f0e6`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| graph-a10 \* | 0 | 5118 | 0.9530 | 0.9772 | 0.9800 | 1216.6 | 1.000 | 7093.7 | 4065 | 4113 |
| graph-a10-out \* | 0 | 5118 | 0.9540 | 0.9789 | 0.9850 | 1287.0 | 1.000 | 6131.9 | 4079 | 4082 |
| graph-a10-out1 \* | 0 | 5118 | 0.9540 | 0.9777 | 0.9830 | 1340.9 | 1.000 | 6275.4 | 4079 | 4082 |
| rebuild \* | 0 | 5118 | 0.9530 | 0.9799 | 0.9850 | 1110.3 | 1.000 | 2411.4 | 3374 | 9983 |

No failure.
