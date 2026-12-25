# Timed A/B of `hardTailFactor` 2, 4, and 8 (#645)

I ran the timed comparison on 2026-12-18 and `hardTailFactor` stays at 4. Neither 2 nor 8 met the rule I wrote before the run.

Measured: 10,000 live rows of 768 dimensions (cosine), 100,000 replacing writes at 5,000 per second with 200 searches per second, 5 rounds on one shared host, commit `d343058`. Each figure is the ratio to 4 in the same round, median over the rounds, and for search p99 also the lowest and highest round. Below 1 means less than with 4.

| | 2 | 8 |
|---|---:|---:|
| search p99 | 0.907 (0.034 to 13.691) | 5.336 (1.851 to 40.654) |
| add p99 | 0.519 | 1.557 |
| CPU per 1,000 writes | 0.840 | 0.980 |
| peak tail rows | 0.539 | 1.068 |

2 needed a search p99 ratio of at most 0.90 with every round below 1, and it did not get there. 8 needed to cut CPU to 0.80 or less, and it did not. Recall stayed within 0.005 of 4 in every round. The search p99 varied a lot between rounds, and the code has changed since this commit.

## What this run does not show

The run does not show how 8 behaves at its limit. With 8 the limit is 16,000 tail rows, more than the 10,000 live rows, and no run with 8 was forced by it: `forced_runs` is 0 and `lag_runs` is 1 in all five rounds (the peak tail was 8,969 to 9,094 rows). With 2 and with 4 the limit forced the one triggered run of every round. The arms also ended with different segment counts (4 to 6 with 2, 1 to 2 with 4 and with 8), which bears on the search times.

## Files

| File | What it is |
|---|---|
| `counting/` | One result line per arm and round |
| `analysis.md` | The main figures per arm and round, and the decision, written by `analyze_hardtail.py`. Segments, seals, merges, `forced_runs`, and `lag_runs` are only in `counting/` |
| `rounds.tsv`, `ATTEMPT-COUNTS` | Load and heat per round, and which attempt counts |

The kit and its rules are in [`research/645-hardtail-timed/`](../../research/645-hardtail-timed/README.md). The table above is printed by `uv run --no-project python -I research/645-hardtail-timed/table.py results/645/counting`. The record of the host that ran it is not published.

Commit `d343058` is reachable with `git fetch origin refs/pull/706/head`. The kit is published as it ran, without its `src/`: before running it, recreate it from the repository root with `mkdir research/645-hardtail-timed/src && git archive d343058 rust | tar -x -C research/645-hardtail-timed/src`, or the checksum check stops. `table.py` was added after the run and is not in `SHA256SUMS`. Faults in the kit that did not change these numbers, to fix before it is used again: an unreadable throttle sample counts as 0; the analysis script gives a verdict even when rounds are missing, and uses all rounds where the kit's rule lets the first three decide; a second run into the same folder keeps the old result files; a failed analysis still ends the claim with success; and rows with failed maintenance would still enter the verdict (none of these rows has one).
