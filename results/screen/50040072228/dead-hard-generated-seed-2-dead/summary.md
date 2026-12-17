## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=4c7520299999d110f9e69d530916ea516e9dd38c, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `244fa85eee63`

How hard the queries of the checkpoints are: local intrinsic dimension 67.0 (from 100 neighbours), relative contrast 1.576 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5296 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6352 | 7365 |
| df10 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1769.8 | 4.349 | 4050.9 | 3364 | 3353 |
| df20 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1794.6 | 2.212 | 2088.0 | 3791 | 3837 |
| df30 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1827.4 | 1.499 | 1451.6 | 3920 | 3986 |
| df50 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1909.0 | 0.933 | 953.4 | 3918 | 3963 |

### a10k: 1 x 10000 rows, runbook `4a95eaa58908`

How hard the queries of the checkpoints are: local intrinsic dimension 102.5 (from 100 neighbours), relative contrast 1.598 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5053 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6529 |
| df10 | 0 | 0 | 0.9930 | 0.9984 | 0.9960 | 2277.6 | 13.292 | 29199.3 | 3363 | 3390 |
| df20 | 0 | 0 | 0.9930 | 0.9987 | 0.9960 | 2336.4 | 7.422 | 16270.1 | 3363 | 3393 |
| df30 | 0 | 0 | 0.9930 | 0.9987 | 0.9960 | 2336.4 | 5.626 | 12533.7 | 3363 | 3377 |
| df50 | 0 | 0 | 0.9930 | 0.9987 | 0.9960 | 2336.4 | 5.626 | 12533.7 | 3363 | 3390 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df10 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df20 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df30 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | df50 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | df10 | 0.0003 | 0.0020 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | df20 | 0.0003 | 0.0020 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | df30 | 0.0003 | 0.0020 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | df50 | 0.0003 | 0.0020 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
