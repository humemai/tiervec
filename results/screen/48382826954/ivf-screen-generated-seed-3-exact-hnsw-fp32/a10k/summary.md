## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `8be6237aa630`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.596 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 5130 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5097 | 6562 |
| hnsw-fp32-ef10 | 0 | 0 | 0.4290 | 0.6336 | 0.6040 | 1426.2 | 5.624 | 12507.5 | 3535 | 3554 |
| hnsw-fp32-ef20 | 0 | 0 | 0.6000 | 0.7803 | 0.7630 | 1561.1 | 5.624 | 12507.5 | 3535 | 3577 |
| hnsw-fp32-ef50 | 0 | 0 | 0.8310 | 0.9356 | 0.9370 | 1876.4 | 5.624 | 12507.5 | 3535 | 3595 |
| hnsw-fp32-ef100 | 0 | 0 | 0.9480 | 0.9850 | 0.9830 | 2143.3 | 5.624 | 12507.5 | 3535 | 3566 |
| hnsw-fp32-ef200 | 0 | 0 | 0.9920 | 0.9977 | 0.9980 | 2356.8 | 5.624 | 12507.5 | 3535 | 3647 |
| hnsw-fp32-ef400 | 0 | 0 | 0.9990 | 0.9997 | 1.0000 | 2498.9 | 5.624 | 12507.5 | 3535 | 3566 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | hnsw-fp32-ef10 | 0.0515 | 0.1309 | 1.0000 | 0.1000 | 0.0000 | 0.0000 |
| a10k | hnsw-fp32-ef20 | 0.0181 | 0.0640 | 0.9700 | 0.2600 | 0.1000 | 0.1000 |
| a10k | hnsw-fp32-ef50 | 0.0025 | 0.0175 | 0.5100 | 0.5200 | 0.4000 | 0.4000 |
| a10k | hnsw-fp32-ef100 | 0.0008 | 0.0042 | 0.1000 | 0.7400 | 0.6000 | 0.6000 |
| a10k | hnsw-fp32-ef200 | 0.0002 | 0.0010 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a10k | hnsw-fp32-ef400 | 0.0001 | 0.0006 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
