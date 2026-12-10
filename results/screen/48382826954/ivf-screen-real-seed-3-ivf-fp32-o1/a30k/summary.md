## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `ca779eae44b5`

How hard the queries of the checkpoints are: local intrinsic dimension 32.0 (from 100 neighbours), relative contrast 1.275 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o1-p1 \* | 0 | 3036 | 0.3830 | 0.4648 | 0.4490 | 703.8 | 0.000 | 4653.5 | 4966 | 4995 |
| ivf-fp32-o1-p2 \* | 0 | 3036 | 0.5130 | 0.5883 | 0.5560 | 769.2 | 0.000 | 4653.5 | 4966 | 4989 |
| ivf-fp32-o1-p4 \* | 0 | 3036 | 0.6280 | 0.6994 | 0.6780 | 896.9 | 0.000 | 4653.5 | 4966 | 5048 |
| ivf-fp32-o1-p8 \* | 0 | 3036 | 0.7470 | 0.7856 | 0.7570 | 1145.3 | 0.000 | 4653.5 | 4966 | 4989 |
| ivf-fp32-o1-p16 \* | 0 | 3036 | 0.8260 | 0.8564 | 0.8390 | 1623.4 | 0.000 | 4653.5 | 4966 | 4999 |
| ivf-fp32-o1-p32 \* | 0 | 3036 | 0.8900 | 0.9081 | 0.8960 | 2559.7 | 0.000 | 4653.5 | 4966 | 4991 |
| ivf-fp32-o1-p64 \* | 0 | 3036 | 0.9390 | 0.9493 | 0.9430 | 4380.6 | 0.000 | 4653.5 | 4966 | 4978 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-fp32-o1-p1 | 0.0000 | 0.0000 | 0.9100 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p2 | 0.0000 | 0.0000 | 0.8700 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p4 | 0.0000 | 0.0000 | 0.7900 | 0.0600 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p8 | 0.0000 | 0.0000 | 0.6300 | 0.1800 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p16 | 0.0000 | 0.0000 | 0.4700 | 0.2600 | 0.1000 | 0.1000 |
| a30k | ivf-fp32-o1-p32 | 0.0000 | 0.0000 | 0.3200 | 0.4800 | 0.2000 | 0.2000 |
| a30k | ivf-fp32-o1-p64 | 0.0000 | 0.0000 | 0.1900 | 0.5800 | 0.3000 | 0.3000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
