## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `fe44f195f0e6`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5118 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6562 |
| hnsw-fp32-ef10 | 0 | 0 | 0.4910 | 0.6317 | 0.6350 | 1430.4 | 5.627 | 12499.3 | 3517 | 3531 |
| hnsw-fp32-ef20 | 0 | 0 | 0.6470 | 0.7830 | 0.7830 | 1573.5 | 5.627 | 12499.3 | 3517 | 3544 |
| hnsw-fp32-ef50 | 0 | 0 | 0.8530 | 0.9379 | 0.9360 | 1892.0 | 5.627 | 12499.3 | 3517 | 3532 |
| hnsw-fp32-ef100 | 0 | 0 | 0.9530 | 0.9869 | 0.9870 | 2159.3 | 5.627 | 12499.3 | 3517 | 3544 |
| hnsw-fp32-ef200 | 0 | 0 | 0.9910 | 0.9987 | 0.9970 | 2373.2 | 5.627 | 12499.3 | 3517 | 3533 |
| hnsw-fp32-ef400 | 0 | 0 | 0.9980 | 0.9999 | 1.0000 | 2513.3 | 5.627 | 12499.3 | 3517 | 3533 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | hnsw-fp32-ef10 | 0.0537 | 0.1361 | 0.9700 | 0.1400 | 0.0000 | 0.0000 |
| a10k | hnsw-fp32-ef20 | 0.0191 | 0.0656 | 0.9000 | 0.2800 | 0.0000 | 0.0000 |
| a10k | hnsw-fp32-ef50 | 0.0044 | 0.0164 | 0.4600 | 0.6400 | 0.5000 | 0.5000 |
| a10k | hnsw-fp32-ef100 | 0.0015 | 0.0036 | 0.1000 | 0.8000 | 0.8000 | 0.8000 |
| a10k | hnsw-fp32-ef200 | 0.0004 | 0.0009 | 0.0000 | 0.9000 | 0.9000 | 0.9000 |
| a10k | hnsw-fp32-ef400 | 0.0000 | 0.0002 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
