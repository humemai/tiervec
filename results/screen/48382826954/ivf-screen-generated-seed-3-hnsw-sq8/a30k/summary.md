## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `86c20fb05b95`

How hard the queries of the checkpoints are: local intrinsic dimension 120.7 (from 100 neighbours), relative contrast 1.605 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| hnsw-sq8-ef10 | 0 | 0 | 0.2960 | 0.4077 | 0.4060 | 1474.9 | 13.928 | 59233.1 | 4188 | 4271 |
| hnsw-sq8-ef20 | 0 | 0 | 0.4400 | 0.5601 | 0.5580 | 1711.9 | 13.928 | 59233.1 | 4188 | 4303 |
| hnsw-sq8-ef50 | 0 | 0 | 0.6560 | 0.7686 | 0.7840 | 2257.2 | 13.928 | 59233.1 | 4188 | 4299 |
| hnsw-sq8-ef100 | 0 | 0 | 0.8130 | 0.8978 | 0.8950 | 2943.5 | 13.928 | 59233.1 | 4188 | 4285 |
| hnsw-sq8-ef200 | 0 | 0 | 0.9310 | 0.9706 | 0.9740 | 3852.2 | 13.928 | 59233.1 | 4188 | 4273 |
| hnsw-sq8-ef400 | 0 | 0 | 0.9790 | 0.9955 | 0.9980 | 4878.7 | 13.928 | 59233.1 | 4188 | 4295 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | hnsw-sq8-ef10 | 0.2159 | 0.3608 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | hnsw-sq8-ef20 | 0.1262 | 0.2498 | 1.0000 | 0.0800 | 0.0000 | 0.0000 |
| a30k | hnsw-sq8-ef50 | 0.0462 | 0.1251 | 0.9000 | 0.2800 | 0.0000 | 0.0000 |
| a30k | hnsw-sq8-ef100 | 0.0175 | 0.0555 | 0.5500 | 0.5200 | 0.0000 | 0.0000 |
| a30k | hnsw-sq8-ef200 | 0.0046 | 0.0223 | 0.1400 | 0.7000 | 0.7000 | 0.7000 |
| a30k | hnsw-sq8-ef400 | 0.0016 | 0.0052 | 0.0200 | 0.8600 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
