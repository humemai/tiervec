## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=9754ef8a79672a3fa3df8f826a6d39033cd40c1e, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### p20: 50 x 20 rows, runbook `6dabc7da6ae5`

How hard the queries of the checkpoints are: local intrinsic dimension 9.8 (from 19 neighbours), relative contrast 0.935 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 140 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 30420 | 30381 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 39122 |
| tier-insert | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 39120 |
| tier-m1 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 39191 |
| tier-m1-insert | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 39274 |
| graph-a10 \* | 0 | 140 | 1.0000 | 1.0000 | 1.0000 | 23.0 | 1.000 | 79.0 | 158512 | 159526 |
| graph-a12 \* | 0 | 140 | 1.0000 | 1.0000 | 1.0000 | 23.1 | 1.000 | 143.5 | 158535 | 159549 |

### p200: 20 x 200 rows, runbook `d95f76ee9e67`

How hard the queries of the checkpoints are: local intrinsic dimension 7.4 (from 100 neighbours), relative contrast 1.517 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 549 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 14871 | 14921 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18545 |
| tier-insert | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18723 |
| tier-m1 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18706 |
| tier-m1-insert | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18728 |
| graph-a10 \* | 0 | 549 | 1.0000 | 1.0000 | 1.0000 | 238.2 | 1.000 | 1611.6 | 16079 | 16183 |
| graph-a12 \* | 0 | 549 | 0.9773 | 0.9955 | 1.0000 | 225.6 | 1.000 | 5561.5 | 16089 | 16193 |

### p2000: 5 x 2000 rows, runbook `cece128346b5`

How hard the queries of the checkpoints are: local intrinsic dimension 68.1 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1045 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6253 | 7301 |
| tier | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1559.1 | 1.368 | 1388.6 | 6510 | 6613 |
| tier-insert | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1559.1 | 1.368 | 1388.6 | 6510 | 6668 |
| tier-m1 | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1559.2 | 1.568 | 1649.5 | 6510 | 6646 |
| tier-m1-insert | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1559.2 | 1.368 | 1388.8 | 6510 | 6599 |
| graph-a10 \* | 0 | 1045 | 0.9980 | 0.9994 | 0.9990 | 444.9 | 1.000 | 2864.7 | 5009 | 5022 |
| graph-a12 \* | 0 | 1045 | 0.5810 | 0.7694 | 0.8345 | 381.3 | 1.000 | 7910.8 | 5018 | 5031 |

### a10k: 1 x 10000 rows, runbook `7228cd10eb08`

How hard the queries of the checkpoints are: local intrinsic dimension 103.4 (from 100 neighbours), relative contrast 1.599 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1015 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6535 |
| tier | 0 | 0 | 0.9980 | 0.9991 | 1.0000 | 5326.5 | 2.677 | 3131.0 | 4403 | 5681 |
| tier-insert | 0 | 0 | 0.9980 | 0.9991 | 1.0000 | 5326.5 | 2.677 | 3131.0 | 4403 | 5680 |
| tier-m1 | 0 | 0 | 0.9530 | 0.9851 | 0.9880 | 2013.2 | 5.140 | 11744.4 | 4147 | 4432 |
| tier-m1-insert | 0 | 0 | 0.9430 | 0.9748 | 0.9870 | 1964.1 | 1.852 | 6204.1 | 4176 | 4471 |
| graph-a10 \* | 0 | 1015 | 0.9530 | 0.9747 | 0.9830 | 1218.4 | 1.000 | 5256.9 | 4067 | 4071 |
| graph-a12 \* | 0 | 1015 | 0.8640 | 0.9176 | 0.9140 | 1008.3 | 1.000 | 10953.6 | 4071 | 4078 |

No failure.
