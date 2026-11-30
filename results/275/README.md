# Size-threshold screen S26 (#275, rank 3; #4)

The counting screen of `smallLimit`, `tailLimit`, and `tailAgeMs` on a slow writer, under [the rules](../../docs/SCREEN-IDEAS.md#the-size-threshold-screen) posted on [#275](https://github.com/humemai/tiervec/issues/275#issuecomment-7273246083) before the first run. It times nothing and changes no default.

- Runs: [46384064542](https://github.com/humemai/tiervec/actions/runs/46384064542) (`p200`, `p2000`) and [46404204516](https://github.com/humemai/tiervec/actions/runs/46404204516) (`a10k`), commit `6424495b4302942488d05fac08271adeb9779d91`, one job per data and seed, at most 4 at once.
- The result files of every job (`result.txt`, `results.tsv`, `curve.tsv`, `graph.tsv`, `summary.md`) and the output of `AgeSealCheck` (`size-screen-age-seal-check`) are in [`results/screen/46384064542`](../screen/46384064542/) and [`results/screen/46404204516`](../screen/46404204516/), with the [index of cited runs](../screen/index.md). The runbooks and the 1.5 GB pool are left out; the same seed on the same commit writes them again, and `result.txt` holds their SHA-256. The commit is kept as [`s26-6424495.patch`](../screen/s26-6424495.patch) on `01a45b7` of main.
- `report.py`: prints `analysis.txt` from those folders: `uv run --no-project python results/275/report.py results/screen/46384064542 results/screen/46404204516 > results/275/analysis.txt`.

## Result

Rule 1 held on `p2000` and `a10k` with every seed on both data: today's defaults on a writer of 3 rows a minute seal by age only, in segments of about 5 rows, and build 13.6 to 14.1 times the rows per written row of the same tier without the seal by age at 2,000 rows and 37.4 to 38.4 times at 10,000. Rules 2 and 3 found no candidate: no other age, `smallLimit`, or `tailLimit` passed its bars on every shape, seed, and data. Recall was not the issue anywhere (`recallChurnMean` 0.9961 or more in every cell).

Range over seeds 1 to 3. Seals and merges per collection.

| shape, data | variant | seals by age | rows per age seal | rows built per row written | distances per search | segments per search | recallChurnMean |
|---|---|---|---|---|---|---|---|
| p2000, generated | `exact` | - | - | 0.0 | 2,000 | - | 1.0000 |
| p2000, generated | `d-a60` | 1,491 to 1,520 | 5.3 to 5.4 | 18.9 to 19.3 | 1,917 to 1,924 | 7.79 to 8.00 | 1.0000 |
| p2000, generated | `d-a0` | 0 | - | 1.4 | 1,559 to 1,570 | 0.95 to 0.96 | 0.9999 to 1.0000 |
| p2000, generated | `d-a600` | 290 to 294 | 27.2 to 27.5 | 5.1 | 2,007 to 2,022 | 7.55 to 7.74 | 1.0000 |
| p2000, generated | `d-a3600` | 60 | 131.6 to 132.3 | 3.5 | 2,017 to 2,051 | 7.00 to 7.16 | 1.0000 |
| p2000, real | `exact` | - | - | 0.0 | 2,000 | - | 1.0000 |
| p2000, real | `d-a60` | 1,469 to 1,483 | 5.4 | 18.7 to 18.8 | 2,096 to 2,103 | 7.83 to 7.90 | 1.0000 |
| p2000, real | `d-a0` | 0 | - | 1.4 | 1,919 to 1,926 | 0.88 to 0.97 | 0.9999 to 1.0000 |
| p2000, real | `d-a600` | 287 to 290 | 27.6 to 27.8 | 5.0 to 5.1 | 2,234 to 2,247 | 7.59 to 7.69 | 0.9999 to 1.0000 |
| p2000, real | `d-a3600` | 60 | 131.7 to 132.7 | 3.5 | 2,287 to 2,303 | 7.03 to 7.15 | 1.0000 |
| a10k, generated | `exact` | - | - | 0.0 | 10,000 | - | 1.0000 |
| a10k, generated | `d-a60` | 8,197 to 8,388 | 4.8 to 4.9 | 99.8 to 102.5 | 3,043 to 3,088 | 8.67 to 8.70 | 0.9999 to 1.0000 |
| a10k, generated | `d-a0` | 0 | - | 2.7 | 5,313 to 5,473 | 6.99 to 7.08 | 0.9991 to 0.9993 |
| a10k, generated | `d-a600` | 1,546 to 1,551 | 25.8 to 25.9 | 20.9 | 3,100 to 3,161 | 8.62 to 8.66 | 0.9998 to 1.0000 |
| a10k, generated | `d-a3600` | 319 to 321 | 124.6 to 125.3 | 5.5 | 3,663 to 3,812 | 8.15 to 8.28 | 0.9998 to 1.0000 |
| a10k, real | `exact` | - | - | 0.0 | 10,000 | - | 1.0000 |
| a10k, real | `d-a60` | 8,241 to 8,263 | 4.8 to 4.9 | 100.5 to 100.8 | 6,480 to 6,508 | 8.78 to 8.83 | 0.9997 to 0.9999 |
| a10k, real | `d-a0` | 0 | - | 2.6 to 2.7 | 8,044 to 8,197 | 6.96 to 7.07 | 0.9997 to 0.9999 |
| a10k, real | `d-a600` | 1,539 to 1,566 | 25.5 to 26.0 | 20.8 to 21.2 | 6,576 to 6,617 | 8.69 to 8.76 | 0.9999 to 1.0000 |
| a10k, real | `d-a3600` | 318 to 319 | 125.1 to 125.6 | 5.5 | 7,139 to 7,222 | 8.14 to 8.47 | 0.9997 to 0.9999 |

Rows merged per merge of d-a60, and minutes of the replay clock per collection:

| shape, data | rows merged per merge | minutes |
|---|---|---|
| p2000, generated | 288 | 4,067 |
| p2000, real | 287 to 288 | 4,067 |
| a10k, generated | 1,448 to 1,453 | 20,333 |
| a10k, real | 1,450 | 20,333 |

The full tables, the rules cell by cell, and the counters of every variant are in [analysis.txt](analysis.txt).
