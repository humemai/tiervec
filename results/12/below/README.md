# Timing `filterScanBelow` 0.02 against the default 0 (issue #12)

The [filter range study](../README.md) proposed `filterScanBelow` 0.02 as the default, but it did not time 0.02 itself (which decides from a sample of 256 rows) and had no tier with several segments. These timed runs check that proposal. The [rules](<https://github.com/humemai/tiervec/issues/12#issuecomment-7263120966>) were posted before the runs and are copied in `rules.md`. One [amendment](<https://github.com/humemai/tiervec/issues/12#issuecomment-7267937029>), posted before the run resumed, moved only the stop time, from 11:00 to 18:30 KST on 2026-11-30. These runs change no default.

## What was measured

- Program: `FilterRange` at commit `9b6063f`, which is `main` at `e068d5b` plus two commits that change only the benchmark program. Two arms in one JVM: `walk` searches with `filterScanBelow` 0 (the default), `below` with 0.02, on the same filters.
- Data: sift128 and DBpedia at 768 and 1536 dimensions, the files of the study before (`data.sha256`, equal to `../data.sha256`).
- Layouts: one sealed graph at 10,000 and 100,000 rows, and a tier of 8 equal sealed segments of 12,500 rows (100,000 rows, empty tail). The graphs and tiers were built once and read from disk.
- Filters: random, positive, and negative, at the shares 0.001, 0.005, 0.01, 0.015, 0.02, 0.03, 0.05, 0.1, and 0.5.
- Runs: 3 rounds, in each one fresh JVM per layout, data set, and size. Per cell one pass that is not counted, then 3 timed passes, the order of the arms alternating. 200 queries per cell, 100 in the tier. `k` 10, `ef` 100.
- Measures: per cell and round, the ratio of the time at 0.02 to the time at 0, for the p50, the mean, and the p95 per search; recall@10 against a brute force scan of the allowed rows; and the share of searches (in the tier: of searched segments) that were scanned from the start. The verdicts and the pass rule are in `rules.md`.

## Host

My laptop: Intel(R) Core(TM) Ultra X9 388H, Linux 7.0.0-44-generic, Temurin 25.0.5+8, `-Xms3g -Xmx3g -XX:+AlwaysPreTouch`, Vector API on, one search thread. The JVM was pinned to cores 6 and 7 (efficiency cores), governor `powersave`, turbo on, on mains power (`env.txt`). One timed JVM ran at a time under an exclusive lock. Start temperature 45 to 58 C, package throttle 0 ms, and other processes used 0.006 to 0.050 of one core on cores 6 and 7 (the limit for a valid run was 0.2).

## Result

From `analysis.txt`:

```text
runs valid: 27 of 27; invalid: 0
cells with 3 rounds: 243 of 243
1 recall: smallest recall difference (0.02 minus default) +0.0000; cells below -0.001: 0
2 no cost: cells slower in p50 or mean: 0
3 gain: cells at shares up to 0.01 that are not faster in p50: 0 (of 81)
outcome: PASSED
```

speed = default time / 0.02 time (median over rounds), above 1: 0.02 is faster; counts are faster / same / slower cells.

| Share | Segments scanned from the start | p50 speed | mean speed | p95 speed | Cells by p50 | Cells by mean |
|---|---|---|---|---|---|---|
| 0.001 | 1.00 | 3.32 to 58.26 | 3.34 to 57.57 | 3.79 to 48.23 | 27 / 0 / 0 | 27 / 0 / 0 |
| 0.005 | 0.99 to 1.00 | 2.93 to 40.54 | 2.93 to 40.14 | 3.27 to 36.38 | 27 / 0 / 0 | 27 / 0 / 0 |
| 0.01 | 0.93 to 0.98 | 2.59 to 28.36 | 2.22 to 15.45 | 1.03 to 24.40 | 27 / 0 / 0 | 27 / 0 / 0 |
| 0.015 | 0.74 to 0.86 | 2.34 to 22.00 | 1.77 to 5.72 | 0.99 to 2.65 | 27 / 0 / 0 | 27 / 0 / 0 |
| 0.02 | 0.53 to 0.67 | 2.10 to 16.76 | 1.43 to 2.60 | 1.00 to 1.63 | 27 / 0 / 0 | 27 / 0 / 0 |
| 0.03 | 0.14 to 0.31 | 1.00 to 1.75 | 1.06 to 1.39 | 0.99 to 1.13 | 11 / 16 / 0 | 26 / 1 / 0 |
| 0.05 | 0.00 to 0.05 | 0.97 to 1.04 | 0.99 to 1.04 | 0.98 to 1.03 | 0 / 27 / 0 | 0 / 27 / 0 |
| 0.1 | 0.00 | 0.97 to 1.01 | 0.97 to 1.01 | 0.98 to 1.03 | 0 / 27 / 0 | 0 / 27 / 0 |
| 0.5 | 0.00 | 0.95 to 1.01 | 0.95 to 1.01 | 0.96 to 1.01 | 0 / 27 / 0 | 0 / 27 / 0 |

The table per data set, size, and layout, and every cell with its times, are in `analysis.txt`.

## What it does not show

- Other hardware, more search threads, or searches that run at the same time.
- 1,000,000 rows, a tier with rows in its tail, and thresholds other than 0.02.
- A filter that costs more than a lookup in an array. A scan from the start asks the filter about every row, so a costlier filter moves the balance toward the walk.
- The p95 is reported, not judged by the pass rule.

## Files

| File | What it holds |
|---|---|
| `rules.md` | The rules as posted on the issue |
| `analyze.py`, `analysis.txt` | The tables and the verdicts, and the exact output of `uv run --no-project python -I analyze.py .` in this directory |
| `run_timed.sh` | The timed runs, as run. It reads the lock and gate functions of the host from the script that `GATES_LIB` names, which is not in the repository. The second start ran with the amended stop time (`NIGHT_DEADLINE`) |
| `prep.sh` | Compiles the commit and builds the graphs and tiers, as run |
| `run.log` | The log of the timed runs: round 1 paused at 07:57 KST, its 6 finished runs were kept, and the run in flight was dropped and run again after the restart |
| `unit.log` | The log of the service that ran `prep.sh` and `run_timed.sh`: the compile of `9b6063f` at each start, the smoke runs, and the pause |
| `env.txt` | The host and the JDK at each start |
| `data.sha256` | The checksums of the vectors and queries |
| `builds/<layout>-<set>-<rows>.log` | The builds of the graphs and tiers. They ran at `b711683`, the commit before `9b6063f`; the library is the same in both, because `9b6063f` changes only a check in the benchmark program |
| `timed/r<round>/<layout>-<set>-<rows>/` | `result.txt`, `timed.tsv`, and `meta.json` (start temperature, wall time, package throttle time, CPU time of the JVM and of other processes on cores 6 and 7) of one run |

Home directory paths in the files are shortened to `~`. The `run.out` of each run is its `result.txt` after one line of JVM warning, so it is not kept.
