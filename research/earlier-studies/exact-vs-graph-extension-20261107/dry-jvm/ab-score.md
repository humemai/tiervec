# ab.py score: exact scan (X) against the LSM_VECTOR graph (G, explicit idle builds) on the agent-memory workload (package jvm (arcadedb-jvm), wheel 26.11.1, engine a3a5d12457, bindings 2f28a328be)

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
| n2000 | D | q_p99_ms | 0 | - | - |  |
| n2000 | D | q_p50_ms | 0 | - | - |  |
| n2000 | D | q_p95_ms | 0 | - | - |  |
| n2000 | D | ins_p50_ms | 0 | - | - |  |
| n2000 | D | ins_p99_ms | 0 | - | - |  |
| n2000 | D | turn_p99_ms | 0 | - | - |  |
| n2000 | D | loop_wall_s | 0 | - | - |  |
| n2000 | D | cpu_s | 0 | - | - |  |
| n2000 | D | rss_mb | 0 | - | - |  |
| n2000 | X/D | q_p99_ms | 0 | - | - |  |
| n2000 | X/D | q_p50_ms | 0 | - | - |  |
| n2000 | X/D | q_p95_ms | 0 | - | - |  |
| n2000 | X/D | ins_p50_ms | 0 | - | - |  |
| n2000 | X/D | ins_p99_ms | 0 | - | - |  |
| n2000 | X/D | turn_p99_ms | 0 | - | - |  |
| n2000 | X/D | loop_wall_s | 0 | - | - |  |
| n2000 | X/D | cpu_s | 0 | - | - |  |
| n2000 | X/D | rss_mb | 0 | - | - |  |

## Decision per unit (q_p99_ms, X against G; written before any run, README "Rule")

| unit | clean pairs needed | X/G p99 ratio (95% CI) | verdict | A/A (Z/G) p99 and p50 CIs contain 1.00 |
|---|---|---|---|---|
| n2000 | 1 | None | not evaluable | n/a |

**Crossover: Not decided (weak units listed below).**

## Decision per unit, arm D against G (q_p99_ms; Rule D of the extension DESIGN, written before any run)

| unit | clean pairs needed | D/G p99 ratio (95% CI) | verdict | X/D p99 ratio (95% CI), both exact | X against D |
|---|---|---|---|---|---|
| n2000 | 1 | None | not evaluable | - | n/a |

**D against G: Not decided (weak units listed below).**

## Per arm (kept rounds >= 1; medians; completeness and recall over ALL kept runs)

| unit | arm | runs | reads complete (ryw misses / short reads) | recall@10 min..median | q p50 ms | q p99 ms | ins p50 ms | ins p99 ms | stall s (builds) | cpu cores | loop wall s | rss MB | scan us/row (X: per row; D: per delta row) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| n2000 | G | 1 | yes (0 / 0) | 0.9990..0.9990 | 1.05 | 2.28 | 0.69 | 2.60 | 5.3 (2) | 1.40 | 13 | 355 | nan |
| n2000 | X | 1 | yes (0 / 0) | 1.0000..1.0000 | 1.98 | 14.87 | 0.57 | 2.15 | 0.0 (0) | 1.63 | 17 | 754 | 0.72 |
| n2000 | Z | 1 | yes (0 / 0) | 0.9990..0.9990 | 1.05 | 2.50 | 0.71 | 3.57 | 5.3 (2) | 1.38 | 14 | 399 | nan |
| n2000 | D | 1 | yes (0 / 0) | 1.0000..1.0000 | 1.48 | 2.60 | 0.75 | 2.91 | 0.0 (0) | 1.37 | 11 | 402 | 0.85 |

Runs without CHECK ok: 0

**Result: WEAK, not reportable: top-up rounds or rerun (n2000 X q_p99_ms: n = 0 < 1 clean pairs; n2000 D q_p99_ms: n = 0 < 1 clean pairs).**
