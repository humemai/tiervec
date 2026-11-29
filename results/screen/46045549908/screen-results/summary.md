## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=d342987a2862c4de5623cb19c272ec7ba0a222c6, jdk=25.0.5+8-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### a10k: 1 x 10000 rows, runbook `d623f244ea23`

How hard the queries of the checkpoints are: local intrinsic dimension 124.0 (from 100 neighbours), relative contrast 1.315 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1019 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6532 |
| tier | 0 | 0 | 0.9850 | 0.9990 | 6732.1 | 2.484 | 4043.0 | 4531 | 5810 |
| graph-a10 \* | 0 | 1019 | 0.7750 | 0.8550 | 2080.7 | 1.000 | 8694.9 | 4067 | 4071 |
| tier-m1 | 0 | 0 | 0.7750 | 0.9260 | 2880.4 | 4.843 | 21015.9 | 4409 | 4705 |

No failure.
