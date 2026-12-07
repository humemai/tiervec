# Release gates on the benchmark host (#321)

The kit that ran the release gates of [#321](https://github.com/humemai/tiervec/issues/321) on the benchmark host, one claim per run, with the result files of every finished run. The gates and their bars are in [`results/321/gates.properties`](../../results/321/gates.properties) and [docs/BENCHMARKS.md](../../docs/BENCHMARKS.md#the-release-gates). The program that measures them is `ScaleGate` in `src/bench`. These files are records of what ran, not supported code.

| File | What it is |
|---|---|
| `run_ab.sh` | The script of one claim: `build` (compile `src/` of the kit), `check` (the data files have the expected sizes), or `d<dim>-<size>-<budget>-r<N>` (run N of the gates at that dimension and size, alone). Every kit used these bytes. |
| `check_data.py` | The size check of the data files that the claim `check` runs. |
| `kits/<kit>/README.txt` | Which harness commit the kit holds, why a new kit was made, and which claims it queued. |
| `kits/<kit>/config.env` | The pins of the kit: JDK, data directory, work directory. |
| `kits/<kit>/SHA256SUMS` | The checksums that `run_ab.sh` checks before it starts. They cover the `src/` archive of the kit, which is not copied here: it is `git archive` of the harness commit that the kit README names. |
| `summarize.py` | Prints the counts of PASS, FAIL, and NOT-RUN per run and the checks that failed, from the result files. |

The result files of the runs are in [`results/321/runs/<kit>/<claim>/`](../../results/321/runs): `result.txt` and `gates.tsv` (the harness output), `lane-usage.json` and `lane-evidence.json` (what the host lane recorded about the run: cores, governor, temperature, throttling). To print the table of the runs:

```
uv run --no-project python -I research/321-release-gates/summarize.py
```

A failed gate is a result. A gate that fails on the defaults is fixed in the code and then run again in a new kit, so an old kit stays as the record of the failure and its harness commit says which code failed. Only runs that had finished when this was published are here.

## Edits

I replaced the home directory in paths with `~`. The checksums in `SHA256SUMS` are those of the files as they ran, so they do not match the path-edited copies here.

## What is not here

- The data files (Cohere Wikipedia 768-dimensional and Caselaw 1,536-dimensional vectors and their exact answers): [`bench/vectors/manifest.json`](../../bench/vectors/manifest.json) lists them with their sources.
- The `src/` archive of each kit, the compiled classes, the index files of a run, `answers.txt` (about 1 MB per run), the lane samples, and the night log.
