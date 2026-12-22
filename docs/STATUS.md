# Status

Experimental. The crate is in `rust/` ([rust/README.md](../rust/README.md)). The scripts, rules and reports of the first experiment are in [`research/earlier-studies/`](../research/earlier-studies); its raw run logs are not published. The studies run for this repository keep their rules and result files under `results/`, listed with what they do not claim in [EVIDENCE.md](EVIDENCE.md), and the screens are in [SCREEN-IDEAS.md](SCREEN-IDEAS.md), failed ideas included. The timed studies compare two arms (two versions of the code, or two settings) on one machine and give ratios, not a platform's speed. [One timed comparison with FAISS HNSW](BENCHMARKS.md#timed-comparison-with-faiss-hnsw-rust-2026-12-22) is apart from them. The first experiment and the screens up to S45 ran on an earlier Java implementation, which was removed on 2026-12-17 (last state: branch `java-final`); the figures from those runs say so, and they are to be proven again on Rust.

**Current work (2026-12-22).** The core bake-off ([#752](https://github.com/humemai/tiervec/issues/752)) compares vector index libraries and their code widths on one harness at 1,000,000 vectors. The [first results](https://github.com/humemai/tiervec/issues/752#issuecomment-7957650185) are in: hnswlib, DiskANN3, FAISS, and tiervec with 4-bit codes meet the limits so far (one run each, more settings are running). tiervec's memory at the peak was several times that at the end of the run. The likely cause is that merges build the large graph again (inferred, not measured per phase), so merges that keep it come first ([#773](https://github.com/humemai/tiervec/issues/773)). The best pieces are to be ported into the tiervec core, and there is no date. [The roadmap](ROADMAP.md#the-core-bake-off-at-1m) has the three choices that the bake-off decides. The 0.2.0 release, the adapters other than SQLite, the 10M and 100M gates, and the paper wait for it. In the update test of [#723](https://github.com/humemai/tiervec/issues/723), tiervec inside SQLite with its default settings [met every limit at 1,000,000 vectors](https://github.com/humemai/tiervec/issues/723#issuecomment-7947304770) in all four runs (one run each).

**Next release.** There is no further release until the Rust build passes the gates of [#321](https://github.com/humemai/tiervec/issues/321): the published large sizes of two real data sets (10,000,000 rows of Cohere Wikipedia at 768 dimensions, all 7,414,023 vectors of the Caselaw single-vector set at 1,536 dimensions), one large shared memory and thousands of small ones, on default settings. They are not run on Rust yet ([what does not exist yet](#what-does-not-exist-yet)), and the work is listed in [ROADMAP.md](ROADMAP.md#the-next-release).

## What exists

CI (`rust.yml`, `conformance.yml`) runs the tests below on every pull request that changes the crate, on Linux x86-64 and arm64; the directory lock tests also run on macOS and Windows. The conformance set ([CONFORMANCE.md](CONFORMANCE.md)) checks that the crate reads the golden index directories that the Java build wrote, and answers as it did.

| Part | What exists | Tests (`rust/tests`, and tests in `rust/src`) |
|---|---|---|
| Flat tier | `FlatIndex` with exact, SQ8 and binary scans, compaction, `serialize` and `load` | unit tests in `src/flat.rs` |
| Kernels | fp32 dot and squared L2 and the SQ8 dot, in a fixed summation order, chosen at run time: portable, AVX2 with FMA, NEON ([QUANTIZATION.md](QUANTIZATION.md)). Not done: AVX-512 for the float kernels, and SVE. int8 and fp16 kernels are on `main` ([PR #650](https://github.com/humemai/tiervec/pull/650)) | `src/kernel.rs` (every form against the portable form), `tests/conformance.rs` |
| Graph tier | HNSW build and search over sealed segments, delete, consolidate, optional SQ8 codes, SQ8-only mode, optional fp16 copy, mapped vectors, one segment file with a CRC32C per section | `tests/graph_build_parallel.rs`, `tests/sq8_only.rs`, `tests/fp16_copy.rs`, `tests/mapped.rs`, `tests/small_segments.rs` |
| IVF | `IvfIndex` as a standalone index: lazy training, retrain, drift, compaction | unit tests in `src/ivf.rs` |
| Tier | `TieredIndex`: exact tail, sealed graph segments, seal, merge (rebuild and insert), tombstones marked on the rows with the version that hid them, `apply(batch)`, `rebuild_from_snapshot`, `checkpoint` and `open` (segments, tombstones, the tail, and a manifest per generation, [format](SEGMENT-FORMAT.md)), and `open_records` with a record source (epoch check, durable prefix, liveness check, replay), the background worker, the memory budget and layout | `tests/model.rs`, `tests/merge_insert.rs`, `tests/worker.rs`, `tests/maintain.rs`, `tests/budget.rs`, `tests/layout.rs`, `tests/host.rs`, `tests/record_source.rs`, `tests/open_probe.rs`, `tests/crash.rs` |
| Search context | deadline and cancellation, partial results | `tests/search_context.rs` |
| Concurrency | the publish core under loom and shuttle schedules, and Miri on the safe core | `tests/loom.rs`, `tests/shuttle.rs`, the `miri` job |
| SQLite adapter | an index stored in the tables of a SQLite database, with seal, merge, maintain and store-once `create_over` | `tests/sqlite.rs`, `tests/sqlite_host.rs`, `tests/sqlite_host_fp16.rs`, `tests/sqlite_merge.rs` |
| Bindings and C interface | `rust/c` (C interface and header), `rust/py` (Python), `rust/node` (Node) | their own tests in CI |

## Record-id reuse and tombstones

A host database frees a record id and later gives it to a new record, so the tier sees `delete(id)` followed by `add(id, new_vector)`. `TieredIndex` marks every older copy of an id in its segments as hidden, with the version at which it was hidden, so the old copies stay hidden while the new vector is visible ([#5](https://github.com/humemai/tiervec/issues/5)). The tests use a model that holds the current vector of every id and keeps the older vectors, so a resurrected vector is recognised by its score (`tests/model.rs`, `tests/merge_insert.rs`). A deleted id, an older vector's score, a repeated id, a wrong score, or a reused id at rank 1 for its old vector fails the run.

A race that the first experiment found ([#26](https://github.com/humemai/tiervec/issues/26), [#28](https://github.com/humemai/tiervec/issues/28)) was fixed by giving each hidden row of a segment its own mark instead of a shared map ([#163](https://github.com/humemai/tiervec/issues/163)), and the Rust design has no shared map. A search reads one version of the tier when it starts and answers from it, so a search never waits for a write or a merge.

## Id epoch and replay

The host names its numbering of ids with an epoch ([#7](https://github.com/humemai/tiervec/issues/7), [ID-EPOCH-AND-REPLAY.md](ID-EPOCH-AND-REPLAY.md)). `rebuild_from_snapshot` rebuilds from the host's snapshot while writes go on: the library records the writes that arrive during the build and applies them after the swap. `checkpoint` stores the epoch and the high-water id in the manifest, and `open_records` discards persisted state of another epoch, drops held ids above what the host has, and replays the host's log (`tests/record_source.rs`). Not covered: power loss, a crash inside the replay itself, and a delete that the library persisted and the host then forgot (the host flushes its deletes before it lets the library checkpoint).

## Crashes

`tests/crash.rs` kills a process at each publish step and at random moments while writers and searchers run, also with mapped vectors, and compares the reopened directory with an exact model. Every search may return only ids that were live while it ran, with the score of a vector that was current then.

## Atomic batches

`apply(batch)` applies the adds and then the deletes of one host transaction under one hold of the write lock, and a search sees all of the batch or none of it ([#10](https://github.com/humemai/tiervec/issues/10)). Applying the same batch again changes nothing visible. `await_capacity` is the separate back-pressure check: `apply` never waits for the worker.

## Deadline and cancellation

The search calls that take a `SearchContext` stop when it says so ([#11](https://github.com/humemai/tiervec/issues/11)). A context that asks for partial results finds in the error the best hits of the tails and segments that were read to the end. The context is polled at the start, before each tail and each segment, and every `POLL_INTERVAL` candidates inside them (`tests/search_context.rs`).

## Graph self-search recall

The graph index is approximate, so a search for a vector that is equal to an inserted one can miss it ([#38](https://github.com/humemai/tiervec/issues/38)). Measured on the Java build at the default `ef` (100): at 100,000 to 200,000 vectors a query equal to an inserted vector was missed at about 1.2e-4 to 4.0e-4 per probe (1,600,000 probes in each of four modes). Every one of the 1,260 misses that were diagnosed was reachable from the entry point on layer 0, and a search at `ef` 1000 found 1,254 of them. These are measurements of the default `ef`, not a guarantee, and the same probe is not run on Rust yet. A host that needs read-your-writes without tolerance reads the id through the tail, which is exact.

## What does not exist yet

- The gate sizes: 10,000,000 rows at 768 dimensions and 7,414,023 at 1,536 on the Rust build. Nothing is measured at those sizes on Rust, and no release gate of [#321](https://github.com/humemai/tiervec/issues/321) has been run on it (the gates ran on the Java build, and the third run of the 10M gate missed its recall bar, [#627](https://github.com/humemai/tiervec/issues/627)).
- Serialization of IVF as a tier segment and of the flat tail. The graph segments and the tier have the format of [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md): reads copy the full vectors into the heap while they fit in the memory budget, and else only the vector section is memory-mapped, with no log of the writes between two checkpoints and every section verified at open. When `open` fails, the host falls back to a rebuild.
- Engine integration beyond SQLite. The SQLite adapter stores an index inside a SQLite file ([#576](https://github.com/humemai/tiervec/issues/576), [#587](https://github.com/humemai/tiervec/issues/587), [#595](https://github.com/humemai/tiervec/issues/595)). HumemDB storage is under design ([#499](https://github.com/humemai/tiervec/issues/499)), drop-in for `vec1` is [#500](https://github.com/humemai/tiervec/issues/500), and ArcadeDB through the C interface is [#649](https://github.com/humemai/tiervec/issues/649) ([ARCADEDB-INTEGRATION.md](ARCADEDB-INTEGRATION.md)). The comparison of tiervec's merges with JVector's compactor is done ([#249](https://github.com/humemai/tiervec/issues/249)).
- IVF as a segment type of the tier. `IvfIndex` is standalone.
- A stable API. Until 1.0 a breaking change to the supported surface needs a new minor version ([API.md](API.md#stability-policy-for-0x)). The version rule and the release steps are in [RELEASING.md](RELEASING.md).
- General speed figures. There is [one timed comparison with FAISS HNSW, on one machine and one data set](BENCHMARKS.md#timed-comparison-with-faiss-hnsw-rust-2026-12-22). The harness is in the repository ([BENCHMARKS.md](BENCHMARKS.md)). The committed result files ([EVIDENCE.md](EVIDENCE.md)) are recall results, counting screens, measured memory, and timed comparisons of two arms on one machine, which give ratios, not a platform's speed.
