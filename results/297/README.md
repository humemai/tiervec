# Seal-insert screen S27 (#297, option A)

Option A of [#297](https://github.com/humemai/tiervec/issues/297): the seal by age inserts the tail into the graph of the newest segment while that segment holds fewer than `tailLimit` visible rows, instead of sealing a new segment. It ran under [the rules](../../docs/SCREEN-IDEAS.md#the-seal-insert-screen) posted on [#297](https://github.com/humemai/tiervec/issues/297#issuecomment-7285931010) before the first run. It times nothing and changes no default and no public API.

- Runs: [46472852467](https://github.com/humemai/tiervec/actions/runs/46472852467) (generated data) and [46472857732](https://github.com/humemai/tiervec/actions/runs/46472857732) (the real pool of S23), commit `7133f85a2fd651dfe904c4e4b1e465c560c51527` on the research branch `tvsize2/seal-insert`, kept as [`s297-7133f85.patch`](../screen/s297-7133f85.patch) on `cc914fa` of main. It is not merged.
- The result files of every job (`result.txt`, `results.tsv`, `curve.tsv`, `graph.tsv`, `summary.md`) are in [`results/screen/46472852467`](../screen/46472852467/) and [`results/screen/46472857732`](../screen/46472857732/), with the output of `AgeSealCheck` of each run. The runbooks and the pool are left out; the same seed on the same commit writes them again, and `result.txt` holds their SHA-256.
- `report.py` prints `analysis.txt` from those folders: `uv run --no-project python results/297/report.py results/screen/46472852467 results/screen/46472857732 > results/297/analysis.txt`.

## Result

Option A failed. Bars 1, 3, and 4 held in all 12 cells, and bar 2 held on `p2000` and was missed on `a10k` with every seed on both data: a search computed 1.165 to 1.423 times the distances of today's seal by age (`d-a60`), bound 1.05. The rows built per row written fell to 0.100 to 0.104 times those of `d-a60` at 2,000 rows and 0.024 to 0.026 times at 10,000 rows. The tables and the reading are in [the S27 results](../../docs/SCREEN-IDEAS.md#s27-results) and, cell by cell, in [analysis.txt](analysis.txt).
