# #249: tiervec's merges against JVector's compactor under deletes

One large graph and one small graph, merged ten times in a row while rows are deleted and added, by tiervec and by JVector's `OnDiskGraphIndexCompactor`, which ArcadeDB's branch uses. The [rules](https://github.com/humemai/tiervec/issues/249#issuecomment-7266816201) were written before any run. This is a count of work, not a timed study: every time below is indicative only.

## The run

| | |
|---|---|
| Program | `CompactorMerges` (`src/bench/jvector`), one arm per job, a fresh JVM each |
| Workflow | `compactor-merges.yml`, run `46360614950` on `main` at `47c9106` (one job rerun after a Maven Central 429) |
| Machine | GitHub `ubuntu-latest`, Temurin JDK 25.0.5.1, two threads for every build, seal, and merge |
| JVector release | `io.github.jbellis:jvector:4.1.0-rc.1`, the version of the profile `bench` (jar SHA-256 in the run files), `NativeVectorizationProvider` |
| JVector `#777` | `jvector-base` and `jvector-twenty` built from `lvca/jvector@dff9ac52b0a8b0f17921c6b490facf1364a1c263`, the head of `datastax/jvector#777` on 2026-11-30 (`4.1.0-rc.2-SNAPSHOT`), `PanamaVectorizationProvider` |
| Shape | 100,000 rows of 128 dimensions near a 16-dimensional space with 64 clusters, seed 42; 10 generations, each deleting 5% or 20% of the live rows and adding as many new rows; 200 queries, `k` 10, `ef` 100 |
| Settings | tiervec `M` 16, `efConstruction` 100. JVector maximum degree 32, beam 100, alpha 1.2, overflow 1.2, hierarchy and refinement on |

"Merge work" is the whole-vector distance computations of the 10 merges, with partial products (codebooks, subspaces) converted to whole vectors. tiervec is counted by the copy of `scripts/instrument_distances.py`, JVector by the copy of its `VectorUtil` of `scripts/instrument_jvector.py`. No arm scored on codes.

## Results

Per row written, summed over the 10 merges (`analysis.txt` has every column):

| Arm | Merge work per row, 5% churn | 20% churn | Merge work / own library's rebuild, 5% | 20% | Unreached live rows, max | Recall@10, last checkpoint, 5% / 20% |
|---|---|---|---|---|---|---|
| tiervec `REBUILD` | 1,095.1 | 1,094.0 | 1 | 1 | 0 / 0 | 1.0000 / 0.9970 |
| tiervec `INSERT` | 290.0 | 742.6 | 0.26 | 0.68 | 0 / 0 | 0.9995 / 0.9965 |
| JVector compactor, `4.1.0-rc.1` | 11,192.5 | 12,018.0 | 2.70 | 2.90 | 7 / 14 | 0.9995 / 1.0000 |
| JVector compactor, `#777` head, vectors inline | 2,999.2 | 3,826.7 | 0.72 | 0.92 | 6 / 15 | 1.0000 / 1.0000 |
| JVector compactor, `#777` head, vectors from the caller | 2,999.4 | 3,824.7 | 0.72 | 0.92 | 8 / 14 | 1.0000 / 1.0000 |
| JVector full rebuild, `4.1.0-rc.1` | 4,147.8 | 4,147.6 | 1 | 1 | 3 / 2 | 0.9995 / 1.0000 |

The rebuild ratio of the `#777` arms uses the rebuild of `4.1.0-rc.1`: the seal of both builds, which runs the same JVector builder, did the same work (194.5 and 194.6 million at 5% churn).

## What the bars say

- **Validity.** All 12 runs end `status=OK`, no answer holds a deleted or unknown id, every compactor mapping gives each live row one ordinal, and the compactor with vectors from the caller never asked for the vector of a deleted row (`deadAsks=0`).
- **Recall.** Every arm holds recall. The shape is easy: every checkpoint of every arm is between 0.9945 and 1.0000, so recall does not separate the arms here. This is the largest limit of the run.
- **Lost rows.** No merge left a live row out or a deleted row in. Under the compactor, live rows that a layer-0 walk from the entry does not reach grow with the generations (at 20% churn, `4.1.0-rc.1`: 1 4 7 10 9 10 11 10 14 7 after merges 1 to 10). tiervec stays at 0 and the JVector rebuild at 2 or fewer. By the bar this is a difference at 20% churn and not at 5%. Self-search misses of 1,000 sampled rows show no difference.
- **Merge work.** tiervec `INSERT` is cheaper than every compactor arm by the bar: the release compactor needs 38.59x (5%) and 16.18x (20%) as many distance computations, the compactor of `#777` with vectors from the caller 10.34x and 5.15x. Seal plus merge gives the same verdicts.
- **Where the compactor's work goes.** About 230 million whole-vector equivalents per merge at 20% churn are partial products, the training and encoding of its compact code for the diversity checks, in both builds. The whole-vector part fell from about 971 million per merge in `4.1.0-rc.1` to about 151 million at the head of `#777` (run files, `GEN` lines). The two arms on the `#777` build do the same work, so the fall comes from JVector's main since `4.1.0-rc.1`, and vectors from the caller cost no extra distance work.
- **Bytes.** The formats with vectors write 616 to 663 bytes per row, and the compactor with vectors from the caller 140 or 141. The compactor writes about twice its output (`ioWriteBytes` about 130 MB for an output of about 65 MB per merge at 20% churn), and tiervec and the JVector rebuild about once.
- **Time, indicative only.** The 10 merges took 24.3 s (`INSERT`), 163.1 s (release compactor), 70.3 s (compactor at `#777`), and 249.5 s (JVector rebuild) at 5% churn. The two JVector builds ran different vector providers, and tiervec's merge time leaves out its checkpoint (about 0.3 s per merge).

## What this means for tiervec in ArcadeDB

Observed, on this shape only:

- tiervec's `INSERT` merge does 5x to 39x less distance work per merge than JVector's compactor, and less relative to its own rebuild (0.26 and 0.68 against 0.72 and 0.92 at the head of `#777`).
- The compactor at the head of `#777` costs close to a full JVector rebuild in distance work. The release compactor costs more than a rebuild.
- The compactor leaves a small number of live rows that a walk from the entry does not reach, and that number grows over repeated merges (at most 15 of 100,000). tiervec's merges leave none.
- Recall does not tell the arms apart on this data.
- `#777` works as described for this use: graphs without vectors, vectors of live rows only, the same work and recall as with vectors inline, and output about a fifth the size.

Inferred, not measured:

- The compactor's shorter wall times in ArcadeDB's figures likely come from how it scores (streamed, batched, exact scans) rather than from less work, since its work here is close to a rebuild's. A timed comparison under its own rules would settle it.
- The growing unreached count fits the compactor's documented choice that a base node keeps only its live neighbours and gets no replacement from its own source. Many more generations, or more churn, would show whether it keeps growing.
- tiervec's merge is not a drop-in for the compactor: it merges tiervec's own segments, so ArcadeDB would gain it only by holding its vectors in tiervec instead of a JVector graph. What tiervec can offer ArcadeDB here is less merge work per generation and no unreachable rows, not better recall on easy data.

Limits: synthetic data on which every arm is near perfect recall; 100,000 rows, not the 1M of the maintainer's figures; one run per arm; two threads; JVector defaults of its examples, which make its own build cost more than tiervec's here.

## Second run: real data, `ef` 10, 1M rows

The first run could not separate the arms on recall. The [second rules](https://github.com/humemai/tiervec/issues/249#issuecomment-7271692451), written before the run, keep the program, arms, settings, counters, and bars, and change three things: real embeddings, recall and self searches at `ef` 10, and 1,000,000 rows. They add the lost-row self searches of #256 (10,000 sampled live rows searched with their own vector at `ef` 10) and recall at `ef` 20 and 100 with no bar, and use 1,000 queries per checkpoint.

| | |
|---|---|
| Runs | `compactor-merges.yml` on `main` at `df0ac95`: `46386826498` (DBpedia) and `46386831465` (1M), all 24 jobs `status=OK`, none rerun |
| DBpedia | `dbpedia-100k/`: 100,000 rows of 768 dimensions from the pool of screen S23 (500,006 vectors, SHA-256 `562be8ef...`, the same as in `results/161/s23.txt`), 1,000 held-out queries, 5% and 20% churn |
| 1M | `synthetic-1m/`: the generated shape of the first run at 1,000,000 rows (3,000,000 rows held at 20% churn), 5% and 20% churn. It fit a runner: peak RSS 3,870 to 15,985 MB with a 10 GB heap (RSS counts mapped file pages; the compactor with vectors inline at 20% churn was the highest), and the slowest job (JVector rebuild, 20% churn) took 7,472 s. My estimates before the run (4 to 5 GB, about 70 minutes) were low; no fallback size was needed |

Merge work per row written, whole-vector distance computations summed over the 10 merges:

| Arm | DBpedia 5% | DBpedia 20% | 1M 5% | 1M 20% |
|---|---|---|---|---|
| tiervec `REBUILD` | 4,033.5 | 4,031.9 | 2,154.1 | 2,155.4 |
| tiervec `INSERT` | 660.8 | 1,736.9 | 444.6 | 1,199.1 |
| JVector compactor, `4.1.0-rc.1` | 52,424.2 | 53,366.1 | 2,636.4 | 3,450.6 |
| JVector compactor, `#777` head, vectors inline | 3,275.3 | 4,220.1 | 1,586.2 | 2,402.4 |
| JVector compactor, `#777` head, vectors from the caller | 3,270.7 | 4,215.6 | 1,585.8 | 2,401.6 |
| JVector full rebuild, `4.1.0-rc.1` | 5,823.5 | 5,823.5 | 5,013.0 | 5,013.4 |

Recall@10 at `ef` 10, the largest drop below the arm's own checkpoint 0 (bar 2: at most 0.01):

| Arm | DBpedia 5% | DBpedia 20% | 1M 5% | 1M 20% |
|---|---|---|---|---|
| tiervec `REBUILD` | 0.0116 | 0.0154 | 0.0000 | 0.0029 |
| tiervec `INSERT` | 0.0000 | 0.0038 | 0.0000 | 0.0020 |
| JVector compactor, `4.1.0-rc.1` | 0.0256 | 0.0286 | 0.0183 | 0.0446 |
| JVector compactor, `#777` head, vectors inline | 0.0243 | 0.0290 | 0.0280 | 0.0381 |
| JVector compactor, `#777` head, vectors from the caller | 0.0148 | 0.0245 | 0.0300 | 0.0414 |
| JVector full rebuild, `4.1.0-rc.1` | 0.0125 | 0.0035 | 0.0047 | 0.0056 |

Rows, the largest count over the checkpoints: live rows that a layer-0 walk from the entry does not reach, and rows lost by 10,000 self searches at `ef` 10 (#256). On DBpedia no arm left a live row unreached at any checkpoint.

| Arm | Unreached, 1M 5% | 1M 20% | Self-search lost, DBpedia 5% | DBpedia 20% | 1M 5% | 1M 20% |
|---|---|---|---|---|---|---|
| tiervec `REBUILD` | 0 | 0 | 71 | 68 | 108 | 119 |
| tiervec `INSERT` | 0 | 0 | 84 | 87 | 156 | 165 |
| JVector compactor, `4.1.0-rc.1` | 71 | 151 | 49 | 52 | 83 | 87 |
| JVector compactor, `#777` head, vectors inline | 75 | 159 | 46 | 54 | 65 | 79 |
| JVector compactor, `#777` head, vectors from the caller | 82 | 158 | 45 | 55 | 68 | 105 |
| JVector full rebuild, `4.1.0-rc.1` | 35 | 35 | 37 | 37 | 110 | 106 |

### What the bars say

- **Validity.** All 24 runs end `status=OK`, no answer holds a deleted or unknown id, every compactor mapping gives each live row one ordinal, `deadAsks=0`, no merge left a live row out or a deleted row in, and no self search ended in a tie (`selfTies=0`).
- **Merge work.** tiervec `INSERT` is cheaper than every compactor arm in all four cells: the release compactor needs 79.34x and 30.73x as many distance computations on DBpedia (5% and 20%), 5.93x and 2.88x at 1M; the compactor of `#777` with vectors from the caller 4.95x, 2.43x, 3.57x, and 2.00x. Seal plus merge gives the same verdicts.
- **Recall.** At 1M every compactor arm drifts (0.0183 to 0.0300 at 5% churn, 0.0381 to 0.0446 at 20%), while both tiervec arms and the JVector rebuild hold (0.0056 at most). On DBpedia the compactor arms drop 0.0148 to 0.0290 and `INSERT` holds, but the controls also cross the bar (tiervec `REBUILD` 0.0116 and 0.0154, the JVector rebuild 0.0125 at 5%), so there the bar is close to what replacing rows alone does. At `ef` 100 no arm drops more than 0.0076.
- **Unreached rows.** At 1M the compactor's count grows from 30 to 36 after the base build (JVector's own build; the rebuild arm stays between 19 and 35) to 71 to 82 (5%) and 151 to 159 (20%). tiervec stays at 0. This differs by the bar at both churn levels.
- **Lost rows by self search.** This goes the other way: `INSERT` loses the most, and its count grows over the merges (1M, 20%: 77 at checkpoint 0, 154 at checkpoint 10). By the bar it differs from the `#777` compactor arms at 1M (156 against 65 and 68 at 5%; 165 against 79 for vectors inline at 20%), and from no arm on DBpedia. The 1,000-row self search of the first run points the same way at the last checkpoint (1M 5%: 16 against 4; DBpedia 20%: 17 against 1 to 3). Filed as #283.
- **Where the release compactor's work goes on DBpedia.** About 5.0 billion whole-vector computations per merge, against 80 to 160 million at the head of `#777`, plus about 250 million in partial products in both (the `GEN` lines). At 768 dimensions the release compactor costs 9.00x and 9.16x a full JVector rebuild, at 1M with 128 dimensions 0.53x and 0.69x.

### What this means for tiervec in ArcadeDB

Observed, on these shapes only:

- tiervec's `INSERT` merge does 2x to 79x less distance work than JVector's compactor; the smallest margin is at 1M and 20% churn against the head of `#777` (2.00x).
- At a narrow beam (`ef` 10) the compactor loses recall over repeated merges at 1M (largest drops of 0.018 to 0.045 below its own base build) where a full rebuild and both tiervec merges do not. At `ef` 100 the loss does not show.
- The compactor's unreachable rows grow over the merges at 1M, to about five times what its own base build leaves at 20% churn; tiervec's merges leave none.
- tiervec's `INSERT` leaves more rows that a self search at `ef` 10 misses, and their number grows over the merges, although every row stays reachable (#283).

Inferred, not measured:

- The compactor's drift at `ef` 10 and its growing unreached count fit one mechanism, the one the first run named: a base node keeps only its live neighbours and gets no replacement from its own source. Over ten merges this thins the graph enough to cost recall at a narrow beam; a wide beam covers it.
- By the rule written before the run, `INSERT` is cheaper by bar 4 and holds recall where the compactor drifts, so on these shapes this is a case for tiervec's merge, with #283 as a weakness of its own. It is still not a drop-in for the compactor: ArcadeDB would gain it only by holding its vectors in tiervec.

Limits: one run per arm; ten merges; `ef` 10 is a narrow beam chosen to make drift visible, not a setting a user would pick; the real data is one set at 100,000 rows; on DBpedia the controls also cross the recall bar; times are not compared.

## Files

| File | What it holds |
|---|---|
| `runs/<jvector>.<arm>.c<churn>.txt` | The result file of one job of the first run: `release` is JVector `4.1.0-rc.1`, `pr777` the build of the head of `#777`, `c5` and `c20` the churn. The path of the job's checkout is replaced by `kit`. |
| `dbpedia-100k/runs/`, `synthetic-1m/runs/` | The result files of the second run, named the same way. |
| `report.py` | Computes every figure and verdict from a directory's `runs/`. |
| `analysis.txt`, `dbpedia-100k/analysis.txt`, `synthetic-1m/analysis.txt` | Its output for each run. |

To compute the figures again, from the repository root: `uv run --no-project python results/249/report.py results/249`, and the same with `results/249/dbpedia-100k` and `results/249/synthetic-1m`.
