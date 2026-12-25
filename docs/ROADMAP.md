# Roadmap

The order of work follows the bar of the next release. Each item is a GitHub issue with a problem statement and a statement of when it is done. The list has no dates of its own (see [Milestones](#milestones)). What exists today is in [STATUS.md](STATUS.md), and the architecture is in [DESIGN.md](DESIGN.md).

## The core bake-off at 1M

Decided 2026-12-21, in the milestone `Core bake-off at 1M` ([#752](https://github.com/humemai/tiervec/issues/752)). Before anything below, the bake-off compares the best existing vector index libraries and their code widths on one harness at 100,000 and 1,000,000 vectors and reads their implementations. Then the work continues on one engine: tiervec's own graph, or one of the other libraries ([the rule](#how-the-engine-is-picked)). The pick comes from tests of the libraries alone and inside SQLite ([the order](#how-the-libraries-are-tested)). The candidates, the harness, the limits, and the order are on the issue. #723 (DiskANN3 on SQLite at 100,000 vectors, and the survey in [REUSE-SURVEY-2026-12-18.md](REUSE-SURVEY-2026-12-18.md)) gives its survey and its findings. The final tests inside SQLite run again with the new versions.

Until the bake-off picks the core, these wait: the 0.2.0 release, the ArcadeDB adapter and other adapters, the 10M and 100M gates, and the paper. The first timed runs started on 2026-12-22; the [first results](https://github.com/humemai/tiervec/issues/752#issuecomment-7957650185) are on the issue (their speed and CPU figures, and some recall and memory figures, are [superseded](#how-the-libraries-are-tested)). There is no date: the order is kept, however long it takes. The milestone `Ready for HumemDB` continues. In the 1M update test of [#723](https://github.com/humemai/tiervec/issues/723), tiervec [met every limit](https://github.com/humemai/tiervec/issues/723#issuecomment-7947304770) in all four runs on 2026-12-22 (one run each). The bake-off decides whether tiervec keeps its own core, and after that the winner goes into HumemDB.

### Three choices, each compared alone

The core comes down to three choices. A comparison changes one of them and keeps the rest equal: the same vectors, stream, cores, and limits. Each library makes its codes in its own way, so a pair at 8 or 4 bits compares the algorithm together with its codes, and only the 32-bit pairs compare the algorithm alone.

| Choice | How it is compared | A setting for the user? |
|---|---|---|
| Code width: 32, 8, 4, 2, or 1 bit | tiervec against itself, with the same algorithm | Yes |
| Algorithm: how the graph is linked, changed, and merged | tiervec against other libraries at the same code width, each with settings picked by the same rule | No: one algorithm, with settings for links, build effort, search effort, and merging. Small collections keep the exact scan |
| Memory or disk: what is held in memory | the winning setting under smaller and smaller memory limits | Yes, a few tested layouts |

There is one algorithm because each has to be tested, kept safe through crashes, and maintained for every host. By default a host gives a memory budget and nothing else, and the library chooses the code width and the layout ([#774](https://github.com/humemai/tiervec/issues/774)). Today the budget chooses between fp32 in memory and SQ8 codes with mapped fp32 only.

The expected design, to be confirmed or changed by the runs: codes and graph in memory, an fp16 copy on disk for the recheck (fp16 rounds an fp32 input, so the recheck is exact only for vectors given as fp16), immutable segments, and merges that keep the large graph. What it still needs, in this order:

1. [#773](https://github.com/humemai/tiervec/issues/773): merges that insert into the large graph instead of building it again. In the first run with 4-bit codes, the memory peaked at 11.0 GiB and was 2.4 GiB at the end, and the merges are the likely cause. The core and the SQLite adapter can merge this way (`mergeMode` `INSERT`, off by default): in the adapter it took 0.19 times the distance calculations at 100,000 vectors, with the recall of a rebuild within 0.005. It does not lower the peak by itself: that needs #642 and a merge that holds no second copy, which is in work. Done when the peak is no higher than that of DiskANN3 with the same codes, links, and stream.
2. [#642](https://github.com/humemai/tiervec/issues/642): builds that read only the codes, so that a build or a merge does not hold the vectors.
3. [#646](https://github.com/humemai/tiervec/issues/646): the fp16 copy on disk. It can be set (`graph.fp16` with `vectorStorage` `MAPPED`); the comparison at 1,000,000 vectors is next, also under a tight memory limit.
4. Versions that combine the choices, because the choices affect each other. A new design (below) that helps goes into them too. The best four or five of all versions, old and new, enter [the comparison](#how-the-libraries-are-tested) with the other libraries.

New designs are tried one by one in the practice step, before the main runs start: one graph that takes new rows directly (in place of the segments), a graph without upper layers, clusters in place of a graph, how the graph is stored in memory, how rows are linked, and more exact 8-bit codes ([#752](https://github.com/humemai/tiervec/issues/752)). They may replace parts of the expected design.

For 100 million vectors, 2-bit codes come first and a graph on disk ([#405](https://github.com/humemai/tiervec/issues/405)) after that.

### How the libraries are tested

Fourteen libraries were screened once, and the screening was [not a ranking](VECTOR-LIBRARIES.md#why-these-six). On 2026-12-24 the comparison started again from the beginning, with the practice step. Its rules are in the kit `fair-752-clean-20261224`, which comes into the repository with the results pull request.

The order, after the practice step (below):

1. **The libraries alone at 100,000 vectors** of 768 dimensions, all nine or ten candidates, with a write test (constant adds, updates, and deletes) and an aging test (rows replaced oldest first while the topics drift).
2. **The libraries alone at 1,000,000 vectors,** the same two tests, without the clear losers of step 1. About seven candidates are expected.
3. **Inside SQLite at 100,000 vectors,** four engines, one or two of them versions of tiervec ([#723](https://github.com/humemai/tiervec/issues/723)), beside step 2 on a second machine. It has a write test and an aging test, uses the SQLite settings of HumemDB, and also measures search with a filter, transactions that change rows and vectors together, opening the database again, crashes, and bytes written.
4. **Inside SQLite at 1,000,000 vectors,** the same tests, three engines.
5. **Inside SQLite at 10,000,000 vectors,** the same tests, two engines: the lead version of tiervec (below) and the best other library. The libraries are not tested alone at this size.

Then [the engine is picked](#how-the-engine-is-picked). To save time, a step may start early with the candidates that look sure to go on. If the results that fill its places then say something else, the right candidate runs too, the runs that were not needed are only shown, and nothing is picked from an unfinished step.

The rules of the comparison:

- **Candidates:** nine or ten. They are the best four or five versions of tiervec, FAISS, DiskANN3, VSAG, Qdrant's index, and RaBitQ-Library. One tiervec version is named the lead before the main runs, and only the lead decides tiervec against the libraries. The others are shown in full.
- **Practice:** tiervec's versions, new designs included, and every library's settings are chosen on practice rows and queries that the comparison does not use. One exception: a library whose picked build effort is below 200 also runs at 200 in the first write round at 1,000,000 vectors, and the better of the two goes on. This holds only for a library that is still in after step 1. Step 3 uses the settings picked for 100,000 vectors, and steps 4 and 5 the ones of step 2.
- **Codes:** 8 bits for all, without a recheck against more exact vectors. A first look on 1-bit codes is allowed where a library has one: tiervec and RaBitQ-Library always use it, FAISS, VSAG, and Qdrant have it among their settings, and DiskANN3 has no such first look.
- **Same for all:** the data, the stream, the limits, and the rule for the search effort ([#752](https://github.com/humemai/tiervec/issues/752)).
- **Equal resources:** each run gets 2 cores of one type, 2 threads, and the same memory limit. Many runs share a machine, with changing neighbours. A table never mixes machines, sizes, or core types.
- **Repeats:** 3 runs, and 5 when they differ by more than 5%. The median counts. No run is replaced because of its numbers.
- **Dropping:** after step 1 only clear losers leave, by a rule written before the runs, because a small collection does not show everything about a large one. The lead version of tiervec always runs step 2.
- **Places in the database steps:** the candidates that meet every limit are ordered by the geometric mean of search time, CPU time, and peak memory (three equal parts, each from both tests; the exact columns are fixed in the kit before step 1). For each place, all candidates within 10% of the best one left count as equal, and the one with the lowest peak memory gets it. At most two are versions of tiervec. Step 3 is filled from the results of step 1, step 4 from step 2, and step 5 from step 4. A candidate that fails a limit in a database step gets no later place.
- **Two places are sure:** the lead version of tiervec and the best other library (the first one that the rule above picks) always have a place, as long as they meet the limits, so the last comparison is between two engines. If the best other library fails, the next one takes its place. If the lead fails, another version can replace it only after fresh runs on vectors not used before. A candidate that gets a place late, or in place of one that failed a limit, first runs the database step it missed, and nobody leaves for it.
- **Memory is a main measure:** normal use after aging, the peak while building, the peak during aging, and what a full rebuild needs while the old index still answers (normal use and build peak added up: calculated, not measured). The use is small databases and the memory of agents.
- **Save and open again:** an engine must save its index and open it again without a rebuild, and the time for that is shown. The in-memory index of DiskANN3 cannot do this today ([its entry](VECTOR-LIBRARIES.md#diskann3)), so a version that saves through SQLite and opens again without a rebuild is being tried. In steps 1 and 2 DiskANN3 runs with its in-memory index, and from step 3 on with that version. If it does not work, DiskANN3 gets no place in the database steps and cannot be picked.

Differences that remain: tiervec was developed against tests like these and had more versions to choose from, its versions with segments keep the newest rows as float32, and RaBitQ-Library makes its caller keep the full vectors.

**Older figures (note of 2026-12-24).** The speed and CPU tables of the earlier runs are superseded, and so are some of their recall and memory figures: DiskANN3 was compiled without AVX2, and there were [other mistakes](https://github.com/humemai/tiervec/issues/752#issuecomment-8035822722) in the adapters and the test program. The old results stay as a record.

Later, the best ones also get searches while writes run, a tight memory limit, and a second set of vectors. The test program stays as the standing benchmark of vector libraries in this repository ([#787](https://github.com/humemai/tiervec/issues/787)).

### How the engine is picked

The use decides: vector search for the memory of agents, inside an embedded database. So a library is judged with SQLite around it, with its transactions and crashes, and not only alone ([#723](https://github.com/humemai/tiervec/issues/723)). If one meets the limits there, aging included, it is used, and DiskANN3 is the closest candidate. The tests of the library alone show where a difference comes from, and the engine that is picked has to meet the limits at 10,000,000 vectors too, in a run and not by inference. tiervec keeps its own graph only if it is clearly better for this use, and only if its memory at the peak comes down to that of DiskANN3 with the same codes, links, and stream ([#773](https://github.com/humemai/tiervec/issues/773)). When the two are close, the library wins, because an engine of our own has to be maintained.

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
| [#338](https://github.com/humemai/tiervec/issues/338) | One data manifest for the gates: a seeded random subset, nested sizes, and exact answers, shared with MMDBBench |
| [#331](https://github.com/humemai/tiervec/issues/331) | The gates for thousands of small memories on one machine: bars for memory, open, unload, latency under mixed load, recall, threads, and crashes |
| [#164](https://github.com/humemai/tiervec/issues/164) | Memory per vector: codes of 1, 2, 4, 8 and 16 bits in memory with the full vectors on disk, measured at 1M then 10M, and the route at 1,536 dimensions |
| [#60](https://github.com/humemai/tiervec/issues/60) | One large shared memory: many writers and readers, throughput, tail latency, and crashes at size |

Done: [#329](https://github.com/humemai/tiervec/issues/329), [#326](https://github.com/humemai/tiervec/issues/326), [#4](https://github.com/humemai/tiervec/issues/4), [#226](https://github.com/humemai/tiervec/issues/226).

## After 0.2.0: the 100M tier

Decided 2026-12-17. The 0.2.0 gate stays at 10 million ([#321](https://github.com/humemai/tiervec/issues/321), on the Rust build). The next target is 100 million vectors at 768 dimensions on a 64 GB machine: codes of 1, 2 or 4 bits in memory, the full vectors on disk, measured small first (1M, then 10M, then 100M). A graph on disk ([#405](https://github.com/humemai/tiervec/issues/405)) and IVF are in the milestone `100M tier`; the builds from codes and the fp16 copy on disk are needed at 1M already and are part of the core bake-off.

| Issue | Part |
|---|---|
| [#60](https://github.com/humemai/tiervec/issues/60) | The scale target, now up to 100M x 768. The data set survey is on the issue (LAION-100M first) |
| [#74](https://github.com/humemai/tiervec/issues/74) | The code widths 1, 2, 4 (RaBitQ, [PR #655](https://github.com/humemai/tiervec/pull/655)), 8 (SQ8, SQ8 symmetric) and 16 bits (fp16), screened side by side on x86 without VNNI, x86 with VNNI and Arm |
| [#642](https://github.com/humemai/tiervec/issues/642) | Build from codes. Screen S46 ([PR #661](https://github.com/humemai/tiervec/pull/661)) kept SQ8 symmetric and parked the fp16 and plain SQ8 builds |
| [#646](https://github.com/humemai/tiervec/issues/646) | Codes in memory and an fp16 copy mapped on disk for the rerank |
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

This issue is open and waits for a condition, also written on the issue.

| Issue | Subject | When to revisit |
|---|---|---|
| [#263](https://github.com/humemai/tiervec/issues/263) | Workload: the size of an agent's memory is an assumption; find sizes from real deployments | Revisit when one of the asked projects answers, or when a default for small collections depends on their size. |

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

The lists below hold the open issues of 2026-12-22 by their labels `now` and `next`, with each issue's milestone. The issues without either label are under Later.

## Now

Worked on now, or first in line when the core bake-off allows it.

- [#646](https://github.com/humemai/tiervec/issues/646): Keep the fp16 copy on disk for the recheck, with 8, 4, or 2-bit codes in memory (milestone: Core bake-off at 1M)
- [#703](https://github.com/humemai/tiervec/issues/703): After a large load the process keeps about 19 GiB more memory than before #688; the 10M gate fails its memory check (milestone: 0.2.0 release gates)
- [#704](https://github.com/humemai/tiervec/issues/704): Merge: size-tiered count rule when the live rows do not fit in one segment (search p99 under writes is 2.03 and 2.07 times idle) (milestone: 0.2.0 release gates)
- [#722](https://github.com/humemai/tiervec/issues/722): Search and build are slower than FAISS HNSW at the same recall: find out why and close the gap (milestone: Core bake-off at 1M)
- [#723](https://github.com/humemai/tiervec/issues/723): Can an existing vector library replace the tiervec core? Survey, and a test of DiskANN3 on SQLite (milestone: Core bake-off at 1M)
- [#747](https://github.com/humemai/tiervec/issues/747): SQLite adapter: the first load of 1,000,000 vectors takes 8 to 10 minutes and 6.9 GB; build from the 8-bit codes (milestone: Ready for HumemDB)
- [#752](https://github.com/humemai/tiervec/issues/752): Core bake-off at 1M vectors: pick the best index and codes before release and integration (milestone: Core bake-off at 1M)
- [#773](https://github.com/humemai/tiervec/issues/773): Merges build the large graph again: 11.0 GiB at the peak for an index of 2.4 GB (1,000,000 vectors, 4-bit codes) (milestone: Core bake-off at 1M)

## Next

After the Now items. Most of them wait for the core bake-off.

- [#60](https://github.com/humemai/tiervec/issues/60): Scale target: one shared agent memory for a team (1M to 10M vectors, many concurrent writers and readers, crash safe) (milestone: 0.2.0 release gates)
- [#74](https://github.com/humemai/tiervec/issues/74): Code widths 1, 2, 4, 8 and 16 bits: side-by-side screens on x86 and Arm (milestone: Core bake-off at 1M)
- [#164](https://github.com/humemai/tiervec/issues/164): Memory per vector: codes of 1, 2, 4, 8 and 16 bits in RAM with full vectors on disk (Rust) (milestone: Core bake-off at 1M)
- [#263](https://github.com/humemai/tiervec/issues/263): Workload: the size of an agent's memory is an assumption; find sizes from real deployments (milestone: after 0.2.0)
- [#321](https://github.com/humemai/tiervec/issues/321): Release gate: the published large sizes of two real data sets (10 million at 768 and 7.4 million at 1,536 dimensions) must work on default settings (milestone: 0.2.0 release gates)
- [#331](https://github.com/humemai/tiervec/issues/331): Release gate: thousands of small memories on one machine (milestone: 0.2.0 release gates)
- [#338](https://github.com/humemai/tiervec/issues/338): One data manifest for the gates: seeded random subset, nested sizes, exact answers, shared with MMDBBench (milestone: 0.2.0 release gates)
- [#404](https://github.com/humemai/tiervec/issues/404): IVF as a segment format: study and decision (milestone: 100M tier)
- [#405](https://github.com/humemai/tiervec/issues/405): On-disk graph segment (DiskANN-style): study and decision (milestone: 100M tier)
- [#499](https://github.com/humemai/tiervec/issues/499): Store tiervec inside the host database: Rust adapters for SQLite (HumemDB) and ArcadeDB (C interface, #649) (milestone: integration and upkeep)
- [#500](https://github.com/humemai/tiervec/issues/500): A SQLite extension that takes vec1's SQL: tiervec as a drop-in replacement for vec1 (milestone: integration and upkeep)
- [#502](https://github.com/humemai/tiervec/issues/502): tiervec against vec1: pros, cons and a head-to-head measurement on SQLite (milestone: integration and upkeep)
- [#584](https://github.com/humemai/tiervec/issues/584): Prior art: libSQL's DiskANN index inside the SQLite file, compare with the SQLite adapter (milestone: Core bake-off at 1M)
- [#607](https://github.com/humemai/tiervec/issues/607): Implementation review against best-in-class vector indexes (Rust crate; Java removed) (milestone: Core bake-off at 1M)
- [#622](https://github.com/humemai/tiervec/issues/622): SQLite adapter: a mark written under a masking authorizer makes a denied reader skip the row silently (milestone: integration and upkeep)
- [#632](https://github.com/humemai/tiervec/issues/632): Timed comparison under churn: tiervec against the indexes its hosts already offer (milestone: integration and upkeep)
- [#642](https://github.com/humemai/tiervec/issues/642): Build memory: construct graphs from the fp16 copy or SQ8 codes instead of fp32 (milestone: Core bake-off at 1M)
- [#645](https://github.com/humemai/tiervec/issues/645): hardTailFactor: decide 2, 4, or 8 by a timed A/B (S44 left two candidates) (milestone: after 0.2.0)
- [#652](https://github.com/humemai/tiervec/issues/652): Per-platform native library packaging for the C interface (JAR and wheels) (milestone: integration and upkeep)
- [#710](https://github.com/humemai/tiervec/issues/710): small_gate: counting refinements from the #709 review (milestone: after 0.2.0)
- [#750](https://github.com/humemai/tiervec/issues/750): Measured search effort: close() waits for the measurement, and a short walk gets full credit (milestone: integration and upkeep)
- [#774](https://github.com/humemai/tiervec/issues/774): The memory budget should choose the code width (8, 4, or 2 bits) and what stays on disk (milestone: Core bake-off at 1M)
- [#775](https://github.com/humemai/tiervec/issues/775): SQLite adapter: allow 4-bit and 2-bit codes when the vectors stay in a column of the host (HumemDB) (milestone: Ready for HumemDB)

## Later

Tracked, not scheduled.

- [#559](https://github.com/humemai/tiervec/issues/559): npm: publish the scoped platform placeholders and set trusted publishers on release day (milestone: 0.2.0 release gates)
- [#569](https://github.com/humemai/tiervec/issues/569): 4-bit codes with the fp32 rerank in the tier: design through updates and merges (S35 passed) (milestone: Core bake-off at 1M)
- [#649](https://github.com/humemai/tiervec/issues/649): ArcadeDB on the Rust core: call tiervec's C interface from Java (JNI or FFM) instead of a Java implementation at parity (milestone: integration and upkeep)
- [#665](https://github.com/humemai/tiervec/issues/665): Adapters for other databases (DuckDB, PostgreSQL-style) after the SQLite and ArcadeDB adapters (milestone: integration and upkeep)
- [#689](https://github.com/humemai/tiervec/issues/689): Node close(): may block for a whole merge; set the core close flag before joining the worker? (milestone: after 0.2.0)
- [#724](https://github.com/humemai/tiervec/issues/724): SQL of vec1 on tiervec: what is left after #721 (milestone: integration and upkeep)
- [#731](https://github.com/humemai/tiervec/issues/731): Vector library test: five small faults to fix after the running test (milestone: integration and upkeep)

## Milestones

`Core bake-off at 1M` comes first ([#752](https://github.com/humemai/tiervec/issues/752)): the milestones `0.2.0 release gates`, `100M tier`, `integration and upkeep`, `after 0.2.0`, and `paper` wait for it, while `Ready for HumemDB` continues with what the SQLite adapter needs ([#747](https://github.com/humemai/tiervec/issues/747), [#775](https://github.com/humemai/tiervec/issues/775)). `0.2.0 release gates` holds the gates and what they need. `after 0.2.0` holds the parked work on the index. `paper` and `JOSS submission` keep their themes, and their open issues are parked too. `integration and upkeep` keeps its theme, holds the adapters and the speed comparisons, and its open issues wait for the bake-off too, except correctness fixes. `100M tier` holds what only the next scale target needs, a graph on disk and IVF ([list](https://github.com/humemai/tiervec/milestones)). No milestone has a due date that this project set for itself. The dates that come from outside are the JOSS submission, not before 2027-05-08 because JOSS asks for six months of public history ([#69](https://github.com/humemai/tiervec/issues/69)), with the arXiv preprint of the systems paper at the same time ([#79](https://github.com/humemai/tiervec/issues/79)).

## How to read measurements

The harness is in the repository ([BENCHMARKS.md](BENCHMARKS.md)), and the result files committed so far are listed in [EVIDENCE.md](EVIDENCE.md). A single run (n=1) is descriptive: it shows what happened, not what usually happens. A claim of a 1.3x difference or larger needs at least five runs, each in a fresh process, and a smaller difference needs more. Every study states its claim, its arms, its number of runs, and the bound it must meet before it runs. Memory figures say which unit and which counter they use, and latency figures say whether the caches were warm.

## Non-goals

- A server. The index is a library that runs in the host's process, with no network between the host and the index.
- A query language. The host parses SQL, Cypher, or anything else, and hands the index vectors and allowed-id sets.
- Its own persistence of records. The host's records are the source of truth, and everything the index stores is derived and can be rebuilt from them.
- GPU index builds or search.
