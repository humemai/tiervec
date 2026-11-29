## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=c7ea44db64929721f81953d7512ce9637be3b572, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a100k: 1 x 100000 rows, runbook `4f33b098394c`

How hard the queries of the checkpoints are: local intrinsic dimension 137.0 (from 100 neighbours), relative contrast 1.626 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier-reopen | 0 | 0 | 0.9060 | 0.9198 | 0.9170 | 12758.6 | 4.842 | 17719.3 | 3855 | 4200 |
| tier-mapped | 0 | 0 | 0.9060 | 0.9198 | 0.9170 | 12758.6 | 4.842 | 17719.3 | 266 | 258 |
| tier-sq8-mapped | 0 | 0 | 0.9070 | 0.9198 | 0.9190 | 13463.4 | 4.842 | 17719.3 | 1178 | 1294 |

No failure.
