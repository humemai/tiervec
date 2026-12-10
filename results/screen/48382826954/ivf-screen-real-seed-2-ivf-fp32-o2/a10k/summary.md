## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `c3a665c7b4fe`

How hard the queries of the checkpoints are: local intrinsic dimension 34.4 (from 100 neighbours), relative contrast 1.214 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o2-p1 \* | 0 | 5086 | 0.4750 | 0.5203 | 0.5350 | 469.9 | 0.000 | 2522.7 | 9885 | 9892 |
| ivf-fp32-o2-p2 \* | 0 | 5086 | 0.6200 | 0.6487 | 0.6400 | 543.2 | 0.000 | 2522.7 | 9885 | 9885 |
| ivf-fp32-o2-p4 \* | 0 | 5086 | 0.7300 | 0.7576 | 0.7560 | 683.1 | 0.000 | 2522.7 | 9885 | 9916 |
| ivf-fp32-o2-p8 \* | 0 | 5086 | 0.8120 | 0.8426 | 0.8560 | 950.2 | 0.000 | 2522.7 | 9885 | 9912 |
| ivf-fp32-o2-p16 \* | 0 | 5086 | 0.8890 | 0.9067 | 0.9210 | 1471.1 | 0.000 | 2522.7 | 9885 | 9885 |
| ivf-fp32-o2-p32 \* | 0 | 5086 | 0.9370 | 0.9517 | 0.9620 | 2486.7 | 0.000 | 2522.7 | 9885 | 10005 |
| ivf-fp32-o2-p64 \* | 0 | 5086 | 0.9720 | 0.9793 | 0.9880 | 4440.9 | 0.000 | 2522.7 | 9885 | 9885 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | ivf-fp32-o2-p1 | 0.0000 | 0.0000 | 0.9000 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o2-p2 | 0.0000 | 0.0000 | 0.7800 | 0.0800 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o2-p4 | 0.0000 | 0.0000 | 0.6600 | 0.1800 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o2-p8 | 0.0000 | 0.0000 | 0.4800 | 0.2400 | 0.1000 | 0.1000 |
| a10k | ivf-fp32-o2-p16 | 0.0000 | 0.0000 | 0.3300 | 0.4000 | 0.2000 | 0.2000 |
| a10k | ivf-fp32-o2-p32 | 0.0000 | 0.0000 | 0.1900 | 0.6200 | 0.4000 | 0.4000 |
| a10k | ivf-fp32-o2-p64 | 0.0000 | 0.0000 | 0.0600 | 0.7400 | 0.6000 | 0.6000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
