## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=01911975c9f92f072eb1790a94203effff5fccdf, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a10k: 1 x 10000 rows, runbook `8be6237aa630`

How hard the queries of the checkpoints are: local intrinsic dimension 101.9 (from 100 neighbours), relative contrast 1.596 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| graph-a10 \* | 0 | 5130 | 0.9200 | 0.9700 | 0.9730 | 1211.5 | 1.000 | 6544.4 | 4066 | 4159 |
| graph-a12 \* | 0 | 5130 | 0.9260 | 0.9733 | 0.9770 | 1258.3 | 1.000 | 17523.4 | 4071 | 4074 |
| rebuild \* | 0 | 5130 | 0.9480 | 0.9793 | 0.9790 | 1114.6 | 1.000 | 2418.4 | 3375 | 9985 |
| tier-m1 | 0 | 0 | 0.9480 | 0.9850 | 0.9830 | 2143.3 | 5.624 | 12507.5 | 3785 | 4077 |
| tier-m1-insert | 0 | 0 | 0.9480 | 0.9810 | 0.9800 | 2081.7 | 1.916 | 8201.0 | 3814 | 4106 |

No failure.
