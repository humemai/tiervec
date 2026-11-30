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

## Files

| File | What it holds |
|---|---|
| `runs/<jvector>.<arm>.c<churn>.txt` | The result file of one job: `release` is JVector `4.1.0-rc.1`, `pr777` the build of the head of `#777`, `c5` and `c20` the churn. The path of the job's checkout is replaced by `kit`. |
| `report.py` | Computes every figure and verdict from `runs/`. |
| `analysis.txt` | Its output. |

To compute the figures again, from the repository root: `uv run --no-project python results/249/report.py results/249`.
