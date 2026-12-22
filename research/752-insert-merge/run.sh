#!/usr/bin/env bash
# Runs the arms of rust/examples/insert_merge.rs one after another, each in its own capped scope.
# Usage: BIN=<example binary> POOL=<wikipedia_base_prefix1M.bin> QUERIES=<wikipedia_query.bin> OUT=<dir> WORK=<dir> run.sh
set -euo pipefail
failed=0
: "${BIN:?}" "${POOL:?}" "${QUERIES:?}" "${OUT:?}" "${WORK:?}"
MERGES=${MERGES:-12}
mkdir -p "$OUT" "$WORK"
one() { # codes mode seed limit label
  local name="$1-$5-s$3"
  while awk '{exit !($1 > 10)}' /proc/loadavg; do sleep 60; done
  rm -f "$OUT/$name.jsonl" # a failed start must not leave the rows of an older run
  echo "start $name $(date -Is) load $(cut -d' ' -f1-3 /proc/loadavg)"
  if systemd-run --user --scope -q -p MemoryMax=6G nice -n 10 "$BIN" "$POOL" "$QUERIES" "$1" "$2" "$3" "$MERGES" "$4" \
    "$WORK/$name.db" "$OUT/$name.jsonl" >"$OUT/$name.log" 2>&1; then
    echo "done $name $(date -Is)"
  else
    echo "FAILED $name (see $OUT/$name.log)"
    failed=1
  fi
  rm -f "$WORK/$name.db" "$WORK/$name.db-wal" "$WORK/$name.db-shm"
}
for seed in 1 2 3; do
  for codes in sq8 rabitq4; do
    one "$codes" rebuild "$seed" inf rebuild
    one "$codes" insert "$seed" inf insert
  done
done
# the rebuild limit at work: insert merges until the churn would pass half of the rows
for codes in sq8 rabitq4; do one "$codes" insert 1 0.5 limit0.5; done
[ "$failed" = 0 ] || { echo "NOT COMPLETE"; exit 1; }
echo ALL DONE
