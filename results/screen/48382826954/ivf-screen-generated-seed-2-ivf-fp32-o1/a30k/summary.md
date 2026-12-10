## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `31c54255ec09`

How hard the queries of the checkpoints are: local intrinsic dimension 120.5 (from 100 neighbours), relative contrast 1.607 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o1-p1 \* | 0 | 3076 | 0.0660 | 0.0935 | 0.0880 | 923.1 | 0.000 | 39432.4 | 5280 | 5340 |
| ivf-fp32-o1-p2 \* | 0 | 3076 | 0.1240 | 0.1722 | 0.1610 | 1162.4 | 0.000 | 39432.4 | 5280 | 5315 |
| ivf-fp32-o1-p4 \* | 0 | 3076 | 0.2480 | 0.2994 | 0.2800 | 1617.4 | 0.000 | 39432.4 | 5280 | 5340 |
| ivf-fp32-o1-p8 \* | 0 | 3076 | 0.4110 | 0.4801 | 0.4590 | 2347.8 | 0.000 | 39432.4 | 5280 | 5348 |
| ivf-fp32-o1-p16 \* | 0 | 3076 | 0.6430 | 0.7013 | 0.6910 | 3384.6 | 0.000 | 39432.4 | 5280 | 5303 |
| ivf-fp32-o1-p32 \* | 0 | 3076 | 0.8590 | 0.8877 | 0.8790 | 4473.6 | 0.000 | 39432.4 | 5280 | 5357 |
| ivf-fp32-o1-p64 \* | 0 | 3076 | 0.9680 | 0.9833 | 0.9870 | 5302.9 | 0.000 | 39432.4 | 5280 | 5327 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-fp32-o1-p1 | 0.0000 | 0.0001 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p2 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p4 | 0.0000 | 0.0000 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p8 | 0.0000 | 0.0000 | 1.0000 | 0.0800 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p16 | 0.0000 | 0.0000 | 0.9000 | 0.2600 | 0.2000 | 0.2000 |
| a30k | ivf-fp32-o1-p32 | 0.0000 | 0.0000 | 0.4600 | 0.5000 | 0.3000 | 0.3000 |
| a30k | ivf-fp32-o1-p64 | 0.0000 | 0.0000 | 0.0600 | 0.8000 | 0.7000 | 0.7000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
