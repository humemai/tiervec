## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `327b80f554b3`

How hard the queries of the checkpoints are: local intrinsic dimension 34.7 (from 100 neighbours), relative contrast 1.215 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o2-p1 \* | 0 | 5103 | 0.4320 | 0.5128 | 0.5380 | 473.8 | 0.000 | 1152.2 | 9985 | 10065 |
| ivf-fp32-o2-p2 \* | 0 | 5103 | 0.5970 | 0.6488 | 0.6830 | 551.3 | 0.000 | 1152.2 | 9985 | 10026 |
| ivf-fp32-o2-p4 \* | 0 | 5103 | 0.7120 | 0.7575 | 0.7820 | 690.1 | 0.000 | 1152.2 | 9985 | 9984 |
| ivf-fp32-o2-p8 \* | 0 | 5103 | 0.8130 | 0.8451 | 0.8680 | 960.0 | 0.000 | 1152.2 | 9985 | 10050 |
| ivf-fp32-o2-p16 \* | 0 | 5103 | 0.8950 | 0.9099 | 0.9230 | 1472.7 | 0.000 | 1152.2 | 9985 | 9984 |
| ivf-fp32-o2-p32 \* | 0 | 5103 | 0.9390 | 0.9522 | 0.9560 | 2460.4 | 0.000 | 1152.2 | 9985 | 10025 |
| ivf-fp32-o2-p64 \* | 0 | 5103 | 0.9650 | 0.9757 | 0.9690 | 4333.9 | 0.000 | 1152.2 | 9985 | 9984 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | ivf-fp32-o2-p1 | 0.0000 | 0.0000 | 0.8900 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o2-p2 | 0.0000 | 0.0000 | 0.8100 | 0.0400 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o2-p4 | 0.0000 | 0.0000 | 0.7000 | 0.1400 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o2-p8 | 0.0000 | 0.0000 | 0.5100 | 0.3000 | 0.2000 | 0.2000 |
| a10k | ivf-fp32-o2-p16 | 0.0000 | 0.0000 | 0.2800 | 0.4400 | 0.3000 | 0.3000 |
| a10k | ivf-fp32-o2-p32 | 0.0000 | 0.0000 | 0.1500 | 0.5800 | 0.5000 | 0.5000 |
| a10k | ivf-fp32-o2-p64 | 0.0000 | 0.0000 | 0.0900 | 0.7400 | 0.6000 | 0.6000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
