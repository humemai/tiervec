# ab.py score: exact scan (X) against the LSM_VECTOR graph (G, explicit idle builds) on the agent-memory workload (package native (arcadedb), wheel 26.11.1, engine a3a5d12457, bindings 2f28a328be)

ab.py --noise, round 0 dropped, ratio B / A with A = G, > 1 means B is slower / costlier. Figures are per run over all T turns: query latency of all queries of a turn (1 read-your-writes + 3 from the set). Z is G again (A/A): its ratio shows the noise floor of the method.

| unit | arm B | figure | clean pairs | median ratio | 95% CI | note |
|---|---|---|---|---|---|---|
| n10000 | X | q_p99_ms | 11 | 7.409 | [7.387, 7.48] |  |
| n10000 | X | q_p50_ms | 11 | 8.346 | [8.315, 8.39] |  |
| n10000 | X | q_p95_ms | 11 | 7.861 | [7.819, 7.917] |  |
| n10000 | X | ins_p50_ms | 11 | 0.65 | [0.649, 0.651] |  |
| n10000 | X | ins_p99_ms | 11 | 0.628 | [0.554, 0.641] |  |
| n10000 | X | turn_p99_ms | 11 | 5.405 | [5.326, 5.456] |  |
| n10000 | X | loop_wall_s | 11 | 2.201 | [2.183, 2.207] |  |
| n10000 | X | cpu_s | 11 | 4.2 | [4.168, 4.214] |  |
| n10000 | X | rss_mb | 11 | 0.746 | [0.744, 0.747] |  |
| n10000 | Z | q_p99_ms | 10 | 1.001 | [0.992, 1.031] |  |
| n10000 | Z | q_p50_ms | 10 | 1.004 | [0.998, 1.016] |  |
| n10000 | Z | q_p95_ms | 10 | 1.002 | [0.997, 1.023] |  |
| n10000 | Z | ins_p50_ms | 10 | 1.005 | [1.001, 1.01] |  |
| n10000 | Z | ins_p99_ms | 10 | 0.944 | [0.889, 1.01] |  |
| n10000 | Z | turn_p99_ms | 10 | 0.995 | [0.989, 1.023] |  |
| n10000 | Z | loop_wall_s | 10 | 1.002 | [0.999, 1.021] |  |
| n10000 | Z | cpu_s | 10 | 1.002 | [1.0, 1.02] |  |
| n10000 | Z | rss_mb | 10 | 1.0 | [1.0, 1.001] |  |
| n30000 | X | q_p99_ms | 10 | 14.745 | [14.463, 14.81] |  |
| n30000 | X | q_p50_ms | 10 | 18.158 | [18.069, 18.245] |  |
| n30000 | X | q_p95_ms | 10 | 15.754 | [15.586, 15.829] |  |
| n30000 | X | ins_p50_ms | 10 | 0.709 | [0.705, 0.715] |  |
| n30000 | X | ins_p99_ms | 10 | 0.571 | [0.543, 0.631] |  |
| n30000 | X | turn_p99_ms | 10 | 9.631 | [9.501, 9.817] |  |
| n30000 | X | loop_wall_s | 10 | 2.483 | [2.472, 2.503] |  |
| n30000 | X | cpu_s | 10 | 4.786 | [4.764, 4.818] |  |
| n30000 | X | rss_mb | 10 | 0.619 | [0.618, 0.62] |  |
| n30000 | Z | q_p99_ms | 14 | 0.999 | [0.992, 1.003] |  |
| n30000 | Z | q_p50_ms | 14 | 1.001 | [0.998, 1.003] |  |
| n30000 | Z | q_p95_ms | 14 | 1.0 | [0.996, 1.006] |  |
| n30000 | Z | ins_p50_ms | 14 | 1.003 | [0.999, 1.008] |  |
| n30000 | Z | ins_p99_ms | 14 | 1.007 | [0.988, 1.189] |  |
| n30000 | Z | turn_p99_ms | 14 | 0.997 | [0.979, 1.015] |  |
| n30000 | Z | loop_wall_s | 14 | 0.996 | [0.992, 1.001] |  |
| n30000 | Z | cpu_s | 14 | 0.997 | [0.993, 1.001] |  |
| n30000 | Z | rss_mb | 14 | 1.0 | [0.999, 1.0] |  |
| n100000 | X | q_p99_ms | 8 | 27.511 | [27.019, 28.301] |  |
| n100000 | X | q_p50_ms | 8 | 50.243 | [49.429, 50.684] |  |
| n100000 | X | q_p95_ms | 8 | 41.091 | [38.638, 41.355] |  |
| n100000 | X | ins_p50_ms | 8 | 0.78 | [0.775, 0.787] |  |
| n100000 | X | ins_p99_ms | 8 | 0.737 | [0.594, 0.783] |  |
| n100000 | X | turn_p99_ms | 8 | 19.38 | [19.149, 20.59] |  |
| n100000 | X | loop_wall_s | 8 | 1.651 | [1.633, 1.668] |  |
| n100000 | X | cpu_s | 8 | 3.184 | [3.155, 3.2] |  |
| n100000 | X | rss_mb | 8 | 0.444 | [0.434, 0.459] |  |
| n100000 | Z | q_p99_ms | 9 | 0.991 | [0.935, 1.045] |  |
| n100000 | Z | q_p50_ms | 9 | 0.999 | [0.992, 1.004] |  |
| n100000 | Z | q_p95_ms | 9 | 0.999 | [0.95, 1.006] |  |
| n100000 | Z | ins_p50_ms | 9 | 0.993 | [0.984, 1.008] |  |
| n100000 | Z | ins_p99_ms | 9 | 1.009 | [0.888, 4.235] |  |
| n100000 | Z | turn_p99_ms | 9 | 0.97 | [0.879, 1.047] |  |
| n100000 | Z | loop_wall_s | 9 | 0.999 | [0.993, 1.002] |  |
| n100000 | Z | cpu_s | 9 | 0.999 | [0.993, 1.002] |  |
| n100000 | Z | rss_mb | 9 | 0.976 | [0.957, 1.035] |  |

