## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `4a95eaa58908`

How hard the queries of the checkpoints are: local intrinsic dimension 102.5 (from 100 neighbours), relative contrast 1.598 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-sq8-o2-p1 \* | 0 | 5053 | 0.2510 | 0.4192 | 0.4140 | 959.9 | 0.000 | 1952.7 | 13628 | 14238 |
| ivf-sq8-o2-p2 \* | 0 | 5053 | 0.4260 | 0.6599 | 0.6450 | 1400.9 | 0.000 | 1952.7 | 13628 | 14265 |
| ivf-sq8-o2-p4 \* | 0 | 5053 | 0.6640 | 0.8755 | 0.8720 | 2060.0 | 0.000 | 1952.7 | 13628 | 14287 |
| ivf-sq8-o2-p8 \* | 0 | 5053 | 0.8980 | 0.9749 | 0.9740 | 2723.6 | 0.000 | 1952.7 | 13628 | 14348 |
| ivf-sq8-o2-p16 \* | 0 | 5053 | 0.9890 | 0.9983 | 0.9990 | 3153.3 | 0.000 | 1952.7 | 13628 | 14263 |
| ivf-sq8-o2-p32 \* | 0 | 5053 | 1.0000 | 1.0000 | 1.0000 | 3506.8 | 0.000 | 1952.7 | 13628 | 14241 |
| ivf-sq8-o2-p64 \* | 0 | 5053 | 1.0000 | 1.0000 | 1.0000 | 5202.1 | 0.000 | 1952.7 | 13628 | 14241 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | ivf-sq8-o2-p1 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-sq8-o2-p2 | 0.0000 | 0.0000 | 0.9900 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-sq8-o2-p4 | 0.0000 | 0.0000 | 0.8100 | 0.2600 | 0.1000 | 0.1000 |
| a10k | ivf-sq8-o2-p8 | 0.0000 | 0.0000 | 0.2700 | 0.6400 | 0.3000 | 0.3000 |
| a10k | ivf-sq8-o2-p16 | 0.0000 | 0.0000 | 0.0200 | 0.8600 | 0.8000 | 0.8000 |
| a10k | ivf-sq8-o2-p32 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | ivf-sq8-o2-p64 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
