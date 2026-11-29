These are the validity and decision rules for the first measurement of many small collections, written before the first timed run. I will not change them after a timed run. A change would be a new study, with new rules posted first.

**What is compared**

The same rows and the same queries in two layouts, on one `HostEnv` (4 pool threads and 1 timer thread):

| Layout | Index | Search |
| --- | --- | --- |
| per tier | one `TieredIndex` per collection | no filter |
| shared | one `TieredIndex` with all rows | a `SizedIdFilter` that allows the ids of one collection and says how many there are; where a collection has at most 100 rows, also a plain predicate |

Code: `7d954a3`, public API only, default configuration apart from the build threads, JDK 25.0.5.

**Cells**

100, 1,000, and 10,000 collections of 20, 200, and 2,000 rows, and one skewed mix (800 collections of 20 rows, 150 of 200, 45 of 2,000, and 5 of 20,000). 10,000 collections of 2,000 rows are left out: 20 million rows of 384 dimensions are 30.7 GB of raw vectors, which does not fit the machine.

**What is measured**

- **Footprint** (not timed): growth of used heap and of resident bytes over a baseline in the same JVM, after full collections, with threads, build permits, files, and bytes on disk. States: opened from a checkpoint (both layouts), rows added and not sealed by hand (the cells of 20 and 200 rows, and the skewed mix, where the large collections seal on their own), 1,000 and 10,000 empty tiers, and 1,000 tiers of 20 rows without a `HostEnv`.
- **Search**: single-thread p50 and p99, and recall@10 against an exact scan of the queried collection. Each query takes a collection uniformly at random. A round is one fresh JVM per layout, back to back, in alternating order; 5 rounds, up to 7 while fewer than 4 are clean.
- **Reopen**, for tiers of 20, 200, and 2,000 rows: 200 tiers per run. For each: drop its files from the page cache, check that no page is resident, open, search, search again, checkpoint into a new directory, add one row, checkpoint, checkpoint unchanged, close; then open the same tier with a warm cache. 3 runs per size, up to 5 while fewer than 3 are clean.

**Validity**

| What | Rule |
| --- | --- |
| a run | fails and counts for nothing unless every hit belongs to the queried collection, the hit count is right, recall is 1.0 wherever the search is an exact scan, a reopened index answers 200 queries as before, and no page of a "cold" tier was resident |
| a clean timed run | thermal throttle time (the two cores, and the package) at most 1 percent of the timed part, and no other load: no other program above half a core, no other benchmark or build, no second job on the two cores, no open camera or microphone, no sleep |
| a search cell is read | at least 4 clean rounds, and in every arm the largest p50 of a clean round is at most 1.15 times the smallest |
| a reopen size is read | at least 3 clean runs, and the p50 of cold open plus first search differs by at most a factor of 1.25 between them |
| not read | no latency is reported; the cell may run once more, unchanged, and that second run is the one reported |

**Decision 1: does the library need an unload or a lazy-open call?**

| Question | No new call is needed when, at every size |
| --- | --- |
| bringing a tier back | cold open plus first search is at most 10 ms at p50 and 50 ms at p99 |
| dropping an idle tier (checkpoint and close, as today) | p50 of the checkpoint plus p50 of the close is at most 20 ms, both after one added row and unchanged |

A size over a bar gets a follow-up issue with its figures. This study does not design the call.

**Decision 2: which layout does the documentation recommend?**

Per cell, from the geometric mean of the p50 over clean rounds, the mean recall, and the used heap after open. "Shared" here means with the `SizedIdFilter`. The first rule that holds wins.

| Verdict | Rule |
| --- | --- |
| one tier per collection | recall at least shared minus 0.01, p50 at most 1.10 times shared, heap at most 2 times shared |
| one shared tier | recall at least 0.95, p50 at most 2 times per tier, heap at most half of per tier |
| trade-off | everything else |

The documentation recommends a layout when the cells 1,000 x 200, 1,000 x 2,000, and 10,000 x 200 give the same verdict. Otherwise it states the trade-off by size. The other cells and the plain predicate are reported and do not decide.

**Why these limits.** A memory search runs before a model call that takes far longer than 10 ms, so a reopen under that bar is not what a user notices. The 1.10 and the factors of 2 ask for a clear difference before one layout is recommended over the other.

<details>
<summary>Data, settings, conditions, and what is not covered</summary>

- Data: generated, 384 dimensions, cosine. 256 topics; each collection draws from 8 of them. A row is the centre of its topic plus noise in a 32-dimensional subspace of that topic. A query is a new point from the topic of a random row of its collection. `k` = 10.
- Index state: every tier holds one segment and an empty tail (below 1,000 rows an exactly scanned segment, from 1,000 rows a graph). Graphs of single tiers are built on one thread, the shared graph on 8. Each layout is built once, checkpointed, and every run opens that checkpoint.
- Search runs: warm-up of 20 s or 20,000 queries, whichever comes first, then passes over the same 2,000 queries for at least 15 s.
- Reopen runs: 600 warm-up cycles on 20 other tiers first. "Cold" means that the file data is not in the page cache (`fsync`, `posix_fadvise`, checked with `mincore`); directory and inode caches stay warm, and the cache of the drive is not controlled.
- Conditions: one x86-64 laptop with AVX2 (8 float lanes) and an NVMe drive, turbo on, `powersave` governor, timed JVMs on two fixed cores, one at a time, each after a quiet window and a temperature gate. Timed runs use a fixed heap with `-XX:+AlwaysPreTouch`; footprint runs use `-Xms64m -XX:MinHeapFreeRatio=5 -XX:MaxHeapFreeRatio=10` and G1.
- Not covered: real embeddings and other dimensions, collections that lie apart in space, concurrent searches or writes, mapped vector storage, SQ8, the first open after JVM start, other JDKs, native images, and aarch64. Search latency on a machine with turbo on carries more noise than on a fixed clock; the spread limits above are the guard.

</details>
