## Rules for the measurement of #217: on by default (A) or opt-in (B)

I am posting these before the first timed run. I compare `main` at `2feb677` (the base of #217) with the head of #217, `6723b16`, on my laptop. `main` has since moved by four commits (three change only docs, one changes search, #220), and neither build has them.

| Cell | Data | Merge policy | Base rows | Writes | What makes a merge long |
| --- | --- | --- | ---: | --- | --- |
| `cand` | sift128 | the candidate of #4: `maxSegments` 2, `mergeFan` 2, `mergeTriggerRatio` 0.10, `splitBeam` true | 200,000 | 60,000 at 400/s | rebuilds of the large segment |
| `def` | sift128 | default | 200,000 | 40,000 at 400/s | nothing (control: I expect no long merge) |
| `defdel` | sift128 | default | 300,000 | 25,000 at 500/s | 31% of the base is deleted right before the writes, so the large segment is compacted |
| `dbdel` | dbpedia768 | default | 100,000 | 16,000 at 500/s | the same compaction |

**Figures.** The delay of one add, from the time it was due to its return (p50, p99, longest), and back-pressure waits. Search p50, p99, and recall@10 at `ef` 100, over all searches during the writes, and over the searches that overlap a long merge (one that lasts at least as long as 4,000 new rows take to arrive, which is half of the hard tail limit). Each search is scored against the exact answers over the rows that were in the index when it started.

**A pair counts** when both runs pass their checks, package thermal throttling is at most 5% of the write stream in each, and other processes used at most 0.5 core on the measured cores. A cell is read with at least 3 counted pairs.

| Rule | Cells | Passes when (PR against `main`) |
| --- | --- | --- |
| P1, the wait | `cand`, `defdel`, `dbdel`, each only if `main` waited in every counted pair | in every counted pair the longest delay of an add is at most 0.25 of `main`'s, and back-pressure waits are at most 0.10 of `main`'s |
| P2a, all searches | every read cell | median over pairs: p50 ratio at most 1.10, p99 ratio at most 1.25, recall difference at least -0.005 |
| P2b, searches during long merges | every read cell with at least 100 such searches in every counted run | the same three bounds |
| P3, ordinary default use | `def` | in every counted run no tail is sealed beside a merge and no add waits for room |

**Decision.** I recommend A if P3 passes, no P2a or P2b fails in any cell, and P1 passes in at least one cell. Otherwise I recommend B. If `def`, or every cell with long merges, is not read, there is no decision.

<details>
<summary>Setup</summary>

- Intel Core Ultra X9 388H laptop, each JVM pinned to its 8 E cores (4 to 11), turbo on (I cannot switch it off there), governor `powersave`.
- A fresh JVM per run: Temurin 25.0.5+8, `-Xms6g -Xmx6g -XX:+UseG1GC -XX:+AlwaysPreTouch`, Vector API module. 4 build threads (the default), one paced writer, one searcher at 100 searches/s, `k` 10, `tailLimit` 2000, `smallLimit` 1000, `M` 16, `efConstruction` 200, float32, no seal by age.
- One timed run at a time under one lock, after a quiet check and a wait of at most 300 s for a package temperature of 65 C or less, with another such wait (at most 120 s) after the first build. A round runs both builds of a cell back to back, in alternating order. Up to 5 rounds. No run starts after 07:30 KST on 2026-11-30.
- The harness is a new one on the public API (not `PacedWrites`), compiled unchanged against both commits. It records every add and every search.
- sift128 is the set of #4 (same checksums). dbpedia768 is the first 768 dimensions, scaled to length 1, of 200,000 rows of `Qdrant/dbpedia-entities-openai3-text-embedding-3-large-1536-1M` at revision `4a97312`, with 1,000 held-out queries.
- Once, for information only: search latency and recall of fixed layouts (a tail of 8,000 rows against 0 to 8 extra segments of 4,000 rows).
- Before writing this I ran a small-scale smoke of both builds, and two sizing runs of `main` alone to choose the sizes. None of their figures are part of the result.

</details>
