#!/usr/bin/env bash
# The smallest end-to-end check of the driver: the write stream at 100,000 vectors for a short run (20,000 operations, 100 s), for each adapter
# and both mixes. The numbers prove that the program works, not that a candidate is fast: run it where nothing else runs before you read them.
#   POOL=<wikipedia_base_prefix1M.bin> QUERIES=<wikipedia_query.bin> WORK=<scratch dir> OUT=<results.jsonl> DRIVER=<streaming-bench binary> \
#   ADAPTERS="path/libbk_a.so path/libbk_b.so" [N=100000 OPS=20000 MIXES="write read" METRIC=cos THREADS=3 CPUS=0-3 WRAP="nice -n 10"] bash run_check.sh
# The aging workload is its own, smaller check (10,000 rows, 40,000 operations at 300 per second, a 6,000-operation wait after the burst):
#   MIXES=aging [AGING_N=10000 AGING_OPS=40000 AGING_SETTLE_OPS=6000] ... bash run_check.sh
# It first makes the derived pool file of that stream (`streaming-bench aging-pool`), then `gen` and `run` as for the other mixes. The full workload
# (100,000 rows, 810,000 operations, an 18,000-operation wait) is the same command with AGING_N, AGING_OPS and AGING_SETTLE_OPS set.
set -euo pipefail
: "${POOL:?}" "${QUERIES:?}" "${WORK:?}" "${OUT:?}" "${DRIVER:?}" "${ADAPTERS:?}"
N=${N:-100000}; OPS=${OPS:-20000}; MIXES=${MIXES:-"write read"}; METRIC=${METRIC:-cos}; THREADS=${THREADS:-3}; WRAP=${WRAP:-}
AGING_N=${AGING_N:-10000}; AGING_OPS=${AGING_OPS:-40000}; AGING_SETTLE_OPS=${AGING_SETTLE_OPS:-6000}
CPUS_ARGS=(); [ -z "${CPUS:-}" ] || CPUS_ARGS=(--cpus "$CPUS")
mkdir -p "$WORK"
# the truth file is named by what it was made from (pool, queries, size and date of both), and is moved into place when `gen` has finished
key="$(stat -c '%n %s %Y' "$POOL" "$QUERIES" | cksum | cut -d' ' -f1)"
# per mix: the rows loaded, the operations, the pool file the stream reads, and the extra arguments of `gen`
size_of() { if [ "$1" = aging ]; then echo "$AGING_N $AGING_OPS"; else echo "$N $OPS"; fi; }
truth() {
  read -r n ops <<<"$(size_of "$1")"
  if [ "$1" = aging ]; then echo "$WORK/truth2-$METRIC-aging-$n-$ops-s$AGING_SETTLE_OPS-$key.bin"; else echo "$WORK/truth2-$METRIC-$1-$n-$ops-$key.bin"; fi
}
pool_of() {
  if [ "$1" != aging ]; then echo "$POOL"; return; fi
  echo "$WORK/aging-pool-$AGING_N-$AGING_OPS-$key.bin"
}
for m in $MIXES; do
  read -r n ops <<<"$(size_of "$m")"
  extra=()
  if [ "$m" = aging ]; then
    p="$(pool_of aging)"
    if [ ! -s "$p" ]; then
      $WRAP "$DRIVER" aging-pool --pool "$POOL" --out "$p" --n "$n" --ops "$ops" --seed 1 --settle-ops "$AGING_SETTLE_OPS"
    fi
    extra=(--settle-ops "$AGING_SETTLE_OPS")
  fi
  t="$(truth "$m")"
  if [ ! -s "$t" ]; then
    $WRAP "$DRIVER" gen --pool "$(pool_of "$m")" --queries "$QUERIES" --n "$n" --ops "$ops" --mix "$m" --metric "$METRIC" --seed 1 --min-dead-share 0 "${extra[@]}" --out "$t.tmp.$$"
    mv "$t.tmp.$$.tune" "$t.tune"
    mv "$t.tmp.$$" "$t"
  fi
done
for a in $ADAPTERS; do
  for m in $MIXES; do
    read -r n ops <<<"$(size_of "$m")"
    $WRAP "$DRIVER" run --adapter "$a" --pool "$(pool_of "$m")" --queries "$QUERIES" --truth "$(truth "$m")" --n "$n" --ops "$ops" \
      --mix "$m" --metric "$METRIC" --threads "$THREADS" --min-dead-share 0 "${CPUS_ARGS[@]}" --work "$WORK/scratch" --out "$OUT"
  done
done
