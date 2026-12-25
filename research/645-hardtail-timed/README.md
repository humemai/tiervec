# tiervec-hardtail-20261218b (humemai/tiervec#645)

Which `hardTailFactor` is best, 2, 4 (default) or 8, when a writer is faster than the seals? Screen S44 (#636, results in #644) left 2 and 8 as candidates on counts only (Java era). This kit times them on the Rust build. Everything below was written before any scored run of this kit.

`src/` is `git archive <COMMIT> rust` of humemai/tiervec (the commit is in `COMMIT`, a commit of the branch `study/645-hardtail-timed`, the one before the squash merge of its PR; the program is `rust/examples/churn645.rs`). `SHA256SUMS` pins this folder: a change is a new kit.

## Shape (the part `hard`, a10k, of S44, in Rust)

One `TieredIndex` of 10,000 live rows (768 dimensions, cosine, the first 10,000 rows of `wiki-cohere-768`), defaults except `tailAgeMs` 0 (no seal by age, as S44) and `hardTailFactor` of the arm. The host's executor holds the maintenance task and runs it every 20,000 written rows, or at once when the active tail has reached `hardTailFactor * max(tailLimit, smallLimit)` rows (4,000, 8,000, 16,000 rows; the executor looks every millisecond, as a host that waits for room does). The window: 100,000 writes (10 turnovers), each a replace of a uniformly drawn live id by the next row of the file, offered at 5,000 per second, and 200 searches per second (k 10, default beam, 100 fixed queries in turn) on another thread. Latency counts from the scheduled start. The load of the 10,000 rows is not measured and the tier settles before the window starts. After the window recall@10 is scored against exact answers over the live rows.

## Arms

| arm | `hardTailFactor` |
|---|---|
| `hf2` | 2 |
| `hf4` | 4 (default, the control) |
| `hf8` | 8 |

## Rounds and validity

A timed claim runs `HT_ROUNDS` (5) rounds. A round runs the three arms one after another, each a fresh process, in an order rotated by the round number, so that neighbours and heat reach every arm alike. The first three rounds decide; rounds 4 and 5 are the top-up of the 5 percent rule (a spread above 5 percent of a paired ratio among the first three asks for the others). Ratios are paired per round and reported as the median, lowest and highest. A round whose throttled time (growth of `throttle_ms` of `$HUMEMOPS_RUN_SAMPLES`) is above 1 percent of its wall time is invalid and runs again, at most twice; three invalid attempts: `not decided because of heat` (exit 3). A timed claim without `HUMEMOPS_RUN_SAMPLES` stops at once (exit 2). A cell that scored no search or has recall 0 exits 3. `rounds.tsv` records load, busy percentage and CPU pressure as a description only; other jobs are the point of the interleaving and do not invalidate a round.

## Decision rule (chosen by me, written before any scored run; the issue fixed the question and the three arms but no pass rule)

Per round the ratio of an arm to `hf4`, read from `analysis.md`:

1. Recall first: an arm is out when its recall@10 is more than 0.005 below `hf4` in any round (the tolerance of S44).
2. `hf2` moves the default when the median ratio of search p99 is at most 0.90 with every round below 1.0, the median ratio of add p99 (from the scheduled start, so the waits of the writer are in it) is at most 1.25, and the median ratio of CPU per 1,000 writes is at most 1.25.
3. `hf8` moves the default when the median ratio of CPU per 1,000 writes is at most 0.80 with every round below 1.0, the median ratio of search p99 is at most 1.10, and the add p99 is never above `hf4`.
4. Otherwise 4 stays. Both moving: the issue states both wins and the owner picks. The thresholds are not tuned after the numbers. Reported beside them and deciding nothing: search p50, stall time (service above 5 ms), backpressure waits, rows built per row written, peak tail rows, segments, forced and lag-started runs.

## Claims

Order: `build`, `smoke`, then `ab`. Environment from the Worker: `HUMEM_HOST_CPU` (threads: 4 build threads of the tier at 6 or more), `HUMEMOPS_RUN_SAMPLES`. Paths: `HT_DATA` (default `$HOME/build-scratch/mmdb-data/vectors`, then `/bulk/$USER/mmdb-data/vectors`), `HT_ROOT` (default `$HOME/build-scratch/tiervec-hardtail-work-20261218`).

| study | out | cpu | memory_gb | est. hours | after | measured or estimated memory |
|---|---|---|---|---|---|---|
| `tiervec-hardtail-20261218b` | `build` | 3 | 4 | 0.1 | none | cargo release build of one example; the laptop build ran in a 6 GiB scope, 19 s after the dependencies were built |
| `tiervec-hardtail-20261218b` | `smoke` | 6 | 2 | 0.1 | `build` | measured on the laptop: peak resident set 0.39 to 0.42 GB per program at 10,000 rows and 40,000 writes |
| `tiervec-hardtail-20261218b` | `ab` | 6 | 2 | 0.5 | `smoke` | measured 0.42 GB peak resident set at 40,000 writes (laptop, 3 threads); 100,000 writes hold 2.5 times more replacement vectors (0.31 GB instead of 0.12 GB), so about 0.6 GB is expected, NOT measured at full size; 2 GB is three times that |

Estimated hours: one cell is about 20 s of window plus load, settle and the recall scoring (about 40 s on the laptop at 40,000 writes); 5 rounds of 3 arms are about 15 cells, some of them stalled by the hard tail. The estimate is not measured at full size. The process takes about 2.5 to 3.5 cores (CPU seconds over wall seconds on the laptop); 6 cores hold it with the searcher and the writer.

## Output

`$OUT/counting/*.jsonl` (one file per cell: arm and round), `$OUT/rounds/rN-aM/` (every attempt, with `order.txt`), `$OUT/rounds.tsv`, `$OUT/ATTEMPT-COUNTS`, `$OUT/analysis.md` (all tables and the decision lines, from `analyze_hardtail.py`; nothing is typed).

## Changes from tiervec-hardtail-20261218 (no scored run of it exists)

- Heat rule: a round was invalid after any throttled millisecond; now above 1 percent of its wall time (`HEAT_MAX_PCT`), the bound of the Worker and of `quant-screen-timed-20261217b`. `throttle_ms` starts again at 0 when the Worker restarts; the growth is then the new total. `rounds.tsv` has a new column `wall_s`.
- `build` reads the cargo version inside `src/rust`, where the toolchain is pinned; outside it the claim failed after a good build.
