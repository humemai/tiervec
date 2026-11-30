# Walk first, then scan: 0.02 with walk first against 0, in both ports (issue #298)

In [`../280`](../280/README.md) (Rust) and [`../298`](../298/README.md) (Java), a scan-first threshold of 0.02 was slower than 0 only with `positive` filters, which allow exactly the rows nearest the query: there the walk ends after about 250 filter calls, while the scan asks the filter about all 100,000 rows, and the 256-row sample of each segment adds about 5 percent to these cheap searches. This check times a changed plan, walk first, in both ports, with the cells, graphs, data, rounds, pass rule, and A/A rule of `../280`. It changes no default. If B passes in both ports, both ports take it as their default, in a separate pull request decided in #298. 0.02 without walk first is the existing result of `../280` and `../298`.

## The plan (arm B)

With a threshold above 0 and walk first on, a filtered search of a segment walks first, as at 0, and counts the filter calls of its walk. When the walk ends within 5 times `ef` calls (500 at `ef` 100), its hits are the answer and no sample is taken. When it has not ended by then, it takes the 256-row sample there: if the sampled share is at most the threshold, the exact scan answers, as at 0.02 today; otherwise the walk goes on from where it stopped, to its usual end and visit budget, as at 0. So B returns the hits of the walk at 0 whenever the scan does not answer, and the hits of the scan at 0.02 when it does. The sample comes after the budget, not before it: the hits are the same either way, and a walk that ends within the budget then pays no sample (the second cost above).

Why 5 times `ef`: in `../280` and `../298`, the walks at 0 of the cells where 0.02 was slower (all `positive`) asked the filter 2.16 to 2.92 times `ef` per segment, and the walks of `random` filters at 0.5 asked 3.78 to 5.09 times `ef`. Most of these walks end within the budget, and the rest pay only the sample, as 0.02 does today. A walk that the scan must answer spends about 5 times `ef` calls (plus the rows of its last step) before the sample, about 0.5 percent of the calls of a scan of 100,000 rows.

The switch is for research and off: `SearchParams::walk_first` in Rust (`#[doc(hidden)]`) and `FilterPlan.walkFirst` in Java (package-private, for `SealedGraph` searches, which are also the segments of a tier). Only the two programs below set it. Java's mutable `GraphIndex` has no walk first. The unit tests (`rust/tests/interop.rs`, `GraphTest.testWalkFirst`) check, query by query, that B returns the hits of the search at 0 when its walk ends and the hits of the scan at 0.02 when the sample sends it there.

## The rules, before any timed run

| Item | Rule |
|---|---|
| Program, Rust | `rust/examples/scan_below.rs` with `--walk-first 1`, at the commit the run names, built with `cargo build --release --locked --example scan_below`. It is not part of the library |
| Program, Java | `src/bench/java/ai/humem/tiervec/ScanBelow.java` with `--walk-first 1`, at the same commit, compiled with the library (`javac --add-modules jdk.incubator.vector` over `src/main/java` and `src/bench/java`) and packed into one jar whose sha256 the run records |
| JVM | Temurin 25.0.5+8, `-Xms3g -Xmx3g -XX:+AlwaysPreTouch -XX:+ExitOnOutOfMemoryError --add-modules jdk.incubator.vector`, the default collector, Vector API kernels on, as in `../298` |
| Arms | Rust: A: `scan_below` 0 (the Rust default), B: 0.02 with walk first, Z: 0 again (the A/A control). Java: A: `filterScanBelow` 0, B: 0.02 with walk first, Z: 0 again. The same filters, in one process |
| Graphs | The segment files and tiers that the Java study built (`../12/below/prep.sh`), read from disk: one sealed graph of 100,000 rows, and a tier of 8 equal sealed segments of 12,500 rows (100,000 rows, empty tail) |
| Data | sift128 (L2) and DBpedia cut to 768 dimensions (cosine), the files of `../12/data.sha256`. The 10,000-row graphs and DBpedia at 1536 dimensions are left out |
| Filters | `random`, `positive` (the allowed rows are the ones closest to the query), and `negative` (the farthest), at the shares 0.001, 0.01, 0.02, 0.05, and 0.5: 15 cells per layout and data set, 60 in all, the same rows in both ports. The filter is a lookup in an array that counts its calls and gives no count hint |
| Host | My laptop (Intel Core Ultra X9 388H), one Tower compare lane of two cores, with no other job or lane busy on the laptop (the run refuses to start otherwise). Rust: the search runs on one thread pinned to one core of the lane. Java: the JVM runs on the lane's two cores, the search on its main thread. `k` 10, `ef` 100, 100 queries per cell |
| Runs | 10 rounds. In each round one fresh process per layout and data set, in an order that turns with the round. Java first warms the JIT as in `../298` (not counted). Per cell one pass of A that is not counted, then 2 timed passes in which every arm searches every query, the order of the arms turning with the round and the pass (`ABZ` rotated, reversed on odd turns) |
| Stop | No process starts within 10 minutes of the lane's deadline; the analysis then reports the rounds it has |

