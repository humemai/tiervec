# Timing the Rust port's `scan_below` 0.02 against the default 0 (issue #280)

Java's `filterScanBelow` defaults to 0.02 since #272, after the timed study in [`../12/below`](../12/below/README.md) found every cell at shares up to 0.02 faster (2.10 to 58.26 times by p50), no cell slower, and no loss of recall. The Rust port's `SearchParams::scan_below` still defaults to 0. This check times the Rust port on the same graphs and tiers with fewer cells, because the Java effect was large. It changes no default: the default follows its result in a separate change.

## The rules, before any timed run

| Item | Rule |
|---|---|
| Program | `rust/examples/scan_below.rs` at the commit the run names, built with `cargo build --release --locked --example scan_below`. It is not part of the library |
| Arms | A: `scan_below` 0 (the default), B: 0.02, Z: 0 again (the A/A control). The same filters, in one process |
| Graphs | The segment files and tiers that the Java study built (`../12/below/prep.sh`), read from disk: one sealed graph of 100,000 rows, and a tier of 8 equal sealed segments of 12,500 rows (100,000 rows, empty tail) |
| Data | sift128 (L2) and DBpedia cut to 768 dimensions (cosine), the files of `../12/data.sha256`. The 10,000-row graphs and DBpedia at 1536 dimensions are left out |
| Filters | `random`, `positive` (the allowed rows are the ones closest to the query), and `negative` (the farthest), at the shares 0.001, 0.01, 0.02, 0.05, and 0.5: 15 cells per layout and data set, 60 in all. Java took whole k-means clusters for the correlated kinds; here they are the same idea in a stronger form. The filter is a lookup in an array and gives no count hint |
| Host | My laptop (Intel Core Ultra X9 388H), one Tower compare lane of two cores; the search runs on one thread pinned to one core of the lane. `k` 10, `ef` 100, 100 queries per cell |
| Runs | 10 rounds. In each round one fresh process per layout and data set, in an order that turns with the round. Per cell one pass of A that is not counted, then 2 timed passes in which every arm searches every query, the order of the arms turning with the round and the pass (`ABZ` rotated, reversed on odd turns) |
| Stop | No process starts within 10 minutes of the lane's deadline; the analysis then reports the rounds it has |

**Measures.** Per cell, arm, and round, the median over the passes of the per-search p50, mean, and p95. Per cell and round, the ratio of the time at 0.02 to the time at 0 (B/A), and of 0 to 0 (Z/A). Per cell, the median of the per-round ratios and its 95 percent bootstrap interval (10,000 resamples, seed 1). A cell is **faster** at 0.02 when the interval lies below 0.95, **slower** when it lies above 1.05, and otherwise no difference is shown. Also recall@10 against the exact top 10 of the allowed rows, and the share of searches that asked the filter about every row.

**Pass rule.** I recommend 0.02 as the Rust default only if all of these hold:

1. Recall: in every cell, recall@10 at 0.02 is at least recall@10 at 0 minus 0.001.
2. No cost: no cell is slower, by p50 or by mean.
3. Gain: in every cell at a share of 0.01 or less, 0.02 is faster by p50.

Every cell needs 10 rounds, and the A/A control (Z/A by p50, its interval holding 1.0 or lying within 0.97 to 1.03) must be clean in at least nine tenths of the cells; otherwise the result is reported as incomplete or not reportable.

## Result (run of 2026-12-01)

