## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `86c20fb05b95`

How hard the queries of the checkpoints are: local intrinsic dimension 120.7 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 3048 | 1.0000 | 1.0000 | 1.0000 | 30000.0 | 0.000 | 0.0 | 4664 | 6131 |
| hnsw-fp32-ef10 | 0 | 0 | 0.2900 | 0.4109 | 0.4110 | 1466.6 | 13.928 | 59233.2 | 3412 | 3413 |
| hnsw-fp32-ef20 | 0 | 0 | 0.4300 | 0.5569 | 0.5550 | 1689.7 | 13.928 | 59233.2 | 3412 | 3413 |
| hnsw-fp32-ef50 | 0 | 0 | 0.6550 | 0.7682 | 0.7880 | 2208.7 | 13.928 | 59233.2 | 3412 | 3453 |
| hnsw-fp32-ef100 | 0 | 0 | 0.8110 | 0.8966 | 0.8990 | 2842.7 | 13.928 | 59233.2 | 3412 | 3424 |
| hnsw-fp32-ef200 | 0 | 0 | 0.9300 | 0.9699 | 0.9680 | 3653.0 | 13.928 | 59233.2 | 3412 | 3448 |
| hnsw-fp32-ef400 | 0 | 0 | 0.9770 | 0.9955 | 0.9980 | 4479.7 | 13.928 | 59233.2 | 3412 | 3452 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a30k | hnsw-fp32-ef10 | 0.2149 | 0.3614 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef20 | 0.1266 | 0.2495 | 1.0000 | 0.0600 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef50 | 0.0466 | 0.1241 | 0.9000 | 0.2800 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef100 | 0.0180 | 0.0563 | 0.5600 | 0.5200 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef200 | 0.0045 | 0.0218 | 0.1500 | 0.7000 | 0.7000 | 0.7000 |
| a30k | hnsw-fp32-ef400 | 0.0015 | 0.0048 | 0.0200 | 0.8600 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
