## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=d84f2c62c56345ab92444670e31061c8ed068567, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### a10k: 1 x 10000 rows, runbook `58beca5036fa`

How hard the queries of the checkpoints are: local intrinsic dimension 91.3 (from 100 neighbours), relative contrast 1.631 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1016 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6532 |
| tier | 0 | 0 | 0.9970 | 0.9990 | 5626.5 | 2.628 | 3131.8 | 4350 | 5441 |
| graph-a10 \* | 0 | 1016 | 0.9850 | 0.9930 | 889.8 | 1.000 | 3834.2 | 4068 | 4072 |

No failure.
