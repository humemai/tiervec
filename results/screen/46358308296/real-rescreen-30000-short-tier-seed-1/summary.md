## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=9f86d8328dd621a6fd83741836961d8787d4cc62, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `4943e4c8a9b8`

How hard the queries of the checkpoints are: local intrinsic dimension 32.1 (from 100 neighbours), relative contrast 1.273 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier-m1 | 0 | 0 | 0.9890 | 0.9928 | 0.9910 | 2753.3 | 13.932 | 62899.6 | 3558 | 3574 |
| tier-m1-insert | 0 | 0 | 0.9870 | 0.9935 | 0.9950 | 2828.2 | 1.954 | 12620.5 | 3578 | 3600 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | tier-m1 | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |
| a30k | tier-m1-insert | 0.0000 | 0.0000 | 0.0100 | 0.8800 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
