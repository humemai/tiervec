## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=6424495b4302942488d05fac08271adeb9779d91, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `a785f32fc69e`

How hard the queries of the checkpoints are: local intrinsic dimension 33.8 (from 100 neighbours), relative contrast 1.220 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1022 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6562 |
| d-a60 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 6508.0 | 100.789 | 175577.0 | 3270 | 5232 |
| d-a0 | 0 | 0 | 0.9990 | 0.9997 | 1.0000 | 8197.0 | 2.670 | 4012.6 | 4048 | 5622 |
| d-a10s | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 6489.6 | 285.188 | 488384.3 | 3269 | 5231 |
| d-a600 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 6617.2 | 21.151 | 36326.8 | 3320 | 5249 |
| d-a3600 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 7222.1 | 5.451 | 8387.6 | 3605 | 5333 |
| s100-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 6505.7 | 101.835 | 176724.1 | 3279 | 5235 |
| s250-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 6510.9 | 101.755 | 176533.7 | 3283 | 5236 |
| s4000-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 6478.1 | 90.296 | 155318.5 | 3273 | 5235 |
| s100-a0 | 0 | 0 | 0.9990 | 0.9997 | 1.0000 | 8197.0 | 2.670 | 4012.6 | 4048 | 5622 |
| s250-a0 | 0 | 0 | 0.9990 | 0.9997 | 1.0000 | 8197.0 | 2.670 | 4012.6 | 4048 | 5622 |
| s4000-a0 | 0 | 0 | 0.9990 | 0.9997 | 1.0000 | 8061.9 | 2.672 | 4243.5 | 4048 | 5622 |
| t500-a0 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 7599.0 | 3.742 | 5517.6 | 4022 | 4948 |
| t8000-a0 | 0 | 0 | 0.9990 | 0.9998 | 1.0000 | 6328.9 | 1.649 | 4920.1 | 6134 | 7583 |
| fast-a60 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 7701.0 | 3.909 | 5690.5 | 3890 | 5434 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | exact | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a60 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a10s | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | d-a600 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | d-a3600 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s100-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | s250-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | s4000-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | s100-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s250-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | s4000-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | t500-a0 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | t8000-a0 | 0.0000 | 0.0000 | 0.0000 | 0.9800 | 0.9000 | 0.9000 |
| a10k | fast-a60 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
