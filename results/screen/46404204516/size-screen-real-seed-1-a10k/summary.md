## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=6424495b4302942488d05fac08271adeb9779d91, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `82096be2e695`

How hard the queries of the checkpoints are: local intrinsic dimension 34.6 (from 100 neighbours), relative contrast 1.221 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1030 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6532 |
| d-a60 | 0 | 0 | 0.9990 | 0.9999 | 0.9990 | 6493.2 | 100.505 | 174385.6 | 3278 | 5235 |
| d-a0 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 8043.6 | 2.626 | 3956.5 | 4050 | 5639 |
| d-a10s | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 6482.3 | 284.351 | 487382.7 | 3266 | 5198 |
| d-a600 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 6576.2 | 20.902 | 35783.0 | 3315 | 5232 |
| d-a3600 | 0 | 0 | 0.9980 | 0.9997 | 1.0000 | 7219.3 | 5.459 | 8367.5 | 3541 | 5292 |
| s100-a60 | 0 | 0 | 0.9980 | 0.9997 | 1.0000 | 6495.7 | 101.541 | 175227.4 | 3275 | 5234 |
| s250-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 6491.2 | 101.463 | 175086.2 | 3278 | 5236 |
| s4000-a60 | 0 | 0 | 0.9980 | 0.9998 | 1.0000 | 6459.1 | 89.962 | 154334.0 | 3271 | 5235 |
| s100-a0 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 8043.6 | 2.626 | 3956.5 | 4050 | 5624 |
| s250-a0 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 8043.6 | 2.626 | 3956.5 | 4050 | 5677 |
| s4000-a0 | 0 | 0 | 0.9990 | 0.9998 | 1.0000 | 7892.7 | 2.629 | 4187.8 | 4050 | 5635 |
| t500-a0 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 7368.9 | 3.815 | 5671.6 | 3787 | 4363 |
| t8000-a0 | 0 | 0 | 0.9940 | 0.9988 | 0.9990 | 6289.0 | 1.653 | 4893.6 | 6102 | 7526 |
| fast-a60 | 0 | 0 | 0.9980 | 0.9996 | 1.0000 | 7639.6 | 3.997 | 5792.5 | 3644 | 4801 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a10s | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a600 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a3600 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | s100-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | s250-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s4000-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | s100-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s250-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s4000-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | t500-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | t8000-a0 | 0.0000 | 0.0000 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a10k | fast-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
