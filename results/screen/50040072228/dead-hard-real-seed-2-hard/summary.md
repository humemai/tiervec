## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, real vectors of the pool pool. commit=4c7520299999d110f9e69d530916ea516e9dd38c, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `a785f32fc69e`

How hard the queries of the checkpoints are: local intrinsic dimension 33.8 (from 100 neighbours), relative contrast 1.220 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1022 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6600 |
| hf2 | 0 | 0 | 0.9980 | 0.9991 | 0.9990 | 4091.1 | 3.104 | 10998.7 | 3522 | 3612 |
| hf4 | 0 | 0 | 0.9980 | 0.9995 | 0.9990 | 6961.0 | 1.479 | 5624.1 | 3522 | 3603 |
| hf8 | 0 | 0 | 0.9980 | 0.9995 | 0.9990 | 7704.7 | 1.131 | 4393.6 | 3522 | 3607 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | hf2 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | hf4 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | hf8 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
