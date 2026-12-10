## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `8be6237aa630`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.596 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o1-p1 \* | 0 | 5130 | 0.1240 | 0.1571 | 0.1500 | 543.2 | 0.000 | 20647.2 | 6555 | 6552 |
| ivf-fp32-o1-p2 \* | 0 | 5130 | 0.2070 | 0.2761 | 0.2720 | 674.0 | 0.000 | 20647.2 | 6555 | 6554 |
| ivf-fp32-o1-p4 \* | 0 | 5130 | 0.3250 | 0.4433 | 0.4660 | 884.8 | 0.000 | 20647.2 | 6555 | 6606 |
| ivf-fp32-o1-p8 \* | 0 | 5130 | 0.5140 | 0.6543 | 0.7220 | 1178.6 | 0.000 | 20647.2 | 6555 | 6554 |
| ivf-fp32-o1-p16 \* | 0 | 5130 | 0.7170 | 0.8451 | 0.8930 | 1481.9 | 0.000 | 20647.2 | 6555 | 6554 |
| ivf-fp32-o1-p32 \* | 0 | 5130 | 0.8980 | 0.9663 | 0.9810 | 1745.0 | 0.000 | 20647.2 | 6555 | 6554 |
| ivf-fp32-o1-p64 \* | 0 | 5130 | 0.9920 | 0.9997 | 1.0000 | 2600.7 | 0.000 | 20647.2 | 6555 | 6554 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | ivf-fp32-o1-p1 | 0.0000 | 0.0001 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p2 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p4 | 0.0000 | 0.0000 | 1.0000 | 0.0600 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p8 | 0.0000 | 0.0000 | 0.9900 | 0.2000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p16 | 0.0000 | 0.0000 | 0.8200 | 0.3800 | 0.3000 | 0.3000 |
| a10k | ivf-fp32-o1-p32 | 0.0000 | 0.0000 | 0.2800 | 0.6800 | 0.6000 | 0.6000 |
| a10k | ivf-fp32-o1-p64 | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
