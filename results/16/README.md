# #16: merge by insertion against a full rebuild, 100,000 rows

The files of the study whose [rules](https://github.com/humemai/tiervec/issues/16#issuecomment-7211257104) were written before the first run and whose [result](https://github.com/humemai/tiervec/issues/16#issuecomment-7237049465) keeps `REBUILD` as the default. [BENCHMARKS.md](../../docs/BENCHMARKS.md#the-study-at-100000-rows) has the table and the pins.

| File | What it holds |
|---|---|
| `runs/<cell>.<arm>.r<round>.txt` | The result file of one run, written by `MergeGenerations`. `a10d00` means 10% added and 0% deleted per generation. `REB` rebuilds, `INS` inserts, and `REBaa` rebuilds again (the A/A control). |
| `runs/<cell>.<arm>.r<round>.gc.log` | The GC log of that run. Peak heap is read from it. |
| `runs/<cell>.<arm>.r<round>.meta.json` | The command, the cores, the start and end times, and the core throttle time of that run. |
| `report.py` | The script that computes every figure and verdict from `runs/`. |
| `analysis.txt` | Its output on the benchmark host. |

To compute the figures again, from this folder:

```
uv run --no-project python report.py . main100k
```

The output matches `analysis.txt` except the first line, which names the folder.

Local paths and the host label are replaced in the run files (`kit` is the folder of the job, `main100k` its output, and `study-106` the folder with the data set and the JDK). Nothing else is changed.
