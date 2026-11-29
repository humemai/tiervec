## Agent-memory benchmark, preset screen

Seed 1, 128 dimensions, write mix, generated data. commit=b98a942d9fa2210038a7b6e57c00b694fded4c9d, jdk=25.0.5.1+2-LTS, arch=amd64, kernels=vector, lanes=8. No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run.

### p20: 50 x 20 rows, runbook `932e2185a32b`

| Variant | Violations | Batches in part | Recall, lowest | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 148 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 5844 | 5944 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 20.0 | 0.000 | 0.0 | 6485 | 11401 |

### p200: 20 x 200 rows, runbook `ebf92bf1337f`

| Variant | Violations | Batches in part | Recall, lowest | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 538 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 2583 | 2581 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 200.0 | 0.000 | 0.0 | 3201 | 3761 |

### p2000: 5 x 2000 rows, runbook `47e1515ae8f6`

| Variant | Violations | Batches in part | Recall, lowest | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1080 | 1.0000 | 1.0000 | 2000.0 | 0.000 | 0.0 | 1092 | 1092 |
| tier | 0 | 0 | 1.0000 | 1.0000 | 1569.1 | 1.449 | 1496.8 | 1193 | 1244 |

### a10k: 1 x 10000 rows, runbook `43bdb888e8fa`

| Variant | Violations | Batches in part | Recall, lowest | Recall, final | Distances per search | Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |
|---|---|---|---|---|---|---|---|---|---|
| exact \* | 0 | 1041 | 1.0000 | 1.0000 | 10000.0 | 0.000 | 0.0 | 889 | 888 |
| tier | 0 | 0 | 0.9990 | 1.0000 | 5499.5 | 2.611 | 2785.4 | 881 | 893 |

No failure.
