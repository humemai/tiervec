## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `4bb8a41e30e8`

How hard the queries of the checkpoints are: local intrinsic dimension 35.0 (from 100 neighbours), relative contrast 1.212 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| hnsw-sq8-ef10 | 0 | 0 | 0.8210 | 0.8592 | 0.8490 | 1464.8 | 5.624 | 20231.8 | 4330 | 4438 |
| hnsw-sq8-ef20 | 0 | 0 | 0.9030 | 0.9363 | 0.9400 | 1601.4 | 5.624 | 20231.8 | 4330 | 4428 |
| hnsw-sq8-ef50 | 0 | 0 | 0.9730 | 0.9843 | 0.9840 | 2113.1 | 5.624 | 20231.8 | 4330 | 4439 |
| hnsw-sq8-ef100 | 0 | 0 | 0.9930 | 0.9956 | 0.9960 | 2842.9 | 5.624 | 20231.8 | 4330 | 4429 |
| hnsw-sq8-ef200 | 0 | 0 | 0.9970 | 0.9991 | 1.0000 | 4042.8 | 5.624 | 20231.8 | 4330 | 4486 |
| hnsw-sq8-ef400 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 5883.2 | 5.624 | 20231.8 | 4330 | 4433 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | hnsw-sq8-ef10 | 0.0001 | 0.0003 | 0.5000 | 0.3000 | 0.0000 | 0.0000 |
| a10k | hnsw-sq8-ef20 | 0.0000 | 0.0000 | 0.2100 | 0.4000 | 0.0000 | 0.0000 |
| a10k | hnsw-sq8-ef50 | 0.0000 | 0.0000 | 0.0600 | 0.7600 | 0.6000 | 0.6000 |
| a10k | hnsw-sq8-ef100 | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | hnsw-sq8-ef200 | 0.0000 | 0.0000 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | hnsw-sq8-ef400 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