**Measures.** Per cell, arm, and round, the median over the passes of the per-search p50, mean, and p95. Per cell and round, the ratio of the time of B to the time at 0 (B/A), and of 0 to 0 (Z/A). Per cell, the median of the per-round ratios and its 95 percent bootstrap interval (10,000 resamples, seed 1). A cell is **faster** with B when the interval lies below 0.95, **slower** when it lies above 1.05, and otherwise no difference is shown. Also recall@10 against the exact top 10 of the allowed rows, the share of searches that asked the filter about every row, and the filter calls per search of each arm.

**Pass rule.** B passes in a port only if all of these hold there:

1. Recall: in every cell, recall@10 of B is at least recall@10 at 0 minus 0.001.
2. No cost: no cell is slower, by p50 or by mean.
3. Gain: in every cell at a share of 0.01 or less whose walk at 0 asks the filter more than the budget (on average more than 500 calls per search on the single graph, 4,000 on the tier of 8), B is faster by p50.

Rule 3 of `../280` asked this of every cell at these shares. Where the walk at 0 ends within the budget, B is that same walk, so it cannot be faster; rule 2 covers those cells. In `../280` and `../298` they were the `positive` cells at 0.01 of the single graphs (252 and 308 calls per search).

Every cell needs 10 rounds, and the A/A control (Z/A by p50, its interval holding 1.0 or lying within 0.97 to 1.03) must be clean in at least nine tenths of the cells; otherwise the result is reported as incomplete or not reportable. If B passes in both ports, both take it as their default in a separate pull request. If it fails in either, the choice between 0 in both ports and 0.02 in both goes back to #298 with the cells that failed.

## Result (runs of 2026-12-01)

### Rust

Files in [`rust/`](rust/): `analysis.txt`, `timed/rN/*.tsv`, `env.txt`, `lane-evidence.json`, `meta.tsv`, `run.log`, and the kit. 60 cells with 10 rounds each, the A/A control clean in all 60, 0 ms of throttle time, no other job on the host (39 minutes). **Outcome: passed**: no cell loses recall, no cell is slower by p50 or mean, and all 22 cells of rule 3 are faster.

| Filter | Share | Speed of B, p50 (min to max) | Cells faster / same / slower (p50) |
|---|---:|---|---|
| random | 0.001 | 3.63 to 9.67 | 4 / 0 / 0 |
| random | 0.01 | 2.74 to 7.91 | 4 / 0 / 0 |
| random | 0.02 | 2.11 to 2.59 | 4 / 0 / 0 |
| random | 0.05 | 1.00 to 1.00 | 0 / 4 / 0 |
| random | 0.5 | 0.99 to 1.00 | 0 / 4 / 0 |
| negative | 0.001 | 3.70 to 9.72 | 4 / 0 / 0 |
| negative | 0.01 | 3.25 to 7.32 | 4 / 0 / 0 |
| negative | 0.02 | 1.10 to 2.87 | 4 / 0 / 0 |
| negative | 0.05 | 0.99 to 1.10 | 1 / 3 / 0 |
| negative | 0.5 | 0.99 to 1.00 | 0 / 4 / 0 |
| positive | 0.001 | 1.10 to 9.76 | 4 / 0 / 0 |
| positive | 0.01 | 1.00 to 3.86 | 2 / 2 / 0 |
| positive | 0.02 | 1.00 to 1.20 | 1 / 3 / 0 |
| positive | 0.05 | 1.00 to 1.00 | 0 / 4 / 0 |
| positive | 0.5 | 1.00 to 1.00 | 0 / 4 / 0 |

