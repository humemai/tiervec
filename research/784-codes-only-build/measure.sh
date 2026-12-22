#!/usr/bin/env bash
# The measurements of issue #784, on the laptop. Run from the worktree root.
#   measure.sh recall             recall of sq8Only graphs built on fp32 and on the codes (the test `measure779` of #779)
#   measure.sh memory NAME BIN    peak memory of the builds with the example `build_mem` at BIN, written to raw/memory-NAME.jsonl
set -euo pipefail
V=$HOME/build-scratch/mmdb-data/vectors
R=$PWD/research/784-codes-only-build
export PATH=$HOME/.cargo/bin:$PATH CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HOME/build-scratch/target-tv-codes-build}

recall() {
  SQ8MEAN_SET=$1 SQ8MEAN_BASE=$2 SQ8MEAN_QUERY=$3 SQ8MEAN_OUT=$R/raw/graph-$1.tsv \
    bash "$HOME/build-scratch/bin/cargo-slot.sh" \
    cargo test --release --locked --manifest-path rust/Cargo.toml --lib measure779 -- --ignored --nocapture
}

case $1 in
  recall)
    recall wiki-cohere-768 "$V/wiki-cohere-768/wikipedia_base_prefix1M.bin" "$V/wiki-cohere-768/wikipedia_query.bin"
    recall caselaw-1536 "$V/caselaw-1536/caselaw_base_prefix1M.bin" "$V/caselaw-1536/caselaw_query_embeddings.bin"
    ;;
  memory)
    out=$R/raw/memory-$2.jsonl
    : >"$out"
    for codes in sq8only sq8only-centered; do
      for mode in rebuild insert; do
        nice "$3" "$V/wiki-cohere-768/wikipedia_base_prefix1M.bin" "$V/wiki-cohere-768/wikipedia_query.bin" \
          "$codes" "$mode" 100000 1 >>"$out"
      done
    done
    ;;
  *) echo "usage: measure.sh recall | memory NAME BIN" >&2; exit 2 ;;
esac
