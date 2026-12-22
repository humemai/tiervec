#!/usr/bin/env bash
# The smallest end-to-end check of the driver: the stream of #723 at 100,000 vectors for a short run (20,000 operations, 100 s), for each adapter
# and both mixes. The numbers prove that the program works, not that a candidate is fast: run it where nothing else runs before you read them.
#   POOL=<wikipedia_base_prefix1M.bin> QUERIES=<wikipedia_query.bin> WORK=<scratch dir> OUT=<results.jsonl> DRIVER=<bakeoff binary> \
#   ADAPTERS="path/libbk_a.so path/libbk_b.so" [N=100000 OPS=20000 MIXES="write read" METRIC=cos THREADS=3 CPUS=0-3 WRAP="nice -n 10"] bash run_check.sh
set -euo pipefail
: "${POOL:?}" "${QUERIES:?}" "${WORK:?}" "${OUT:?}" "${DRIVER:?}" "${ADAPTERS:?}"
N=${N:-100000}; OPS=${OPS:-20000}; MIXES=${MIXES:-"write read"}; METRIC=${METRIC:-cos}; THREADS=${THREADS:-3}; WRAP=${WRAP:-}
CPUS_ARGS=(); [ -z "${CPUS:-}" ] || CPUS_ARGS=(--cpus "$CPUS")
mkdir -p "$WORK"
for m in $MIXES; do
  t="$WORK/truth-$METRIC-$m-$N-$OPS.bin"
  [ -s "$t" ] || $WRAP "$DRIVER" gen --pool "$POOL" --queries "$QUERIES" --n "$N" --ops "$OPS" --mix "$m" --metric "$METRIC" --seed 1 --out "$t"
done
for a in $ADAPTERS; do
  for m in $MIXES; do
    $WRAP "$DRIVER" run --adapter "$a" --pool "$POOL" --queries "$QUERIES" --truth "$WORK/truth-$METRIC-$m-$N-$OPS.bin" --n "$N" --ops "$OPS" \
      --mix "$m" --metric "$METRIC" --threads "$THREADS" "${CPUS_ARGS[@]}" --work "$WORK/scratch" --out "$OUT"
  done
done
