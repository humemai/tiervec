## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=7995dddea883acea7248ec5ff512bfb2a0e85bad, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### a10k: 1 x 10000 rows, runbook `ce69cfeb0887`

How hard the queries of the checkpoints are: local intrinsic dimension 102.7 (from 100 neighbours), relative contrast 1.595 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| graph-a10 \* | 0 | 1030 | 0.9400 | 0.9741 | 0.9560 | 1228.9 | 1.000 | 5214.7 | 4066 | 4061 |
| graph-a12 \* | 0 | 1030 | 0.9400 | 0.9771 | 0.9760 | 1269.1 | 1.000 | 13145.2 | 4072 | 4076 |

### p2000: 5 x 2000 rows, runbook `c53613699565`

How hard the queries of the checkpoints are: local intrinsic dimension 68.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| graph-a10 \* | 0 | 1027 | 0.9980 | 0.9994 | 1.0000 | 448.6 | 1.000 | 2863.4 | 5008 | 5021 |
| graph-a12 \* | 0 | 1027 | 0.9990 | 0.9999 | 1.0000 | 444.9 | 1.000 | 10340.2 | 5020 | 5033 |

No failure.
