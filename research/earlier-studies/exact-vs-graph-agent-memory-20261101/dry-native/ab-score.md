# ab.py score: exact scan (X) against the LSM_VECTOR graph (G, explicit idle builds) on the agent-memory workload (package native (arcadedb), wheel 26.11.1, engine a3a5d12457, bindings 2f28a328be)

ab.py --noise, round 0 dropped, ratio B / A with A = G, > 1 means B is slower / costlier. Figures are per run over all T turns: query latency of all queries of a turn (1 read-your-writes + 3 from the set). Z is G again (A/A): its ratio shows the noise floor of the method.

| unit | arm B | figure | clean pairs | median ratio | 95% CI | note |
|---|---|---|---|---|---|---|
| n2000 | X | q_p99_ms | 0 | - | - |  |
| n2000 | X | q_p50_ms | 0 | - | - |  |
| n2000 | X | q_p95_ms | 0 | - | - |  |
| n2000 | X | ins_p50_ms | 0 | - | - |  |
| n2000 | X | ins_p99_ms | 0 | - | - |  |
| n2000 | X | turn_p99_ms | 0 | - | - |  |
| n2000 | X | loop_wall_s | 0 | - | - |  |
| n2000 | X | cpu_s | 0 | - | - |  |
| n2000 | X | rss_mb | 0 | - | - |  |
| n2000 | Z | q_p99_ms | 0 | - | - |  |
| n2000 | Z | q_p50_ms | 0 | - | - |  |
| n2000 | Z | q_p95_ms | 0 | - | - |  |
| n2000 | Z | ins_p50_ms | 0 | - | - |  |
| n2000 | Z | ins_p99_ms | 0 | - | - |  |
| n2000 | Z | turn_p99_ms | 0 | - | - |  |
| n2000 | Z | loop_wall_s | 0 | - | - |  |
| n2000 | Z | cpu_s | 0 | - | - |  |
| n2000 | Z | rss_mb | 0 | - | - |  |

## Decision per unit (q_p99_ms, X against G; written before any run, README "Rule")

| unit | clean pairs needed | X/G p99 ratio (95% CI) | verdict | A/A (Z/G) p99 and p50 CIs contain 1.00 |
|---|---|---|---|---|
| n2000 | 1 | None | not evaluable | n/a |

**Crossover: Not decided (weak units listed below).**

## Per arm (kept rounds >= 1; medians; completeness and recall over ALL kept runs)

| unit | arm | runs | reads complete (ryw misses / short reads) | recall@10 min..median | q p50 ms | q p99 ms | ins p50 ms | ins p99 ms | stall s (builds) | cpu cores | loop wall s | rss MB | X us/row |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| n2000 | G | 1 | yes (0 / 0) | 0.9990..0.9990 | 0.94 | 1.43 | 0.48 | 2.07 | 6.1 (2) | 1.01 | 13 | 216 | nan |
| n2000 | X | 1 | yes (0 / 0) | 1.0000..1.0000 | 2.60 | 3.92 | 0.27 | 0.38 | 0.0 (0) | 1.70 | 15 | 215 | 0.94 |
| n2000 | Z | 1 | yes (0 / 0) | 0.9990..0.9990 | 0.93 | 1.35 | 0.47 | 2.40 | 5.9 (2) | 1.01 | 12 | 217 | nan |

Runs without CHECK ok: 0

**Result: WEAK, not reportable: top-up rounds or rerun (n2000 X q_p99_ms: n = 0 < 1 clean pairs).**
