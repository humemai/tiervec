## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=86d0138b008b95dc5a274660e69dfa4a7169145f, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p20: 50 x 20 rows, runbook `c1b5a3ef9e63`

How hard the queries of the checkpoints are: local intrinsic dimension 9.7 (from 19 neighbours), relative contrast 0.937 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 175 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 30420 | 30407 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 39265 |
| graph-a10 \* | 0 | 175 | 1.0000 | 1.0000 | 1.0000 | 22.9 | 1.000 | 78.3 | 158514 | 159528 |
| graph-a12 \* | 0 | 175 | 1.0000 | 1.0000 | 1.0000 | 22.9 | 1.000 | 137.2 | 158536 | 159980 |
| jvector \* † | 0 | 175 | 0.9169 | 0.9429 | 0.9227 | 20.6 | 1.000 | 313.4 | 4097 | 378 |
| jvector-a10 \* † | 0 | 175 | 0.9235 | 0.9473 | 0.9375 | 20.7 | 1.000 | 63.2 | 4097 | 136 |
| lucene | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 38.9 | 0.000 | 0.0 | 3998 | 10847 |
| lucene-int8 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 58.9 | 0.000 | 0.0 | 5508 | 13313 |

### p200: 20 x 200 rows, runbook `f94906e76707`

How hard the queries of the checkpoints are: local intrinsic dimension 7.4 (from 100 neighbours), relative contrast 1.516 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 534 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 14871 | 14969 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18635 |
| graph-a10 \* | 0 | 534 | 1.0000 | 1.0000 | 1.0000 | 237.3 | 1.000 | 1595.4 | 16078 | 16182 |
| graph-a12 \* | 0 | 534 | 1.0000 | 1.0000 | 1.0000 | 242.9 | 1.000 | 7327.2 | 16094 | 16198 |
| jvector \* † | 0 | 534 | 1.0000 | 1.0000 | 1.0000 | 216.5 | 1.000 | 6293.3 | 3912 | 17 |
| jvector-a10 \* † | 0 | 534 | 0.9988 | 0.9996 | 1.0000 | 207.2 | 1.000 | 712.8 | 3912 | 29 |
| lucene | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 202.9 | 0.000 | 0.0 | 3628 | 4683 |
| lucene-int8 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 303.0 | 0.000 | 0.0 | 4386 | 5455 |

### p2000: 5 x 2000 rows, runbook `c53613699565`

How hard the queries of the checkpoints are: local intrinsic dimension 68.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1027 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6252 | 7338 |
| tier | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1567.3 | 1.368 | 1379.5 | 6560 | 6624 |
| graph-a10 \* | 0 | 1027 | 0.9980 | 0.9994 | 1.0000 | 448.6 | 1.000 | 2863.4 | 5008 | 5021 |
| graph-a12 \* | 0 | 1027 | 0.9990 | 0.9999 | 1.0000 | 444.9 | 1.000 | 10340.2 | 5020 | 5033 |
| jvector \* † | 0 | 1027 | 0.9750 | 0.9904 | 0.9870 | 411.5 | 1.000 | 5781.8 | 4165 | -0 |
| jvector-a10 \* † | 0 | 1027 | 0.9750 | 0.9896 | 0.9870 | 411.0 | 1.000 | 1427.2 | 4165 | 1 |
| lucene | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 751.9 | 3.889 | 5806.2 | 3534 | 3686 |
| lucene-int8 | 0 | 0 | 0.9990 | 0.9999 | 1.0000 | 842.2 | 3.954 | 5908.0 | 4171 | 4352 |

### a10k: 1 x 10000 rows, runbook `ce69cfeb0887`

How hard the queries of the checkpoints are: local intrinsic dimension 102.7 (from 100 neighbours), relative contrast 1.595 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1030 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6531 |
| tier | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 5313.4 | 2.670 | 3152.5 | 4408 | 6099 |
| graph-a10 \* | 0 | 1030 | 0.9400 | 0.9741 | 0.9560 | 1228.9 | 1.000 | 5214.7 | 4066 | 4070 |
| graph-a12 \* | 0 | 1030 | 0.9400 | 0.9771 | 0.9760 | 1269.1 | 1.000 | 13145.2 | 4072 | 4076 |
| jvector \* † | 0 | 1030 | 0.9620 | 0.9806 | 0.9620 | 1284.9 | 1.000 | 6725.5 | 4233 | -0 |
| jvector-a10 \* † | 0 | 1030 | 0.9380 | 0.9719 | 0.9760 | 1255.8 | 1.000 | 2995.8 | 4233 | 45 |
| lucene | 0 | 0 | 0.9680 | 0.9861 | 0.9710 | 1922.8 | 5.790 | 9264.6 | 3168 | 3230 |
| lucene-int8 | 0 | 0 | 0.9770 | 0.9903 | 0.9920 | 2101.3 | 5.813 | 9235.1 | 4129 | 4197 |

No failure.
