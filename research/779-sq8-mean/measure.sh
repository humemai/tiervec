#!/usr/bin/env bash
# The graph-level runs of issue #779, one set after the other. Run from the worktree root.
set -euo pipefail
V=$HOME/build-scratch/mmdb-data/vectors
R=$PWD/research/779-sq8-mean
export PATH=$HOME/.cargo/bin:$PATH CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HOME/build-scratch/target-tv-sq8mean}
run() {
  SQ8MEAN_SET=$1 SQ8MEAN_BASE=$2 SQ8MEAN_QUERY=$3 SQ8MEAN_OUT=$R/raw/graph-$1.tsv \
    cargo test --release --manifest-path rust/Cargo.toml --lib measure779 -- --ignored --nocapture
}
run wiki-cohere-768 "$V/wiki-cohere-768/wikipedia_base_prefix1M.bin" "$V/wiki-cohere-768/wikipedia_query.bin"
run caselaw-1536 "$V/caselaw-1536/caselaw_base_prefix1M.bin" "$V/caselaw-1536/caselaw_query_embeddings.bin"
