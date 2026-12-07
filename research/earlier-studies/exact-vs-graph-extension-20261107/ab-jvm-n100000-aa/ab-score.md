# ab.py score: exact scan (X) against the LSM_VECTOR graph (G, explicit idle builds) on the agent-memory workload (package jvm (arcadedb-jvm), wheel 26.11.1, engine a3a5d12457, bindings 2f28a328be)

ab.py --noise, round 0 dropped, ratio B / A with A = G, > 1 means B is slower / costlier. Figures are per run over all T turns: query latency of all queries of a turn (1 read-your-writes + 3 from the set). Z is G again (A/A): its ratio shows the noise floor of the method.

| unit | arm B | figure | clean pairs | median ratio | 95% CI | note |
|---|---|---|---|---|---|---|
| n100000 | Z | q_p99_ms | 6 | - | - |  |
| n100000 | Z | q_p50_ms | 6 | - | - |  |
| n100000 | Z | q_p95_ms | 6 | - | - |  |
| n100000 | Z | ins_p50_ms | 6 | - | - |  |
| n100000 | Z | ins_p99_ms | 6 | - | - |  |
| n100000 | Z | turn_p99_ms | 6 | - | - |  |
| n100000 | Z | loop_wall_s | 6 | - | - |  |
| n100000 | Z | cpu_s | 6 | - | - |  |
| n100000 | Z | rss_mb | 6 | - | - |  |
| n100000 | D | q_p99_ms | 6 | - | - |  |
| n100000 | D | q_p50_ms | 6 | - | - |  |
| n100000 | D | q_p95_ms | 6 | - | - |  |
| n100000 | D | ins_p50_ms | 6 | - | - |  |
| n100000 | D | ins_p99_ms | 6 | - | - |  |
| n100000 | D | turn_p99_ms | 6 | - | - |  |
| n100000 | D | loop_wall_s | 6 | - | - |  |
| n100000 | D | cpu_s | 6 | - | - |  |
| n100000 | D | rss_mb | 6 | - | - |  |

## Decision per unit (q_p99_ms, X against G; written before any run, README "Rule")

| unit | clean pairs needed | X/G p99 ratio (95% CI) | verdict | A/A (Z/G) p99 and p50 CIs contain 1.00 |
|---|---|---|---|---|
| n100000 | - | - | no X arm at this unit (X is not re-measured here, DESIGN section 2) | n/a |

**Crossover: Not decided (weak units listed below).**

## Decision per unit, arm D against G (q_p99_ms; Rule D of the extension DESIGN, written before any run)

| unit | clean pairs needed | D/G p99 ratio (95% CI) | verdict | X/D p99 ratio (95% CI), both exact | X against D |
|---|---|---|---|---|---|
| n100000 | 3 | None | not evaluable | - | n/a |

**D against G: Not decided (weak units listed below).**

## Per arm (kept rounds >= 1; medians; completeness and recall over ALL kept runs)

| unit | arm | runs | reads complete (ryw misses / short reads) | recall@10 min..median | q p50 ms | q p99 ms | ins p50 ms | ins p99 ms | stall s (builds) | cpu cores | loop wall s | rss MB | scan us/row (X: per row; D: per delta row) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| n100000 | G | 6 | yes (0 / 0) | 0.9865..0.9865 | 1.32 | 3.69 | 0.52 | 1.89 | 152.3 (1) | 1.03 | 159 | 2151 | nan |
| n100000 | Z | 6 | yes (0 / 0) | 0.9865..0.9865 | 1.32 | 4.06 | 0.50 | 1.61 | 152.6 (1) | 1.03 | 160 | 2100 | nan |
| n100000 | D | 6 | yes (0 / 0) | 1.0000..1.0000 | 34.44 | 35.40 | 0.56 | 1.26 | 0.0 (0) | 1.02 | 151 | 1407 | 0.35 |

Runs without CHECK ok: 0

**Result: WEAK, not reportable: top-up rounds or rerun (n100000 Z/G: the A/A pair has no CI (fewer than 7 clean pairs; ab.py prints no interval below 7): the control is not shown yet; n100000 D q_p99_ms: n = 6 < 3 clean pairs).**
