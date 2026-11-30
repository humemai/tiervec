## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=7133f85a2fd651dfe904c4e4b1e465c560c51527, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p2000: 5 x 2000 rows, runbook `a431f7888e3c`

How hard the queries of the checkpoints are: local intrinsic dimension 36.3 (from 100 neighbours), relative contrast 1.149 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1085 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6251 | 7297 |
| d-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2102.8 | 18.780 | 8668.8 | 3418 | 3482 |
| d-a0 | 0 | 0 | 0.9995 | 1.0000 | 1.0000 | 1921.0 | 1.372 | 2067.3 | 6586 | 6587 |
| i-a60 | 0 | 0 | 0.9995 | 0.9999 | 0.9995 | 1725.5 | 1.943 | 6898.2 | 3575 | 3595 |
| fast-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 2282.0 | 2.688 | 1476.6 | 4037 | 4040 |
| fast-i-a60 | 0 | 0 | 0.9985 | 0.9994 | 1.0000 | 1361.1 | 0.955 | 5724.1 | 3921 | 5063 |

### a10k: 1 x 10000 rows, runbook `a785f32fc69e`

How hard the queries of the checkpoints are: local intrinsic dimension 33.8 (from 100 neighbours), relative contrast 1.220 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1022 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6535 |
| d-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 6508.0 | 100.789 | 175577.0 | 3270 | 5229 |
| d-a0 | 0 | 0 | 0.9990 | 0.9997 | 1.0000 | 8197.0 | 2.670 | 4012.6 | 4048 | 5631 |
| i-a60 | 0 | 0 | 0.9980 | 0.9998 | 1.0000 | 7774.5 | 2.534 | 5731.5 | 3604 | 5446 |
| fast-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 7701.0 | 3.909 | 5690.5 | 3890 | 5434 |
| fast-i-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 7602.8 | 2.528 | 5108.4 | 3759 | 5072 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| p2000 | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | d-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9900 | 0.9500 | 0.9000 |
| p2000 | i-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9900 | 0.9500 | 0.9000 |
| p2000 | fast-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| p2000 | fast-i-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9700 | 0.9000 | 0.9000 |
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | i-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | fast-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | fast-i-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
