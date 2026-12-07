#!/usr/bin/env bash
# Run the flat tests one JVM at a time, each under a timeout. Usage: test.sh [all|correctness|concurrency [seconds] [quant]|micro [dims] [ns]]
# Self-contained (absolute JDK 25, --add-modules jdk.incubator.vector, -Xmx2g). Run by the MEASURE queue line ownvec-flat-test.
# "all" (the default): correctness (vector kernels), concurrency NONE 60 s (rule F2), concurrency SQ8 20 s, concurrency BINARY 20 s,
# correctness again with the scalar twin kernels (-Dhumemai.vec.scalar=true), micro report (vector), micro report (scalar twin, 10k only).
# Exit status 1 when any step failed; every step still runs.
set -uo pipefail
JDK="~/build-scratch/exact-scan-micro-20261106/jdk25"
OUT="~/build-scratch/own-vector-20261107/flat/classes"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LOGS="$(cd "$HERE/../.." && pwd)/logs"
J=("$JDK/bin/java" --add-modules jdk.incubator.vector -Xmx2g -cp "$OUT")
JX=() # extra JVM options for the next step

step() { # step <timeout-seconds> <class> [args...]
  local t="$1" cls="$2"
  shift 2
  echo "=== $cls $* ${JX[*]:-} ($(date -u +%FT%TZ)) ==="
  timeout "$t" "${J[@]}" ${JX[@]+"${JX[@]}"} "$cls" "$@"
  local rc=$?
  echo "=== exit $rc ==="
  return $rc
}

what="${1:-all}"
shift || true
rc=0
case "$what" in
  correctness) step 300 com.humemai.vec.FlatCorrectnessTest || rc=1 ;;
  concurrency) step 400 com.humemai.vec.FlatConcurrencyTest "${1:-60}" "${2:-NONE}" || rc=1 ;;
  micro) step 1200 com.humemai.vec.FlatMicro "$@" || rc=1 ;;
  all)
    step 300 com.humemai.vec.FlatCorrectnessTest || rc=1
    step 300 com.humemai.vec.FlatConcurrencyTest 60 NONE || rc=1
    step 200 com.humemai.vec.FlatConcurrencyTest 20 SQ8 || rc=1
    step 200 com.humemai.vec.FlatConcurrencyTest 20 BINARY || rc=1
    JX=(-Dhumemai.vec.scalar=true)
    step 300 com.humemai.vec.FlatCorrectnessTest || rc=1
    JX=()
    echo "=== FlatMicro vector: rows go to logs/flat-micro-queue.jsonl ($(date -u +%FT%TZ)) ==="
    timeout 1200 "${J[@]}" com.humemai.vec.FlatMicro > "$LOGS/flat-micro-queue.jsonl" 2> "$LOGS/flat-micro-queue.err" || rc=1
    echo "=== FlatMicro scalar twin: rows go to logs/flat-micro-scalar.jsonl ($(date -u +%FT%TZ)) ==="
    timeout 600 "${J[@]}" -Dhumemai.vec.scalar=true com.humemai.vec.FlatMicro 128,768 10000 > "$LOGS/flat-micro-scalar.jsonl" 2> "$LOGS/flat-micro-scalar.err" || rc=1
    echo "=== micro rows (vector) ==="
    cat "$LOGS/flat-micro-queue.jsonl"
    echo "=== micro rows (scalar twin) ==="
    cat "$LOGS/flat-micro-scalar.jsonl"
    ;;
  *) echo "unknown test $what" >&2; rc=2 ;;
esac
exit $rc
