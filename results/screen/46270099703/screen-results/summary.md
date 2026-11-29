## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=bd61d0c85c259cd14c0f6cc083ec78309a45c08e, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `4a95eaa58908`

How hard the queries of the checkpoints are: local intrinsic dimension 102.5 (from 100 neighbours), relative contrast 1.598 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| rebuild \* | 0 | 5053 | 0.9400 | 0.9800 | 0.9730 | 1115.9 | 1.000 | 2427.4 | 3374 | 9981 |
| graph-a10 \* | 0 | 5053 | 0.9400 | 0.9750 | 0.9720 | 1214.2 | 1.000 | 6843.1 | 4065 | 4068 |
| graph-a10-low \* | 0 | 5053 | 0.9400 | 0.9738 | 0.9710 | 1220.8 | 1.000 | 7230.1 | 4065 | 4069 |
| graph-a10-fallen \* | 0 | 5053 | 0.9400 | 0.9742 | 0.9720 | 1214.8 | 1.000 | 6698.6 | 4065 | 4068 |
| graph-a11 \* | 0 | 5053 | 0.9380 | 0.9788 | 0.9770 | 1272.2 | 1.000 | 16199.3 | 4070 | 4074 |
| graph-a12 \* | 0 | 5053 | 0.9400 | 0.9769 | 0.9780 | 1264.9 | 1.000 | 16972.3 | 4070 | 4074 |
| graph-a12-low \* | 0 | 5053 | 0.9400 | 0.9769 | 0.9780 | 1264.6 | 1.000 | 17048.9 | 4070 | 4074 |
| graph-a12-fallen \* | 0 | 5053 | 0.9400 | 0.9769 | 0.9780 | 1264.9 | 1.000 | 16972.7 | 4070 | 4074 |

No failure.
