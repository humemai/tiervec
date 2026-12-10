## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `4a95eaa58908`

How hard the queries of the checkpoints are: local intrinsic dimension 102.5 (from 100 neighbours), relative contrast 1.598 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5053 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6562 |
| hnsw-fp32-ef10 | 0 | 0 | 0.4300 | 0.6337 | 0.5880 | 1386.8 | 5.626 | 12533.7 | 3363 | 3389 |
| hnsw-fp32-ef20 | 0 | 0 | 0.6050 | 0.7809 | 0.7360 | 1533.9 | 5.626 | 12533.7 | 3363 | 3377 |
| hnsw-fp32-ef50 | 0 | 0 | 0.8190 | 0.9365 | 0.9140 | 1851.9 | 5.626 | 12533.7 | 3363 | 3408 |
| hnsw-fp32-ef100 | 0 | 0 | 0.9400 | 0.9865 | 0.9710 | 2121.5 | 5.626 | 12533.7 | 3363 | 3414 |
| hnsw-fp32-ef200 | 0 | 0 | 0.9930 | 0.9987 | 0.9960 | 2336.4 | 5.626 | 12533.7 | 3363 | 3390 |
| hnsw-fp32-ef400 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 2477.3 | 5.626 | 12533.7 | 3363 | 3377 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | hnsw-fp32-ef10 | 0.0481 | 0.1397 | 0.9900 | 0.1600 | 0.1000 | 0.1000 |
| a10k | hnsw-fp32-ef20 | 0.0176 | 0.0661 | 0.9200 | 0.2800 | 0.2000 | 0.2000 |
| a10k | hnsw-fp32-ef50 | 0.0033 | 0.0190 | 0.5600 | 0.5200 | 0.5000 | 0.5000 |
| a10k | hnsw-fp32-ef100 | 0.0012 | 0.0059 | 0.0900 | 0.7200 | 0.6000 | 0.6000 |
| a10k | hnsw-fp32-ef200 | 0.0003 | 0.0020 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | hnsw-fp32-ef400 | 0.0001 | 0.0005 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
