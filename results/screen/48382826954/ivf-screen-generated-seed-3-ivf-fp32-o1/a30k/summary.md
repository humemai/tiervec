## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `86c20fb05b95`

How hard the queries of the checkpoints are: local intrinsic dimension 120.7 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o1-p1 \* | 0 | 3048 | 0.0720 | 0.0907 | 0.0920 | 927.6 | 0.000 | 35694.1 | 5896 | 5915 |
| ivf-fp32-o1-p2 \* | 0 | 3048 | 0.1450 | 0.1660 | 0.1650 | 1177.6 | 0.000 | 35694.1 | 5896 | 5917 |
| ivf-fp32-o1-p4 \* | 0 | 3048 | 0.2540 | 0.2887 | 0.2760 | 1638.0 | 0.000 | 35694.1 | 5896 | 5913 |
| ivf-fp32-o1-p8 \* | 0 | 3048 | 0.4160 | 0.4823 | 0.5070 | 2403.8 | 0.000 | 35694.1 | 5896 | 5904 |
| ivf-fp32-o1-p16 \* | 0 | 3048 | 0.6300 | 0.7104 | 0.7760 | 3451.2 | 0.000 | 35694.1 | 5896 | 5909 |
| ivf-fp32-o1-p32 \* | 0 | 3048 | 0.8420 | 0.9009 | 0.9420 | 4512.9 | 0.000 | 35694.1 | 5896 | 5916 |
| ivf-fp32-o1-p64 \* | 0 | 3048 | 0.9680 | 0.9849 | 0.9960 | 5346.6 | 0.000 | 35694.1 | 5896 | 5933 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-fp32-o1-p1 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p2 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p4 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p8 | 0.0000 | 0.0000 | 1.0000 | 0.0800 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p16 | 0.0000 | 0.0000 | 0.9000 | 0.2400 | 0.1000 | 0.1000 |
| a30k | ivf-fp32-o1-p32 | 0.0000 | 0.0000 | 0.4800 | 0.5000 | 0.4000 | 0.4000 |
| a30k | ivf-fp32-o1-p64 | 0.0000 | 0.0000 | 0.0400 | 0.7800 | 0.7000 | 0.7000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
