#!/usr/bin/env bash
# The size at which an exact scan stops meeting the 100 ms search p99 limit: the static sweep (300 searches, no writes) of the
# `scan` and `vec1x` arms at growing sizes. Same environment variables as run_kit.sh; SIZES="10000 25000 50000 100000 200000".
set -euo pipefail
: "${POOL:?}" "${QUERIES:?}" "${WORK:?}" "${OUT:?}" "${BIN:?}"
SIZES=${SIZES:-"10000 25000 50000 100000 200000"}; WRAP=${WRAP:-}
mkdir -p "$WORK/sw"
for n in $SIZES; do
  t="$WORK/sw/truth-$n.bin"
  [ -s "$t" ] || $WRAP "$BIN" gen --pool "$POOL" --queries "$QUERIES" --n "$n" --ops 10 --mix write --seed 1 --out "$t"
  for arm in scan vec1x; do
    $WRAP "$BIN" stream --arm "$arm" --n "$n" --ops 10 --mix write --rate 0 --no-ckpt 1 --pool "$POOL" --queries "$QUERIES" \
      --truth "$t" --work "$WORK/sw" --out "$OUT"
  done
done
