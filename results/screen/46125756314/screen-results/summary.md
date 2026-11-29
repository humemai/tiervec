## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=7995dddea883acea7248ec5ff512bfb2a0e85bad, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### a10k: 1 x 10000 rows, runbook `b7d8e175160c`

How hard the queries of the checkpoints are: local intrinsic dimension 103.9 (from 100 neighbours), relative contrast 1.592 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| graph-a10 \* | 0 | 986 | 0.9480 | 0.9733 | 0.9830 | 1231.0 | 1.000 | 5264.8 | 4067 | 4059 |
| graph-a12 \* | 0 | 986 | 0.9480 | 0.9741 | 0.9830 | 1271.8 | 1.000 | 13238.5 | 4072 | 4076 |

### p2000: 5 x 2000 rows, runbook `2f7b3f4b7d37`

How hard the queries of the checkpoints are: local intrinsic dimension 67.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| graph-a10 \* | 0 | 1086 | 0.9980 | 0.9997 | 0.9995 | 444.8 | 1.000 | 2858.8 | 5008 | 4995 |
| graph-a12 \* | 0 | 1086 | 0.9995 | 0.9999 | 0.9995 | 440.3 | 1.000 | 10332.0 | 5020 | 5033 |

No failure.
