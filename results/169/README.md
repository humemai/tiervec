# #169: what the fixed lane-sum order of the graph kernels costs

The files of the study whose [rules](https://github.com/humemai/tiervec/issues/169#issuecomment-7224291468) were posted before the first timed run and whose [result](https://github.com/humemai/tiervec/issues/169#issuecomment-7257418051) finds that the fixed order of [#105](https://github.com/humemai/tiervec/pull/105) costs search speed. [BENCHMARKS.md](../../docs/BENCHMARKS.md#the-cost-of-the-fixed-lane-order) has the table and the conditions. Arm `A` is commit `cbc3be7`, the parent of the merge of #105, arm `B` is commit `9128fa7`, that merge, and arm `Z` is the code of `A` again in its own JVMs.

| File | What it holds |
|---|---|
| `runs/r<round>.<jdk>.<kind>.s<slot>.<arm>.txt` | The result file of one run. `j21` and `j25` are the JDKs. The kinds are `micro` (the kernels, written by `KernMicro`) and `search` (written by `SearchP50`). |
| `runs/r<round>.<jdk>.<kind>.s<slot>.<arm>.meta.json` | The command, the cores, the start and end times, and the thermal throttle time of that run. |
| `units/r<round>.<jdk>.<kind>.done` | The runs of one unit (one round, JDK, and kind) in the order they ran, and the temperature at its start. |
| `report.py` | The script that computes every figure and verdict from `runs/` and `units/`. |
| `analysis.txt` | Its output on the benchmark host. |
| `harness/`, `study.py`, `run_ab.sh`, `compile.sh`, `config.env` | The harness: the Java classes that were measured with, the driver of the rounds, the launcher, the compile step, and the pins. |
| `sizing.py`, `sizing.out.txt` | The simulation made before the run to choose the number of rounds, on assumed spreads, and its output. |
| `env.txt` | The machine, the settings, the JDKs, and the SHA-256 of every file of the job. |
| `ident.json`, `classes-*.sha256` | The hashes of the compiled classes. |

To compute the figures again, from this folder:

```
uv run --no-project python report.py main .
```

The output matches `analysis.txt`.

To run the study again, the job folder also needs the two source trees, which are `src/main` of the two commits (`git archive <commit> src/main`, unpacked into `src/before` and `src/after`), a `SHA256SUMS` file over the job, and the paths in `config.env` set for the machine. The launcher also expects the core assignment of the job runner of the benchmark host.

Local paths and the host name are replaced (`kit` is the folder of the job, `kit/main` its output, `study-106` the folder with the JDKs, and `bench-host` the host), and comments in `study.py` and `run_ab.sh` name the job runner in other words. This changed `study.py`, `run_ab.sh`, `config.env`, `env.txt`, and the `meta.json` files, so the sums in `env.txt` of `study.py`, `run_ab.sh`, and `config.env` are those of the files as they ran. Nothing else is changed. Where a script names `PREREG.md`, that is the plan of the job; its rules are the posted comment above. Left out are the compiled classes, the `stderr` file of each run (the one line that the JVM prints about incubator modules), the logs of the job and of the job runner, the short setup run, and the plan.