## Decision per unit (q_p99_ms, X against G; written before any run, README "Rule")

| unit | clean pairs needed | X/G p99 ratio (95% CI) | verdict | A/A (Z/G) p99 and p50 CIs contain 1.00 |
|---|---|---|---|---|
| n10000 | 10 | 7.409 [7.387, 7.48] (n 11) | GRAPH (X slower than G by more than 10 percent) | yes |
| n30000 | 10 | 14.745 [14.463, 14.81] (n 10) | GRAPH (X slower than G by more than 10 percent) | yes |
| n100000 | 3 | 27.511 [27.019, 28.301] (n 8) | GRAPH (X slower than G by more than 10 percent) | yes |

**Crossover: X is already slower than G by more than 10 percent at the smallest N0 measured (10000).**

## Per arm (kept rounds >= 1; medians; completeness and recall over ALL kept runs)

| unit | arm | runs | reads complete (ryw misses / short reads) | recall@10 min..median | q p50 ms | q p99 ms | ins p50 ms | ins p99 ms | stall s (builds) | cpu cores | loop wall s | rss MB | X us/row |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| n10000 | G | 22 | yes (0 / 0) | 0.9956..0.9956 | 1.02 | 1.36 | 0.37 | 0.53 | 27.6 (2) | 1.00 | 39 | 364 | nan |
| n10000 | X | 22 | yes (0 / 0) | 1.0000..1.0000 | 8.46 | 10.11 | 0.25 | 0.32 | 0.0 (0) | 1.92 | 86 | 267 | 0.75 |
| n10000 | Z | 22 | yes (0 / 0) | 0.9956..0.9956 | 1.03 | 1.39 | 0.38 | 0.52 | 27.8 (2) | 1.00 | 40 | 362 | nan |
| n30000 | G | 28 | yes (0 / 0) | 0.9917..0.9917 | 1.31 | 1.80 | 0.37 | 0.60 | 49.9 (1) | 1.00 | 59 | 567 | nan |
| n30000 | X | 28 | yes (0 / 0) | 1.0000..1.0000 | 23.47 | 25.37 | 0.26 | 0.34 | 0.0 (0) | 1.93 | 142 | 351 | 0.76 |
| n30000 | Z | 28 | yes (0 / 0) | 0.9917..0.9917 | 1.31 | 1.76 | 0.37 | 0.61 | 49.3 (1) | 1.00 | 58 | 567 | nan |
| n100000 | G | 14 | yes (0 / 0) | 0.9865..0.9865 | 1.55 | 2.91 | 0.34 | 0.53 | 200.5 (1) | 1.00 | 208 | 1403 | nan |
| n100000 | X | 14 | yes (0 / 0) | 1.0000..1.0000 | 77.32 | 80.01 | 0.27 | 0.35 | 0.0 (0) | 1.93 | 341 | 624 | 0.77 |
| n100000 | Z | 14 | yes (0 / 0) | 0.9865..0.9865 | 1.56 | 2.94 | 0.35 | 0.55 | 200.3 (1) | 1.00 | 208 | 1392 | nan |

Runs without CHECK ok: 0

**Result: evaluable: every unit decided, A/A clean, no collision; read the decisions above with the README "Rule".**
