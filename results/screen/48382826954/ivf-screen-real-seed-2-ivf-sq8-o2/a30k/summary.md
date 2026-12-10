## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `8dfa0145736a`

How hard the queries of the checkpoints are: local intrinsic dimension 32.4 (from 100 neighbours), relative contrast 1.270 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-sq8-o2-p1 \* | 0 | 3044 | 0.5010 | 0.5680 | 0.5600 | 791.1 | 0.000 | 8394.1 | 12274 | 12357 |
| ivf-sq8-o2-p2 \* | 0 | 3044 | 0.6230 | 0.6896 | 0.6650 | 969.5 | 0.000 | 8394.1 | 12274 | 12359 |
| ivf-sq8-o2-p4 \* | 0 | 3044 | 0.7500 | 0.7985 | 0.7680 | 1301.6 | 0.000 | 8394.1 | 12274 | 12366 |
| ivf-sq8-o2-p8 \* | 0 | 3044 | 0.8410 | 0.8710 | 0.8410 | 1931.6 | 0.000 | 8394.1 | 12274 | 12338 |
| ivf-sq8-o2-p16 \* | 0 | 3044 | 0.9020 | 0.9213 | 0.9020 | 3147.4 | 0.000 | 8394.1 | 12274 | 12332 |
| ivf-sq8-o2-p32 \* | 0 | 3044 | 0.9430 | 0.9555 | 0.9430 | 5524.4 | 0.000 | 8394.1 | 12274 | 12340 |
| ivf-sq8-o2-p64 \* | 0 | 3044 | 0.9650 | 0.9782 | 0.9650 | 10086.1 | 0.000 | 8394.1 | 12274 | 12343 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-sq8-o2-p1 | 0.0000 | 0.0000 | 0.8500 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p2 | 0.0000 | 0.0000 | 0.8100 | 0.0400 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p4 | 0.0000 | 0.0000 | 0.6000 | 0.2000 | 0.0000 | 0.0000 |
| a30k | ivf-sq8-o2-p8 | 0.0000 | 0.0000 | 0.4200 | 0.3600 | 0.2000 | 0.2000 |
| a30k | ivf-sq8-o2-p16 | 0.0000 | 0.0000 | 0.2700 | 0.5000 | 0.3000 | 0.3000 |
| a30k | ivf-sq8-o2-p32 | 0.0000 | 0.0000 | 0.1600 | 0.6000 | 0.4000 | 0.4000 |
| a30k | ivf-sq8-o2-p64 | 0.0000 | 0.0000 | 0.0800 | 0.7000 | 0.4000 | 0.4000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
