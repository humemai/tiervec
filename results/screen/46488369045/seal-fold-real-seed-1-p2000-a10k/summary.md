## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=d24d2b91527154ca9253c5f3c476981bcc4268e8, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `e42595ba4da4`

How hard the queries of the checkpoints are: local intrinsic dimension 36.3 (from 100 neighbours), relative contrast 1.151 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| d-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2099.0 | 18.709 | 8637.5 | 3424 | 3443 |
| d-a0 | 0 | 0 | 0.9990 | 0.9999 | 0.9995 | 1926.4 | 1.366 | 2063.4 | 6607 | 6702 |
| i-a60 | 0 | 0 | 0.9995 | 0.9999 | 1.0000 | 1712.2 | 1.899 | 7074.5 | 3599 | 3618 |
| i-r25-a60 | 0 | 0 | 0.9990 | 0.9995 | 0.9990 | 1279.4 | 1.411 | 8182.7 | 3553 | 4699 |
| i-r10-a60 | 0 | 0 | 0.9980 | 0.9991 | 0.9980 | 1174.0 | 1.301 | 9737.4 | 3378 | 4527 |

### a10k: 1 x 10000 rows, runbook `82096be2e695`

How hard the queries of the checkpoints are: local intrinsic dimension 34.6 (from 100 neighbours), relative contrast 1.221 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| d-a60 | 0 | 0 | 0.9990 | 0.9999 | 0.9990 | 6493.2 | 100.505 | 174385.6 | 3278 | 5188 |
| d-a0 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 8043.6 | 2.626 | 3956.5 | 4050 | 5623 |
| i-a60 | 0 | 0 | 0.9990 | 0.9998 | 1.0000 | 7704.1 | 2.567 | 5641.3 | 3633 | 4501 |
| i-r25-a60 | 0 | 0 | 0.9890 | 0.9950 | 0.9940 | 2389.0 | 1.889 | 9165.1 | 3714 | 4434 |
| i-r10-a60 | 0 | 0 | 0.9910 | 0.9947 | 0.9930 | 2072.7 | 1.933 | 10308.0 | 3403 | 3732 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | d-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| p2000 | i-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9900 | 0.9500 | 0.9000 |
| p2000 | i-r25-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| p2000 | i-r10-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | d-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | i-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | i-r25-a60 | 0.0000 | 0.0000 | 0.0300 | 0.8400 | 0.8000 | 0.8000 |
| a10k | i-r10-a60 | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
