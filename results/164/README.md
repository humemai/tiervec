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

1. A build process makes the index from the first N rows and writes a checkpoint (Java) or a database file (Rust). It ends. The Java build reads the input with direct I/O, so the input takes no heap and no page cache of the build. The Rust build reads it with buffered `File` reads, one batch of `--seg-rows` rows at a time (default 100,000 rows: a 307,200,000-byte buffer at 768 dimensions) and leaves the input in the page cache, so size the build's `MemoryMax` with that buffer and the host column's pages in it. Only the measure process is read for memory.
2. The page cache of the output is evicted before every measure process: `uv run --no-project python -I results/164/dropcache.py PATH...` (a checkpoint directory or the database file's directory; `posix_fadvise(DONTNEED)` after an `fsync`). The kit runs it between the build and each repeat. The measure process then reads cold, and the cgroup's file share is its own. The input file is not evicted and is not read by the measure process except for the queries.
3. A measure process opens it and prints a `STAGE` line after the open (`loaded`), after the warm search set (`warm`, the resting figure), and after the recall searches (`after-recall`); the Rust driver adds `default-pass` (written after the default-beam loop). Each line has all of `/proc/self/smaps_rollup` (RSS, PSS, anonymous against file-backed), the RSS of the mapped segment files, the cgroup's `memory.current`, `memory.peak` and `memory.stat` (anon, file, file_mapped), and `/proc/self/io` (`rchar`, `read_bytes`). Java adds the heap after a full GC and `bytesHeld`. A JVM uses `-XX:+UseSerialGC` with tight free ratios, so the resting heap is the live heap and not collector slack.
4. recall@10 is against the published exact answers at the library's default search and at `ef` 50, 100, 200, 400.
5. Reads of the search loop (Rust, per query): `/proc/self/io` is read immediately before and after the default-beam loop of the 1,000 measured queries, with no stage reporting inside it, so the delta (`loop_io_rchar`, `loop_io_syscr`, `loop_io_read_bytes`) holds no read of `smaps`, `smaps_rollup` or the cgroup files. It is all read traffic of the search: SQLite's reads of the index tables of the snapshot (links, codes, marks) as well as the rescore. A read of a page that the operating system holds counts in `rchar`, a page in SQLite's own cache does not. The rescore is counted apart: `loop_host_rows` is the number of host-column rows (`SELECT "v" FROM "main"."h" WHERE "id" = ?1`) that the searches fetched, counted by SQLite's row trace on the connection, and times 3,072 bytes (768 dimensions of fp32) it is the vector bytes the rescore asked for. The page count of the rescore is not measured.

`report.py OUT_DIR [--check] [--reps 3]` turns the lines into the tables (bytes per vector per arm and stage, the reads of the loop, recall; the median over the repeats of an arm). It refuses repeats that differ in arm, rows, dimension, `k`, queries, beam, memory limit, JVM arguments or SQLite page size, and with `--reps N` an arm that has not N repeats. Harness: `java/src/bench/java/ai/humem/tiervec/MemRss.java`, `rust/examples/mem164.rs`.
