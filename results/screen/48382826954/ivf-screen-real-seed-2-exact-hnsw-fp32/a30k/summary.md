## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `8dfa0145736a`

How hard the queries of the checkpoints are: local intrinsic dimension 32.4 (from 100 neighbours), relative contrast 1.270 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 3044 | 1.0000 | 1.0000 | 1.0000 | 30000.0 | 0.000 | 0.0 | 4664 | 6131 |
| hnsw-fp32-ef10 | 0 | 0 | 0.7980 | 0.8409 | 0.7980 | 1457.3 | 13.931 | 63078.3 | 3427 | 3443 |
| hnsw-fp32-ef20 | 0 | 0 | 0.8850 | 0.9183 | 0.8850 | 1633.6 | 13.931 | 63078.3 | 3427 | 3466 |
| hnsw-fp32-ef50 | 0 | 0 | 0.9610 | 0.9761 | 0.9610 | 2111.5 | 13.931 | 63078.3 | 3427 | 3471 |
| hnsw-fp32-ef100 | 0 | 0 | 0.9880 | 0.9926 | 0.9890 | 2819.7 | 13.931 | 63078.3 | 3427 | 3427 |
| hnsw-fp32-ef200 | 0 | 0 | 0.9950 | 0.9981 | 0.9970 | 4067.7 | 13.931 | 63078.3 | 3427 | 3470 |
| hnsw-fp32-ef400 | 0 | 0 | 0.9960 | 0.9990 | 0.9980 | 6204.2 | 13.931 | 63078.3 | 3427 | 3481 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a30k | hnsw-fp32-ef10 | 0.0007 | 0.0015 | 0.5100 | 0.2000 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef20 | 0.0000 | 0.0002 | 0.2800 | 0.4000 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef50 | 0.0000 | 0.0000 | 0.0900 | 0.6800 | 0.4000 | 0.4000 |
| a30k | hnsw-fp32-ef100 | 0.0000 | 0.0000 | 0.0200 | 0.8400 | 0.7000 | 0.7000 |
| a30k | hnsw-fp32-ef200 | 0.0000 | 0.0000 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a30k | hnsw-fp32-ef400 | 0.0000 | 0.0000 | 0.0100 | 0.9200 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
