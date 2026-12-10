## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `8dfa0145736a`

How hard the queries of the checkpoints are: local intrinsic dimension 32.4 (from 100 neighbours), relative contrast 1.270 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| hnsw-sq8-ef10 | 0 | 0 | 0.7980 | 0.8406 | 0.7980 | 1467.7 | 13.931 | 63078.3 | 4203 | 4277 |
| hnsw-sq8-ef20 | 0 | 0 | 0.8850 | 0.9185 | 0.8850 | 1653.6 | 13.931 | 63078.3 | 4203 | 4278 |
| hnsw-sq8-ef50 | 0 | 0 | 0.9600 | 0.9756 | 0.9600 | 2160.8 | 13.931 | 63078.3 | 4203 | 4317 |
| hnsw-sq8-ef100 | 0 | 0 | 0.9880 | 0.9927 | 0.9890 | 2920.2 | 13.931 | 63078.3 | 4203 | 4295 |
| hnsw-sq8-ef200 | 0 | 0 | 0.9950 | 0.9981 | 0.9970 | 4267.7 | 13.931 | 63078.3 | 4203 | 4281 |
| hnsw-sq8-ef400 | 0 | 0 | 0.9960 | 0.9990 | 0.9980 | 6603.9 | 13.931 | 63078.3 | 4203 | 4318 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | hnsw-sq8-ef10 | 0.0006 | 0.0015 | 0.5100 | 0.2000 | 0.0000 | 0.0000 |
| a30k | hnsw-sq8-ef20 | 0.0000 | 0.0002 | 0.2800 | 0.4600 | 0.0000 | 0.0000 |
| a30k | hnsw-sq8-ef50 | 0.0000 | 0.0000 | 0.0900 | 0.6600 | 0.4000 | 0.4000 |
| a30k | hnsw-sq8-ef100 | 0.0000 | 0.0000 | 0.0200 | 0.8400 | 0.7000 | 0.7000 |
| a30k | hnsw-sq8-ef200 | 0.0000 | 0.0000 | 0.0100 | 0.9000 | 0.8000 | 0.8000 |
| a30k | hnsw-sq8-ef400 | 0.0000 | 0.0000 | 0.0100 | 0.9200 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
