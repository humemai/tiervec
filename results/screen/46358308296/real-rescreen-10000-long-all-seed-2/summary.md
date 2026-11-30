## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=9f86d8328dd621a6fd83741836961d8787d4cc62, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `c3a665c7b4fe`

How hard the queries of the checkpoints are: local intrinsic dimension 34.4 (from 100 neighbours), relative contrast 1.214 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| rebuild \* | 0 | 5086 | 0.9890 | 0.9951 | 0.9950 | 1558.4 | 1.000 | 3989.2 | 3392 | 9954 |
| graph-a10 \* | 0 | 5086 | 0.9900 | 0.9951 | 0.9960 | 1807.1 | 1.000 | 9252.8 | 4070 | 4073 |
| graph-a12 \* | 0 | 5086 | 0.9900 | 0.9956 | 0.9960 | 1846.5 | 1.000 | 18254.9 | 4070 | 4115 |
| tier-m1 | 0 | 0 | 0.9920 | 0.9967 | 0.9960 | 2691.8 | 5.627 | 20255.8 | 3760 | 4054 |
| tier-m1-insert | 0 | 0 | 0.9930 | 0.9963 | 0.9950 | 2708.5 | 1.916 | 10140.4 | 3776 | 4069 |
| tier-m1-insert-a12 | 0 | 0 | 0.9940 | 0.9967 | 0.9950 | 2742.3 | 1.916 | 20686.3 | 3776 | 4070 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a10k | rebuild | 0.0000 | 0.0000 | 0.0200 | 0.8600 | 0.8000 | 0.8000 |
| a10k | graph-a10 | 0.0000 | 0.0000 | 0.0200 | 0.8600 | 0.8000 | 0.8000 |
| a10k | graph-a12 | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a10k | tier-m1 | 0.0000 | 0.0000 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a10k | tier-m1-insert | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.7000 | 0.7000 |
| a10k | tier-m1-insert-a12 | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
