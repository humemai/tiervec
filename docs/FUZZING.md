# Fuzzing

The Rust build reads bytes that it did not write in this process: a segment file after a crash, a file from another version, a settings text from a host. The tests refuse the damaged files that we thought of. The fuzz targets in `rust/fuzz` look for the ones we did not (issue #670).

## Targets

| Target | What it feeds | Entry points |
| --- | --- | --- |
| `segment_load` | the bytes of a segment file, and of a flat-index file | `SegmentInfo::inspect`, `Segment::load`, a search of what loaded, `FlatIndex::load` |
| `config_map` | a settings text, lines `key=value` | `Config::from_map`, `Config::from_stored_map`, `validate`, `fingerprint`, `to_map` read back |
| `manifest_open` | a directory with one generation file (manifest, tombstones, tail rows) and one segment file | `TieredIndex::open`, a search of what opened |
| `c_interface` | a program of calls with wrong lengths, codes, null pointers and settings text | the `tv_flat_*`, `tv_ivf_*` and `tv_tier_*` functions of `rust/c`, including save, load, checkpoint and open |

A target fails on a panic, an out-of-bounds access, an abort, a memory use over 2 GB, or (for `config_map`) a parsed configuration that does not read back. A `TV_ERR_PANIC` code at the C boundary fails `c_interface`: a panic is caught there, but it is still a bug.

The sections that the RaBitQ work adds to the segment file (issue #664) are read by `Segment::load`, so `segment_load` covers them once they are merged; the seed corpus has no RaBitQ segment before then. Regenerate the seeds after the merge (below).

## Layout

`rust/fuzz` is its own Cargo workspace and is not a member of `rust/Cargo.toml` (`exclude`), so stable builds and `cargo test --locked` never see it. It needs a nightly compiler and `cargo-fuzz`. Both are pinned: the nightly is the one of the Miri job (`NIGHTLY` in `.github/workflows/rust.yml`), and `cargo-fuzz` is `CARGO_FUZZ` there.

```bash
rustup toolchain install nightly-2026-12-01 --profile minimal --component rust-src
cargo install cargo-fuzz --version 0.13.2 --locked
```

The seed corpus is `rust/fuzz/corpus/<target>/`: segments of several layouts (default, SQ8, fp16, codes only), generation files, flat-index files, settings texts, and a few C programs, written through the public API. Rewrite it after a format change:

```bash
cd rust
cargo +nightly-2026-12-01 run --manifest-path fuzz/Cargo.toml --bin seeds
```

## Short run (CI)

The job `fuzz` of `rust.yml` runs each target for 60 seconds from the seeds. Locally:

```bash
cd rust
cargo +nightly-2026-12-01 fuzz run --fuzz-dir fuzz segment_load fuzz/corpus/segment_load -- -max_total_time=60 -rss_limit_mb=2048
```

## Long runs (one-hour chunks)

Long runs are untimed filler for an idle host. Each chunk keeps its own working corpus outside the repository, so new inputs add up from chunk to chunk and the committed seeds stay small. This is the command of one chunk; run one per target:

```bash
cd rust
T=segment_load            # segment_load, config_map, manifest_open or c_interface
W=$HOME/fuzz-work         # the working corpus and the crashes; not in the repository
mkdir -p "$W/corpus/$T" "$W/artifacts/$T"
nice -n 10 cargo +nightly-2026-12-01 fuzz run --fuzz-dir fuzz "$T" "$W/corpus/$T" "fuzz/corpus/$T" \
  -- -max_total_time=3600 -rss_limit_mb=2048 -artifact_prefix="$W/artifacts/$T/"
```

The first directory is the one that grows; the second is read-only seed input. The exit code is 0 when the hour ends without a crash. A crash writes `crash-<hash>` into `$W/artifacts/$T/` and stops the chunk; the next chunk starts from the grown corpus. Use `-workers=N -jobs=N` only when the host has the cores to spare, and a memory cap (a systemd scope with `MemoryMax`) on a shared machine.

## A crash

1. Minimize it: `cargo +nightly-2026-12-01 fuzz tmin --fuzz-dir fuzz <target> <crash file>`.
2. Save the minimized file as `rust/tests/fuzz_regressions/<target>/<short-name>` (for `segment_load`, `config_map` and `manifest_open`; `rust/tests/fuzz_regressions.rs` replays every file there with the steps of the target). A crash of `c_interface` gets a test of its own in `rust/c/tests`.
3. Confirm that the test fails, fix the cause, and merge the test with the fix. The test comes first in the history of the pull request.
