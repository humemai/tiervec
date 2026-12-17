# Dead-share and hard-tail screen S44 (#636)

Counts-only sweep of `deadFraction` (0.1, 0.2, 0.3 control, 0.5) and `hardTailFactor` (2, 4 control, 8) under [the rules](../../docs/SCREEN-IDEAS.md#the-dead-share-and-hard-tail-screen) registered with [#637](https://github.com/humemai/tiervec/pull/637) before the run.

- Run: [50040072228](https://github.com/humemai/tiervec/actions/runs/50040072228), commit `4c7520299999d110f9e69d530916ea516e9dd38c`, 12 jobs, all finished with success.
- The result files of every job are in [`results/screen/50040072228`](../screen/50040072228/). The pool is not kept.
- `report.py` judges the three rules and prints `analysis.txt`: `uv run --no-project python results/636/report.py results/screen/50040072228 > results/636/analysis.txt`.
- Result and what is not claimed: [S44 results](../../docs/SCREEN-IDEAS.md#s44-results).
