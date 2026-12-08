# Checkpoint cost, timed re-measure, 2026-12-08 (#226)

Kit `results/226/kit` at `43a8c253`, run on the laptop in the compare lane on cores 8 and 9 (E cores at 1.7 GHz, turbo off), with other lanes running beside it (load average 25 to 28 at launch, `env.txt`).

- `summary.md`: the kit's own report. The pre-registered verdict is NOT READ: 12 of 17 runs fail the A/A control of 1.10.
- `runs/*.json`: one file per run, the per-tier nanoseconds of every case (`nsByTier`).
- `env.txt`, `lane-evidence.json`, `lane-usage.json`: host, pins, and the lane's co-runners and CPU use.

The descriptive reading (all finished runs, not the pre-registered verdict) is in the issue comment that links this folder.
