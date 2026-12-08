# Conformance set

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

## Two kinds of answer

Opening the golden files must give the recorded `exact` answers, ids and score bits. A build that writes the files itself builds its own graph, and a graph need not equal the graph of Java bit for bit ([the design](RUST-WRITE-PATH-DESIGN.md#seal-merge-and-compaction-threads)). So a case with `replay bound` is checked by recall against the exact top-k, and a case with `replay exact` (a flat scan, which has no graph) by the same bits.

## Who reads it

- `java/src/test/java/ai/humem/tiervec/ConformanceTest.java` checks the hashes, opens a copy of every directory, applies the `after` operations, compares every answer bit for bit, and replays the cases that have a replay from scratch. It runs in the scalar twin execution of Maven, in the fast shards of the main CI.
- `rust/tests/conformance.rs` does the same checks that Rust can do: it opens a copy with `TieredIndex`, applies the `add`, `delete` and `apply` operations of `after`, and compares every answer. It fails when a case that is not in `rust-expected-fail.tsv` fails, and when a case that is in it passes. It writes `rust/target/tmp/conformance-results.tsv`.
- `scripts/parity.py` reads that file and checks, or with `--write` rewrites, the counts and the states of the rows in [RUST-PARITY.md](RUST-PARITY.md). A row whose cases all pass is done, one with some passing is partial.

The workflow is `.github/workflows/conformance.yml`: the job `conformance (java)` writes the set again and compares it with the checked-in files, then runs `ConformanceTest`; the job `conformance (rust)` runs the Rust test and the parity check.

## Add a case

1. Add it to `cases()` in `java/src/test/java/ai/humem/tiervec/Conformance.java`, with the id of its row in the parity table.
2. Run `conformance/generate.sh` and `cd rust && cargo test --release --test conformance`.
3. If Rust fails it, add the name to `conformance/rust-expected-fail.tsv` (sorted). Run `uv run scripts/parity.py --write` and commit the page.

When the Rust build learns a capability, the cases that wait on it start to pass, the test fails with "passes now", and the fix is the same: remove the names from the list and run the script.
