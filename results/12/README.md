# The filter range study (issue #12)

The counting screen S19 ([rules and results](../../docs/SCREEN-IDEAS.md#the-filter-range-screen), files in [`../screen/46287299837`](../screen/46287299837)) and its timed runs ([rules](https://github.com/humemai/tiervec/issues/12#issuecomment-7259373683)).

| File | What it holds |
|---|---|
| `analyze.py`, `analysis.txt` | The tables and the verdicts, from the result files |
| `prep.sh` | Prepares the DBpedia set and builds one graph per data set and size, as run |
| `run_timed.sh` | The timed runs. As run, except one line: the path of the script with the lock and gate functions of the host is now the variable `GATES_LIB` |
| `run.log` | The log of the timed runs |
| `data.sha256` | The checksums of the vectors and queries, equal to those of the screen run |
| `timed/r<round>/<set>-<rows>/` | `result.txt`, `timed.tsv`, and `meta.json` (start temperature, wall time, package throttle time) of one run |

Host: Intel Core Ultra X9 388H, cores 6 and 7, Temurin 25.0.5+8, commit `b424063`. Home directory paths in the files are shortened to `~`.

The timed runs of `filterScanBelow` 0.02 against the default 0, which check the threshold this study proposed, are in [`below/`](below/README.md).
