# Timing Java's `filterScanBelow` 0.02 against 0 on nearest-row filters (issue #298)

Java's `filterScanBelow` defaults to 0.02 since #272, after the timed study in [`../12/below`](../12/below/README.md). That study took whole k-means clusters as its correlated filters. The Rust check of #280 (`results/280/README.md`, PR #299) used a stronger form, a filter that allows exactly the m rows nearest the query, and found `scan_below` 0.02 up to 2.3 times slower than 0 there: the scan asks the filter about every row while the walk needs about 250 calls, and the 256-row sample of each segment adds about 5 percent to cheap searches. Java's `FilterPlan.scanFirst` takes the same sample. This check times Java with the filters, cells, and rules of the Rust check, so that both ports are judged the same way. It changes no default: the defaults of both ports follow its result in a separate change.

## The rules, before any timed run

| Item | Rule |
|---|---|
| Program | `src/bench/java/ai/humem/tiervec/ScanBelow.java` at the commit the run names, compiled with the library as the CI benchmark job does (`javac --add-modules jdk.incubator.vector` over `src/main/java` and `src/bench/java`) and packed into one jar whose sha256 the run records. It is not part of the library. It takes the options of `rust/examples/scan_below.rs` and writes its output format |
| JVM | Temurin 25.0.5+8 (the JDK of the Java study), `-Xms3g -Xmx3g -XX:+AlwaysPreTouch -XX:+ExitOnOutOfMemoryError --add-modules jdk.incubator.vector`, the default collector, Vector API kernels on. The run records `java -version` and the flags the JVM chose |
| Arms | A: `filterScanBelow` 0, B: 0.02 (the Java default), Z: 0 again (the A/A control). The same filters, in one JVM |
| Graphs | The segment files and tiers that the Java study built (`../12/below/prep.sh`), read from disk: one sealed graph of 100,000 rows, and a tier of 8 equal sealed segments of 12,500 rows (100,000 rows, empty tail), opened with the configuration that built it |
| Data | sift128 (L2) and DBpedia cut to 768 dimensions (cosine), the files of `../12/data.sha256`. The 10,000-row graphs and DBpedia at 1536 dimensions are left out, as in the Rust check |
| Filters | `random` (drawn with the generator and seeds of the Rust program, so the same rows), `positive` (the m rows closest to the query by an exact scan), and `negative` (the m farthest), at the shares 0.001, 0.01, 0.02, 0.05, and 0.5: 15 cells per layout and data set, 60 in all. The filter is a lookup in an array that counts its calls and gives no count hint |
| Host | My laptop (Intel Core Ultra X9 388H), one Tower compare lane of two cores, with no other job or lane busy on the laptop (the run refuses to start otherwise). The JVM runs on the lane's two cores; the search runs on its main thread, one search at a time, and the JIT and the collector share the two cores. `k` 10, `ef` 100, 100 queries per cell |
| Runs | 10 rounds. In each round one fresh JVM per layout and data set, in an order that turns with the round. Before the first cell, every arm searches every query with the first and the last share of each filter kind, twice, and none of it is counted (the JIT warm-up). Per cell one pass of A that is not counted, then 2 timed passes in which every arm searches every query, the order of the arms turning with the round and the pass (`ABZ` rotated, reversed on odd turns) |
| Stop | No JVM starts within 10 minutes of the lane's deadline; the analysis then reports the rounds it has |

**Measures.** Per cell, arm, and round, the median over the passes of the per-search p50, mean, and p95. Per cell and round, the ratio of the time at 0.02 to the time at 0 (B/A), and of 0 to 0 (Z/A). Per cell, the median of the per-round ratios and its 95 percent bootstrap interval (10,000 resamples, seed 1). A cell is **faster** at 0.02 when the interval lies below 0.95, **slower** when it lies above 1.05, and otherwise no difference is shown. Also recall@10 against the exact top 10 of the allowed rows, the share of searches that asked the filter about every row, and the filter calls per search of each arm.

**Pass rule.** 0.02 keeps its place as the Java default only if all of these hold:

1. Recall: in every cell, recall@10 at 0.02 is at least recall@10 at 0 minus 0.001.
2. No cost: no cell is slower, by p50 or by mean.
3. Gain: in every cell at a share of 0.01 or less, 0.02 is faster by p50.

Every cell needs 10 rounds, and the A/A control (Z/A by p50, its interval holding 1.0 or lying within 0.97 to 1.03) must be clean in at least nine tenths of the cells; otherwise the result is reported as incomplete or not reportable. If the rule is not passed, the choice between 0 in both ports, 0.02 in both, or a changed plan goes back to #298 with the cells that failed.

## Result (run of 2026-12-01)

