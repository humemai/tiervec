## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `8be6237aa630`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.596 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o2-p1 \* | 0 | 5130 | 0.2980 | 0.4428 | 0.4780 | 945.4 | 0.000 | 3151.1 | 11154 | 12294 |
| ivf-fp32-o2-p2 \* | 0 | 5130 | 0.4900 | 0.6694 | 0.6820 | 1368.0 | 0.000 | 3151.1 | 11154 | 12301 |
| ivf-fp32-o2-p4 \* | 0 | 5130 | 0.7100 | 0.8737 | 0.9070 | 1983.1 | 0.000 | 3151.1 | 11154 | 12294 |
| ivf-fp32-o2-p8 \* | 0 | 5130 | 0.9120 | 0.9791 | 0.9940 | 2663.4 | 0.000 | 3151.1 | 11154 | 12294 |
| ivf-fp32-o2-p16 \* | 0 | 5130 | 0.9910 | 0.9991 | 1.0000 | 3104.7 | 0.000 | 3151.1 | 11154 | 12294 |
| ivf-fp32-o2-p32 \* | 0 | 5130 | 1.0000 | 1.0000 | 1.0000 | 3400.6 | 0.000 | 3151.1 | 11154 | 12294 |
| ivf-fp32-o2-p64 \* | 0 | 5130 | 1.0000 | 1.0000 | 1.0000 | 5569.4 | 0.000 | 3151.1 | 11154 | 12322 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | ivf-fp32-o2-p1 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o2-p2 | 0.0000 | 0.0000 | 0.9800 | 0.0400 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o2-p4 | 0.0000 | 0.0000 | 0.7700 | 0.3000 | 0.2000 | 0.2000 |
| a10k | ivf-fp32-o2-p8 | 0.0000 | 0.0000 | 0.2100 | 0.6200 | 0.5000 | 0.5000 |
| a10k | ivf-fp32-o2-p16 | 0.0000 | 0.0000 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a10k | ivf-fp32-o2-p32 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | ivf-fp32-o2-p64 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
