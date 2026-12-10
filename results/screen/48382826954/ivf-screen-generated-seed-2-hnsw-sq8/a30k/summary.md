## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=22a00ca148ecab8808a44d115e82bef274ce9867, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a30k: 1 x 30000 rows, runbook `31c54255ec09`

How hard the queries of the checkpoints are: local intrinsic dimension 120.5 (from 100 neighbours), relative contrast 1.607 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| hnsw-sq8-ef10 | 0 | 0 | 0.2960 | 0.4096 | 0.4260 | 1486.4 | 13.930 | 59022.8 | 4189 | 4302 |
| hnsw-sq8-ef20 | 0 | 0 | 0.4240 | 0.5548 | 0.5840 | 1716.6 | 13.930 | 59022.8 | 4189 | 4268 |
| hnsw-sq8-ef50 | 0 | 0 | 0.6550 | 0.7650 | 0.7760 | 2270.3 | 13.930 | 59022.8 | 4189 | 4305 |
| hnsw-sq8-ef100 | 0 | 0 | 0.8100 | 0.8981 | 0.9050 | 2956.5 | 13.930 | 59022.8 | 4189 | 4312 |
| hnsw-sq8-ef200 | 0 | 0 | 0.9150 | 0.9676 | 0.9680 | 3863.7 | 13.930 | 59022.8 | 4189 | 4310 |
| hnsw-sq8-ef400 | 0 | 0 | 0.9710 | 0.9924 | 0.9920 | 4893.4 | 13.930 | 59022.8 | 4189 | 4296 |

### Lost rows and the worst queries

| shape | variant | lostShareFinal | lostShareMax | shareBelow90Max | recallWorst5pctLowest | recallWorst1pctLowest | recallMinQuery |
|---|---|---|---|---|---|---|---|
| a30k | hnsw-sq8-ef10 | 0.2027 | 0.3586 | 1.0000 | 0.0000 | 0.0000 | 0.0000 |
| a30k | hnsw-sq8-ef20 | 0.1162 | 0.2464 | 0.9900 | 0.0400 | 0.0000 | 0.0000 |
| a30k | hnsw-sq8-ef50 | 0.0414 | 0.1179 | 0.8800 | 0.3400 | 0.2000 | 0.2000 |
| a30k | hnsw-sq8-ef100 | 0.0151 | 0.0561 | 0.5700 | 0.5400 | 0.4000 | 0.4000 |
| a30k | hnsw-sq8-ef200 | 0.0043 | 0.0198 | 0.2200 | 0.7000 | 0.7000 | 0.7000 |
| a30k | hnsw-sq8-ef400 | 0.0011 | 0.0057 | 0.0300 | 0.8400 | 0.8000 | 0.8000 |

Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to 10000 rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below 0.9, the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints.

No failure.
