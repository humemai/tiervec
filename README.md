# tiervec

A tiered vector index for agent-memory databases on the JVM.

**Status: experimental.** The API is not stable, the first release is `0.1.0`, and the Rust crate has a SQLite adapter that stores an index inside a SQLite file. Nothing is wired into HumemDB or ArcadeDB yet. No absolute speed is claimed: the published measurements are recall results, counting screens, and timed comparisons of two arms (two versions of the code, or two settings) on one machine, which give ratios between them ([docs/EVIDENCE.md](docs/EVIDENCE.md)). [What is proven](#what-is-proven) says what the repository shows today, and [docs/STATUS.md](docs/STATUS.md) has the detail.

**Java is parked (2026-12-17, owner decision).** The Rust crate in `rust/` is the implementation: HumemDB uses it, and the Python and Node packages ship it. The Java build in `java/` stays buildable and its CI stays, but it gets bug fixes only: no new features, studies or gates. Rust no longer follows Java. ArcadeDB will use the Rust core through its C interface ([#649](https://github.com/humemai/tiervec/issues/649)). Past Java screens and results stay as the record. The release gates of #321 move to the Rust build.

**Next release.** There is no further release until tiervec passes the release gates of [#321](https://github.com/humemai/tiervec/issues/321): the published large sizes of two real data sets (10,000,000 rows of Cohere Wikipedia at 768 dimensions, all 7,414,023 vectors of the Caselaw single-vector set at 1,536 dimensions), with both one large shared (team) memory and thousands of small memories supported, on default settings. It does not pass them today, and nothing is measured at that size. The plan and the pass bars are on the issue, and [docs/ROADMAP.md](docs/ROADMAP.md#the-next-release) lists the work. There is no date.

## What it is

A library of vector-index algorithms meant to live inside a database engine, in the same process, with no network between the engine and the index. Two hosts: SQLite (Rust build), which covers SQLite itself as an extension ([#500](https://github.com/humemai/tiervec/issues/500)) and HumemDB on SQLite, and [ArcadeDB](https://github.com/ArcadeData/arcadedb), planned through the Rust core's C interface ([#649](https://github.com/humemai/tiervec/issues/649)). The SQLite adapter comes first.

The design aims at the workload of an agent's memory, in two shapes that are both requirements: one large memory that a team shares, up to 10 million vectors (the gates use 10,000,000 at 768 dimensions and 7,414,023 at 1,536), and thousands of small memories on one machine. Both have a steady stream of small writes, deletes and updates, and queries that must see a write right away. Whether it is the best choice for that workload is not shown. [docs/RELATED-WORK.md](docs/RELATED-WORK.md) compares each design choice with published research and current systems and says where tiervec is behind or unproven, and [docs/AGENT-MEMORY-BENCHMARK.md](docs/AGENT-MEMORY-BENCHMARK.md) defines the benchmark that would settle it. Its program replays writes, batches, searches, filtered searches, and restarts against exact answers and has run as untimed screens; the arms of other designs are built ([#160](https://github.com/humemai/tiervec/issues/160)), and the comparison with them under churn is not done ([#159](https://github.com/humemai/tiervec/issues/159)). [docs/RESEARCH-2026-11-30.md](docs/RESEARCH-2026-11-30.md) ranks the next experiments, and [docs/CREDIBILITY-2026-11-30.md](docs/CREDIBILITY-2026-11-30.md) says how far its sources can be trusted.

- **Exact tail.** Recent writes sit in a bounded buffer that is scanned exactly, so a write is visible to the next query without waiting for an index build.
- **Sealed segments.** Older vectors live in immutable HNSW graph segments. Below a size threshold no graph is built and every search is an exact scan. Segments are merged in the background and swapped in atomically.
- **Tombstones that carry a version** handle deletes and updates, including ids that a database reuses after a delete. A search reads one version of the index and never waits for a write.
- **Scalar twins of every kernel** (flat, IVF, and graph), chosen once per JVM, so every index, the graph tier and the tiered index included, also runs without the Vector API module.
- **Pure Java**, no native dependencies. It also builds into a GraalVM native image, where every kernel except hamming (fp32, int8, SQ8, and block) uses the Vector API too (see [Native image](#native-image)).

**Many small collections.** Use one `TieredIndex` per collection, all on one `HostEnv`. One study on generated data compared that with one shared tier and a filter, and gives the costs ([docs/BENCHMARKS.md](docs/BENCHMARKS.md#many-small-collections)). The advice is for small memories and assumes that one holds hundreds to a few thousand vectors, a size that rests on benchmark datasets, not on deployed memories ([#263](https://github.com/humemai/tiervec/issues/263)). It says nothing about a large shared memory ([#60](https://github.com/humemai/tiervec/issues/60)).

The repository also holds a standalone IVF (inverted file) index, which is not a tier segment yet. The host engine would own persistence, transactions and recovery: the tier can rebuild all of its derived state from the raw vectors. Serialization exists for the flat index and, as a first cut, for a settled tier: segment files with a manifest, written by `TieredIndex.checkpoint` and read by `TieredIndex.open` ([docs/SEGMENT-FORMAT.md](docs/SEGMENT-FORMAT.md)). [docs/DESIGN.md](docs/DESIGN.md) describes what the code does.

## What is proven

Every row says what the repository itself shows, and links the evidence. "Not measured yet" means no number is published here.

| Question | Where it stands | Evidence |
|---|---|---|
| Does it build and pass its tests? | Yes, on Linux x86-64 (JDK 21 and 25, fast and slow tests), Linux arm64, macOS arm64 and Windows x64 (fast tests on these three, and on Windows the two slow crash tests too). Native image smoke jobs run on the same four platforms. | [Platform support](#platform-support), [docs/STATUS.md](docs/STATUS.md#what-exists) |
| Sizes the tests use | The tests run on small collections. The long id-reuse test (`RidReuseBigLongTest`) and the long IVF program use 20,000 vectors, and the threaded graph program stays below 67,000. A self-search probe on the graph index ran at 100,000 to 200,000 vectors. | [docs/STATUS.md](docs/STATUS.md#graph-self-search-recall) |
| Speed and recall at scale | Barely measured: recall at 100,000 and about 1,000,000 vectors, one build per arm. Speed is not established, and nothing is measured at 7.4 or 10 million. On one set of real embeddings (DBpedia with OpenAI embeddings, cut to 768 dimensions, 1,000 queries) the default build has recall@10 0.9943 at 100,000 vectors and 0.9763 at 999,000, at `ef` 100. On generated clustered Gaussian data the same defaults have 1.0000 at 100,000 and 0.5830 at 1,000,000. The runs used low-power or efficiency cores and were not timed studies, so their latency columns show a direction only. CI runs the harness at 10,000 vectors as a smoke test. | [docs/EVIDENCE.md](docs/EVIDENCE.md), [docs/BENCHMARKS.md](docs/BENCHMARKS.md), [docs/STATUS.md](docs/STATUS.md) |
| Concurrent readers and writers | Tested at small sizes: threaded programs of 5 to 60 seconds, batch stress tests, tests that hold a search inside a merge or a seal, and a crash test that kills a process with several writers and searchers and compares the reopened index with an exact model. Concurrent writers at scale: not proven. | [docs/STATUS.md](docs/STATUS.md#record-id-reuse-and-tombstones), [docs/STATUS.md](docs/STATUS.md#kills-under-many-threads) |
| Deletes, updates, reused ids, atomic batches | Tested, including races between a search and a merge or a rebuild. The races found so far ([#3](https://github.com/humemai/tiervec/issues/3), [#26](https://github.com/humemai/tiervec/issues/26), [#28](https://github.com/humemai/tiervec/issues/28)) have tests. | [docs/STATUS.md](docs/STATUS.md#record-id-reuse-and-tombstones), [docs/STATUS.md](docs/STATUS.md#atomic-batches) |
| Restart and recovery | A tier can be checkpointed and reopened, deleted and replaced ids and the rows of its tail included. Tests stop the publish after each step (a simulated process kill, and a child JVM that halts itself at each step), flip bits in every byte that a CRC covers, forge files with valid CRCs, and open the directories that a power cut could leave if the flushes keep the documented order. The order itself is tested on a simulated file system that drops what was not flushed; that is a model, so power loss is not claimed. | [docs/SEGMENT-FORMAT.md](docs/SEGMENT-FORMAT.md), [docs/STATUS.md](docs/STATUS.md#id-epoch-and-replay) |
| Native image | Smoke tests build and run an image and compare every answer with an exact scan. They do not cover segment files, `rebuildFrom` or concurrent writers. The image is not published. | [docs/STATUS.md](docs/STATUS.md#what-does-not-exist-yet) |
| Inside a database engine | No. The Rust crate has a SQLite adapter that stores an index inside a SQLite file ([#576](https://github.com/humemai/tiervec/issues/576), [#587](https://github.com/humemai/tiervec/issues/587), [#595](https://github.com/humemai/tiervec/issues/595)). It is not wired into HumemDB or ArcadeDB yet. What ArcadeDB's index interface asks of a new index type is in [docs/ARCADEDB-INTEGRATION.md](docs/ARCADEDB-INTEGRATION.md). The comparison of tiervec's merges with JVector's compactor is done ([#249](https://github.com/humemai/tiervec/issues/249), [results/249](results/249/README.md)). Not wired yet. Decided 2026-12-09 and replaced on 2026-12-17: the Java build is parked, and ArcadeDB is to use the Rust core through its C interface ([#649](https://github.com/humemai/tiervec/issues/649)) instead of a Java integration ([#78](https://github.com/humemai/tiervec/issues/78), closed); the Rust build is for SQLite and HumemDB ([#499](https://github.com/humemai/tiervec/issues/499), [#500](https://github.com/humemai/tiervec/issues/500), [#502](https://github.com/humemai/tiervec/issues/502)); the design is to store inside the host database, each vector once. The SQLite mode of `create_over` ([#577](https://github.com/humemai/tiervec/issues/577)) does that for SQLite; storage in HumemDB is a goal under design ([#499](https://github.com/humemai/tiervec/issues/499)), not built: Rust checkpoints to a directory today. Nothing goes to ArcadeData/arcadedb. | [docs/PROVIDER-CONTRACT.md](docs/PROVIDER-CONTRACT.md#status-of-every-guarantee) |
| Release | `0.1.0` is the first release and `0.1.1` the newest. The Maven coordinates are `ai.humem:tiervec`. The API is not stable. The next release waits for the gates of [#321](https://github.com/humemai/tiervec/issues/321), which are not met. | [CHANGELOG.md](CHANGELOG.md), [docs/RELEASING.md](docs/RELEASING.md) |

**Known limits**

- Graph search is approximate. At the default `ef` (100), a query equal to an inserted vector is missed at about 1.2e-4 to 4.0e-4 per probe at 100,000 to 200,000 vectors, and the rate rises with the size of the index. A search at `ef` 1000 found 1,254 of the 1,260 misses that were diagnosed. The hardware of this measurement is not recorded. ([details](docs/STATUS.md#graph-self-search-recall))
- A memory above `smallLimit` (1,000 rows) that receives a few writes a minute seals a segment of a few rows about once a minute (the seal by age), and the merges then rebuild graph rows: 8.59 times the graph rows built per row written of the same tier without the seal by age in the CI check `age-seal-work.yml`, 13.6 to 38.4 times in screen S26. Every fix screened (S27, S28) cost search work or recall, so the default stays ([#297](https://github.com/humemai/tiervec/issues/297)).
- A filtered search with a small allowed share (about 0.01) spends most of its cost on a walk that falls back to an exact scan. `filterScanBelow` (Rust: `scan_below`) ends that walk early: a walk that has asked the filter more than 5 times `ef` and has not ended takes a sample, and when the sample says that the filter allows at most that share, the allowed rows are scanned exactly. Its default is 0.02 in both ports, and 0 turns it off. A filter that says how many ids it allows (`SizedIdFilter`) is scanned exactly when it allows at most `ef`. A scan asks the filter about every row, so a host with a costly filter may want a smaller value ([#12](https://github.com/humemai/tiervec/issues/12), [docs/DESIGN.md](docs/DESIGN.md#graph-index)). Taking the sample before the walk, as timed in [results/12/below](results/12/below), was slower than 0 when the filter allows exactly the rows nearest the query ([results/280](results/280), [results/298](results/298)); with walk first, no cell of 60 per port was slower by p50 or mean or lost recall ([results/298w](results/298w), [#298](https://github.com/humemai/tiervec/issues/298)). Java's mutable `GraphIndex` keeps the sample before its walk.
- Only `checkpoint` publishes to disk: what was applied after the last one is replayed by the host. `flush` is `checkpoint` into the directory of the last `checkpoint` or `open`; `clear` and `drop` delete the files and the in-memory state; `verify` reads every file and returns the problems as a list; `TieredIndex.openAsync` builds a cold index on the host executor under a build permit, and `Opening.awaitReady(deadline)` waits for it ([docs/PROVIDER-CONTRACT.md](docs/PROVIDER-CONTRACT.md)).  Every `checkpoint` of a tier that changed writes the whole tail again, and one with nothing to record writes no new generation ([docs/SEGMENT-FORMAT.md](docs/SEGMENT-FORMAT.md#a-checkpoint-with-nothing-to-record)). **One setting: the memory budget.** A host gives `HostEnv.memoryBudgetBytes()`, the heap that the index should stay within (without it, the maximum heap of the JVM is the budget), and the library picks the segment size, the storage, and the codes: fp32 on the heap while it fits, else SQ8 codes on the heap with the fp32 vectors in mapped segment files, which needs a directory (a first `checkpoint`, or `open`). It changes between the two without a graph rebuild or a reopen, and refuses a rebuild or a merge that cannot fit even then, naming the bytes needed ([docs/DESIGN.md](docs/DESIGN.md#memory-budget-and-layout)). The rules are arithmetic and no memory or speed of them is measured yet. Every setting stays optional: `vectorStorage` `HEAP` or `MAPPED`, `graph.sq8`, and `maxSegmentRows` fix a choice. Mapped vectors usually make fp32 searches slower ([docs/SEGMENT-FORMAT.md](docs/SEGMENT-FORMAT.md#mapped-vectors)).
- SQ8-only mode (`graph.sq8Only`, off by default, set when the index is created): a sealed row keeps its SQ8 codes and no fp32 vector, and a hit carries a code score instead of an exact one, for a host that already stores every vector in its own records. Screen S33 held on the two OpenAI embedding sets and not on every model family (on `gte-small` recall@10 stayed at 0.92), so check the recall of the codes on a sample of your own vectors first ([docs/DESIGN.md](docs/DESIGN.md#graph-index), [#562](https://github.com/humemai/tiervec/issues/562)).
- Memory per row: in a screen at 100,000 rows of dimension 768, the fewest bytes came from `vectorStorage=MAPPED` without codes, 266 to 271 bytes held per live row against 3,855 to 3,864 with fp32 vectors on the heap. The price is that every distance of a graph walk reads the mapped file. With `graph.sq8=true` as well, a row holds 1,178 to 1,184 bytes, and a walk reads fp32 vectors only to rescore its results. The screen mapped the segments by a reopen; resident memory and time are not measured for either setting, and the default turns to codes with mapped vectors only when fp32 does not fit in the budget ([what is missing](docs/SEGMENT-FORMAT.md#sq8-codes-with-mapped-vectors-not-measured-yet), [S14](docs/SCREEN-IDEAS.md#s14-results), [#164](https://github.com/humemai/tiervec/issues/164)).
- A search answers from the state of the index when it started and keeps that state in memory until it returns, so a long search holds on to segments that a merge has replaced meanwhile ([docs/DESIGN.md](docs/DESIGN.md#batches)). There is no search at an older state that the caller chooses.
- In a native image a result can differ from the JVM by rounding. AVX-512 and SVE are not used ([#52](https://github.com/humemai/tiervec/issues/52)).

## Build and test

The commands below are for the parked Java build (bug fixes only). The Rust build is checked in `rust.yml` (`cargo fmt --check`, `cargo clippy`, `cargo test` in `rust/`).

```
mvn -B -ntp -f java/pom.xml verify            # fast tests: Vector API kernels, then the scalar twins
mvn -B -ntp -f java/pom.xml verify -Pslow     # the long concurrency and stress tests (tag "slow")
```

The tests are test programs, wrapped as JUnit 5 tests. A wrapper runs the program, asserts that no check failed, and asserts that at least the expected number of checks ran. The benchmark harness is not part of the Maven build: [docs/BENCHMARKS.md](docs/BENCHMARKS.md) says how to compile and run it.

## Native image

The library runs in a GraalVM native image. The CI job `native image smoke` builds the scalar image, and the jobs `native image smoke (vector, ...)` build the vector image on x86-64 and arm64 Linux and on macOS arm64 (GraalVM Community 25.0.2). The scalar image also builds on arm64 Linux (`native image smoke (arm64 Linux)`) and on macOS arm64 (`native image smoke (macOS arm64)`). The job `native image smoke (vector, Windows x64)` builds the vector image on Windows x64; there is no scalar image job on Windows.

- In an image every kernel that has a Vector API form uses it through `NKernels` (flat, IVF, and graph): the fp32 `dot` and `l2sq`, the int8 dot, the SQ8 dots, and `block16`. The species is fixed when the image is built: 256 bits on x86-64, 128 bits on aarch64 (where the Vector API has no 32-bit byte species, so the byte kernels load 64 or 128 bits of bytes and split them into parts). The Vector API kernels of the JVM are more than 10 times slower than scalar code in an image, so the image does not use them; `NKernels` is the form that the image compiles to SIMD code.
- `hamming` has no Vector API form and stays scalar, in an image and on a JVM. AVX-512 and SVE are not used (the species stay 256 and 128 bits until measured).
- A result in an image can differ from a result on a JVM by rounding, because the lane sum of `NKernels` has the order of the instruction. Results are still bitwise equal between two calls on equal data within one image.
- To build an image with the Vector API kernels, give the image builder `--add-modules jdk.incubator.vector -H:+VectorAPISupport`. The jar carries `META-INF/native-image/ai.humem/tiervec/native-image.properties`, which sets `--initialize-at-build-time=ai.humem.tiervec.NKernels` for an application that has the jar on its class path; the species must be fixed at build time, or the kernels are slow. `-H:+VectorAPISupport` is an experimental option of GraalVM 25, and it needs GraalVM 25 or newer.
- Without `--add-modules jdk.incubator.vector` the image has the scalar twins for every kernel. `-Dai.humem.tiervec.scalar=true` forces the scalar twins in an image as well, when the property is set before the library is first used (an image takes `-D` options on its command line).
- The smoke program prints informational `SPEED` lines, one per kernel (`dot`, `dotI8`, `dotF8`, `dotF8x4`, and `block16` per block of 16 vectors), with the median time of 1,000,000 calls on 768 dimensions next to the scalar twin. They are not a bar.

## Requirements

- JDK 21 or newer. CI builds and tests with Temurin 21 and 25 on x86-64 Linux, and runs the fast tests on arm64 Linux (JDK 21 and 25) and arm64 macOS (JDK 21). The job `fast tests (Windows x64, JDK 21)` runs the fast tests on Windows x64, and `slow crash tests (Windows x64, JDK 21)` the two slow crash tests. What a checkpoint guarantees differs on Windows: see [the table in SEGMENT-FORMAT.md](docs/SEGMENT-FORMAT.md#guarantees-per-platform).
- Maven 3.9 or newer.
- The Vector API is an incubator module in these JDKs. Compile with `--add-modules jdk.incubator.vector`, and run with it to get the Vector API kernels; the `java/pom.xml` sets it for the compiler and for the test JVMs. At run time the module is optional: every kernel (flat, IVF, and graph) falls back to its scalar twin when the module is missing, or when `-Dai.humem.tiervec.scalar=true` is set.
- On a JVM with the Vector API, x86-64 vectorizes the fp32 `dot` and `l2sq`, the int8 dot, the SQ8 dots, and `block16`. On aarch64 (NEON, 128-bit float lanes) the fp32 `dot` and `l2sq` use the JVM kernels and the int8 dot, the SQ8 dots, and `block16` use the 128-bit forms of `NKernels`. `hamming` is scalar everywhere. A JVM with 128-bit lanes that is not aarch64 runs those four as scalar code. AVX-512 and SVE are not used ([#52](https://github.com/humemai/tiervec/issues/52)).
- Nothing else at run time. JUnit 5 is a test dependency.

## Platform support

There are three tiers. For tier 1, each row names the CI job that proves it. A job marked "required" must pass before a pull request can merge into `main`. The other jobs do not block it. The arm64 fast tests, the native image jobs and the slow tests do not run on an ordinary pull request: they run on `main` after the merge, and the slow tests also once a day and on a pull request that carries the label `ci:slow`. The fast tests of an ordinary pull request also leave out the tests tagged `postmerge`, which run on `main` after the merge. A job also does not run when a change touches no file it reads ([CONTRIBUTING.md](CONTRIBUTING.md#what-ci-runs-and-when)). All jobs run on GitHub-hosted runners.

**Tier 1: tested in CI on every change**

| Platform | Run by the job | CI job | Required |
|---|---|---|---|
| Linux x86-64, Temurin 21 | fast tests | `fast tests (JDK 21)` | yes |
| Linux x86-64, Temurin 25 | fast tests | `fast tests (JDK 25)` | yes |
| Workflow hygiene (actions pinned to a commit SHA) | lint | `Ensure SHA pinned actions` | yes |
| Linux x86-64, Temurin 21 and 25 | slow tests (long concurrency and stress) | `slow tests (JDK 21)`, `slow tests (JDK 25)` | no |
| Linux arm64, Temurin 21 and 25 | fast tests | `fast tests (arm64 Linux, JDK 21)`, `fast tests (arm64 Linux, JDK 25)` | no |
| macOS arm64, Temurin 21 | fast tests | `fast tests (arm64 macOS, JDK 21)` | no |
| Windows x64, Temurin 21 | fast tests | `fast tests (Windows x64, JDK 21)` | yes |
| Windows x64, Temurin 21 | slow crash tests (a process halted or killed during a checkpoint) | `slow crash tests (Windows x64, JDK 21)` | no |
| Linux x86-64, GraalVM Community 21.0.2 | native image smoke, scalar kernels | `native image smoke` | no |
| Linux arm64, GraalVM Community 21.0.2 | native image smoke, scalar kernels | `native image smoke (arm64 Linux)` | no |
| macOS arm64, GraalVM Community 21.0.2 | native image smoke, scalar kernels | `native image smoke (macOS arm64)` | no |
| Linux x86-64, GraalVM Community 25.0.2 | native image smoke, Vector API kernels | `native image smoke (vector, x86-64 Linux)` | no |
| Linux arm64, GraalVM Community 25.0.2 | native image smoke, Vector API kernels | `native image smoke (vector, arm64 Linux)` | no |
| macOS arm64, GraalVM Community 25.0.2 | native image smoke, Vector API kernels | `native image smoke (vector, macOS arm64)` | no |
| Windows x64, GraalVM Community 25.0.2 | native image smoke, Vector API kernels | `native image smoke (vector, Windows x64)` | no |

The full slow tests run on Linux x86-64 only; Windows x64 runs the two slow crash tests. There is no scalar-kernel native image job on Windows. The native image jobs run on a push to `main` that changes `java/src/main`, `java/src/smoke` or their workflow file. On a pull request they run only when it changes `java/src/smoke`, `META-INF/native-image`, `Kern.java`, `Kernels.java`, `NKernels.java` or their workflow file.

**Tier 2: measured.** None yet. The result files committed so far ([docs/EVIDENCE.md](docs/EVIDENCE.md)) are recall results, counting screens, measured memory, and timed comparisons of two arms on one machine. A ratio between two arms on one machine is not the speed of a platform, so they move no platform into this tier. The harness is described in [docs/BENCHMARKS.md](docs/BENCHMARKS.md); a row moves here when a result file with its hardware, JDK and commit is committed under `results/`. The `SPEED` lines that the native image jobs print are informational, and the graph self-search recall in [docs/STATUS.md](docs/STATUS.md#graph-self-search-recall) does not record its hardware. The shared GitHub runners are not a benchmark machine: a timing from them is a ratio between two things measured in the same run, not an absolute speed. A row moves here when its numbers and its hardware are published.

**Tier 3: best effort.** The code is plain Java 21 and has no native dependency, so it is expected to work, but nothing checks it and a problem there is fixed when it is cheap to do.

- macOS on Intel (x86-64): no CI job.
- Other JDK vendors and other JDK versions than 21 and 25: only Temurin 21 and 25 are tested.
- Other Linux distributions and other CPU features: the CI runners fix them. AVX-512 and SVE are not used ([#52](https://github.com/humemai/tiervec/issues/52)).

**Out:** Windows on ARM, until GraalVM and the libraries around it support it. Nothing here builds or tests it.

## Documentation

The pages below are published at <https://docs.humem.ai/tiervec/>. The default version is `latest`, the newest release (`0.1.1`). The version `dev` follows `main` and has changes that are not released yet. The site is built from the Markdown files of this repository ([how to build it](CONTRIBUTING.md#build-the-documentation)). tiervec is a research project as much as a library, so both parts are documented.

**The software**

- [docs/API.md](docs/API.md): the supported public classes, the internal ones, and what may change in a 0.x release.
- [docs/DESIGN.md](docs/DESIGN.md): the architecture and the knobs of the tier configuration.
- [docs/PROVIDER-CONTRACT.md](docs/PROVIDER-CONTRACT.md): what a host database must provide and what the library guarantees, with the status of each line.
- [docs/ID-EPOCH-AND-REPLAY.md](docs/ID-EPOCH-AND-REPLAY.md): how ids are numbered, the epoch rule, and replay after a restart.
- [docs/ARCADEDB-INTEGRATION.md](docs/ARCADEDB-INTEGRATION.md): what ArcadeDB's index interface asks of a new index type, compared with the host contract. Notes from reading source; nothing is built.
- [docs/SEGMENT-FORMAT.md](docs/SEGMENT-FORMAT.md): the segment file, the manifest, the publish order, and reopen, as the first cut implements them.
- [docs/BENCHMARKS.md](docs/BENCHMARKS.md): the benchmark harness, how to run it, and what a result file holds.
- [rust/README.md](rust/README.md): the Rust build, the implementation going forward (Java is parked, see the top of this page), for SQLite and HumemDB ([#499](https://github.com/humemai/tiervec/issues/499)). It reads the files that this library writes, and it writes them too (the in-memory write path, seal, the SQLite adapter's merge and maintain, and `create_over`). It is not published. Full parity with the Java build, writes included, was decided on 2026-12-08 and is reached except for one capability; Rust no longer follows Java. What exists is in [docs/RUST-PARITY.md](docs/RUST-PARITY.md) and the design in [docs/RUST-WRITE-PATH-DESIGN.md](docs/RUST-WRITE-PATH-DESIGN.md). [conformance/](conformance/README.md) holds golden index directories that the Java build writes and both builds read ([docs/CONFORMANCE.md](docs/CONFORMANCE.md)).
- [docs/STATUS.md](docs/STATUS.md): what exists, what does not exist yet.
- [docs/ROADMAP.md](docs/ROADMAP.md): what is planned and in what order, with the open issues, and the non-goals.
- [docs/RELEASING.md](docs/RELEASING.md): the version rule and the steps of a release. [CHANGELOG.md](CHANGELOG.md) lists the changes.

**The research**

- [docs/RELATED-WORK.md](docs/RELATED-WORK.md): each design choice compared with published research and current systems, with where tiervec is behind or unproven.
- [docs/VEC1-INTERNALS.md](docs/VEC1-INTERNALS.md): how SQLite's `vec1` extension stores, indexes, searches, and commits vectors, read from its source, and what a tiervec index inside a SQLite file must match or can do better.
- [docs/RESEARCH-2026-11-30.md](docs/RESEARCH-2026-11-30.md): what research and shipping software add for an index whose rows change all the time, with a ranked list of experiments.
- [docs/CREDIBILITY-2026-11-30.md](docs/CREDIBILITY-2026-11-30.md): how far the sources of that research can be trusted, and which conclusions rest on a weak one.
- [docs/TIER-POLICY.md](docs/TIER-POLICY.md): which algorithm and which vector codes each tier uses and why, the candidates for each, a proposed configuration per tier, and the studies that would decide its defaults. A proposal; it changes no default.
- [docs/AGENT-MEMORY-BENCHMARK.md](docs/AGENT-MEMORY-BENCHMARK.md): the definition of the agent-memory benchmark.
- [docs/SCREEN-IDEAS.md](docs/SCREEN-IDEAS.md): the screens, each with its rules written before the run and its result, parked ideas included.
- [docs/EVIDENCE.md](docs/EVIDENCE.md): the studies and their result files under `results/`.
- [research/README.md](research/README.md): plans, scripts, and records of studies that are not part of the build.

## Contributing and support

- [CONTRIBUTING.md](CONTRIBUTING.md): how to build, test and open a pull request.
- [SUPPORT.md](SUPPORT.md): who maintains tiervec and where to ask for help.
- [SECURITY.md](SECURITY.md): how to report a security problem privately.

## License

Apache-2.0, see [LICENSE](LICENSE). Papers and libraries this work builds on are listed in [THIRD_PARTY.md](THIRD_PARTY.md).
