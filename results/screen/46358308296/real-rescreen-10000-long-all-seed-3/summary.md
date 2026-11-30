## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=9f86d8328dd621a6fd83741836961d8787d4cc62, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `4bb8a41e30e8`

How hard the queries of the checkpoints are: local intrinsic dimension 35.0 (from 100 neighbours), relative contrast 1.212 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| rebuild \* | 0 | 5129 | 0.9880 | 0.9938 | 0.9930 | 1561.8 | 1.000 | 3987.0 | 3392 | 9952 |
| graph-a10 \* | 0 | 5129 | 0.9870 | 0.9944 | 0.9970 | 1816.7 | 1.000 | 9226.1 | 4071 | 4074 |
| graph-a12 \* | 0 | 5129 | 0.9890 | 0.9951 | 0.9980 | 1854.0 | 1.000 | 18192.9 | 4071 | 4075 |
| tier-m1 | 0 | 0 | 0.9930 | 0.9956 | 0.9960 | 2742.7 | 5.624 | 20231.8 | 3798 | 4082 |
| tier-m1-insert | 0 | 0 | 0.9910 | 0.9946 | 0.9960 | 2759.4 | 1.915 | 10120.7 | 3814 | 4098 |
| tier-m1-insert-a12 | 0 | 0 | 0.9920 | 0.9947 | 0.9950 | 2790.6 | 1.915 | 20662.0 | 3814 | 4098 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | rebuild | 0.0000 | 0.0000 | 0.0300 | 0.8400 | 0.7000 | 0.7000 |
| a10k | graph-a10 | 0.0000 | 0.0000 | 0.0500 | 0.8000 | 0.8000 | 0.8000 |
| a10k | graph-a12 | 0.0000 | 0.0001 | 0.0400 | 0.8200 | 0.8000 | 0.8000 |
| a10k | tier-m1 | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | tier-m1-insert | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | tier-m1-insert-a12 | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
