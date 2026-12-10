## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `6cb891b5a7ca`

How hard the queries of the checkpoints are: local intrinsic dimension 121.4 (from 100 neighbours), relative contrast 1.613 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-sq8-o1-p1 \* | 0 | 3048 | 0.0580 | 0.0978 | 0.0910 | 969.2 | 0.000 | 45477.2 | 6690 | 6757 |
| ivf-sq8-o1-p2 \* | 0 | 3048 | 0.1420 | 0.1712 | 0.1650 | 1191.4 | 0.000 | 45477.2 | 6690 | 6700 |
| ivf-sq8-o1-p4 \* | 0 | 3048 | 0.2340 | 0.2964 | 0.2680 | 1609.8 | 0.000 | 45477.2 | 6690 | 6721 |
| ivf-sq8-o1-p8 \* | 0 | 3048 | 0.4030 | 0.4857 | 0.4350 | 2338.8 | 0.000 | 45477.2 | 6690 | 6712 |
| ivf-sq8-o1-p16 \* | 0 | 3048 | 0.5930 | 0.7091 | 0.6680 | 3374.2 | 0.000 | 45477.2 | 6690 | 6770 |
| ivf-sq8-o1-p32 \* | 0 | 3048 | 0.8280 | 0.8959 | 0.8820 | 4447.5 | 0.000 | 45477.2 | 6690 | 6745 |
| ivf-sq8-o1-p64 \* | 0 | 3048 | 0.9650 | 0.9853 | 0.9860 | 5341.8 | 0.000 | 45477.2 | 6690 | 6719 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-sq8-o1-p1 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o1-p2 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o1-p4 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o1-p8 | 0.0000 | 0.0000 | 1.0000 | 0.0600 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o1-p16 | 0.0000 | 0.0000 | 0.9400 | 0.2800 | 0.2000 | 0.2000 |
| a30k | ivf-sq8-o1-p32 | 0.0000 | 0.0000 | 0.5000 | 0.4800 | 0.4000 | 0.4000 |
| a30k | ivf-sq8-o1-p64 | 0.0000 | 0.0000 | 0.0800 | 0.8000 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
