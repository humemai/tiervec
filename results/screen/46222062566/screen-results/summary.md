## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=c7ea44db64929721f81953d7512ce9637be3b572, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### a100k: 1 x 100000 rows, runbook `fd5665dff1b1`

How hard the queries of the checkpoints are: local intrinsic dimension 137.8 (from 100 neighbours), relative contrast 1.617 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier-reopen | 0 | 0 | 0.9200 | 0.9304 | 0.9330 | 12951.9 | 4.778 | 17632.2 | 3860 | 4205 |
| tier-mapped | 0 | 0 | 0.9200 | 0.9304 | 0.9330 | 12951.9 | 4.778 | 17632.2 | 271 | 262 |
| tier-sq8-mapped | 0 | 0 | 0.9180 | 0.9293 | 0.9340 | 13662.9 | 4.778 | 17632.2 | 1182 | 1299 |

No failure.
