## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=6424495b4302942488d05fac08271adeb9779d91, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `ce69cfeb0887`

How hard the queries of the checkpoints are: local intrinsic dimension 102.7 (from 100 neighbours), relative contrast 1.595 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1030 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6532 |
| d-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 3066.5 | 99.844 | 113829.0 | 3261 | 5209 |
| d-a0 | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 5313.4 | 2.670 | 3152.5 | 4408 | 6085 |
| d-a10s | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 3052.0 | 281.437 | 318498.2 | 3253 | 5184 |
| d-a600 | 0 | 0 | 0.9990 | 0.9998 | 1.0000 | 3110.7 | 20.851 | 23258.3 | 3312 | 5234 |
| d-a3600 | 0 | 0 | 0.9990 | 0.9998 | 1.0000 | 3663.2 | 5.457 | 5375.9 | 3513 | 5247 |
| s100-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 3054.2 | 100.891 | 114822.7 | 3261 | 5218 |
| s250-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 3055.0 | 100.865 | 114888.5 | 3258 | 5213 |
| s4000-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 3079.0 | 89.351 | 101482.1 | 3260 | 5219 |
| s100-a0 | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 5313.4 | 2.670 | 3152.5 | 4408 | 6090 |
| s250-a0 | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 5313.4 | 2.670 | 3152.5 | 4408 | 6090 |
| s4000-a0 | 0 | 0 | 0.9980 | 0.9992 | 0.9990 | 5260.0 | 2.673 | 3287.5 | 4408 | 6090 |
| t500-a0 | 0 | 0 | 0.9960 | 0.9986 | 0.9980 | 4348.4 | 3.863 | 4379.7 | 3486 | 4330 |
| t8000-a0 | 0 | 0 | 0.9760 | 0.9961 | 0.9990 | 5452.8 | 1.651 | 2988.8 | 6103 | 7531 |
| fast-a60 | 0 | 0 | 0.9970 | 0.9992 | 1.0000 | 4585.5 | 3.921 | 4347.6 | 3855 | 5401 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a60 | 0.0002 | 0.0004 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0001 | 0.0003 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | d-a10s | 0.0001 | 0.0001 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a600 | 0.0000 | 0.0006 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a3600 | 0.0001 | 0.0002 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s100-a60 | 0.0000 | 0.0005 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | s250-a60 | 0.0000 | 0.0003 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | s4000-a60 | 0.0001 | 0.0005 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s100-a0 | 0.0001 | 0.0003 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | s250-a0 | 0.0001 | 0.0003 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | s4000-a0 | 0.0001 | 0.0004 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | t500-a0 | 0.0002 | 0.0003 | 0.0000 | 0.9200 | 0.9000 | 0.9000 |
| a10k | t8000-a0 | 0.0002 | 0.0032 | 0.0200 | 0.8400 | 0.7000 | 0.7000 |
| a10k | fast-a60 | 0.0001 | 0.0005 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
