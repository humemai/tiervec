## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `86c20fb05b95`

How hard the queries of the checkpoints are: local intrinsic dimension 120.7 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-sq8-o2-p1 \* | 0 | 3048 | 0.1370 | 0.1791 | 0.1620 | 1380.5 | 0.000 | 17868.5 | 12338 | 13114 |
| ivf-sq8-o2-p2 \* | 0 | 3048 | 0.2790 | 0.3256 | 0.3240 | 2024.4 | 0.000 | 17868.5 | 12338 | 13104 |
| ivf-sq8-o2-p4 \* | 0 | 3048 | 0.4690 | 0.5290 | 0.5460 | 3181.5 | 0.000 | 17868.5 | 12338 | 13099 |
| ivf-sq8-o2-p8 \* | 0 | 3048 | 0.6810 | 0.7620 | 0.7960 | 5017.8 | 0.000 | 17868.5 | 12338 | 13119 |
| ivf-sq8-o2-p16 \* | 0 | 3048 | 0.8700 | 0.9375 | 0.9710 | 7297.5 | 0.000 | 17868.5 | 12338 | 13135 |
| ivf-sq8-o2-p32 \* | 0 | 3048 | 0.9860 | 0.9954 | 1.0000 | 9150.5 | 0.000 | 17868.5 | 12338 | 13112 |
| ivf-sq8-o2-p64 \* | 0 | 3048 | 1.0000 | 1.0000 | 1.0000 | 10187.3 | 0.000 | 17868.5 | 12338 | 13196 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-sq8-o2-p1 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p2 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p4 | 0.0000 | 0.0000 | 0.9900 | 0.0800 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p8 | 0.0000 | 0.0000 | 0.7900 | 0.3000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p16 | 0.0000 | 0.0000 | 0.3800 | 0.5400 | 0.4000 | 0.4000 |
| a30k | ivf-sq8-o2-p32 | 0.0000 | 0.0000 | 0.0200 | 0.8600 | 0.8000 | 0.8000 |
| a30k | ivf-sq8-o2-p64 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
