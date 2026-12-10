## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `ca779eae44b5`

How hard the queries of the checkpoints are: local intrinsic dimension 32.0 (from 100 neighbours), relative contrast 1.275 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o2-p1 \* | 0 | 3036 | 0.4500 | 0.5513 | 0.5490 | 625.0 | 0.000 | 635.5 | 9852 | 10478 |
| ivf-fp32-o2-p2 \* | 0 | 3036 | 0.6110 | 0.6700 | 0.6600 | 897.8 | 0.000 | 635.5 | 9852 | 10477 |
| ivf-fp32-o2-p4 \* | 0 | 3036 | 0.7320 | 0.7765 | 0.7710 | 1432.3 | 0.000 | 635.5 | 9852 | 10503 |
| ivf-fp32-o2-p8 \* | 0 | 3036 | 0.8350 | 0.8578 | 0.8540 | 2469.7 | 0.000 | 635.5 | 9852 | 10489 |
| ivf-fp32-o2-p16 \* | 0 | 3036 | 0.8950 | 0.9206 | 0.9120 | 4503.1 | 0.000 | 635.5 | 9852 | 10488 |
| ivf-fp32-o2-p32 \* | 0 | 3036 | 0.9530 | 0.9613 | 0.9530 | 8385.2 | 0.000 | 635.5 | 9852 | 10487 |
| ivf-fp32-o2-p64 \* | 0 | 3036 | 0.9760 | 0.9851 | 0.9760 | 15703.9 | 0.000 | 635.5 | 9852 | 10487 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-fp32-o2-p1 | 0.0000 | 0.0000 | 0.8500 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o2-p2 | 0.0000 | 0.0000 | 0.7200 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o2-p4 | 0.0000 | 0.0000 | 0.6200 | 0.1600 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o2-p8 | 0.0000 | 0.0000 | 0.4500 | 0.2800 | 0.1000 | 0.1000 |
| a30k | ivf-fp32-o2-p16 | 0.0000 | 0.0000 | 0.3100 | 0.4800 | 0.1000 | 0.1000 |
| a30k | ivf-fp32-o2-p32 | 0.0000 | 0.0000 | 0.1200 | 0.6800 | 0.5000 | 0.5000 |
| a30k | ivf-fp32-o2-p64 | 0.0000 | 0.0000 | 0.0400 | 0.8000 | 0.6000 | 0.6000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
