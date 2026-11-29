## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=79199be5db69dbfc939a5d8cf150fba3574659d1, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### a10k: 1 x 10000 rows, runbook `7228cd10eb08`

How hard the queries of the checkpoints are: local intrinsic dimension 103.4 (from 100 neighbours), relative contrast 1.599 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| graph-a10 \* | 0 | 1015 | 0.9530 | 0.9747 | 0.9830 | 1218.4 | 1.000 | 5256.9 | 4067 | 4065 |
| graph-a12 \* | 0 | 1015 | 0.8640 | 0.9176 | 0.9140 | 1008.3 | 1.000 | 10953.5 | 4071 | 4075 |
| tier-m1-insert | 0 | 0 | 0.9430 | 0.9748 | 0.9870 | 1964.1 | 1.852 | 6204.1 | 4176 | 4470 |

No failure.
