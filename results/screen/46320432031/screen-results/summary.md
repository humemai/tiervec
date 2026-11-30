## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=8320a1a03048367ee984f2b2c521c3be83ed0752, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `8be6237aa630`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.596 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| graph-a10 \* | 0 | 5130 | 0.9200 | 0.9700 | 0.9730 | 1211.5 | 1.000 | 6544.4 | 4066 | 4136 |
| graph-a10-out \* | 0 | 5130 | 0.9470 | 0.9753 | 0.9750 | 1280.6 | 1.000 | 6106.2 | 4079 | 4083 |
| graph-a10-out1 \* | 0 | 5130 | 0.9490 | 0.9752 | 0.9740 | 1332.6 | 1.000 | 6245.1 | 4079 | 4083 |
| rebuild \* | 0 | 5130 | 0.9480 | 0.9793 | 0.9790 | 1114.6 | 1.000 | 2418.4 | 3375 | 9985 |

No failure.
