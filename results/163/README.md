# #163: what reading a version costs on a tier that receives no writes

The files of the study whose [rules](https://github.com/humemai/tiervec/issues/163#issuecomment-7226814831) were posted before the first timed run and whose [result](https://github.com/humemai/tiervec/issues/163#issuecomment-7245438662) finds all 8 figures within the 3% margin. [BENCHMARKS.md](../../docs/BENCHMARKS.md#the-cost-of-reading-a-version) has the table and the conditions. Arm `A` is commit `38bd427`, before the changes of the issue, arm `B` is commit `1254364`, with them (kept on GitHub by [#196](https://github.com/humemai/tiervec/pull/196)), and arm `Z` is the code of `A` again in its own JVMs.

| File | What it holds |
|---|---|
| `runs/r<round>.<jdk>.<state>.s<slot>.<arm>.txt` | The result file of one run, written by `TierSearch`. `j21` and `j25` are the JDKs. The states are `clean-empty`, `clean-tail`, `hidden-empty`, and `hidden-tail`. |
| `runs/r<round>.<jdk>.<state>.s<slot>.<arm>.meta.json` | The command, the cores, the start and end times, and the thermal throttle time of that run. |
| `units/r<round>.<jdk>.<state>.done` | The runs of one unit (one round, JDK, and state) in the order they ran, and the temperature at its start. |
| `report.py`, `spec.py` | The script that computes every figure and verdict from `runs/` and `units/`, and the arms, states, figures, and limits that it reads. |
| `analysis.txt` | Its output on the benchmark host. |
| `harness/`, `study.py`, `run_ab.sh`, `compile.sh`, `config.env` | The harness: the two Java classes that were measured with, the driver of the rounds, the launcher, the compile step, and the pins. |
| `sizing.py`, `sizing.out.txt` | The simulation made before the run to choose the number of rounds, on assumed spreads, and its output. |
| `env.txt` | The machine, the settings, the JDKs, the SHA-256 of every file of the job, and the classes that differ between the arms. |
| `ident.json`, `classes-*.sha256`, `classes-changed.txt`, `answers.json` | The hashes of the compiled classes, which of them differ between the arms, and the checksum of the answers that every run of a JDK and state had to give. |

To compute the figures again, from this folder:

```
uv run --no-project python report.py main .
```

The output matches `analysis.txt`.

To run the study again, the job folder also needs the two source trees, which are `src/main` of the two commits (`git archive <commit> src/main`, unpacked into `src/A` and `src/B`), a `SHA256SUMS` file over the job, and the paths in `config.env` set for the machine. The launcher also expects the core assignment of the job runner of the benchmark host.

Local paths and the host label are replaced (`kit` is the folder of the job, `kit/main` its output, `study-106` the folder with the JDKs, and `bench-host` the host), and one comment in `run_ab.sh` no longer names the host. This changed `config.env`, `env.txt`, `run_ab.sh`, and the `meta.json` files, so the sums in `env.txt` of `config.env` and `run_ab.sh` are those of the files as they ran. Nothing else is changed. Where a script names `PREREG.md`, that is the plan of the job; its rules are the posted comment above. Left out are the compiled classes, the `stderr` file of each run (the one line that the JVM prints about incubator modules), the logs of the job and of the job runner, and the plan.
