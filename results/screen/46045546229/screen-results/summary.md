## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=d342987a2862c4de5623cb19c272ec7ba0a222c6, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### a10k: 1 x 10000 rows, runbook `520ebd5842e1`

How hard the queries of the checkpoints are: local intrinsic dimension 114.1 (from 100 neighbours), relative contrast 1.507 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1042 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6532 |
| tier | 0 | 0 | 0.9950 | 0.9990 | 5377.9 | 2.644 | 3308.4 | 4019 | 5659 |
| graph-a10 \* | 0 | 1042 | 0.8560 | 0.9390 | 1657.8 | 1.000 | 7052.0 | 4067 | 4070 |
| tier-m1 | 0 | 0 | 0.8560 | 0.9520 | 2576.7 | 5.141 | 16278.4 | 3669 | 3968 |

No failure.
