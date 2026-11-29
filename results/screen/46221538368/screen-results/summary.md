## Agent-memory benchmark, preset screen

Seed 2, 768 dimensions, write mix, generated data with latent 768. commit=5f1855decde343df961cac4b07ee6002efa2b842, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=16. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not promise `k` ids, whose shorter answers do not fail the run.

### p20: 50 x 20 rows, runbook `c1b5a3ef9e63`

How hard the queries of the checkpoints are: local intrinsic dimension 9.7 (from 19 neighbours), relative contrast 0.937 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 33699 | 38377 |
| tier-reopen | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 13903 | 19182 |
| tier-mapped | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 13903 | 18882 |
| tier-sq8 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 13903 | 18882 |
| tier-sq8-mapped | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 13903 | 18882 |

### p200: 20 x 200 rows, runbook `f94906e76707`

How hard the queries of the checkpoints are: local intrinsic dimension 7.4 (from 100 neighbours), relative contrast 1.516 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 18088 | 18739 |
| tier-reopen | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 10164 | 10765 |
| tier-mapped | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 10164 | 10825 |
| tier-sq8 | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 10164 | 10715 |
| tier-sq8-mapped | 0 | 0 | 1.0000 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 10164 | 10751 |

### p2000: 5 x 2000 rows, runbook `c53613699565`

How hard the queries of the checkpoints are: local intrinsic dimension 68.2 (from 100 neighbours), relative contrast 1.571 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1567.3 | 1.368 | 1379.5 | 6568 | 6578 |
| tier-reopen | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1567.3 | 1.368 | 1379.5 | 6560 | 6645 |
| tier-mapped | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1567.3 | 1.368 | 1379.5 | 5062 | 5107 |
| tier-sq8 | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1660.7 | 1.368 | 1379.5 | 6940 | 6986 |
| tier-sq8-mapped | 0 | 0 | 0.9985 | 0.9999 | 1.0000 | 1660.7 | 1.368 | 1379.5 | 5442 | 5488 |

### a10k: 1 x 10000 rows, runbook `ce69cfeb0887`

How hard the queries of the checkpoints are: local intrinsic dimension 102.7 (from 100 neighbours), relative contrast 1.595 (mean distance over the distance of the 10th nearest row).

| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|---|
| tier | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 5313.4 | 2.670 | 3152.5 | 4408 | 6108 |
| tier-reopen | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 5313.4 | 2.670 | 3152.5 | 4408 | 6091 |
| tier-mapped | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 5313.4 | 2.670 | 3152.5 | 1079 | 1081 |
| tier-sq8 | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 6007.0 | 2.670 | 3152.5 | 5253 | 6936 |
| tier-sq8-mapped | 0 | 0 | 0.9980 | 0.9993 | 0.9990 | 6007.0 | 2.670 | 3152.5 | 1925 | 1926 |

No failure.
