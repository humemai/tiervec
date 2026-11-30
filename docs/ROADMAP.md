# Roadmap

The order of work follows one question: what does a database that embeds this index for agent memory need from it? The list is ordered by that need. It has no dates of its own (see [Milestones](#milestones)). Each item is a GitHub issue with a problem statement, an acceptance test, and an explicit out-of-scope list. What exists today is in [STATUS.md](STATUS.md), and the architecture is in [DESIGN.md](DESIGN.md).

## What a host needs

A host is the database that runs the index in its own process. These are the properties that decide whether an index fits a host, as opposed to fitting a benchmark:

- A committed vector is found by the next query, exactly, also across a seal, a merge, or a swap.
- Update and delete stay correct when the host reuses a record id.
- A batch of adds and deletes becomes visible as a unit.
- The index survives a crash and reopens without a full rebuild, and a damaged file is detected, never trusted.
- A filter from the host's query language (an allowed set of ids) is fast and correct at every selectivity.
- Memory is bounded, and the host, not the index, owns threads, build concurrency, and the memory budget.
- Rebuild and merge cost does not stall queries while writes continue.
- Small and medium collections work well by default, with few knobs.
- It runs on the JVM and in a native image.

## What agent memory needs next

The target is to be a good index, and if the measurements allow it the best one, for the memory of an agent inside a database: continuous creates, reads, updates, and deletes. [RELATED-WORK.md](RELATED-WORK.md) (2026-11-28) found that tiervec cannot claim this today, and [AGENT-MEMORY-BENCHMARK.md](AGENT-MEMORY-BENCHMARK.md) defines the measurement that could. The research of 2026-11-30 ranks the next experiments ([RESEARCH-2026-11-30.md](RESEARCH-2026-11-30.md)), and its credibility check says which of them rest on weak sources ([CREDIBILITY-2026-11-30.md](CREDIBILITY-2026-11-30.md)). The order below follows that review. The new items are in the milestone [agent-memory workload](https://github.com/humemai/tiervec/milestones). A result that favors another design changes the design, breaking changes included.

| Step | Question | Open issues | Done |
|---|---|---|---|
| 1 | What happens to recall, freshness, latency, write cost, memory, and restart under churn, and against a live graph, JVector, and Lucene? | [#159](https://github.com/humemai/tiervec/issues/159), [#160](https://github.com/humemai/tiervec/issues/160), [#250](https://github.com/humemai/tiervec/issues/250) | |
| 2 | Do answers and recall hold under a steady stream of changes? Snapshot reads for batches ([built](STATUS.md#atomic-batches)), and the update rules of long-lived graphs | [#161](https://github.com/humemai/tiervec/issues/161), [#249](https://github.com/humemai/tiervec/issues/249) | [#163](https://github.com/humemai/tiervec/issues/163), [#16](https://github.com/humemai/tiervec/issues/16) |
| 3 | Is filtered search good at every share, also for filters that follow the data? | [#162](https://github.com/humemai/tiervec/issues/162), [#12](https://github.com/humemai/tiervec/issues/12) | |
| 4 | Can a host keep thousands of collections, and restart without sealing first? | [#226](https://github.com/humemai/tiervec/issues/226) | [#165](https://github.com/humemai/tiervec/issues/165), [#158](https://github.com/humemai/tiervec/issues/158) |
| 5 | How much memory does a row need? | [#164](https://github.com/humemai/tiervec/issues/164), [#72](https://github.com/humemai/tiervec/issues/72), [#73](https://github.com/humemai/tiervec/issues/73), [#74](https://github.com/humemai/tiervec/issues/74) | |
| 6 | Which merge layout and merge mode cost least at equal recall? | [#4](https://github.com/humemai/tiervec/issues/4), [#249](https://github.com/humemai/tiervec/issues/249) | [#16](https://github.com/humemai/tiervec/issues/16), [#216](https://github.com/humemai/tiervec/issues/216) |
| 7 | How large is one agent's memory? The layout advice of step 4 and the weight on the exact path assume hundreds to a few thousand vectors per memory, which rests on benchmark datasets only | [#263](https://github.com/humemai/tiervec/issues/263) | |

## Decisions in force

Each is the current decision and open to change. The reasons are on the issues.

- ArcadeDB: no more integration work ([#78](https://github.com/humemai/tiervec/issues/78)) until the comparison of tiervec's merges with JVector's compactor ([#249](https://github.com/humemai/tiervec/issues/249)) is done, because ArcadeDB's own branch already merges with that compactor (decided 2026-11-30).
- Rust: the pilot ends after its timing run against the native image, and no write path is ported until a host commits to Rust ([#71](https://github.com/humemai/tiervec/issues/71), decided 2026-11-30).
- Benchmark: time-window filters and a decayed ranking come in as a counting screen after the top three experiments of the research page ([#251](https://github.com/humemai/tiervec/issues/251), decided 2026-11-30).
- The size of an agent's memory is an assumption until sizes from a real deployment are found ([#263](https://github.com/humemai/tiervec/issues/263)).

The lists follow the labels `now`, `next`, and `later` of the open issues, with each issue's milestone.

## Now

Being worked on now: an open pull request or a run in progress.

- [#12](https://github.com/humemai/tiervec/issues/12): Allowed-id filters: measure the selectivity range and add fast paths (milestone: 0.2.0 scale and host contract)
- [#71](https://github.com/humemai/tiervec/issues/71): Rust implementation: pilot, scope and a shared file format as the contract
- [#161](https://github.com/humemai/tiervec/issues/161): Graphs that live through deletes: measure alpha and repair low-degree nodes before graph reuse becomes a default (milestone: agent-memory workload)
- [#169](https://github.com/humemai/tiervec/issues/169): Measure what the fixed lane-sum order (#105) costs in speed, before the next release (milestone: 0.2.0 scale and host contract)
- [#247](https://github.com/humemai/tiervec/issues/247): Two tiers that checkpoint into one directory can fail every later checkpoint, or publish a manifest that names the other tier's file (milestone: 0.2.0 scale and host contract)
- [#249](https://github.com/humemai/tiervec/issues/249): Benchmark: compare tiervec's merges with JVector's compactor under deletes (milestone: agent-memory workload)
- [#250](https://github.com/humemai/tiervec/issues/250): Benchmark: count live rows that searches no longer find, and report the recall of the worst queries (milestone: agent-memory workload)

## Next

After the Now items.

- [#4](https://github.com/humemai/tiervec/issues/4): Choose the default merge policy: one large segment plus a small recent one (milestone: 0.2.0 scale and host contract)
- [#13](https://github.com/humemai/tiervec/issues/13): Host-owned executor, build permits, and memory budget instead of own threads (milestone: 0.2.0 scale and host contract)
- [#60](https://github.com/humemai/tiervec/issues/60): Scale target: one shared agent memory for a team (1M to 10M vectors, many concurrent writers and readers, crash safe) (milestone: 0.3.0 scale and research)
- [#159](https://github.com/humemai/tiervec/issues/159): Benchmark: replay an agent-memory runbook and score recall, freshness, latency, write cost, memory, and restart under churn (milestone: agent-memory workload)
- [#160](https://github.com/humemai/tiervec/issues/160): Benchmark baselines under churn: a live-graph arm, a JVector update arm, and a Lucene arm (milestone: agent-memory workload)
- [#162](https://github.com/humemai/tiervec/issues/162): Filtered search: try a filter-aware walk before falling back to a scan (milestone: agent-memory workload)
- [#164](https://github.com/humemai/tiervec/issues/164): Memory per vector: SQ8 codes on the heap with mapped fp32 vectors, then a decision on 1-bit codes with rerank (milestone: agent-memory workload)
- [#181](https://github.com/humemai/tiervec/issues/181): Use smaller graph chunks: at 20 rows the live graph holds about 16 times more bytes per row than it needs (milestone: agent-memory workload)
- [#226](https://github.com/humemai/tiervec/issues/226): Unloading an idle tier takes about 26 ms, and an unchanged checkpoint costs as much (milestone: agent-memory workload)
- [#263](https://github.com/humemai/tiervec/issues/263): Workload: the size of an agent's memory is an assumption; find sizes from real deployments (milestone: agent-memory workload)

## Later

Tracked, not scheduled. [#19](https://github.com/humemai/tiervec/issues/19) keeps a checklist of items that wait until the host contract holds; each becomes its own issue when it is promoted.

- [#19](https://github.com/humemai/tiervec/issues/19): Later: work that waits until the host contract holds
- [#66](https://github.com/humemai/tiervec/issues/66): Software page on humem.ai (milestone: paper evidence)
- [#67](https://github.com/humemai/tiervec/issues/67): Evidence page: how the tiervec measurements are published (milestone: paper evidence)
- [#69](https://github.com/humemai/tiervec/issues/69): JOSS submission: a short software paper, not before 2027-05-08 (milestone: JOSS submission (not before 2027-05-08))
- [#72](https://github.com/humemai/tiervec/issues/72): Quantization: screen SQ8 on the graph tier at 100k and 1M, JVM and native image (milestone: 0.3.0 scale and research)
- [#73](https://github.com/humemai/tiervec/issues/73): Binary quantization: recall at 1M and the re-rank policy (milestone: 0.3.0 scale and research)
- [#74](https://github.com/humemai/tiervec/issues/74): Product quantization: scope and a decision (milestone: 0.3.0 scale and research)
- [#76](https://github.com/humemai/tiervec/issues/76): ARM: measure the JVM kernels and the native image on real arm64 hardware (milestone: paper)
- [#78](https://github.com/humemai/tiervec/issues/78): ArcadeDB integration: plan, scope and what ArcadeDB has to provide (milestone: integration and upkeep)
- [#79](https://github.com/humemai/tiervec/issues/79): Systems paper: outline, claims and the evidence list (milestone: paper)
- [#97](https://github.com/humemai/tiervec/issues/97): Rotate the Central user token before 2027-11 (milestone: integration and upkeep)
- [#117](https://github.com/humemai/tiervec/issues/117): Re-run the native INT8 against FP32 comparison on the merge of jvector 709 and on the first release that has it
- [#121](https://github.com/humemai/tiervec/issues/121): Head-to-head: tiervec graph tier against jvector (FP32 and INT8) at 100k, 1M and 10M (milestone: paper evidence)
- [#202](https://github.com/humemai/tiervec/issues/202): Research page on humem.ai (milestone: paper evidence)
- [#254](https://github.com/humemai/tiervec/issues/254): Format: name the lock call, because a Rust process can take the directory lock while Java holds it

## Milestones

The issues are grouped in milestones: two releases, `0.2.0 scale and host contract` and `0.3.0 scale and research`, each tagged when its issues are done, and the themes `agent-memory workload`, `paper evidence`, `paper`, `JOSS submission`, and `integration and upkeep` ([list](https://github.com/humemai/tiervec/milestones)). No milestone has a due date that this project set for itself. The dates that come from outside are the JOSS submission, not before 2027-05-08 because JOSS asks for six months of public history ([#69](https://github.com/humemai/tiervec/issues/69)), with the arXiv preprint of the systems paper at the same time ([#79](https://github.com/humemai/tiervec/issues/79)), and the Central token, which expires around 2027-11 ([#97](https://github.com/humemai/tiervec/issues/97)).

## How to read measurements

The harness is in the repository ([BENCHMARKS.md](BENCHMARKS.md)), and the result files committed so far are listed in [EVIDENCE.md](EVIDENCE.md). A single run (n=1) is descriptive: it shows what happened, not what usually happens. A claim of a 1.3x difference or larger needs at least five runs, each in a fresh JVM, and a smaller difference needs more. Every study states its claim, its arms, its number of runs, and the bound it must meet before it runs. Memory figures say which unit and which counter they use, and latency figures say whether the JIT was warm.

## Non-goals

- A server. The index is a library that runs in the host's process, with no network between the host and the index.
- A query language. The host parses SQL, Cypher, or anything else, and hands the index vectors and allowed-id sets.
- Its own persistence of records. The host's records are the source of truth, and everything the index stores is derived and can be rebuilt from them.
- GPU index builds or search.
