## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=c3b638c7b1eafe72b17473707748ea6da9ab333a, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `4a95eaa58908`

How hard the queries of the checkpoints are: local intrinsic dimension 102.5 (from 100 neighbours), relative contrast 1.598 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| graph-a10 \* | 0 | 5053 | 0.9400 | 0.9750 | 0.9720 | 1214.2 | 1.000 | 6843.1 | 4065 | 4131 |
| graph-a10-tree \* | 0 | 5053 | 0.9390 | 0.9738 | 0.9710 | 1216.6 | 1.000 | 5904.6 | 4070 | 4073 |
| rebuild \* | 0 | 5053 | 0.9400 | 0.9800 | 0.9730 | 1115.9 | 1.000 | 2427.4 | 3374 | 9984 |
| tier-m1 | 0 | 0 | 0.9400 | 0.9865 | 0.9710 | 2121.5 | 5.626 | 12533.7 | 3652 | 3956 |
| tier-m1-insert | 0 | 0 | 0.9390 | 0.9824 | 0.9760 | 2060.9 | 1.918 | 8798.8 | 3682 | 3985 |
| tier-m1-insert-tree | 0 | 0 | 0.9390 | 0.9829 | 0.9770 | 2062.5 | 1.918 | 6934.0 | 3682 | 3985 |

No failure.
