## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 64. commit=d84f2c62c56345ab92444670e31061c8ed068567, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### a10k: 1 x 10000 rows, runbook `067481ff7b71`

How hard the queries of the checkpoints are: local intrinsic dimension 24.3 (from 100 neighbours), relative contrast 1.868 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1023 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6532 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 6756.1 | 2.612 | 3190.5 | 4459 | 5576 |
| graph-a10 \* | 0 | 1023 | 0.9980 | 1.0000 | 939.7 | 1.000 | 4082.7 | 4072 | 4090 |

No failure.
