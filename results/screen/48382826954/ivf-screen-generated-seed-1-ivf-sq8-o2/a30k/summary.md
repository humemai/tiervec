## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `6cb891b5a7ca`

How hard the queries of the checkpoints are: local intrinsic dimension 121.4 (from 100 neighbours), relative contrast 1.613 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-sq8-o2-p1 \* | 0 | 3048 | 0.1500 | 0.1745 | 0.1900 | 1281.5 | 0.000 | 34941.9 | 11122 | 11275 |
| ivf-sq8-o2-p2 \* | 0 | 3048 | 0.2840 | 0.3119 | 0.3140 | 1853.8 | 0.000 | 34941.9 | 11122 | 11276 |
| ivf-sq8-o2-p4 \* | 0 | 3048 | 0.4600 | 0.5083 | 0.5140 | 2893.8 | 0.000 | 34941.9 | 11122 | 11284 |
| ivf-sq8-o2-p8 \* | 0 | 3048 | 0.6860 | 0.7494 | 0.7490 | 4615.6 | 0.000 | 34941.9 | 11122 | 11276 |
| ivf-sq8-o2-p16 \* | 0 | 3048 | 0.8950 | 0.9378 | 0.9370 | 6887.0 | 0.000 | 34941.9 | 11122 | 11281 |
| ivf-sq8-o2-p32 \* | 0 | 3048 | 0.9910 | 0.9961 | 0.9960 | 8837.5 | 0.000 | 34941.9 | 11122 | 11276 |
| ivf-sq8-o2-p64 \* | 0 | 3048 | 1.0000 | 1.0000 | 1.0000 | 10014.5 | 0.000 | 34941.9 | 11122 | 11327 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-sq8-o2-p1 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p2 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p4 | 0.0000 | 0.0000 | 0.9900 | 0.0400 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p8 | 0.0000 | 0.0000 | 0.8400 | 0.3200 | 0.1000 | 0.1000 |
| a30k | ivf-sq8-o2-p16 | 0.0000 | 0.0000 | 0.2700 | 0.6600 | 0.6000 | 0.6000 |
| a30k | ivf-sq8-o2-p32 | 0.0000 | 0.0000 | 0.0000 | 0.9000 | 0.9000 | 0.9000 |
| a30k | ivf-sq8-o2-p64 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
