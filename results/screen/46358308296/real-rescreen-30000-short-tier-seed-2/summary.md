## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=9f86d8328dd621a6fd83741836961d8787d4cc62, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `8dfa0145736a`

How hard the queries of the checkpoints are: local intrinsic dimension 32.4 (from 100 neighbours), relative contrast 1.270 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier-m1 | 0 | 0 | 0.9880 | 0.9926 | 0.9890 | 2819.7 | 13.931 | 63078.3 | 3571 | 3591 |
| tier-m1-insert | 0 | 0 | 0.9840 | 0.9920 | 0.9900 | 2891.7 | 1.953 | 12635.7 | 3591 | 3612 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | tier-m1 | 0.0000 | 0.0000 | 0.0200 | 0.8400 | 0.7000 | 0.7000 |
| a30k | tier-m1-insert | 0.0000 | 0.0000 | 0.0400 | 0.8200 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
