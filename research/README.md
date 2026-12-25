# Research records

These are records of studies I ran for tiervec: plans written before the runs, the scripts that ran them, and result files. They are not supported code. They are not part of the library, the build does not compile them, and some of them do not run as they stand.

Paths in these records that name `src/`, `pom.xml` or `target/` were written before the Java build moved into `java/` (issue #420) and are relative to the repository root of that time; `java/` was removed on 2026-12-17 and is on the branch `java-final`.

| Folder | Issue | What is in it |
|---|---|---|
| [`71-rust-pilot/`](71-rust-pilot) | [#71](https://github.com/humemai/tiervec/issues/71) | The plan and the harness ([#259](https://github.com/humemai/tiervec/pull/259)) of the speed and memory comparison of the Rust read path with the native image, which has not had its timed run, and [a survey](71-rust-pilot/ECOSYSTEM.md) of what a Rust tiervec would compete with, reuse, or serve, with the scripts that make its tables. |
| [`106-real-embeddings/`](106-real-embeddings) | [#106](https://github.com/humemai/tiervec/issues/106) | The plan, the run script, the data preparation script, the reader script, and the run-time estimate script of the recall study on real embeddings. The result files, and the tables that the reader printed from them, are in [`results/106/real/`](../results/106/real). |
| [`117-jvector-int8/`](117-jvector-int8) | [#117](https://github.com/humemai/tiervec/issues/117) | The plan, the benchmark harness, the scripts, the result files, and the printed reports of jvector INT8 against FP32 on jvector 4.1.0-rc.1, with the native and the Panama vectorization provider (`n-report.md` and `p-report.md`). |
| [`321-release-gates/`](321-release-gates) | [#321](https://github.com/humemai/tiervec/issues/321) | The script, the data check, and the kit files (harness commit, pins, checksums) of the release gates on the benchmark host, and a script that prints the outcome of every run. The result files are in [`results/321/runs/`](../results/321/runs). |
| [`331-small-memory-gates/`](331-small-memory-gates) | [#331](https://github.com/humemai/tiervec/issues/331) | The kits of the small-memory gates on the benchmark host (Java kits of 2026-12-07 to 2026-12-16, and the kit of the Rust program `small_gate`, 2026-12-18), and `score.py`, which works every bar of a run out again from `results/331/bars.properties`. The result files are in [`results/331/runs/`](../results/331/runs). |
| [`639-rust-vs-java/`](639-rust-vs-java) | [#639](https://github.com/humemai/tiervec/issues/639) | The plan (written before any run), the run script, the summary script and the kit files of the timed comparison of the Rust build with the Java build on the same sealed segments: search at matched recall, build, write path, memory. The drivers are [`cmp639.rs`](https://github.com/humemai/tiervec/blob/cca846275361b17efd3db6ff0748c0c02a980a79/rust/examples/cmp639.rs) and [`Cmp639.java`](https://github.com/humemai/tiervec/blob/cca846275361b17efd3db6ff0748c0c02a980a79/java/src/bench/java/ai/humem/tiervec/Cmp639.java), removed with the Java build. |
| [`338-vector-manifest/`](338-vector-manifest) | [#338](https://github.com/humemai/tiervec/issues/338) | The kits of the exact answers for the first 3,000,000 Cohere Wikipedia rows (harness copy, pins, checksums): the derivation, and its rebuild on a second host. |
| [`723-reuse/diskann3-memory/`](723-reuse/diskann3-memory) | [#723](https://github.com/humemai/tiervec/issues/723) | A prototype of DiskANN3 as a cache in memory over a SQLite table: 8-bit codes and one graph, a change log written by triggers in the user's transaction, a snapshot file, correctness tests, and a kit of the update test that has not run yet. |
| [`752-core-bakeoff/`](752-core-bakeoff) | [#752](https://github.com/humemai/tiervec/issues/752) | The common test driver of the core bake-off: one program, one stream, one scorer, and candidate libraries as shared libraries behind one C interface (`bakeoff.h`), with a conformance test, two reference adapters (hnswlib and tiervec's own core), adapters for usearch, DiskANN3, Lucene, JVector, FAISS, Intel SVS, vsag, NGT, ScaNN, RaBitQ-Library, Qdrant, and Lance, and a guide to adding an adapter. [`stream-common/`](stream-common) holds the stream, the exact answers, the pacing and the scorer that this driver and the harness of [#723](https://github.com/humemai/tiervec/issues/723) (`723-reuse/diskann3`) share. |
| [`747-shared-rebuild/`](747-shared-rebuild) | [#747](https://github.com/humemai/tiervec/issues/747) | peak memory of a rebuild in SQLite that shares the codes, and the recall of keeping their old mean when the data moves |
| [`779-sq8-mean/`](779-sq8-mean) | [#779](https://github.com/humemai/tiervec/issues/779) | 8-bit codes about the mean of a segment: the offline check of five codings, the graph-level runs on two local sets, and the screen S48 against the bars of S33 |
| [`779-centring-drift/`](779-centring-drift) | [#779](https://github.com/humemai/tiervec/issues/779) | recall with centred 8-bit codes when later rows are unlike the rows that the mean was taken from: topic and model changes, made opposite rows, rules for renewing the mean, and how many rows a mean needs |
| [`803-onebit-walk/`](803-onebit-walk) | [#803](https://github.com/humemai/tiervec/issues/803) | the walk on 1-bit records against the walk on 8-bit codes at equal recall: filters, hidden rows, row counts and dimensions, on a shared laptop |
| [`784-codes-only-build/`](784-codes-only-build) | [#784](https://github.com/humemai/tiervec/issues/784) | builds of a codes-only index that hold no fp32 rows: peak memory before and after, and the recall of graphs built on codes against graphs built on fp32 |
| [`host-integrated-index-survey-20261217.md`](host-integrated-index-survey-20261217.md) | [#649](https://github.com/humemai/tiervec/issues/649) | A survey, read from code and documentation, of vector indexes that live inside a host database (VectorChord, pgvectorscale, pgvector, sqlite-vec, `vec1`, DuckDB vss, and others) and of embeddable libraries (USearch, FAISS, hnswlib, DiskANN, RaBitQ), with a verdict on adapting one instead of keeping tiervec. |
| [`earlier-studies/`](earlier-studies) | [#104](https://github.com/humemai/tiervec/issues/104), [#106](https://github.com/humemai/tiervec/issues/106) | The one-day experiment that the sources of this repository come from, the exact-scan against graph studies, and two measurements of the imported tier, with their rules, scripts, and reports. |

To print the tables of #106 from the published result files, run this from the repository root:

```
uv run --no-project python -I research/106-real-embeddings/read_results.py --results results/106/real
```

`uv run --no-project python -I research/check.py` checks that the scripts here parse, that the JSON files parse, that the tables of #106 are the ones published, and that every gate run folder is complete. The workflow `research-check.yml` runs it on a pull request that changes these files ([#390](https://github.com/humemai/tiervec/issues/390)).

## Edits

I replaced host names and local paths with neutral ones. In the result files of #117, `<study-dir>` stands for the study folder and `benchmark-host` for the machine, and the host environment file is called `env_host.sh`. Both plans are edited copies. Where a comment in a script or a source file points to a README, it means the notes of the study folder as it ran, which are not published here. The checksums that `env.txt` lists as kit sums are those of the files as they ran, so they do not match the files that I edited.

Each interval of #117 is computed by `117-jvector-int8/ab.py`, which `to_jsonl_java.py` calls: the median of the per-round ratios (INT8 time over FP32 time, or FP32 throughput over INT8 throughput) with a bootstrap 95% interval (10,000 resamples, seed 1). Round 0 is dropped as warm-up, and a pair is dropped when the two runs differ too much in thermal throttling or start temperature. Comments in `ab.py` name tools of the private working notes (a noise sampler) that are not published.

## What is not here

- Datasets, jars, compiled classes, and graph files.
- Raw JMH output and run logs of #117, because they carry local paths. The `fig-*.jsonl` files hold the per-round values that the intervals were computed from.
- The host environment file, the checksum lists (`SHA256SUMS`) that both run scripts check before they start, and the Lucene arm (`LuArm.java`), which the `pom.xml` of this study does not compile.
