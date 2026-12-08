# checkpoint226 main

## Runs

| size | run | cpus | throttle core ms | throttle package ms | verdict |
|---|---|---|---:|---:|---|
| 20 | run1 | [8, 9] | 0 | 0 | INVALID: A/A afterAddOpen: odd 23.196 ms, even 26.132 ms |
| 20 | run2 | [8, 9] | 0 | 0 | INVALID: A/A unchangedOpen: odd 9.273 ms, even 10.473 ms |
| 20 | run3 | [8, 9] | 0 | 0 | clean |
| 20 | run4 | [8, 9] | 0 | 0 | INVALID: A/A closeB: odd 0.029 ms, even 0.032 ms |
| 20 | run5 | [8, 9] | 0 | 0 | clean |
| 20 | run6 | [8, 9] | 0 | 0 | INVALID: A/A afterAdd: odd 35.530 ms, even 41.059 ms |
| 200 | run1 | [8, 9] | 0 | 0 | INVALID: A/A unchangedOpen: odd 9.813 ms, even 11.215 ms; A/A closeB: odd 0.037 ms, even 0.030 ms |
| 200 | run2 | [8, 9] | 0 | 0 | INVALID: A/A closeA: odd 0.040 ms, even 0.035 ms |
| 200 | run3 | [8, 9] | 0 | 0 | INVALID: A/A closeB: odd 0.052 ms, even 0.044 ms |
| 200 | run4 | [8, 9] | 0 | 0 | INVALID: A/A afterAddOpen: odd 39.203 ms, even 34.084 ms |
| 200 | run5 | [8, 9] | 0 | 0 | INVALID: A/A unchangedOpen: odd 16.110 ms, even 11.611 ms |
| 200 | run6 | [8, 9] | 0 | 0 | INVALID: A/A afterAddOpen: odd 38.101 ms, even 33.842 ms; A/A closeB: odd 0.042 ms, even 0.050 ms |
| 2000 | run1 | [8, 9] | 0 | 0 | clean |
| 2000 | run2 | [8, 9] | 0 | 0 | clean |
| 2000 | run3 | [8, 9] | 0 | 0 | INVALID: A/A unchangedOpen: odd 10.916 ms, even 15.818 ms; A/A afterAddOpen: odd 33.612 ms, even 37.349 ms |
| 2000 | run4 | [8, 9] | 0 | 0 | INVALID: A/A closeB: odd 0.033 ms, even 0.041 ms |
| 2000 | run5 | [8, 9] | 0 | 0 | clean |

## Checkpoint, close and open, p50 and p99 in ms (median over clean runs)

| rows | case | clean runs | p50 | p99 | p50 largest/smallest | read |
|---:|---|---:|---:|---:|---:|---|
| 20 | unchangedOwn | 2 | - | - | 4.24 | NOT READ |
| 20 | afterAdd | 2 | - | - | 1.42 | NOT READ |
| 20 | unchangedAfterAdd | 2 | - | - | 1.03 | NOT READ |
| 20 | closeA | 2 | - | - | 1.08 | NOT READ |
| 20 | openA | 2 | - | - | 1.65 | NOT READ |
| 20 | unchangedOpen | 2 | - | - | 1.36 | NOT READ |
| 20 | afterAddOpen | 2 | - | - | 1.45 | NOT READ |
| 20 | closeB | 2 | - | - | 1.02 | NOT READ |
| 200 | unchangedOwn | 0 | - | - | - | NOT READ |
| 200 | afterAdd | 0 | - | - | - | NOT READ |
| 200 | unchangedAfterAdd | 0 | - | - | - | NOT READ |
| 200 | closeA | 0 | - | - | - | NOT READ |
| 200 | openA | 0 | - | - | - | NOT READ |
| 200 | unchangedOpen | 0 | - | - | - | NOT READ |
| 200 | afterAddOpen | 0 | - | - | - | NOT READ |
| 200 | closeB | 0 | - | - | - | NOT READ |
| 2000 | unchangedOwn | 3 | 0.202 | 1.588 | 1.01 | read |
| 2000 | afterAdd | 3 | - | - | 1.79 | NOT READ |
| 2000 | unchangedAfterAdd | 3 | 0.289 | 0.534 | 1.03 | read |
| 2000 | closeA | 3 | - | - | 1.34 | NOT READ |
| 2000 | openA | 3 | 2.119 | 5.613 | 1.06 | read |
| 2000 | unchangedOpen | 3 | - | - | 2.31 | NOT READ |
| 2000 | afterAddOpen | 3 | - | - | 1.77 | NOT READ |
| 2000 | closeB | 3 | - | - | 1.40 | NOT READ |

## Bar of #165: checkpoint p50 plus close p50 at most 20 ms

| rows | state | checkpoint p50 | close p50 | sum | verdict |
|---:|---|---:|---:|---:|---|
| 20 | after one add | - | - | - | NOT READ |
| 20 | unchanged | - | - | - | NOT READ |
| 200 | after one add | - | - | - | NOT READ |
| 200 | unchanged | - | - | - | NOT READ |
| 2000 | after one add | - | - | - | NOT READ |
| 2000 | unchanged | - | - | - | NOT READ |
