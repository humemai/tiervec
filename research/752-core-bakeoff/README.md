# The common test driver of the core bake-off (tiervec#752)

The bake-off compares vector index **libraries** (cores), not databases, at 100,000 and 1,000,000 vectors under the update stream of #723. This folder is the one program that runs every candidate: one driver, one stream, one scorer. A candidate is a shared library (an adapter) behind a small C interface, loaded with `dlopen`.

| Part | Where |
| --- | --- |
| The C interface, with the exact rules | [`include/bakeoff.h`](include/bakeoff.h) |
| The driver (`gen`, `run`, `beside`, `filtered`, `conformance`, `caps`) | [`src/`](src), Rust |
| The stream, the exact answers, the pacing, the scorer, the aging workload | [`../stream-common`](../stream-common), shared with the #723 harness (`../723-reuse/diskann3`), not copied |
| Reference adapter, C++ | [`adapters/hnswlib`](adapters/hnswlib) |
| Reference adapter, Rust: tiervec's own core, no SQLite | [`adapters/tiervec`](adapters/tiervec) |
| Adapter, C++: usearch | [`adapters/usearch`](adapters/usearch) |
| Adapter, Java via JNI: Lucene (and the shared JVM bridge for later Java adapters) | [`adapters/lucene`](adapters/lucene), [`adapters/jvm-bridge`](adapters/jvm-bridge) |
| Adapter, Java via JNI: JVector | [`adapters/jvector`](adapters/jvector) |
| Adapter, Rust: DiskANN3's in-memory index | [`adapters/diskann3`](adapters/diskann3) |
| FAISS, C++ (seven index kinds by `params`) | [`adapters/faiss`](adapters/faiss) |
| Adapter, C++: Intel SVS (`DynamicVamana`) | [`adapters/svs`](adapters/svs) |
| Adapter, C++: vsag (`HGraph`) | [`adapters/vsag`](adapters/vsag) |
| Adapter, C++: NGT (`ANNG`) | [`adapters/ngt`](adapters/ngt) |
| Adapter, C++: ScaNN (partition tree with 4-bit hashing; built with Bazel and Clang, no Python) | [`adapters/scann`](adapters/scann) |
| Adapter, C++: RaBitQ-Library's HNSW (4-bit or 8-bit codes, no stored floats) | [`adapters/rabitq`](adapters/rabitq) |
| Adapter, Rust: Qdrant's index, through `qdrant-edge` | [`adapters/qdrant`](adapters/qdrant) |
| Adapter, Rust: Lance, IVF-HNSW-SQ | [`adapters/lance`](adapters/lance) |
| The C boundary the Qdrant and Lance adapters share | [`adapters/rust-shim`](adapters/rust-shim) |
| The results of the runs: tables ([`RESULTS.md`](RESULTS.md)), one file per run, and the scripts that add a run | [`results/`](results) |
| End-to-end check at 100,000 vectors (and the smaller `aging` check) | [`run_check.sh`](run_check.sh) |
| The two kits of the fair round (tuning at 100,000, final at 1,000,000); [its rules](#the-fair-round-the-rules-written-before-its-runs) | [`kits/`](kits) |

## The fair round: the rules, written before its runs

**Superseded on 2026-12-24.** The comparison started again from the beginning, with new rules: see [the roadmap](../../docs/ROADMAP.md#how-the-libraries-are-tested). The speed and CPU figures of these rounds, and some of their recall and memory figures, are superseded too. The text stays as their record.

The earlier 1,000,000-row runs cannot decide between libraries: tiervec could spread its 4 cores over 8 fast cores while the others sat on 4 chosen ones, other jobs ran beside them in varying amounts, each was run once, the libraries did not get the same number of settings, and some stopped at the highest effort below the target without the table saying so. The fair round is two kits.

**Same for all six** (tiervec, FAISS, Qdrant, DiskANN3, vsag, RaBitQ-Library): six settings each; 8-bit codes only; at most 32 links at the bottom level; 3 build threads; a whole core type (performance) with a quota of 4 cores; one effort grid (10 to 2,000, in `config.env`) with the same target of 0.97.

| Setting | What | Source |
| --- | --- | --- |
| **tiervec** | Every setting: `graph.sq8` and `graph.sq8Only`, M 16 (32 bottom links). | [`sq8Only`](https://github.com/humemai/tiervec/blob/49b1863285ed1087496eef884d6f873c83e35404/rust/src/config.rs#L69) |
| s1 | Defaults: efConstruction 200, tail 2,000, 2 segments, rebuild merge. | [defaults](https://github.com/humemai/tiervec/blob/49b1863285ed1087496eef884d6f873c83e35404/rust/src/config.rs#L92) |
| s2 | efConstruction 100: half the default. | [default 200](https://github.com/humemai/tiervec/blob/49b1863285ed1087496eef884d6f873c83e35404/rust/src/config.rs#L92) |
| s3 | efConstruction 400: twice the default. | [default 200](https://github.com/humemai/tiervec/blob/49b1863285ed1087496eef884d6f873c83e35404/rust/src/config.rs#L92) |
| s4 | `mergeMode` INSERT, the other merge mode. | [default REBUILD](https://github.com/humemai/tiervec/blob/49b1863285ed1087496eef884d6f873c83e35404/rust/src/config.rs#L235), [tier policy](../../docs/TIER-POLICY.md) |
| s5 | One graph: `maxSegments` 1, `mergeMode` INSERT, `tailLimit` 5,000. Three settings at once, because one graph makes sense only with merges that keep it; known from [#781](https://github.com/humemai/tiervec/issues/781). | [default 2](https://github.com/humemai/tiervec/blob/49b1863285ed1087496eef884d6f873c83e35404/rust/src/config.rs#L225) |
| s6 | `tailLimit` 5,000: fewer, larger merges. | [default 2,000](https://github.com/humemai/tiervec/blob/49b1863285ed1087496eef884d6f873c83e35404/rust/src/config.rs#L222) |
| **faiss** | Every setting: `hnswsq` (8-bit), M 16, no rescore. | [adapter](adapters/faiss/adapter.cpp) |
| s1 | efConstruction 40, the library's default. | [HNSW.h](https://github.com/facebookresearch/faiss/blob/44f29b1cbd60a48af764a37d2eacf3fbe3bd004f/faiss/impl/HNSW.h#L141) |
| s2, s3, s4 | efConstruction 100, 200, 400. | [HNSW.h](https://github.com/facebookresearch/faiss/blob/44f29b1cbd60a48af764a37d2eacf3fbe3bd004f/faiss/impl/HNSW.h#L141) |
| s5, s6 | efConstruction 200; the adapter rebuilds at 5 or 20 percent dead rows (its default is 10). | FAISS HNSW has no delete: [adapter](adapters/faiss/adapter.cpp) |
| **qdrant** | Every setting: m 16, no rescore. | [quantization](https://qdrant.tech/documentation/manage-data/quantization/) |
| s1 | ef_construct 100, the library's default; quantile 0.99. | [types.rs](https://docs.rs/crate/qdrant-edge/0.10.0/source/src/segment/types.rs) (`DEFAULT_HNSW_EF_CONSTRUCT`) |
| s2, s3 | ef_construct 200, 400. | [types.rs](https://docs.rs/crate/qdrant-edge/0.10.0/source/src/segment/types.rs) |
| s4, s5 | quantile 1.0 (no value clipped), 0.95. | [quantization](https://qdrant.tech/documentation/manage-data/quantization/) |
| s6 | 4 segments, one for each core of the claim. | [optimizing](https://qdrant.tech/documentation/ops-optimization/optimize/) |
| **diskann3** | Every setting: 8-bit scalar, no rerank, pruned degree 28 with a maximum of 32. | [the library's stream example](https://github.com/microsoft/DiskANN/blob/b5030451cabbba0bd66cc3f7155a0d99051317ce/diskann-benchmark/example/inmem2-stream.json#L10-L17) |
| s1 | L_build 100, alpha 1.2, scalar range 2.0 standard deviations. | [example](https://github.com/microsoft/DiskANN/blob/b5030451cabbba0bd66cc3f7155a0d99051317ce/diskann-benchmark/example/inmem2-stream.json#L10-L17), ["a good starting value is generally 2.0"](https://github.com/microsoft/DiskANN/blob/b5030451cabbba0bd66cc3f7155a0d99051317ce/diskann-quantization/src/scalar/train.rs#L36) |
| s2, s3 | L_build 200, 400. | [example](https://github.com/microsoft/DiskANN/blob/b5030451cabbba0bd66cc3f7155a0d99051317ce/diskann-benchmark/example/inmem2-stream.json#L10-L17) |
| s4, s5 | scalar range 1.5 (the default of my adapter, used in the earlier rounds), 3.0. | [train.rs](https://github.com/microsoft/DiskANN/blob/b5030451cabbba0bd66cc3f7155a0d99051317ce/diskann-quantization/src/scalar/train.rs#L36) |
| s6 | alpha 1.4. | [default 1.2](https://github.com/microsoft/DiskANN/blob/b5030451cabbba0bd66cc3f7155a0d99051317ce/diskann/src/graph/config/defaults.rs#L27-L31) |
| **vsag** | Every setting: HGraph, `sq8`, no rerank, max_degree 32. | [hgraph.md](https://github.com/antgroup/vsag/blob/e18db3eb05b645b26a122c34196bd1af58a1c778/docs/docs/en/src/indexes/hgraph.md#L68-L70) |
| s1 | ef_construction 400, the library's default. | [hgraph.md](https://github.com/antgroup/vsag/blob/e18db3eb05b645b26a122c34196bd1af58a1c778/docs/docs/en/src/indexes/hgraph.md#L68-L70) |
| s2, s3 | ef_construction 200, 100. | [hgraph.md](https://github.com/antgroup/vsag/blob/e18db3eb05b645b26a122c34196bd1af58a1c778/docs/docs/en/src/indexes/hgraph.md#L68-L70) |
| s4, s5 | ef_construction 400; deletes removed 16 or 64 at a time. | [`remove_batch`](#the-vsag-adapter-adaptersvsag), the adapter's |
| s6 | ef_construction 200, 16 at a time. | [`remove_batch`](#the-vsag-adapter-adaptersvsag) |
| **rabitq** | Every setting: 8 bits, M 16. | [hnsw.md](https://github.com/VectorDB-NTU/RaBitQ-Library/blob/68724b362c34fa9e27bab00708735a5195024845/docs/docs/index/hnsw.md#L73-L75) |
| s1 | ef_construction 200, 16 centroids: the defaults. | [hnsw.md](https://github.com/VectorDB-NTU/RaBitQ-Library/blob/68724b362c34fa9e27bab00708735a5195024845/docs/docs/index/hnsw.md#L73-L75) |
| s2, s3 | ef_construction 100, 400. | [hnsw.md](https://github.com/VectorDB-NTU/RaBitQ-Library/blob/68724b362c34fa9e27bab00708735a5195024845/docs/docs/index/hnsw.md#L73-L75) |
| s4, s5 | 64, 256 centroids. | [hnsw.md](https://github.com/VectorDB-NTU/RaBitQ-Library/blob/68724b362c34fa9e27bab00708735a5195024845/docs/docs/index/hnsw.md#L73-L75) |
| s6 | the adapter rebuilds at 20 percent marked rows (its default is 10). | the library never frees a removed row: [adapter](adapters/rabitq/adapter.cpp) |

The exact params are in [`settings.tsv`](kits/fair-752-tune-100k-20261224b/settings.tsv).

**Tuning** (`fair-752-tune-100k-20261224b`): the 36 settings at 100,000 vectors and 60,000 operations of the write stream, seed 2, so that the final's stream (seed 1) is not the one that was tuned on. [`results/pick.py`](results/pick.py) then picks one setting of each library by one rule:

1. eligible: the run was not stopped, met the limits (recall@10 at least 0.95 at every checkpoint, search p99 at most 100 ms, slowest operation at most 1 s), reached the tuning target, returned no deleted row, and had no failure of its maintenance;
2. among the eligible, the lowest CPU time per 1,000 operations;
3. of those within 5 percent of the lowest, the lowest peak anonymous memory;
4. of equals, the one listed first.

A library with no eligible setting still enters the final. Of its runs that were not stopped, returned no deleted row, and had no failure of the maintenance, and of those that met the limits when some did, the ones whose lowest recall is within 0.005 of the highest (and at least 0.95 when the highest is) are compared by the points 2 to 4. Its rows say that it misses. If no run of a library gave such a result, its first setting enters.

**When no effort reaches the target of 0.97,** the run takes the least effort whose recall is within 0.002 of the best of its grid, and never one below the limit of 0.95 when the best is above it. I changed this after a check at 20,000 vectors and before any run of the tuning. The codes of some libraries cannot reach 0.97 without a recheck, and the first form of the rule, the effort with the best recall, made them pay for it: vsag got an effort of 2,000 for a recall of 0.9595, where 240 gives 0.9576.

**tiervec is tuned a second time** (`fair-752-tune-100k-20261224c`), with the same six settings, data, and rule, because its code changed after the first tuning began: adds cost fewer instructions, and it holds less memory. The final runs the newer code, so its pick must come from runs of that code. The first six runs are reported too. The driver, its stream and scorer, and the adapters of the other libraries are the same files at both commits; `pick` checks that.

**Final** (`fair-752-1m-20261224`): the picked settings at 1,000,000 vectors and 600,000 operations, seed 1, three rounds. The kit refuses another order:

| Round | Order |
| --- | --- |
| 1 | tiervec, faiss, qdrant, diskann3, vsag, rabitq |
| 2 | diskann3, rabitq, faiss, vsag, tiervec, qdrant |
| 3 | vsag, qdrant, rabitq, tiervec, diskann3, faiss |

Each kit makes the exact answers of its own stream (`truth`). All three rounds are reported. No run that counted is run again.

**Changed on 2026-12-24, before any result of the final was read: four runs at a time, 2 cores each.** The final is now the kit [`fair-752-1m-four-20261224`](kits/fair-752-1m-four-20261224/README.txt): the same programs, picked settings, stream, and exact answers, three runs of each library. Each run has a quota of 2 cores on the 8 performance cores that the four runs share, and every adapter gets 2 threads for builds and maintenance. The reason is time: 18 runs one after another take about 20 hours. The tuning runs had 4 cores and 3 threads, so the picks come from more generous conditions, the same for every library. With 2 cores, the work that a library does in the background competes with its own searches, which shows in the slowest searches. `env.txt` says how long the quota held each run back, and `load.tsv` how many cores other programs used beside it.

On the mini the same rule gives three runs at a time on its 6 performance cores: the kits [`fair-752-1m-mini-20261224b`](kits/fair-752-1m-mini-20261224b/README.txt) and [`fair-752-data2-20261224b`](kits/fair-752-data2-20261224b/README.txt). The cores there have two threads each, so a quota of 2 may run on one physical core.

The groups of four change, and no two libraries share more than two of them. The median of the three runs counts. The order was changed once more while the first group ran, before any result: the aging test moved to the 12 efficiency cores (2 cores a run, all six libraries alike) and runs beside the rounds, which leaves the performance cores to this kit. The groups in the README of the kit are therefore not the ones that ran. These are (a line goes on when its run ends, so groups overlap a little):

| Group | Runs |
|---|---|
| 1 | `tiervec-r1`, `diskann3-r1`, `faiss-r1`, `vsag-r1` |
| 2 | `qdrant-r1`, `rabitq-r1`, `tiervec-r2`, `faiss-r2` |
| 3 | `diskann3-r2`, `vsag-r2`, `qdrant-r2`, `tiervec-r3` |
| 4 | `rabitq-r2`, `faiss-r3`, `diskann3-r3`, `qdrant-r3` |
| 5 | `rabitq-r3`, `vsag-r3` |

When the three differ by more than 5% from their median in a figure that decides, runs 4 and 5 follow in new groups. `tiervec-r1` of the first kit had 4 cores and does not count (untimed jobs ran beside its second half): it is reported apart. The order above and the paragraph below are the first kit's.

Three checks that the later kits have are missing in this one, and it is not changed while it runs. They are made by hand before its table is published: no run returned a deleted row (`violations_deleted_returned` is 0 in each line), every label that failed or did not run is named, and the quick check passed before the first run.

The same round on a second machine is the kit [`fair-752-1m-mini-20261224b`](kits/fair-752-1m-mini-20261224b/README.txt). Its programs are built by `fair-752-1m-mini-20261224`, which is on the branch `research/fair-round-mini-752`.

**Other programs.** The final's runs are alone on the host. Before each one the kit measures 60 seconds of the host's busy CPU time less its own, and refuses to start above 0.5 cores. It measures the same during the run, and a run with more than 0.5 cores on average, or more than 2 cores in any minute, does not count and is run again. `env.txt` has the figures and the load average before and after. The tuning runs may share the host, two at a time: they only choose between the settings of one library, and the one CPU figure that decides is a sum of CPU time, not a latency. What ran beside them is in `load.tsv`, and no figure of theirs is compared between libraries.

**What stays unequal**

| What | Why it stays |
| --- | --- |
| tiervec was developed against this stream and this data, and some of its defaults were chosen on them ([#820](https://github.com/humemai/tiervec/issues/820)). The others' defaults were not. | The budget of six settings cannot remove it. |
| "8-bit codes only" is not one format: the libraries differ in the scale (per vector, per dimension, or global), and RaBitQ also keeps centroids. Qdrant keeps the float32 vectors in its files, though no search reads them. | These are the libraries' designs. The tables show the size on disk and, where known, its full vectors. |
| The effort grid has steps, so a library can land well above the target and pay for it. One step of effort also costs differently in each library. | The same grid and target for all is the fairest rule we have. |
| Some knobs are the adapter's and not the library's: FAISS and RaBitQ rebuild after deletes, and vsag groups its removes. | The libraries have no delete, or a slow one. Without these knobs they could not run the stream. |
| A library may size its pools from the CPUs that it sees (all the performance cores), while the quota gives it 2 cores (4 in the tuning runs). | Cores are not pinned one by one. It is the same for all. |
| DiskANN3's adapter cannot save, so it has no size on disk. | The library's in-memory index has no save that this adapter can call. |
| FAISS, vsag, and tiervec full-vector bytes are computed from row counts; Qdrant's are read from its files. `write_bytes` counts pages made dirty, not writes of the device. | What can be measured from inside the process. |
| A run shares the host with the other runs of its group and possibly other jobs (a quota, no core of its own). | The groups change from round to round, the median counts, and `load.tsv` records how many cores other programs used beside each run. The table of groups says which runs were neighbors. |

The DiskANN3 rows of the earlier rounds had degree 32 with the library's default slack, which let a node keep more than 32 links, and a scalar range of 1.5 standard deviations. Both differ here.

## What the driver does

The result line has `result_version` 3 since 2026-12-25 (2 from 2026-12-24). The figures of earlier lines and of the kits pinned to an earlier driver are not comparable with it where the table below says so. The truth file and the aging pool have not changed (their own `version` is still 2), so files made before are read as they are.

### What the figures count

In a `result_version` 3 line the driver's block of pool rows is anonymous memory: a library's memory is read from `mem.library_*`. The raw `mem.peak_*`, `rss_*`, the checkpoints' `mem`, and `aging.growth` include the block (during the load for every adapter, throughout for a borrowing one). `results/make_tables.py`, `pick.py`, and `summarize.py` read raw figures and fit the earlier lines only.

| Figure | What it counts |
| --- | --- |
| `cpu_s_per_1000_ops` | CPU of the process over the stream, less the driver's untimed work (probes, checkpoints), its row reads, its sampler thread (`cpu.sampler_thread_s`), and the maintenance thread's polls that did no work (`cpu.idle_polls_s`; `cpu.idle_polls_taken_out` false leaves them in, for an adapter whose capabilities say `poll_is_maintenance`, as Qdrant's poll cannot be told from its maintenance), plus the maintenance still owed after the last operation (`bk_maintain` is called until it has no work). The parts are under `cpu`; the drain's time and CPU are `maintain.drain`. Beside a maintenance call the driver thread's CPU is taken out of a probe, and for an adapter that says `search_threads_own` the process's CPU less that of the maintenance thread, so that its search workers are taken out too; checkpoints wait until the running call has ended and are then taken out whole. An adapter whose library works on threads of its own says `background_work`: only the driver thread is then taken out, and the drain waits until the process is idle. `cpu_s_per_1000_ops_with_untimed_without_drain` is the figure of version 1. |
| `maintain.checkpoint_wait_s` | the sum over the stream's checkpoints of `quiet_wait_s`: time the stream's clock stood still while a maintenance call ran on. The rule is the same for every adapter, but only a library with long calls gets such time: up to this much of its maintenance ran beside no operation, so compare its stream latencies with that in mind. Its CPU is counted. |
| `maintain.drain.wait_before_s`, `wait_before_ended` | after the last operation no new maintenance call starts and the running one is waited for, before the stream's CPU is read (its CPU is in the stream's share); this time is not in `drain.wall_s`. The wait and the drain each have `--max-drain-s`, so together they can take twice that. |
| `maintain.cpu_s`, `busy_ms`, `longest_call_ms` | the `bk_maintain` calls that did work. `full_cleanups`, `full_cleanup_ms`, `full_cleanup_cpu_ms` are what the adapter says in `bk_stats` under those names (cumulative since `bk_open`), less what it said after the load, so they count the stream and the drain; null when it says nothing. `maintain.cpu_s` is the process without the driver thread during those calls, an upper bound when search or background threads run beside them. |
| `mem.library_peak_{load,save,tune,save_and_tune,stream,end}` | per phase (load is open and build; end runs from the drain to the last save). `total_kib` is the kernel's high-water mark `VmHWM`, reset at each phase start (`echo 5 > /proc/self/clear_refs`), so a peak of a few milliseconds is in it, less the driver's resident memory before the adapter opened. `anon_kib`, `file_kib`, and `sampled_total_kib` come from the 20 ms samples and split the figure. `mem.hwm_ge_sampled` says per phase whether no sample is above the mark. The kernel's memory counters are approximate, so a sample can be about 1 MB above it (seen at 20,000 rows); `total_kib` is then the sample, and `mem.sampled_over_hwm_kib` says by how much. After the load, the block of pool rows that only the build needed is released and leaves the baseline too. `mem.peak_*` subtract nothing. |
| `mem.library_end_anon_kib`, `mem.library_end_anon_trimmed_kib` | anonymous memory above the driver's share after the last operation and the drain, as it is and after `malloc_trim(0)`. glibc keeps freed memory resident, and some libraries trim by themselves while others do not. The driver trims twice for every library alike: before the adapter opens and before this final reading, never between checkpoints, so no library runs on a heap the driver trimmed mid-run. Checkpoint readings and peaks are untrimmed. An allocator other than glibc's (a JVM heap, jemalloc) is not reached. |
| `vectors_caller_must_keep_bytes_*` | for an adapter that borrows vectors: live rows times 4 bytes times the dimension. An application has to keep them in memory and on disk, beside `library_peak_*` and `size_*`. |
| `late_probe_*` | every probed row is searched for again `--late-probe-writes` writes later, unless it was updated or deleted by then (`late_probe_row_gone`); `late_probe_never_due` counts the rows whose time did not come. |
| checkpoint `idle_p50_us`, `idle_p99_us` | the first 100 scored queries, searched three times; all scored queries are searched for the recall. Maintenance starts no new call while a checkpoint is scored, and the driver first waits, at most `--max-quiet-wait-s` (60), for the call that is running to end (for an adapter with `background_work` also until the process is idle): `quiet_wait_s`, `quiet_wait_ended`. So these times are without background work for every library; false says they are not. The times inside the paced stream are beside maintenance; the stream's clock stands still during the wait, so up to that long of a call's work runs outside the stream (`quiet_wait_s` says how much at most). |
| `open_s`, `load_cpu_s` | the time of `bk_open`, which is not in `load_s`; the process CPU over the build, less the driver's sampler thread (it includes an adapter's flush). |
| `live_files` | allocated blocks of what the adapter keeps under its temporary folder (`TMPDIR`, one folder per run): `--work` decides where those files are (the driver sets `TMPDIR` to `<work>/<label>-<mix>-<n>-r<rep>.live`, so `--work` has to be on a disk); `end_bytes` after the stream and `peak_bytes_sampled`, the highest of samples every 200 ms. Both null with a `reason` when no file was seen: never 0. Files an adapter puts elsewhere are not seen. |
| `equal_recall_end` | search time at equal recall at the end of the stream, after the owed maintenance, and after the end's save. The effort is searched again by the same rule on the tuning queries, against their exact answers over the rows that are live then: `effort`, `recall`, `target_met`. Then three back-to-back times on the same queries, one right after the other: `used` (the effort of the run), `lo` and `hi` (the tried efforts on either side of the target), each with `effort`, `recall`, `p50_us`. `quiet_wait_s`, `quiet_wait_ended` say whether the library's own threads were at rest first. These searches run after the final `malloc_trim`, each timed pass after an untimed one. `p50_us_at_target` is interpolated linearly in recall between `lo` and `hi`; when no tried effort is below the target it is `hi`'s; null when the target was not reached. |
| `load_s`, `load_wall_s`, `load_flush_s` | `load_s` ends when every row is searchable. A flush of the adapter's own to disk inside `bk_build`, which it reports as `build_flush_ms` (Qdrant), is `load_flush_s` and is not in `load_s`; `load_wall_s` is the whole call; `load_flush_s` is null for an adapter that reports none. `open_s` is apart. The rows of a build are handed over 10,000 at a time (Qdrant, FAISS); RaBitQ-Library takes 100,000 and vsag a first call of 65,536 and then 16,384 (both are worse with 10,000, see their sections), DiskANN3 inserts them one by one from the block, and tiervec streams them into one bulk rebuild. |
| checkpoint `library`, `mem.library_end`, `mem.library_end_trimmed` | the library's own memory at that moment, `{anon_kib, file_kib, shmem_kib, total_kib}`: anonymous above the driver's share, its own mapped file pages (the pool's taken out), and shared memory. `library_end` after the last operation and the drain, `library_end_trimmed` the same after `malloc_trim(0)`: the figure for memory in normal use. Checkpoints are untrimmed. |
| `tune_truth_from_file` | the tuning queries' exact answers at the load come from `<truth file>.tune`, which `gen` writes beside the truth file (`gen --tune-only 1` adds it to a truth file that is there; key: pool path, size, dimension and a mark of its rows, a mark of the query file, first row, n, metric, tune query range, k, a version; a key that does not fit stops the run, so a moved pool needs the file removed or made again). Without the file the driver computes them from the pool file, 1,000 rows at a time, so it never holds a copy of the pool (nor for the answers at the end). `mem.driver_peak_before_open_kib` is the driver's peak resident size before the adapter opens. Beside the block of rows the driver's anonymous memory grows only by the stream's state, about 60 bytes a row. |
| `pool_pages` | the pool file is read with `pread` and never mapped, so its pages are not in the process's resident memory while the library is measured (`in_process_rss` false, `resident_kib_start` and `resident_kib_end` 0), and pages reclaimed or faulted by the page cache cannot move a library's figure. `used_bytes` are the rows the stream reads; `major_faults_run` are the whole process's, so they are the library's own (and its code's). The build is given one block of the driver's own memory with the initial rows (`mem.driver_load_block_kib`, n x 4 x dimension bytes, released after the load). An adapter that borrows vectors is given one block with all rows of the stream, kept to the end (`mem.driver_kept_rows_kib`; it is the memory `vectors_caller_must_keep_bytes_*` speaks of). Both are in the driver's baseline, not in the library's figure. |
| `cgroup_end` | the control group's own counters after the drain and the end's save, before the search of `equal_recall_end`: `memory_stat_bytes` (`anon`, `file`, `file_mapped`, `shmem`, `kernel`), `memory_peak_bytes`, `cpu_stat`. They count every process of the group (a kit's watcher too); null without cgroup v2. |
| `maintain.idle_polls`, `idle_poll_cpu_s`, `thread_cpu_s` | `bk_maintain` calls that had nothing to do, the calling thread's CPU in them, and the whole CPU of the maintenance thread (0 for an adapter without one). |

**The driver's reads are not the library's time.** A row of the pool that is not in the page cache costs a read from disk. The vector of an add or update (and the query of a search) is read before the call's timer starts, with `pread` into the driver's own buffer (for an adapter that borrows vectors, it is already in the driver's block). The latency from the due time still includes that wait; it is shown apart as `driver_read` in each class (`p50_us`, `p99_us`, `max_us`, `major_faults`), and its CPU is taken out of `cpu_s_per_1000_ops` (`cpu.driver_reads_s`). What a borrowing adapter (RaBitQ) reads from its pointers, in a search or a rebuild, is memory and stays in the library's time. Beside it each class holds `calls_over_2ms`, `call_major_faults`, `call_runq_wait_sum_us` and `call_runq_wait_max_us` (of the calling thread only, so an adapter's worker threads are not in them), and how many of the calls over 2 ms had a major fault or waited over 1 ms for a CPU.

**The write stream is long enough to clean up.** At least a quarter of the stored rows of an index that never cleans up are dead at its end (updates and deletes over loaded, added, and updated rows), at every size: about 0.94 n operations. With the earlier 0.6 n it was 18.7 percent, and a library that rebuilds at 20 percent never did. `gen` and `run` refuse a shorter `write` stream (`--min-dead-share 0` allows it). The aging stream renews the collection several times and needs no such rule.

**The stream's own searches** read the queries that are neither scored nor tuned on (by default rows 1,000 to 3,999), so no checkpoint asks a query the index has answered before. The operations of the stream are unchanged.

**The truth file says what it is for.** `gen` writes a header (version, n, ops, seed, mix, metric, dimension, the pool rows, the scored, tuning, and stream query ranges, and a mark of the pool and query files), and `run` and `beside` refuse a file whose header differs from what their own arguments give. So `gen` takes the same `--first-row`, `--scored-queries`, and the other range arguments as `run`. A file of the earlier form is refused. `aging-pool` takes `--first-row` too, as the first row of its source; the `run` of its derived file starts at row 0.

`bakeoff run` replays the stream of #723 (or the `aging` workload, below) against one adapter and writes one JSON line in the shape of the #723 result line (same keys where they mean the same: `arm`, `ops_done`, `achieved_ops_s`, `search`, `add`, `update`, `delete`, `checkpoints`, `violations_deleted_returned`, `probe_not_found`, `size_after_load`, `load_s`). What is the same as in #723, because the code is the same:

- the seeded stream (`Workload`: 50 percent adds, 30 updates, 20 deletes of the writes; mixes `read` and `write`), the initial rows (ids 1 to n over the first n rows of the pool file), and the exact answers (`gen`, cosine or L2) at the load and after each tenth of the stream: ten checkpoints, scored on 1,000 queries (the results of 2026-12 and before: 100);
- the pacing: 200 operations per second by default, each operation is due at `i / rate` seconds, its latency counts from that due time (a late operation counts its wait), untimed work (probes, checkpoints) moves the schedule, and a run that is more than 30 seconds behind is stopped;
- the limits: recall@10 at least 0.95 at every checkpoint, search p99 at most 100 ms, slowest operation at most 1 s, no stop (`meets_limits` in the result line);
- an update is `bk_update` if the adapter has one, else `bk_remove` plus `bk_add`; every 20th write is probed untimed (a new row must be found at once, and is probed again later); a search must never return an id that was deleted.

### Fairness rules, built in

1. **One vector file, read by the driver.** The initial rows are one contiguous block in the driver's memory, handed to `bk_build` without a further copy, and every add and update is given its row in the driver's memory. An adapter that says `borrows_vectors` may keep the pointers: its block holds every row and stays. The driver's share is reported as `mem.driver_before_open`.
2. **Memory of the process, split.** The sampler reads `/proc/self/status` every 20 ms (anonymous `RssAnon`, file-backed `RssFile`, total), and `VmHWM` gives each phase's peak (see the table above). The adapter's own account (`bk_stats`) is stored beside it and never used for scoring.
3. **Same threads, same CPUs.** `--threads` is the number of build threads given to every `bk_open`; `--cpus` pins the whole process to one CPU set before any adapter thread exists (threads inherit it); both are recorded in the result line (`threads`, `cpus_allowed`). An adapter may not change its threads' affinity. New runs name a whole core type (for example all fast cores) and limit the number of cores with a CPU quota; they do not name single cores. The quota covers the build threads and the driver's own thread (`--threads 3` with a quota of 4 cores). The kits that run three or four at a time are an exception: 2 threads with a quota of 2 cores, so background work and the measured searches compete for the quota. The screening runs up to 2026-12-23 were pinned to two or four chosen cores and finish that way, so that their rows stay comparable. A core number means another kind of core on another machine, and chosen cores stay reserved while a run does not use them.
4. **The search effort is chosen by the driver**, after the build, the same way for every adapter: the least value of the adapter's `effort_grid` whose recall@10 reaches the target (0.97) on **tuning queries** (by default the last 1,000 of the query file, never scored; the scored ones are queries 0 to 999). The target is above the limit of 0.95 on purpose, the same margin for every adapter: the choice is made once, after the load, and the data changes afterwards. At 100,000 vectors two libraries that were tuned to 0.95 on 100 queries then scored 0.93 to 0.947, so they failed by chance and not by ability. Between the first grid value that reaches the target and the value before it the driver then bisects the integers, down to a step of 2 percent of the effort (or 1), and takes the least effort tried that reaches the target (without a reachable target: the least near the best, as point 8 says). The recall it reached is `effort_tune_recall`, and every value tried, with `bisect` true for the ones between grid values, is in `sweep`. Options: `--effort <number>` runs a fixed value, `--effort auto` the library's own default (adapters with `effort_auto`).
5. **The same maintenance contract.** An adapter that needs consolidation says so (`maintain`), and says whether it may run beside searches and writes (`maintain_concurrent`). Then the driver runs `bk_maintain` on a second thread (as the `tvt` arm of #723 does); otherwise it calls it after each write, on the driver thread, and the time counts in that write's latency.
6. **Size on disk** is the blocks (`st_blocks * 512`) of the files under the path of `bk_save`, after the load and at the end (`size_after_load`, `size_end`; the files' lengths, which count holes and preallocation, are `size_after_load_apparent` and `size_end_apparent`). Where an adapter can tell, the part of it that is full-precision vectors is beside it (`size_after_load_full_vector_bytes`, `size_end_full_vector_bytes`).
7. **Bytes written** are `write_bytes` and `cancelled_write_bytes` of `/proc/self/io`, for the load (`load`), the save after it (`save`), the effort sweep (`tune`; `save_and_tune` is both), the stream with the drain (`stream`), and the last save (`save_end`), all under `disk_io`. The driver writes no file inside these windows.
8. **The effort says when it says little.** `effort_at_grid_top` and `target_met` are in the line, and the tables mark both. When the target was missed, the latencies are those of the least effort whose recall is within 0.002 of the best in the tuning (and at least 0.95 when the best is), not of the target recall (before the fair round: of the best itself). `--effort-grid "10,20,40"` gives every adapter the same grid.

## Build and run

```
# the driver (own workspace; use the cargo slot script of the laptop, or plain cargo)
cd research/752-core-bakeoff && cargo build --release            # target/release/bakeoff

# hnswlib: fetch at the pinned commit (not vendored), build
bash adapters/hnswlib/fetch.sh && make -C adapters/hnswlib        # adapters/hnswlib/build/libbk_hnswlib.so

# usearch 2.26.6: fetch at the pinned commit with its NumKong submodule (cmake from `uvx cmake` if missing), build
bash adapters/usearch/fetch.sh && make -C adapters/usearch         # adapters/usearch/build/libbk_usearch.so

# FAISS and OpenBLAS: fetch at the pinned commits, build both under ~/build-scratch/bakeoff-third/faiss-adapter (no root; needs g++, make, cmake or uvx), then the adapter
bash adapters/faiss/fetch.sh && bash adapters/faiss/build-deps.sh && make -C adapters/faiss   # adapters/faiss/build/libbk_faiss.so

# ScaNN: fetch the source, Bazel and Clang 19 (about 1.6 GB of downloads) into ~/build-scratch/bakeoff-third/scann (no root; needs gcc, git, curl, and a python3 with its headers, the system one or one from `uv python install`), then build
bash adapters/scann/fetch.sh && make -C adapters/scann           # adapters/scann/build/libbk_scann.so

# RaBitQ-Library: fetch at the pinned commit, build the library (cmake from `uvx cmake` if missing) and the adapter
bash adapters/rabitq/fetch.sh && make -C adapters/rabitq         # adapters/rabitq/build/libbk_rabitq.so

# tiervec's core: a cdylib over ../../rust
(cd adapters/tiervec && cargo build --release --locked) # adapters/tiervec/target/release/libbk_tiervec.so

# vsag and NGT: fetch at the pinned commit, build the library (uvx cmake if cmake is missing), build the adapter
bash adapters/vsag/fetch.sh && bash adapters/vsag/build-deps.sh && make -C adapters/vsag   # adapters/vsag/build/libbk_vsag.so
bash adapters/ngt/fetch.sh && bash adapters/ngt/build-deps.sh && make -C adapters/ngt      # adapters/ngt/build/libbk_ngt.so

# DiskANN3: cargo fetches the pinned commit (adapters/diskann3/PIN); no other tool is needed
(cd adapters/diskann3 && cargo build --release --locked) # adapters/diskann3/target/release/libbk_diskann3.so

# Qdrant's index (qdrant-edge 0.10.0) and Lance 15.0.0: cargo fetches the pinned crates (PIN holds the version and checksum)
(cd adapters/qdrant && cargo build --release --locked)  # adapters/qdrant/target/release/libbk_qdrant.so
cargo build --release --manifest-path adapters/lance/Cargo.toml   # adapters/lance/target/release/libbk_lance.so

bash adapters/check-cpu.sh target/release/bakeoff <lib.so>...   # tiervec, diskann3, qdrant, faiss, vsag, rabitq only: refuses one not built for x86-64-v3
./target/release/bakeoff caps         --adapter <lib.so>
./target/release/bakeoff conformance  --adapter <lib.so> --work <scratch dir>
./target/release/bakeoff gen          --pool <pool.bin> --queries <q.bin> --n 1000000 --mix write --metric cos --out truth.bin
./target/release/bakeoff run          --adapter <lib.so> --pool <pool.bin> --queries <q.bin> --truth truth.bin --n 1000000 \
                     --mix write --metric cos --threads 3 --cpus 0-3 --work <scratch dir> --out results.jsonl
```

`run` options: `--rate 200`, `--seed 1`, `--target 0.97` (the recall at which the effort is chosen; the limit that is judged stays 0.95), `--effort-grid 10,20,40` (instead of the adapter's own grid), `--params '{"M":16}'` (the adapter's own settings, see its capabilities and source), `--effort tune|auto|<n>`, `--label <name>` (the `arm` of the result line, for several settings of one library), `--rep`, `--tune-queries 1000`, `--first-tune-query` (default 5,000 less the tuning queries), `--scored-queries 1000`, `--first-scored-query 0`, `--first-row 0` (the pool row the run starts at), `--min-dead-share` (0.25 for `write`), `--late-probe-writes 5000`, `--max-drain-s 1800`, `--max-lag-s 30`, `--no-save`. Without `--ops` the `write` stream takes the fewest operations that reach the dead share. The pool file is a big-ann style file (u32 n, u32 d, then n times d float32): the 768-d Wikipedia Cohere prefix of tiervec#338. It must hold, from `--first-row` on, the rows to load plus the fresh rows of the stream (about 1.67 n at the default length of the `write` stream: 1.67 million rows for 1,000,000, so a file of 10,000,000 rows cannot carry n = 10,000,000).

`run_check.sh` runs `gen` and then `run` for each adapter and mix at 100,000 vectors and 20,000 operations. Its numbers show that the program works.

tiervec's adapter keeps the full-precision vectors on disk (mapped) with `--params '{"mappedDir": "<scratch dir>", ...}'` (humemai/tiervec#646); the header of [`adapters/tiervec/src/lib.rs`](adapters/tiervec/src/lib.rs) says what it does.

## The `aging` workload

The stream `write` renews about 27 percent of 1,000,000 rows in 600,000 operations. An index that only marks deleted rows can pass it and still get worse with age, because most of its rows were never touched. `--mix aging` is a second, smaller workload that renews the whole collection several times, so that a library that gets worse with age shows it within an hour. It does not replace `read` and `write`: those two streams are unchanged to the bit (`research/stream-common/tests/frozen_streams.rs` pins their operations, the exact answers and the bytes of a truth file to hashes taken before this workload existed), and the #723 harness keeps using them.

What it does, in plain words:

- **Constant size, oldest out.** 100,000 rows at the start and 100,000 live all the time (one more for the length of one operation). A write is an add of a new row, and at once the delete of the oldest live row: first in, first out, like a memory whose old facts expire. 10 percent of the writes are instead updates of a random live row to a *nearby* vector (its old vector moved 10 to 30 percent towards a fresh one, deterministic from the seed), as when a text is edited and embedded again. The mean cosine between an old and a new vector is printed by `aging-pool`.
- **Mix.** 80 percent writes and 20 percent searches of the operations (an add and its delete are two operations). With 100,000 rows and 810,000 operations that is about three renewals of the collection (the number of deletes divided by `n` is in the result line as `aging.renewals`), at 300 operations per second 45 minutes.
- **New rows arrive in blocks, and the blocks drift.** The order of the Wikipedia Cohere pool file is clustered only at the scale of an article (tens of rows); over thousands of rows it is as mixed as a random order, and the data at the end looks like the data at the start (see "Is the pool file clustered?" below). So `aging-pool` writes a derived pool file: k-means (cosine) with about one cluster per 4,000 rows, the clusters sorted along the first principal axis of their centres so that one block follows a similar block, the rows of a block in file order. The load is the first 100,000 rows of that order, the added rows follow, so the data at the end differs from the data at the start. The updated vectors are in the same file, after the rows. The stream itself is only ids and row numbers, so the driver and the exact answers read vectors the way they do for the other mixes, and a library that borrows vectors from the file can keep the pointers of the updated ones too.
- **One burst.** After half of the operations, the oldest 10 percent of the rows (10,000) are deleted back to back, not paced. The writes that follow refill the collection to 100,000 without deletes. The burst deletes are left out of the slowest-operation limit and of the delete latency record; their total time and their p50, p99 and maximum are reported in `aging.burst`. The schedule goes on from the time the burst took.
- **Checkpoints.** The ten along the stream as for the other mixes, one directly after the burst, and one a minute later (18,000 operations at 300 per second; `--settle-ops` at `gen` sets it, and the truth file records it). 1,000 queries are scored at each checkpoint, as for the other mixes.
- **The limits are the same:** recall@10 at least 0.95 at every checkpoint, search p99 at most 100 ms, slowest operation at most 1 s, no deleted row returned, a new row found at once. The lowest recall includes the checkpoint after the burst.
- **What is added to the result line,** under `aging`: the aging verdict (below), recall at the start (the load) and at the end (the tenth checkpoint), the lowest recall and where it was, the recall after the burst and a minute later, the slope of the recall over the renewals (least squares over the load and the ten tenths, recall per renewal; negative means the recall falls with age; **a secondary figure: it mixes age with the difficulty of the data**, because the later blocks of rows may be easier or harder for the queries), the burst, and `growth`: anonymous memory at the start, at the last checkpoint and after maintenance has stopped (named separately, so that nobody compares unlike states), size on disk after the load and at the end with their ratios, and the peak memory of the load and of the stream. The collection has the same number of rows at the start and at the end, so memory or size that grows is age. Every checkpoint also carries its current memory and the adapter's own stats. `summarize.py` prints a second table for these lines.
- **The verdict: aged against fresh.** After the last operation the driver builds one fresh index through the same adapter over exactly the live rows, searches it and the aged index alternately (two rounds) at the same effort with the same scored queries, and reports `aging.fresh_recall`, `aging.aged_minus_fresh` (negative: the aged index is worse than a fresh one on the same rows, which is what age does) and the mean search time of each (`aging.fresh_control`). That difference does not depend on how hard the data is. It is one fresh build, not one per checkpoint; it is outside every limit and its memory is not in `peak_stream`.
- **Probes.** Every 20th write is probed (the new row must be found by its own vector). A probe that fails is searched once more, untimed, at the highest effort of the adapter's grid, and the result line counts both (`probe_not_found`, `probe_not_found_but_found_at_top_effort`). In the 100,000-row checks hnswlib missed 5 of 5,671 probes in each of two runs, and none of the 5 was found at its highest effort (1000): the rows are lost to the graph (unreachable), not merely hard to reach. tiervec missed none.
- The default rate is 300 operations per second (200 for the other mixes). `capacity_hint`, for every mix, is the most rows that the stream has live at one time (the load included) and 5 percent for slots that wait to be reclaimed (`CAPACITY_MARGIN`, the same for every library); the result line has both (`capacity_hint`, `peak_live_rows`), and `dead_rows_at_stream_end` and `dead_rows_after_drain` where the adapter's `bk_stats` says `dead_rows`.

```
# the derived pool file (once, about a minute), then the exact answers (13 checkpoints of 1,000 queries, a few minutes), then the run
./target/release/bakeoff aging-pool --pool <pool.bin> --out aging-pool.bin --n 100000 --ops 810000
./target/release/bakeoff gen --pool aging-pool.bin --queries <q.bin> --n 100000 --ops 810000 --mix aging --metric cos --out truth-aging.bin
./target/release/bakeoff run --adapter <lib.so> --pool aging-pool.bin --queries <q.bin> --truth truth-aging.bin --n 100000 --ops 810000 \
                     --mix aging --metric cos --threads 3 --cpus 0-3 --work <scratch dir> --out results.jsonl
```

The aging runs of the fair round's picked settings are the kit [`fair-752-aging-20261224c`](kits/fair-752-aging-20261224c/README.txt). They run on efficiency cores (the kit's README still says performance cores), so their latencies are compared with each other only, and a repeat uses the same kind. The write mix at 100,000 rows on a second embedding model's vectors is the kit [`fair-752-data2-20261224b`](kits/fair-752-data2-20261224b/README.txt).

`run_check.sh` with `MIXES=aging` does the three steps at 10,000 rows and 40,000 operations (about two and a half minutes per adapter; `AGING_N`, `AGING_OPS` and `AGING_SETTLE_OPS` change the size).

### New rows from deleted rows (`--reuse-after`)

A long stream over a large collection needs more new vectors than the source file may hold. `--reuse-after OPS` (given to `aging-pool` and `gen`; `run` reads it from the truth file; off by default) lets a new row take the vector of a row that was deleted earlier.

- **Only the source of the new rows differs.** The operations, their order, the ids, and the number of rows replaced are those of the same seed without the option.
- **The distance.** A deleted row comes back only after at least `OPS` operations, the longest deleted first. Use `n/10`: 100,000 at 1,000,000 rows and 1,000,000 at 10,000,000. By then the collection has deleted about 3.8 percent of its rows after it, so a returning vector does not arrive right behind its own delete. `n/10` also fits the 10,000,000-row file: its 600,000 rows beyond the load cover the fresh rows taken until the first one returns.
- **A new id, and never two live copies.** A returning vector gets an id that was never used, and it comes back only after its row was deleted.
- **Until a row is old enough**, a new row is a fresh pool row, as without the option. An update moves its row towards the next fresh row until the first return, and towards the row that returned last after it, without using that row up.
- **Exact answers** are computed for the reused stream itself. The pool file is its own: it starts with the same rows as the file without the option, and its updated vectors differ. `gen` and `run` refuse the other file.
- **What the result line says**, under `aging`: `new_rows_source` (`fresh` or `reused`), `reuse_after_ops`, `rows_returned`, and `shortest_delete_to_return_ops`.

The new rows of a reused stream are old ones, so they do not drift away from the load as fresh ones do. Whether that changes a result is checked by running the same stream both ways at 1,000,000 rows.

### A collection that does not fit twice (`--exact-threads`, `--live-rows-dir`)

Both are off by default.

- `--exact-threads N` (`gen` and `run`): the exact answers are computed from the pool file in blocks, on `N` threads, without a copy of all rows in memory. The answers are the same as without it. Runs on one host share the file through the page cache.
- `--live-rows-dir DIR` (`run`): the fresh index at the end of an aging run is built from one mapped file of the live rows in `DIR`, instead of a copy in memory. Runs of the same stream share the file. The driver does not remove it: delete it after the last run that uses it. A failure to write it is recorded in the result line (`fresh_control.error`) and the run is still written.
- **Timing of an insert.** No library is charged for a read of the pool file: the driver has the vector of each call in memory (read with `pread`) before it starts the timer.
- `--load-block ROWS` (`run`): the initial rows are read that many at a time through `bk_build_from` (tiervec, DiskANN3, Qdrant, FAISS), so that the driver holds one block and not all of them (30.7 GB at 10,000,000 rows of 768 numbers; 3.1 GB with a block of 1,000,000). The adapter is given the same rows in the same order, and reads its training sample by row number from all of them, so a block changes no input of a build: DiskANN3 adds one block's rows on its threads and then the next (its multi-threaded graph differs from run to run either way), tiervec builds from one stream of records, Qdrant and FAISS get the same batches of 10,000 (a block below 10,000 makes the batches smaller). The driver's own reads of the pool inside the build are taken out of `load_s` and `load_cpu_s` and reported as `load_driver_read_s`, `load_driver_read_cpu_s`, and `load_driver_read_bytes` (`load_wall_s` still has them; so do the load's disk figures when the pool was not in the page cache). RaBitQ-Library borrows its vectors and vsag has no `bk_build_from`: the flag is refused for them.

### Is the pool file clustered?

A check of the first 200,000 rows of `wikipedia_base_prefix1M.bin`, by [`check_pool_order.py`](check_pool_order.py): the mean cosine between row `i` and row `i + 1` is 0.84, against 0.69 for two random rows; at a distance of 100 rows it is 0.70, at 1,000 rows 0.69 (no better than random). Ten windows of 10,000 rows spread over the whole file have mean vectors with cosine 0.998 to 0.999 to the first window. The file is clustered by article, in runs of tens of rows, and does not drift. Does the derived order drift? `check_pool_order.py` part 2, on the 100,000-row aging pool (50,000 rows of the load; 1,000 sampled rows each; the best cosine of a row to those 50,000 rows):

| Order | Rest of the load (other half) | The last 100,000 rows the stream adds |
| --- | ---: | ---: |
| original file order | 0.849 | 0.845 |
| derived order | 0.830 | 0.807 |

The original order has no drift (0.004 apart). The derived order drifts, but modestly: the added rows at the end are 0.023 less like the load than the load is to itself, and the load itself is less self-similar (0.830) than the file order (0.849), probably because the load now sits in a few blocks. It is a real but not a large change of topic over the stream; the aged-against-fresh difference does not depend on it.

Plain file order would give an arrival of tiny blocks with no change of topic over time, which is the uniform case that hides trouble for partition-based indexes, so the derived order is used.

## Searches beside writes (`beside`)

`run` does everything on one thread, so a library whose search waits for a write looks like one whose search does not. `bakeoff beside` takes the same stream and gives its searches and its writes to two threads, each with its own schedule ([#800](https://github.com/humemai/tiervec/issues/800)). It reads the truth file that `run` reads (same `--n`, `--ops`, `--mix`, `--seed`, `--metric`), and picks the effort the same way.

```bash
./target/release/bakeoff beside --adapter <lib.so> --pool <pool.bin> --queries <queries.bin> --truth <truth.bin> \
  --n 100000 --ops 20000 --mix write --min-dead-share 0 --metric cos --work <scratch dir> --out results.jsonl
```

Each of the ten checkpoint blocks has three phases on the same index:

| Phase | Searches | Writes |
| --- | --- | --- |
| `quiet` | the list of the block | none |
| `beside` | the same list | half of the block's writes |
| `alone` | none | the other half |

A `beside` sample counts when it was due while the other thread was still at work, also when its call started only after that: a search that queued up behind writes is what the test is after. A sample due later goes to `search_beside_tail` or `write_beside_tail`, which no ratio reads. `overlap` is the share of each side whose call started while the other thread was at work. A low share says that the side fell behind its schedule and ran much of its work on its own, so read a ratio with its overlap. A `quiet` or `beside` phase searches about half of the block's searches of the stream (as many as fit into the time of the writes that run in it). For an adapter that runs without the lock, the writer's own probe searches (every 20th write, about 9 a second at the default rates) run beside the measured searches. A run that passes the lag limit records that operation in `aborted_at_op`, keeps the phases of the block it was cut in, and counts only applied writes in `live_end`. Odd blocks run `quiet`, `beside`, `alone`, and even blocks run them backwards, so that growth does not look like contention. Recall is scored after each block, with nothing running. The rates are the shares of `--rate 200` in the mix (`write`: 22.2 searches and 177.8 writes a second), or `--search-rate` and `--write-rate`. Latency counts from the due time, and the work time (`work_*`, without the wait for the lock) is reported beside it. Background maintenance runs as in `run`, so a `quiet` phase can still share the machine with a merge that earlier writes started.

**Who may overlap.** An adapter that says `search_beside_write` in its capabilities is called from both threads at once. For the others the driver holds one reader-writer lock around the calls, and the wait is in the latency. An adapter claims it only with a line of the library that says so:

| Adapter | Claims it | The line |
| --- | --- | --- |
| tiervec | yes | `rust/src/tiered.rs`: "A search takes no lock and never waits for a writer" |
| DiskANN3 | yes | `diskann-inmem/src/epoch.rs`: "read-heavy algorithms with a moderate level of concurrent writes", "Many threads can use this interface concurrently" |
| vsag | yes | `hgraph_build.cpp` sets `SUPPORT_ADD_SEARCH_DELETE_CONCURRENT` on HGraph |
| Qdrant | yes (from code, no sentence of documentation) | `qdrant-edge` `edge_shard/update.rs` writes under the shared side of the segment lock, which searches take; `segment_holder/locked.rs` keeps the update lock outside it "to allow read access to segments" |
| hnswlib | no | README: `add_items` is "Thread-safe with other `add_items` calls, but not with `knn_query`" |
| FAISS | no | wiki: functions that change the index "need to implement mutual exclusion" |
| all other adapters | no | not looked at; the default |

**What the line holds.** `search_quiet` and `search_beside` (latency records as in `run`), `write_alone` and `write_beside` (all writes, and each kind), `ratio` (p50, p99, and max from the due time: beside over quiet for searches, beside over alone for writes), `overlap` with `search_beside_tail` and `write_beside_tail`, the phases of every block, `lock`, `violations_deleted_returned` (an id whose delete had returned before the search started, an id that no write had started, or a repeat), and `probe_not_found` (every 20th write is searched for as soon as it returns). `meets_limits` uses recall, the search p99 beside writes, and the slowest operation. A broken adapter that fails only beside writes is in [`tests/broken_adapter.c`](tests/broken_adapter.c); `cargo test` checks that `conformance` and `beside` catch it (it needs a C compiler).

## Search with a filter (`filtered`)

A memory belongs to somebody, so a search asks for the nearest rows of one user. `bakeoff filtered` runs the stream of `run` with every row owned by one user and every search limited to one user ([#800](https://github.com/humemai/tiervec/issues/800)). It needs a truth file of its own, made by `gen --layout`; the stream and the files of `run` do not change.

```bash
./target/release/bakeoff gen --layout topic --pool <pool.bin> --queries <queries.bin> --n 100000 --ops 20000 --mix write --metric cos \
  --out truth-topic.bin
./target/release/bakeoff filtered --layout topic --adapter <lib.so> --pool <pool.bin> --queries <queries.bin> --truth truth-topic.bin \
  --n 100000 --ops 20000 --mix write --min-dead-share 0 --metric cos --work <scratch dir> --out results.jsonl
```

**Users.** By share of all ids of the stream: ten users of 0.1 percent, five of 1 percent, two of 10 percent, and one of 50 percent. The rest belongs to nobody who is asked for. The searches take the four sizes in turn. A row keeps its owner through updates.

**Layouts.** `random`: a user's rows are drawn at random. `topic`: the ids are ordered by the k-means blocks of the aging pool (over the vector each id was added with), and a user is one contiguous run, so its rows lie close together. An update moves a row to an unrelated vector and keeps its owner, so the topics wear off during the stream.

**The filter.** An adapter that exports `bk_build_tagged`, `bk_add_tagged` and `bk_search_filtered` (`include/bakeoff.h`) is asked with its library's own filter:

| Adapter | Filter |
| --- | --- |
| hnswlib | `BaseFilterFunctor` in `searchKnn` |
| FAISS | `IDSelector` in the search parameters (HNSW: together with the dead rows) |
| DiskANN3 | `Read::filtered` with a predicate, then `inline_filtered` with the adaptive beam (100 samples, at most 16 times L) |
| Qdrant | payload filter on an integer payload index, made before the first row |
| vsag | its `Filter` class in `KnnSearch`, with the share of rows that pass, and `skip_ratio` 0 (with vsag's default 0.2 the conformance test, where a row just written has to be found by its user, failed under L2 in 7 to 20 of 20 runs; with 0 in none) |
| tiervec | `SearchParams::filter` with an `IdFilter` that knows how many ids pass |

For any other adapter, and with `--filter post`, the driver asks `bk_search` for twice as many rows as hold ten of the user's on average (40 at 50 percent, 200 at 10, 2,000 at 1, 20,000 at 0.1; never more than there are) and drops the other users' rows. The result line says which (`filter`).

**Effort.** One per size, by the rule of `run`: the least value of the grid (the adapter's own, then those of 1024, 1536, 2048, 3072, 4096, 6144, 8192, 12288, and 16384 that lie above it) whose recall@10 on the tuning queries, asked as users of that size, reaches `--target` (0.97). When none does, the least one within 0.002 of the best recall (and at least 0.95 when the best is), marked `target_met: false`.

FAISS HNSW can need a very wide search for a small user. In a small check (10,000 rows), recall@10 for the 0.1 percent users was 0.86 to 0.87 on the loaded index at `efSearch` 2048, the end of its own grid; a direct FAISS program without the adapter, on the same rows and filter, returned the same ids for all 100 queries there and reached 1.000 at `efSearch` 10,000. With the wider grid the driver picked 4096 or 8192 for that size, at a recall@10 of 0.96 or more.

**What the line holds.** Per size: the effort, the search latency beside the stream, the lowest recall@10 over the eleven checkpoints (hits over the size of the exact answer, so a user with fewer than ten rows can reach 1), and `returned_fewer_than_ten` of the searches whose user had ten rows or more. For the run: rows of another user or deleted rows that came back (both must be 0, else `meets_limits` is false), and `probe_not_found` (every 20th write of a user's row is searched for by that user). `summarize.py` prints one row per size, and no row of a run with such a row or a failed `bk_maintain` says that it meets the limits. `cargo test` checks that a broken adapter which returns another user's row is caught.

## The conformance test

`bakeoff conformance --adapter <lib.so> --work <dir>` runs nine tests (`--only <text>` picks by name; the counts of 14 in the adapter sections below are from the seven tests that existed when they were run, without "searches beside writes" and "filtered search"), for cosine and for L2 where the adapter supports them, on small synthetic data (32-d vectors of unequal length, 2,000 rows, no data file needed). **An adapter must pass all of them before it is measured.** Each test prints `RUN` first, so a crash shows where.

| Test | What it checks |
| --- | --- |
| results against exact search | recall@10 at least 0.95 at the highest effort of the grid; ascending distances; no id twice; a stored vector finds itself first; fewer than k rows only if fewer exist |
| removed ids are never returned | after removing a quarter of the rows, at the lowest and the highest effort, before and after maintenance, also when the removed row's own vector is the query; remove of a removed id is `BK_E_NOT_FOUND`; a removed id can be added again |
| a new row is found right after its add | 40 adds, each found as the nearest row at once |
| an updated row is found by its new vector and not by its old one | `bk_update` (or `BK_E_UNSUPPORTED` and then remove plus add); unknown id is `BK_E_NOT_FOUND` |
| save and load | the loaded index answers like the saved one; removed ids stay removed; live ids stay live (`BK_E_EXISTS`); it takes writes; a second save to the same path and a load of a missing path are errors |
| errors instead of crashes on wrong input | NaN, infinity, zero vector under cosine, `k = 0`, NaN effort, NULL pointers and NULL handles, dim 0, unknown metric, broken JSON, duplicate id, build on a non-empty index, a too small stats buffer; the handle works afterwards |
| two instances at once | two handles on two threads with different rows, neither sees the other's ids, closing one leaves the other working |
| filtered search | for adapters with the optional symbols: only the asked owner's live rows come back, also a three-row owner is found; removed rows stay away, updates keep the owner, an id added again has its new owner, and unfiltered searches see every row |
| searches beside writes | one thread adds and removes while another searches, under the driver lock unless the adapter claims `search_beside_write`: a row is found by a search that starts after its add returned, and no search that starts after a delete returned brings the row back |

The test is only as good as its power to fail: mutants of the hnswlib adapter (a `bk_remove` that does not remove, a `bk_update` that does not update) fail it, as they must.

## How to add an adapter

1. Read [`include/bakeoff.h`](include/bakeoff.h): ownership, error codes, what a search may return for removed ids, which thread calls what. Export every function in it with C linkage. No exception, panic or signal may cross the boundary.
2. Write `bk_capabilities()`: a static JSON text with every key the header lists. The driver refuses an adapter whose capabilities are incomplete. Say what the library really does: `native_delete`, `native_update`, `vectors` (ram, disk, mapped), `code_widths` (bits per component that the search walks on), `maintain` and `maintain_concurrent`, `persist`.
3. Pick the **effort**: the one number that trades speed for recall (`ef`, `nprobe`, `search_L`, `num_candidates`). Give an ascending `effort_grid` that reaches recall 0.97 on 768-d Cohere vectors at 1,000,000 rows; the driver takes the least value that does. A library with two knobs maps one number onto both and says how in `effort_name`.
4. Map the metric. The vectors of the stream are not unit length, so an adapter for cosine normalizes itself when the library has no cosine. Distances are "smaller is closer", ascending.
5. Deletes. If the library deletes natively, call it. If it does not, keep a deleted set in the adapter and filter it from every result (the rule is: never return a removed id). An adapter of a library that does delete natively adds no filter of its own: a removed id that the library returns has to reach the driver, which counts it; say `native_delete: false` and describe it in `delete_note`. If the library needs a rebuild or a compaction to reclaim space, do that in `bk_maintain`, so its cost is visible and counted.
6. Pin the library by commit, record its license, do not copy its source into this repository: a `fetch.sh` that clones at the commit in a `PIN` file, as `adapters/hnswlib` does, and a build step that checks the commit.
7. `bakeoff conformance` until it passes (every line `PASS`). Then `run_check.sh` with the new adapter at 100,000 vectors, and read `meets_limits`, `violations_deleted_returned` (must be 0) and `probe_not_found` in the result line.
8. Add a row to the table below and a short description of the adapter's choices (as the header of `adapters/hnswlib/adapter.cpp` does).

### What a JVM adapter does (Lucene and JVector are built)

The shared C half is [`adapters/jvm-bridge`](adapters/jvm-bridge) (its README has the contract of the Java shim); the Lucene shim is [`adapters/lucene`](adapters/lucene). The description below is the original plan, which the bridge follows except where the Lucene section says otherwise.

Both are Java libraries and sit behind the same C interface by starting a JVM inside the process:

- The adapter is a small C (or Rust) shared library that exports the `bk_*` functions. On the first `bk_open` it `dlopen`s `libjvm.so` (`$JAVA_HOME/lib/server`), and starts **one JVM per process** with `JNI_CreateJavaVM` (a JVM cannot be created again after it was destroyed, so the JVM is a process-wide singleton guarded by a mutex; two handles are two index objects in the one JVM). The options come from the environment or `params` and are fixed for a run: `-Xms` equal to `-Xmx`, one named garbage collector, `-XX:ActiveProcessorCount` equal to `--threads`; they are written into `bk_stats` so that a result line says which JVM it ran on.
- A Java shim class (`BkAdapter`, built with the pinned library jars on the class path) has one static method per `bk_*` call and a table that maps a `long` handle to the Lucene `IndexWriter` and searcher, or to the JVector `GraphIndexBuilder` and `OnHeapGraphIndex`. The C functions attach the calling thread once (`AttachCurrentThread`, cached per thread) and call the shim with `CallStaticIntMethod`; every Java exception is caught at the boundary (`ExceptionCheck`, `ExceptionDescribe`, clear) and becomes `BK_E_INTERNAL` with the message in `bk_last_error`.
- Vectors are passed without a copy: the pointers into the driver's block of rows are wrapped with `NewDirectByteBuffer` (Lucene reads vectors through `MemorySegment` or `ByteBuffer` views of the same file). Queries and results go through reusable direct buffers.
- Lucene needs a refresh before a search sees new rows; the adapter takes a near-real-time reader after each write (or on the first search after a write), and that cost is part of the measurement. A delete is a delete by id term plus the live-docs bit; the space comes back at a segment merge, which is `bk_maintain` (the shim runs the merge scheduler's work on the maintenance thread). JVector marks nodes deleted and `cleanup()` removes them, also in `bk_maintain`.
- The JIT needs warm-up: the driver's effort sweep and checkpoint 0 run many searches before the stream starts. `bk_stats` reports heap used and GC time, so the memory table can separate the Java heap (anonymous) from mapped index files (file-backed).
- Java 22 or newer could replace JNI by the foreign function interface in the same shim; JNI works on every JDK and is the first choice.

## The DiskANN3 adapter (`adapters/diskann3`)

It drives `diskann_inmem::Index<_, u64>` (the library's own in-memory provider, no provider of ours) at the commit in `adapters/diskann3/PIN`, fetched by cargo and never copied. Written in the header of `src/lib.rs`: delete is the library's in-place two-hop repair, the slot comes back after `Index::try_reclaim` (`bk_maintain`, safe beside searches and writes), there is no public sweep for the dangling edges, no update and no save (`persist: false`), and the capacity is fixed when the index is made (`capacity` in `params`, else the driver's `capacity_hint`).

| Setting | `params` | Why | Source |
| --- | --- | --- | --- |
| float32 graph | `{"repr":"full","R":64,"L_build":100,"alpha":1.2}` | the library's own default form; `L_build` and `alpha` are the values of its streaming example, `R` 64 is a degree for 768 dimensions | `diskann-benchmark/example/inmem2-stream.json` in the pinned commit |
| scalar 8 bit, float16 rerank | `{"repr":"scalar","bits":8,"rerank":"f16"}` | its scalar quantizer (trained once on `train_rows` rows spread evenly over the build rows, default 25,000: with 100,000 the adapter's own copy of them set the peak memory of a 100,000-row load, 448 MB anonymous against 152 MB at the end; 25,000 gives 223 MB and the same recall within 0.002, laptop 2026-12-24 (measured for scalar 8 bit; the same sample gives the start point of every repr and trains spherical and product)), candidates ranked with a float16 copy in RAM | `diskann-inmem/src/repr/quantized/mod.rs` (`Rerank`), `integration/index/factory.rs` (`create_scalar`) |
| spherical 4 bit, float16 rerank | `{"repr":"spherical","bits":4,"rerank":"f16"}` | random Hadamard rotation, no data-dependent codebook, so nothing goes stale under updates | `integration/index/factory.rs` (`create_spherical`) |

`repr` also takes `product` (`pq_chunks`, k-means trained once; a codebook can go stale under updates) and `scalar`/`spherical` with `"rerank":"none"` (ranked by code distance). Without `capacity` the adapter takes the driver's `capacity_hint`, the most live rows of the stream and 5 percent (about 1.31 times n for the default `write` stream, an estimate: `peak_live_rows` in the result line says it); it returns `BK_E_FULL` when the slots are used up, and unused slots are memory it pays for. Memory is about the capacity times the row size (100,000-row check, anonymous memory per slot: float32 3.5 kB, scalar 8 bit plus float16 2.8 kB, spherical 4 bit plus float16 2.4 kB), so roughly 4.6, 3.7 and 3.1 GB at 1,000,000 rows, plus the driver's mapped pool.

Slots and memory: `capacity` is allocated in full at the start, so it should be the highest number of live rows of the stream (the aging stream holds one row more than `n` for the length of a write) plus a margin for removed rows that wait for the epoch. An add that finds no free slot while fewer rows are live than the capacity calls `try_reclaim` and tries again for about 200 ms (counted in `slot_waits`), and returns `BK_E_FULL` when the index is full. `bk_stats` gives `dead_rows` (removed rows whose slots are not yet free; an upper bound, because an add that drains the library's queue itself is not counted). The adapter calls `malloc_trim(0)` once after `bk_build`.

The check at 100,000 vectors only shows that the adapter works under the stream; it says nothing about the library at 1,000,000. One run of each, write mix, the laptop busy (load average 15 to 20), 20,000 operations, `--cpus 0-3`, 3 threads:

| Setting | Effort chosen | Recall min | Deleted ids returned | Probes not found | Meets limits | Note |
| --- | ---: | ---: | ---: | ---: | --- | --- |
| float32, the effort rule of that day (0.95 on 100 tuning queries; both mixes) | 24 | 0.934 (write), 0.929 (read) | 0 | 0 | no | the tuning queries gave 0.96, the scored ones 0.93: the rule took the first value above the target and the scored recall stays flat at 0.93 to 0.95 over the stream |
| float32, `--effort 48` | 48 | 0.976 | 0 | 0 | yes | |
| scalar 8 bit, float16 rerank | 24 | 0.931 | 0 | 0 | no | same tuning gap |
| scalar 8 bit, no rerank | 256 | 0.902 | 0 | 0 | no | code distances alone do not reach 0.95 |
| spherical 4 bit, float16 rerank | 24 | 0.934 | 0 | 0 | no | adds take 8 ms at p50 against 1.4 ms for float32, the stream fell 21 s behind (164 of 200 operations per second), load 215 s against 31 s |
| product 96 x 8 bit, float16 rerank | 48 | 0.942 | 0 | 0 | no | load 228 s (k-means, one thread) |

`bakeoff conformance` passes 14 of 14 for the default `params` (float32); `cargo test` in the adapter runs the other representations through the same C functions (self-search, removed ids never returned after maintenance, a new row found at once, both metrics).

## The SVS adapter (`adapters/svs`)

Intel's Scalable Vector Search (SVS, C++20, header-only, Apache-2.0), release v0.5.1 at the commit in `adapters/svs/PIN`, fetched by `fetch.sh` with its five dependencies (each at a pinned commit; nothing is vendored). The build does not use cmake: `make` compiles one adapter file plus the library's two explicit-instantiation kernel objects (AVX2 and AVX-512; the library picks one at run time, so both must be linked). The host of the 1,000,000-vector runs (EX63, Core Ultra 7 265: 8 performance cores 0-7, 12 efficiency cores, AVX2, AVX-VNNI, no AVX-512) uses the AVX2 kernels. The SVS open int8 path converts to float, so AVX-VNNI is not used.

The adapter drives `DynamicVamana`: adds and deletes are native, a delete marks the slot `Deleted` (never returned), `consolidate` unlinks deleted nodes and frees their slots, and an add reuses a free slot. `bk_maintain` runs `consolidate` once the pending deletes reach `consolidate_at` of the live rows (default 0.02) and returns `did_work = 0` when nothing is left, so the fresh-index control of the `aging` workload ends. There is no in-place update (`native_update` false: the driver removes and adds). The library pads a short result with the last id repeated; the adapter drops the repeats.

Two builds of one source file, because the library has two index types:

| Library file | Index | `maintain_concurrent` | Forms in `params` `repr` |
| --- | --- | --- | --- |
| `libbk_svs.so` | `ConcurrentDynamicVamana` | true | `full` (float32), `f16` |
| `libbk_svs_plain.so` | `DynamicVamana` (one writer) | false | `full`, `f16`, `sq8` (open scalar quantization, 8 bit, one global scale) |

In the concurrent index search, add, delete and `consolidate` may run together (the library says so in its concurrent README); `compact` takes everything exclusive and is off by default (`compact_at` 0), because `reuse_empty` refills freed slots. The plain index is not safe for that, so its `consolidate` runs inline on the driver's thread and stalls the stream for seconds (the table). Scalar quantization is offered only with the plain index: the concurrent graph build with a scalar dataset did not compile on the library's main branch (commit 9448849a, `concurrent/vamana_build.h`: no `compare` for the compressed distance adaptor), and I did not pursue it on v0.5.1. v0.5.1 is the pin because it is the release and main did not build for this.

| Setting | `params` | Why | Source |
| --- | --- | --- | --- |
| float32, concurrent (run this first) | `{"repr":"full","R":64,"L_build":200}` | the library's default form and window; `R` 64 is the degree its own dynamic test uses; `alpha` is left to the library (1.2 for L2, 0.95 for inner product, which cosine becomes) | `bindings/python/tests/test_dynamic_vamana.py`, `include/svs/lib/preprocessor.h` |
| float16, concurrent | `{"repr":"f16","R":64,"L_build":200}` | half the memory, same graph code | same |
| scalar 8 bit, plain | `{"repr":"sq8","R":64,"L_build":200}` | the only open compressed form; fails the stall limit because of the inline consolidate | `include/svs/extensions/vamana/scalar.h` |

`consolidate_at` (default 0.02) and `compact_at` (default 0) are the other two parameters. Cosine is done by the adapter: unit vectors, inner product, distance `1 - ip`.

LVQ and LeanVec exist in current releases only in Intel's binary-only library, so they are not a candidate and were not compared.

Memory at 1,000,000 vectors, 768 dimensions, R 64 (estimates from the 100,000-row stats, not measurements): graph about 260 bytes per row (0.26 GB), data float32 3.07 GB, float16 1.54 GB, scalar 8 bit 0.77 GB; pending deletes add 2 to 4 percent, and the data and graph live in 1 GiB blocks, so add up to 1 GiB per part.

Build on EX63 (Ubuntu, no root; needs g++ with C++20, git and curl; build on the host that runs it, the kernels use `-march=native`): `bash adapters/svs/fetch.sh && make -C adapters/svs -j2`.

The check at 100,000 vectors only shows that the adapter works under the stream; it says nothing about the library at 1,000,000. One run of each, 20,000 operations, `--cpus 0-3`, 3 threads, on the laptop while other agents' jobs ran (load average 4 to 10 at the start of each run), so the machine adds some stalls to the tails. The effort rule chose the least window with tune recall at least 0.95 on 100 queries.

| Setting | Mix | Effort chosen | Recall min | Search p99 with wait (ms) | Slowest op with its wait (ms) | Deleted ids returned | Probes not found | Meets limits | Load (s) | Consolidations (s) | Peak anonymous memory (MB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: | ---: | ---: |
| float32, concurrent index | write | 40 | 0.971 | 41.9 | 91 | 0 | 0 | yes | 161 | 4 (67) | 1542 |
| float32, concurrent index | read | 40 | 0.975 | 10.6 | 51 | 0 | 0 | yes | 186 | 0 (0) | 1541 |
| float32, plain index | write | 40 | 0.973 | 5337.2 | 5840 | 0 | 0 | no | 138 | 4 (21) | 1162 |
| scalar 8 bit, plain index | write | 500 | 0.944 | 3989.0 | 4163 | 0 | 0 | no | 63 | 4 (15) | 1235 |
| float16, concurrent index | write | 40 | 0.970 | 2.7 | 21 | 0 | 0 | yes | 95 | 4 (44) | 1394 |

What the lines show, and what is still open:

- The concurrent index (float32 and float16) met the limits in the write mix, and float32 also in the read mix, with consolidation on the maintenance thread (4 consolidations, 44 to 67 s of one thread in total at 100,000 rows). Consolidate cost follows the number of deleted nodes, so at 1,000,000 rows the same rule consolidates 20,000 nodes at a time; whether the p99 and the slowest operation hold there is what the 1,000,000 run is for.
- The plain index consolidates inline: the slowest delete or update is a whole consolidate (about 5.6 s float32, 3.9 s scalar 8 bit, work time, not wait), the stream falls behind by that much and the slowest-operation limit (1 s) fails. It stays in the table as the only host of the open scalar quantization. At 1,000,000 rows the stall will be longer.
- Scalar 8 bit (plain index) did not reach the 0.95 tuning target even at the largest window used (500; tune recall 0.949); one global scale and bias are fixed from the first rows.
- An earlier run of the float32 concurrent setting on a busier laptop (load average 20 to 30) had a stall of 1.2 s across all operations at once while the per-operation work times stayed under 80 ms; the cause was not isolated (the machine, or a lock held by a consolidate). The run above did not show it.
- The load of 100,000 rows takes 63 to 186 s with 3 threads (float32 concurrent: 161 and 186 s), so 1,000,000 rows will take about 30 minutes at the same speed; the load limit is the number to check.

`bakeoff conformance` passes 14 of 14 for the five settings above (both index types, every form).

## The Lucene adapter (`adapters/lucene`)

Lucene 10.6.1 (Apache-2.0, the latest release; jar from Maven Central, hash in `adapters/lucene/PIN`) in one JVM inside the process, through [`adapters/jvm-bridge`](adapters/jvm-bridge). JDK: Eclipse Temurin 25.0.5.1 (the newest LTS; Lucene 10.6.1 is built for Java 21 and uses the Panama vector kernels on 21 and later), unpacked without root by `fetch.sh`, started with `--add-modules=jdk.incubator.vector --enable-native-access=ALL-UNNAMED`. Heap fixed (`-Xms` = `-Xmx` = `params.heap_mb`, default 4096), one collector (G1), `-XX:ActiveProcessorCount` = `--threads`. `bk_stats` records the JVM arguments, heap used, heap committed, GC time and count, the vector provider, segments, merges, refreshes and their time.

```
bash adapters/lucene/fetch.sh && make -C adapters/lucene     # JDK and jar, pinned; build/libbk_lucene.so and build/jars/
TMPDIR=<a directory on the disk the index may use> ./target/release/bakeoff conformance --adapter adapters/lucene/build/libbk_lucene.so --work <dir>
```

Choices (each is a `params` key; the defaults are Lucene's own):

- **Index**: `Lucene104Codec` with `Lucene99HnswVectorsFormat` (`format: "hnsw"`, float32, `M` 16, `beam_width` 100: its `DEFAULT_MAX_CONN` and `DEFAULT_BEAM_WIDTH`) or `Lucene104HnswScalarQuantizedVectorsFormat` (`format: "sq"`, `encoding`: `UNSIGNED_BYTE` 8 bit (the format's default), `SEVEN_BIT`, `PACKED_NIBBLE` 4 bit, `DIBIT_QUERY_NIBBLE` 2 bit, `SINGLE_BIT_QUERY_NIBBLE` 1 bit). The quantized formats keep the float32 vectors in the mapped index file beside the codes. One merge worker (`merge_workers`, the default): in 10.6.1 more workers insert the rows one by one. Lucene's vector formats take at most 1,024 dimensions, which holds for 768.
- **Search**: `KnnFloatVectorQuery` with `k` = effort (the beam of every segment); the best `k` rows of the merged hits are returned. For the quantized formats the beam is rescored with the float32 vectors (`RescoreTopNQuery.createFullPrecisionRescorerQuery`, `rescore` true). Distances come back from Lucene's scores (`1/s - 1` for L2, `2 - 2s` for cosine). Search is single threaded.
- **Delete and update**: a delete is `deleteDocuments(Term id)`, an update is `updateDocument(Term id, doc)`: native, one step. The adapter keeps a set of live ids only for `BK_E_EXISTS` and `BK_E_NOT_FOUND`; it never filters a result.
- **Visibility**: a `SearcherManager` over the writer; after every write the adapter calls `maybeRefreshBlocking()` (a near-real-time reader), so a write is visible when the call returns (`refresh: "write"`; `"search"` refreshes on the first search after a write instead). `NRTCachingDirectory` over `MMapDirectory` (Lucene's recommendation for near-real-time use) keeps the tiny flushed segments in RAM. Lucene's "merge on refresh" wait is set to 0 (`full_flush_merge_wait_ms`): by default `getReader` waits up to 500 ms for merges, and at 100,000 rows every slow refresh was in that wait.
- **Maintenance (`bk_maintain`)**: merging is Lucene's own `ConcurrentMergeScheduler` (merge threads = `--threads`, `maxMergeCount` = threads + 5, auto IO throttle off), which the `IndexWriter` starts after every flush with the default `TieredMergePolicy` (deletes allowed 20 percent). `IndexWriter` is thread safe (its javadoc: any method from any thread), so `bk_maintain` runs on the second thread (`maintain_concurrent: true`): it calls `maybeMerge()` and returns 1 only when it started a merge. It never waits for a merge, so no search is blocked by it. Running Lucene's serial scheduler on that thread instead would block the writer behind the scheduler's lock, and the concurrent scheduler is the documented form for indexing beside searching.
- **Threads**: `--threads` indexing threads build, and the merge scheduler runs `merge_threads` (default `--threads`) merge threads beside them, so during the load and under writes up to twice `--threads` run; the stats say `build_threads` and `merge_threads`. A single merge thread would let one large merge hold back the tiny merges that every refresh creates.
- **Bulk build**: `--threads` indexing threads share one `IndexWriter` (one segment per thread buffer, `ram_buffer_mb` 256), then the scheduler is left to settle (`build_merge`: `wait` default, `none`, `force` to one segment). The vectors are copied once into `float[]` (Lucene takes no external memory).
- **JIT warm-up**: the driver warms only the search path, so the adapter runs 2,000 writes with refresh, updates, deletes, merges and searches on random vectors in a throwaway index inside the first `bk_open` (`warmup`, `warmup_ops`; `warmup_ms` in the stats). Without it the first seconds of the stream measured the JIT: a lag of 1.4 s at 100,000 rows. It happens before the load, outside the timed stream; it adds about 5 to 15 s to `bk_open`.
- **Where the index lives**: a temporary directory under `$TMPDIR` (else `params.dir`, else the JVM's temp directory), removed at `bk_close`. Point `TMPDIR` at disk, never at RAM.
- **Save and load**: `commit()`, then the files of the commit (a snapshot, so a merge cannot delete them) are copied to `path`; load opens an `IndexWriter` on `path` and checks the stored dimension and metric.

### Settings to run at 1,000,000 vectors

| Setting | `params` | Why | Source |
| --- | --- | --- | --- |
| float32 graph | `{"format":"hnsw","M":16,"beam_width":100,"heap_mb":10240}` | Lucene's default vector format with its default graph settings | `Lucene99HnswVectorsFormat.java` (`DEFAULT_MAX_CONN`, `DEFAULT_BEAM_WIDTH`) in the 10.6.1 sources |
| 8 bit, rescored | `{"format":"sq","encoding":"UNSIGNED_BYTE","heap_mb":10240}` | the quantized format's default encoding; 4x smaller codes to walk, float32 only for the rescore | `Lucene104ScalarQuantizedVectorsFormat.java` ("Creates a new instance with UNSIGNED_BYTE encoding") |
| 1 bit, rescored | `{"format":"sq","encoding":"SINGLE_BIT_QUERY_NIBBLE","heap_mb":10240}` | the format's binary quantization (query in 4 bits); smallest codes, needs the rescore | `QuantizedByteVectorValues.java` (`ScalarEncoding`: "the most space efficient encoding ... 8x smaller than UNSIGNED_BYTE") |

`SEVEN_BIT` is listed in its javadoc as kept for compatibility and less accurate than `UNSIGNED_BYTE`, so it is not a setting to run. Expected memory at 1,000,000 rows (inferred from the 100,000-row run, not measured): the float32 vectors stay in the mapped index file (about 3 GB, file-backed) with the graph (a few hundred MB), plus the Java heap (fixed at `heap_mb`, anonymous; the 100,000-row run used 1 to 2 GB of a 4 GB heap), plus the driver's mapped pool. Expect an anonymous peak near the heap size and a file-backed peak near 4 GB. Build steps on a host (Ubuntu, x86-64, no root): `bash adapters/lucene/fetch.sh && make -C adapters/lucene`, and `TMPDIR` on a disk with room for about 8 GB (index files, merged copies of segments).

### Check at 100,000 vectors (not a claim about Lucene)

One run of each, 20,000 operations, `--cpus 0-3`, 3 threads, on the laptop while it ran other jobs (load average 10 to 16), so single stalls of 0.2 to 2 s from the machine appear in the tails. The write latency counts the refresh.

| Setting | Mix | Effort chosen | Recall min | Search p99 with wait (ms) | Slowest op with its wait (ms) | Deleted ids returned | Probes not found | Meets limits | Load (s) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: |
| float32 (default) | write | 48 | 0.965 | 70.6 | 314 | 0 | 0 | yes | 41 |
| float32 (default) | read | 48 | 0.965 | 21.8 | 249 | 0 | 0 | yes | 45 |
| 8 bit, rescored | write | 48 | 0.965 | 185.4 | 590 | 0 | 0 | no | 55 |
| 8 bit, rescored | read | 48 | 0.965 | 1211.3 | 1883 | 0 | 0 | no | 49 |
| 1 bit, rescored | write | 64 | 0.952 | 482.3 | 981 | 0 | 0 | no | 48 |
| 1 bit, rescored | read | 64 | 0.951 | 60.2 | 428 | 0 | 0 | yes | 48 |

The float32 setting met the limits in both mixes. The two quantized settings missed them in one mix each, from single stalls of 0.5 to 1.9 s in the writer thread (the same kinds as above) that put the stream behind by that much; recall, deleted ids returned and probes were fine. I did not find a cause that is Lucene's rather than the loaded laptop, so the quantized settings need a quiet host before anyone reads anything into these lines.

What the 100,000-row measurement of the refresh showed: the refresh per write costs about 1.2 ms of a 5 ms budget on average (add p50 about 1.1 ms, update 1.2 ms, delete 0.2 ms, search 1.1 ms), so 200 operations per second are reachable. The first version had a 500 ms ceiling on writes from Lucene's merge-on-refresh wait (fixed above) and a cold JIT (fixed by the warm-up). What is left are rare stalls in the writer thread that the stacks showed to be file deletion (`unlink` of a merged-away segment), thread creation for a merge, and flushes, each 0.1 to 2 s on a loaded machine. They grow with segment size, so at 1,000,000 rows the slowest operation and the p99 are the numbers to watch, on a quiet host. Segments count stays between 5 and 13 with 2,500 merges per 20,000 operations: the per-write refresh makes one tiny segment per write, and the scheduler merges them.

Not fitting: Lucene accepts only `float[]` (one copy of every vector at the boundary, so `borrows_vectors` is false and the block of rows is read once); the scores of the quantized formats are approximate until rescored (the distances are only for ordering); `bk_maintain` does not do the merge work itself, the scheduler's threads do (counted in `bk_stats` as `merges`, `merge_ms`).

## The FAISS adapter (`adapters/faiss`)

`malloc_trim(0)` is called once after `bk_build` and once after each rebuild of an HNSW graph (tiervec does the same for itself), inside the timed call. `bk_stats` reports `full_cleanups` (rebuilds), `full_cleanup_ms`, `full_cleanup_cpu_ms` (the CPU of the process during the rebuild calls, less the driver thread when they run beside it) and `dead_rows` (removed but still stored). An HNSW graph is reserved for the rows it may come to hold, dead ones included (the `capacity_hint` divided by 1 minus `rebuild_dead_frac`, and the `capacity_hint` once more for the writes of a rebuild; only written pages take memory), and `reallocations` counts the arrays that an add moved all the same.

FAISS 1.16.1 (MIT) with OpenBLAS, both built from pinned commits by `build-deps.sh` (no root). One adapter holds eight index kinds, chosen by `params.index`. The five IVF kinds delete in the library (`remove_ids`). The three graph kinds have no delete in FAISS: the adapter marks the row dead, excludes it in every search, and builds the graph again from the live rows when `rebuild_dead_frac` of them (default 10 percent) are dead. The rebuild runs on the maintenance thread beside searches and writes, and the swap exchanges pointers, so no search waits for it. A rebuild needs about twice the memory. The code kinds keep a float32 copy of each row in the adapter for the exact rescore (`rerank_k` candidates), because FAISS's own refine index cannot remove rows.

```
bash adapters/faiss/fetch.sh && bash adapters/faiss/build-deps.sh && make -C adapters/faiss
make -C adapters/faiss stress     # the graph rebuild under writes and searches, with ThreadSanitizer and AddressSanitizer
```

The code kinds rank poorly on the tiny vectors of the conformance test (2,000 rows of 32 dimensions): give them `--params '{"index":"ivfpqfs","rerank_k":2000}'` there. All seven kinds but `hnswrabitq` passed 14 of 14 when they were added; `hnswrabitq` (2026-12-24, 18 tests) passes 15 of 18 at M 16 and `ef_construction` 40 (some added rows are not reachable at 32 dimensions) and 18 of 18 with M 32, `ef_construction` 200, and `keep_max_size_level0`.

### Settings to run at 1,000,000 vectors

| Setting | `params` | What it is |
| --- | --- | --- |
| float32 lists | `{"index":"ivfflat"}` | exact distances in the probed lists, no codes |
| 4-bit PQ FastScan, rescored | `{"index":"ivfpqfs","rerank_k":400}` | 96 bytes of codes per row, plus the float32 copy |
| RaBitQ 1 bit FastScan, rescored | `{"index":"ivfrabitqfs","rerank_k":400}` | 1 bit per component and a few factors, plus the float32 copy |
| float32 graph | `{"index":"hnswflat","M":32,"ef_construction":200}` | HNSW, rebuilt at 10 percent dead rows |
| 8-bit graph | `{"index":"hnswsq","rerank_k":0}` | HNSW on 8-bit codes, no float32 copy |
| RaBitQ graph, 1 bit then 8 | `{"index":"hnswrabitq","nb_bits":8,"rerank_k":0}` | `IndexHNSWRaBitQ`: the 8-bit distance is computed only where the 1-bit bound cannot rule a row out. L2 (unit rows under cosine), 788 bytes a row at 768 dimensions before the graph. Deletes and rebuild as in the 8-bit graph. FAISS builds the graph on 1-bit distances; at 32 dimensions some rows were not reachable with M 16 (3 conformance tests) |

The number of lists is chosen from the number of rows (the power of two nearest to 4 times its square root), 4,096 at 1,000,000 rows. RaBitQ uses the query bits that FAISS sets by default (4 for `ivfrabitq` and `hnswrabitq`, 8 for `ivfrabitqfs`) unless `rabitq_qb` is given.

### Check at 100,000 vectors (not a claim about FAISS)

One run of each, 20,000 operations, cosine, `--cpus 0-3`, 3 threads, on the laptop while it ran other jobs (load average 3 to 8), so single stalls of the machine appear in the tails. The graph kinds rebuild at 3 percent dead rows here, so that a rebuild happens in so short a run.

| Setting | Mix | Effort chosen | Recall min | Search p99 with wait (ms) | Slowest op with its wait (ms) | Deleted ids returned | Probes not found | Meets limits | Load (s) | Peak memory in the stream (GiB) | Rebuilds |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: | ---: | ---: |
| float32 lists | write | 192 | 0.983 | 19.4 | 43 | 0 | 0 | yes | 10 | 0.77 | 0 |
| float32 lists | read | 192 | 0.983 | 124.6 | 193 | 0 | 0 | no | 10 | 0.70 | 0 |
| 8-bit PQ, rescored (`rerank_k` 100) | write | 192 | 0.964 | 9.3 | 21 | 0 | 0 | yes | 17 | 0.80 | 0 |
| 8-bit PQ, rescored (`rerank_k` 100) | read | 192 | 0.968 | 9.7 | 48 | 0 | 0 | yes | 25 | 0.76 | 0 |
| 4-bit PQ FastScan, rescored (400) | write | 192 | 0.945 | 1.8 | 16 | 0 | 83 | no | 18 | 0.72 | 0 |
| 4-bit PQ FastScan, rescored (400) | read | 192 | 0.979 | 1.7 | 10 | 0 | 16 | yes | 7 | 0.67 | 0 |
| RaBitQ 1 bit, rescored (100) | write | 192 | 0.982 | 4.6 | 17 | 0 | 0 | yes | 9 | 0.71 | 0 |
| RaBitQ 1 bit, rescored (100) | read | 192 | 0.981 | 4.3 | 24 | 0 | 0 | yes | 10 | 0.66 | 0 |
| RaBitQ 1 bit FastScan, rescored (400) | write | 192 | 0.975 | 7.1 | 17 | 0 | 11 | yes | 9 | 0.72 | 0 |
| RaBitQ 1 bit FastScan, rescored (400) | read | 192 | 0.983 | 5.8 | 27 | 0 | 1 | yes | 19 | 0.67 | 0 |
| float32 graph, rebuilt at 3% dead | write | 64 | 0.972 | 2.9 | 188 | 0 | 0 | yes | 59 | 1.08 | 0 |
| float32 graph, rebuilt at 3% dead | read | 64 | 0.978 | 2.0 | 196 | 0 | 0 | yes | 49 | 0.66 | 0 |
| 8-bit graph, no rescore, rebuilt at 3% dead | write | 96 | 0.970 | 1.3 | 59 | 0 | 0 | yes | 27 | 0.62 | 1 |
| 8-bit graph, no rescore, rebuilt at 3% dead | read | 96 | 0.979 | 1.1 | 69 | 0 | 0 | yes | 21 | 0.44 | 0 |

Two lines miss the limits. `ivfflat` with the read mix fell behind in the middle of the run (tenths 4 to 6), where the median search took up to 4.5 ms instead of 3.2 ms; before and after, the p99 with wait was 4 to 15 ms. The load of the laptop is the likely reason, not proven; its recall never moved. The 4-bit PQ setting lost recall steadily while rows were written (0.982 at the start, 0.945 at the end), which is its own behaviour: the codebooks are trained once, at the load. Its new rows are also found less often (83 probes).

In these runs a graph rebuild ran on one thread (it now uses the build threads). For the float32 graph it had worked for 66 seconds when the write run ended and was not finished, so at 1,000,000 rows a rebuild may last as long as the whole stream. That is a cost of using this index under deletes, and the stream measures it.

Not fitting: the capabilities are one string for the whole library, so `native_delete` says true for all kinds, although it is false for the two graph kinds (`delete_note` says so). A graph row is not removed at a delete, only at the next rebuild.

## The JVector adapter (`adapters/jvector`)

JVector 4.1.0-rc.2 (Apache-2.0; the newest release, marked "Latest" on GitHub although its name says rc; 4.0.2 is the one before; jars from Maven Central, hashes in `adapters/jvector/PIN`) in one JVM inside the process, through [`adapters/jvm-bridge`](adapters/jvm-bridge), with the same Temurin 25.0.5.1 as the Lucene adapter and the JVM options its documentation gives for Java 22 and later (`--add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED`). On x86-64 Linux that selects JVector's native provider (Highway kernels, AVX2 on the check laptop); `bk_stats` records the provider and the instruction set tier. Heap fixed (`params.heap_mb`, default 4096), G1, `-XX:ActiveProcessorCount` = `--threads`.

```
bash adapters/jvector/fetch.sh && make -C adapters/jvector     # JDK and jars, pinned; build/libbk_jvector.so and build/jars/
```

Choices (each is a `params` key):

- **Index**: the in-memory graph (`GraphIndexBuilder`), a hierarchy over a Vamana-style base layer, with the "typical start" of `docs/tuning.md`: `M` 32, `ef_construction` 100, `overflow` 1.2, `alpha` 1.2, refinement and orphan reconnection on (the library's defaults).
- **`repr`**: `full` walks and ranks on the float32 vectors. `pq` walks product quantization codes (`pq_m` subspaces of 256 clusters, default dimension / 8) and `ash` walks Asymmetric Scalar Hashing codes (`ash_dims` projected dimensions, default half the dimension rounded down to a multiple of 64, at `ash_bits`, default 2); both rerank with the float32 vectors. `docs/choosing-an-index.md` names "In-memory graph, ASH or PQ traversal, FP32 rerank" for vectors that fit in memory; PQ is its stable choice, ASH is marked experimental. NVQ and the fused forms belong to the on-disk index, which cannot be changed after it is written, so they are not used. Codes are trained in `bk_build`; rows added to an index that never had one stay in a float32 graph.
- **Delete**: `markNodeDeleted`, at once invisible to searches. JVector has no update (an ordinal is added once), so the driver removes and adds (`native_update: false`). The adapter keeps the id of each ordinal and never filters a result.
- **Maintenance (`bk_maintain`)**: `GraphIndexBuilder.cleanup()` on the second thread, once `cleanup_deleted_pct` percent of the graph's nodes are marked (default 20, the share the Lucene adapter's merge policy allows; 0 is never; JVector's documentation gives no share). It removes the marked nodes, repairs their neighbors, trims degrees and reconnects unreachable nodes. It must not overlap changes to the graph, so adds and deletes wait for it; searches run beside it, as in JVector's `TestConcurrentReadWriteDeletes`. It cannot be cut into slices of `budget_us`. With one driver thread, a waiting write holds back the searches behind it too.
- **Threads**: the bulk build is `GraphIndexBuilder.build` (parallel adds, then cleanup) and, like cleanup and quantizer training, runs on a pool of `--threads`. Adds and searches run on the calling thread.
- **Vectors** are held by the adapter in the Java heap, one `VectorFloat` per ordinal (JVector's graph holds none). Those of removed nodes are dropped at the first write after the cleanup.
- **JIT warm-up**: as for Lucene, a throwaway index is built, written, cleaned up and searched inside the first `bk_open` (`warmup`, `warmup_ops`; `warmup_ms` in the stats).
- **Save and load**: `cleanup()` if anything changed, then JVector's in-memory graph format (`OnHeapGraphIndex.save`, deprecated and experimental, read back by `GraphIndexBuilder.load` into a graph that takes writes), the vectors and ids, and the quantizer; codes are encoded again at load.

### Settings to run at 1,000,000 vectors

| Setting | `params` | Why | Source |
| --- | --- | --- | --- |
| float32 graph | `{"repr":"full","heap_mb":10240}` | the plain in-memory index | `docs/tuning.md` (construction settings) |
| PQ 96 x 8 bit, float32 rerank | `{"repr":"pq","pq_m":96,"heap_mb":10240}` | the stable quantizer for traversal; dimension / 8 is the documented common start | `docs/pq.md`, `docs/choosing-an-index.md` |
| ASH 384 x 2 bit, float32 rerank | `{"repr":"ash","ash_dims":384,"ash_bits":2,"heap_mb":10240}` | the quantizer JVector calls most accurate per byte (experimental); 2 bits is its default, 384 a multiple of 64 as its documentation advises | `docs/ash-configuration.md` |

**Cleanup decides the result at this size.** The check below measured cleanup calls of up to 0.8 s at 10,000 rows and 5.9 s at 100,000 rows, during which no write proceeds. At 1,000,000 rows one is expected to take about a minute (extrapolated, not measured), which breaks the limits and stops the run. By the stream's definition the `write` mix marks about 18.7 percent of the nodes in 600,000 operations and the `read` mix far fewer, so with the default of 20 no cleanup runs inside those streams: the marked nodes and their vectors stay in memory, and the margin is small. The `aging` workload passes 20 percent several times.

Expected memory at 1,000,000 rows (from the 100,000-row stats, not measured): vectors about 4.4 GB (1.43 million ordinals without cleanup), graph about 0.6 GB, codes about 0.16 GB (PQ) or 0.25 GB (ASH), all in the Java heap; expect an anonymous peak near the heap size, plus, during the load, the driver's block of rows (n x 4 x dimension bytes). Build steps on a host (Ubuntu, x86-64, no root): the two commands above; `TMPDIR` on a disk. ASH training uses the system BLAS and LAPACK when installed and a slower Java fallback otherwise.

### Check at 100,000 vectors (not a claim about JVector)

One run of each, 20,000 operations (`aging`: 10,000 rows, 40,000 operations at 300 per second), `--cpus 0-3`, 3 threads, heap 4 GB, on the laptop while it ran other jobs (load average about 3 to 7).

| Setting | Mix | Effort chosen | Recall min | Search p99 with wait (ms) | Slowest op with its wait (ms) | Cleanups (longest, s) | Deleted ids returned | Probes not found | Meets limits | Load (s) |
| --- | --- | ---: | ---: | ---: | ---: | --- | ---: | ---: | --- | ---: |
| float32 (default) | write | 96 | 0.968 | 5.1 | 20 | 0 | 0 | 0 | yes | 38 |
| float32 (default) | read | 96 | 0.968 | 2.0 | 6 | 0 | 0 | 0 | yes | 50 |
| PQ | write | 128 | 0.974 | 2.5 | 15 | 0 | 0 | 0 | yes | 37 |
| PQ | read | 192 | 0.979 | 3.7 | 11 | 0 | 0 | 0 | yes | 42 |
| ASH | write | 128 | 0.975 | 3.3 | 13 | 0 | 0 | 0 | yes | 31 |
| ASH | read | 128 | 0.972 | 3.2 | 26 | 0 | 0 | 0 | yes | 59 |
| float32, cleanup at 2 percent | write | 96 | 0.970 | 5328.3 | 5928 | 4 (5.9) | 0 | 0 | no | 46 |
| PQ, cleanup at 2 percent | write | 192 | 0.976 | 5485.4 | 5854 | 4 (5.9) | 0 | 0 | no | 49 |
| float32 (default) | aging | 64 | 0.962 | 512.5 | 810 | 6 (0.8) | 0 | 0 | no | 2 |

`bakeoff conformance` passes 14 of 14 with each of the three `repr` values. No run returned a deleted id or missed a probe. The default settings meet the limits on `read` and `write`; every run in which cleanup ran inside the stream missed them, from the writes waiting for it. In the aging run, recall went from 0.976 to 0.980 (fresh index over the same rows: 0.976).

Not fitting: no update call; no incremental or budgeted cleanup; the vectors are copied into the heap (`borrows_vectors: false`); the on-disk format with NVQ and fused codes is read-only, so it is not the form measured here.

## The vsag adapter (`adapters/vsag`)

[vsag](https://github.com/antgroup/vsag) v1.1.0 (Apache-2.0, C++) at the commit in `adapters/vsag/PIN`, the newest 1.x version (v1.0.4 is a later patch of the older 1.0 line; both have the fix for a stale entry point after a force remove). `fetch.sh` clones it, `build-deps.sh` builds `libvsag.so` with vsag's own CMake, which downloads its dependencies and builds OpenBLAS without Fortran. No root is needed; Intel MKL and libaio are off. The adapter uses the C++ API, because at this release the C API has no remove.

| Part | Choice |
| --- | --- |
| Index | `hgraph`, graph type `nsw` (default; `graph_type` `odescent` selectable), `alpha` default, allocation blocks of 2 MiB, built as below, `max_degree` 32 (the out-degree of the base layer; the layers above get half), `ef_construction` 200 |
| Codes (`base`) | `sq8` (default) or `sq4`, trained per dimension on the rows of the build. `rabitq8` (with `rerank` `none`): 1 RaBitQ bit that the walk filters by and 7 more that the reorder reads, about 800 bytes a row at 768 dimensions before the graph; vsag's fused layout has no force remove and no reverse edges, so deletes only mark and the space is not reclaimed |
| Exact copy (`rerank`) | `fp16` (default), `fp32`, or `none`. With a copy the graph is built on it, without one on the codes |
| Delete | `bk_remove` marks (`MARK_REMOVE`); `bk_maintain`, on the second thread, force removes `remove_batch` marked rows in one `FORCE_REMOVE` call (`support_force_remove`, `use_reverse_edges`): neighbours are pruned again, the last rows move into the holes, the storage shrinks. `bk_stats`: `dead_rows`, `full_cleanups` with `_ms` and `_cpu_ms`. `rabitq8` only marks |
| Update | none in the adapter (the driver removes and adds); vsag's `UpdateVector` does not do the delete repair |
| Threads | vsag lets searches run beside adds, and a force remove takes an exclusive lock (`rabitq8` excepted: vsag declares no add beside search for its layout, so the adapter lets an add or remove run alone there, and the wait counts in the latency). `run` calls from one thread; `beside` and `conformance` search from a second one (`search_beside_write`). `maintain` and `maintain_concurrent` are true: a removal batch runs beside the stream, and vsag makes adds and searches wait while it does (`force_remove_mutex_`); the adapter lets `bk_add`, `bk_remove`, and a batch run one at a time |
| Effort | `ef_search` |

Seen in the source and in the checks:

- The build keeps a first call of 65,536 rows (vsag trains the codes on them) and Adds of 16,384. With the 10,000 rows the other libraries are given, and training on 25,000 rows, the graph at 100,000 rows needed a higher effort for recall 0.97: 265 and 270 against 234 and 237 (two runs each; build time 9.5 and 10.1 s against 13.0 and 8.4 s; laptop, 2026-12-25). The load peak was lower, 161 MB against 405 MB. Which of the two changes costs the effort was not separated.
- vsag allocates codes and graph in whole zero-filled blocks, of 128 MiB by default (`include/vsag/options.h`), and a force remove frees the last block as soon as the rows end below it. At 100,000 rows the two half-empty blocks were most of the memory, and near a block's end a batch of removes and the next add freed and allocated 128 MiB again. The adapter sets 2 MiB with `vsag::Options::set_block_size_limit`.
- With `nsw` and more than 65,536 rows, `bk_build` gives `Build` a random 65,536 of them (vsag trains the codes on at most that many rows of its first batch) and `Add`s the rest, 16,384 at a time, so that under cosine no normalized copy of all rows is held. With `odescent` it is one `Build`.
- Measured at 100,000 rows of the real data (`sq8` without a copy, `ef_construction` 200, `remove_batch` 16, write mix, 20,000 operations, one run each on a loaded laptop, so the times are hints): the build before these two changes held 277 MB by vsag's own count, peaked at 963 MiB of anonymous memory in the load and 367 MiB in the stream, and had its slowest add at 32 ms; after them 111 MB, 418, 182, and 4.5 and 22 ms (two runs), and recall at effort 80 was 0.961 and 0.962 against 0.958.
- Aging at 30,000 rows (243,000 operations, one run, `sq8` without a copy): recall@10 at a fixed effort went from 0.973 to between 0.956 and 0.966, and ended 1.7 points below a fresh build of the same rows. With `fp32` codes the same stream ended 1.1 points below its fresh build, so most of the loss is the graph, not codes trained at the start.
- A `FORCE_REMOVE` call ends with a shrink to the exact row count, so the next add resizes: new neighbour locks and visited lists for every row, about 13 ms at 1,000,000 rows (a resize also recounts vsag's memory, which walks every reverse edge). `{"remove_batch":N}` with N above 1 pays this once per N deletes. A delete only marks the row (`MARK_REMOVE`: searches walk through it and never return it), and `bk_maintain` removes N marked rows in one call once N wait, on the second thread, while adds and searches wait for vsag's exclusive lock. HGraph declares `SUPPORT_ADD_SEARCH_DELETE_CONCURRENT` for this index (`hgraph_build.cpp:1390`; off only for the fused RaBitQ layout, line 1468). `malloc_trim(0)` runs once, after the build: after a batch it was measured to return almost nothing (394 batches of 16 at 30,000 random rows: 20 KB a batch on average, above 1 MB twice), so it is not called there.
- vsag accepts a marked label in `FORCE_REMOVE` and accepts it again in `Add`, but the second row takes the label over, and a later `FORCE_REMOVE` of the label would take the new row. So an id that is added while its old row waits (every update) gets a fresh internal label that searches translate back; ids must be below 2^62 then. vsag does not save its marks, so `bk_save` first removes the pending rows and writes the fresh labels to `labels.txt`. The stats count `remove_batches`, `removes_pending` and `relabelled_adds`; `bytes_held` is vsag's own count and leaves out the adapter's label maps.
- With the batches still inside `bk_remove`, at 100,000 rows of the real data (write mix, 20,000 operations, `sq8` with `fp16`, one run each on a loaded laptop, so the times are hints), `remove_batch` 16 took the update p50 from 3.95 to 1.60 ms (an add alone: 1.57 ms), and the search p99 rose from 4.3 to 18.6 ms because a batch holds the lock. The search p99 was 62 ms at 64, and 194 ms at 256, which misses the limits. For 1,000,000 rows the choice is 16 (not yet run at that size): `{"base":"sq8","rerank":"fp16","remove_batch":16}`, or `"rerank":"none"` for codes only.
- `sq8_uniform` and `sq4_uniform` reached a recall of 0.388 and 0.013 without an exact copy under vsag's own cosine metric at 20,000 vectors. The adapter now ranks cosine as L2 on unit rows; there `sq8_uniform` reached 0.955 at 100,000 rows where `sq8` reached 0.970 (`sq4_uniform` not measured again).
- `bakeoff conformance` passes 14 of 14 for `sq8` with `fp16`, `sq8` without a copy, and `sq4` with `fp16`. `sq4` without a copy passes 10: its recall on the 32-dimensional test rows is 0.73 to 0.79, below the 0.95 that the test asks.

## The NGT adapter (`adapters/ngt`)

[NGT](https://github.com/NGT-labs/NGT) v2.9.3 (Apache-2.0, C++) at the commit in `adapters/ngt/PIN`; `build-deps.sh` builds its static library with `NGT_QBG_DISABLED` (no BLAS, no LAPACK), `-march=native`. The index is an ANNG graph with NGT's tree for the start nodes. QG is a conversion of a finished graph and takes no add or delete. QBG has a remove (`lib/NGT/NGTQ/QuantizedBlobGraph.h`, `removeBody`: it searches for the blob of the row and writes that blob again), needs BLAS and LAPACK, and was not tried.

| Part | Choice |
| --- | --- |
| Degree | `edges` 16 (`edgeSizeForCreation`): a new row links to 16 rows and they link back, so the mean degree is about 32. ANNG has no maximum degree and no build beam; the build effort is `epsilon_build` 0.1 |
| Stored form (`object`) | `f16` (default), `qsuint8` (scalar 8 bit, one scale fixed from the rows of the build), or `f32`. No exact copy beside any of them |
| Add | the row goes into the object repository and is inserted into graph and tree on its own (`createIndex` would scan every row for one add) |
| Delete | `NGT::Index::remove`: unlinks the node, reconnects its neighbours, frees the object; NGT reuses the number, and the adapter keeps the id maps |
| Effort | the search exploration coefficient (1 + epsilon), up to 20 |

`bakeoff conformance` passes 14 of 14 with `f16`, `f32`, and `qsuint8`. With `qsuint8` this needs the upper values of the effort grid: the recall is limited by the codes (0.933 at the top of the grid at 20,000 vectors of the real data, below).

## vsag and NGT at 20,000 vectors (a check that the program works, not a claim)

One run of each, write mix, 20,000 operations, cosine, `--cpus 0-3`, 3 threads, on a laptop that ran other jobs.

| Setting | Effort chosen | Recall min | Search p99 with wait (ms) | Deleted ids returned | Probes not found | Meets limits |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `vsag-sq8-fp16` | 80 | 0.962 | 2.3 | 0 | 0 of 711 | yes |
| `vsag-sq8` | 1000 | 0.953 | 2.9 | 0 | 0 of 711 | yes |
| `vsag-sq4-fp16` | 160 | 0.958 | 1.4 | 0 | 0 of 711 | yes |
| `vsag-sq4` | 640 | 0.672 | 4.2 | 0 | 0 of 711 | no |
| `ngt-qsuint8` | 20 | 0.933 | 6.1 | 0 | 0 of 711 | no |
| `ngt-f16` | 1.08 | 0.968 | 1.3 | 0 | 1 of 711 | yes |

The uniform forms were run with 4,000 operations: lowest recall 0.388 (`sq8_uniform`) and 0.013 (`sq4_uniform`), both without an exact copy.

What a force remove costs did not grow with the size in this check: the work time of one delete of `vsag-sq8-fp16` was 0.44 ms at p50 and 2.6 ms at p99 at 20,000 vectors, and 0.54 ms and 2.6 ms at 200,000 (6,000 operations). At 200,000 vectors 4 of 210 probes did not find a new row at the chosen effort (1 of them was found at the highest effort). NGT with `f16` at 200,000 vectors: lowest recall 0.973 at effort 1.1, 0 of 210 probes not found.

## The ScaNN adapter (`adapters/scann`)

ScaNN (Apache-2.0, `google-research/scann`) at the commit in `adapters/scann/PIN`. No Python and no TensorFlow: the adapter links the C++ `ScannInterface` (`scann/scann_ops/cc/scann.h`), the class under the released package, and calls the same mutator as the package's `upsert` and `delete` (`scann/scann_ops/cc/scann_npy.cc`). `fetch.sh` downloads Bazel 7.7.1 and Clang 19.1.7 (GCC 15 does not compile the library's intrinsics code), both checked by SHA-256, and `make` adds the adapter to the fetched tree as a Bazel package.

The index is the library's own autopilot configuration with `ONLINE_INCREMENTAL` mode: a partition tree, 4-bit asymmetric hashing and an exact reordering of 317 candidates on float32 (`params.reorder`: `float32`, `bfloat16`, `int8`). Effort is the number of partitions searched. Below about 8,400 rows at 768 dimensions autopilot uses exact brute force. Add, update and delete are native and visible at once; a delete moves the last row into the freed place, so nothing is left to reclaim and there is no filter in the adapter. The library splits, shrinks and reassigns partitions in `IncrementalMaintenance()`, which the adapter calls after each write on the driver's thread, as the Python wrapper does, so maintenance shows in write latency.

`bakeoff conformance` passes 14 of 14 with the default `params`, and with a fixed tree (`{"leaves":20}`, which makes the 2,000-row tests use partitions). `reorder` `int8` cannot be mutated under L2 ("Mutation not supported for reordering helper of type FixedPointFloatSquaredL2Reordering"), so it is a cosine-only setting.

One run of each at 100,000 vectors (20,000 operations; `aging` at 10,000 rows and 40,000 operations), cosine, `--cpus 0-3`, 3 threads, on the laptop while other jobs ran. It shows that the adapter works under the stream; it says nothing about the library at 1,000,000.

| Setting | Mix | Effort chosen | Recall min | Search p99 with wait (ms) | Slowest op with its wait (ms) | Deleted ids returned | Probes not found | Meets limits | Load (s) | Peak anonymous memory in the stream (MB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: | ---: |
| float32 reorder | write | 96 | 0.962 | 23.2 | 127 | 0 | 0 of 711 | yes | 15 | 1314 |
| float32 reorder | read | 96 | 0.970 | 3.7 | 97 | 0 | 0 of 184 | yes | 15 | 1302 |
| int8 reorder | write | 512 | 0.961 | 96.1 | 577 | 0 | 0 of 711 | yes | 29 | 1081 |
| bfloat16 reorder | write | 192 | 0.965 | 29.0 | 164 | 0 | 0 of 711 | yes | 15 | 1149 |
| float32 reorder | aging | 24 | 0.930 | 93.1 | 343 | 0 | 0 of 825 | no | 2 | 156 |

- **The `aging` line misses the recall limit.** The effort is chosen once, after the load. Recall fell as the stream went on, to 0.930; at the end the aged index scored 0.930 and a fresh index over the same rows 0.937 at that effort, so most of the fall is harder data at the chosen effort, not age.
- **Saving costs memory.** The driver saves after the load and at the end. The float32 `write` run has a stream peak of 1314 MB of anonymous memory; the same run with `--no-save` has 397 MB. At 1,000,000 vectors the save is likely the largest memory use of the run.
- `int8` reordering needed almost every partition to reach the tuning target.
- Latencies depend on what else the laptop ran: the float32 `write` run of the same build had a search p99 of 23 ms once and 148 ms, over the limit, another time.

## The RaBitQ-Library adapter (`adapters/rabitq`)

RaBitQ-Library v0.10.1 (Apache-2.0; it carries Eigen, MPL-2.0, and hnswlib headers) at the commit in `adapters/rabitq/PIN`, its own CMake build, static. The adapter uses the public `rabitqlib::HnswIndex`: codes of `nbits` bits (`params.nbits`, default 8; the runs use 4 and 8), no stored floats and no rerank, `M` 16 (32 base links), build beam 200, 16 centroids, the library's cosine. Dimensions below 64 are padded with zeros.

- **Delete only marks.** The row keeps its codes, links and slot, the search walks through it, and no later add reuses it. Once `rebuild_dead_frac` (default 0.1) of the stored rows are marked, `bk_maintain` builds the graph again from the live rows, on the maintenance thread with the build threads, while the old graph serves searches and writes. The writes made meanwhile are replayed before the swap, the last 4 under the lock (the whole backlog if 16 rounds did not get there).
- **The rebuild needs the raw vectors,** which the library does not keep. The adapter keeps the pointers into the driver's block of rows (`borrows_vectors`), as an application would read them back from its own store. It copies them 10,000 rows at a time (`rebuild_batch`; 0 copies all at once), after training new centroids on a tenth of them (at least 10,000 and 256 for each centroid), so only the first batch is linked by exact distances. `bk_build` adds its rows the same way, 100,000 at a time (`build_batch`; 0 adds all at once), so a build of up to 100,000 rows is one block. After `bk_build` and after each rebuild the adapter calls `malloc_trim(0)`, outside the lock; a rebuild's time includes it. An index loaded from disk is not rebuilt while a loaded row is live. RaBitQ-Library is the exception to the 10,000-row batch of the other libraries: rows added after a graph's first add are linked through their codes, and in batches of 10,000 the build of 100,000 rows took about 2.5 times as long (68 and 72 s against 34 and 25 s on a loaded laptop, recall and effort unchanged), so it keeps 100,000.
- **Settings of the next round.** The table of the fair round above is what ran. The six proposed for the next, in which the write stream ends with a quarter of the stored rows dead: (`ef_construction`, centroids, `rebuild_dead_frac`) = (200, 16, 0.1), (100, 16, 0.1), (200, 16, 0.2), (100, 16, 0.2), (200, 256, 0.2), and (100, 256, 0.2).
- **Room.** Each graph is reserved for 1.5 times its rows when `rebuild_dead_frac` is at most 0.1 and for 1.75 times above it (`reserve_factor`), so that the streams do not make the library double it. The old graph takes the writes until a rebuild ends, so the room has to cover them too: at the streams' paced rates the two factors cover a rebuild of 100,000 rows that takes up to about 210 s and 190 s (measured: 148 s and 110 s on a busy laptop, 2 threads). That is for one rebuild at a steady rate: a much slower one can leave the new graph already due for the next, and the refill after the aging burst adds faster. `capacity_doublings` shows a miss. The 1.75 times is enough up to a `rebuild_dead_frac` of 0.2; above that, set `reserve_factor`. `bk_stats` reports the removed rows that are still stored as `dead_rows`. The reserved slots are resident. `bk_stats` reports `capacity_doublings`, `full_cleanups`, `full_cleanup_ms`, and `full_cleanup_cpu_ms` (the CPU of the process less the driver's thread during the rebuilds).
- **No update** (the driver removes and adds), and `add`, `remove` need exclusive access: the adapter has a read/write lock.
- **Added rows are linked differently.** The first add links by exact distances; every later add links through the codes (the library's documentation, "How added points are linked").

`bakeoff conformance` passes 14 of 14 at 8 bits. At 4 bits 11 pass; the 3 that fail are recall floors on the 32-dimensional synthetic data (0.87 to 0.92 against 0.95 required), which codes without a rerank do not reach.

One run of each at 100,000 vectors (20,000 operations; `aging` at 10,000 rows and 40,000 operations), cosine, `--cpus 0-3`, 3 threads, on the laptop while other jobs ran. It shows that the adapter works under the stream; it says nothing about the library at 1,000,000.

| Setting | Mix | Effort chosen | Recall min | Search p99 with wait (ms) | Slowest op with its wait (ms) | Deleted ids returned | Probes not found | Meets limits | Load (s) | Peak anonymous memory in the stream (MB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: | ---: |
| 8 bit | write | 120 | 0.963 | 11.6 | 54 | 0 | 2 of 711 | yes | 63 | 143 |
| 8 bit | read | 160 | 0.980 | 5.2 | 40 | 0 | 2 of 184 | yes | 62 | 134 |
| 4 bit | write | 4000 | 0.941 | 21.7 | 55 | 0 | 0 of 711 | no | 29 | 102 |
| 8 bit | aging | 80 | 0.959 | 5.7 | 97 | 0 | 0 of 825 | yes | 2 | 172 |

- 4-bit codes did not reach 0.95 even at the highest effort of the grid.
- The `aging` run rebuilt 14 times under the stream; aged minus fresh recall at the end was -0.0026. The `write` check stopped below 10 percent marked rows and did not rebuild.
- The `aging` result is close to the limit: an earlier run of the same build had a lowest recall of 0.949 (and a search p99 of 264 ms on a busier laptop), so it did not meet the limits that time.
- These runs are of an earlier adapter: its rebuild ran on one thread and from one block.

## The Qdrant adapter (`adapters/qdrant`)

[`qdrant-edge`](https://crates.io/crates/qdrant-edge) 0.10.0 (Apache-2.0) is the segment, HNSW, quantization and optimizer code of the Qdrant server as an in-process library over a directory. The server's network layer and background workers are not in it: optimization runs when the caller calls `EdgeShard::optimize`, which is `bk_maintain`. The header of [`adapters/qdrant/src/lib.rs`](adapters/qdrant/src/lib.rs) says how it stores writes.

- **Index**: HNSW graph, `m` 16 (32 links per row on the base layer: the library doubles `m` there), TurboQuant 8-bit codes (`tq8`) pinned in memory, float32 originals in mapped files that no search reads. The builder (`indexing_algorithm` `auto`: PiPNN for segments of 30,000 rows and more, HNSW below) and the indexing effort (`medium`) are the library's defaults; `indexing_algorithm` `hnsw`, `indexing_effort` `low` to `xhigh`, and `ef_construct` (read by HNSW only) are params. The graph links are loaded to the heap (`memory: pinned`) and not mapped, so that they count as the index's own memory. `quantization` `tq8only` is that 8-bit store alone (no float32 anywhere, no second codes; the graph is built on it and it is searched directly). A search runs on the calling thread (`search_threads` 1). `quantization` `tq1tq8` is the library's 1-bit look with an 8-bit check: the vectors are stored as TurboQuant 8 bit (no float32 anywhere), searched by 1-bit codes, and the results are scored again from the 8-bit store; the library oversamples by nothing unless `oversampling` (a factor, or `beam` for `ef` / `k`) says more. int8 scalar codes are `quantization` `sq8`; the runs of this folder made before 2026-12-24 used them, with the HNSW builder.
- **Writes**: an upsert goes into the appendable segment, which has no graph and is scanned, so it is visible at once: by its own `tq8` codes (the library's default), or in float32 with `sq8`. `bk_update` is an upsert.
- **Delete**: the point is marked in every segment and searches skip it. The graph keeps the node. A segment is rebuilt (`vacuum`) when more than 0.2 of its points, and at least 1,000, are deleted.
- **Maintenance**: `optimize` (index, merge, vacuum) until it has no plan. It runs beside writes (proxy segments), except that its last step holds the update lock while it syncs the new segment, so writes wait for that. The replaced segments are released by a `flush`; the crate has only a synchronous one, which writes can wait for, so the adapter calls it only after an optimize that did work and at most once in 5 s (the server's flush interval). The call takes no time budget, so `budget_us` is not honored.
- **Not the server**: the write-ahead log is off (`wal`), as the other adapters have none. A bulk load is one upload and then one `optimize`, the documented bulk pattern.
- **Effort**: `hnsw_ef`. By default candidates are ranked by the codes only, as the library does for 8-bit codes, and the originals stay out of memory; `{"rescore":true}` rescores the whole beam with the float32 vectors.

## The Lance adapter (`adapters/lance`)

[Lance](https://github.com/lance-format/lance) 15.0.0 (Apache-2.0, without the cloud store features) with its IVF-HNSW-SQ index (one partition, `m` 16, so 32 links on level 0; `ef_construction` 200; 8-bit scalar codes) and a B-tree index on `id`, over a dataset in a directory. The header of [`adapters/lance/src/lib.rs`](adapters/lance/src/lib.rs) has the detail.

- **Writes**: each one commits a new version of the dataset. An add appends a one-row fragment, an update is `merge_insert` on `id`, a delete is `Dataset::delete`, which writes a deletion file. Rows that no index covers yet are scanned exactly, so a write is visible when the call returns.
- **Delete**: searches mask deleted rows. The space comes back when a compaction rewrites a fragment with more than 10 percent deleted rows.
- **Maintenance**: `compact_files`, `optimize_indices`, `cleanup_old_versions`, once 100 writes are pending (`optimize_every`), beside writes. `optimize_indices` appends one delta index segment per call, and every search visits each, so past 8 (`max_deltas`) the deltas are merged into one. A step whose commit loses against the writes is tried again at the next call. The calls take no time budget, so `budget_us` is not honored.
- **Effort**: `ef`, and with `rescore` (the default) `refine_factor` = `ef` / `k` rounded down, at least 1: `k` times that many candidates are rechecked.
- **Not used**: the MemWAL write path, which buffers writes in memory tables; the library has no built-in job that folds them back into the table and its index.
- Lance sizes its compute pool from the CPUs the process sees; set `LANCE_CPU_THREADS` to the number of build threads.

### Settings to run at 1,000,000 vectors

| `params` | What |
| --- | --- |
| `{}` | Qdrant: 8-bit codes only; Lance: 8-bit codes with a recheck against float32 |
| `{"rescore":true}` | 8-bit codes with a recheck against float32 (Qdrant) |
| `{"rescore":false}` | 8-bit codes only (Lance) |

### Check at 100,000 vectors (not a claim about either library)

One run of each, cosine, `--cpus 0-3`, 3 threads, on the laptop while it ran other jobs (load average 9 to 15), so the latencies say little. `write` and `read` are 100,000 rows and 20,000 operations at 200 per second; `aging` is 10,000 rows and 40,000 operations at 300 per second. A run that falls more than 30 s behind the stream stops.

| Library | Setting | Mix | Operations done | Effort chosen | Recall min | Search p99 with wait (ms) | Slowest op with its wait (ms) | Deleted ids returned | Probes not found | Meets limits | Load (s) | Peak memory in the stream, anonymous + mapped files (MB) |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: | ---: |
| Qdrant | recheck | write | 20,000 of 20,000 | 96 | 0.966 | 523 | 834 | 0 | 0 of 711 | no | 15 | 275 + 1,689 |
| Qdrant | recheck | read | 20,000 of 20,000 | 96 | 0.971 | 10 | 250 | 0 | 0 of 184 | yes | 17 | 139 + 626 |
| Qdrant | codes only | read | 20,000 of 20,000 | 768 | 0.876 | 632 | 796 | 0 | 0 of 184 | no | 27 | 139 + 340 |
| Qdrant | recheck | aging | 40,000 of 40,000 | 64 | 0.971 | 138 | 356 | 0 | 0 of 825 | no | 2 | 76 + 296 |
| Lance | recheck | write | 19,190 of 20,000 | 96 | 0.978 | 29,161 | 30,006 | 0 | 0 of 684 | no | 20 | 3,761 + 428 |
| Lance | recheck | read | 17,184 of 20,000 | 96 | 0.973 | 28,820 | 30,007 | 0 | 0 of 159 | no | 19 | 1,397 + 395 |
| Lance | codes only | read | 9,132 of 20,000 | 768 | 0.961 | 29,270 | 30,004 | 0 | 0 of 79 | no | 26 | 1,193 + 387 |
| Lance | recheck | aging | 7,526 of 40,000 | 64 | 0.978 | 28,980 | 30,247 | 0 | 0 of 146 | no | 2 | 2,513 + 133 |

- Lance's working directory grew during the streams with most writes: 401 MB after the load and 1,817 MB at the end of `write`, 40 MB and 1,710 MB in `aging` (32 and 42 maintenance commits lost against the writes). `bk_save` cleans all of it up, so the size the driver reports does not show it.
- Deleted ids came back in none of the runs, and no probe for a new row missed.
- In this check, made with `int8` codes (then the adapter's default, as was the recheck), Qdrant with codes only stays below the 0.95 recall target: its `int8` codes use the values 0 to 127 with one scale for all dimensions. Without quantile clipping (`quantile` 1.0) the lowest recall was 0.880 against 0.876 with 0.99, one run each.
- Lance did not keep up with the stream in any of these runs: every write is a commit of its own, and compaction and index optimization run beside the writes. How often to run them (`optimize_every`, `max_deltas`) I set after a few short runs on the same loaded laptop, so they may not be the best values.

## The candidates of #752

Tier 1 is run; tier 2 is read in code and papers only (no full runs). "Fit" is a first reading of each library's public interface, to be confirmed by the feasibility step (a candidate that cannot run under the stream moves to tier 2). A candidate marked done below, and each of the two reference adapters, has its adapter in `adapters/` (usearch with `dtype` i8 passes the cosine conformance tests only, since i8 refuses L2).

| Candidate | Language and build | License | Adapter note |
| --- | --- | --- | --- |
| hnswlib | C++, header only; `adapters/hnswlib` (done) | Apache-2.0 | `markDelete` plus `addPoint(replace_deleted)`; `addPoint` on a live label is its update; no codes, float32 |
| tiervec core | Rust cdylib over `../../rust`, no SQLite (done) | Apache-2.0 | segments plus tail; delete is a tombstone, maintenance is `maintain_step`; codes by `params` (SQ8, RaBitQ 1, 2, 4 bits, fp16) |
| FAISS | C++ with CMake and OpenMP, static; BLAS is OpenBLAS built locally (no MKL); the adapter links the C++ API; `adapters/faiss` (done) | MIT | `params.index`: `ivfflat`, `ivfpq`, `ivfpqfs` (4-bit FastScan), `ivfrabitq`, `ivfrabitqfs` (native `remove_ids`; the FastScan lists scan every list per delete), `hnswflat`, `hnswsq` (no delete in FAISS: dead mark, `IDSelector`, rebuild in `bk_maintain`); a float32 copy in the adapter for the exact rerank of the code kinds (`IndexRefine` cannot remove rows); training inside `bk_build`, `add_before_build: false` |
| usearch | C++ header API (`index_dense_t`) with NumKong SIMD kernels (run-time dispatch); `adapters/usearch` (done); 2.26.6 pinned, not `main` (the 3.0 rewrite cannot delete) | Apache-2.0 | one HNSW graph; `dtype` f32, f16, i8 (i8 is cosine only and drops the length); native delete (slot on a free list, next add re-links it), no update of a live key (driver removes and adds); `compact` only reorders slots, `isolate` is `isolate_after_removes`; the bulk build is serial because concurrent adds strand nodes (usearch#735, open); two more recall losses on slot reuse are known upstream (see the adapter header) |
| DiskANN3 | Rust, the crate `diskann-inmem` of Microsoft's DiskANN at the commit in `adapters/diskann3/PIN` (`main` changed its interface after 0.64.0 under the same version number); `adapters/diskann3` (done), cdylib, cargo fetches the sources | MIT | the library's own in-memory provider `Index<_, u64>`, so no id map and no provider of ours; in-place delete (two-hop repair, 3 replacements) is native, the slot is reusable after `try_reclaim` (that is `bk_maintain`, concurrent); the library has no public sweep for the dangling edges, no update (the driver removes and adds) and no save; `params`: `repr` full, scalar (1, 2, 4, 8 bits), spherical (1, 2, 4), product, `rerank` f16 or none, `R`, `L_build`, `alpha`; effort is the search list size L |
| Lucene | Java, JVM in the process, Maven jar; `adapters/lucene` (done, 14 of 14) | Apache-2.0 | HNSW float32 or scalar quantized (8, 4, 2, 1 bit) with float32 rescore (`Lucene104HnswScalarQuantizedVectorsFormat`); deletes by id term (live-docs bits, space back at merges); near-real-time refresh per write; merges by `ConcurrentMergeScheduler` |
| JVector | Java, JVM in the process, Maven jars; `adapters/jvector` (done, 14 of 14) | Apache-2.0 | DiskANN-style graph with a hierarchy, walking float32, PQ or ASH codes; `GraphIndexBuilder` for the mutable graph, `markNodeDeleted` plus `cleanup`; no update call (a new ordinal plus a delete) |
| ScaNN | C++ with Bazel and Clang; no C API: the adapter links the C++ `ScannInterface`; `adapters/scann` (done) | Apache-2.0 | native add, update and delete through the searcher's mutator, partitions maintained inline; anisotropic quantization, 4-bit hashing |
| RaBitQ-Library HNSW | C++ with CMake and OpenMP; `adapters/rabitq` (done) | Apache-2.0 | 1 to 9 bit codes, no stored floats; `remove` only marks (rebuild in `bk_maintain`), no update; a read/write lock in the adapter |
| Intel SVS | C++20 header-only; `adapters/svs` (done, 14 of 14), v0.5.1 pinned, built by `make` without cmake, AVX2 or AVX-512 kernels chosen at run time | Apache-2.0 | `ConcurrentDynamicVamana` (consolidate beside searches) or the plain `DynamicVamana`; delete marks the slot, `consolidate` frees it; no update; open forms float32, float16, scalar 8 bit (plain index only); LVQ and LeanVec exist in current releases only in Intel's binary-only library, so they are not a candidate and were not compared |
| NGT | C++ with CMake; `adapters/ngt` (done, ANNG), v2.9.3 | Apache-2.0 | ANNG takes add and remove; the quantized graph (QG) is built once and does not take updates |
| vsag | C++ with CMake; `adapters/vsag` (done, HGraph), v1.1.0; added to tier 1 for its delete that repairs the graph | Apache-2.0 | `FORCE_REMOVE` from the C++ API (grouped with `remove_batch`); scalar codes with or without an fp16 copy |
| Qdrant's index | Rust, the crate `qdrant-edge` 0.10.0 (the server's segment code in process); `adapters/qdrant` (done, 14 of 14), cdylib | Apache-2.0 | HNSW with int8 codes; native delete (a mark, space back at `vacuum`) and upsert; new rows in an unindexed segment until `optimize` |
| Lance | Rust, the crate `lance` 15.0.0 over a dataset directory; `adapters/lance` (done, 14 of 14), cdylib with its own runtime | Apache-2.0 | IVF-HNSW-SQ; one dataset version per write, deletion files, `optimize_indices` and compaction in `bk_maintain` |

Tier 2 (read only): pgvectorscale (StreamingDiskANN), Weaviate (rotational quantization), SPFresh and FreshDiskANN.

## Where a real library will not fit

These are the places where the interface asks something that a library may not give. Each is handled by an adapter rule, and the result line says so (capabilities and `bk_stats`).

- **No delete** (FAISS HNSW, NGT-QG): the adapter filters, and rebuilds in `bk_maintain`. The cost of the rebuild is real and is counted, but the library does not "fit": `native_delete` is false. A library that only marks (hnswlib, RaBitQ-Library) filters itself and says `native_delete: true`; RaBitQ-Library also needs the rebuild to get the space back.
- **Not visible at once** (Lucene needs a refresh, Lance needs a new version, DiskANN3-style systems fold updates in later): the adapter must make a write visible before it returns, and its latency shows the price.
- **Training before use** (IVF, PQ, ScaNN): `add_before_build: false`; the build gets all rows and trains inside it. A stream that starts with an empty index would not work for these.
- **More than one search knob** (nprobe and rerank factor; leaves and reorder; num candidates and overquery; search window and buffer): one number is mapped onto them by the adapter. The grid is the adapter's decision, and a poor mapping underrates the library.
- **Ids**: `uint64` in the interface, `u32` in DiskANN3 and `i64` in tiervec; the adapter keeps a map or refuses ids it cannot hold (`BK_E_ARG`).
- **A locked path** (tiervec and Lucene lock the saved directory until the handle closes): a load is called only after the saving handle was closed.
- **Distances from codes**: a library that returns code-based distances without rerank gives ordering only; the driver never uses distances to score.
- **JVM libraries**: one JVM per process, JIT warm-up, heap that the process memory split cannot attribute exactly (Java heap is anonymous, mapped index files are file-backed).
- **`bk_maintain` on a second thread**: a library that is not safe for a concurrent merge says `maintain_concurrent: false` and then pays inline in the write latency, which is a fair but different measurement from a library with a real background merge.
- **Single process, one adapter at a time**: two native libraries with clashing global state (two different OpenMP runtimes, two JVMs) cannot be loaded in one process; the driver loads exactly one adapter per run.
