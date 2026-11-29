## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=bd61d0c85c259cd14c0f6cc083ec78309a45c08e, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `fe44f195f0e6`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier-m1 | 0 | 0 | 0.9530 | 0.9869 | 0.9870 | 2159.3 | 5.627 | 12499.3 | 3764 | 4066 |
| tier-m1-insert | 0 | 0 | 0.9520 | 0.9836 | 0.9860 | 2101.5 | 1.915 | 8189.2 | 3794 | 4102 |
| tier-m1-insert-low | 0 | 0 | 0.9520 | 0.9839 | 0.9860 | 2113.0 | 1.915 | 8700.8 | 3795 | 4102 |
| tier-m1-insert-fallen | 0 | 0 | 0.9520 | 0.9836 | 0.9870 | 2101.7 | 1.915 | 8043.4 | 3794 | 4102 |
| tier-m1-insert-a12 | 0 | 0 | 0.9500 | 0.9844 | 0.9860 | 2141.2 | 1.915 | 20489.1 | 3798 | 4106 |
| tier-m1-insert-a12-low | 0 | 0 | 0.9500 | 0.9843 | 0.9860 | 2141.2 | 1.915 | 20575.4 | 3798 | 4106 |
| tier-m1-insert-a12-fallen | 0 | 0 | 0.9500 | 0.9843 | 0.9860 | 2141.2 | 1.915 | 20482.6 | 3798 | 4106 |

No failure.
