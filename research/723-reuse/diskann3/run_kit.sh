#!/usr/bin/env bash
# The update test of tiervec#723 as one script, for the laptop or a Tower kit. Builds nothing: BIN is the release binary of this crate.
#   POOL=<wikipedia_base_prefix1M.bin> QUERIES=<wikipedia_query.bin> WORK=<empty scratch dir> OUT=<results.jsonl> BIN=<binary> \
#   [N=100000 OPS=60000 RATE=200 REPS=1 MIXES="read write" METRIC=cos ARMS="..." WRAP="nice -n 10"] bash run_kit.sh
# Arm names: dk (DiskANN3, vectors read from the host table), dk2 (DiskANN3 with its own vector table, a second copy on disk),
# tv (tiervec SQLite adapter, maintain inline after each commit), tvt (the same, maintain on its own thread and connection),
# vec1 (SQLite vec1 IVF, nprobe chosen for recall 0.95 at load), vec1:P (nprobe fixed to P), vec1x (vec1 untrained: exact scan),
# scan (plain exact scan of the host table). All on the same on-disk SQLite database settings.
# The order of the arms is rotated per repetition. METRIC is cos (default) or l2; the files of l2 live under $WORK/l2.
set -euo pipefail
: "${POOL:?}" "${QUERIES:?}" "${WORK:?}" "${OUT:?}" "${BIN:?}"
N=${N:-100000}; OPS=${OPS:-60000}; RATE=${RATE:-200}; REPS=${REPS:-1}; METRIC=${METRIC:-cos}
MIXES=${MIXES:-"read write"}; WRAP=${WRAP:-}
ARMS=${ARMS:-"dk dk2 tv tvt vec1 vec1:64 vec1:128 vec1x scan"}
case "$METRIC" in cos) W="$WORK";; l2) W="$WORK/l2";; *) echo "METRIC is cos or l2" >&2; exit 2;; esac
mkdir -p "$W/tpl"
for m in $MIXES; do
  t="$W/truth-$m-$N-$OPS.bin"
  [ -s "$t" ] || $WRAP "$BIN" gen --metric "$METRIC" --pool "$POOL" --queries "$QUERIES" --n "$N" --ops "$OPS" --mix "$m" --seed 1 --out "$t"
done
for a in $ARMS; do
  case "$a" in dk|dk2)
    [ -s "$W/tpl/$a-$N.base.db" ] || $WRAP "$BIN" stream --metric "$METRIC" --arm "$a" --n "$N" --ops 10 --mix write --rate 0 --build-only 1 \
      --pool "$POOL" --queries "$QUERIES" --work "$W" --template "$W/tpl" --out "$OUT.build";; esac
done
read -r -a list <<< "$ARMS"
for rep in $(seq 1 "$REPS"); do
  for m in $MIXES; do
    for i in "${!list[@]}"; do
      a=${list[$(( (i + rep - 1) % ${#list[@]} ))]}
      arm=${a%%:*}; fix=""; [ "$a" != "$arm" ] && fix="--fix ${a##*:}"
      # shellcheck disable=SC2086
      $WRAP "$BIN" stream --metric "$METRIC" --arm "$arm" $fix --n "$N" --ops "$OPS" --mix "$m" --rate "$RATE" --rep "$rep" --pool "$POOL" \
        --queries "$QUERIES" --truth "$W/truth-$m-$N-$OPS.bin" --work "$W" --template "$W/tpl" --out "$OUT"
    done
  done
done
