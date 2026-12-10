## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `4bb8a41e30e8`

How hard the queries of the checkpoints are: local intrinsic dimension 35.0 (from 100 neighbours), relative contrast 1.212 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5129 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6562 |
| hnsw-fp32-ef10 | 0 | 0 | 0.8230 | 0.8599 | 0.8510 | 1443.4 | 5.624 | 20231.8 | 3550 | 3577 |
| hnsw-fp32-ef20 | 0 | 0 | 0.9060 | 0.9366 | 0.9400 | 1581.1 | 5.624 | 20231.8 | 3550 | 3590 |
| hnsw-fp32-ef50 | 0 | 0 | 0.9720 | 0.9841 | 0.9840 | 2062.7 | 5.624 | 20231.8 | 3550 | 3551 |
| hnsw-fp32-ef100 | 0 | 0 | 0.9930 | 0.9956 | 0.9960 | 2742.7 | 5.624 | 20231.8 | 3550 | 3577 |
| hnsw-fp32-ef200 | 0 | 0 | 0.9970 | 0.9991 | 1.0000 | 3843.2 | 5.624 | 20231.8 | 3550 | 3578 |
| hnsw-fp32-ef400 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 5483.2 | 5.624 | 20231.8 | 3550 | 3578 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | hnsw-fp32-ef10 | 0.0001 | 0.0003 | 0.5000 | 0.3000 | 0.0000 | 0.0000 |
| a10k | hnsw-fp32-ef20 | 0.0000 | 0.0000 | 0.2100 | 0.4000 | 0.0000 | 0.0000 |
| a10k | hnsw-fp32-ef50 | 0.0000 | 0.0000 | 0.0600 | 0.7600 | 0.6000 | 0.6000 |
| a10k | hnsw-fp32-ef100 | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | hnsw-fp32-ef200 | 0.0000 | 0.0000 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | hnsw-fp32-ef400 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
