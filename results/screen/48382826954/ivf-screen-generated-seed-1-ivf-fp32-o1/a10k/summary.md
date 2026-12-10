## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `fe44f195f0e6`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o1-p1 \* | 0 | 5118 | 0.1200 | 0.1597 | 0.1640 | 548.1 | 0.000 | 22924.7 | 6369 | 6390 |
| ivf-fp32-o1-p2 \* | 0 | 5118 | 0.2260 | 0.2771 | 0.2950 | 685.6 | 0.000 | 22924.7 | 6369 | 6368 |
| ivf-fp32-o1-p4 \* | 0 | 5118 | 0.3700 | 0.4468 | 0.4590 | 901.8 | 0.000 | 22924.7 | 6369 | 6420 |
| ivf-fp32-o1-p8 \* | 0 | 5118 | 0.5790 | 0.6532 | 0.6550 | 1193.6 | 0.000 | 22924.7 | 6369 | 6368 |
| ivf-fp32-o1-p16 \* | 0 | 5118 | 0.7830 | 0.8398 | 0.8350 | 1492.2 | 0.000 | 22924.7 | 6369 | 6368 |
| ivf-fp32-o1-p32 \* | 0 | 5118 | 0.9500 | 0.9670 | 0.9720 | 1754.5 | 0.000 | 22924.7 | 6369 | 6368 |
| ivf-fp32-o1-p64 \* | 0 | 5118 | 1.0000 | 1.0000 | 1.0000 | 2565.7 | 0.000 | 22924.7 | 6369 | 6368 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | ivf-fp32-o1-p1 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p2 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p4 | 0.0000 | 0.0000 | 1.0000 | 0.0400 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p8 | 0.0000 | 0.0000 | 0.9600 | 0.1600 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p16 | 0.0000 | 0.0000 | 0.6200 | 0.3800 | 0.2000 | 0.2000 |
| a10k | ivf-fp32-o1-p32 | 0.0000 | 0.0000 | 0.1100 | 0.7400 | 0.6000 | 0.6000 |
| a10k | ivf-fp32-o1-p64 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
