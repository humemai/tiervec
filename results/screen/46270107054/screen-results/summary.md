## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=bd61d0c85c259cd14c0f6cc083ec78309a45c08e, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `8be6237aa630`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.596 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier-m1 | 0 | 0 | 0.9480 | 0.9850 | 0.9830 | 2143.3 | 5.624 | 12507.5 | 3785 | 4074 |
| tier-m1-insert | 0 | 0 | 0.9480 | 0.9810 | 0.9800 | 2081.7 | 1.916 | 8201.0 | 3814 | 4106 |
| tier-m1-insert-low | 0 | 0 | 0.9480 | 0.9811 | 0.9800 | 2093.7 | 1.916 | 8856.5 | 3815 | 4107 |
| tier-m1-insert-fallen | 0 | 0 | 0.9480 | 0.9810 | 0.9800 | 2081.7 | 1.916 | 8200.6 | 3814 | 4106 |
| tier-m1-insert-a12 | 0 | 0 | 0.9480 | 0.9817 | 0.9810 | 2122.0 | 1.916 | 21138.7 | 3818 | 4109 |
| tier-m1-insert-a12-low | 0 | 0 | 0.9480 | 0.9817 | 0.9810 | 2122.0 | 1.916 | 21139.1 | 3818 | 4109 |
| tier-m1-insert-a12-fallen | 0 | 0 | 0.9480 | 0.9817 | 0.9810 | 2122.0 | 1.916 | 21138.7 | 3818 | 4109 |

No failure.
