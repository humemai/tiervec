# Roadmap

The order of work follows the bar of the next release. Each item is a GitHub issue with a problem statement and a statement of when it is done. The list has no dates of its own (see [Milestones](#milestones)). What exists today is in [STATUS.md](STATUS.md), and the architecture is in [DESIGN.md](DESIGN.md).

## The next release

There is no further release until the gates of [#321](https://github.com/humemai/tiervec/issues/321) pass. The next one is `0.2.0`. The pass bars are written on the issue before the runs they apply to, and the issue holds the plan and the order of the steps. Today the gates do not pass, and nothing is measured at the gate sizes.

| Requirement | What it means |
|---|---|
| Size | The published large sizes of two real data sets: the first 10,000,000 rows of Cohere Wikipedia at 768 dimensions and all 7,414,023 vectors of the Caselaw single-vector set at 1,536 dimensions, with the published ground truth |
| Both shapes of memory | One large memory that a team shares, and thousands of small memories on one machine |
| Default settings | A user chooses no algorithm, tier layout, or quantization for a number of vectors. The library picks segment size, storage, and codes from the number of vectors, the dimension, and the memory budget that the host gives it. Overrides are optional, and the gates run on the defaults |
| Beyond 10 million | A database host can have larger collections, but more than 10 million is not a goal of this release. The segment cap and the file format should not rule it out |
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
| [#164](https://github.com/humemai/tiervec/issues/164) | The measurement of SQ8 codes in memory with mapped fp32 vectors, the route at 1,536 dimensions, and the decision on 1-bit codes, which come afterwards and only if timing shows they are worth it |
| [#4](https://github.com/humemai/tiervec/issues/4) | The default merge policy, which sets how many segments a search walks |
| [#60](https://github.com/humemai/tiervec/issues/60) | One large shared memory: many writers and readers, throughput, tail latency, and crashes at size |
| [#226](https://github.com/humemai/tiervec/issues/226) | Thousands of small memories: what it costs to checkpoint and unload an idle one |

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
- It runs on the JVM and in a native image.

## Parked

These issues are open and wait. Each has a condition under which it is taken up again, also written on the issue.

| Issue | Subject | When to revisit |
|---|---|---|
| [#19](https://github.com/humemai/tiervec/issues/19) | Later: work that waits until the host contract holds | Revisit the on-disk graph (a DiskANN-style build) if search over capped segments misses the latency gate at 3 million or at the large gate size, or when collections beyond 10 million become a goal. Revisit the other items when the 0.2.0 gates pass. |
| [#67](https://github.com/humemai/tiervec/issues/67) | Evidence page: how the tiervec measurements are published | Revisit when the results of the release gates are published. |
| [#69](https://github.com/humemai/tiervec/issues/69) | JOSS submission: a short software paper, not before 2027-05-08 | Revisit from 2027-05-08, the earliest date for the submission. |
| [#72](https://github.com/humemai/tiervec/issues/72) | Quantization: screen SQ8 on the graph tier at 100k and 1M, JVM and native image | The timed half was published on 2026-12-12 (run files in [#544](https://github.com/humemai/tiervec/issues/544)): native-image SQ8 at 100,000 rows and for SIFT at 1 million is in. The 999,000-row DBpedia runs, JVM and native image, are still to run ([results/72](../results/72/README.md)). Revisit when the 1,536-dimension route (#164) needs a figure that those runs do not give. |
| [#73](https://github.com/humemai/tiervec/issues/73) | Binary quantization: recall at 1M and the re-rank policy | Revisit when the 1-bit codes of #164 are timed. |
| [#74](https://github.com/humemai/tiervec/issues/74) | Product quantization: scope and a decision | Revisit if SQ8 codes miss the memory gate at the large gate size, or when collections beyond 10 million become a goal. |
| [#76](https://github.com/humemai/tiervec/issues/76) | ARM: measure the JVM kernels and the native image on real arm64 hardware | Revisit when dedicated arm64 hardware is available for timed runs. |
| [#79](https://github.com/humemai/tiervec/issues/79) | Systems paper: outline, claims and the evidence list | Revisit when the results of the release gates are in. |
| [#97](https://github.com/humemai/tiervec/issues/97) | Rotate the Central user token before 2027-11 | Revisit before the token expires, around 2027-11. |
| [#117](https://github.com/humemai/tiervec/issues/117) | Re-run the native INT8 against FP32 comparison on the merge of jvector 709 and on the first release that has it | Revisit when the 0.2.0 gates pass, or earlier if native INT8 is considered for the graph tier. |
| [#121](https://github.com/humemai/tiervec/issues/121) | Head-to-head: tiervec graph tier against jvector (FP32 and INT8) at 100k, 1M and 10M | Revisit when the 0.2.0 gates pass. Its largest cell can then use the 10 million rows of the 768 gate. |
| [#159](https://github.com/humemai/tiervec/issues/159) | Benchmark: replay an agent-memory runbook and score recall, freshness, latency, write cost, memory, and restart under churn | Revisit when the 0.2.0 gates pass, for the comparison with other designs under churn. |
| [#161](https://github.com/humemai/tiervec/issues/161) | Graphs that live through deletes: measure alpha and repair low-degree nodes before graph reuse becomes a default | Revisit when a release gate needs `INSERT` merges, or when the 0.2.0 gates pass. |
| [#162](https://github.com/humemai/tiervec/issues/162) | Filtered search: try a filter-aware walk before falling back to a scan | Revisit when the filtered-search gate misses at 1 or 3 million vectors. |
| [#181](https://github.com/humemai/tiervec/issues/181) | Use smaller graph chunks: at 20 rows the live graph holds about 16 times more bytes per row than it needs | Revisit when memory per small collection is what stands between the release and its many-small-collections requirement, or when the spread between runs on the benchmark host is explained. |
| [#254](https://github.com/humemai/tiervec/issues/254) | Format: name the lock call, because a Rust process can take the directory lock while Java holds it | Revisit before any Rust code takes the directory lock. |
| [#263](https://github.com/humemai/tiervec/issues/263) | Workload: the size of an agent's memory is an assumption; find sizes from real deployments | Revisit when one of the asked projects answers, or when a default for small collections depends on their size. |
| [#275](https://github.com/humemai/tiervec/issues/275) | Design: which algorithm and which vector codes each tier uses, with configurable defaults | Revisit when a gate misses on a default that this design covers. |
| [#297](https://github.com/humemai/tiervec/issues/297) | Seal by age: a slow writer above smallLimit gets a new segment of about 5 rows a minute and 14 to 38 times the graph work | Revisit if a user reports the slow-writer case, or a gate run shows small segments from the seal by age. |
| [#315](https://github.com/humemai/tiervec/issues/315) | Outside slot (S22, S23): add it as an opt-in setting, since it passed on real embeddings | Revisit when the recall gate after replaces and deletes misses because rows are cut off, or when the 0.2.0 gates pass. |

The research behind the order of the parked work on agent memory is in [RELATED-WORK.md](RELATED-WORK.md), [RESEARCH-2026-11-30.md](RESEARCH-2026-11-30.md), and its [credibility check](CREDIBILITY-2026-11-30.md), and [AGENT-MEMORY-BENCHMARK.md](AGENT-MEMORY-BENCHMARK.md) defines the benchmark against other designs. A result that favors another design changes the design, breaking changes included.

## Decisions in force

Each is the current decision and open to change. The reasons are on the issues.

- Release: none until the gates pass, at 768 and 1,536 dimensions, on default settings ([#321](https://github.com/humemai/tiervec/issues/321), decided 2026-12-01).
- ArcadeDB: the comparison of tiervec's merges with JVector's compactor is done ([#249](https://github.com/humemai/tiervec/issues/249)). Not wired yet. Decided 2026-12-09: the Java build is the ArcadeDB integration ([#78](https://github.com/humemai/tiervec/issues/78)), and the Rust build is for SQLite and HumemDB ([#499](https://github.com/humemai/tiervec/issues/499), [#500](https://github.com/humemai/tiervec/issues/500), [#502](https://github.com/humemai/tiervec/issues/502)); both are designed to store inside the host database, each vector once. The SQLite mode of `create_over` ([#577](https://github.com/humemai/tiervec/issues/577)) does that for SQLite; for HumemDB it is a goal under design ([#499](https://github.com/humemai/tiervec/issues/499)), not built. Nothing goes to ArcadeData/arcadedb.
- SQLite and HumemDB: the Rust build has a SQLite adapter that stores an index inside the SQLite file, with merge, store-once and maintain ([#576](https://github.com/humemai/tiervec/issues/576), [#587](https://github.com/humemai/tiervec/issues/587), [#595](https://github.com/humemai/tiervec/issues/595)); SQ8-only on SQLite is open in [#597](https://github.com/humemai/tiervec/issues/597). The HumemDB side is still the design of [#499](https://github.com/humemai/tiervec/issues/499), drop-in for `vec1` ([#500](https://github.com/humemai/tiervec/issues/500)), measured against it ([#502](https://github.com/humemai/tiervec/issues/502)).
- Rust: the build is not limited to the read path. The Java implementation was removed on 2026-12-17 (branch `java-final`; Rust no longer follows it; [#649](https://github.com/humemai/tiervec/issues/649)). The parity goal was full parity with the Java build, so that a Rust database can use every capability, and the segment format stays the contract between the two builds ([#71](https://github.com/humemai/tiervec/issues/71), decided 2026-12-08, replacing the decision of 2026-11-30). The timing run of the pilot goes ahead beside it.
- Screens: every screen also runs on one real-data pool ([#270](https://github.com/humemai/tiervec/issues/270), decided 2026-11-30).
- Benchmark: time-window filters and a decayed ranking come in as a counting screen after the top three experiments of the research page ([#251](https://github.com/humemai/tiervec/issues/251), decided 2026-11-30).
- The size of a small agent memory is an assumption until sizes from a real deployment are found ([#263](https://github.com/humemai/tiervec/issues/263)).

The lists below follow the labels `now`, `next`, and `later` of the open issues, with each issue's milestone.

## Now

Being worked on now: an open pull request or a run in progress.

- [#4](https://github.com/humemai/tiervec/issues/4): Choose the default merge policy: one large segment plus a small recent one (milestone: 0.2.0 release gates)

## Next

After the Now items.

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
- [#71](https://github.com/humemai/tiervec/issues/71): Rust implementation: pilot, scope and a shared file format as the contract (milestone: integration and upkeep). Full parity with the Java build, writes included; it does not wait for a host or for the 0.2.0 gates (decided 2026-12-08)
- [#72](https://github.com/humemai/tiervec/issues/72): Quantization: screen SQ8 on the graph tier at 100k and 1M, JVM and native image (milestone: after 0.2.0)
- [#73](https://github.com/humemai/tiervec/issues/73): Binary quantization: recall at 1M and the re-rank policy (milestone: after 0.2.0)
- [#74](https://github.com/humemai/tiervec/issues/74): Product quantization: scope and a decision (milestone: after 0.2.0)
- [#76](https://github.com/humemai/tiervec/issues/76): ARM: measure the JVM kernels and the native image on real arm64 hardware (milestone: after 0.2.0)
- [#78](https://github.com/humemai/tiervec/issues/78): ArcadeDB integration: plan, scope and what ArcadeDB has to provide (milestone: integration and upkeep)
- [#79](https://github.com/humemai/tiervec/issues/79): Systems paper: outline, claims and the evidence list (milestone: paper)
- [#97](https://github.com/humemai/tiervec/issues/97): Rotate the Central user token before 2027-11 (milestone: integration and upkeep)
- [#117](https://github.com/humemai/tiervec/issues/117): Re-run the native INT8 against FP32 comparison on the merge of jvector 709 and on the first release that has it (milestone: after 0.2.0)
- [#121](https://github.com/humemai/tiervec/issues/121): Head-to-head: tiervec graph tier against jvector (FP32 and INT8) at 100k, 1M and 10M (milestone: paper)
- [#159](https://github.com/humemai/tiervec/issues/159): Benchmark: replay an agent-memory runbook and score recall, freshness, latency, write cost, memory, and restart under churn (milestone: after 0.2.0)
- [#161](https://github.com/humemai/tiervec/issues/161): Graphs that live through deletes: measure alpha and repair low-degree nodes before graph reuse becomes a default (milestone: after 0.2.0)
- [#162](https://github.com/humemai/tiervec/issues/162): Filtered search: try a filter-aware walk before falling back to a scan (milestone: after 0.2.0)
- [#181](https://github.com/humemai/tiervec/issues/181): Use smaller graph chunks: at 20 rows the live graph holds about 16 times more bytes per row than it needs (milestone: after 0.2.0)
- [#254](https://github.com/humemai/tiervec/issues/254): Format: name the lock call, because a Rust process can take the directory lock while Java holds it (milestone: after 0.2.0)
- [#263](https://github.com/humemai/tiervec/issues/263): Workload: the size of an agent's memory is an assumption; find sizes from real deployments (milestone: after 0.2.0)
- [#275](https://github.com/humemai/tiervec/issues/275): Design: which algorithm and which vector codes each tier uses, with configurable defaults (milestone: after 0.2.0)
- [#297](https://github.com/humemai/tiervec/issues/297): Seal by age: a slow writer above smallLimit gets a new segment of about 5 rows a minute and 14 to 38 times the graph work (milestone: after 0.2.0)
- [#315](https://github.com/humemai/tiervec/issues/315): Outside slot (S22, S23): add it as an opt-in setting, since it passed on real embeddings (milestone: after 0.2.0)

## Milestones

`0.2.0 release gates` holds the gates and what they need. `after 0.2.0` holds the parked work on the index. `paper` and `JOSS submission` keep their themes, and their open issues are parked too. `integration and upkeep` keeps its theme, and its open issues are not parked ([list](https://github.com/humemai/tiervec/milestones)). No milestone has a due date that this project set for itself. The dates that come from outside are the JOSS submission, not before 2027-05-08 because JOSS asks for six months of public history ([#69](https://github.com/humemai/tiervec/issues/69)), with the arXiv preprint of the systems paper at the same time ([#79](https://github.com/humemai/tiervec/issues/79)), and the Central token, which expires around 2027-11 ([#97](https://github.com/humemai/tiervec/issues/97)).

## How to read measurements

The harness is in the repository ([BENCHMARKS.md](BENCHMARKS.md)), and the result files committed so far are listed in [EVIDENCE.md](EVIDENCE.md). A single run (n=1) is descriptive: it shows what happened, not what usually happens. A claim of a 1.3x difference or larger needs at least five runs, each in a fresh JVM, and a smaller difference needs more. Every study states its claim, its arms, its number of runs, and the bound it must meet before it runs. Memory figures say which unit and which counter they use, and latency figures say whether the JIT was warm.

## Non-goals

- A server. The index is a library that runs in the host's process, with no network between the host and the index.
- A query language. The host parses SQL, Cypher, or anything else, and hands the index vectors and allowed-id sets.
- Its own persistence of records. The host's records are the source of truth, and everything the index stores is derived and can be rebuilt from them.
- GPU index builds or search.
