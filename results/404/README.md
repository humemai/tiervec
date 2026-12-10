# IVF screen S32 (#404)

Whether an inverted file index (`IvfIndex`) can keep up with one sealed graph on the long churn, counted, before any serialized IVF segment is built ([#404](https://github.com/humemai/tiervec/issues/404)). It ran under [the rules](../../docs/SCREEN-IDEAS.md#the-ivf-screen) posted on #404 before the first run. It times nothing and changes no default and no public API.

- Run: [48382826954](https://github.com/humemai/tiervec/actions/runs/48382826954), commit `22a00ca148ecab8808a44d115e82bef274ce9867` of main, after the amendment on #404 ([#515](https://github.com/humemai/tiervec/pull/515), the skew trigger, and [#517](https://github.com/humemai/tiervec/pull/517), six parts of the variants for each job). The first run, [48272612531](https://github.com/humemai/tiervec/actions/runs/48272612531), gave no result: the jobs hit the 6 hour limit, and only the three jobs of the real pool uploaded files, of `a10k` alone, which are kept in [`results/screen/48272612531`](../screen/48272612531/) and not used.
- The result files of every job (`result.txt`, `results.tsv`, `curve.tsv`, `graph.tsv`, `summary.md`, for `a10k` and `a30k`) are in [`results/screen/48382826954`](../screen/48382826954/). The runbooks and the pool are left out; the same seed on the same commit writes them again, and `result.txt` holds their SHA-256. The `summary.md` of a real-pool job says "generated data": the benchmark wrote that sentence for every run until this pull request. The data of a job is the `POOL dir=` line of its `result.txt`, which is what `report.py` reads.
- `report.py` prints `analysis.txt` from that folder, and `test_report.py` tests it: `uv run --no-project python results/404/report.py results/screen/48382826954 > results/404/analysis.txt`.

## Result

Parked: no arm holds bars 1 and 2 on every cell. For each of the four arms (fp32 and SQ8, overlap 1 and 2), bar 1 held in 0 of 12 cells, bar 2 in 12 of 12, and bars 3 and 4 in 0 of 12. The tables, the figures per arm, what is not claimed, and the revisit condition are in [the S32 results](../../docs/SCREEN-IDEAS.md#s32-results) and, cell by cell, in [analysis.txt](analysis.txt).