The run used tiervec `094300fc2d` (the program of #291) on compare lane `6-7` of my laptop, with the search on core 7. All 60 cells have 10 rounds. The A/A control was clean in all 60 cells, the lane recorded 0 ms of throttle time, and a job on the other compare lane overlapped this run for 185 s of its 39 minutes. The files are in this folder: `analysis.txt`, `timed/rN/*.tsv` (one line per cell, arm, and pass), `env.txt`, `lane-evidence.json`, `meta.tsv`, `run.log`, and the kit (`run_ab.sh`, `config.env`, `data.sha256`, `graphs.sha256`).

**Outcome: not passed.** Rule 1 (recall) holds: no cell loses recall. Rule 2 (no cost) fails in 7 of 60 cells and rule 3 (gain) in 1 of 24. By the rule set before the run, the Rust default stays 0. Java's default (0.02) and the question of parity go to #298.

Speed is the p50 at 0 divided by the p50 at 0.02 (above 1: 0.02 is faster), per cell; the counts use the 95 percent intervals of the per-round ratios.

| Filter | Share | Speed at 0.02, p50 (min to max) | Cells faster / same / slower (p50) |
|---|---:|---|---|
| random | 0.001 | 5.13 to 43.19 | 4 / 0 / 0 |
| random | 0.01 | 3.36 to 20.97 | 4 / 0 / 0 |
| random | 0.02 | 2.38 to 3.15 | 4 / 0 / 0 |
| random | 0.05 | 0.99 to 1.00 | 0 / 4 / 0 |
| random | 0.5 | 0.97 to 1.00 | 0 / 4 / 0 |
| negative | 0.001 | 5.26 to 43.31 | 4 / 0 / 0 |
| negative | 0.01 | 4.25 to 21.21 | 4 / 0 / 0 |
| negative | 0.02 | 1.11 to 3.45 | 4 / 0 / 0 |
| negative | 0.05 | 0.99 to 1.10 | 1 / 3 / 0 |
| negative | 0.5 | 0.99 to 1.00 | 0 / 4 / 0 |
| positive | 0.001 | 1.51 to 43.49 | 4 / 0 / 0 |
| positive | 0.01 | 0.58 to 8.63 | 3 / 0 / 1 |
| positive | 0.02 | 0.44 to 1.88 | 2 / 0 / 2 |
| positive | 0.05 | 0.94 to 0.99 | 0 / 3 / 1 |
| positive | 0.5 | 0.94 to 0.99 | 0 / 3 / 1 |

The seven cells that are slower by p50 or by mean are all `positive`:

| Layout | Filter | Share | p50 at 0, µs | p50 at 0.02, µs | Ratio p50 [95%] | Ratio mean [95%] | Filter calls per search, 0 / 0.02 |
|---|---|---:|---:|---:|---|---|---|
| single-dbpedia768 | positive | 0.02 | 705.4 | 903.2 | 1.277 [1.271, 1.285] | 1.189 [1.183, 1.194] | 292 / 62364 |
| single-dbpedia768 | positive | 0.05 | 702.3 | 718.9 | 1.025 [1.017, 1.027] | 1.067 [1.065, 1.070] | 285 / 3532 |
| single-sift128 | positive | 0.01 | 168.9 | 291.7 | 1.727 [1.725, 1.739] | 1.742 [1.732, 1.751] | 252 / 95268 |
| single-sift128 | positive | 0.02 | 168.4 | 383.3 | 2.284 [2.263, 2.309] | 1.980 [1.971, 2.007] | 247 / 66339 |
| single-sift128 | positive | 0.05 | 170.2 | 180.4 | 1.058 [1.057, 1.069] | 1.095 [1.091, 1.100] | 245 / 1499 |
| single-sift128 | positive | 0.5 | 171.2 | 181.0 | 1.055 [1.049, 1.063] | 1.063 [1.056, 1.071] | 245 / 501 |
| tier8-sift128 | positive | 0.5 | 947.7 | 1008.3 | 1.057 [1.053, 1.068] | 1.058 [1.055, 1.071] | 1728 / 3776 |

Two costs explain them, by the code and the call counts. (1) The scan asks the filter about every row (`Search::scan` in `rust/src/graph.rs` loops over `0..n`); with a `positive` filter the walk finds its 10 hits after about 250 calls on the single graph, so at 0.01 and 0.02 the scan's 62,000 to 95,000 calls cost more. (2) Whenever `scan_below` is above 0, `scan_first` asks the filter about a 256-row sample in each segment, scan or not: at 0.5 the calls rise by 256 on the single graph (245 to 501) and by 2,048 on the tier of 8 segments (1,728 to 3,776), about 5 percent of these searches.

## How to run

```sh
cd rust && cargo build --release --locked --example scan_below
target/release/examples/scan_below --index GRAPH_OR_TIER --data DATA_DIR [--dim 768] --metric l2|dot \
    --rows 100000 --round R --label LAYOUT-SET --out OUTDIR/rR/LAYOUT-SET.tsv
uv run --no-project python -I results/280/analyze.py OUTDIR
```

`analyze.py` prints the pass rule, a table by share, and every cell. The result files, the analysis, and the host record go into this folder after the run.

## What it does not show

- Other hardware, more search threads, or searches that run at the same time.
- 1,000,000 rows, a tier with rows in its tail, thresholds other than 0.02, and a filter that costs more than a lookup in an array.
- The Java study's cluster filters, the 10,000-row graphs, and DBpedia at 1536 dimensions.
