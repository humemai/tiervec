## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `fe44f195f0e6`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-sq8-o2-p1 \* | 0 | 5118 | 0.2260 | 0.3959 | 0.4100 | 929.9 | 0.000 | 2479.4 | 13723 | 14614 |
| ivf-sq8-o2-p2 \* | 0 | 5118 | 0.3880 | 0.6303 | 0.6250 | 1322.1 | 0.000 | 2479.4 | 13723 | 14581 |
| ivf-sq8-o2-p4 \* | 0 | 5118 | 0.6270 | 0.8587 | 0.8740 | 1945.8 | 0.000 | 2479.4 | 13723 | 14573 |
| ivf-sq8-o2-p8 \* | 0 | 5118 | 0.8730 | 0.9767 | 0.9830 | 2662.2 | 0.000 | 2479.4 | 13723 | 14562 |
| ivf-sq8-o2-p16 \* | 0 | 5118 | 0.9900 | 0.9987 | 1.0000 | 3108.6 | 0.000 | 2479.4 | 13723 | 14527 |
| ivf-sq8-o2-p32 \* | 0 | 5118 | 1.0000 | 1.0000 | 1.0000 | 3574.2 | 0.000 | 2479.4 | 13723 | 14540 |
| ivf-sq8-o2-p64 \* | 0 | 5118 | 1.0000 | 1.0000 | 1.0000 | 5402.7 | 0.000 | 2479.4 | 13723 | 14635 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | ivf-sq8-o2-p1 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-sq8-o2-p2 | 0.0000 | 0.0000 | 1.0000 | 0.0400 | 0.0000 | 0.0000 |
| a10k | ivf-sq8-o2-p4 | 0.0000 | 0.0000 | 0.9300 | 0.2200 | 0.0000 | 0.0000 |
| a10k | ivf-sq8-o2-p8 | 0.0000 | 0.0000 | 0.3200 | 0.5600 | 0.5000 | 0.5000 |
| a10k | ivf-sq8-o2-p16 | 0.0000 | 0.0000 | 0.0200 | 0.8600 | 0.8000 | 0.8000 |
| a10k | ivf-sq8-o2-p32 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | ivf-sq8-o2-p64 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
