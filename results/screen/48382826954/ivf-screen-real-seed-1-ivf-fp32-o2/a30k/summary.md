## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `4943e4c8a9b8`

How hard the queries of the checkpoints are: local intrinsic dimension 32.1 (from 100 neighbours), relative contrast 1.273 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o2-p1 \* | 0 | 3045 | 0.5350 | 0.5861 | 0.5930 | 773.5 | 0.000 | 10330.5 | 9463 | 9509 |
| ivf-fp32-o2-p2 \* | 0 | 3045 | 0.6730 | 0.7062 | 0.6950 | 922.7 | 0.000 | 10330.5 | 9463 | 9529 |
| ivf-fp32-o2-p4 \* | 0 | 3045 | 0.7760 | 0.7997 | 0.7870 | 1204.4 | 0.000 | 10330.5 | 9463 | 9489 |
| ivf-fp32-o2-p8 \* | 0 | 3045 | 0.8540 | 0.8735 | 0.8550 | 1743.5 | 0.000 | 10330.5 | 9463 | 9517 |
| ivf-fp32-o2-p16 \* | 0 | 3045 | 0.9080 | 0.9230 | 0.9090 | 2794.7 | 0.000 | 10330.5 | 9463 | 9510 |
| ivf-fp32-o2-p32 \* | 0 | 3045 | 0.9370 | 0.9563 | 0.9510 | 4801.8 | 0.000 | 10330.5 | 9463 | 9480 |
| ivf-fp32-o2-p64 \* | 0 | 3045 | 0.9680 | 0.9789 | 0.9750 | 8706.7 | 0.000 | 10330.5 | 9463 | 9500 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-fp32-o2-p1 | 0.0000 | 0.0000 | 0.8300 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o2-p2 | 0.0000 | 0.0000 | 0.7000 | 0.1000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o2-p4 | 0.0000 | 0.0000 | 0.5600 | 0.2200 | 0.1000 | 0.1000 |
| a30k | ivf-fp32-o2-p8 | 0.0000 | 0.0000 | 0.4100 | 0.3400 | 0.2000 | 0.2000 |
| a30k | ivf-fp32-o2-p16 | 0.0000 | 0.0000 | 0.2600 | 0.4200 | 0.3000 | 0.3000 |
| a30k | ivf-fp32-o2-p32 | 0.0000 | 0.0000 | 0.1500 | 0.5600 | 0.3000 | 0.3000 |
| a30k | ivf-fp32-o2-p64 | 0.0000 | 0.0000 | 0.0900 | 0.7200 | 0.4000 | 0.4000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