### Java

Files in [`java/`](java/): `analysis.txt`, `timed/rN/*.tsv`, `env.txt`, `lane-evidence.json`, `meta.tsv`, `run.log`, and the kit. 60 cells with 10 rounds each, the A/A control clean in all 60, 0 ms of throttle time, no other job on the host (62 minutes). **Outcome: passed**: no cell loses recall, no cell is slower by p50 or mean, and all 22 cells of rule 3 are faster.

| Filter | Share | Speed of B, p50 (min to max) | Cells faster / same / slower (p50) |
|---|---:|---|---|
| random | 0.001 | 4.35 to 9.34 | 4 / 0 / 0 |
| random | 0.01 | 3.07 to 7.67 | 4 / 0 / 0 |
| random | 0.02 | 2.10 to 2.60 | 4 / 0 / 0 |
| random | 0.05 | 1.00 to 1.00 | 0 / 4 / 0 |
| random | 0.5 | 1.00 to 1.00 | 0 / 4 / 0 |
| negative | 0.001 | 4.44 to 9.37 | 4 / 0 / 0 |
| negative | 0.01 | 3.43 to 7.13 | 4 / 0 / 0 |
| negative | 0.02 | 1.10 to 2.85 | 4 / 0 / 0 |
| negative | 0.05 | 0.99 to 1.10 | 1 / 3 / 0 |
| negative | 0.5 | 0.99 to 1.00 | 0 / 4 / 0 |
| positive | 0.001 | 1.35 to 9.42 | 4 / 0 / 0 |
| positive | 0.01 | 1.00 to 3.75 | 2 / 2 / 0 |
| positive | 0.02 | 1.00 to 1.21 | 1 / 3 / 0 |
| positive | 0.05 | 0.99 to 1.01 | 0 / 4 / 0 |
| positive | 0.5 | 0.99 to 1.01 | 0 / 4 / 0 |

### Against 0.02 without walk first

Per search, by p50, the most time each plan added to and saved from the default 0, over all 60 cells ([`../280`](../280/README.md) and [`../298`](../298/README.md) for 0.02 without walk first):

| Port | Plan | Most added, µs | Most saved, µs | Cells slower |
|---|---|---:|---:|---:|
| Rust | 0.02 | 214.9 | 16,145.1 | 7 |
| Rust | 0.02 with walk first | 64.4 | 14,494.1 | 0 |
| Java | 0.02 | 217.2 | 18,211.8 | 5 |
| Java | 0.02 with walk first | 111.9 | 16,408.0 | 0 |

Walk first keeps the plain scan's largest savings only in part: a search that will scan first spends its walk budget, so at a share of 0.001 the speed is at most 9.76 (Rust) and 9.42 (Java) times, against 43.49 and 36.16 without walk first. It removes the cost on filters that allow the nearest rows, where the walk ends within the budget and no sample is taken.

## How to run

```sh
cd rust && cargo build --release --locked --example scan_below
target/release/examples/scan_below --walk-first 1 --index GRAPH_OR_TIER --data DATA_DIR [--dim 768] --metric l2|dot \
    --rows 100000 --round R --label LAYOUT-SET --out OUTDIR/rR/LAYOUT-SET.tsv
java -Xms3g -Xmx3g --add-modules jdk.incubator.vector -cp JAR ai.humem.tiervec.ScanBelow --walk-first 1 --index GRAPH_OR_TIER \
    --data DATA_DIR [--dim 768] --metric l2|dot --rows 100000 --round R --label LAYOUT-SET --out OUTDIR/rR/LAYOUT-SET.tsv
uv run --no-project python -I results/298w/analyze.py OUTDIR
```

`analyze.py` prints the pass rule, a table by share, and every cell. The result files, the analysis, and the host record of each port go into this folder after the runs.

## What it does not show

- Other hardware, more search threads, or searches that run at the same time.
- 1,000,000 rows, a tier with rows in its tail, thresholds other than 0.02, budgets other than 5 times `ef`, and a filter that costs more than a lookup in an array.
- Java's mutable `GraphIndex`, the Java study's cluster filters, the 10,000-row graphs, and DBpedia at 1536 dimensions.
