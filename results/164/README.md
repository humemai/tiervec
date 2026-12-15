# #164: resting memory per vector, SQ8 codes with mapped fp32, SQ8 only, and store-once

Method of the measurement of [#164](https://github.com/humemai/tiervec/issues/164). The figures are posted on the issue and written here when the run is read. Nothing in it is timed, so it may share a host; every JVM or process runs in its own systemd scope (its own cgroup, `MemoryMax`, no swap), and the cgroup path and limits are recorded in every line.

## What is measured

One data set: the first 100,000 and 1,000,000 rows of the Cohere Wikipedia embeddings (768 dimensions, dot product), 1,000 queries with the published exact answers (`wikipedia-100K`, `wikipedia-1M`), the next 1,000 queries as the warm set.

| Arm | Driver | What it is |
| --- | --- | --- |
| `sq8-mapped` | `MemRss` (Java) | SQ8 codes on the heap, fp32 vectors mapped from the segment files (`vectorStorage=MAPPED`), today's compact layout |
| `sq8-only` | `MemRss` (Java) | `graph.sq8Only` (#596): sealed segments keep only the SQ8 codes |
| `fp32-heap`, `fp32-mapped` | `MemRss` (Java) | controls with no codes |
| `store-once` | `mem164` (Rust example, SQLite adapter) | `create_over` a host column (#577): links and SQ8 codes in the index, the host column is the only fp32 copy, candidates are rescored from it |
| `store-once-sq8only` | `mem164` (Rust) | the same with `graph.sq8Only`: sealed rows are scored on codes, no host read |
| `own` | `mem164` (Rust) | the adapter's own copy of the vectors (`_tv_vec`), the control for store-once |

The Java library cannot reach the store-once arm (it refuses a segment with external vectors), so the hosted arms run through the Rust SQLite adapter. The two drivers print the same `STAGE` lines, so one script reads both. The two libraries are different builds (segments of a Java tier against 100,000-row segments of the adapter), so a Java arm and a Rust arm are compared as designs, not as one engine. There is no 1-bit arm: neither library has a 1-bit segment code (no `graph.bits`).

## How

1. A build process makes the index from the first N rows (read with direct I/O, so the input takes no heap and no page cache of the process) and writes a checkpoint (Java) or a database file (Rust). It ends.
2. The page cache of those files is dropped (`posix_fadvise(DONTNEED)`), so the measure process reads them cold and the cgroup's file share is its own.
3. A measure process opens it and prints a `STAGE` line after the open (`loaded`), after the warm search set (`warm`, the resting figure), and after the recall searches (`after-recall`); the Rust driver adds `default-pass`. Each line has all of `/proc/self/smaps_rollup` (RSS, PSS, anonymous against file-backed), the RSS of the mapped segment files, the cgroup's `memory.current`, `memory.peak` and `memory.stat` (anon, file, file_mapped), and `/proc/self/io` (`rchar`, `read_bytes`). Java adds the heap after a full GC and `bytesHeld`. A JVM uses `-XX:+UseSerialGC` with tight free ratios, so the resting heap is the live heap and not collector slack.
4. recall@10 is against the published exact answers at the library's default search and at `ef` 50, 100, 200, 400.
5. Pages per query of the rescore: bytes returned by `read()` during the default pass divided by the SQLite page size and the number of queries (a read of a page that the operating system holds counts, a page in SQLite's own 2 MB cache does not).

`report.py` turns the lines into the tables (bytes per vector, median of three repeats). Harness: `java/src/bench/java/ai/humem/tiervec/MemRss.java`, `rust/examples/mem164.rs`.
