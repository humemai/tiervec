## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `327b80f554b3`

How hard the queries of the checkpoints are: local intrinsic dimension 34.7 (from 100 neighbours), relative contrast 1.215 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o1-p1 \* | 0 | 5103 | 0.3400 | 0.3853 | 0.3940 | 434.2 | 0.000 | 874.4 | 5697 | 5682 |
| ivf-fp32-o1-p2 \* | 0 | 5103 | 0.4770 | 0.5113 | 0.5450 | 467.6 | 0.000 | 874.4 | 5697 | 5697 |
| ivf-fp32-o1-p4 \* | 0 | 5103 | 0.5930 | 0.6343 | 0.6500 | 533.3 | 0.000 | 874.4 | 5697 | 5697 |
| ivf-fp32-o1-p8 \* | 0 | 5103 | 0.7060 | 0.7412 | 0.7650 | 659.1 | 0.000 | 874.4 | 5697 | 5697 |
| ivf-fp32-o1-p16 \* | 0 | 5103 | 0.7940 | 0.8226 | 0.8300 | 897.1 | 0.000 | 874.4 | 5697 | 5697 |
| ivf-fp32-o1-p32 \* | 0 | 5103 | 0.8820 | 0.8964 | 0.8960 | 1368.9 | 0.000 | 874.4 | 5697 | 5697 |
| ivf-fp32-o1-p64 \* | 0 | 5103 | 0.9330 | 0.9462 | 0.9450 | 2275.9 | 0.000 | 874.4 | 5697 | 5697 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | ivf-fp32-o1-p1 | 0.0000 | 0.0000 | 0.9500 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p2 | 0.0000 | 0.0000 | 0.8800 | 0.0000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p4 | 0.0000 | 0.0000 | 0.8300 | 0.0400 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p8 | 0.0000 | 0.0000 | 0.7100 | 0.1000 | 0.0000 | 0.0000 |
| a10k | ivf-fp32-o1-p16 | 0.0000 | 0.0000 | 0.5200 | 0.1800 | 0.1000 | 0.1000 |
| a10k | ivf-fp32-o1-p32 | 0.0000 | 0.0000 | 0.3200 | 0.4000 | 0.2000 | 0.2000 |
| a10k | ivf-fp32-o1-p64 | 0.0000 | 0.0000 | 0.1900 | 0.5800 | 0.3000 | 0.3000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
