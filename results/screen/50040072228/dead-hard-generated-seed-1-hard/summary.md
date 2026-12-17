## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=4c7520299999d110f9e69d530916ea516e9dd38c, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `7228cd10eb08`

How hard the queries of the checkpoints are: local intrinsic dimension 103.4 (from 100 neighbours), relative contrast 1.599 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1015 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6562 |
| hf2 | 0 | 0 | 0.9960 | 0.9978 | 0.9990 | 2618.0 | 3.103 | 6939.6 | 3515 | 3561 |
| hf4 | 0 | 0 | 0.9970 | 0.9989 | 0.9990 | 4841.1 | 1.480 | 3467.3 | 3515 | 3561 |
| hf8 | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 5740.0 | 1.130 | 2615.4 | 3515 | 3553 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | hf2 | 0.0005 | 0.0007 | 0.0000 | 0.9200 | 0.9000 | 0.9000 |
| a10k | hf4 | 0.0005 | 0.0005 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | hf8 | 0.0005 | 0.0005 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
