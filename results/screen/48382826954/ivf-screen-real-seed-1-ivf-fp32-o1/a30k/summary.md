## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `4943e4c8a9b8`

How hard the queries of the checkpoints are: local intrinsic dimension 32.1 (from 100 neighbours), relative contrast 1.273 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| ivf-fp32-o1-p1 \* | 0 | 3045 | 0.3830 | 0.4384 | 0.4760 | 598.9 | 0.000 | 2621.7 | 5003 | 5020 |
| ivf-fp32-o1-p2 \* | 0 | 3045 | 0.4970 | 0.5659 | 0.5890 | 707.3 | 0.000 | 2621.7 | 5003 | 5002 |
| ivf-fp32-o1-p4 \* | 0 | 3045 | 0.6280 | 0.6759 | 0.6930 | 908.2 | 0.000 | 2621.7 | 5003 | 5002 |
| ivf-fp32-o1-p8 \* | 0 | 3045 | 0.7470 | 0.7714 | 0.7830 | 1302.6 | 0.000 | 2621.7 | 5003 | 5030 |
| ivf-fp32-o1-p16 \* | 0 | 3045 | 0.8280 | 0.8468 | 0.8510 | 2081.6 | 0.000 | 2621.7 | 5003 | 5036 |
| ivf-fp32-o1-p32 \* | 0 | 3045 | 0.8800 | 0.9003 | 0.8970 | 3570.7 | 0.000 | 2621.7 | 5003 | 5008 |
| ivf-fp32-o1-p64 \* | 0 | 3045 | 0.9360 | 0.9507 | 0.9480 | 6387.1 | 0.000 | 2621.7 | 5003 | 5046 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | ivf-fp32-o1-p1 | 0.0000 | 0.0000 | 0.9100 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p2 | 0.0000 | 0.0000 | 0.8300 | 0.0000 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p4 | 0.0000 | 0.0000 | 0.7300 | 0.0800 | 0.0000 | 0.0000 |
| a30k | ivf-fp32-o1-p8 | 0.0000 | 0.0000 | 0.6000 | 0.1800 | 0.1000 | 0.1000 |
| a30k | ivf-fp32-o1-p16 | 0.0000 | 0.0000 | 0.4400 | 0.3200 | 0.1000 | 0.1000 |
| a30k | ivf-fp32-o1-p32 | 0.0000 | 0.0000 | 0.3200 | 0.4600 | 0.3000 | 0.3000 |
| a30k | ivf-fp32-o1-p64 | 0.0000 | 0.0000 | 0.1800 | 0.6000 | 0.3000 | 0.3000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
