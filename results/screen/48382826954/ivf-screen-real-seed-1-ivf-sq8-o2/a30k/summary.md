## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `4943e4c8a9b8`

How hard the queries of the checkpoints are: local intrinsic dimension 32.1 (from 100 neighbours), relative contrast 1.273 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-sq8-o2-p1 \* | 0 | 3045 | 0.5390 | 0.5944 | 0.5840 | 824.4 | 0.000 | 10335.6 | 11871 | 11917 |
| ivf-sq8-o2-p2 \* | 0 | 3045 | 0.6730 | 0.7124 | 0.6990 | 974.4 | 0.000 | 10335.6 | 11871 | 11942 |
| ivf-sq8-o2-p4 \* | 0 | 3045 | 0.7760 | 0.8020 | 0.7910 | 1256.6 | 0.000 | 10335.6 | 11871 | 11932 |
| ivf-sq8-o2-p8 \* | 0 | 3045 | 0.8500 | 0.8739 | 0.8650 | 1803.0 | 0.000 | 10335.6 | 11871 | 11931 |
| ivf-sq8-o2-p16 \* | 0 | 3045 | 0.9080 | 0.9251 | 0.9230 | 2854.2 | 0.000 | 10335.6 | 11871 | 11949 |
| ivf-sq8-o2-p32 \* | 0 | 3045 | 0.9370 | 0.9593 | 0.9600 | 4865.5 | 0.000 | 10335.6 | 11871 | 11922 |
| ivf-sq8-o2-p64 \* | 0 | 3045 | 0.9680 | 0.9789 | 0.9750 | 8764.4 | 0.000 | 10335.6 | 11871 | 11945 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-sq8-o2-p1 | 0.0000 | 0.0000 | 0.8300 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p2 | 0.0000 | 0.0000 | 0.6800 | 0.0800 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p4 | 0.0000 | 0.0000 | 0.5600 | 0.1600 | 0.1000 | 0.1000 |
| a30k | ivf-sq8-o2-p8 | 0.0000 | 0.0000 | 0.4200 | 0.3400 | 0.2000 | 0.2000 |
| a30k | ivf-sq8-o2-p16 | 0.0000 | 0.0000 | 0.2200 | 0.4200 | 0.3000 | 0.3000 |
| a30k | ivf-sq8-o2-p32 | 0.0000 | 0.0000 | 0.1500 | 0.5600 | 0.3000 | 0.3000 |
| a30k | ivf-sq8-o2-p64 | 0.0000 | 0.0000 | 0.0900 | 0.7200 | 0.4000 | 0.4000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
