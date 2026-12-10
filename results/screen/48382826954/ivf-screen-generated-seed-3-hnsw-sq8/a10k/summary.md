## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `8be6237aa630`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.596 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| hnsw-sq8-ef10 | 0 | 0 | 0.4300 | 0.6341 | 0.6090 | 1440.3 | 5.624 | 12507.5 | 4316 | 4409 |
| hnsw-sq8-ef20 | 0 | 0 | 0.6090 | 0.7809 | 0.7640 | 1580.8 | 5.624 | 12507.5 | 4316 | 4464 |
| hnsw-sq8-ef50 | 0 | 0 | 0.8360 | 0.9355 | 0.9350 | 1926.3 | 5.624 | 12507.5 | 4316 | 4440 |
| hnsw-sq8-ef100 | 0 | 0 | 0.9490 | 0.9849 | 0.9820 | 2243.5 | 5.624 | 12507.5 | 4316 | 4387 |
| hnsw-sq8-ef200 | 0 | 0 | 0.9920 | 0.9977 | 0.9980 | 2556.9 | 5.624 | 12507.5 | 4316 | 4413 |
| hnsw-sq8-ef400 | 0 | 0 | 0.9990 | 0.9997 | 1.0000 | 2898.9 | 5.624 | 12507.5 | 4316 | 4417 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | hnsw-sq8-ef10 | 0.0503 | 0.1302 | 1.0000 | 0.1000 | 0.0000 | 0.0000 |
| a10k | hnsw-sq8-ef20 | 0.0175 | 0.0637 | 0.9600 | 0.2600 | 0.1000 | 0.1000 |
| a10k | hnsw-sq8-ef50 | 0.0025 | 0.0172 | 0.5000 | 0.5200 | 0.5000 | 0.5000 |
| a10k | hnsw-sq8-ef100 | 0.0008 | 0.0038 | 0.0900 | 0.7400 | 0.6000 | 0.6000 |
| a10k | hnsw-sq8-ef200 | 0.0002 | 0.0010 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a10k | hnsw-sq8-ef400 | 0.0001 | 0.0006 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
