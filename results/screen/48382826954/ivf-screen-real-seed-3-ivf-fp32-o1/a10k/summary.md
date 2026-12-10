## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `4bb8a41e30e8`

How hard the queries of the checkpoints are: local intrinsic dimension 35.0 (from 100 neighbours), relative contrast 1.212 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o1-p1 \* | 0 | 5129 | 0.3340 | 0.3957 | 0.4100 | 439.3 | 0.000 | 1425.4 | 5640 | 5600 |
| ivf-fp32-o1-p2 \* | 0 | 5129 | 0.4630 | 0.5187 | 0.5360 | 473.1 | 0.000 | 1425.4 | 5640 | 5639 |
| ivf-fp32-o1-p4 \* | 0 | 5129 | 0.5960 | 0.6412 | 0.6430 | 540.7 | 0.000 | 1425.4 | 5640 | 5639 |
| ivf-fp32-o1-p8 \* | 0 | 5129 | 0.7130 | 0.7473 | 0.7520 | 666.8 | 0.000 | 1425.4 | 5640 | 5639 |
| ivf-fp32-o1-p16 \* | 0 | 5129 | 0.8110 | 0.8350 | 0.8270 | 912.7 | 0.000 | 1425.4 | 5640 | 5639 |
| ivf-fp32-o1-p32 \* | 0 | 5129 | 0.8940 | 0.9054 | 0.8960 | 1396.3 | 0.000 | 1425.4 | 5640 | 5639 |
| ivf-fp32-o1-p64 \* | 0 | 5129 | 0.9350 | 0.9510 | 0.9490 | 2348.4 | 0.000 | 1425.4 | 5640 | 5639 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | ivf-fp32-o1-p1 | 0.0000 | 0.0000 | 0.9800 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p2 | 0.0000 | 0.0000 | 0.9100 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p4 | 0.0000 | 0.0000 | 0.8300 | 0.0600 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p8 | 0.0000 | 0.0000 | 0.6700 | 0.1800 | 0.1000 | 0.1000 |
| a10k | ivf-fp32-o1-p16 | 0.0000 | 0.0000 | 0.4800 | 0.2600 | 0.2000 | 0.2000 |
| a10k | ivf-fp32-o1-p32 | 0.0000 | 0.0000 | 0.3100 | 0.5000 | 0.4000 | 0.4000 |
| a10k | ivf-fp32-o1-p64 | 0.0000 | 0.0000 | 0.2000 | 0.6400 | 0.5000 | 0.5000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
