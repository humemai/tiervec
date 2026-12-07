# Memory of exact scan versus LSM_VECTOR graph search: an untimed paired profile (laptop heavy lane, native and JVM wheels of the release pair, pre-registered 2026-11-06)

**Question and purpose.** What does each way of answering a top-10 vector query cost in memory and disk as the vector count grows: the graph (`LSM_VECTOR`, HNSW/Vamana-style graph from jvector) or an exact SQL scan (`vector.cosineSimilarity`, no index)? The timed study `../exact-vs-graph-agent-memory-20261101/` (RUNNING on cores 6,7 while this was written, not touched by this study) records latency and only peak `ru_maxrss` over a process life: no anon/file split, no steady state, no build peak, no index disk. This study adds those, because the proposal "adaptive exact path below a candidate count" (maintainers decide: Luca and Roberto; ArcadeDB and/or jvector skipping the graph for small collections) needs memory in the crossover next to latency. **It is an INFORMATION study: no verdict, no speed claim, no recommendation.** Figures are descriptive. The latency column is a sanity link to the timed study only.

**Not measured here (follow-up, listed on purpose):** a native SIMD exact scan (jvector `VectorUtil` brute force, multi-threaded). It is the study `../exact-scan-microbench-20261106/`, queued separately.

## Arms (one fresh process per size, arm and phase-kind; never pooled across packages)
| arm | process | what |
|---|---|---|
| build G | `amp.py build ... G` | create database, `insert_many` of N rows (`ARRAY_OF_FLOATS`), `CREATE INDEX ... LSM_VECTOR METADATA {dimensions d, similarity COSINE}` with engine defaults, `build_graph_now()` only if the graph is short. Records load and graph build seconds, build-peak RSS per phase, disk. |
| build X | `amp.py build ... X` | the same rows, no index (the exact arm's database, checked by `SELECT FROM schema:indexes`). |
| query G | `amp.py query ... G` | a FRESH process opens the G database, `warm_up()`, untimed warm-up, 100 timed queries (30 at 1M): `SELECT id FROM (SELECT expand(vectorNeighbors('Memory[embedding]', ?, 10, { efSearch: 100 })))`. |
| query X | `amp.py query ... X` | a fresh process opens the X database, 100 timed queries (30 at 1M): `SELECT id, vectorCosineSimilarity(embedding, ?) AS s FROM Memory ORDER BY s DESC LIMIT 10`. |
| query Z | `amp.py query ... G` again | A/A: a second fresh process on the same G database. Its difference from G is the run-to-run noise floor of the profile. |

Build and query are separate processes on purpose: the steady state of a served or reopened database (open, warm, query) is not the state of the process that built it. Data: the 1536-d dbpedia-openai3 1M cell `base.npy` (999,000 rows, unit norm) and `q.npy`; 768-d = first 768 coordinates renormalised in float64 (the truncation `am_exact.py data` validated against the 768-d prep, max deviation under 1e-5); N = the first N rows; queries 0..99 of `q.npy` (warm-up queries 100..199). The source is read with plain file reads, never mmap, so no file pages of the source count into RssFile. Everything else (SQL text, schema, `insert_many` path with Python lists, engine start-up) is copied from `am_exact.py`.

## Matrix (stages, each a queue line, each gated on the previous)
| stage | dimension | N | reps | cells (processes) |
|---|---|---|---|---|
| `dry` | 768 and 1536 | 1,000 | 1 | 2 pkg x 2 dim x 5 = 20, plumbing only, numbers are not data |
| `main768` | 768 | 1k, 3k, 10k, 30k, 100k, 300k | 3 | 3 reps x 2 pkg x 6 N x 5 = 180 |
| `d1536` | 1536 | 1k, 10k, 100k, 300k | 3 | 3 x 2 x 4 x 5 = 120 |
| `m1` | 768 | 999,000 ("1M": the cell has 999,000 base rows) | 3 | 3 x 2 x 1 x 5 = 30, heap 8g |

Packages: native `arcadedb` 26.11.1 and `arcadedb-jvm` 26.11.1 (the released pair: bindings 2f28a328be, engine a3a5d12457; sha256 in `env.sh`, checked before every cell; `INFO engine_version` and the build prefix checked in the process), `ARCADEDB_VECTOR_PROVIDER=native` as the timed study (Highway for the native wheel; it maps a library, which shows in RssFile), Python 3.12, `uv run --no-project --offline`. Heap fixed and recorded: JVM `start_jvm(heap_size="4g")` and native isolate `-Xmx4g` (8g for `m1`). Cores 8-13 for the cell (the graph build uses cores minus one threads), sidecar on 15, never 0-3 or 6,7. Order within a rep: build G, build X, then the three query processes in a rotated order (G X Z, X Z G, Z G X by rep); databases are deleted after each (package, size, rep).

## Memory definitions (written before any run; `score.py` implements them)
- In-process readings are `/proc/self/status` `VmRSS`, `RssAnon`, `RssFile`, `VmHWM` at every PHASE line; `VmHWM` is reset by `clear_refs` at each `*_start` phase, so a peak belongs to one phase (load, graph build, queries). On the JVM, `System.gc()` runs before every settled reading and the Java heap used and committed are printed (the native isolate has no such probe: not read). Settled = 3 s idle after the phase (JVM: after a forced GC).
- **Floor** = settled RSS at phase `engine_up` (engine started, no database). **Marginal RSS** = a settled RSS minus the floor. **Steady state**: after build (build processes), after open and warm-up (before the queries), after the queries (query processes). **Bytes per vector** = marginal after queries / N. **Overhead over raw** = marginal / (N x d x 4), printed next to the raw size `N x d x 4`; G over raw and X over raw are separate rows.
- **Disk** = apparent and allocated bytes of the database directory after close (in-process walk) and the sidecar peak. **Build peak** = `VmHWM` during `load` and during `index`. **Build time** = `load_s`, `build_s` (CREATE INDEX plus any extra build).
- The sidecar (`../resource-profile-20261106/with_sidecar.sh`: PSS from `smaps_rollup`, IO, CPU, threads, load, MemAvailable, disk walk, cgroup) is labelled `sidecar`; its process tree includes the `uv run` launcher (a few tens of MiB), so headline figures are the in-process ones. No `jcmd` (not found on PATH; the in-process JVM heap reading replaces it).
- Query p50 over the timed queries is a sanity link; recall of G against X's ids is printed as a sanity line.

## The ten points of DECISIONS #240, as they apply to an information study
1. **Question and arms.** Above. Z = G again is the A/A. Arms pinned by wheel sha256 and engine build check; `CHECK` lines in every cell.
2. **Figures by role.** All figures are information figures. No gating figures, no controls.
3. **Verdict rule.** None. There is no SHIP, DROP or GRAY. No claim about speed, and no claim that "the graph costs X times the memory" beyond the host, packages, heap and sizes listed in the tables.
4. **Validity.** A cell without `CHECK ok` is kept on disk and listed under "Cells without CHECK ok", not in the tables. A cell whose Z differs from G by more than the spread of G's own reps is flagged in the report text, not dropped.
5. **Stopping rule.** The plan above is fixed. No extra reps because a result looks interesting; a failed cell (OOM at 1M, for instance) is reported as a failed cell, with its stderr tail, and is not retried.
6. **Confirmatory rerun.** None declared.
7. **Non-speed adoption.** Not applicable (nothing is adopted from this study).
8. **Changes after a run.** A change after any run is a new study folder or a dated amendment written before the new run.
9. **Reporting.** `score.py` generates every number from the cell files (medians with [min, max] over 3 reps; n shown); the commits measured are the wheel sha256s; failed and invalid cells stay on disk.
10. **Precedent.** The timed study's own protocol, which this one does not change and does not read results of.
11. **Resource profile (point 11).** This study IS the profile: sidecar and in-process figures as above, collected from outside where possible, never gating.

## Estimate (a model; the dry run's timings replace it)
Basis: `../exact-vs-graph-agent-memory-20261101/logs/prep-rel.out` (JVM, cores 8-13: load 8.6 s and CREATE INDEX 38.4 s at 100k, 3.2 s and 9.8 s at 30k), `probe-summary.txt` (SQL scan 0.58 to 0.87 us per row, so 0.25 s per query at 300k, about 0.8 s at 1M), and an assumed 35 s of fixed cost per process (uv start, engine start, five settle waits). Per (rep, package): `main768` about 24 min, `d1536` about 23 min, `m1` about 20 min (graph build at 1M assumed 600 to 900 s, the unknown). Stages: dry about 12 min; `main768` 6 runs about 2.4 h; `d1536` about 2.3 h; `m1` about 2 h. **Total about 6.7 h of the heavy lane, MEASURE 0, so the quiet flag is up and the timed queue is paused for all of it.** The three big stages are separate lines so any can be cut. 1M fits only as the last stage with heap 8g; whether the 4 GB heap would hold a 1M graph build is unknown (the timed study never went past 110k), which is why `m1` gets 8g and a failure is reported as a result.
Disk: about 1.2 GB peak at 300k x 768 (a G and an X database), 3.5 GB at 1M, deleted after each rep.

## Queue lines (MEASURE-QUEUE.txt, tail of the file; markers in `~/build-scratch/exact-vs-graph-memory-20261106/markers/`)
`evg-mem-dry` (MEASURE 0, JOB_MEM_GB 6, 8-13, runs when the lane reaches it), then `evg-mem-main768` (JOB_MEM_GB 9), `evg-mem-d1536` (10), `evg-mem-m1` (14), each `after=any:` the previous stage's `.OK` or `.FAILED` marker and each refusing to start unless `dry.OK` exists (exit 3, marked failed, nothing waits behind a dead gate). JOB_MEM_GB of 8 and above start only from 03:00 KST (heavy window until 2026-11-22).

## DECISIONS-style note (README only; DECISIONS.md not edited)
2026-11-06: this folder is the separate untimed paired profile of both arms that DECISIONS #249 decision 3 promised ("a separate untimed paired profile run of both arms gives the JVM-versus-native memory columns later, without touching either timed pass"). It feeds the proposal "adaptive exact path below a candidate count" (maintainers decide). The follow-up on SIMD scan speed is `../exact-scan-microbench-20261106/`.
