## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=7ab31fd6397c48a94702dd81758528377a8ea2cc, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### a10k: 1 x 10000 rows, runbook `fe44f195f0e6`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| graph-a10 \* | 0 | 5118 | 0.9530 | 0.9772 | 0.9800 | 1216.6 | 1.000 | 7093.7 | 4065 | 4061 |
| graph-a12 \* | 0 | 5118 | 0.8440 | 0.9313 | 0.9210 | 1009.5 | 1.000 | 12861.7 | 4069 | 4073 |
| rebuild \* | 0 | 5118 | 0.9530 | 0.9799 | 0.9850 | 1110.3 | 1.000 | 2411.4 | 3374 | 9983 |
| tier-m1 | 0 | 0 | 0.9530 | 0.9869 | 0.9870 | 2159.3 | 5.627 | 12499.3 | 3764 | 4072 |
| tier-m1-insert | 0 | 0 | 0.9520 | 0.9836 | 0.9860 | 2101.5 | 1.915 | 8189.3 | 3794 | 4102 |

No failure.
