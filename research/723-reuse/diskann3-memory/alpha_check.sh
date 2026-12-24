#!/usr/bin/env bash
# Why the graph uses alpha 1.2 with full lists: build and churn quality at 1,500 real rows (cosine) under four settings. Untimed.
#   POOL=<wikipedia_base_prefix1M.bin> BIN=<release binary> WORK=<scratch dir> bash alpha_check.sh > results/alpha-check.txt
set -euo pipefail
: "${POOL:?}" "${BIN:?}" "${WORK:?}"
for s in "1.2 0" "1.44 0" "2.0 0" "1.2 1"; do
  read -r alpha saturate <<<"$s"
  echo "== alpha $alpha, saturate_after_prune $saturate"
  DKM_ALPHA=$alpha DKM_SATURATE=$saturate "$BIN" test --metric cos --pool "$POOL" --work "$WORK" --n 1500 --kills 0 2>/dev/null |
    grep -E '^NOTE|after the build:|after the churn:|^SUMMARY' || true # a failing setting is what this shows
done
