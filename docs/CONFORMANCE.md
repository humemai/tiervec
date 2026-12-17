# Conformance set

The conformance set is a folder of golden index directories with the answers that were recorded for a fixed list of searches ([RUST-PARITY.md](RUST-PARITY.md), phase 1, [#418](https://github.com/humemai/tiervec/issues/418)). The Java implementation, which was removed on 2026-12-17 (its last state is the branch `java-final`), wrote the directories from fixed operation lists. The files are now frozen test data: nothing in the repository writes them again. The Rust test reads them in CI, and it also replays the operation lists and compares what it writes with the recorded files. A case that the Rust build cannot pass yet is marked, with the row of the parity table that it waits on, so the table is a test result and not a list that someone keeps by hand.

## What is in it

```
conformance/
  cases/<name>/index/    the files of the directory, as the library wrote them
  cases/<name>/case.tsv  operations, hashes, answers
  rust-expected-fail.tsv the cases that Rust does not pass yet
```

The files are kept in git and not in LFS: they are a few MB in all (CI fails above 4 MB), and the largest directory is a few hundred KB. Each case has tens to hundreds of rows of 3 to 37 dimensions. The cases cover fp32 and SQ8 segments, the three metrics, deletes and replaced ids (hidden rows), a segment whose rows are all hidden, several segments, the result of a merge, an empty directory, a persisted tail (fp32 and SQ8), filters (an allowed set, a modulus, scan-first, walk-first), writes after a reopen (`add`, `delete`, replace, `apply`), operation lists that a writer must replay (flat tail, seal, merge, checkpoint and reopen), and the flat index with fp32 and with binary codes. The table of cases per row of the parity table is at the end of [RUST-PARITY.md](RUST-PARITY.md#conformance-cases).

The binary case of the flat index is an operation list with answers and no files: binary codes have no persisted form.

## Determinism

The data is seeded, and the answers were recorded with the scalar order of summation, which is the same on every machine (`SumOrder::Scalar` in `rust/src/kernel.rs`). So the files and the score bits do not depend on the CPU. A change of the library that changes the bytes of a segment makes `build_check` fail until the golden files are replaced on purpose, in the same pull request.

A vector is a pure function of a seed and an id, so that no library of any language is needed. Let `mix(z)` be the finalizer of splitmix64 applied to `z + 0x9E3779B97F4A7C15` (64-bit wrap-around: `z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9; z = (z ^ (z >> 27)) * 0x94D049BB133111EB; return z ^ (z >> 31)` after the addition). Start with `x = seed * 2^32 + id`; for each component `x = mix(x)` and the component is `((x >> 40) - 2^23) / 2^23`, a number in [-1, 1) that is exact in fp32. Queries use the same function with the `qseed` of the case and the number of the query as the id.

## case.tsv

One tab-separated line per entry. In this order:

| Key | Meaning |
|---|---|
| `conformance` | format version, 1 |
| `case`, `row` | the name, and the id of the capability in the parity table that the case is about |
| `kind` | `tier` (a `TieredIndex` directory) or `flat` (a flat index, no files) |
| `dim`, `metric`, `sq8`, `tailQuant`, `flatQuant`, `mergeMaxSegmentRows` | the settings of the writer |
| `replay` | `none`, `exact` or `bound`: what a writer that replays the operations from scratch must give |
| `qseed`, `lanes` | the seed of the queries, and the float lanes of the machine that wrote the answers (0: scalar) |
| `javaCommit` | the commit of the Java build that wrote the files |
| `segments`, `rows` | the segments of the directory at the open, and the live rows after the operations that follow the open |
| `op` | an operation before the last checkpoint, in order |
| `after` | an operation that is applied to the opened directory before the searches |
| `file` | name, size and SHA-256 of a file of `index/` (the files in the folder are exactly these) |
| `exact` | `k ef scanBelow filter queryIndex hits`: the recorded answer, `id:scoreBits` with the bits of the float in hex |
| `bound` | `k ef scanBelow filter queryIndex minRecall trueIds`: the exact top-k ids; a replay passes when its recall is at least `minRecall` |

Operations (`first`, `count`, `stride` and `seed` are whole numbers; the ids are `first + i * stride`):

| Operation | Effect |
|---|---|
| `add first count stride seed` | add the rows, vector from the seed and the id |
| `delete first count stride` | delete the ids |
| `apply first count stride seed \| first count stride` | one batch of adds, then deletes |
| `seal` | `seal_now`, then wait until the tier is idle |
| `checkpoint` | write the directory |
| `reopen` | close and open the directory |
| `merge` | checkpoint, reopen with `maxSegmentRows = mergeMaxSegmentRows`, `merge_now` |

Filters: `none`; `eq:m:r` and `ne:m:r` (the id modulo `m`, floored, is or is not `r`); `set:a;b;c` (these ids, and the count is known).

## Three kinds of answer

Opening the golden files must give the recorded `exact` answers, ids and score bits (`read_check` in `rust/tests/conformance.rs`).

A build that writes the files itself builds a graph ([GRAPH-BUILD.md](GRAPH-BUILD.md)). Every case was written with one build thread, so its graph is deterministic, and the check is equality of bytes (phase 3, [#431](https://github.com/humemai/tiervec/issues/431)): the tier that runs the operation list of a case (`add`, `delete`, `apply`, `seal`; a `checkpoint` writes files and is left out) must give the recorded `exact` answers and write each segment as the file `seg-<n>.tvs` of the case, byte for byte. The test is `build_check` in `rust/tests/conformance.rs`; it runs for every case whose operations the Rust build can run and that has a `seal`. Since phase 4 ([#434](https://github.com/humemai/tiervec/issues/434)) a `checkpoint` and a `reopen` run too: the Rust build writes the directory, and `files_check` compares each recorded file (the generation file with its tombstone and tail sections, the segments) byte for byte, and the recorded answers after the reopen. A case with a `merge` has its own check.

A case with `replay bound` is, besides that, checked by recall against the exact top-k, for the replay of an operation list in which the build is not reproducible. A case with `replay exact` (a flat scan, which has no graph) is checked by the same bits.

### Graphs that are not reproducible

A build with several threads inserts the rows of ranges at the same time, and the links that a row finds depend on the schedule of the threads, so two runs give two graphs. The golden files do not hold such a graph. For a build with several threads, the check is what a user sees: the recall of its answers against the exact top-k (the `bound` lines), and the structure of the file (it passes every check of the reader, which checks every section and the CRC of each: `Segment::load`). The Rust build uses `min(buildThreads, rows / 256 + 1)` threads (row `graph-build-parallel` of [RUST-PARITY.md](RUST-PARITY.md)); its check is `tests/graph_build_parallel.rs`: the recall of a build with four threads against that of one thread.

## The order of summation

A float score depends on the order of the additions, so the recorded score bits are tied to a `SumOrder` (`rust/src/kernel.rs`): `Scalar`, `Lanes4`, `Lanes8` and `Lanes16`, the orders of the kernels that wrote the answers. The golden answers were recorded with the scalar order, and the test reads the directories with it, so the same bits come out on every CPU. Scores of a vector order can differ from the scalar order in the last bits for cosine, so a comparison across orders for cosine is by ids and a small relative tolerance, and for L2 and dot it is by ids and score bits.

## Who reads it

- `rust/tests/conformance.rs` opens a copy of every directory with `TieredIndex`, checks the hashes, applies the `add`, `delete` and `apply` operations of `after`, and compares every answer; then it replays the operation list (the build check above). It fails when a case that is not in `rust-expected-fail.tsv` fails, and when a case that is in it passes. It writes the outcome of every case to `target/conformance-results.tsv`, or to the path in `TIERVEC_CONFORMANCE_RESULTS`.
- `scripts/parity.py` reads that file and checks, or with `--write` rewrites, the counts and the states of the rows in [RUST-PARITY.md](RUST-PARITY.md). A row whose cases all pass is done, one with some passing is partial.

The workflow is `.github/workflows/conformance.yml`: the job `conformance (rust)` runs the Rust test and the parity check, and checks that `conformance/` stays small.

## Change a case

The golden directories cannot be written again from this repository. A new case needs a writer for the golden files, which is not in the tree, so a case is added by checking out `java-final`, writing it there, and copying the folder in. When the Rust build learns a capability, the cases that wait on it start to pass, the test fails with "passes now", and the fix is to remove the names from `conformance/rust-expected-fail.tsv` and run `uv run scripts/parity.py --write`.
