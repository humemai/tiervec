## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `8be6237aa630`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.596 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-sq8-o2-p1 \* | 0 | 5130 | 0.2980 | 0.3766 | 0.3710 | 920.1 | 0.000 | 1533.8 | 13568 | 13641 |
| ivf-sq8-o2-p2 \* | 0 | 5130 | 0.4900 | 0.6115 | 0.5650 | 1338.8 | 0.000 | 1533.8 | 13568 | 13727 |
| ivf-sq8-o2-p4 \* | 0 | 5130 | 0.7100 | 0.8473 | 0.8260 | 1996.6 | 0.000 | 1533.8 | 13568 | 13624 |
| ivf-sq8-o2-p8 \* | 0 | 5130 | 0.9110 | 0.9703 | 0.9710 | 2708.5 | 0.000 | 1533.8 | 13568 | 13616 |
| ivf-sq8-o2-p16 \* | 0 | 5130 | 0.9890 | 0.9983 | 0.9990 | 3138.8 | 0.000 | 1533.8 | 13568 | 13685 |
| ivf-sq8-o2-p32 \* | 0 | 5130 | 1.0000 | 1.0000 | 1.0000 | 3949.3 | 0.000 | 1533.8 | 13568 | 13615 |
| ivf-sq8-o2-p64 \* | 0 | 5130 | 1.0000 | 1.0000 | 1.0000 | 5294.7 | 0.000 | 1533.8 | 13568 | 13685 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | ivf-sq8-o2-p1 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-sq8-o2-p2 | 0.0000 | 0.0000 | 0.9800 | 0.0600 | 0.0000 | 0.0000 |
| a10k | ivf-sq8-o2-p4 | 0.0000 | 0.0000 | 0.7700 | 0.2600 | 0.1000 | 0.1000 |
| a10k | ivf-sq8-o2-p8 | 0.0000 | 0.0000 | 0.2500 | 0.6000 | 0.4000 | 0.4000 |
| a10k | ivf-sq8-o2-p16 | 0.0000 | 0.0000 | 0.0000 | 0.9000 | 0.9000 | 0.9000 |
| a10k | ivf-sq8-o2-p32 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |
| a10k | ivf-sq8-o2-p64 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
