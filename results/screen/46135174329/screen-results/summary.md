## Agent-memory benchmark, preset screen

Seed 3, 768 dimensions, write mix, generated data with latent 768. commit=86d0138b008b95dc5a274660e69dfa4a7169145f, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p20: 50 x 20 rows, runbook `abfdbecc3c66`

How hard the queries of the checkpoints are: local intrinsic dimension 9.6 (from 19 neighbours), relative contrast 0.935 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 152 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 30420 | 30407 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33621 | 38970 |
| graph-a10 \* | 0 | 152 | 1.0000 | 1.0000 | 1.0000 | 23.0 | 1.000 | 79.0 | 158514 | 159528 |
| graph-a12 \* | 0 | 152 | 1.0000 | 1.0000 | 1.0000 | 23.1 | 1.000 | 138.6 | 158535 | 159554 |
| jvector \* † | 0 | 152 | 0.9074 | 0.9387 | 0.9199 | 20.6 | 1.000 | 313.2 | 4039 | 377 |
| jvector-a10 \* † | 0 | 152 | 0.9118 | 0.9413 | 0.9227 | 20.6 | 1.000 | 62.4 | 4039 | 135 |
| lucene | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 38.5 | 0.000 | 0.0 | 4133 | 11148 |
| lucene-int8 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 58.5 | 0.000 | 0.0 | 5726 | 14083 |

### p200: 20 x 200 rows, runbook `e168bb5f39f1`

How hard the queries of the checkpoints are: local intrinsic dimension 7.4 (from 100 neighbours), relative contrast 1.517 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 582 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 14871 | 14870 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18049 | 18660 |
| graph-a10 \* | 0 | 582 | 1.0000 | 1.0000 | 1.0000 | 238.0 | 1.000 | 1611.8 | 16079 | 16183 |
| graph-a12 \* | 0 | 582 | 1.0000 | 1.0000 | 1.0000 | 243.7 | 1.000 | 7341.9 | 16093 | 16196 |
| jvector \* † | 0 | 582 | 1.0000 | 1.0000 | 1.0000 | 216.8 | 1.000 | 6289.2 | 3862 | 31 |
| jvector-a10 \* † | 0 | 582 | 0.9985 | 0.9995 | 0.9995 | 207.3 | 1.000 | 715.1 | 3862 | 39 |
| lucene | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 202.8 | 0.000 | 0.0 | 3423 | 4362 |
| lucene-int8 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 302.9 | 0.000 | 0.0 | 4303 | 5300 |

### p2000: 5 x 2000 rows, runbook `2f7b3f4b7d37`

How hard the queries of the checkpoints are: local intrinsic dimension 67.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1086 | 1.0000 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 6252 | 7327 |
| tier | 0 | 0 | 0.9980 | 1.0000 | 1.0000 | 1570.2 | 1.366 | 1390.0 | 6573 | 6657 |
| graph-a10 \* | 0 | 1086 | 0.9980 | 0.9997 | 0.9995 | 444.8 | 1.000 | 2858.8 | 5008 | 5021 |
| graph-a12 \* | 0 | 1086 | 0.9995 | 0.9999 | 0.9995 | 440.3 | 1.000 | 10332.0 | 5020 | 5033 |
| jvector \* † | 0 | 1086 | 0.9645 | 0.9842 | 0.9920 | 409.6 | 1.000 | 5766.3 | 4146 | 4 |
| jvector-a10 \* † | 0 | 1086 | 0.9645 | 0.9836 | 0.9915 | 408.2 | 1.000 | 1425.4 | 4146 | 8 |
| lucene | 0 | 0 | 0.9995 | 0.9999 | 1.0000 | 759.2 | 3.888 | 5780.2 | 3557 | 3714 |
| lucene-int8 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 834.3 | 3.900 | 5835.5 | 4253 | 4418 |

### a10k: 1 x 10000 rows, runbook `b7d8e175160c`

How hard the queries of the checkpoints are: local intrinsic dimension 103.9 (from 100 neighbours), relative contrast 1.592 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 986 | 1.0000 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 5067 | 6531 |
| tier | 0 | 0 | 0.9970 | 0.9991 | 0.9990 | 5472.9 | 2.669 | 3153.2 | 4415 | 6098 |
| graph-a10 \* | 0 | 986 | 0.9480 | 0.9733 | 0.9830 | 1231.0 | 1.000 | 5264.8 | 4067 | 4070 |
| graph-a12 \* | 0 | 986 | 0.9480 | 0.9741 | 0.9830 | 1271.8 | 1.000 | 13238.5 | 4072 | 4076 |
| jvector \* † | 0 | 986 | 0.9520 | 0.9725 | 0.9710 | 1290.8 | 1.000 | 6742.1 | 4229 | 5 |
| jvector-a10 \* † | 0 | 986 | 0.8860 | 0.9649 | 0.9740 | 1255.6 | 1.000 | 3018.7 | 4229 | 0 |
| lucene | 0 | 0 | 0.9570 | 0.9872 | 0.9920 | 1885.6 | 5.844 | 9266.5 | 3135 | 3146 |
| lucene-int8 | 0 | 0 | 0.9830 | 0.9907 | 0.9880 | 2090.6 | 5.831 | 9218.1 | 4146 | 4215 |

No failure.
