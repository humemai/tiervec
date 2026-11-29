## Rules for a second measurement: #217 with a fold after the long merge

I am posting these before the first timed run. The [first measurement](https://github.com/humemai/tiervec/issues/216#issuecomment-7261868382) gave B (opt-in) by its rules, because in the compaction on sift128 the median search during the writes was 22.5% slower with #217 (bound +10%). One cost there was the segments sealed beside the long merge, which stayed until a later merge by count. I added a small change on top of #217 that merges them into one right after the long merge, and I will time it against `main` before anything is decided. Nothing is merged.

**The change** (draft #234): a segment sealed beside a merge is marked. When the ratio, count, and dead rules pick nothing and two or more marked segments are there, the next merge takes all of them (under the size-ratio trigger, without the largest). The merged segment is not marked. No new setting or public API.

**Builds.** I compare `main` at `e068d5b` (build A) with the fold build, `6d1e580` (build B: #217 rebased on that `main`, plus the fold). Both have #220, #229, and #230, which the first measurement did not have.

The same cells, sizes, and rates as in [the first rules](https://github.com/humemai/tiervec/issues/216#issuecomment-7259830129):

| Cell | Data | Merge policy | Base rows | Writes | What makes a merge long |
| --- | --- | --- | ---: | --- | --- |
| `defdel` | sift128 | default | 300,000 | 25,000 at 500/s | 31% of the base is deleted right before the writes, so the large segment is compacted |
| `dbdel` | dbpedia768 | default | 100,000 | 16,000 at 500/s | the same compaction |
| `cand` | sift128 | the candidate of #4: `maxSegments` 2, `mergeFan` 2, `mergeTriggerRatio` 0.10, `splitBeam` true | 200,000 | 60,000 at 400/s | rebuilds of the large segment |
| `def` | sift128 | default | 200,000 | 40,000 at 400/s | nothing (control: I expect no long merge) |

In `cand` the count rule already merges such segments, so I expect no difference there from #217 as built.

**Figures.** As before: the delay of one add, from the time it was due to its return (p50, p99, longest), back-pressure waits, and search p50, p99, and recall@10 at `ef` 100, over all searches during the writes and over the searches that overlap a long merge (one that lasts at least as long as 4,000 new rows take to arrive). Each search is scored against the exact answers over the rows that were in the index when it started.

**Also measured, for information only** (no bound): for each long cell, search p50, p99, recall, and segment count before, during, and after the long merge or merges of each build's own run (after: searches that start once the last long merge has ended, so a fold is inside this period); the merges that start after it while the writes go on (how many, their rows, and the time of the first); the rows built by all merges during the writes; and the segments at the end of the writes and merges.

**A pair counts** when both runs pass their checks, package thermal throttling is at most 5% of the write stream in each, and other processes used at most 0.5 core on the measured cores. A cell is read with at least 3 counted pairs.

| Rule | Cells | Passes when (fold build against `main`) |
| --- | --- | --- |
| P1, the wait | `cand`, `defdel`, `dbdel`, each only if `main` waited in every counted pair | in every counted pair the longest delay of an add is at most 0.25 of `main`'s, and back-pressure waits are at most 0.10 of `main`'s |
| P2a, all searches | every read cell | median over pairs: p50 ratio at most 1.10, p99 ratio at most 1.25, recall difference at least -0.005 |
| P2b, searches during long merges | every read cell with at least 100 such searches in every counted run | the same three bounds |
| P3, ordinary default use | `def` | in every counted run no tail is sealed beside a merge and no add waits for room |

**Decision.** I will recommend #217 on by default with the fold if P3 passes, no P2a or P2b fails in any read cell, and P1 passes in at least one cell. Otherwise I will recommend opt-in, as before. If `def`, or every cell with long merges, is not read, there is no decision by these rules. These runs do not time #217 as built, so they cannot recommend it over the fold; a comparison with the first measurement is across two sets of runs and two versions of `main`, and is information only.

<details>
<summary>Setup</summary>

- The same laptop and settings as the first measurement: Intel Core Ultra X9 388H, each JVM pinned to its 8 E cores (4 to 11), turbo on, governor `powersave`; a fresh JVM per run, Temurin 25.0.5+8, `-Xms6g -Xmx6g -XX:+UseG1GC -XX:+AlwaysPreTouch`, Vector API module; 4 build threads, one paced writer, one searcher at 100 searches/s, `k` 10, `tailLimit` 2000, `smallLimit` 1000, `M` 16, `efConstruction` 200, float32, no seal by age.
- The same harness source, compiled unchanged against both builds, and the same data.
- One timed run at a time under one lock, with the same quiet and temperature gates. A pair runs both builds of a cell back to back, in alternating order. Up to 5 rounds in the order `defdel`, `dbdel`, `cand`, `def`. No run starts after 08:30 KST on 2026-11-30. If time is short, control pairs are dropped first: one starts only when the long cells of rounds 1 to 3 (later, of all rounds) still fit. The fixed layouts of the first measurement are not run again.
- Before posting this I ran a small-scale smoke of both builds. None of its figures are part of the result.

</details>
