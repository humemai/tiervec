## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `31c54255ec09`

How hard the queries of the checkpoints are: local intrinsic dimension 120.5 (from 100 neighbours), relative contrast 1.607 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-sq8-o2-p1 \* | 0 | 3076 | 0.1500 | 0.1779 | 0.1860 | 1315.3 | 0.000 | 38725.8 | 11136 | 11434 |
| ivf-sq8-o2-p2 \* | 0 | 3076 | 0.2680 | 0.3107 | 0.3440 | 1914.3 | 0.000 | 38725.8 | 11136 | 11434 |
| ivf-sq8-o2-p4 \* | 0 | 3076 | 0.4330 | 0.5059 | 0.5400 | 2999.4 | 0.000 | 38725.8 | 11136 | 11447 |
| ivf-sq8-o2-p8 \* | 0 | 3076 | 0.6800 | 0.7438 | 0.7810 | 4777.4 | 0.000 | 38725.8 | 11136 | 11516 |
| ivf-sq8-o2-p16 \* | 0 | 3076 | 0.8930 | 0.9304 | 0.9330 | 7110.9 | 0.000 | 38725.8 | 11136 | 11476 |
| ivf-sq8-o2-p32 \* | 0 | 3076 | 0.9900 | 0.9959 | 0.9940 | 9058.3 | 0.000 | 38725.8 | 11136 | 11510 |
| ivf-sq8-o2-p64 \* | 0 | 3076 | 1.0000 | 1.0000 | 1.0000 | 10285.1 | 0.000 | 38725.8 | 11136 | 11434 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-sq8-o2-p1 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p2 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p4 | 0.0000 | 0.0000 | 0.9800 | 0.0800 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p8 | 0.0000 | 0.0000 | 0.8100 | 0.2600 | 0.1000 | 0.1000 |
| a30k | ivf-sq8-o2-p16 | 0.0000 | 0.0000 | 0.2500 | 0.4800 | 0.3000 | 0.3000 |
| a30k | ivf-sq8-o2-p32 | 0.0000 | 0.0000 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a30k | ivf-sq8-o2-p64 | 0.0000 | 0.0000 | 0.0000 | 1.0000 | 1.0000 | 1.0000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
