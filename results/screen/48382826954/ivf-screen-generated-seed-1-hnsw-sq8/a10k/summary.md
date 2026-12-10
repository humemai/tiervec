## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `fe44f195f0e6`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| hnsw-sq8-ef10 | 0 | 0 | 0.4830 | 0.6310 | 0.6220 | 1429.7 | 5.627 | 12499.3 | 4294 | 4395 |
| hnsw-sq8-ef20 | 0 | 0 | 0.6450 | 0.7813 | 0.7820 | 1593.4 | 5.627 | 12499.3 | 4294 | 4396 |
| hnsw-sq8-ef50 | 0 | 0 | 0.8520 | 0.9374 | 0.9350 | 1941.9 | 5.627 | 12499.3 | 4294 | 4408 |
| hnsw-sq8-ef100 | 0 | 0 | 0.9520 | 0.9868 | 0.9870 | 2259.7 | 5.627 | 12499.3 | 4294 | 4395 |
| hnsw-sq8-ef200 | 0 | 0 | 0.9910 | 0.9985 | 0.9970 | 2573.4 | 5.627 | 12499.3 | 4294 | 4393 |
| hnsw-sq8-ef400 | 0 | 0 | 0.9980 | 0.9999 | 1.0000 | 2913.6 | 5.627 | 12499.3 | 4294 | 4437 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | hnsw-sq8-ef10 | 0.0539 | 0.1348 | 0.9700 | 0.1000 | 0.0000 | 0.0000 |
| a10k | hnsw-sq8-ef20 | 0.0192 | 0.0672 | 0.9000 | 0.2800 | 0.0000 | 0.0000 |
| a10k | hnsw-sq8-ef50 | 0.0045 | 0.0165 | 0.4600 | 0.6400 | 0.5000 | 0.5000 |
| a10k | hnsw-sq8-ef100 | 0.0015 | 0.0035 | 0.1100 | 0.8000 | 0.8000 | 0.8000 |
| a10k | hnsw-sq8-ef200 | 0.0003 | 0.0008 | 0.0000 | 0.9000 | 0.9000 | 0.9000 |
| a10k | hnsw-sq8-ef400 | 0.0000 | 0.0002 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
