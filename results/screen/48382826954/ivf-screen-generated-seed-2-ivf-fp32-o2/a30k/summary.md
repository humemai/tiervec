## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `31c54255ec09`

How hard the queries of the checkpoints are: local intrinsic dimension 120.5 (from 100 neighbours), relative contrast 1.607 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o2-p1 \* | 0 | 3076 | 0.1380 | 0.1778 | 0.1740 | 1281.1 | 0.000 | 36822.3 | 9721 | 10448 |
| ivf-fp32-o2-p2 \* | 0 | 3076 | 0.2720 | 0.3234 | 0.3250 | 1907.2 | 0.000 | 36822.3 | 9721 | 10452 |
| ivf-fp32-o2-p4 \* | 0 | 3076 | 0.4540 | 0.5307 | 0.5390 | 3015.5 | 0.000 | 36822.3 | 9721 | 10477 |
| ivf-fp32-o2-p8 \* | 0 | 3076 | 0.7000 | 0.7622 | 0.7760 | 4828.0 | 0.000 | 36822.3 | 9721 | 10454 |
| ivf-fp32-o2-p16 \* | 0 | 3076 | 0.9070 | 0.9360 | 0.9470 | 7126.0 | 0.000 | 36822.3 | 9721 | 10466 |
| ivf-fp32-o2-p32 \* | 0 | 3076 | 0.9890 | 0.9961 | 0.9970 | 8990.8 | 0.000 | 36822.3 | 9721 | 10441 |
| ivf-fp32-o2-p64 \* | 0 | 3076 | 0.9990 | 0.9999 | 1.0000 | 10386.1 | 0.000 | 36822.3 | 9721 | 10436 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-fp32-o2-p1 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o2-p2 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o2-p4 | 0.0000 | 0.0000 | 0.9700 | 0.0800 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o2-p8 | 0.0000 | 0.0000 | 0.7600 | 0.3200 | 0.1000 | 0.1000 |
| a30k | ivf-fp32-o2-p16 | 0.0000 | 0.0000 | 0.2700 | 0.5800 | 0.4000 | 0.4000 |
| a30k | ivf-fp32-o2-p32 | 0.0000 | 0.0000 | 0.0200 | 0.8600 | 0.8000 | 0.8000 |
| a30k | ivf-fp32-o2-p64 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
