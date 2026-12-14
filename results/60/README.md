# #60: many writers and readers on one index

The files of the run `tiervec60-cw-laptop-20261208@w768-1m` for [#60](https://github.com/humemai/tiervec/issues/60): one `TieredIndex` at 1,000,000 rows and 768 dimensions with 0 to 8 writer threads and 1 to 8 reader threads, on cores `0-3` of a laptop. The kit is [`research/60-concurrent-writers`](../../research/60-concurrent-writers/README.md) at commit `dfedc24b`. The kit has no bar, so the record states validity per cell and the figures, and no pass or fail.

| File | What it holds |
| --- | --- |
| `results.tsv` | The program's table, one row per cell (columns as in the kit README). |
| `run.log` | The program's log (`CELL`, `WAIT`, `LOADED`, `SELFCHECK`, `PEAK` lines). The home folder in the data path is replaced by `$HOME`. |
| `run-samples.jsonl` | The Worker's samples of the run, about one a minute: foreign CPU, clocks, package temperature, throttle time. |
| `run-evidence.json` | The Worker's summary of those samples. |
| `env.txt` | The cores the job was allowed (`Cpus_allowed_list=0-3`). |
| `run_ab.sh`, `config.env` | The launcher and the pins as they ran. `run_ab.sh` is the kit's copy with the 2026-12-12 amendment (no `taskset`, the Worker confines the job); the folder in `research/` still has the old one. The home folder is replaced by `$HOME`. |
| `report.py` | Computes the validity of each cell and every figure of the comment on #60. |
| `analysis.txt` | Its output. |

To compute the figures again, from this folder:

```
uv run --no-project python -I report.py .
```

The output matches `analysis.txt`.

Five closed-loop cells (7 to 11, not read here because of foreign CPU) ran again as `w768-1m-redo` (kit amendment of 2026-12-14), together with cells 4 to 6 as a check. Its files are in [`w768-1m-redo/`](w768-1m-redo/), in the same form (its `analysis.txt` is `report.py` run in that folder: `uv run --no-project python -I ../report.py .`). All 8 of its cells are read, and its figures replace those of cells 7 to 11 here. `w768-1m-redo/comment.py`, run from the repository root, prints the comparison posted on #60. An earlier attempt of the redo on 2026-12-14 was not read in any cell (foreign CPU from other work on the laptop) and is not kept here.
