# tiervec

A tiered vector index for agent-memory databases, in Rust.

**Status: experimental.** The API is not stable. The crate has a SQLite adapter that stores an index inside a SQLite file. No released database uses tiervec yet: HumemDB's vector search is SQLite's `vec1`. The Python and Node packages of tiervec ship the adapter. No general speed claim is made. The published measurements are recall results, counting screens, timed comparisons of two arms (two versions of the code, or two settings) on one machine ([docs/EVIDENCE.md](docs/EVIDENCE.md)), and [one timed comparison with FAISS HNSW, on one machine and one data set](docs/BENCHMARKS.md#timed-comparison-with-faiss-hnsw-rust-2026-12-22). [What is proven](#what-is-proven) says what the repository shows today, and [docs/STATUS.md](docs/STATUS.md) has the detail.

The earlier Java implementation was removed on 2026-12-17: its last state is the branch `java-final`, and its published releases (`0.1.0`, `0.1.1`) stay where they are. ArcadeDB will use the Rust core through its C interface ([#649](https://github.com/humemai/tiervec/issues/649)). Measurements in `results/` and `docs/` that ran on the Java build are kept as the record and say so.

**Current work (2026-12-25).** The engine of tiervec is not final. The core bake-off ([#752](https://github.com/humemai/tiervec/issues/752)) compares vector index libraries under constant adds, updates, and deletes at 100,000 and 1,000,000 vectors. Inside SQLite, four engines are tested at 100,000 vectors, three at 1,000,000, and the last two at 10,000,000. The bake-off decides which engine goes on: tiervec's own graph, or one of the other libraries. The comparison started again from the beginning on 2026-12-24 ([its order and rules](docs/ROADMAP.md#how-the-libraries-are-tested)), and the speed and CPU figures of earlier runs, with some of their recall and memory figures, are superseded. The 0.2.0 release waits for it, with no date. Results so far and what comes next: [status](docs/STATUS.md) and [roadmap](docs/ROADMAP.md#the-core-bake-off-at-1m).

**Next release.** There is no further release until the Rust build passes the release gates of [#321](https://github.com/humemai/tiervec/issues/321): the published large sizes of two real data sets (10,000,000 rows of Cohere Wikipedia at 768 dimensions, all 7,414,023 vectors of the Caselaw single-vector set at 1,536 dimensions), with both one large shared (team) memory and thousands of small memories supported, on default settings. Nothing is measured at that size on Rust yet. The plan and the pass bars are on the issue, and [docs/ROADMAP.md](docs/ROADMAP.md#the-next-release) lists the work. There is no date.

## What it is

A library of vector-index algorithms meant to live inside a database engine, in the same process, with no network between the engine and the index. Hosts: SQLite itself as an extension ([#500](https://github.com/humemai/tiervec/issues/500)), HumemDB on SQLite, and [ArcadeDB](https://github.com/ArcadeData/arcadedb), planned through the C interface of the Rust core with FFM downcalls ([#649](https://github.com/humemai/tiervec/issues/649), packaging [#652](https://github.com/humemai/tiervec/issues/652), [docs/ARCADEDB-INTEGRATION.md](docs/ARCADEDB-INTEGRATION.md)). The order is SQLite and HumemDB first, then ArcadeDB, then other databases as extensions to learn how hosts differ ([#665](https://github.com/humemai/tiervec/issues/665)). The terms are fixed in the [host contract](docs/HOST-CONTRACT.md): the core, a host, an adapter (one per host, shipped in the host's own form) and a binding (Python, Node, C, for direct use without a database). A database user reaches tiervec through the host's own query language and drivers, so there is no binding per database. The core never syncs or owns transactions: the index bytes go into the host's storage inside the host's transactions, and each vector is stored once, in the host's rows, at the precision the user chose (fp32 by default). What tiervec offers over other libraries is that placement, durability from the host's log, behavior under churn, and one core for every host; an advantage in speed is not shown: there is [one timed comparison with FAISS HNSW, on one machine and one data set](docs/BENCHMARKS.md#timed-comparison-with-faiss-hnsw-rust-2026-12-22), and the wider comparisons are open ([#752](https://github.com/humemai/tiervec/issues/752), [#502](https://github.com/humemai/tiervec/issues/502)).

The design aims at the workload of an agent's memory, in two shapes that are both requirements: one large memory that a team shares, up to 10 million vectors for the 0.2.0 gates (10,000,000 at 768 dimensions and 7,414,023 at 1,536), and thousands of small memories on one machine. The next target is 100 million vectors at 768 dimensions on a 64 GB machine, with codes of 1, 2 or 4 bits in memory and the full vectors on disk, measured small first (1M, 10M, then 100M; [#60](https://github.com/humemai/tiervec/issues/60), [#74](https://github.com/humemai/tiervec/issues/74)). It is not a goal of 0.2.0. Both have a steady stream of small writes, deletes and updates, and queries that must see a write right away. Whether it is the best choice for that workload is not shown. [docs/AGENT-MEMORY-BENCHMARK.md](docs/AGENT-MEMORY-BENCHMARK.md) defines the benchmark that would settle it.

- **Exact tail.** Recent writes sit in a bounded buffer with no graph, and every search reads all of it, so a write is visible to the next query without waiting for an index build. A large buffer of an index with SQ8 graphs is read on 8-bit codes first, and the rows that can still be among the best are then scored in fp32, so the hits are those of an fp32 scan, up to rounding.
- **Sealed segments.** Older vectors live in immutable HNSW graph segments. Below a size threshold (`small_limit`) no graph is built and every search is a scan of the new rows. Segments are merged in the background and swapped in atomically.
- **Tombstones that carry a version** handle deletes and updates, including ids that a database reuses after a delete. A search reads one version of the index and never waits for a write.
- **Kernels chosen at run time** for the CPU that runs them, with a portable form of each ([Hardware and quantization](#hardware-and-quantization)).

**Many small collections.** Use one `TieredIndex` per collection, all on one `HostEnv`. One study on generated data (Java build) compared that with one shared tier and a filter, and gives the costs ([docs/BENCHMARKS.md](docs/BENCHMARKS.md#many-small-collections)). The advice is for small memories and assumes that one holds hundreds to a few thousand vectors, a size that rests on benchmark datasets, not on deployed memories ([#263](https://github.com/humemai/tiervec/issues/263)). It says nothing about a large shared memory ([#60](https://github.com/humemai/tiervec/issues/60)).

The crate also holds a standalone IVF (inverted file) index, which is not a tier segment yet. The host engine owns persistence, transactions and recovery: the tier can rebuild all of its derived state from the raw vectors. A tier checkpoints to a directory of segment files with a manifest, or into the tables of a SQLite database ([docs/SEGMENT-FORMAT.md](docs/SEGMENT-FORMAT.md)). [docs/DESIGN.md](docs/DESIGN.md) describes what the code does.

## Hardware and quantization

Vectors can be kept as SQ8 codes (one byte per dimension), as an fp16 copy, or, in the flat index, as binary codes, with the full vectors read only to rescore. SQ8-only mode keeps no full vector at all, for a host that stores every vector in its own records. The int8 and fp16 kernels and the build precision (fp32, fp16, SQ8, SQ8 symmetric) are on `main` ([PR #650](https://github.com/humemai/tiervec/pull/650)); codes of 1, 2 and 4 bits (RaBitQ, with an error bound) are on `main` ([PR #655](https://github.com/humemai/tiervec/pull/655)), and the widths 1, 2, 4, 8 and 16 bits are screened side by side on x86 without VNNI, x86 with VNNI and Arm ([#74](https://github.com/humemai/tiervec/issues/74)). The kernels are picked at run time from what the CPU has (portable, AVX2, NEON, and AVX-VNNI, Arm `sdot` and F16C), so one build runs on old and new CPUs and no build is tied to one CPU. The crate sets `rust-version = "1.98"` as its minimum, and builds use the toolchain pinned in `rust/rust-toolchain.toml`. Every kernel has a portable form that gives the same answer, and each screen records the kernel and the CPU that ran it, Arm included. Details and sources: [docs/QUANTIZATION.md](docs/QUANTIZATION.md).

## What is proven

Every row says what the repository itself shows, and links the evidence. "Not measured yet" means no number is published here. Where a claim was proven only on the earlier Java build, the row says so and says it is to be proven again on Rust.

| Question | Where it stands | Evidence |
|---|---|---|
| Does it build and pass its tests? | Yes. CI (`rust.yml`) formats, lints with `clippy -D warnings`, and tests the crate on Linux x86-64 and arm64, and runs the directory lock tests on Linux, macOS and Windows. The tests include crash tests (a process killed at each publish step, also with mapped vectors), model tests against an exact model, loom and shuttle schedules of the write path, and Miri. | [rust/README.md](rust/README.md), [Platform support](#platform-support) |
| Same answers as the Java build | The conformance set of golden index directories written by the Java build: Rust passes 38 of 38 cases, and 54 of 55 listed capabilities are done. This is the record of the parity work, which ended with the removal of Java. | [docs/RUST-PARITY.md](docs/RUST-PARITY.md), [docs/CONFORMANCE.md](docs/CONFORMANCE.md) |
| Speed and recall at scale | Barely measured: recall at 100,000 and about 1,000,000 vectors, one build per arm. Speed is compared with another library in [one timed study](docs/BENCHMARKS.md#timed-comparison-with-faiss-hnsw-rust-2026-12-22) on one machine and one data set, and nothing is measured at 7.4 or 10 million. On one set of real embeddings (DBpedia with OpenAI embeddings, cut to 768 dimensions, 1,000 queries) the default build has recall@10 0.9943 at 100,000 vectors and 0.9763 at 999,000, at `ef` 100. On generated clustered Gaussian data the same defaults have 1.0000 at 100,000 and 0.5830 at 1,000,000. The runs used low-power or efficiency cores and were not timed studies, so their latency columns show a direction only. CI runs the harness at 10,000 vectors as a smoke test. | [docs/EVIDENCE.md](docs/EVIDENCE.md), [docs/BENCHMARKS.md](docs/BENCHMARKS.md), [docs/STATUS.md](docs/STATUS.md) |
| Concurrent readers and writers | Tested at small sizes on Rust: the crash tests, the threaded model test, and the loom, shuttle and Miri jobs. Concurrent writers at scale: not proven ([#60](https://github.com/humemai/tiervec/issues/60)). | [docs/STATUS.md](docs/STATUS.md#record-id-reuse-and-tombstones) |
| Deletes, updates, reused ids, atomic batches | Tested on Rust, including a search that runs during a merge or a seal (`tests/model.rs`, `tests/merge_insert.rs`, `tests/worker.rs`). | [docs/STATUS.md](docs/STATUS.md#record-id-reuse-and-tombstones) |
| Restart and recovery | A tier can be checkpointed and reopened, deleted and replaced ids and the rows of its tail included. Tests stop the publish after each step, flip bits in every byte that a CRC covers, and open the directories that a power cut could leave if the flushes keep the documented order. That is a model, so power loss is not claimed. | [docs/SEGMENT-FORMAT.md](docs/SEGMENT-FORMAT.md), [docs/STATUS.md](docs/STATUS.md#id-epoch-and-replay) |
| Inside a database engine | SQLite: yes. The SQLite adapter stores an index inside a SQLite file, with merge, maintain and the store-once mode of `create_over` ([#576](https://github.com/humemai/tiervec/issues/576), [#587](https://github.com/humemai/tiervec/issues/587), [#595](https://github.com/humemai/tiervec/issues/595), [#577](https://github.com/humemai/tiervec/issues/577)). HumemDB: not yet; moving the SQLite adapter into HumemDB is open ([#849](https://github.com/humemai/tiervec/issues/849)). ArcadeDB: planned through the C interface ([#649](https://github.com/humemai/tiervec/issues/649)); nothing goes to ArcadeData/arcadedb. | [docs/HOST-CONTRACT.md](docs/HOST-CONTRACT.md#status-of-every-guarantee), [docs/ARCADEDB-INTEGRATION.md](docs/ARCADEDB-INTEGRATION.md) |
| Release | `0.1.0` and `0.1.1` are the Java releases and stay on Maven Central. No Rust release is out yet. The next release waits for the gates of [#321](https://github.com/humemai/tiervec/issues/321), which are not met. | [CHANGELOG.md](CHANGELOG.md), [docs/RELEASING.md](docs/RELEASING.md) |

**Known limits**

- Graph search is approximate. At the default `ef` (100), a query equal to an inserted vector was missed at about 1.2e-4 to 4.0e-4 per probe at 100,000 to 200,000 vectors (Java build; to be measured again on Rust), and the rate rises with the size of the index ([details](docs/STATUS.md#graph-self-search-recall)).
- A memory above `small_limit` (1,000 rows) that receives a few writes a minute seals a segment of a few rows about once a minute (the seal by age), and the merges then rebuild graph rows: 13.6 to 38.4 times the graph rows built per row written in screen S26 (Java build). Every fix screened (S27, S28) cost search work or recall, so the default stays ([#297](https://github.com/humemai/tiervec/issues/297)).
- A filtered search with a small allowed share (about 0.01) spends most of its cost on a walk that falls back to an exact scan. `scan_below` (default 0.02, 0 turns it off) ends that walk early: a walk that has asked the filter more than 5 times `ef` and has not ended takes a sample, and when the sample says that the filter allows at most that share, the allowed rows are scanned exactly. A scan asks the filter about every row, so a host with a costly filter may want a smaller value ([#12](https://github.com/humemai/tiervec/issues/12), [docs/DESIGN.md](docs/DESIGN.md#segment-graphs), [results/298w](results/298w)).
- Only `checkpoint` publishes to disk: what was applied after the last one is replayed by the host. The one setting a host must give is the memory budget (`HostEnv`): the library picks the segment size, the storage, and the codes, fp32 on the heap while it fits, else SQ8 codes on the heap with the full vectors in mapped segment files. The rules are arithmetic and no memory or speed of them is measured yet ([docs/DESIGN.md](docs/DESIGN.md#memory-budget-and-layout)).
- SQ8-only mode (`graph.sq8_only`, off by default; a sealed row, and a build, hold the 8-bit codes and no full vector) holds on the two OpenAI embedding sets and not on every model family (on `gte-small` recall@10 stayed at 0.92), so check the recall of the codes on a sample of your own vectors first ([#562](https://github.com/humemai/tiervec/issues/562)).
- A graph segment of 50,000 rows or more that walks on SQ8 codes measures the search beam it needs when it is built, and a search that names no effort uses it (at least `compactEfSearch`); a merge that copies its graph keeps the number until half of the rows have changed. The measure is made on stored rows left out of their own walk, which is not the same as new queries: the estimate was above the recall of real queries on some data, so the recall of your own queries is still the test ([docs/DESIGN.md](docs/DESIGN.md#measured-effort), [#746](https://github.com/humemai/tiervec/issues/746)).
- Memory per row: in a screen at 100,000 rows of dimension 768 (Java build), the fewest bytes came from mapped vectors without codes, 266 to 271 bytes held per live row against 3,855 to 3,864 with fp32 vectors on the heap, at the price that every distance of a graph walk reads the mapped file ([S14](docs/SCREEN-IDEAS.md#s14-results), [#164](https://github.com/humemai/tiervec/issues/164)).
- A search answers from the state of the index when it started and keeps that state in memory until it returns, so a long search holds on to segments that a merge has replaced meanwhile. There is no search at an older state that the caller chooses.

## Build and test

The Rust crate is built and tested in `rust/` (the toolchain is pinned in `rust/rust-toolchain.toml`):

```
cd rust
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --release --locked
```

The CI workflow is `.github/workflows/rust.yml`. The Python bindings are in `rust/py` and the Node bindings in `rust/node` ([rust/README.md](rust/README.md)).

## Platform support

The Rust CI (`rust.yml`) runs on Linux x86-64 and arm64, and the directory lock tests on Linux, macOS and Windows. Other platforms are best effort (macOS on Intel has no package and no CI job). Windows on ARM is out until the toolchain around it supports it. The float kernels do not use AVX-512, and no kernel uses SVE ([#52](https://github.com/humemai/tiervec/issues/52)).

## Documentation

The pages below are published at <https://docs.humem.ai/tiervec/>. The default version is `latest`, the newest release (`0.1.1`). The site has released versions only. The site is built from the Markdown files of this repository ([how to build it](CONTRIBUTING.md#build-the-documentation)). tiervec is a research project as much as a library, so both parts are documented.

**The software**

- [docs/API.md](docs/API.md): the public types of the crate and what may change in a 0.x release.
- [docs/DESIGN.md](docs/DESIGN.md): the architecture and the knobs of the tier configuration.
- [docs/QUANTIZATION.md](docs/QUANTIZATION.md): the vector codes, the CPU kernels chosen at run time, and the toolchain.
- [docs/HOST-CONTRACT.md](docs/HOST-CONTRACT.md): what a host database must provide and what the library guarantees, with the status of each line.
- [docs/ID-EPOCH-AND-REPLAY.md](docs/ID-EPOCH-AND-REPLAY.md): how ids are numbered, the epoch rule, and replay after a restart.
- [docs/ARCADEDB-INTEGRATION.md](docs/ARCADEDB-INTEGRATION.md): how ArcadeDB is to use the Rust core through its C interface.
- [docs/SEGMENT-FORMAT.md](docs/SEGMENT-FORMAT.md): the segment file, the manifest, the publish order, and reopen.
- [docs/BENCHMARKS.md](docs/BENCHMARKS.md): the benchmark programs and what a result file holds.
- [rust/README.md](rust/README.md): the crate, its C interface, the SQLite adapter, and the Python and Node bindings.
- [docs/RUST-PARITY.md](docs/RUST-PARITY.md) and [docs/CONFORMANCE.md](docs/CONFORMANCE.md): the record of the parity work with the earlier Java build and the golden set that still guards the file format.
- [docs/STATUS.md](docs/STATUS.md): what exists, what does not exist yet.
- [docs/ROADMAP.md](docs/ROADMAP.md): what is planned and in what order, with the open issues, and the non-goals.
- [docs/RELEASING.md](docs/RELEASING.md): the version rule and the steps of a release. [CHANGELOG.md](CHANGELOG.md) lists the changes.

**The research**

- [docs/VEC1-INTERNALS.md](docs/VEC1-INTERNALS.md): how SQLite's `vec1` extension stores, indexes, searches, and commits vectors, read from its source, and what a tiervec index inside a SQLite file must match or can do better.
- [docs/TIER-POLICY.md](docs/TIER-POLICY.md): which algorithm and which vector codes each tier uses and why, the candidates for each, a proposed configuration per tier, and the studies that would decide its defaults. A proposal; it changes no default.
- [docs/AGENT-MEMORY-BENCHMARK.md](docs/AGENT-MEMORY-BENCHMARK.md): the definition of the agent-memory benchmark.
- [docs/SCREEN-IDEAS.md](docs/SCREEN-IDEAS.md): the screens, each with its rules written before the run and its result, parked ideas included.
- [docs/EVIDENCE.md](docs/EVIDENCE.md): the studies and their result files under `results/`.
- [research/README.md](research/README.md): plans, scripts, and records of studies that are not part of the build.

## Contributing and support

- [CONTRIBUTING.md](CONTRIBUTING.md): how to build, test and open a pull request.
- [SUPPORT.md](SUPPORT.md): who maintains tiervec and where to ask for help.
- [SECURITY.md](SECURITY.md): how to report a security problem privately.

## Citation

To cite tiervec, use the "Cite this repository" button on GitHub, which reads [CITATION.cff](CITATION.cff). Name the version or the commit that you used.

## License

Apache-2.0, see [LICENSE](LICENSE). Papers and libraries this work builds on are listed in [THIRD_PARTY.md](THIRD_PARTY.md).
