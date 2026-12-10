## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `327b80f554b3`

How hard the queries of the checkpoints are: local intrinsic dimension 34.7 (from 100 neighbours), relative contrast 1.215 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5103 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6562 |
| hnsw-fp32-ef10 | 0 | 0 | 0.8390 | 0.8732 | 0.8550 | 1371.7 | 5.624 | 20232.9 | 3540 | 3580 |
| hnsw-fp32-ef20 | 0 | 0 | 0.9240 | 0.9441 | 0.9330 | 1481.3 | 5.624 | 20232.9 | 3540 | 3568 |
| hnsw-fp32-ef50 | 0 | 0 | 0.9770 | 0.9863 | 0.9820 | 1960.0 | 5.624 | 20232.9 | 3540 | 3559 |
| hnsw-fp32-ef100 | 0 | 0 | 0.9920 | 0.9967 | 0.9940 | 2640.0 | 5.624 | 20232.9 | 3540 | 3541 |
| hnsw-fp32-ef200 | 0 | 0 | 0.9980 | 0.9995 | 0.9990 | 3738.6 | 5.624 | 20232.9 | 3540 | 3568 |
| hnsw-fp32-ef400 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 5378.5 | 5.624 | 20232.9 | 3540 | 3572 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | hnsw-fp32-ef10 | 0.0000 | 0.0002 | 0.4000 | 0.2600 | 0.0000 | 0.0000 |
| a10k | hnsw-fp32-ef20 | 0.0000 | 0.0001 | 0.2200 | 0.5000 | 0.1000 | 0.1000 |
| a10k | hnsw-fp32-ef50 | 0.0000 | 0.0000 | 0.0400 | 0.8200 | 0.7000 | 0.7000 |
| a10k | hnsw-fp32-ef100 | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | hnsw-fp32-ef200 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | hnsw-fp32-ef400 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
