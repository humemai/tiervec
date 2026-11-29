## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=4b104832d475db44440475add5eb6733887a9b98, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `cece128346b5`

How hard the queries of the checkpoints are: local intrinsic dimension 68.1 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1559.1 | 1.368 | 1388.6 | 6516 | 6566 |
| tier-split | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1559.1 | 1.368 | 1388.6 | 6516 | 6567 |
| tier-shared | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1559.1 | 1.368 | 1388.6 | 6516 | 6596 |
| tier-split-ef200 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1714.8 | 1.368 | 1388.6 | 6516 | 6576 |
| tier-shared-ef200 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1714.8 | 1.368 | 1388.6 | 6516 | 6650 |
| graph-a10 \* | 0 | 1045 | 0.9980 | 0.9994 | 0.9990 | 444.9 | 1.000 | 2864.7 | 5009 | 5022 |

### a10k: 1 x 10000 rows, runbook `7228cd10eb08`

How hard the queries of the checkpoints are: local intrinsic dimension 103.4 (from 100 neighbours), relative contrast 1.599 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 0.9980 | 0.9991 | 1.0000 | 5326.5 | 2.677 | 3131.0 | 4398 | 5669 |
| tier-split | 0 | 0 | 0.8540 | 0.8922 | 0.8910 | 3003.8 | 2.677 | 3131.0 | 4398 | 5654 |
| tier-shared | 0 | 0 | 0.9340 | 0.9823 | 0.9870 | 3147.2 | 2.677 | 3131.0 | 4398 | 5674 |
| tier-split-ef200 | 0 | 0 | 0.9480 | 0.9657 | 0.9640 | 3724.0 | 2.677 | 3131.0 | 4398 | 5701 |
| tier-shared-ef200 | 0 | 0 | 0.9830 | 0.9967 | 0.9980 | 3409.0 | 2.677 | 3131.0 | 4398 | 5674 |
| graph-a10 \* | 0 | 1015 | 0.9530 | 0.9747 | 0.9830 | 1218.4 | 1.000 | 5256.9 | 4067 | 4071 |

### a100k: 1 x 100000 rows, runbook `4f33b098394c`

How hard the queries of the checkpoints are: local intrinsic dimension 137.0 (from 100 neighbours), relative contrast 1.626 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 0.9060 | 0.9198 | 0.9170 | 12758.7 | 4.842 | 17719.3 | 3855 | 4206 |
| tier-split | 0 | 0 | 0.5400 | 0.5803 | 0.5900 | 5310.3 | 4.842 | 17719.3 | 3855 | 4210 |
| tier-shared | 0 | 0 | 0.5920 | 0.7246 | 0.7240 | 6185.2 | 4.842 | 17719.3 | 3855 | 4207 |
| tier-split-ef200 | 0 | 0 | 0.6950 | 0.7306 | 0.7280 | 7058.0 | 4.842 | 17719.3 | 3855 | 4211 |
| tier-shared-ef200 | 0 | 0 | 0.7350 | 0.8435 | 0.8480 | 7885.1 | 4.842 | 17719.3 | 3855 | 4210 |
| graph-a10 \* | 0 | 10137 | 0.5940 | 0.7089 | 0.6760 | 2526.5 | 1.000 | 9728.5 | 4004 | 4010 |

No failure.
