# Pre-registration: the Rust build against the Java build, same segments (humemai/tiervec#639)

Written before any timed claim of the kit `tiervec-rustjava-20261217a`. The kit changes only through a new kit; this file is part of its `SHA256SUMS`.

## Question

Both builds read and write the same segment format and return the same ids and score bits (the conformance set and the comparison harness of #259 check that, untimed). Which one is faster, by how much, and where: search at matched recall, build (seal and merge), the write path, and resident memory per row? HumemDB embeds the Rust build and ArcadeDB the Java one; question 1 of `docs/RUST-WRITE-PATH-DESIGN.md` (Java as a binding over the Rust core) needs the answer. The study decides no default.

## The two builds

| | Java | Rust |
|---|---|---|
| Code | `java/src/main` of the kit commit, `javac` of the JDK in `config.env` (Temurin 25), `--add-modules jdk.incubator.vector`, default G1, `-Xmx` per size (`config.env`) | `rust/` of the kit commit, `cargo build --release --locked --example cmp639`, the toolchain of `rust/rust-toolchain.toml` (1.100.1), no `RUSTFLAGS`, the default `SumOrder` |
| Driver | `Cmp639.java` | `cmp639.rs` (the same arguments, steps and output lines) |
| Reads | `TieredIndex.open` of a directory | `SealedIndex::open_with` of the same directory |
| Writes | `TieredIndex` (`add`, `delete`, `sealNow`, `mergeNow`, its own maintenance thread) | `TieredIndex` (`add`, `delete`, `seal_now`, `merge_now`, `spawn_merge_worker`) |

The sealed directories that both builds read are written once, by the Java build, per data set, size and codes (claim `prep-<ds>-<size>`). Before any timing, the same claim checks that both builds return the same ids and the same score bits for every judged query at one beam on every directory (exit 1 otherwise). A cell whose directory fails is not timed.

## Data and cells

Data sets: Wikipedia Cohere 768 (cosine) and Caselaw 1536 (squared L2), the first 100,000 and the first 1,000,000 rows of the benchmark files, ids are row numbers; the first 1,000 queries. Truth is the exact brute-force top 10 of `bench/vec1` (`vec1-head-to-head truth`), checked against the published Caselaw truth. Codes: `fp32` and `sq8` (the graph walks SQ8 codes, rescored from fp32).

| Cell | What runs | Figures |
|---|---|---|
| search | open the prepared directory; the first query; 100 queries; 3 warm passes at beam 100; then for each beam of 10, 20, 30, 40, 60, 80, 100, 150, 200, 300, 400, 600 one untimed pass and one timed pass of the 1,000 queries on one thread | recall at 10; p50, p99, mean latency; queries per second on one thread; at the matched recall 0.95 and 0.99 the beam of least p50 that reaches it ("not reached" when none) |
| open and first query | the same process, before the warm passes | open ms, first query microseconds, first 100 queries, reported apart from the warmed figures |
| memory | the same process | resident bytes per row: (`VmRSS` after the warm passes, with `System.gc()` first in Java, minus `VmRSS` before the open) / rows; `RssAnon`, `RssFile` and the peak are in the line |
| build | rows added to the tier, one `seal_now` / `sealNow`; or four seals of a quarter of the rows and one `merge_now` / `mergeNow` into one segment (`merge_fan` 4, `max_segments` 100, no merge by itself) | add, seal, merge and total milliseconds per rep; rep 0 is the cold process, rep 1 (100,000 rows only) the same process again, warmed. The default build threads of the library (4 on a host with 8 or more cores) and, at 100,000 rows, one thread |
| write | a copy of the prepared directory opened with the library defaults (a tail of 2,000 rows, merges by the worker); then 20,000 operations in a seeded order (40 percent adds of a new id, 40 percent replacements of a live id, 20 percent deletes of a live id; generator and plan are identical in both drivers), unpaced, each timed; then the wait until the tier is idle | operations per second over the window and the wait; p50 and p99 of each kind; the live count at the end (must equal the plan's in both builds) |

The vectors of the write cell are the rows after the loaded ones of the file (the row `n + j` for operation `j`, wrapping at the end of the file; at 1,000,000 rows the file has no more rows, so the vectors repeat under new ids). Every vector is read before the clock.

## Rules

1. **Host, cores, clock.** The timed claims run on EX63 on the P cores (`cpus` 0-7), turbo off, as the Worker sets them. The core type is the queue's setting, never `taskset` in the kit. Timed cells run one at a time in their claim: a claim runs its processes one after another.
2. **A/A per build.** Every claim runs each build twice, as separate processes (`java-a`, `rust-a`, `java-b`, `rust-b`), in an order rotated by the run number. The two copies of one build give the A/A ratio.
3. **Runs.** n = 3 (r1 to r3). r4 and r5 follow for a cell when the first three runs of a build spread by more than 5 percent ((max - min) / median) on a gating figure.
4. **Java warmed.** The search figures come after the warm passes and one untimed pass per beam. The first-query cost is in its own columns. The build cells report the cold process (rep 0) and, where there is one, the warmed repeat (rep 1) apart.
5. **Heat.** A process whose host throttled while it ran (`HUMEMOPS_RUN_SAMPLES`, `throttle_ms` grew between its start and its end) is invalid and runs again, at most twice; three throttled attempts are "not decided because of heat" (exit 3). A timed claim without `HUMEMOPS_RUN_SAMPLES` exits 2 at once.
6. **Smoke.** Before any timed claim the `smoke` claim runs the whole chain at 4,000 rows on both data sets and fails unless every kind of line has rows: opened indexes, sweep lines with recall above 0, builds that hold the rows they were given, write cells whose live count is the plan's.

## Bars (fixed now)

Per cell and gating figure, the ratio Rust / Java of the time (or of the bytes) is computed per run from the mean of the two copies of each build.

| Result | Rule |
|---|---|
| INVALID | the median over the runs of the A/A ratio of either build (first copy over second) lies outside [0.95, 1.05]; the cell's numbers are not reported and the cell runs again |
| RUST-LOWER | every run's ratio is at most 0.95 |
| RUST-HIGHER | every run's ratio is at least 1.05 |
| NO DIFFERENCE | every run's ratio lies in [0.95, 1.05] |
| NOT RESOLVED | otherwise (runs 4 and 5 follow when the spread rule asks for them; after run 5 the cell is reported as it stands) |

Gating figures: p50 and p99 at matched recall 0.95 and 0.99; resident bytes per row; seal, merge and total milliseconds; microseconds per operation of the write cell, and the p99 of adds, replacements and deletes. The first-query, open and first-100 figures, the means, and the add milliseconds are information. `summarize.py` computes every table from the result files; nothing is typed.

## What this does not say

- It is one host (EX63, P cores, turbo off) and one architecture; arm64 is not here.
- Search is one thread. Concurrent searches, mixed read and write load and the SQLite adapter are not in this kit; #164 measures the hosted memory.
- A build on one thread at 1,000,000 rows is not in this kit (one build is hours); it runs at 100,000 rows only. Merges and the write path at 1,000,000 rows use the default threads.
- The Rust and Java summation orders agree by construction (the conformance check), so the search work is the same; a difference in latency contains the language, the compiler, the Vector API against the Rust kernels, and the JVM's memory layout, and the study does not separate them.
- The write cell's maintenance thread is each build's own (the Java worker; the Rust worker with a 100 ms period); their periods are not the same setting.
- Java memory is measured after `System.gc()`; the heap limit (`-Xmx`) is fixed per size and is the same for every Java process of a size.
- The write cell's 20,000 operations seal a few tails of 2,000 rows (the library default) and may merge; a longer window is a new kit.
