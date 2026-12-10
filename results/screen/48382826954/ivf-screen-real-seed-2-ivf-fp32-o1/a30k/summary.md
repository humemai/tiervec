## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `8dfa0145736a`

How hard the queries of the checkpoints are: local intrinsic dimension 32.4 (from 100 neighbours), relative contrast 1.270 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o1-p1 \* | 0 | 3044 | 0.4090 | 0.4440 | 0.4280 | 660.0 | 0.000 | 4610.0 | 5023 | 5031 |
| ivf-fp32-o1-p2 \* | 0 | 3044 | 0.5530 | 0.5802 | 0.5600 | 740.6 | 0.000 | 4610.0 | 5023 | 5035 |
| ivf-fp32-o1-p4 \* | 0 | 3044 | 0.6550 | 0.6922 | 0.6550 | 892.8 | 0.000 | 4610.0 | 5023 | 5080 |
| ivf-fp32-o1-p8 \* | 0 | 3044 | 0.7580 | 0.7910 | 0.7580 | 1191.8 | 0.000 | 4610.0 | 5023 | 5072 |
| ivf-fp32-o1-p16 \* | 0 | 3044 | 0.8360 | 0.8639 | 0.8360 | 1768.8 | 0.000 | 4610.0 | 5023 | 5076 |
| ivf-fp32-o1-p32 \* | 0 | 3044 | 0.8940 | 0.9156 | 0.8940 | 2910.1 | 0.000 | 4610.0 | 5023 | 5057 |
| ivf-fp32-o1-p64 \* | 0 | 3044 | 0.9350 | 0.9541 | 0.9350 | 5084.1 | 0.000 | 4610.0 | 5023 | 5100 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-fp32-o1-p1 | 0.0000 | 0.0000 | 0.9200 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p2 | 0.0000 | 0.0000 | 0.8400 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p4 | 0.0000 | 0.0000 | 0.6800 | 0.0600 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p8 | 0.0000 | 0.0000 | 0.5700 | 0.1800 | 0.1000 | 0.1000 |
| a30k | ivf-fp32-o1-p16 | 0.0000 | 0.0000 | 0.4100 | 0.3400 | 0.2000 | 0.2000 |
| a30k | ivf-fp32-o1-p32 | 0.0000 | 0.0000 | 0.2900 | 0.5000 | 0.4000 | 0.4000 |
| a30k | ivf-fp32-o1-p64 | 0.0000 | 0.0000 | 0.1900 | 0.6400 | 0.5000 | 0.5000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
