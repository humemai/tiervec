# Findings while the comparison runs

This page records what is learned during the comparison of [#752](https://github.com/humemai/tiervec/issues/752), as it happens: what can make a run unfair, what was changed after the first results, and what was found in the code. It is a log, not a result. The results of each step come in their own tables when the step has ended.

All figures are from 2026-12-25, on a machine with 20 cores (8 fast, 12 slow) and 64 GB of memory, unless a line says otherwise. "100K" and "1M" are 100,000 and 1,000,000 vectors.

## What can make a run unfair

### CPU use does not show how busy the machine is

Many runs share the machine. With 21 jobs running, the CPU was about 25% busy and the disk about 2%, but the memory traffic was already near half of what the memory can do in theory.

| Shared resource | Measured | Limit in theory |
|---|---:|---:|
| Memory traffic, median of 81 readings of 10 s | 32 GiB/s | 83 GiB/s |
| Memory traffic, highest reading | 52 GiB/s | 83 GiB/s |

The large user is the build of an index of 1M vectors: about 12.6 GiB/s for one build, against 0.4 to 1.6 GiB/s for a run in its measured part. These two figures are counted from cache misses and leave out what the processor fetches ahead, so they are too low.

**What follows:** builds start one or two at a time, and the machine is kept at or under 50% of its CPU. Runs repeated at 55 to 60% were 8 to 37% slower than at 29 to 50%, and not by the same amount for each library. In that check (repeated settings runs at 100K, median search time without pauses between the calls), repeats at equal load differed by 2 to 7%. The main runs below are paced and have more neighbours that change, so they differ more.

### Repeated runs still differ

The difference between the slowest and the fastest of the repeated runs, for the median search time from the moment a search was due:

| 100K | Write test, 5 runs | Aging test |
|---|---:|---:|
| tiervec, one graph | 23% | 16% (4 runs so far) |
| tiervec, two segments | 15% | 14% |
| tiervec, base | 25% | 16% |
| DiskANN3 | 24% | 15% |
| Qdrant's index | 35% | 19% |
| RaBitQ-Library | 3% | 14% |
| FAISS | 22% | 10% |
| VSAG | 11% | 19% (4 runs so far) |

In the write test, one slow period hit nearly every library about once, so the median of five leaves it out. In the aging test, the later runs were slower for most libraries.

**What follows:** the places in the next step follow [the written rule](../../docs/ROADMAP.md#how-the-libraries-are-tested) (within 10% counts as equal, then the lowest peak memory), which uses medians of several measures and not one search time. For a claim that one of the last two engines in the comparison is faster, these runs are not enough. Those two run again side by side, in turn, with a control that compares a candidate with itself.

### Qdrant's index can lose its vectors from memory because of a neighbour

With the setting that was picked for it (it arrives on `main` with the pull request of the results), Qdrant's index maps its 8-bit vectors from a file and keeps only its graph pinned in memory. (The adapter's older int8 setting pinned the codes too.) The other libraries hold everything in memory of their own. When large jobs beside it started or ended, the operating system dropped file pages from memory, although several GB were free. Then the searches of Qdrant's index had to read from disk.

| Qdrant run | Searches | Reads from disk in searches | Searches over 100 ms | Slowest operation, ms | Meets the limits |
|---|---:|---:|---:|---:|---|
| 100K, write, run 1 | 10,258 | 197 | 0 | 49 | yes |
| 100K, write, runs 2 to 5 | 10,258 each | 0 | 0 | 47 to 58 | yes |
| 100K, aging, runs 1 to 4 | 162,393 each | 0 to 530 | 0 | 51 to 99 | yes |
| 100K, aging, run 5 | 162,393 | 16,871 | 38 | 310 | yes |
| 1M, write, build effort 100, run 1 | 103,764 | 6,377 | 0 | 102 | yes |
| 1M, write, build effort 200, run 1 | 103,764 | 221,842 | 116 | 1,439 | no |

None of the 76 finished runs of the other libraries read from disk in any operation.

**The rule**, written after these runs were seen and before any repeat:

- It holds for every library and does not look at the speed: a run is repeated when its searches read from disk more than once per 100 searches while the operating system was dropping file pages. In the table that is run 1 of the write test and run 5 of aging at 100K, and the write run of each of the two settings at 1M (build effort 100 and 200).
- The repeats are made before any decision to drop or place a library uses those runs.
- The repeat takes the place of the run in the median and in the check of the limits. Both are shown, with the reason.
- When the repeat has the same trouble, it is not counted either, and the runs wait until the files stay in memory.
- Repeats of Qdrant's runs are made only while Qdrant is still in the comparison.

From now on a small job keeps the files of Qdrant's index in memory during its 1M runs and while it is repeated. The runs inside SQLite record their reads from disk too, for every engine.

This is also a property of the design: on a machine with little free memory, an index that is mapped from a file can become slow at any time.

## What changed after the first results

| Change | Why | How it stays fair |
|---|---|---|
| A new version of tiervec with a Vamana graph (one flat graph, linked by DiskANN3's rule) is being tried | DiskANN3 did well at 100K, and tiervec had never been tested with the same kind of graph and a low build effort together | It was added after the first results, and every table will say so. It is tuned on practice vectors only, with at most 10 settings (each library had 13 to 15). It enters a step only beside new runs of DiskANN3 and of the lead version of tiervec, and no running step waits for it. It is not the lead: it can take the lead's place only after fresh runs on vectors not used before, the same rule as for every other version |
| A run whose searches read from disk is repeated, by [the rule above](#qdrants-index-can-lose-its-vectors-from-memory-because-of-a-neighbour) | The operating system had dropped Qdrant's file pages because of a neighbour | The rule was written after those runs were seen. It holds for every library, does not look at the speed, and both runs are shown |
| A small separate job keeps Qdrant's files in memory during its 1M runs and while Qdrant is repeated: it touches the mapped files every 2 seconds | The operating system dropped these file pages when large jobs beside Qdrant started or ended | The memory figure in the tables is taken from Qdrant's own process and counts the file pages that it has touched itself. The helper is another process and adds nothing to that figure. The help is disclosed here |

## What was found in the code

None of these change a finished run. Each was found by a test or a review before the database test starts. The fixes marked "Fixed" are not on `main` yet: they arrive with the pull request of the results. The other rows are still open.

| Where | Found | State |
|---|---|---|
| The common way to connect a library to SQLite | A crash while an index was saved again could lose the older copy | Fixed: the new copy takes the place of the old one in one step, and a kill test covers it |
| The same | After a save that was put off, the background cleanup of every library stayed off until the next write | Fixed |
| tiervec with one graph, inside SQLite (not released) | Tables left over from a dropped index could be taken for live ones, with an error or a wrong answer | Being fixed before the database test |
| Our way to store DiskANN3 | A change log in another format is started again without an error, which could lose data. The log is off in the database test | Must be fixed before any use outside the test |
| tiervec's rebuild with little memory, in a change that is not on `main` yet ([#747](https://github.com/humemai/tiervec/issues/747)) | The codes of some deleted rows can stay in memory and in the database after such a rebuild | Needs a way to force a full rebuild before tiervec is used where deleted data must be gone |
