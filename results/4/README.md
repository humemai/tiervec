# #4: the merge policy under a paced write stream

The files of the study whose [rules](https://github.com/humemai/tiervec/issues/4#issuecomment-7213369181) (with the [write amplification bound](https://github.com/humemai/tiervec/issues/4#issuecomment-7202728329)) were written before the first timed run and whose [result](https://github.com/humemai/tiervec/issues/4#issuecomment-7257781005) keeps the default merge policy, with the candidate (`maxSegments` 2, `mergeFan` 2, `mergeTriggerRatio` 0.10, `splitBeam` true) staying opt-in. [BENCHMARKS.md](../../docs/BENCHMARKS.md#the-merge-policy-study-at-100000-rows) has the table and the conditions. The measured code is commit `6088804`, with the harness `PacedWrites` of `src/bench`.

| File | What it holds |
|---|---|
| `runs/<data>.<arm>.r<round>.txt` | The result file of one run, written by `PacedWrites`. The data sets are `sift` (sift128, L2) and `dbpedia` (dbpedia768, cosine). `def` is the current default, `defaa` the same again (the A/A control), `r10` the candidate, `ref` one sealed graph of all rows, and `cap1`, `cap2`, `r05`, and `r20` are information arms. |
| `runs/<data>.<arm>.r<round>.meta.json` | The command, the cores, the start and end times, the start temperature, and the thermal throttle time of that run. |
| `report.py` | The script that computes every figure and verdict from `runs/`. |
| `analysis.txt` | Its output on the benchmark host. |
| `study.py`, `run_ab.sh`, `config.env` | The driver of the rounds, the launcher, and the pins. |
| `data-sift.sha256`, `data-dbpedia.sha256` | The checksums of the data files that the job checked before it started. |
| `env.txt` | The machine, the settings, and the JDK. |

To compute the figures again, from this folder:

```
uv run --no-project python report.py . main
```

The output matches `analysis.txt` except the first line, which names the folder.

To run the study again, the job folder also needs `src/main` and `src/bench` of commit `6088804` under `src/`, a `SHA256SUMS` file over the job, the two data sets, and the paths in `config.env` set for the machine. The launcher also expects the core assignment of the job runner of the benchmark host.

Local paths and the host name are replaced (`kit` is the folder of the job, `kit/main` its output, `study-106` the folder with the DBpedia set and the JDK, `sift-data` the folder with the sift set, and `bench-host` the host), and comments in `study.py` and `run_ab.sh` name the job runner in other words. This changed `study.py`, `run_ab.sh`, `config.env`, `env.txt`, and the files in `runs/`, so the sums in `env.txt` of the first three are those of the files as they ran. Nothing else is changed. Where a script names `PREREG.md`, that is the plan of the job; its rules are the posted comment above. Left out are the compiled classes, the `.log` file of each run (the JVM's one line about incubator modules followed by the same text as the result file), the logs of the job and of the job runner, the short setup run, and the plan.
