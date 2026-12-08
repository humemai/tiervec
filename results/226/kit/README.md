# #226: checkpoint cost of a tier, after #240 and #269

The kit of the timed re-measure of `TieredIndex.checkpoint` (after one change, unchanged, and the first call after `open`) at 20, 200, and 2,000 rows. The rules are in `PREREG.md` and were written before any timed run. Nothing here is a result: the folder holds the kit only.

| File | What it holds |
| --- | --- |
| `PREREG.md` | The question, the cases, the validity rule, and the decision |
| `config.env` | The pins: commit, JDK, paths |
| `harness/ai/humem/tiervec/CheckpointCost.java` | The benchmark class, on the public API |
| `run.sh` | The launcher: `OUT=smoke bash run.sh` (setup check) or `OUT=main bash run.sh` (the study, about 1 hour) |
| `lib.sh`, `selfcheck.sh` | The co-runner list and (study 72) the throttle read, sourced by `run.sh`. `bash selfcheck.sh` checks them on a 100,000-line `ps` listing and (72) with two reads of the counters in a row; `run.sh` runs it before any timed work |
| `judge.py` | Judges each run and prints the verdict tables: `uv run --no-project python -I -B judge.py report <out> main` (set `KIT_TIERS=200`) |
| `SHA256SUMS` | Sums of the files above; `run.sh` refuses a kit that differs |

The launcher expects the job runner to start it with `taskset` on its own cores (at least 2, not all). It needs the pinned JDK (`KIT_JDK`) and a clone with the commit (`KIT_REPO`).
