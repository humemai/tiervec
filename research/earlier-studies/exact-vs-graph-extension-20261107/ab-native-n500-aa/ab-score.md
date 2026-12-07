# ab.py score: exact scan (X) against the LSM_VECTOR graph (G, explicit idle builds) on the agent-memory workload (package native (arcadedb), wheel 26.11.1, engine a3a5d12457, bindings 2f28a328be)

ab.py --noise, round 0 dropped, ratio B / A with A = G, > 1 means B is slower / costlier. Figures are per run over all T turns: query latency of all queries of a turn (1 read-your-writes + 3 from the set). Z is G again (A/A): its ratio shows the noise floor of the method.

| unit | arm B | figure | clean pairs | median ratio | 95% CI | note |
|---|---|---|---|---|---|---|
| n500 | X | q_p99_ms | 6 | - | - |  |
| n500 | X | q_p50_ms | 6 | - | - |  |
| n500 | X | q_p95_ms | 6 | - | - |  |
| n500 | X | ins_p50_ms | 6 | - | - |  |
| n500 | X | ins_p99_ms | 6 | - | - |  |
| n500 | X | turn_p99_ms | 6 | - | - |  |
| n500 | X | loop_wall_s | 6 | - | - |  |
| n500 | X | cpu_s | 6 | - | - |  |
| n500 | X | rss_mb | 6 | - | - |  |
| n500 | Z | q_p99_ms | 6 | - | - |  |
| n500 | Z | q_p50_ms | 6 | - | - |  |
| n500 | Z | q_p95_ms | 6 | - | - |  |
| n500 | Z | ins_p50_ms | 6 | - | - |  |
| n500 | Z | ins_p99_ms | 6 | - | - |  |
| n500 | Z | turn_p99_ms | 6 | - | - |  |
| n500 | Z | loop_wall_s | 6 | - | - |  |
| n500 | Z | cpu_s | 6 | - | - |  |
| n500 | Z | rss_mb | 6 | - | - |  |

## Decision per unit (q_p99_ms, X against G; written before any run, README "Rule")

| unit | clean pairs needed | X/G p99 ratio (95% CI) | verdict | A/A (Z/G) p99 and p50 CIs contain 1.00 |
|---|---|---|---|---|
| n500 | 3 | None | not evaluable | n/a |

**Crossover: Not decided (weak units listed below).**

## Decision per unit, arm D against G (q_p99_ms; Rule D of the extension DESIGN, written before any run)

| unit | clean pairs needed | D/G p99 ratio (95% CI) | verdict | X/D p99 ratio (95% CI), both exact | X against D |
|---|---|---|---|---|---|
| n500 | - | - | no D arm at this unit (graph under 1000 rows) | - | - |

**D against G: No unit reached GRAPH: the delta-scan path stays within 10 percent of the graph at every N0 measured.**

## Per arm (kept rounds >= 1; medians; completeness and recall over ALL kept runs)

| unit | arm | runs | reads complete (ryw misses / short reads) | recall@10 min..median | q p50 ms | q p99 ms | ins p50 ms | ins p99 ms | stall s (builds) | cpu cores | loop wall s | rss MB | scan us/row (X: per row; D: per delta row) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| n500 | G | 6 | yes (0 / 0) | 1.0000..1.0000 | 0.52 | 738.19 | 0.47 | 2.04 | 0.0 (0) | 0.98 | 275 | 186 | nan |
| n500 | X | 6 | yes (0 / 0) | 1.0000..1.0000 | 1.06 | 2.02 | 0.11 | 0.19 | 0.0 (0) | 1.00 | 2 | 172 | 1.41 |
| n500 | Z | 6 | yes (0 / 0) | 1.0000..1.0000 | 0.51 | 736.84 | 0.47 | 2.05 | 0.0 (0) | 0.98 | 275 | 185 | nan |

Runs without CHECK ok: 0

**Result: WEAK, not reportable: top-up rounds or rerun (n500 X q_p99_ms: n = 6 < 3 clean pairs).**
