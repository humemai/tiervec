# Construction precision screen S45 (#642)

Graph construction from fp32 (today), from the fp16 copy, and from SQ8 codes, at 100,000 rows, under [the rules](../../docs/SCREEN-IDEAS.md#the-construction-precision-screen) written before the run (PR [#643](https://github.com/humemai/tiervec/pull/643)).

- Run: [50058834316](https://github.com/humemai/tiervec/actions/runs/50058834316), commit `6401a6646421c9f1d9631a96703fc2c7625711ab`, 6 jobs, all finished with success. All six ran the 1,536-dimensional data (the `dbpedia768` jobs did not truncate); see [S45 results](../../docs/SCREEN-IDEAS.md#s45-results).
- The result files of every job are in [`results/screen/50058834316`](../screen/50058834316/).
- Rerun: [50069486296](https://github.com/humemai/tiervec/actions/runs/50069486296), commit `ea9619ada26c79cce314ff110236f78725b4ff03` (the branch of PR [#647](https://github.com/humemai/tiervec/pull/647)), 6 jobs, all finished with success: `dbpedia768` cut to its first 768 coordinates, and the fp16 widening vectorized. Files in [`results/screen/50069486296`](../screen/50069486296/), analysis in `analysis-50069486296.txt` (`uv run --no-project python results/642/report.py results/screen/50069486296 > results/642/analysis-50069486296.txt`); see [S45 rerun](../../docs/SCREEN-IDEAS.md#s45-rerun).
- `report.py` judges the three bars and prints `analysis.txt`: `uv run --no-project python results/642/report.py results/screen/50058834316 > results/642/analysis.txt`.
- Result and what is not claimed: [S45 results](../../docs/SCREEN-IDEAS.md#s45-results).
