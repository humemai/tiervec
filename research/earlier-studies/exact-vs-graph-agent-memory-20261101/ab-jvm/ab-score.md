# ab.py score: exact scan (X) against the LSM_VECTOR graph (G, explicit idle builds) on the agent-memory workload (package jvm (arcadedb-jvm), wheel 26.11.1, engine a3a5d12457, bindings 2f28a328be)

ab.py --noise, round 0 dropped, ratio B / A with A = G, > 1 means B is slower / costlier. Figures are per run over all T turns: query latency of all queries of a turn (1 read-your-writes + 3 from the set). Z is G again (A/A): its ratio shows the noise floor of the method.

| unit | arm B | figure | clean pairs | median ratio | 95% CI | note |
|---|---|---|---|---|---|---|
| n10000 | X | q_p99_ms | 10 | 9.479 | [8.872, 10.254] |  |
| n10000 | X | q_p50_ms | 10 | 6.043 | [5.958, 6.1] |  |
| n10000 | X | q_p95_ms | 10 | 10.703 | [10.497, 11.495] |  |
| n10000 | X | ins_p50_ms | 10 | 0.97 | [0.868, 1.037] |  |
| n10000 | X | ins_p99_ms | 10 | 0.941 | [0.903, 1.079] |  |
| n10000 | X | turn_p99_ms | 10 | 4.09 | [3.765, 4.453] |  |
| n10000 | X | loop_wall_s | 10 | 1.995 | [1.96, 2.017] |  |
| n10000 | X | cpu_s | 10 | 3.111 | [3.061, 3.143] |  |
| n10000 | X | rss_mb | 10 | 1.242 | [1.161, 1.399] |  |
| n10000 | Z | q_p99_ms | 10 | 0.965 | [0.909, 1.009] |  |
| n10000 | Z | q_p50_ms | 10 | 0.997 | [0.984, 1.002] |  |
| n10000 | Z | q_p95_ms | 10 | 0.995 | [0.939, 1.022] |  |
| n10000 | Z | ins_p50_ms | 10 | 0.99 | [0.947, 1.031] |  |
| n10000 | Z | ins_p99_ms | 10 | 1.061 | [0.913, 1.236] |  |
| n10000 | Z | turn_p99_ms | 10 | 0.998 | [0.916, 1.087] |  |
| n10000 | Z | loop_wall_s | 10 | 0.987 | [0.971, 1.003] |  |
| n10000 | Z | cpu_s | 10 | 0.991 | [0.972, 1.006] |  |
| n10000 | Z | rss_mb | 10 | 0.979 | [0.868, 1.171] |  |
| n30000 | X | q_p99_ms | 11 | 11.727 | [10.272, 12.99] |  |
| n30000 | X | q_p50_ms | 11 | 12.868 | [12.716, 13.173] |  |
| n30000 | X | q_p95_ms | 11 | 15.329 | [14.769, 16.152] |  |
| n30000 | X | ins_p50_ms | 11 | 0.943 | [0.912, 0.957] |  |
| n30000 | X | ins_p99_ms | 11 | 1.329 | [1.208, 1.589] |  |
| n30000 | X | turn_p99_ms | 11 | 7.688 | [7.031, 8.486] |  |
| n30000 | X | loop_wall_s | 11 | 2.088 | [2.018, 2.092] |  |
| n30000 | X | cpu_s | 11 | 3.62 | [3.534, 3.629] |  |
| n30000 | X | rss_mb | 11 | 1.277 | [1.151, 1.515] |  |
| n30000 | Z | q_p99_ms | 14 | 1.124 | [0.978, 1.242] |  |
| n30000 | Z | q_p50_ms | 14 | 0.996 | [0.986, 1.005] |  |
| n30000 | Z | q_p95_ms | 14 | 0.994 | [0.977, 1.016] |  |
| n30000 | Z | ins_p50_ms | 14 | 0.977 | [0.964, 0.993] |  |
| n30000 | Z | ins_p99_ms | 14 | 1.093 | [0.826, 1.171] |  |
| n30000 | Z | turn_p99_ms | 14 | 1.046 | [0.942, 1.168] |  |
| n30000 | Z | loop_wall_s | 14 | 0.999 | [0.977, 1.014] |  |
| n30000 | Z | cpu_s | 14 | 1.004 | [0.979, 1.013] |  |
| n30000 | Z | rss_mb | 14 | 0.987 | [0.879, 1.12] |  |
| n100000 | X | q_p99_ms | 8 | 17.575 | [14.541, 19.358] |  |
| n100000 | X | q_p50_ms | 8 | 38.657 | [36.133, 41.072] |  |
| n100000 | X | q_p95_ms | 8 | 33.589 | [31.693, 34.358] |  |
| n100000 | X | ins_p50_ms | 8 | 1.037 | [1.009, 1.067] |  |
| n100000 | X | ins_p99_ms | 8 | 1.834 | [1.443, 2.012] |  |
| n100000 | X | turn_p99_ms | 8 | 14.672 | [13.842, 16.561] |  |
| n100000 | X | loop_wall_s | 8 | 1.438 | [1.375, 1.466] |  |
| n100000 | X | cpu_s | 8 | 2.68 | [2.58, 2.727] |  |
| n100000 | X | rss_mb | 8 | 0.687 | [0.63, 0.721] |  |
| n100000 | Z | q_p99_ms | 5 | - | - |  |
| n100000 | Z | q_p50_ms | 5 | - | - |  |
| n100000 | Z | q_p95_ms | 5 | - | - |  |
| n100000 | Z | ins_p50_ms | 5 | - | - |  |
| n100000 | Z | ins_p99_ms | 5 | - | - |  |
| n100000 | Z | turn_p99_ms | 5 | - | - |  |
| n100000 | Z | loop_wall_s | 5 | - | - |  |
| n100000 | Z | cpu_s | 5 | - | - |  |
| n100000 | Z | rss_mb | 5 | - | - |  |

