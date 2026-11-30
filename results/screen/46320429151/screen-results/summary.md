## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=8320a1a03048367ee984f2b2c521c3be83ed0752, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `4a95eaa58908`

How hard the queries of the checkpoints are: local intrinsic dimension 102.5 (from 100 neighbours), relative contrast 1.598 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| graph-a10 \* | 0 | 5053 | 0.9400 | 0.9750 | 0.9720 | 1214.2 | 1.000 | 6843.1 | 4065 | 4062 |
| graph-a10-out \* | 0 | 5053 | 0.9440 | 0.9773 | 0.9750 | 1285.1 | 1.000 | 6142.7 | 4078 | 4082 |
| graph-a10-out1 \* | 0 | 5053 | 0.9410 | 0.9759 | 0.9730 | 1338.0 | 1.000 | 6283.1 | 4078 | 4082 |
| rebuild \* | 0 | 5053 | 0.9400 | 0.9800 | 0.9730 | 1115.9 | 1.000 | 2427.4 | 3374 | 9984 |

No failure.
