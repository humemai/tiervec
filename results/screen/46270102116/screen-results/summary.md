## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=bd61d0c85c259cd14c0f6cc083ec78309a45c08e, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `4a95eaa58908`

How hard the queries of the checkpoints are: local intrinsic dimension 102.5 (from 100 neighbours), relative contrast 1.598 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier-m1 | 0 | 0 | 0.9400 | 0.9865 | 0.9710 | 2121.5 | 5.626 | 12533.7 | 3652 | 3922 |
| tier-m1-insert | 0 | 0 | 0.9390 | 0.9824 | 0.9760 | 2060.9 | 1.918 | 8798.8 | 3682 | 3985 |
| tier-m1-insert-low | 0 | 0 | 0.9390 | 0.9827 | 0.9750 | 2073.4 | 1.918 | 9047.5 | 3683 | 3955 |
| tier-m1-insert-fallen | 0 | 0 | 0.9390 | 0.9824 | 0.9760 | 2060.9 | 1.918 | 8782.1 | 3682 | 3972 |
| tier-m1-insert-a12 | 0 | 0 | 0.9400 | 0.9840 | 0.9790 | 2101.3 | 1.918 | 21237.0 | 3685 | 3989 |
| tier-m1-insert-a12-low | 0 | 0 | 0.9400 | 0.9840 | 0.9790 | 2101.3 | 1.918 | 21237.9 | 3685 | 3989 |
| tier-m1-insert-a12-fallen | 0 | 0 | 0.9400 | 0.9840 | 0.9790 | 2101.3 | 1.918 | 21237.3 | 3685 | 3989 |

No failure.
