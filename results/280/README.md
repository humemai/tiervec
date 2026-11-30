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
