## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `86c20fb05b95`

How hard the queries of the checkpoints are: local intrinsic dimension 120.7 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o2-p1 \* | 0 | 3048 | 0.1540 | 0.1812 | 0.1690 | 1338.6 | 0.000 | 19776.1 | 10129 | 10751 |
| ivf-fp32-o2-p2 \* | 0 | 3048 | 0.2850 | 0.3208 | 0.3240 | 1995.6 | 0.000 | 19776.1 | 10129 | 10733 |
| ivf-fp32-o2-p4 \* | 0 | 3048 | 0.4960 | 0.5375 | 0.5330 | 3155.6 | 0.000 | 19776.1 | 10129 | 10735 |
| ivf-fp32-o2-p8 \* | 0 | 3048 | 0.7050 | 0.7741 | 0.8030 | 5010.4 | 0.000 | 19776.1 | 10129 | 10715 |
| ivf-fp32-o2-p16 \* | 0 | 3048 | 0.9140 | 0.9420 | 0.9550 | 7234.5 | 0.000 | 19776.1 | 10129 | 10723 |
| ivf-fp32-o2-p32 \* | 0 | 3048 | 0.9920 | 0.9962 | 0.9980 | 9050.7 | 0.000 | 19776.1 | 10129 | 10735 |
| ivf-fp32-o2-p64 \* | 0 | 3048 | 1.0000 | 1.0000 | 1.0000 | 10038.4 | 0.000 | 19776.1 | 10129 | 10746 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-fp32-o2-p1 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o2-p2 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o2-p4 | 0.0000 | 0.0000 | 0.9700 | 0.1000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o2-p8 | 0.0000 | 0.0000 | 0.8000 | 0.2800 | 0.2000 | 0.2000 |
| a30k | ivf-fp32-o2-p16 | 0.0000 | 0.0000 | 0.2400 | 0.6200 | 0.5000 | 0.5000 |
| a30k | ivf-fp32-o2-p32 | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a30k | ivf-fp32-o2-p64 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
