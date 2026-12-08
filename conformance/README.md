# Conformance set

Golden index directories that the Java build wrote from seeded operation lists, with the answers that Java gave. Java and Rust read them in CI. The format, the cases and how to add one are in [docs/CONFORMANCE.md](../docs/CONFORMANCE.md).

- `cases/<name>/index/` the files of the directory (segments, manifest, tombstones, tail), as the library wrote them
- `cases/<name>/case.tsv` the operations, the hashes of the files and the answers
- `rust-expected-fail.tsv` the cases that the Rust build does not pass yet
- `generate.sh` writes the cases again; CI checks that the bytes are the same
