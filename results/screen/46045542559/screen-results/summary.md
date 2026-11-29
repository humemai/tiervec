## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=d342987a2862c4de5623cb19c272ec7ba0a222c6, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### a10k: 1 x 10000 rows, runbook `7228cd10eb08`

How hard the queries of the checkpoints are: local intrinsic dimension 103.4 (from 100 neighbours), relative contrast 1.599 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1015 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6532 |
| tier | 0 | 0 | 0.9980 | 1.0000 | 5326.5 | 2.677 | 3131.0 | 4403 | 5680 |
| graph-a10 \* | 0 | 1015 | 0.9530 | 0.9830 | 1218.4 | 1.000 | 5256.9 | 4067 | 4071 |
| tier-m1 | 0 | 0 | 0.9530 | 0.9880 | 2013.2 | 5.140 | 11744.4 | 4147 | 4442 |

No failure.
