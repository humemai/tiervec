## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=bd61d0c85c259cd14c0f6cc083ec78309a45c08e, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `8be6237aa630`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.596 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| rebuild \* | 0 | 5130 | 0.9480 | 0.9793 | 0.9790 | 1114.6 | 1.000 | 2418.4 | 3375 | 9982 |
| graph-a10 \* | 0 | 5130 | 0.9200 | 0.9700 | 0.9730 | 1211.5 | 1.000 | 6544.4 | 4066 | 4069 |
| graph-a10-low \* | 0 | 5130 | 0.9200 | 0.9704 | 0.9720 | 1216.6 | 1.000 | 7093.4 | 4066 | 4070 |
| graph-a10-fallen \* | 0 | 5130 | 0.9200 | 0.9699 | 0.9730 | 1211.5 | 1.000 | 6547.2 | 4066 | 4069 |
| graph-a11 \* | 0 | 5130 | 0.9260 | 0.9741 | 0.9810 | 1267.4 | 1.000 | 15908.9 | 4071 | 4074 |
| graph-a12 \* | 0 | 5130 | 0.9260 | 0.9733 | 0.9770 | 1258.3 | 1.000 | 17523.4 | 4071 | 4074 |
| graph-a12-low \* | 0 | 5130 | 0.9260 | 0.9733 | 0.9770 | 1258.3 | 1.000 | 17523.8 | 4071 | 4074 |
| graph-a12-fallen \* | 0 | 5130 | 0.9260 | 0.9733 | 0.9770 | 1258.3 | 1.000 | 17523.5 | 4071 | 4074 |

No failure.
