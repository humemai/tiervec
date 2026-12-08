# Pre-registration: checkpoint cost of a tier after #240 and #269 (tiervec#226)

Written before the first timed run. A change after a timed run is a new study with new rules. The posted comment on #226 repeats this file.

## Question

How long does `TieredIndex.checkpoint` take for a tier of 20, 200, and 2,000 rows, after one change, with no change, and as the first call after `open`, now that an unchanged checkpoint writes no generation (#240) and the cleanup of a publish does not flush the directory a second time (#269)? Is checkpoint plus close under the 20 ms bar that #165 set for dropping an idle tier?

## What is measured

Commit `f24704153667600b3cadcdc4da19cc1a6b5e0812` (`config.env`), public API only, default configuration, a `HostEnv` of 4 pool threads and 1 timer thread, JDK Temurin 25.0.5+8, 384 dimensions, cosine, unit-length generated rows. Each run: 200 tiers of the size, one tier per directory on the disk of the work folder (not a RAM disk), settled before timing (one sealed segment, empty tail, checkpointed). 40 more tiers run the whole sequence first and are not timed. One JVM per run, one thread. Per tier, in this order (`harness/.../CheckpointCost.java`):

| Case | What is timed |
| --- | --- |
| `unchangedOwn` | checkpoint, nothing changed since the tier's own checkpoint |
| `afterAdd` | one `add`, then checkpoint (the add is not timed) |
| `unchangedAfterAdd` | checkpoint again, nothing changed (the tail holds one row) |
| `closeA` | `close` |
| `openA` | `open` of the directory (reported, not judged against a bar) |
| `unchangedOpen` | the first checkpoint after `open`, nothing changed |
| `afterAddOpen` | one `add` on the reopened tier, then checkpoint |
| `closeB` | `close` |

The page cache is not dropped: the cost under study is the flushes of the drive, not the reads. A run fails and counts for nothing when a check of the harness fails: sizes after each step, the added row is the first hit after reopen, every checkpoint leaves a directory that opens with the right number of rows.

## Validity (before any figure is read)

The run is confined to its own cores by the job runner (`taskset`), and the launcher reads the allowed list back and refuses to start unconfined. Other jobs on other cores are allowed and are recorded in `env.txt` and the `corunners-before/after` files of each run: they are not a reason to refuse or to discard a run.

| What | Rule |
| --- | --- |
| a clean run | the thermal throttle counters did not grow during the timed part: the sum of `core_throttle_total_time_ms` over the allowed cores is unchanged (0 ms) and `package_throttle_total_time_ms` of the first allowed core is unchanged (0 ms); and every case passes the A/A control |
| A/A control | in one run the odd tiers and the even tiers are the same case twice: for every case the p50 of the larger half is at most 1.10 times the p50 of the smaller half |
| a cell (size and case) is read | at least 3 clean runs, and the largest p50 over the clean runs is at most 1.25 times the smallest |
| not read | no figure is reported for the cell. Up to 6 runs per size are made while fewer than 3 are clean; no other rerun |

## Decision

For each size, from the median over clean runs of the p50 (cells that are read):

| State | Checkpoint plus close | Verdict |
| --- | --- | --- |
| after one add | `afterAdd` p50 + `closeA` p50 | UNDER at 20 ms or less, OVER above |
| unchanged | `unchangedAfterAdd` p50 + `closeA` p50 | UNDER at 20 ms or less, OVER above |

The bar is the one of #165. If the changed case is OVER, the next step is option B or C of the comment of 2026-11-30 on #226 (not decided here); if UNDER, #226 can close. p99 and the other cases are reported, with no verdict. This study measures the library on one laptop (NVMe, ext4) and says nothing about another drive.

## Not covered

Another drive or file system, a cold page cache, many tiers sharing one drive at the same time, `checkpoint` into a new directory.
