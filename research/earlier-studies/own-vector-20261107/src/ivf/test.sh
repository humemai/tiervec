#!/usr/bin/env bash
# Run the IVF tests one JVM at a time, each under a timeout. Usage: test.sh [all|correctness [n]|drift [n]|concurrency [seconds] [quant]]
# Self-contained (absolute JDK 25, --add-modules jdk.incubator.vector, -Xmx2g). Run by the MEASURE queue line ownvec-ivf-test.
# "all" (the default): IvfTest (vector kernels, n 20000), IvfDriftTest, IvfConcurrencyTest SQ8 10 s, IvfTest with the scalar twin kernels
# (-Dhumemai.vec.scalar=true, n 6000), IvfConcurrencyTest with the scalar twins 5 s. FULL=1 makes the concurrency run 60 s (SQ8) plus 20 s (NONE).
# Exit status 1 when any step failed; every step still runs.
set -uo pipefail
JDK="~/build-scratch/exact-scan-micro-20261106/jdk25"
OUT="~/build-scratch/own-vector-20261107/ivf/classes"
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
  correctness) step 900 com.humemai.vec.IvfTest "${1:-20000}" || rc=1 ;;
  drift) step 900 com.humemai.vec.IvfDriftTest "${1:-20000}" || rc=1 ;;
  concurrency) step 900 com.humemai.vec.IvfConcurrencyTest "${1:-10}" "${2:-SQ8}" || rc=1 ;;
  all)
    step 900 com.humemai.vec.IvfTest 20000 || rc=1
    step 900 com.humemai.vec.IvfDriftTest 20000 || rc=1
    if [ "${FULL:-0}" = "1" ]; then
      step 900 com.humemai.vec.IvfConcurrencyTest 60 SQ8 || rc=1
      step 600 com.humemai.vec.IvfConcurrencyTest 20 NONE || rc=1
    else
      step 600 com.humemai.vec.IvfConcurrencyTest 10 SQ8 || rc=1
    fi
    step 900 com.humemai.vec.IvfTest 6000 || rc=1 # vector kernels at the n of the scalar twin run, for a like-for-like filter recall
    JX=(-Dhumemai.vec.scalar=true)
    step 1200 com.humemai.vec.IvfTest 6000 || rc=1
    step 600 com.humemai.vec.IvfConcurrencyTest 5 SQ8 || rc=1
    JX=()
    ;;
  *) echo "unknown test $what" >&2; rc=2 ;;
esac
exit $rc
