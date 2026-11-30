## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=6424495b4302942488d05fac08271adeb9779d91, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `7228cd10eb08`

How hard the queries of the checkpoints are: local intrinsic dimension 103.4 (from 100 neighbours), relative contrast 1.599 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1015 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6532 |
| d-a60 | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 3042.8 | 100.410 | 113521.8 | 3247 | 5203 |
| d-a0 | 0 | 0 | 0.9980 | 0.9991 | 1.0000 | 5326.5 | 2.677 | 3131.0 | 4399 | 5665 |
| d-a10s | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 3044.7 | 282.960 | 317624.1 | 3241 | 5210 |
| d-a600 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 3100.2 | 20.858 | 23050.8 | 3307 | 5222 |
| d-a3600 | 0 | 0 | 0.9990 | 0.9998 | 1.0000 | 3722.0 | 5.502 | 5358.1 | 3488 | 5206 |
| s100-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 3035.0 | 101.446 | 114460.8 | 3251 | 5202 |
| s250-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 3038.4 | 101.415 | 114861.3 | 3243 | 5208 |
| s4000-a60 | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 3053.9 | 90.063 | 101792.0 | 3248 | 5212 |
| s100-a0 | 0 | 0 | 0.9980 | 0.9991 | 1.0000 | 5326.5 | 2.677 | 3131.0 | 4399 | 5665 |
| s250-a0 | 0 | 0 | 0.9980 | 0.9991 | 1.0000 | 5326.5 | 2.677 | 3131.0 | 4399 | 5695 |
| s4000-a0 | 0 | 0 | 0.9980 | 0.9991 | 1.0000 | 5272.4 | 2.679 | 3261.1 | 4399 | 5731 |
| t500-a0 | 0 | 0 | 0.9970 | 0.9983 | 0.9970 | 4295.1 | 3.755 | 4189.5 | 3921 | 4833 |
| t8000-a0 | 0 | 0 | 0.9830 | 0.9966 | 0.9990 | 5454.2 | 1.652 | 2976.6 | 6128 | 7552 |
| fast-a60 | 0 | 0 | 0.9960 | 0.9987 | 1.0000 | 4658.2 | 3.847 | 4180.8 | 3913 | 5424 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a60 | 0.0000 | 0.0005 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0003 | 0.0003 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | d-a10s | 0.0001 | 0.0004 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a600 | 0.0001 | 0.0004 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a3600 | 0.0000 | 0.0005 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s100-a60 | 0.0002 | 0.0002 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | s250-a60 | 0.0000 | 0.0004 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | s4000-a60 | 0.0000 | 0.0002 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | s100-a0 | 0.0003 | 0.0003 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | s250-a0 | 0.0003 | 0.0003 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | s4000-a0 | 0.0003 | 0.0003 | 0.0000 | 0.9600 | 0.9000 | 0.9000 |
| a10k | t500-a0 | 0.0002 | 0.0005 | 0.0000 | 0.9400 | 0.9000 | 0.9000 |
| a10k | t8000-a0 | 0.0002 | 0.0015 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | fast-a60 | 0.0002 | 0.0003 | 0.0000 | 0.9200 | 0.9000 | 0.9000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
