## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=9f86d8328dd621a6fd83741836961d8787d4cc62, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `327b80f554b3`

How hard the queries of the checkpoints are: local intrinsic dimension 34.7 (from 100 neighbours), relative contrast 1.215 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| rebuild \* | 0 | 5103 | 0.9920 | 0.9951 | 0.9930 | 1561.3 | 1.000 | 3986.5 | 3392 | 9975 |
| graph-a10 \* | 0 | 5103 | 0.9900 | 0.9945 | 0.9940 | 1814.6 | 1.000 | 9246.0 | 4070 | 4073 |
| graph-a12 \* | 0 | 5103 | 0.9910 | 0.9950 | 0.9950 | 1852.5 | 1.000 | 18241.8 | 4070 | 4073 |
| tier-m1 | 0 | 0 | 0.9920 | 0.9967 | 0.9940 | 2640.0 | 5.624 | 20232.9 | 3725 | 4018 |
| tier-m1-insert | 0 | 0 | 0.9920 | 0.9962 | 0.9920 | 2657.2 | 1.917 | 10140.7 | 3740 | 4032 |
| tier-m1-insert-a12 | 0 | 0 | 0.9940 | 0.9963 | 0.9950 | 2689.7 | 1.917 | 20697.3 | 3740 | 4032 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | rebuild | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | graph-a10 | 0.0000 | 0.0000 | 0.0200 | 0.8400 | 0.7000 | 0.7000 |
| a10k | graph-a12 | 0.0000 | 0.0000 | 0.0200 | 0.8600 | 0.7000 | 0.7000 |
| a10k | tier-m1 | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | tier-m1-insert | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | tier-m1-insert-a12 | 0.0000 | 0.0000 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
