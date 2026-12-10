## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `c3a665c7b4fe`

How hard the queries of the checkpoints are: local intrinsic dimension 34.4 (from 100 neighbours), relative contrast 1.214 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| hnsw-sq8-ef10 | 0 | 0 | 0.8430 | 0.8753 | 0.8500 | 1401.7 | 5.627 | 20255.8 | 4317 | 4431 |
| hnsw-sq8-ef20 | 0 | 0 | 0.9210 | 0.9432 | 0.9330 | 1548.4 | 5.627 | 20255.8 | 4317 | 4488 |
| hnsw-sq8-ef50 | 0 | 0 | 0.9770 | 0.9874 | 0.9880 | 2059.9 | 5.627 | 20255.8 | 4317 | 4449 |
| hnsw-sq8-ef100 | 0 | 0 | 0.9920 | 0.9967 | 0.9960 | 2792.0 | 5.627 | 20255.8 | 4317 | 4452 |
| hnsw-sq8-ef200 | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 3992.1 | 5.627 | 20255.8 | 4317 | 4404 |
| hnsw-sq8-ef400 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 5829.5 | 5.627 | 20255.8 | 4317 | 4404 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | hnsw-sq8-ef10 | 0.0000 | 0.0003 | 0.4100 | 0.3600 | 0.1000 | 0.1000 |
| a10k | hnsw-sq8-ef20 | 0.0000 | 0.0000 | 0.2000 | 0.5200 | 0.3000 | 0.3000 |
| a10k | hnsw-sq8-ef50 | 0.0000 | 0.0000 | 0.0500 | 0.7800 | 0.7000 | 0.7000 |
| a10k | hnsw-sq8-ef100 | 0.0000 | 0.0000 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a10k | hnsw-sq8-ef200 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | hnsw-sq8-ef400 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
