## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=4c7520299999d110f9e69d530916ea516e9dd38c, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `ce69cfeb0887`

How hard the queries of the checkpoints are: local intrinsic dimension 102.7 (from 100 neighbours), relative contrast 1.595 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1030 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6562 |
| hf2 | 0 | 0 | 0.9970 | 0.9982 | 0.9970 | 2625.4 | 3.104 | 6890.7 | 3517 | 3544 |
| hf4 | 0 | 0 | 0.9970 | 0.9988 | 0.9970 | 4860.1 | 1.483 | 3452.6 | 3517 | 3537 |
| hf8 | 0 | 0 | 0.9970 | 0.9990 | 0.9970 | 5763.5 | 1.134 | 2604.3 | 3517 | 3576 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | hf2 | 0.0002 | 0.0009 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | hf4 | 0.0002 | 0.0008 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | hf8 | 0.0002 | 0.0005 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
