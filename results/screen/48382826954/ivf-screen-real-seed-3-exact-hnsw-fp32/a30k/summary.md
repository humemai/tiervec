## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `ca779eae44b5`

How hard the queries of the checkpoints are: local intrinsic dimension 32.0 (from 100 neighbours), relative contrast 1.275 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 3036 | 1.0000 | 1.0000 | 1.0000 | 30000.0 | 0.000 | 0.0 | 4664 | 6131 |
| hnsw-fp32-ef10 | 0 | 0 | 0.8250 | 0.8484 | 0.8280 | 1439.3 | 13.930 | 62897.6 | 3424 | 3456 |
| hnsw-fp32-ef20 | 0 | 0 | 0.9050 | 0.9269 | 0.9050 | 1615.7 | 13.930 | 62897.6 | 3424 | 3464 |
| hnsw-fp32-ef50 | 0 | 0 | 0.9710 | 0.9809 | 0.9720 | 2089.9 | 13.930 | 62897.6 | 3424 | 3460 |
| hnsw-fp32-ef100 | 0 | 0 | 0.9840 | 0.9943 | 0.9900 | 2791.1 | 13.930 | 62897.6 | 3424 | 3469 |
| hnsw-fp32-ef200 | 0 | 0 | 0.9970 | 0.9988 | 0.9990 | 4030.1 | 13.930 | 62897.6 | 3424 | 3463 |
| hnsw-fp32-ef400 | 0 | 0 | 0.9990 | 0.9995 | 0.9990 | 6140.2 | 13.930 | 62897.6 | 3424 | 3464 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a30k | hnsw-fp32-ef10 | 0.0005 | 0.0015 | 0.4500 | 0.1800 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef20 | 0.0000 | 0.0002 | 0.2100 | 0.4200 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef50 | 0.0000 | 0.0000 | 0.0600 | 0.6800 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef100 | 0.0000 | 0.0000 | 0.0200 | 0.7000 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef200 | 0.0000 | 0.0000 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a30k | hnsw-fp32-ef400 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
