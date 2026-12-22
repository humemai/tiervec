# Roadmap

The order of work follows the bar of the next release. Each item is a GitHub issue with a problem statement and a statement of when it is done. The list has no dates of its own (see [Milestones](#milestones)). What exists today is in [STATUS.md](STATUS.md), and the architecture is in [DESIGN.md](DESIGN.md).

## The core bake-off at 1M

Decided 2026-12-21, in the milestone `Core bake-off at 1M` ([#752](https://github.com/humemai/tiervec/issues/752)). Before anything below, the bake-off compares the best existing vector index libraries and their code widths on one harness at 1,000,000 vectors and reads their implementations; the best pieces are ported into the tiervec core, and work continues on one core. 10M is only the confirmation run of the winner. The order is a feasibility check of every tier 1 candidate, then the runs, then the port. The candidates, the harness, and the limits are on the issue. #723 (DiskANN3 on SQLite at 100,000 vectors, and the survey in [REUSE-SURVEY-2026-12-18.md](REUSE-SURVEY-2026-12-18.md)) is reused, not repeated.

Until the bake-off picks the core, these wait: the 0.2.0 release, the ArcadeDB adapter and other adapters, the 10M and 100M gates, and the paper. The first timed runs of the bake-off started on 2026-12-22, and there are no results yet. The milestone `Ready for HumemDB` continues. In the 1M update test of [#723](https://github.com/humemai/tiervec/issues/723), tiervec [met every limit](https://github.com/humemai/tiervec/issues/723#issuecomment-7947304770) in all four runs on 2026-12-22 (one run each). The bake-off decides whether tiervec keeps its own core, and after that the winner goes into HumemDB.

## The next release

**Waits for the core bake-off ([#752](https://github.com/humemai/tiervec/issues/752)), decided 2026-12-21.** The bake-off picks the core, and this roadmap is rewritten if the winner changes it.

There is no further release until the gates of [#321](https://github.com/humemai/tiervec/issues/321) pass. The next one is `0.2.0`. The pass bars are written on the issue before the runs they apply to, and the issue holds the plan and the order of the steps. Today the gates do not pass, and nothing is measured at the gate sizes.

| Requirement | What it means |
|---|---|
| Size | The published large sizes of two real data sets: the first 10,000,000 rows of Cohere Wikipedia at 768 dimensions and all 7,414,023 vectors of the Caselaw single-vector set at 1,536 dimensions, with the published ground truth |
| Both shapes of memory | One large memory that a team shares, and thousands of small memories on one machine |
| Default settings | A user chooses no algorithm, tier layout, or quantization for a number of vectors. The library picks segment size, storage, and codes from the number of vectors, the dimension, and the memory budget that the host gives it. Overrides are optional, and the gates run on the defaults |
| Beyond 10 million | Not a goal of this release: the gates stay at 10 million. The next target is 100 million vectors at 768 dimensions ([After 0.2.0: the 100M tier](#after-020-the-100m-tier)). The segment cap and the file format must not rule it out |
| A DiskANN-style build | A fallback only: it is looked at again if search over capped segments misses the latency gate at 3 million or at the large gate size |

The bars on [#321](https://github.com/humemai/tiervec/issues/321) are written for one large collection. The bars for the thousands of small memories are on [#331](https://github.com/humemai/tiervec/issues/331): 10,000 collections of 20 to 20,000 rows on one machine. They are confirmed (2026-12-02), and none has been run as a gate. Earlier measurements already miss two of them: the memory of an idle collection under 1,000 rows, and the time to unload a changed one.

### What the release needs

| Issue | Part in the release |
|---|---|
| [#321](https://github.com/humemai/tiervec/issues/321) | The gates themselves: the pass bars, written before the runs, and the steps from 1 million to the large sizes |
| [#329](https://github.com/humemai/tiervec/issues/329) | One program that prints every gate of the plan, so a run reports all of them in one table |
| [#338](https://github.com/humemai/tiervec/issues/338) | One data manifest for the gates: a seeded random subset, nested sizes, and exact answers, shared with MMDBBench |
| [#331](https://github.com/humemai/tiervec/issues/331) | The gates for thousands of small memories on one machine: bars for memory, open, unload, latency under mixed load, recall, threads, and crashes |
| [#326](https://github.com/humemai/tiervec/issues/326) | A search over mapped vectors reads fewer rows from disk |
| [#164](https://github.com/humemai/tiervec/issues/164) | Memory per vector: codes of 1, 2, 4, 8 and 16 bits in memory with the full vectors on disk, measured at 1M then 10M, and the route at 1,536 dimensions |
| [#4](https://github.com/humemai/tiervec/issues/4) | The default merge policy, which sets how many segments a search walks |
| [#60](https://github.com/humemai/tiervec/issues/60) | One large shared memory: many writers and readers, throughput, tail latency, and crashes at size |
| [#226](https://github.com/humemai/tiervec/issues/226) | Thousands of small memories: what it costs to checkpoint and unload an idle one |

## After 0.2.0: the 100M tier

Decided 2026-12-17. The 0.2.0 gate stays at 10 million ([#321](https://github.com/humemai/tiervec/issues/321), on the Rust build). The next target is 100 million vectors at 768 dimensions on a 64 GB machine: codes of 1, 2 or 4 bits in memory, the full vectors on disk, measured small first (1M, then 10M, then 100M). The work sits in the milestone `100M tier`.

| Issue | Part |
|---|---|
| [#60](https://github.com/humemai/tiervec/issues/60) | The scale target, now up to 100M x 768. The data set survey is on the issue (LAION-100M first) |
| [#74](https://github.com/humemai/tiervec/issues/74) | The code widths 1, 2, 4 (RaBitQ, [PR #655](https://github.com/humemai/tiervec/pull/655)), 8 (SQ8, SQ8 symmetric) and 16 bits (fp16), screened side by side on x86 without VNNI, x86 with VNNI and Arm |
| [#642](https://github.com/humemai/tiervec/issues/642) | Build from codes. Screen S46 ([PR #661](https://github.com/humemai/tiervec/pull/661)) kept SQ8 symmetric and parked the fp16 and plain SQ8 builds |
| [#646](https://github.com/humemai/tiervec/issues/646) | Layout at scale: SQ8 codes in memory and an fp16 copy mapped on disk for the rerank |
| [#404](https://github.com/humemai/tiervec/issues/404) | IVF as a segment format, reopened: graph with RaBitQ codes against IVF with RaBitQ codes, on the same codes |

## Hosts and adapters

The order is fixed. SQLite and HumemDB first: the adapter is `rust/src/sqlite.rs`, with its design in `docs/SQLITE-ADAPTER-DESIGN.md` ([PR #663](https://github.com/humemai/tiervec/pull/663), [#499](https://github.com/humemai/tiervec/issues/499)). ArcadeDB second, through the C interface with FFM downcalls ([#649](https://github.com/humemai/tiervec/issues/649), packaging [#652](https://github.com/humemai/tiervec/issues/652), [PR #662](https://github.com/humemai/tiervec/pull/662)). Other databases later, as extensions (DuckDB, PostgreSQL-style), to learn how hosts differ ([#665](https://github.com/humemai/tiervec/issues/665)); that starts when the SQLite adapter slices are done and the numbers of [#628](https://github.com/humemai/tiervec/issues/628) are in hand. The core never syncs or owns transactions: index bytes go into the host's storage inside its transactions, and each vector is stored once, in the host's rows, at the user's precision (fp32 by default, fp16 as an option per column: [humemdb#658](https://github.com/humemai/humemdb/issues/658)). The terms (core, host, host contract, adapter, binding) are in the [host contract](HOST-CONTRACT.md).

What tiervec offers over other vector libraries is the placement and the behavior, not a speed claim: in-database (stored once, durable through the host's log), churn, and one core for every host. There is [one timed comparison with FAISS HNSW, on one machine and one data set](BENCHMARKS.md#timed-comparison-with-faiss-hnsw-rust-2026-12-22). More is to be shown by [#628](https://github.com/humemai/tiervec/issues/628) and [#502](https://github.com/humemai/tiervec/issues/502), and the math is borrowed from the best implementations ([host-integrated index survey](../research/host-integrated-index-survey-20261217.md)).

## What a host needs

A host is the database that runs the index in its own process. These are the properties that decide whether an index fits a host, as opposed to fitting a benchmark:

- A committed vector is found by the next query, exactly, also across a seal, a merge, or a swap.
- Update and delete stay correct when the host reuses a record id.
- A batch of adds and deletes becomes visible as a unit.
- The index survives a crash and reopens without a full rebuild, and a damaged file is detected, never trusted.
- A filter from the host's query language (an allowed set of ids) is fast and correct at every selectivity.
- Memory is bounded, and the host, not the index, owns threads, build concurrency, and the memory budget.
- Rebuild and merge cost does not stall queries while writes continue.
- One large shared memory and thousands of small ones both work on the default settings, where the one input a host gives is a memory budget.
- It runs on the CPUs that hosts run on (x86-64 and arm64), with kernels chosen at run time, and the C interface, the Python package and the Node package ship the same core.

## Parked

These issues are open and wait. Each has a condition under which it is taken up again, also written on the issue.

| Issue | Subject | When to revisit |
|---|---|---|
| [#19](https://github.com/humemai/tiervec/issues/19) | Later: work that waits until the host contract holds | Revisit the on-disk graph (a DiskANN-style build) if search over capped segments misses the latency gate at 3 million or at the large gate size, or when collections beyond 10 million become a goal (they are the next target, see above: [#404](https://github.com/humemai/tiervec/issues/404) is reopened for it). Revisit the other items when the 0.2.0 gates pass. |
| [#67](https://github.com/humemai/tiervec/issues/67) | Evidence page: how the tiervec measurements are published | Revisit when the results of the release gates are published. |
| [#69](https://github.com/humemai/tiervec/issues/69) | JOSS submission: a short software paper, not before 2027-05-08 | Revisit from 2027-05-08, the earliest date for the submission. |
| [#72](https://github.com/humemai/tiervec/issues/72) | Quantization: screen SQ8 on the graph tier at 100k and 1M | Run on the Rust build (the earlier Java runs are in [results/72](../results/72/README.md)). Revisit when the 1,536-dimension route (#164) needs a figure that those runs do not give. |
| [#73](https://github.com/humemai/tiervec/issues/73) | Binary quantization: recall at 1M and the re-rank policy | Revisit when the 1-bit codes of #164 are timed. |
| [#74](https://github.com/humemai/tiervec/issues/74) | Product quantization: scope and a decision | Widened on 2026-12-17 to every code width, screened side by side for the 100M tier (see above); in the milestone `100M tier`, not parked. |
| [#79](https://github.com/humemai/tiervec/issues/79) | Systems paper: outline, claims and the evidence list | Revisit when the results of the release gates are in. |
| [#121](https://github.com/humemai/tiervec/issues/121) | Head-to-head: tiervec graph tier against jvector at 100k, 1M and 10M | Revisit when the 0.2.0 gates pass; the Java harness that held the jvector arm is on the branch `java-final`. Its largest cell can then use the 10 million rows of the 768 gate. |
| [#159](https://github.com/humemai/tiervec/issues/159) | Benchmark: replay an agent-memory runbook and score recall, freshness, latency, write cost, memory, and restart under churn | Revisit when the 0.2.0 gates pass, for the comparison with other designs under churn. |
| [#161](https://github.com/humemai/tiervec/issues/161) | Graphs that live through deletes: measure alpha and repair low-degree nodes before graph reuse becomes a default | Revisit when a release gate needs `INSERT` merges, or when the 0.2.0 gates pass. |
| [#162](https://github.com/humemai/tiervec/issues/162) | Filtered search: try a filter-aware walk before falling back to a scan | Revisit when the filtered-search gate misses at 1 or 3 million vectors. |
| [#181](https://github.com/humemai/tiervec/issues/181) | Use smaller graph chunks: at 20 rows the live graph holds about 16 times more bytes per row than it needs | Revisit when memory per small collection is what stands between the release and its many-small-collections requirement, or when the spread between runs on the benchmark host is explained. |
| [#263](https://github.com/humemai/tiervec/issues/263) | Workload: the size of an agent's memory is an assumption; find sizes from real deployments | Revisit when one of the asked projects answers, or when a default for small collections depends on their size. |
| [#275](https://github.com/humemai/tiervec/issues/275) | Design: which algorithm and which vector codes each tier uses, with configurable defaults | Revisit when a gate misses on a default that this design covers. |
| [#297](https://github.com/humemai/tiervec/issues/297) | Seal by age: a slow writer above smallLimit gets a new segment of about 5 rows a minute and 14 to 38 times the graph work | Revisit if a user reports the slow-writer case, or a gate run shows small segments from the seal by age. |
| [#315](https://github.com/humemai/tiervec/issues/315) | Outside slot (S22, S23): add it as an opt-in setting, since it passed on real embeddings | Revisit when the recall gate after replaces and deletes misses because rows are cut off, or when the 0.2.0 gates pass. |

[AGENT-MEMORY-BENCHMARK.md](AGENT-MEMORY-BENCHMARK.md) defines the benchmark against other designs. A result that favors another design changes the design, breaking changes included.

## Decisions in force

Each is the current decision and open to change. The reasons are on the issues.

- Release: none until the gates pass, at 768 and 1,536 dimensions, on default settings ([#321](https://github.com/humemai/tiervec/issues/321), decided 2026-12-01).
- ArcadeDB: the comparison of tiervec's merges with JVector's compactor is done ([#249](https://github.com/humemai/tiervec/issues/249)). Decided 2026-12-17: ArcadeDB uses the Rust core through its C interface, with one JAR that carries a library per platform and the vectors stored once in ArcadeDB's records ([#649](https://github.com/humemai/tiervec/issues/649), [ARCADEDB-INTEGRATION.md](ARCADEDB-INTEGRATION.md)); this replaces the Java integration plan of 2026-12-09. The Rust build also serves SQLite and HumemDB ([#499](https://github.com/humemai/tiervec/issues/499), [#500](https://github.com/humemai/tiervec/issues/500), [#502](https://github.com/humemai/tiervec/issues/502)); the design is to store inside the host database, each vector once. Nothing goes to ArcadeData/arcadedb.
- SQLite and HumemDB: the Rust build has a SQLite adapter that stores an index inside the SQLite file, with merge, store-once and maintain ([#576](https://github.com/humemai/tiervec/issues/576), [#587](https://github.com/humemai/tiervec/issues/587), [#595](https://github.com/humemai/tiervec/issues/595)); SQ8-only on SQLite is open in [#597](https://github.com/humemai/tiervec/issues/597). The HumemDB side is still the design of [#499](https://github.com/humemai/tiervec/issues/499), drop-in for `vec1` ([#500](https://github.com/humemai/tiervec/issues/500)), measured against it ([#502](https://github.com/humemai/tiervec/issues/502)).
- Hardware (2026-12-17): every kernel has a portable twin that gives the same answer, picked at run time (AVX2, AVX-VNNI, Arm `sdot`, F16C); no build is tied to one CPU, the minimum Rust is 1.98 and builds use 1.100.1, and screens record the kernel and the CPU and include Arm ([QUANTIZATION.md](QUANTIZATION.md)).
- Scale (2026-12-17): the 0.2.0 gate stays at 10 million ([#321](https://github.com/humemai/tiervec/issues/321)); the next target is 100M x 768 on a 64 GB machine, small first ([#60](https://github.com/humemai/tiervec/issues/60)). IVF ([#404](https://github.com/humemai/tiervec/issues/404)) is reopened for it.
- Rust: the crate is the implementation. The Java implementation was removed on 2026-12-17 (branch `java-final`; [#649](https://github.com/humemai/tiervec/issues/649)). The parity work of [#71](https://github.com/humemai/tiervec/issues/71) (decided 2026-12-08) is recorded in [RUST-PARITY.md](RUST-PARITY.md), and the segment format stays the contract with the files that the Java build wrote. Quantization and kernels follow [QUANTIZATION.md](QUANTIZATION.md).
- Screens: every screen also runs on one real-data pool ([#270](https://github.com/humemai/tiervec/issues/270), decided 2026-11-30).
- Benchmark: time-window filters and a decayed ranking come in as a counting screen after the top three experiments of the research page ([#251](https://github.com/humemai/tiervec/issues/251), decided 2026-11-30).
- The size of a small agent memory is an assumption until sizes from a real deployment are found ([#263](https://github.com/humemai/tiervec/issues/263)).

The lists below follow the labels `now`, `next`, and `later` of the open issues, with each issue's milestone.

## Now

Being worked on now: an open pull request or a run in progress.

- [#752](https://github.com/humemai/tiervec/issues/752): Core bake-off at 1M vectors: pick the best index and codes before release and integration (milestone: Core bake-off at 1M)
- [#722](https://github.com/humemai/tiervec/issues/722): Search and build are slower than FAISS HNSW at the same recall: find out why and close the gap. [PR #760](https://github.com/humemai/tiervec/pull/760) is merged, and recall 0.99 and 1,536 dimensions are still to be measured (milestone: Core bake-off at 1M)
- [#723](https://github.com/humemai/tiervec/issues/723): Can an existing vector library replace the tiervec core? (milestone: integration and upkeep)
- [#747](https://github.com/humemai/tiervec/issues/747): SQLite adapter: build the first load from the 8-bit codes (milestone: Ready for HumemDB)

## Next

After the Now items.

- [#4](https://github.com/humemai/tiervec/issues/4): Choose the default merge policy: one large segment plus a small recent one (milestone: 0.2.0 release gates)
- [#60](https://github.com/humemai/tiervec/issues/60): Scale target: one shared agent memory for a team (1M to 10M vectors, many concurrent writers and readers, crash safe) (milestone: 0.2.0 release gates)
- [#164](https://github.com/humemai/tiervec/issues/164): Memory per vector: SQ8 codes on the heap with mapped fp32 vectors, then a decision on 1-bit codes with rerank (milestone: 0.2.0 release gates)
- [#226](https://github.com/humemai/tiervec/issues/226): Unloading an idle tier takes about 26 ms, and an unchanged checkpoint costs as much (milestone: 0.2.0 release gates)
- [#321](https://github.com/humemai/tiervec/issues/321): Release gate: the published large sizes of two real data sets (10 million at 768 and 7.4 million at 1,536 dimensions) must work on default settings (milestone: 0.2.0 release gates)
- [#326](https://github.com/humemai/tiervec/issues/326): Mapped vectors: a search and a filtered scan read far more fp32 rows from disk than they need (milestone: 0.2.0 release gates)
- [#329](https://github.com/humemai/tiervec/issues/329): Release gates: one program that prints every gate of the release plan, at 768 and 1,536 dimensions (milestone: 0.2.0 release gates)
- [#331](https://github.com/humemai/tiervec/issues/331): Release gate: thousands of small memories on one machine (milestone: 0.2.0 release gates)
- [#338](https://github.com/humemai/tiervec/issues/338): One data manifest for the gates: seeded random subset, nested sizes, exact answers, shared with MMDBBench (milestone: 0.2.0 release gates)
- [#607](https://github.com/humemai/tiervec/issues/607): Implementation review against best-in-class vector indexes: eight ideas (prefetch first, then decoupled rerank), listed for screening as S36 to S43 in [SCREEN-IDEAS.md](SCREEN-IDEAS.md)

## Later

Tracked, not scheduled.

- [#19](https://github.com/humemai/tiervec/issues/19): Later: work that waits until the host contract holds (milestone: after 0.2.0)
- [#67](https://github.com/humemai/tiervec/issues/67): Evidence page: how the tiervec measurements are published (milestone: paper)
- [#69](https://github.com/humemai/tiervec/issues/69): JOSS submission: a short software paper, not before 2027-05-08 (milestone: JOSS submission (not before 2027-05-08))
- [#71](https://github.com/humemai/tiervec/issues/71): Rust implementation: pilot, scope and a shared file format as the contract (milestone: integration and upkeep). Parity with the removed Java build, writes included, is done except one capability ([RUST-PARITY.md](RUST-PARITY.md))
- [#72](https://github.com/humemai/tiervec/issues/72): Quantization: screen SQ8 on the graph tier at 100k and 1M (milestone: after 0.2.0)
- [#73](https://github.com/humemai/tiervec/issues/73): Binary quantization: recall at 1M and the re-rank policy (milestone: after 0.2.0)
- [#74](https://github.com/humemai/tiervec/issues/74): Product quantization: scope and a decision (milestone: after 0.2.0)
- [#79](https://github.com/humemai/tiervec/issues/79): Systems paper: outline, claims and the evidence list (milestone: paper)
- [#121](https://github.com/humemai/tiervec/issues/121): Head-to-head: tiervec graph tier against jvector at 100k, 1M and 10M (milestone: paper)
- [#159](https://github.com/humemai/tiervec/issues/159): Benchmark: replay an agent-memory runbook and score recall, freshness, latency, write cost, memory, and restart under churn (milestone: after 0.2.0)
- [#161](https://github.com/humemai/tiervec/issues/161): Graphs that live through deletes: measure alpha and repair low-degree nodes before graph reuse becomes a default (milestone: after 0.2.0)
- [#162](https://github.com/humemai/tiervec/issues/162): Filtered search: try a filter-aware walk before falling back to a scan (milestone: after 0.2.0)
- [#181](https://github.com/humemai/tiervec/issues/181): Use smaller graph chunks: at 20 rows the live graph holds about 16 times more bytes per row than it needs (milestone: after 0.2.0)
- [#263](https://github.com/humemai/tiervec/issues/263): Workload: the size of an agent's memory is an assumption; find sizes from real deployments (milestone: after 0.2.0)
- [#275](https://github.com/humemai/tiervec/issues/275): Design: which algorithm and which vector codes each tier uses, with configurable defaults (milestone: after 0.2.0)
- [#297](https://github.com/humemai/tiervec/issues/297): Seal by age: a slow writer above smallLimit gets a new segment of about 5 rows a minute and 14 to 38 times the graph work (milestone: after 0.2.0)
- [#315](https://github.com/humemai/tiervec/issues/315): Outside slot (S22, S23): add it as an opt-in setting, since it passed on real embeddings (milestone: after 0.2.0)

## Milestones

`Core bake-off at 1M` comes first ([#752](https://github.com/humemai/tiervec/issues/752)): the milestones `0.2.0 release gates`, `100M tier`, `integration and upkeep`, `after 0.2.0`, and `paper` wait for it, while `Ready for HumemDB` continues. `0.2.0 release gates` holds the gates and what they need. `after 0.2.0` holds the parked work on the index. `paper` and `JOSS submission` keep their themes, and their open issues are parked too. `integration and upkeep` keeps its theme, holds the adapters and the speed comparisons, and its open issues are not parked. `100M tier` holds the work for the next scale target and is not parked either ([list](https://github.com/humemai/tiervec/milestones)). No milestone has a due date that this project set for itself. The dates that come from outside are the JOSS submission, not before 2027-05-08 because JOSS asks for six months of public history ([#69](https://github.com/humemai/tiervec/issues/69)), with the arXiv preprint of the systems paper at the same time ([#79](https://github.com/humemai/tiervec/issues/79)).

## How to read measurements

The harness is in the repository ([BENCHMARKS.md](BENCHMARKS.md)), and the result files committed so far are listed in [EVIDENCE.md](EVIDENCE.md). A single run (n=1) is descriptive: it shows what happened, not what usually happens. A claim of a 1.3x difference or larger needs at least five runs, each in a fresh process, and a smaller difference needs more. Every study states its claim, its arms, its number of runs, and the bound it must meet before it runs. Memory figures say which unit and which counter they use, and latency figures say whether the caches were warm.

## Non-goals

- A server. The index is a library that runs in the host's process, with no network between the host and the index.
- A query language. The host parses SQL, Cypher, or anything else, and hands the index vectors and allowed-id sets.
- Its own persistence of records. The host's records are the source of truth, and everything the index stores is derived and can be rebuilt from them.
- GPU index builds or search.
