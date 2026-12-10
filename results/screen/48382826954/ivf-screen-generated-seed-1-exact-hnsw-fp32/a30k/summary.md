## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `6cb891b5a7ca`

How hard the queries of the checkpoints are: local intrinsic dimension 121.4 (from 100 neighbours), relative contrast 1.613 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 3048 | 1.0000 | 1.0000 | 1.0000 | 30000.0 | 0.000 | 0.0 | 4664 | 6131 |
| hnsw-fp32-ef10 | 0 | 0 | 0.2950 | 0.3951 | 0.3920 | 1476.3 | 13.931 | 59503.5 | 3414 | 3472 |
| hnsw-fp32-ef20 | 0 | 0 | 0.4370 | 0.5420 | 0.5320 | 1702.6 | 13.931 | 59503.5 | 3414 | 3464 |
| hnsw-fp32-ef50 | 0 | 0 | 0.6480 | 0.7588 | 0.7480 | 2223.9 | 13.931 | 59503.5 | 3414 | 3457 |
| hnsw-fp32-ef100 | 0 | 0 | 0.8060 | 0.8932 | 0.9040 | 2859.4 | 13.931 | 59503.5 | 3414 | 3462 |
| hnsw-fp32-ef200 | 0 | 0 | 0.9240 | 0.9676 | 0.9730 | 3665.6 | 13.931 | 59503.5 | 3414 | 3458 |
| hnsw-fp32-ef400 | 0 | 0 | 0.9730 | 0.9934 | 0.9960 | 4490.7 | 13.931 | 59503.5 | 3414 | 3429 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a30k | hnsw-fp32-ef10 | 0.2010 | 0.3464 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef20 | 0.1182 | 0.2330 | 0.9900 | 0.0400 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef50 | 0.0424 | 0.1183 | 0.8800 | 0.2600 | 0.0000 | 0.0000 |
| a30k | hnsw-fp32-ef100 | 0.0141 | 0.0526 | 0.5500 | 0.4800 | 0.4000 | 0.4000 |
| a30k | hnsw-fp32-ef200 | 0.0043 | 0.0162 | 0.1700 | 0.6800 | 0.6000 | 0.6000 |
| a30k | hnsw-fp32-ef400 | 0.0011 | 0.0035 | 0.0300 | 0.8400 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
