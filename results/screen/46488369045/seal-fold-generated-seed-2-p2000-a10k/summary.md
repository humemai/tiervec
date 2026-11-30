## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=d24d2b91527154ca9253c5f3c476981bcc4268e8, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `c53613699565`

How hard the queries of the checkpoints are: local intrinsic dimension 68.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| d-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 1917.1 | 19.082 | 8753.7 | 3406 | 3467 |
| d-a0 | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1567.3 | 1.368 | 1379.5 | 6569 | 6623 |
| i-a60 | 0 | 0 | 0.9985 | 0.9997 | 1.0000 | 914.1 | 1.918 | 4239.4 | 3564 | 3564 |
| i-r25-a60 | 0 | 0 | 0.9985 | 0.9997 | 1.0000 | 540.9 | 1.473 | 3987.4 | 3734 | 4874 |
| i-r10-a60 | 0 | 0 | 0.9980 | 0.9994 | 0.9995 | 428.0 | 1.375 | 4931.9 | 3430 | 4574 |

### a10k: 1 x 10000 rows, runbook `ce69cfeb0887`

How hard the queries of the checkpoints are: local intrinsic dimension 102.7 (from 100 neighbours), relative contrast 1.595 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| d-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 3066.5 | 99.844 | 113828.8 | 3261 | 5180 |
| d-a0 | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 5313.4 | 2.670 | 3152.5 | 4408 | 6090 |
| i-a60 | 0 | 0 | 0.9960 | 0.9987 | 0.9990 | 4363.5 | 2.523 | 3679.7 | 3714 | 5084 |
| i-r25-a60 | 0 | 0 | 0.9480 | 0.9800 | 0.9850 | 1731.1 | 1.888 | 6308.7 | 3748 | 4433 |
| i-r10-a60 | 0 | 0 | 0.9580 | 0.9786 | 0.9780 | 1498.1 | 1.933 | 7122.4 | 3391 | 3706 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | d-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a0 | 0.0000 | 0.0001 | 0.0000 | 0.9700 | 0.9000 | 0.9000 |
| p2000 | i-a60 | 0.0003 | 0.0003 | 0.0000 | 0.9700 | 0.9000 | 0.9000 |
| p2000 | i-r25-a60 | 0.0003 | 0.0004 | 0.0000 | 0.9700 | 0.9000 | 0.9000 |
| p2000 | i-r10-a60 | 0.0005 | 0.0005 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | d-a60 | 0.0002 | 0.0004 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0001 | 0.0003 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | i-a60 | 0.0000 | 0.0004 | 0.0000 | 0.9200 | 0.9000 | 0.9000 |
| a10k | i-r25-a60 | 0.0030 | 0.0071 | 0.0800 | 0.7400 | 0.6000 | 0.6000 |
| a10k | i-r10-a60 | 0.0056 | 0.0088 | 0.0700 | 0.7600 | 0.7000 | 0.7000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
