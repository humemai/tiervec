# Rust read path against the Java native image (#71): rules written on 2026-11-30, before any timed run

No timed run has happened. The harness is in [`harness/`](harness/), and its untimed smoke runs on CI (see "Harness" at the end).

## Question

On the same segment files, what does a host get from the Rust read path (`rust/`) compared with the Java native image: query latency, throughput, memory, and the time from process start to the first answer? Host coverage is the main reason for the pilot (#71). These numbers say how much more is worth porting, and they decide nothing by themselves.

## Arms

| Arm | What runs | Role |
|---|---|---|
| `N` | The Java library in a native image with the Vector API kernels, built as [docs/DESIGN.md](../../docs/DESIGN.md) says, with the newest GraalVM Community release on the day of the build | the comparison |
| `R` | `rust/`, release build, the toolchain of `rust/rust-toolchain.toml`, the default `SumOrder` | the candidate |
| `Z` | `R` again | A/A control |
| `O` | `N` built with Oracle GraalVM of the same version | information |
| `J` | The Java library on HotSpot (Temurin 25), warmed up, in the same driver | information |

Versions, flags, and the SHA-256 of every binary and jar are written into the run files before the first run. No arm gets profile-guided optimization, `-C target-cpu=native`, or another flag that the others have no counterpart of, unless a new section here says so before a run.

## Inputs

The Java library writes each index directory once, with `sealNow` before `checkpoint`, and every arm reads those bytes. The queries are one file that every arm reads.

| Cell | Data | Segments | Codes | Hidden rows |
|---|---|---|---|---|
| 1 | SIFT 128, L2, 100,000 rows | one | fp32 | none |
| 2 | DBpedia OpenAI 1536, cosine, 100,000 rows | one | fp32 | none |
| 3 | as 2 | one | SQ8 | none |
| 4 | as 2 | as the default configuration leaves them | fp32 | 10 percent |

The data sets and their exact answers are the files of `scripts/prep_real_dataset.py` and `scripts/prep_ann_hdf5.py` ([docs/BENCHMARKS.md](../../docs/BENCHMARKS.md#real-data)), with their checksums. Cell 2 said 768 dimensions until 2026-11-30. It was corrected before any timed run to the 1536-dimensional set that the real data section describes and that `chain.sh timed` reads without truncation. Graph parameters are the library defaults. `k` is 10 and `ef` is 100. A 1,000,000-row cell is a new section, written before it runs.

## Same work, checked before any timing

1. `R` and `J` return the same ids and score bits for every query of every cell. This is the property of the interop test, checked again on these files.
2. `N` adds its lanes in another order than the JVM, so its scores can differ by rounding. Its recall@10 against the exact answers has to be within 0.001 of that of `R` in every cell.
3. `N` opens every directory. No CI job covers segment files in a native image today.

A cell that fails one of these is not timed. The cause is fixed first, and the fix is recorded here.

## Figures

| Figure | Definition | Role |
|---|---|---|
| lat50 | median time of one query, one search thread, after one untimed pass over all queries | gating |
| open | process start to the answer of the first query, page cache warm | gating |
| rss | resident memory of the process after the open and one pass over all queries | gating |
| lat95, lat99 | as lat50 | information |
| qps1, qpsN | queries per second with one thread and with one thread per pinned core | information |
| peak rss, binary size | | information |

## Rules

1. **Host and cores.** The laptop `bulk` lane, cores 12-15: four E cores of one kind, pinned by the job runner and recorded (`cpusAllowedList`). Turbo is off for good there (`expect_turbo=false`), so the clock is the fixed one of those cores. The job runs beside the other lanes, because noise is measured, not avoided (owner rule of 2026-12-04): the other jobs that run at the start and at the end are recorded in the run files, none refuses the run, and rule 5 (the `Z / R` check) is the noise check. The figures are laptop E-core figures and say nothing about other hosts. The mini is not used: it runs the gates of 0.2.0 (#321). Never a shared CI runner for a figure that is reported. Changed on 2026-12-08, before any timed run; the first version asked for one benchmark machine with nothing beside the job.
2. **Order.** Fresh process per run. Rounds of `N`, `R`, `Z` (and `O`, `J` where built) in an order that rotates by round. Round 0 is dropped. Rounds continue until every gating figure of every pair has 10 clean pairs, with a cap of 20 rounds. No round is added because a result looks close.
3. **Interval.** The median of the per-round ratios `R / N`, with a bootstrap 95 percent interval. A single percentage is never reported without it.
4. **Verdict per cell and figure.** RUST-LOWER if the upper end of the interval is at most 0.95, RUST-HIGHER if the lower end is at least 1.05, NO DIFFERENCE if the whole interval lies in [0.95, 1.05], otherwise NOT RESOLVED. All three gating figures are better when lower.
5. **Validity before verdict.** For each gating figure the median of `Z / R` has to lie in [0.97, 1.03] with 10 clean pairs. Otherwise the cell is INVALID and its numbers are not reported. A run that fails stops the job, and its files stay.
6. **One rerun, declared now.** A cell with a NOT RESOLVED gating figure is run once more with the same pins and rules. That run is final, and both are reported.
7. **Changes.** A change of arms, cells, settings, thresholds, or pins after a timed run is a new study with its own section, written first.
8. **Reporting.** A script computes every figure from the run files. The files go into `results/71/`, the table into [docs/EVIDENCE.md](../../docs/EVIDENCE.md), and the comment on #71 names the host, cores, versions, and checksums.

## What the comparison cannot say

- The summation order. `R` keeps the fixed order of the JVM, which has a cost on the JVM ([#169](https://github.com/humemai/tiervec/issues/169)), and `N` does not keep it. A difference in lat50 contains that choice.
- Writes, merges, concurrency, a tail, mapped vectors, filters, and arm64. None of them is in the cells.
- Memory is that of a reader process that holds sealed segments only, not that of a tier that takes writes.

## Harness

Written on 2026-11-30, before any timed run. The settings below are part of the rules above.

| File | Role |
|---|---|
| [`harness/java/.../Pilot71Prepare.java`](harness/java/ai/humem/tiervec/Pilot71Prepare.java) | Writes a cell once on the JVM: the index directory, `queries.f32`, the exact top `k` over the visible rows in double precision (`exact.tsv`), and `cell.properties` |
| [`harness/java/.../Pilot71Driver.java`](harness/java/ai/humem/tiervec/Pilot71Driver.java) | The Java driver: arm `J` on the JVM, arms `N` and `O` in a native image |
| [`rust/examples/pilot71.rs`](../../rust/examples/pilot71.rs) | The Rust driver, arms `R` and `Z`; the same steps in the same order |
| [`harness/build.sh`](harness/build.sh) | Builds the arms and writes `build.tsv`: commit, versions, flags, sizes, and SHA-256 of the jar and every binary |
| [`harness/pilot71.py`](harness/pilot71.py) | Runs the checks and the rounds, and computes every figure, interval, and verdict from the run files; `self-test` runs it on made-up files with known answers |
| [`harness/chain.sh`](harness/chain.sh) | The whole chain: `smoke` on small generated cells, `timed` on the four cells above |

Settings:

- A driver reads the cell, opens the directory, and answers query 0; `open` is the wall clock of that answer minus the wall clock just before the runner started the process. Then untimed passes over all queries (1 for `N`, `O`, `R`, and `Z`, 10 for `J`), the first of which gives the answers; `rss` (`VmRSS`) after them; one timed pass on one thread, which gives `lat50`, `lat95`, `lat99`, and `qps1`; one pass with one thread per allowed core at once, which gives `qpsN`; and `peak rss` (`VmHWM`).
- `lat50` is the median of the per-query times of the timed pass, `lat95` and `lat99` the nearest rank.
- The Java arms run with `-Xmx3g`. The image builder gets `--no-fallback --add-modules jdk.incubator.vector -H:+VectorAPISupport` and the properties file of the library. The Java driver opens with a configuration that seals, merges, and compacts nothing.
- Every cell has 1,000 queries: the first 1,000 of the query file of the data set. The rows are the first 100,000 of `vectors.f32`, so the DBpedia set has to be prepared with at least 101,000 rows (`--limit 101000`). The hidden rows of cell 4 are deleted after the seal, chosen by a hash of the id.
- Checks, per cell, one untimed run of every arm: every arm opens the directory, answers, repeats its answers in the timed pass, and sees the live rows; `R`, `Z`, and `J` return the same ids and score bits; the recall@10 of `N` (and `O`) is within 0.001 of that of `R`; `N` and `O` use the Vector API kernels of an image, `J` those of the JVM.
- A round is clean when every run of it exited normally, returned the answers of the check, and the thermal throttle counters of the allowed cores did not change (where the kernel has them). A run that fails or gives other answers stops the job. Rounds continue until 10 rounds after round 0 are clean, with at most 20 rounds after round 0.
- The bootstrap draws 10,000 resamples with a fixed seed, and the interval is the 2.5 and 97.5 percentiles of their medians.

The timed run needs the laptop `bulk` lane (rule 1), with its cores pinned by the job runner. Other lanes may run beside it, and the run files record them. From the root of the repository, with a Temurin 25 JDK, the newest GraalVM Community release, rustup, and uv:

```
TEMURIN_HOME=... GRAALVM_HOME=... research/71-rust-pilot/harness/chain.sh timed WORK SIFT_DIR DBPEDIA_DIR results/71/RUN
```

`SIFT_DIR` and `DBPEDIA_DIR` hold the files of `scripts/prep_ann_hdf5.py` and `scripts/prep_real_dataset.py`. With `ORACLE_GRAALVM_HOME` set, the build adds arm `O`. The CI job `Rust comparison harness` runs `chain.sh smoke` on x86-64 and arm64 Linux; its numbers are not figures.
