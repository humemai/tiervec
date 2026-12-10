## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `31c54255ec09`

How hard the queries of the checkpoints are: local intrinsic dimension 120.5 (from 100 neighbours), relative contrast 1.607 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 3076 | 1.0000 | 1.0000 | 1.0000 | 30000.0 | 0.000 | 0.0 | 4664 | 6131 |
| hnsw-fp32-ef10 | 0 | 0 | 0.2940 | 0.4084 | 0.4250 | 1474.4 | 13.930 | 59022.9 | 3413 | 3461 |
| hnsw-fp32-ef20 | 0 | 0 | 0.4240 | 0.5557 | 0.5840 | 1696.2 | 13.930 | 59022.9 | 3413 | 3456 |
| hnsw-fp32-ef50 | 0 | 0 | 0.6520 | 0.7643 | 0.7720 | 2218.5 | 13.930 | 59022.9 | 3413 | 3459 |
| hnsw-fp32-ef100 | 0 | 0 | 0.8100 | 0.8974 | 0.9030 | 2855.5 | 13.930 | 59022.9 | 3413 | 3457 |
| hnsw-fp32-ef200 | 0 | 0 | 0.9160 | 0.9673 | 0.9670 | 3663.7 | 13.930 | 59022.9 | 3413 | 3457 |
| hnsw-fp32-ef400 | 0 | 0 | 0.9700 | 0.9923 | 0.9930 | 4493.0 | 13.930 | 59022.9 | 3413 | 3413 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a30k | hnsw-fp32-ef10 | 0.2047 | 0.3551 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef20 | 0.1157 | 0.2477 | 0.9900 | 0.0400 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef50 | 0.0409 | 0.1193 | 0.8700 | 0.3000 | 0.2000 | 0.2000 |
| a30k | hnsw-fp32-ef100 | 0.0153 | 0.0565 | 0.5600 | 0.5400 | 0.4000 | 0.4000 |
| a30k | hnsw-fp32-ef200 | 0.0042 | 0.0199 | 0.2100 | 0.7000 | 0.6000 | 0.6000 |
| a30k | hnsw-fp32-ef400 | 0.0011 | 0.0057 | 0.0300 | 0.8400 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
