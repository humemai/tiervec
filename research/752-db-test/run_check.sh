#!/usr/bin/env bash
# Builds the tiervec adapter of the bake-off and this harness, then fmt, clippy, and the tests (the kill tests included).
# Optional: BK_FAISS and BK_DISKANN3, paths of built adapters, add those engines to the kill test. BK_QDRANT, the built Qdrant adapter, runs
# qdrant-own's kill test, which otherwise returns at once and counts as passed.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/target}"
# from the adapter's own folder: that is where cargo finds the CPU level
(cd "$here/../752-core-bakeoff/adapters/tiervec" && cargo build --release --locked --target-dir "$CARGO_TARGET_DIR/adapter")
export BK_TIERVEC="$CARGO_TARGET_DIR/adapter/release/libbk_tiervec.so"
cd "$here"
cargo fmt --check
cargo clippy --release --all-targets --locked -- -D warnings
cargo test --release --locked
uv run --no-project python -m unittest -q test_summary
