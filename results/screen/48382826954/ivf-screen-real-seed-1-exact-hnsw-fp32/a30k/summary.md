## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `4943e4c8a9b8`

How hard the queries of the checkpoints are: local intrinsic dimension 32.1 (from 100 neighbours), relative contrast 1.273 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 3045 | 1.0000 | 1.0000 | 1.0000 | 30000.0 | 0.000 | 0.0 | 4664 | 6131 |
| hnsw-fp32-ef10 | 0 | 0 | 0.8120 | 0.8395 | 0.8120 | 1391.1 | 13.932 | 62899.6 | 3425 | 3473 |
| hnsw-fp32-ef20 | 0 | 0 | 0.9030 | 0.9242 | 0.9030 | 1568.8 | 13.932 | 62899.6 | 3425 | 3456 |
| hnsw-fp32-ef50 | 0 | 0 | 0.9620 | 0.9771 | 0.9750 | 2043.0 | 13.932 | 62899.6 | 3425 | 3477 |
| hnsw-fp32-ef100 | 0 | 0 | 0.9890 | 0.9928 | 0.9910 | 2753.3 | 13.932 | 62899.6 | 3425 | 3456 |
| hnsw-fp32-ef200 | 0 | 0 | 0.9960 | 0.9983 | 0.9990 | 3997.3 | 13.932 | 62899.6 | 3425 | 3456 |
| hnsw-fp32-ef400 | 0 | 0 | 0.9980 | 0.9998 | 1.0000 | 6114.4 | 13.932 | 62899.6 | 3425 | 3467 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a30k | hnsw-fp32-ef10 | 0.0008 | 0.0011 | 0.4500 | 0.2400 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef20 | 0.0000 | 0.0001 | 0.2400 | 0.4200 | 0.1000 | 0.1000 |
| a30k | hnsw-fp32-ef50 | 0.0000 | 0.0000 | 0.0700 | 0.6200 | 0.4000 | 0.4000 |
| a30k | hnsw-fp32-ef100 | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a30k | hnsw-fp32-ef200 | 0.0000 | 0.0000 | 0.0100 | 0.9200 | 0.8000 | 0.8000 |
| a30k | hnsw-fp32-ef400 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
