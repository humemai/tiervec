## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=6424495b4302942488d05fac08271adeb9779d91, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `b7d8e175160c`

How hard the queries of the checkpoints are: local intrinsic dimension 103.9 (from 100 neighbours), relative contrast 1.592 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 986 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6532 |
| d-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 3088.5 | 102.523 | 118632.5 | 3254 | 5208 |
| d-a0 | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 5472.9 | 2.669 | 3153.2 | 4415 | 6091 |
| d-a10s | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 3078.5 | 290.708 | 333942.4 | 3258 | 5209 |
| d-a600 | 0 | 0 | 0.9990 | 0.9998 | 1.0000 | 3160.9 | 20.940 | 23714.1 | 3305 | 5219 |
| d-a3600 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 3812.2 | 5.455 | 5406.5 | 3577 | 5285 |
| s100-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 3082.6 | 103.558 | 119843.1 | 3257 | 5208 |
| s250-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 3084.4 | 103.476 | 119646.5 | 3259 | 5222 |
| s4000-a60 | 0 | 0 | 0.9990 | 0.9998 | 0.9990 | 3116.6 | 92.037 | 106496.7 | 3255 | 5208 |
| s100-a0 | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 5472.9 | 2.669 | 3153.2 | 4415 | 6091 |
| s250-a0 | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 5472.9 | 2.669 | 3153.2 | 4415 | 6091 |
| s4000-a0 | 0 | 0 | 0.9970 | 0.9992 | 0.9990 | 5417.7 | 2.671 | 3286.2 | 4415 | 6091 |
| t500-a0 | 0 | 0 | 0.9930 | 0.9975 | 0.9980 | 4408.4 | 3.778 | 4299.4 | 3966 | 4825 |
| t8000-a0 | 0 | 0 | 0.9760 | 0.9968 | 0.9980 | 5470.0 | 1.657 | 3051.8 | 6074 | 7499 |
| fast-a60 | 0 | 0 | 0.9960 | 0.9984 | 1.0000 | 4756.7 | 3.839 | 4268.9 | 3894 | 5421 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a60 | 0.0002 | 0.0003 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0003 | 0.0005 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | d-a10s | 0.0001 | 0.0003 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | d-a600 | 0.0002 | 0.0002 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a3600 | 0.0001 | 0.0002 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | s100-a60 | 0.0001 | 0.0003 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s250-a60 | 0.0002 | 0.0003 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | s4000-a60 | 0.0001 | 0.0004 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s100-a0 | 0.0003 | 0.0005 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | s250-a0 | 0.0003 | 0.0005 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | s4000-a0 | 0.0003 | 0.0005 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | t500-a0 | 0.0002 | 0.0005 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | t8000-a0 | 0.0001 | 0.0014 | 0.0300 | 0.8400 | 0.8000 | 0.8000 |
| a10k | fast-a60 | 0.0003 | 0.0004 | 0.0100 | 0.9200 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
