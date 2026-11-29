## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 32. commit=d84f2c62c56345ab92444670e31061c8ed068567, jdk=25.0.5+8-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### a10k: 1 x 10000 rows, runbook `cb72b15ae453`

How hard the queries of the checkpoints are: local intrinsic dimension 16.5 (from 100 neighbours), relative contrast 2.036 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1032 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6532 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 6646.7 | 2.630 | 2950.5 | 4394 | 6136 |
| graph-a10 \* | 0 | 1032 | 0.9990 | 1.0000 | 920.6 | 1.000 | 3759.7 | 4070 | 4073 |

No failure.
