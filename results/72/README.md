# #72: SQ8 against float32, timed half, laptop compare lane (2 cores)

The speed question of [#72](https://github.com/humemai/tiervec/issues/72): is the sealed graph with `sq8=true` faster than fp32 at matched recall@10 (0.95 and 0.99), on the JVM and as a native image. The rules were fixed before any timed run: [`kit/PREREG.md`](kit/PREREG.md) (the unparking comment on #72 of 2026-12-11 names the kit checksum). Each round is three fresh processes, fp32, sq8, and `aa` (fp32 again, the A/A control); a cell has no verdict unless the median aa/fp32 p50 ratio is within [0.95, 1.05]. Laptop compare lane of 2 E cores with turbo off: only the ratios are results, the microseconds match no other host.

## Labels

Each folder has `summary.md` (the tables, produced by `kit/judge.py`), `runs/` (the output of every process, with its `meta.json` and the co-runner lists before and after), `logs/`, `env.txt`, `DONE` where the label finished, and the lane evidence of the Worker (`lane-evidence.json`, `lane-samples.jsonl`, `lane-usage.json`: the co-running jobs on the other compare lanes, throttle counters, temperatures).

| Label | What | Rounds needed | Status |
|---|---|---|---|
| [`jvm-100k`](jvm-100k/summary.md) | JVM, sift128 and dbpedia768 at 100,000 rows | 10 clean | finished |
| [`nat-100k`](nat-100k/summary.md) | native image, the same | 10 clean | finished |
| [`jvm-1m-sift`](jvm-1m-sift/summary.md) | JVM, sift128 at 1,000,000 rows | 5 clean | finished |
| [`nat-1m-sift`](nat-1m-sift/summary.md) | native image, the same | 5 clean | finished |
| [`jvm-1m-dbp-a`](jvm-1m-dbp-a/summary.md) | JVM, dbpedia768 at 999,000 rows, rounds 1 to 3 | 3 | no result: every sq8 run stopped with `BuildRefusedException` (the rebuild needs about 14.43 GiB, the heap of 14 GB had 14.00 GiB) |

## Amendment 1 and what is still to run

[Amendment 1](kit/PREREG.md) (2026-12-12, before any valid pair of the cell) raises the heap of the dbpedia768 999,000-row cell to 18 GB for both arms; every other rule is unchanged. `jvm-1m-dbp-a` is kept as the evidence for it. Still to run, under new OUT labels on a host with the memory: dbpedia768 at 999,000 rows, JVM (`jvm-1m-dbp-a/-b/-c`) and native image (`nat-1m-dbp-a/-b/-c`).

## The kit

`kit/` is the kit as it ran, including Amendment 1. It replaces the copy first published with the rules (pinned to commit `c3f2a7fd`): `PREREG.md`, `README.md`, `config.env` (commit `03a3b46c`, 2 build threads, GraalVM Community 25.0.4.1.1), `run.sh`, `judge.py`, `prep_set.py` and `SHA256SUMS` changed, and `run_ab.sh` and `ESTIMATE.md` are added. `sha256sum -c SHA256SUMS` inside `kit/` checks it. Paths in the run files name `/home/tk/build-scratch/...`, the work folder of the run.