The run used tiervec `b02fff1514` (the program of #300) on Temurin 25.0.5+8 with the flags of the rules, on compare lane `6-7` of my laptop. All 60 cells have 10 rounds. The A/A control was clean in all 60 cells, the lane recorded 0 ms of throttle time, and no other job ran on the host during the run (62 minutes). The files are in this folder: `analysis.txt`, `timed/rN/*.tsv`, `env.txt`, `lane-evidence.json`, `meta.tsv`, `run.log`, and the kit (`run_ab.sh`, `config.env`, `pin.sh`, `jdk.sha256`, `data.sha256`, `graphs.sha256`). Local paths are shortened to `~/`.

**Outcome: not passed**, as in the Rust check of [`../280`](../280/README.md). Rule 1 (recall) holds: no cell loses recall. Rule 2 (no cost) fails in 5 of 60 cells and rule 3 (gain) in 1 of 24. Java's default has been 0.02 since #272, from the study in [`../12/below`](../12/below/README.md), which did not have the nearest-row filter. What follows for the defaults of both ports is decided on #298.

Speed is the p50 at 0 divided by the p50 at 0.02 (above 1: 0.02 is faster), per cell; the counts use the 95 percent intervals of the per-round ratios.

| Filter | Share | Speed at 0.02, p50 (min to max) | Cells faster / same / slower (p50) |
|---|---:|---|---|
| random | 0.001 | 6.68 to 36.01 | 4 / 0 / 0 |
| random | 0.01 | 3.95 to 19.43 | 4 / 0 / 0 |
| random | 0.02 | 2.37 to 3.16 | 4 / 0 / 0 |
| random | 0.05 | 1.00 to 1.01 | 0 / 4 / 0 |
| random | 0.5 | 0.98 to 1.00 | 0 / 4 / 0 |
| negative | 0.001 | 6.89 to 36.16 | 4 / 0 / 0 |
| negative | 0.01 | 4.71 to 19.55 | 4 / 0 / 0 |
| negative | 0.02 | 1.10 to 3.46 | 4 / 0 / 0 |
| negative | 0.05 | 0.99 to 1.11 | 1 / 3 / 0 |
| negative | 0.5 | 1.00 to 1.00 | 0 / 4 / 0 |
| positive | 0.001 | 1.98 to 36.12 | 4 / 0 / 0 |
| positive | 0.01 | 0.75 to 8.13 | 3 / 0 / 1 |
| positive | 0.02 | 0.55 to 1.84 | 2 / 0 / 2 |
| positive | 0.05 | 0.97 to 1.00 | 0 / 4 / 0 |
| positive | 0.5 | 0.97 to 1.00 | 0 / 4 / 0 |

The 5 cells that are slower by p50 or by mean are all `positive`, beside the same cells of the Rust check:

| Layout | Share | Java p50 at 0 / 0.02, µs | Java ratio p50 [95%] | Rust ratio p50 [95%] | Filter calls per search, 0 / 0.02 (Java; Rust) |
|---|---:|---|---|---|---|
| single-dbpedia768 | 0.02 | 780.3 / 997.5 | 1.283 [1.267, 1.360] | 1.277 [1.271, 1.285] | 292 / 62364; 292 / 62364 |
| single-dbpedia768 | 0.05 | 787.7 / 798.0 | 1.013 [1.009, 1.022] | 1.025 [1.017, 1.027] | 285 / 3532; 285 / 3532 |
| single-sift128 | 0.01 | 221.0 / 295.1 | 1.331 [1.303, 1.355] | 1.727 [1.725, 1.739] | 252 / 95268; 252 / 95268 |
| single-sift128 | 0.02 | 224.3 / 409.4 | 1.825 [1.802, 1.850] | 2.284 [2.263, 2.309] | 247 / 66339; 247 / 66339 |
| single-sift128 | 0.05 | 221.2 / 228.0 | 1.031 [1.027, 1.041] | 1.058 [1.057, 1.069] | 245 / 1499; 245 / 1499 |

The filter calls per search are the same as in the Rust check in 60 of 60 cells, so both ports take the same path through each search; the cost on these filters is the scan that asks the filter about every row, as in [`../280`](../280/README.md). On sift128 Java's slower cells are milder than Rust's (1.331 and 1.825 against 1.727 and 2.284 by p50); on dbpedia768 at 0.02 they are the same (1.283 against 1.277). Java's walk takes longer at 0 on these cells (221 against 169 µs on sift128 at 0.01), so the same extra filter calls weigh less (inferred, not measured). At 0.5 no Java cell is slower.

## How to run

```sh
mkdir -p CLASSES && find src/main/java src/bench/java -name '*.java' > sources.txt
javac -d CLASSES --add-modules jdk.incubator.vector @sources.txt && jar cf scanbelow.jar -C CLASSES .
java -Xms3g -Xmx3g -XX:+AlwaysPreTouch -XX:+ExitOnOutOfMemoryError --add-modules jdk.incubator.vector -cp scanbelow.jar \
    ai.humem.tiervec.ScanBelow --index GRAPH_OR_TIER --data DATA_DIR [--dim 768] --metric l2|dot \
    --rows 100000 --round R --label LAYOUT-SET --out OUTDIR/rR/LAYOUT-SET.tsv
uv run --no-project python -I results/298/analyze.py OUTDIR
```

`analyze.py` is the analysis of `results/280` with its words changed, and prints the pass rule, a table by share, and every cell with the filter calls per search at 0 and at 0.02. The result files, the analysis, the run script, and the host record go into this folder after the run.

## What it does not show

- Other hardware, more search threads, or searches that run at the same time.
- 1,000,000 rows, a tier with rows in its tail, thresholds other than 0.02, and a filter that costs more than a lookup in an array.
- The 10,000-row graphs, DBpedia at 1536 dimensions, and the cluster filters of the Java study (those are in `../12/below`).
