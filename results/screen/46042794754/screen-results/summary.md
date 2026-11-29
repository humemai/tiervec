## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 128. commit=d84f2c62c56345ab92444670e31061c8ed068567, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### a10k: 1 x 10000 rows, runbook `3b8f38327351`

How hard the queries of the checkpoints are: local intrinsic dimension 34.6 (from 100 neighbours), relative contrast 1.766 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1012 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6532 |
| tier | 0 | 0 | 0.9990 | 0.9990 | 6588.1 | 2.623 | 3260.2 | 4468 | 5591 |
| graph-a10 \* | 0 | 1012 | 0.9960 | 0.9990 | 938.6 | 1.000 | 4188.1 | 4072 | 4066 |

No failure.
