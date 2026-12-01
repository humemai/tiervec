# #181: graph chunks of 64 slots against 1,024

The files of the two runs of the study whose [rules](https://github.com/humemai/tiervec/issues/181#issuecomment-7226815283) were posted before the first timed run. The first run (2026-11-29) read 1 of the 8 figures (5 are WEAK, 2 are INVALID), so by those rules it did not decide, and the whole study ran once more, unchanged ([result of the first run](https://github.com/humemai/tiervec/issues/181#issuecomment-7263159932)). The second run (2026-12-01), the one that the rules report and that decides all 8 figures, read none of them (2 are WEAK, 6 are INVALID). No figure is COST in it, so 64 slots neither passes nor fails: the timed condition stays open, and the rules allow no further rerun. Arm `A` is commit `9754ef8` (`CHUNK_SHIFT` 10), arm `B` is commit `570cfcc` (`CHUNK_SHIFT` 6, [idea S3](../../docs/SCREEN-IDEAS.md#s3-results), on the branch `research/s3-small-chunks`, not merged), and arm `Z` is the code of `A` again in its own JVMs.

The files of the first run are in this folder, and those of the second run are in [`second/`](second), under the same names. The harness and the scripts are the same for both and are kept once.

| File | What it holds |
|---|---|
| `runs/r<round>.<jdk>.<size>.s<slot>.<arm>.txt` | The result file of one run, written by `GraphSize`. `j21` and `j25` are the JDKs. The sizes are `rows10k` and `rows100k`. |
| `runs/r<round>.<jdk>.<size>.s<slot>.<arm>.meta.json` | The command, the cores, the start and end times, and the thermal throttle time of that run. |
| `units/r<round>.<jdk>.<size>.done` | The runs of one unit (one round, JDK, and size). |
| `report.py`, `spec.py` | The judging script and the figures and limits it applies. It computes every figure and verdict from `runs/` and `units/`. |
| `analysis.txt` | Its output on the benchmark host. |
| `check.py` | A second reading of the same rules, written after the run: the validity conditions, the verdicts, and the spread between runs of the unchanged code. It prints no ratio of `B` over `A`. |
| `harness/`, `study.py`, `run_ab.sh`, `compile.sh`, `config.env` | The harness: the Java classes that were measured with, the driver of the rounds, the launcher, the compile step, and the pins. |
| `sizing.py`, `sizing.out.txt` | The simulation made before the run to choose the number of rounds, on assumed spreads, and its output. |
| `env.txt` | The machine, the settings, the JDKs, and the SHA-256 of every file of the job. |
| `answers.json`, `ident.json`, `classes-*.sha256`, `classes-changed.txt` | The checksum of the answers per JDK and size, the hashes of the compiled classes, and the classes that differ between `A` and `B`. |

To compute the figures again, from this folder (first run, then second run):

```
uv run --no-project python -B report.py main .
uv run --no-project python -B check.py .
uv run --no-project python -B report.py main second
uv run --no-project python -B check.py second
```

For each run the output of `report.py` matches its `analysis.txt`, and it exits with status 6, the code of a run with an INVALID figure. For the first run it prints a ratio for the one figure that this run read. That ratio decides nothing: the second run is the one that decides, for all 8. For the second run it prints no ratio of `B` over `A`.

To run the study again, the job folder also needs the two source trees, which are `src/main` of the two commits (`git archive <commit> src/main`, unpacked into `src/A` and `src/B`), a `SHA256SUMS` file over the job, and the paths in `config.env` set for the machine. The launcher also expects the core assignment of the job runner of the benchmark host.

Local paths and the host name are replaced (`kit` is the folder of the job, `kit/main` its output, `study-106` the folder with the JDKs, and `bench-host` the host), and comments in `study.py` and `run_ab.sh` name the job runner in other words. This changed `study.py`, `run_ab.sh`, `config.env`, `env.txt`, and the `meta.json` files, so the sums in `env.txt` of `study.py`, `run_ab.sh`, and `config.env` are those of the files as they ran. Nothing else is changed. Where a script names `PREREG.md`, that is the plan of the job; its rules are the posted comment above. Left out are the compiled classes, the source trees, the `stderr` file of each run (the one line that the JVM prints about incubator modules), the logs of the job and of the job runner, the file that declares the exit codes, the short setup run, and the plan.