## Decision per unit (q_p99_ms, X against G; written before any run, README "Rule")

| unit | clean pairs needed | X/G p99 ratio (95% CI) | verdict | A/A (Z/G) p99 and p50 CIs contain 1.00 |
|---|---|---|---|---|
| n10000 | 10 | 9.479 [8.872, 10.254] (n 10) | GRAPH (X slower than G by more than 10 percent) | yes |
| n30000 | 10 | 11.727 [10.272, 12.99] (n 11) | GRAPH (X slower than G by more than 10 percent) | yes |
| n100000 | 3 | 17.575 [14.541, 19.358] (n 8) | GRAPH (X slower than G by more than 10 percent) | n/a |

**Crossover: X is already slower than G by more than 10 percent at the smallest N0 measured (10000).**

## Per arm (kept rounds >= 1; medians; completeness and recall over ALL kept runs)

| unit | arm | runs | reads complete (ryw misses / short reads) | recall@10 min..median | q p50 ms | q p99 ms | ins p50 ms | ins p99 ms | stall s (builds) | cpu cores | loop wall s | rss MB | X us/row |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| n10000 | G | 14 | yes (0 / 0) | 0.9956..0.9956 | 0.91 | 1.63 | 0.38 | 1.53 | 21.6 (2) | 1.17 | 33 | 645 | nan |
| n10000 | X | 14 | yes (0 / 0) | 1.0000..1.0000 | 5.50 | 15.35 | 0.35 | 1.58 | 0.0 (0) | 1.82 | 65 | 820 | 0.49 |
| n10000 | Z | 14 | yes (0 / 0) | 0.9956..0.9956 | 0.90 | 1.56 | 0.36 | 1.72 | 21.5 (2) | 1.17 | 32 | 663 | nan |
| n30000 | G | 18 | yes (0 / 0) | 0.9917..0.9917 | 1.14 | 2.30 | 0.49 | 1.60 | 39.4 (1) | 1.09 | 48 | 866 | nan |
| n30000 | X | 18 | yes (0 / 0) | 1.0000..1.0000 | 14.62 | 26.78 | 0.46 | 2.06 | 0.0 (0) | 1.90 | 99 | 1142 | 0.48 |
| n30000 | Z | 18 | yes (0 / 0) | 0.9917..0.9917 | 1.13 | 2.53 | 0.48 | 1.62 | 39.5 (1) | 1.09 | 48 | 853 | nan |
| n100000 | G | 11 | yes (0 / 0) | 0.9865..0.9865 | 1.33 | 3.68 | 0.50 | 1.54 | 154.3 (1) | 1.03 | 161 | 2129 | nan |
| n100000 | X | 11 | yes (0 / 0) | 1.0000..1.0000 | 49.94 | 60.30 | 0.52 | 2.80 | 0.0 (0) | 1.92 | 228 | 1432 | 0.50 |
| n100000 | Z | 11 | yes (0 / 0) | 0.9865..0.9865 | 1.32 | 4.03 | 0.51 | 1.64 | 153.9 (1) | 1.03 | 161 | 2042 | nan |

Runs without CHECK ok: 0

**Result: evaluable: every unit decided, A/A clean, no collision; read the decisions above with the README "Rule".**
