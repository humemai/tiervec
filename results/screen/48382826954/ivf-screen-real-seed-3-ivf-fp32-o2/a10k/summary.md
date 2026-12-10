## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `4bb8a41e30e8`

How hard the queries of the checkpoints are: local intrinsic dimension 35.0 (from 100 neighbours), relative contrast 1.212 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o2-p1 \* | 0 | 5129 | 0.3510 | 0.4365 | 0.4440 | 456.8 | 0.000 | 566.1 | 10021 | 9962 |
| ivf-fp32-o2-p2 \* | 0 | 5129 | 0.4860 | 0.5569 | 0.6030 | 553.0 | 0.000 | 566.1 | 10021 | 10122 |
| ivf-fp32-o2-p4 \* | 0 | 5129 | 0.6230 | 0.6783 | 0.7250 | 747.2 | 0.000 | 566.1 | 10021 | 10027 |
| ivf-fp32-o2-p8 \* | 0 | 5129 | 0.7310 | 0.7825 | 0.8140 | 1125.5 | 0.000 | 566.1 | 10021 | 10154 |
| ivf-fp32-o2-p16 \* | 0 | 5129 | 0.8260 | 0.8713 | 0.8810 | 1852.0 | 0.000 | 566.1 | 10021 | 10021 |
| ivf-fp32-o2-p32 \* | 0 | 5129 | 0.9240 | 0.9357 | 0.9300 | 3238.3 | 0.000 | 566.1 | 10021 | 10094 |
| ivf-fp32-o2-p64 \* | 0 | 5129 | 0.9700 | 0.9749 | 0.9710 | 5773.8 | 0.000 | 566.1 | 10021 | 10049 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | ivf-fp32-o2-p1 | 0.0000 | 0.0000 | 0.9400 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o2-p2 | 0.0000 | 0.0000 | 0.8600 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o2-p4 | 0.0000 | 0.0000 | 0.7700 | 0.0800 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o2-p8 | 0.0000 | 0.0000 | 0.6200 | 0.1800 | 0.1000 | 0.1000 |
| a10k | ivf-fp32-o2-p16 | 0.0000 | 0.0000 | 0.4300 | 0.3400 | 0.2000 | 0.2000 |
| a10k | ivf-fp32-o2-p32 | 0.0000 | 0.0000 | 0.2100 | 0.5800 | 0.4000 | 0.4000 |
| a10k | ivf-fp32-o2-p64 | 0.0000 | 0.0000 | 0.0700 | 0.7800 | 0.5000 | 0.5000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
