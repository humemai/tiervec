## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `c3a665c7b4fe`

How hard the queries of the checkpoints are: local intrinsic dimension 34.4 (from 100 neighbours), relative contrast 1.214 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o1-p1 \* | 0 | 5086 | 0.3520 | 0.3968 | 0.3520 | 437.7 | 0.000 | 1705.1 | 5632 | 5610 |
| ivf-fp32-o1-p2 \* | 0 | 5086 | 0.4870 | 0.5271 | 0.4930 | 471.0 | 0.000 | 1705.1 | 5632 | 5631 |
| ivf-fp32-o1-p4 \* | 0 | 5086 | 0.5980 | 0.6500 | 0.6220 | 536.5 | 0.000 | 1705.1 | 5632 | 5707 |
| ivf-fp32-o1-p8 \* | 0 | 5086 | 0.7040 | 0.7513 | 0.7390 | 662.4 | 0.000 | 1705.1 | 5632 | 5631 |
| ivf-fp32-o1-p16 \* | 0 | 5086 | 0.8180 | 0.8388 | 0.8420 | 904.6 | 0.000 | 1705.1 | 5632 | 5663 |
| ivf-fp32-o1-p32 \* | 0 | 5086 | 0.8830 | 0.9041 | 0.9070 | 1381.3 | 0.000 | 1705.1 | 5632 | 5661 |
| ivf-fp32-o1-p64 \* | 0 | 5086 | 0.9360 | 0.9489 | 0.9490 | 2301.0 | 0.000 | 1705.1 | 5632 | 5631 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | ivf-fp32-o1-p1 | 0.0000 | 0.0000 | 0.9700 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p2 | 0.0000 | 0.0000 | 0.9300 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p4 | 0.0000 | 0.0000 | 0.7800 | 0.0600 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p8 | 0.0000 | 0.0000 | 0.6600 | 0.1400 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p16 | 0.0000 | 0.0000 | 0.4800 | 0.3000 | 0.1000 | 0.1000 |
| a10k | ivf-fp32-o1-p32 | 0.0000 | 0.0000 | 0.3100 | 0.4000 | 0.1000 | 0.1000 |
| a10k | ivf-fp32-o1-p64 | 0.0000 | 0.0000 | 0.1600 | 0.5400 | 0.4000 | 0.4000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
