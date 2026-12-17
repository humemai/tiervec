# Conformance set

Golden index directories that the removed Java build wrote from seeded operation lists (last state: branch `java-final`), with the answers that it gave. The Rust test reads them in CI; they are frozen test data. The format, the cases and how to add one are in [docs/CONFORMANCE.md](../docs/CONFORMANCE.md).

- `cases/<name>/index/` the files of the directory (segments, manifest, tombstones, tail), as the library wrote them
- `cases/<name>/case.tsv` the operations, the hashes of the files and the answers
- `rust-expected-fail.tsv` the cases that the Rust build does not pass yet
