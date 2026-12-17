## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=4c7520299999d110f9e69d530916ea516e9dd38c, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `73417a337c0f`

How hard the queries of the checkpoints are: local intrinsic dimension 66.8 (from 100 neighbours), relative contrast 1.575 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5374 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6351 | 7402 |
| df10 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1782.6 | 4.371 | 4083.2 | 3496 | 3502 |
| df20 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1802.4 | 2.215 | 2093.5 | 4027 | 4031 |
| df30 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1834.9 | 1.501 | 1451.8 | 4158 | 4200 |
| df50 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1929.9 | 0.932 | 950.8 | 4156 | 4206 |

### a10k: 1 x 10000 rows, runbook `8be6237aa630`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.596 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5130 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6565 |
| df10 | 0 | 0 | 0.9920 | 0.9977 | 0.9980 | 2299.4 | 13.287 | 29146.0 | 3536 | 3556 |
| df20 | 0 | 0 | 0.9920 | 0.9977 | 0.9980 | 2356.8 | 7.569 | 16594.9 | 3535 | 3567 |
| df30 | 0 | 0 | 0.9920 | 0.9977 | 0.9980 | 2356.8 | 5.624 | 12507.5 | 3535 | 3567 |
| df50 | 0 | 0 | 0.9920 | 0.9977 | 0.9980 | 2356.8 | 5.624 | 12507.5 | 3535 | 3576 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df10 | 0.0000 | 0.0001 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df20 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df30 | 0.0000 | 0.0001 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df50 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | df10 | 0.0002 | 0.0009 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a10k | df20 | 0.0002 | 0.0010 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a10k | df30 | 0.0002 | 0.0010 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a10k | df50 | 0.0002 | 0.0010 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
