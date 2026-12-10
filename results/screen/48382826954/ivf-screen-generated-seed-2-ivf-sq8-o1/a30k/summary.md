## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `31c54255ec09`

How hard the queries of the checkpoints are: local intrinsic dimension 120.5 (from 100 neighbours), relative contrast 1.607 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-sq8-o1-p1 \* | 0 | 3076 | 0.0780 | 0.0937 | 0.0970 | 970.8 | 0.000 | 37551.7 | 7113 | 7121 |
| ivf-sq8-o1-p2 \* | 0 | 3076 | 0.1420 | 0.1647 | 0.1710 | 1223.5 | 0.000 | 37551.7 | 7113 | 7147 |
| ivf-sq8-o1-p4 \* | 0 | 3076 | 0.2560 | 0.2944 | 0.3100 | 1698.6 | 0.000 | 37551.7 | 7113 | 7134 |
| ivf-sq8-o1-p8 \* | 0 | 3076 | 0.4450 | 0.4926 | 0.5480 | 2513.3 | 0.000 | 37551.7 | 7113 | 7124 |
| ivf-sq8-o1-p16 \* | 0 | 3076 | 0.6650 | 0.7305 | 0.8000 | 3652.2 | 0.000 | 37551.7 | 7113 | 7161 |
| ivf-sq8-o1-p32 \* | 0 | 3076 | 0.8680 | 0.9134 | 0.9550 | 4693.9 | 0.000 | 37551.7 | 7113 | 7144 |
| ivf-sq8-o1-p64 \* | 0 | 3076 | 0.9690 | 0.9877 | 0.9970 | 5316.2 | 0.000 | 37551.7 | 7113 | 7141 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-sq8-o1-p1 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o1-p2 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o1-p4 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o1-p8 | 0.0000 | 0.0000 | 1.0000 | 0.0800 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o1-p16 | 0.0000 | 0.0000 | 0.8500 | 0.2600 | 0.1000 | 0.1000 |
| a30k | ivf-sq8-o1-p32 | 0.0000 | 0.0000 | 0.3800 | 0.5600 | 0.4000 | 0.4000 |
| a30k | ivf-sq8-o1-p64 | 0.0000 | 0.0000 | 0.0600 | 0.7800 | 0.7000 | 0.7000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
