## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 256. commit=d84f2c62c56345ab92444670e31061c8ed068567, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### a10k: 1 x 10000 rows, runbook `739ef6956258`

How hard the queries of the checkpoints are: local intrinsic dimension 47.2 (from 100 neighbours), relative contrast 1.710 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1047 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6532 |
| tier | 0 | 0 | 0.9980 | 0.9990 | 6293.6 | 2.608 | 3278.1 | 4453 | 5546 |
| graph-a10 \* | 0 | 1047 | 0.9870 | 1.0000 | 941.5 | 1.000 | 4223.3 | 4071 | 4075 |

No failure.
