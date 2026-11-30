## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=6424495b4302942488d05fac08271adeb9779d91, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `41a5109f276d`

How hard the queries of the checkpoints are: local intrinsic dimension 34.5 (from 100 neighbours), relative contrast 1.215 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 995 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6532 |
| d-a60 | 0 | 0 | 0.9990 | 0.9997 | 0.9990 | 6480.0 | 100.560 | 174558.9 | 3270 | 5234 |
| d-a0 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 8095.8 | 2.667 | 4004.1 | 4054 | 5629 |
| d-a10s | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 6466.7 | 284.825 | 488986.3 | 3268 | 5234 |
| d-a600 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 6593.4 | 20.770 | 35590.3 | 3319 | 5236 |
| d-a3600 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 7139.4 | 5.453 | 8405.9 | 3517 | 5244 |
| s100-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 6480.0 | 101.596 | 175770.1 | 3272 | 5232 |
| s250-a60 | 0 | 0 | 0.9990 | 0.9998 | 1.0000 | 6483.1 | 101.519 | 175562.8 | 3278 | 5237 |
| s4000-a60 | 0 | 0 | 0.9990 | 0.9997 | 0.9990 | 6457.1 | 90.226 | 155093.8 | 3268 | 5234 |
| s100-a0 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 8095.8 | 2.667 | 4004.1 | 4054 | 5629 |
| s250-a0 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 8095.8 | 2.667 | 4004.1 | 4054 | 5629 |
| s4000-a0 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 7947.3 | 2.670 | 4236.2 | 4054 | 5628 |
| t500-a0 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 7439.7 | 3.782 | 5564.0 | 3951 | 5334 |
| t8000-a0 | 0 | 0 | 0.9970 | 0.9995 | 1.0000 | 6287.9 | 1.651 | 4907.8 | 6103 | 7530 |
| fast-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 7618.1 | 3.908 | 5684.5 | 3901 | 5483 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a10s | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a600 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a3600 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s100-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s250-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s4000-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s100-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s250-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s4000-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | t500-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | t8000-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | fast-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
