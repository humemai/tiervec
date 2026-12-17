# Conformance set

> The Java implementation was removed on 2026-12-17 (last state: branch `java-final`). Paths, class names and commands on this page that name Java refer to that state. The Rust crate in `rust/` is the implementation.

The conformance set is the shared test of the Java build and the Rust build ([RUST-PARITY.md](RUST-PARITY.md), phase 1, [#418](https://github.com/humemai/tiervec/issues/418)). It is a folder of golden index directories, written by the Java build from fixed operation lists, with the answers that Java gave to a fixed list of searches. Both builds read it in CI. A case that the Rust build cannot pass yet is marked, with the row of the parity table that it waits on, so the table is a test result and not a list that someone keeps by hand.

## What is in it

```
conformance/
  cases/<name>/index/    the files of the directory, as the library wrote them
  cases/<name>/case.tsv  operations, hashes, answers
  rust-expected-fail.tsv the cases that Rust does not pass yet
  generate.sh            writes cases/ again
```

The files are kept in git and not in LFS: they are a few MB in all (CI fails above 4 MB), and the largest directory is a few hundred KB. Each case has tens to hundreds of rows of 3 to 37 dimensions. The cases cover fp32 and SQ8 segments, the three metrics, deletes and replaced ids (hidden rows), a segment whose rows are all hidden, several segments, the result of a merge, an empty directory, a persisted tail (fp32 and SQ8), filters (an allowed set, a modulus, scan-first, walk-first), writes after a reopen (`add`, `delete`, replace, `apply`), operation lists that a writer must replay (flat tail, seal, merge, checkpoint and reopen), and the flat index with fp32 and with binary codes. The table of cases per row of the parity table is at the end of [RUST-PARITY.md](RUST-PARITY.md#conformance-cases).

Java has no persisted form of binary codes: `Quant.BINARY` exists only in `FlatIndex`, so the binary case is an operation list with answers and no files.

## Determinism

The data is seeded and the generator runs in the scalar twin kernels (`-Dai.humem.tiervec.scalar=true`), whose order of summation is the same on every machine and is `SumOrder::Scalar` in Rust. So the files and the score bits do not depend on the CPU, and `conformance/generate.sh` gives the same bytes anywhere. CI writes the set again on every pull request that touches it, the Java library, or the generator, and fails on any difference except the line `javaCommit`. A change of the library that changes the bytes of a segment must come with the new files in the same pull request.

A vector is a pure function of a seed and an id, so that no library of any language is needed. Let `mix(z)` be the finalizer of splitmix64 applied to `z + 0x9E3779B97F4A7C15` (64-bit wrap-around: `z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9; z = (z ^ (z >> 27)) * 0x94D049BB133111EB; return z ^ (z >> 31)` after the addition). Start with `x = seed * 2^32 + id`; for each component `x = mix(x)` and the component is `((x >> 40) - 2^23) / 2^23`, a number in [-1, 1) that is exact in fp32. Queries use the same function with the `qseed` of the case and the number of the query as the id.

## case.tsv

One tab-separated line per entry. In this order:

| Key | Meaning |
|---|---|
| `conformance` | format version, 1 |
| `case`, `row` | the name, and the id of the capability in the parity table that the case is about |
| `kind` | `tier` (a `TieredIndex` directory) or `flat` (a `FlatIndex`, no files) |
| `dim`, `metric`, `sq8`, `tailQuant`, `flatQuant`, `mergeMaxSegmentRows` | the settings of the writer |
| `replay` | `none`, `exact` or `bound`: what a writer that replays the operations from scratch must give |
| `qseed`, `lanes` | the seed of the queries, and the float lanes of the JVM that wrote the answers (0: scalar) |
| `javaCommit` | the commit of the Java build that wrote the files (the commit before the one that adds them) |
| `segments`, `rows` | the segments of the directory at the open, and the live rows after the operations that follow the open |
| `op` | an operation before the last checkpoint, in order |
| `after` | an operation that is applied to the opened directory before the searches |
| `file` | name, size and SHA-256 of a file of `index/` (the files in the folder are exactly these) |
| `exact` | `k ef scanBelow filter queryIndex hits`: the answer of Java, `id:scoreBits` with the bits of the float in hex |
| `bound` | `k ef scanBelow filter queryIndex minRecall trueIds`: the exact top-k ids; a replay passes when its recall is at least `minRecall` |

Operations (`first`, `count`, `stride` and `seed` are whole numbers; the ids are `first + i * stride`):

| Operation | Effect |
|---|---|
| `add first count stride seed` | add the rows, vector from the seed and the id |
| `delete first count stride` | delete the ids |
| `apply first count stride seed \| first count stride` | one batch of adds, then deletes |
| `seal` | `sealNow()`, then wait until the tier is idle |
| `checkpoint` | write the directory |
| `reopen` | close and open the directory |
| `merge` | checkpoint, reopen with `maxSegmentRows = mergeMaxSegmentRows`, `mergeNow()` |

Filters: `none`; `eq:m:r` and `ne:m:r` (the id modulo `m`, floored, is or is not `r`); `set:a;b;c` (these ids, and the count is known).

## Three kinds of answer

Opening the golden files must give the recorded `exact` answers, ids and score bits.

A build that writes the files itself builds a graph ([GRAPH-BUILD.md](GRAPH-BUILD.md)). Where Java is deterministic, the graph is the graph of Java bit for bit, and the check is equality of bytes (phase 3, [#431](https://github.com/humemai/tiervec/issues/431)): the generator builds every case with one build thread (`Conformance.config` passes `buildThreads` 1), so the tier of the Rust build that runs the operation list of a case (`add`, `delete`, `apply`, `seal`; a `checkpoint` writes files and is left out) must give the recorded `exact` answers and write each segment as the file `seg-<n>.tvs` of the case, byte for byte. The test is `build_check` in `rust/tests/conformance.rs`; it runs for every case whose operations the Rust build can run and that has a `seal`. Since phase 4 ([#434](https://github.com/humemai/tiervec/issues/434)) a `checkpoint` and a `reopen` run too: the Rust build writes the directory, and `files_check` in the same test compares each file that Java writes for the case (the generation file with its tombstone and tail sections, segments) byte for byte where the graph is deterministic, and the recorded answers after the reopen. A case with a `merge` waits for phase 5 and keeps its own check.

A case with `replay bound` is, besides that, checked by recall against the exact top-k, for the replay of an operation list in which the build is not reproducible. A case with `replay exact` (a flat scan, which has no graph) is checked by the same bits.

### Graphs that no build reproduces

A build with several threads (`buildThreads` above 1, which Java uses from 256 rows on: `min(buildThreads, rows / 256 + 1)` threads) inserts the rows of ranges at the same time, and the links that a row finds depend on the schedule of the threads. Two runs of Java give two graphs. No other implementation can be required to equal one of them, and the golden files do not hold such a graph (the generator uses one thread). For such a build, and for a graph that the Rust build makes with its own order of inserts, the check is what a user sees: the recall of its answers against the exact top-k (the `bound` lines), the structure of the file (it passes every check of the reader of the other build, which checks every section and the CRC of each: `SealedGraph.load` for a file of Rust, `Segment::load` for a file of Java), and the same ids and score bits when both builds search the same file. The last one is the cross test of CI in both directions: `tests/seal_interop.rs` with `RustSealInterop.java` (Rust builds and writes 36 segment files of 700 rows, Java opens and searches them), and `tests/interop.rs` with `RustInterop.java` (Java writes, Rust reads). The Rust build uses `min(buildThreads, rows / 256 + 1)` threads as Java does (row `graph-build-parallel` of [RUST-PARITY.md](RUST-PARITY.md)); its check is `tests/graph_build_parallel.rs`: the recall of a build with four threads against that of one thread.

## Tolerance of the cross tests

A float score depends on the order of the additions, and the Rust build adds in the order of the Java kernels: the graph and the SQ8 codes in the order of `VKern`, the flat tier and the normalization of a stored vector in the order of `VKernels` (the rest of the elements of a vector is one masked step into the first accumulator, not one by one after the lane sum), and the scalar twins of `Kernels` without the Vector API. The two vector orders differ at 91 of the lengths from 1 to 140 at 8 lanes.

What is checked, in CI, on both architectures ([#437](https://github.com/humemai/tiervec/issues/437)): `KernelProbe` (Java) writes the score bits of every kernel at every length from 1 to 140, which covers every block boundary of 4, 8 and 16 lanes minus 1, exact and plus 1, and the Rust test `java_kernels_give_equal_bits_at_every_block_boundary` must give the same bits. It runs against the first calls of a JVM, against a JVM that called every kernel 300,000 times (C2), against C1 only, and against 4 lanes and the scalar twins. On an AVX2 host (8 lanes) every one of them is equal to the bit, so a block of lanes plus a remainder is not a cause of a difference, and cold and warm kernels give the same bits.

On aarch64 one kernel is not a fixed order: the SQ8 dot of a JVM with 4 lanes (`NKernels.dotF8N`) ends in `reduceLanes(ADD)`, which the interpreter, C1 and C2 do not add in the same order (the first CI probe, from the first calls of the JVM, differed at length 80). The Rust kernel has the order of C2 (pairs: (l0 + l1) + (l2 + l3)), so on arm64 only the probe of a C2-compiled JVM is exact for that one kernel, and the others compare it within 1e-6 relative. No other kernel uses `reduceLanes`.

The rule for the cross tests of whole directories:

| Metric | Scalar twins | Vector code (4, 8 or 16 lanes) |
| --- | --- | --- |
| L2, dot | same ids, same score bits | same ids, same score bits |
| cosine | same ids, same score bits | same ids; scores within 1e-6, relative to 1 plus the score; two ids that are that close may change places |

The cosine rule is a measured fact about Java, not a Rust choice. The same directory searched in 8 fresh JVMs with `-Xbatch` gave one answer 7 times and another once; `-Xcomp` gives a third; the interpreter, C1 only, and C2 with `-XX:-EnableVectorSupport` give the bits of the Rust build every time. The kernels alone do not show it (the probe is equal under every one of those flags), so it is a property of the C2 compilation of the Vector API calls in the search of a cosine index, and no order of additions in Rust can match a result that changes from run to run. A test that wants exact bits for cosine runs the JVM with `-Xint`, `-XX:TieredStopAtLevel=1` or `-Dai.humem.tiervec.scalar=true`.

## Who reads it

- `java/src/test/java/ai/humem/tiervec/ConformanceTest.java` checks the hashes, opens a copy of every directory, applies the `after` operations, compares every answer bit for bit, and replays the cases that have a replay from scratch. It runs in the scalar twin execution of Maven, in the fast shards of the main CI.
- `rust/tests/conformance.rs` does the same checks that Rust can do: it opens a copy with `TieredIndex`, applies the `add`, `delete` and `apply` operations of `after`, and compares every answer; then it replays the operation list (the build check above). It fails when a case that is not in `rust-expected-fail.tsv` fails, and when a case that is in it passes. It writes `rust/target/tmp/conformance-results.tsv`.
- `scripts/parity.py` reads that file and checks, or with `--write` rewrites, the counts and the states of the rows in [RUST-PARITY.md](RUST-PARITY.md). A row whose cases all pass is done, one with some passing is partial.

The workflow is `.github/workflows/conformance.yml`: the job `conformance (java)` writes the set again and compares it with the checked-in files, then runs `ConformanceTest`; the job `conformance (rust)` runs the Rust test and the parity check.

## Add a case

1. Add it to `cases()` in `java/src/test/java/ai/humem/tiervec/Conformance.java`, with the id of its row in the parity table.
2. Run `conformance/generate.sh` (a new case goes at the end of `cases()`: the query seed of a case is its place in the list, and a case inserted in the middle changes the answers of the cases after it) and `cd rust && cargo test --release --test conformance`.
3. If Rust fails it, add the name to `conformance/rust-expected-fail.tsv` (sorted). Run `uv run scripts/parity.py --write` and commit the page.

When the Rust build learns a capability, the cases that wait on it start to pass, the test fails with "passes now", and the fix is the same: remove the names from the list and run the script.
