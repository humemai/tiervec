# Results of the core bake-off as data

One file per finished run: `<kit>/<run>.json`. The tables are in [`../RESULTS.md`](../RESULTS.md), which [`make_tables.py`](make_tables.py) writes from these files.

To add a run, copy its kit folder from the study host (`config.env`, `settings.tsv`, and `results/<run>`) and run:

```
uv run --no-project python research/752-core-bakeoff/results/import_run.py <copy of the kit>/results/<run>
```

It writes the file and `RESULTS.md`. A `beside` or `filtered` run is kept as its result line, in `<kit>/<run>.jsonl`, with two keys added: `cores` (the quota in the label line of `env.txt`, or `--cores`) and `env_loadavg` (the load average of the host at the start, from `env.txt`). The other options are for the `.json` runs only: a run without a result line needs `--reason`, and `--version` unless it is tiervec; `--note` and `--replaced-by` are optional. `--cores` gives the CPU quota when a quota limits the cores. `make_tables.py --check` fails when `RESULTS.md` is not up to date.

Each `.json` file holds the kit, the params, the library version, the cores, the build threads, the status, and the whole last result line of the run (`result`, `null` when there is none). Absolute paths are replaced by `<path>/<last part>`. Host names are not stored. Left out of the kits: build, smoke, and exact-answer (`truth`) folders, console logs, and environment files.

## The clean round

A kit named `fair-752-clean-*` is imported whole, or one run folder of it at a time. Keep the folder name of the kit, and put the results of the other host in `peers/<host>/`, as the kit's `summary` label expects them:

```
uv run --no-project python research/752-core-bakeoff/results/import_run.py <copy of the kit>
uv run --no-project python research/752-core-bakeoff/results/import_run.py --drop <candidate> --size 100k --after-round 3 --reason "..."
```

It takes result lines of the driver's version 2 only, and no other kit's lines of that version. A run without its `RAN` file, made with other pins than `config.env`, or with `KIT_` overrides is left out and named. Each run is one file, `<kit>/<host>/<run>.json`, with the claim's resources and the load beside it from `env.txt`; no host name or path is stored. `picked.tsv`, `chosen.tsv`, and `names.tsv` are copied from the kit, and `--drop` writes `dropped.tsv`: a dropped candidate keeps its rows. [`clean.py`](clean.py) writes the tables, above the earlier rounds in [`../RESULTS.md`](../RESULTS.md).

