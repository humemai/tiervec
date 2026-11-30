# Seal-insert screen S27 and seal-fold screen S28 (#297)

Option A of [#297](https://github.com/humemai/tiervec/issues/297): the seal by age inserts the tail into the graph of the newest segment while that segment holds fewer than `tailLimit` visible rows, instead of sealing a new segment. It ran under [the rules](../../docs/SCREEN-IDEAS.md#the-seal-insert-screen) posted on [#297](https://github.com/humemai/tiervec/issues/297#issuecomment-7285931010) before the first run. It times nothing and changes no default and no public API.

- Runs: [46472852467](https://github.com/humemai/tiervec/actions/runs/46472852467) (generated data) and [46472857732](https://github.com/humemai/tiervec/actions/runs/46472857732) (the real pool of S23), commit `7133f85a2fd651dfe904c4e4b1e465c560c51527` on the research branch `tvsize2/seal-insert`, kept as [`s297-7133f85.patch`](../screen/s297-7133f85.patch) on `cc914fa` of main. It is not merged.
- The result files of every job (`result.txt`, `results.tsv`, `curve.tsv`, `graph.tsv`, `summary.md`) are in [`results/screen/46472852467`](../screen/46472852467/) and [`results/screen/46472857732`](../screen/46472857732/), with the output of `AgeSealCheck` of each run. The runbooks and the pool are left out; the same seed on the same commit writes them again, and `result.txt` holds their SHA-256.
- `report.py` prints `analysis.txt` from those folders: `uv run --no-project python results/297/report.py results/screen/46472852467 results/screen/46472857732 > results/297/analysis.txt`.

## Result

Option A failed. Bars 1, 3, and 4 held in all 12 cells, and bar 2 held on `p2000` and was missed on `a10k` with every seed on both data: a search computed 1.165 to 1.423 times the distances of today's seal by age (`d-a60`), bound 1.05. The rows built per row written fell to 0.100 to 0.104 times those of `d-a60` at 2,000 rows and 0.024 to 0.026 times at 10,000 rows. The tables and the reading are in [the S27 results](../../docs/SCREEN-IDEAS.md#s27-results) and, cell by cell, in [analysis.txt](analysis.txt).

## Seal-fold screen S28

Option A together with the size-ratio fold into the largest segment (`mergeTriggerRatio` 0.25 or 0.10, `mergeMode=INSERT`), under [the rules](../../docs/SCREEN-IDEAS.md#the-seal-fold-screen) posted on [#297](https://github.com/humemai/tiervec/issues/297#issuecomment-7288395280) before the run. It times nothing and changes no default and no public API.

- Run: [46488369045](https://github.com/humemai/tiervec/actions/runs/46488369045) (both data), commit `d24d2b91527154ca9253c5f3c476981bcc4268e8` on the research branch `tvsize2/seal-fold`, kept as [`s28-d24d2b9.patch`](../screen/s28-d24d2b9.patch), two commits on `cc914fa` of main (the first is that of S27). It is not merged.
- The result files of every job and the output of `AgeSealCheck` are in [`results/screen/46488369045`](../screen/46488369045/).
- `s28.py` prints `s28.txt` from that folder, and reads the S27 folders for the check of the port: `uv run --no-project python results/297/s28.py results/screen/46488369045 --s27 results/screen/46472852467 results/screen/46472857732 > results/297/s28.txt`.

Both arms failed, on bar 3 alone: at 10,000 rows on the generated data `recallChurnMean` minus that of `d-a60` was -0.0234 to -0.0199 (`i-r25-a60`) and -0.0266 to -0.0213 (`i-r10-a60`). Bars 1, 2, and 4 held in all 12 cells. The tables and the reading are in [the S28 results](../../docs/SCREEN-IDEAS.md#s28-results) and, cell by cell, in [s28.txt](s28.txt).
