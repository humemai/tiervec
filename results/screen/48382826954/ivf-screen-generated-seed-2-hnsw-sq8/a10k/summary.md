## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `4a95eaa58908`

How hard the queries of the checkpoints are: local intrinsic dimension 102.5 (from 100 neighbours), relative contrast 1.598 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| hnsw-sq8-ef10 | 0 | 0 | 0.4270 | 0.6328 | 0.5940 | 1391.0 | 5.626 | 12533.7 | 4140 | 4223 |
| hnsw-sq8-ef20 | 0 | 0 | 0.6070 | 0.7809 | 0.7430 | 1553.8 | 5.626 | 12533.7 | 4140 | 4214 |
| hnsw-sq8-ef50 | 0 | 0 | 0.8230 | 0.9359 | 0.9150 | 1902.2 | 5.626 | 12533.7 | 4140 | 4253 |
| hnsw-sq8-ef100 | 0 | 0 | 0.9370 | 0.9864 | 0.9710 | 2221.3 | 5.626 | 12533.7 | 4140 | 4214 |
| hnsw-sq8-ef200 | 0 | 0 | 0.9920 | 0.9987 | 0.9950 | 2536.4 | 5.626 | 12533.7 | 4140 | 4227 |
| hnsw-sq8-ef400 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 2877.3 | 5.626 | 12533.7 | 4140 | 4214 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | hnsw-sq8-ef10 | 0.0469 | 0.1395 | 0.9900 | 0.1400 | 0.1000 | 0.1000 |
| a10k | hnsw-sq8-ef20 | 0.0175 | 0.0676 | 0.9200 | 0.2800 | 0.2000 | 0.2000 |
| a10k | hnsw-sq8-ef50 | 0.0036 | 0.0195 | 0.5500 | 0.5400 | 0.5000 | 0.5000 |
| a10k | hnsw-sq8-ef100 | 0.0014 | 0.0060 | 0.1100 | 0.7400 | 0.6000 | 0.6000 |
| a10k | hnsw-sq8-ef200 | 0.0004 | 0.0020 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | hnsw-sq8-ef400 | 0.0001 | 0.0005 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
