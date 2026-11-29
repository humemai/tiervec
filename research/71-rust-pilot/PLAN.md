# Rust read path against the Java native image (#71): rules written on 2026-11-30, before any timed run

Nothing here has run. The harness it needs is listed at the end and is not built.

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
| 2 | DBpedia OpenAI 768, cosine, 100,000 rows | one | fp32 | none |
| 3 | as 2 | one | SQ8 | none |
| 4 | as 2 | as the default configuration leaves them | fp32 | 10 percent |

The data sets and their exact answers are the files of `scripts/prep_real_dataset.py` and `scripts/prep_ann_hdf5.py` ([docs/BENCHMARKS.md](../../docs/BENCHMARKS.md#real-data)), with their checksums. Graph parameters are the library defaults. `k` is 10 and `ef` is 100. A 1,000,000-row cell is a new section, written before it runs.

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

1. **Host and cores.** One benchmark machine, nothing else beside the job, cores of one kind, pinned by the job runner and recorded (`cpusAllowedList`). Never a shared CI runner or a laptop for a figure that is reported.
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

## To build before the first run

- A Rust driver (open a directory, read the query file, time each query, print recall and the figures) and the same driver in Java, which runs in the image and on the JVM.
- A build script for the images, which records the GraalVM version and the checksums.
- The script that computes the intervals and verdicts from the run files, with a check that runs it on made-up files with known answers.
- One untimed run of the whole chain on a small cell.
