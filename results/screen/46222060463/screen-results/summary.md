## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=c7ea44db64929721f81953d7512ce9637be3b572, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a100k: 1 x 100000 rows, runbook `4efc3c5981db`

How hard the queries of the checkpoints are: local intrinsic dimension 137.0 (from 100 neighbours), relative contrast 1.622 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier-reopen | 0 | 0 | 0.8920 | 0.9158 | 0.9370 | 12876.6 | 4.746 | 17754.4 | 3864 | 4205 |
| tier-mapped | 0 | 0 | 0.8920 | 0.9158 | 0.9370 | 12876.6 | 4.746 | 17754.4 | 271 | 263 |
| tier-sq8-mapped | 0 | 0 | 0.8910 | 0.9172 | 0.9370 | 13586.3 | 4.746 | 17754.4 | 1184 | 1299 |

No failure.
