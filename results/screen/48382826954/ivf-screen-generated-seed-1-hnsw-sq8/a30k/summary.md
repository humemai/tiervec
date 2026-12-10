## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `6cb891b5a7ca`

How hard the queries of the checkpoints are: local intrinsic dimension 121.4 (from 100 neighbours), relative contrast 1.613 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| hnsw-sq8-ef10 | 0 | 0 | 0.2970 | 0.3964 | 0.3950 | 1486.1 | 13.931 | 59503.4 | 4190 | 4314 |
| hnsw-sq8-ef20 | 0 | 0 | 0.4370 | 0.5433 | 0.5360 | 1722.5 | 13.931 | 59503.4 | 4190 | 4311 |
| hnsw-sq8-ef50 | 0 | 0 | 0.6390 | 0.7578 | 0.7470 | 2273.5 | 13.931 | 59503.4 | 4190 | 4313 |
| hnsw-sq8-ef100 | 0 | 0 | 0.8080 | 0.8936 | 0.9050 | 2959.7 | 13.931 | 59503.4 | 4190 | 4308 |
| hnsw-sq8-ef200 | 0 | 0 | 0.9230 | 0.9676 | 0.9730 | 3865.0 | 13.931 | 59503.4 | 4190 | 4306 |
| hnsw-sq8-ef400 | 0 | 0 | 0.9750 | 0.9932 | 0.9960 | 4890.0 | 13.931 | 59503.4 | 4190 | 4316 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | hnsw-sq8-ef10 | 0.2028 | 0.3477 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | hnsw-sq8-ef20 | 0.1189 | 0.2340 | 0.9900 | 0.0400 | 0.0000 | 0.0000 |
| a30k | hnsw-sq8-ef50 | 0.0422 | 0.1188 | 0.8900 | 0.2600 | 0.0000 | 0.0000 |
| a30k | hnsw-sq8-ef100 | 0.0145 | 0.0528 | 0.5400 | 0.4800 | 0.4000 | 0.4000 |
| a30k | hnsw-sq8-ef200 | 0.0044 | 0.0166 | 0.1600 | 0.6800 | 0.6000 | 0.6000 |
| a30k | hnsw-sq8-ef400 | 0.0011 | 0.0035 | 0.0200 | 0.8600 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
