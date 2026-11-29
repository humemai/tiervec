## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=bd61d0c85c259cd14c0f6cc083ec78309a45c08e, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `fe44f195f0e6`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| rebuild \* | 0 | 5118 | 0.9530 | 0.9799 | 0.9850 | 1110.3 | 1.000 | 2411.4 | 3374 | 9981 |
| graph-a10 \* | 0 | 5118 | 0.9530 | 0.9772 | 0.9800 | 1216.6 | 1.000 | 7093.7 | 4065 | 4069 |
| graph-a10-low \* | 0 | 5118 | 0.9530 | 0.9771 | 0.9800 | 1223.4 | 1.000 | 7381.1 | 4066 | 4069 |
| graph-a10-fallen \* | 0 | 5118 | 0.9530 | 0.9772 | 0.9800 | 1216.6 | 1.000 | 7096.2 | 4065 | 4069 |
| graph-a11 \* | 0 | 5118 | 0.9500 | 0.9790 | 0.9830 | 1275.3 | 1.000 | 15692.5 | 4071 | 4075 |
| graph-a12 \* | 0 | 5118 | 0.9500 | 0.9783 | 0.9800 | 1266.1 | 1.000 | 17448.8 | 4071 | 4075 |
| graph-a12-low \* | 0 | 5118 | 0.9500 | 0.9783 | 0.9800 | 1266.2 | 1.000 | 17395.8 | 4071 | 4075 |
| graph-a12-fallen \* | 0 | 5118 | 0.9500 | 0.9783 | 0.9800 | 1266.1 | 1.000 | 17448.8 | 4071 | 4075 |

No failure.
