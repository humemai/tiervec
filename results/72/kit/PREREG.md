# Pre-registration: SQ8 against float32 on the sealed graph, timed half of #72, laptop compare lane (2 cores)

These are the rules posted on #72 on 2026-11-27, before any run, with the changes that the harness of today needs (listed at the end). They hold before the first timed run of this kit and are not changed after it. The recall and memory half ran on GitHub runners (`quant-recall.yml`, posted 2026-12-07) and is not repeated here.

## Question

Where, if anywhere, does the `sq8` sealed graph answer faster than the float32 one at the same recall@10?

## Decision rule

A speed claim is made only at matched recall@10 (0.95 and 0.99), from the `MATCHED` block of the harness (`--targets`, the p50 interpolated between the two beam widths around the target). Per cell and target, the p50 ratio of `sq8` to float32 is paired over the clean pairs of the cell (one pair = both arms in one round, in alternating order). A claim needs at least 5 clean pairs. The faster side must be at 0.90 or lower of the other (ratio at most 0.90 for `sq8` faster, at least 1/0.90 for `sq8` slower), and the 95% bootstrap interval of the median ratio must exclude 1.00 (20,000 resamples of the pair ratios, seed 72). Anything else is "no speed claim". A target is not judged when either arm does not reach it (`status=unreached`) or the narrowest beam width is already above it (`status=floor`). Memory has no verdict: bytes held, heap after the build, and resident memory at the end are reported as medians. p99, recall at `ef` 100, and build time are reported without a verdict.

## Cells and settings

| What | Value |
| --- | --- |
| Commit | `KIT_COMMIT` of `config.env` (harness `Bench`, class `ai.humem.tiervec.Bench`) |
| Data | sift128 (ann-benchmarks, every vector and query scaled to length 1, exact answers of the cosine) and DBpedia entities (OpenAI `text-embedding-3-large`, first 768 coordinates, scaled to length 1), at 100,000 rows and at the full set (1,000,000 for sift128, 999,000 for dbpedia768); 1,000 queries; `prep_set.py` makes them |
| Cells | 4 on the JVM (Temurin 25.0.5+8) and the same 4 as a native image (GraalVM Community 25.0.4.1.1), split over OUT labels so that each fits one job: `jvm-100k`, `jvm-1m-sift`, `jvm-1m-dbp`, `nat-100k`, `nat-1m-sift`, `nat-1m-dbp`; the native labels run only after `smoke-native` passed and the image builds |
| Index | one sealed graph (`--load rebuild`, one segment), `M` 16, `efConstruction` 200, 2 build threads (the lane has 2 cores), one search thread, `k` 10, 5 timed passes over the queries per width, unfiltered |
| Storage | `VectorStorage.AUTO`, the default. The harness cannot force `HEAP` or `MAPPED`. The `LAYOUT` line says what each run got; a pair counts only when both arms got the same `mapped`, and the float32 arm has no codes and the `sq8` arm has codes. A pair whose arms differ is INVALID, not a result |
| Runs | a fresh process each; one round = three fresh processes (fp32, sq8, aa, in a rotated order). 100,000-row cells: up to 10 clean rounds in at most 14; 1,000,000-row cells: 5 clean rounds in at most 8; fewer than 5 clean rounds means no verdict for that cell |

## Validity

The run is confined to its own cores by the job runner (`taskset`): at least `KIT_LANE_CORES` of `config.env` (2, the compare lane) and not all, and equal to `HUMEM_HOST_CPUS`. The launcher reads them back and refuses otherwise. Other jobs on other cores are allowed and are recorded (`env.txt` and `corunners-before/after` of each run): they are never a reason to refuse or to discard a run. A run is clean when all of these hold: the exit code is 0 and `BENCH-SUMMARY` says `status=OK` (the harness' own checks of answers and recall pass), the thermal throttle counters of its own cores did not grow during the whole run (the sum of `core_throttle_total_time_ms` of the allowed cores and `package_throttle_total_time_ms` of the first one both unchanged, measured from before the JVM starts to after it ends, so the build counts too; the cores are the ones read at launch, and a run during which the process was moved to other cores is not clean), one segment, and both `MATCHED` lines are present. A pair is clean when both runs are, and the `LAYOUT` rule above holds. The third arm `aa` is float32 again, same data and flags (the A/A control). For each cell and target the median of the aa/fp32 p50 ratios must lie in [0.95, 1.05]; otherwise the cell has no verdict, whatever the sq8 ratio says. The 0.90 bound of the decision rule stays as the allowance for host noise.

## Differences from the text of 2026-11-27

- The commit is the current `main` (the old pin `9b9ce79` is far behind). The library has `VectorStorage.AUTO` and `MAPPED` now, and the harness prints the `LAYOUT` line (#411) to say which one each arm ran. The old rules did not have a storage rule; the same-storage rule above is new.
- Co-runners are recorded and not refused (owner decision of 2026-12-04). The throttle counters and the own-cores rule are the validity.
- sift128 is still run with the cosine, as the harness scores only the cosine: a result there says nothing about L2.
- Native image: the old text says the smoke run is the first native image build of this harness. That is still true. If the image does not build, the native cells do not run and no claim is made on them.
- Lane: the compare lane of the laptop, 2 E cores (cores from `HUMEM_HOST_CPUS`, read back from the affinity), turbo off (E cores about 1.7 GHz), so 2 build threads instead of 4 and absolute microseconds that no other host's numbers match. The ratios are the result.
- New arm `aa` and its validity rule (A/A in [0.95, 1.05]), new in this kit; the first text had none.
- Native image: GraalVM Community 25.0.4.1.1 (runtime `25.0.4.1.1+1-jvmci-25.4-b23`), the one on this host, not 25.0.2.
- Commit: `origin/main` of 2026-12-11 (`03a3b46c`); the Java sources are under `java/src` since #421, so the launcher archives `java/src/main` and `java/src/bench/java`.
- `KIT_ROUNDS_CAP` exists for a timing probe under a smoke OUT root only; no main label sets it.

## Amendment 1 (2026-12-12), before any valid pair of the cell

The dbpedia768 999,000-row cell runs at heap 18 GB instead of 14 GB (`run.sh`, `CELLS` of `jvm-1m-dbp` and `nat-1m-dbp`; `ESTIMATE.md`: `memory_gb` 20). Why: in `jvm-1m-dbp-a` (rounds 1 to 3) every `sq8` run stopped with `BuildRefusedException`: the rebuild of 999,000 rows needs about 15,492,478,288 bytes (14.43 GiB) and 15,032,385,536 (14.00 GiB, the whole heap) were available. All three pairs were INVALID (`sq8: run failed`), so no result of the cell exists and nothing judged changes. The heap is the same for both arms. Every other rule is unchanged; `jvm-1m-dbp-a` reruns under a new OUT.
