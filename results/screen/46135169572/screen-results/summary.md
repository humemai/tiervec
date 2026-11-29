## Agent-memory benchmark, preset screen

Seed 1, 768 dimensions, write mix, generated data with latent 768. commit=86d0138b008b95dc5a274660e69dfa4a7169145f, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p20: 50 x 20 rows, runbook `6dabc7da6ae5`

How hard the queries of the checkpoints are: local intrinsic dimension 9.8 (from 19 neighbours), relative contrast 0.935 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 140 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 30420 | 30407 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 39369 |
| graph-a10 \* | 0 | 140 | 1.0000 | 1.0000 | 1.0000 | 23.0 | 1.000 | 79.0 | 158512 | 159526 |
| graph-a12 \* | 0 | 140 | 1.0000 | 1.0000 | 1.0000 | 23.1 | 1.000 | 138.3 | 158535 | 159593 |
| jvector \* † | 0 | 140 | 0.8740 | 0.9091 | 0.8785 | 19.9 | 1.000 | 302.4 | 4075 | 181 |
| jvector-a10 \* † | 0 | 140 | 0.8765 | 0.9134 | 0.8850 | 20.0 | 1.000 | 61.1 | 4075 | 378 |
| lucene | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 38.7 | 0.000 | 0.0 | 4167 | 11816 |
| lucene-int8 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 58.7 | 0.000 | 0.0 | 5800 | 14699 |

### p200: 20 x 200 rows, runbook `d95f76ee9e67`

How hard the queries of the checkpoints are: local intrinsic dimension 7.4 (from 100 neighbours), relative contrast 1.517 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 549 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 14871 | 14984 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18590 |
| graph-a10 \* | 0 | 549 | 1.0000 | 1.0000 | 1.0000 | 238.2 | 1.000 | 1611.6 | 16079 | 16183 |
| graph-a12 \* | 0 | 549 | 1.0000 | 1.0000 | 1.0000 | 244.1 | 1.000 | 7332.9 | 16093 | 16197 |
| jvector \* † | 0 | 549 | 1.0000 | 1.0000 | 1.0000 | 217.4 | 1.000 | 6335.4 | 3889 | 24 |
| jvector-a10 \* † | 0 | 549 | 0.9987 | 0.9994 | 0.9995 | 207.7 | 1.000 | 714.2 | 3889 | 45 |
| lucene | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 203.0 | 0.000 | 0.0 | 3514 | 4448 |
| lucene-int8 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 302.6 | 0.000 | 0.0 | 4425 | 5787 |

### p2000: 5 x 2000 rows, runbook `cece128346b5`

How hard the queries of the checkpoints are: local intrinsic dimension 68.1 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1045 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6253 | 7301 |
| tier | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1559.1 | 1.368 | 1388.6 | 6508 | 6639 |
| graph-a10 \* | 0 | 1045 | 0.9980 | 0.9994 | 0.9990 | 444.9 | 1.000 | 2864.7 | 5009 | 5022 |
| graph-a12 \* | 0 | 1045 | 0.9990 | 0.9998 | 0.9990 | 442.2 | 1.000 | 10294.9 | 5020 | 5034 |
| jvector \* † | 0 | 1045 | 0.9620 | 0.9845 | 0.9620 | 409.2 | 1.000 | 5747.9 | 4161 | 8 |
| jvector-a10 \* † | 0 | 1045 | 0.9610 | 0.9844 | 0.9610 | 409.4 | 1.000 | 1423.0 | 4161 | 4 |
| lucene | 0 | 0 | 0.9995 | 0.9999 | 0.9995 | 763.7 | 3.887 | 5793.7 | 3535 | 3689 |
| lucene-int8 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 819.6 | 3.950 | 5922.4 | 4149 | 4336 |

### a10k: 1 x 10000 rows, runbook `7228cd10eb08`

How hard the queries of the checkpoints are: local intrinsic dimension 103.4 (from 100 neighbours), relative contrast 1.599 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1015 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6535 |
| tier | 0 | 0 | 0.9980 | 0.9991 | 1.0000 | 5326.5 | 2.677 | 3131.0 | 4398 | 5664 |
| graph-a10 \* | 0 | 1015 | 0.9530 | 0.9747 | 0.9830 | 1218.4 | 1.000 | 5256.9 | 4067 | 4071 |
| graph-a12 \* | 0 | 1015 | 0.9500 | 0.9743 | 0.9850 | 1261.1 | 1.000 | 13228.3 | 4072 | 4076 |
| jvector \* † | 0 | 1015 | 0.9500 | 0.9748 | 0.9660 | 1279.0 | 1.000 | 6728.0 | 4211 | 0 |
| jvector-a10 \* † | 0 | 1015 | 0.9560 | 0.9732 | 0.9800 | 1247.9 | 1.000 | 3006.1 | 4211 | -0 |
| lucene | 0 | 0 | 0.9870 | 0.9926 | 0.9950 | 1952.3 | 5.817 | 9314.7 | 3185 | 3254 |
| lucene-int8 | 0 | 0 | 0.9850 | 0.9933 | 0.9880 | 2002.6 | 5.832 | 9237.0 | 4081 | 4149 |

No failure.
